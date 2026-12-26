//! Windows WASAPI 共享模式录音设备后端。
//!
//! 仅打开使用者选定的录音输入端点（`eCapture`），不抓桌面输出混音，不做增益或降噪。
//! 通过 QPC 锚点将 WASAPI 硬件 100 ns 时间戳换算到与 [`video_hub`] 共享的单调时钟原点。

use crate::{
    AudioBackend, AudioClock, AudioDeviceInfo, AudioError, AudioFormat, AudioStream,
    RawAudioPacket, ReadPoll, SampleFormat, decode_pcm, decode_pcm_checked,
};
use std::ffi::c_void;
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::RPC_E_CHANGED_MODE,
        Media::{
            Audio::{
                AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
                AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_E_DEVICE_INVALIDATED,
                AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE,
                IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, IMMEndpoint,
                MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eCapture,
            },
            KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE},
        },
        System::{
            Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                CoUninitialize, STGM_READ,
            },
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        },
    },
    core::{GUID, HRESULT, HSTRING, Interface, PWSTR},
};

/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`：`IMMDeviceEnumerator::GetDevice` 找不到设备时返回。
const HRESULT_NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);

/// `WAVE_FORMAT_IEEE_FLOAT` 标准格式标签。
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;

/// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT` 标准子格式 GUID（00000003-0000-0010-8000-00aa00389b71）。
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// WASAPI 共享模式缓冲区请求时长（100 ms，单位 100 ns）。
const BUFFER_DURATION_100NS: i64 = 1_000_000;

/// 当前线程 COM 生命周期守卫；若调用线程已以 STA 初始化，仅借用而不反初始化。
struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, AudioError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(AudioError::Device(format!(
                "无法初始化音频 COM（0x{:08x}）",
                hr.0 as u32
            )))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

/// 释放 `CoTaskMemAlloc` 分配的 `WAVEFORMATEX` 指针。
struct CoTaskMemGuard(*mut c_void);

impl Drop for CoTaskMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0)) };
        }
    }
}

/// 释放 `IMMDevice::GetId` 返回的 `PWSTR`。
struct PwstrGuard(PWSTR);

impl Drop for PwstrGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0.0 as *const c_void)) };
        }
    }
}

/// 确保 `GetBuffer` 后必定执行 `ReleaseBuffer`。
struct CaptureReleaseGuard<'a> {
    capture: &'a IAudioCaptureClient,
    frames: u32,
}

impl Drop for CaptureReleaseGuard<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.capture.ReleaseBuffer(self.frames) };
    }
}

/// 将 Windows QPC（100 ns 单位）锚定到进程共享单调时钟原点（纳秒）。
#[derive(Clone, Copy, Debug)]
pub struct QpcAnchor {
    anchor_qpc_100ns: u64,
    anchor_clock_ns: u64,
}

impl QpcAnchor {
    /// 采集一对同时刻的 QPC（100 ns）与共享时钟（ns）作为锚点。
    pub fn capture(clock: &dyn AudioClock) -> Result<Self, AudioError> {
        let qpc_100ns = current_qpc_100ns()?;
        let clock_ns = clock.now_ns();
        Ok(Self {
            anchor_qpc_100ns: qpc_100ns,
            anchor_clock_ns: clock_ns,
        })
    }

    /// 用已知锚点构造换算器（便于离线单元测试）。
    pub fn from_pair(anchor_qpc_100ns: u64, anchor_clock_ns: u64) -> Self {
        Self {
            anchor_qpc_100ns,
            anchor_clock_ns,
        }
    }

    /// 将 WASAPI `GetBuffer` 返回的 100 ns QPC 时刻换算为共享单调时钟纳秒。
    pub fn qpc_100ns_to_ns(&self, qpc_100ns: u64) -> u64 {
        let delta_ns = (qpc_100ns as i128 - self.anchor_qpc_100ns as i128) * 100;
        let mapped = (self.anchor_clock_ns as i128 + delta_ns).max(0);
        mapped.min(u64::MAX as i128) as u64
    }
}

/// 读取当前 Windows QPC 并折算为 100 ns 单位（与 WASAPI `pu64QPCPosition` 口径一致）。
fn current_qpc_100ns() -> Result<u64, AudioError> {
    let mut counter = 0_i64;
    let mut freq = 0_i64;
    unsafe {
        QueryPerformanceCounter(&mut counter)
            .map_err(|e| AudioError::Device(format!("读取 QPC 计数器失败：{e}")))?;
        QueryPerformanceFrequency(&mut freq)
            .map_err(|e| AudioError::Device(format!("读取 QPC 频率失败：{e}")))?;
    }
    if counter < 0 || freq <= 0 {
        return Err(AudioError::Device("系统性能计数器返回无效值".into()));
    }
    let ticks_100ns = (counter as u128 * 10_000_000_u128) / (freq as u128);
    Ok(ticks_100ns.min(u64::MAX as u128) as u64)
}

fn map_hresult(action: &str, err: windows::core::Error) -> AudioError {
    let hr: HRESULT = err.code();
    let msg = format!("{action}（Windows 错误 0x{:08x}）", hr.0 as u32);
    if hr == AUDCLNT_E_DEVICE_INVALIDATED
        || hr == AUDCLNT_E_SERVICE_NOT_RUNNING
        || hr == HRESULT_NOT_FOUND
    {
        AudioError::DeviceRemoved(msg)
    } else {
        AudioError::Device(msg)
    }
}

fn create_enumerator() -> Result<IMMDeviceEnumerator, AudioError> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|e| map_hresult("无法创建音频设备枚举器", e))
}

fn read_device_name(device: &IMMDevice) -> String {
    let Ok(props) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
        return "音频输入".into();
    };
    let Ok(prop) = (unsafe { props.GetValue(&PKEY_Device_FriendlyName) }) else {
        return "音频输入".into();
    };
    let text = prop.to_string();
    if text.trim().is_empty() {
        "音频输入".into()
    } else {
        text
    }
}

/// 解析 WASAPI `GetMixFormat` 返回的 `WAVEFORMATEX` / `WAVEFORMATEXTENSIBLE`。
fn parse_mix_format(raw: *const WAVEFORMATEX) -> Result<(AudioFormat, SampleFormat), AudioError> {
    if raw.is_null() {
        return Err(AudioError::UnsupportedFormat("音频设备未提供有效格式".into()));
    }
    // SAFETY: `GetMixFormat` 保证返回合法的 `WAVEFORMATEX`（当 `wFormatTag == WAVE_FORMAT_EXTENSIBLE`
    // 且 `cbSize >= 22` 时完整布局为 `WAVEFORMATEXTENSIBLE`）。
    let base = unsafe { std::ptr::read_unaligned(raw) };
    // `WAVEFORMATEX` 为 packed 结构，先按值拷贝字段再使用，避免隐式未对齐引用。
    let format_tag = base.wFormatTag;
    let cb_size = base.cbSize;
    let sample_rate = base.nSamplesPerSec;
    let channels = base.nChannels;
    let bits_per_sample = base.wBitsPerSample;
    let block_align = base.nBlockAlign;

    let (is_pcm, is_float) = if format_tag == WAVE_FORMAT_PCM as u16 {
        (true, false)
    } else if format_tag == WAVE_FORMAT_IEEE_FLOAT_TAG {
        (false, true)
    } else if format_tag == WAVE_FORMAT_EXTENSIBLE as u16 && cb_size >= 22 {
        let ext = unsafe { std::ptr::read_unaligned(raw as *const WAVEFORMATEXTENSIBLE) };
        let sub = ext.SubFormat;
        (
            sub == KSDATAFORMAT_SUBTYPE_PCM,
            sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        )
    } else {
        (false, false)
    };

    if !is_pcm && !is_float {
        return Err(AudioError::UnsupportedFormat(format!(
            "音频设备输出了不支持的编码格式（tag=0x{format_tag:04x}）"
        )));
    }

    let format = AudioFormat {
        sample_rate,
        channels: channels as u32,
    };
    format.validate()?;

    let sample_format = SampleFormat::from_bits(bits_per_sample, is_float)?;
    let expected_align = channels
        .checked_mul((bits_per_sample / 8) as u16)
        .ok_or_else(|| AudioError::UnsupportedFormat("音频帧对齐字节溢出".into()))?;
    if block_align != expected_align {
        return Err(AudioError::UnsupportedFormat(format!(
            "音频帧对齐不匹配：期望 {expected_align}，实际 {block_align}"
        )));
    }
    Ok((format, sample_format))
}

/// Windows WASAPI 共享模式录音后端。
#[derive(Clone, Copy, Debug, Default)]
pub struct WasapiBackend;

impl AudioBackend for WasapiBackend {
    fn list_devices(&self) -> Result<Vec<AudioDeviceInfo>, AudioError> {
        let _com = ComGuard::init()?;
        let enumerator = create_enumerator()?;
        let collection = unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) }
            .map_err(|e| map_hresult("无法枚举录音输入设备", e))?;
        let count = unsafe { collection.GetCount() }
            .map_err(|e| map_hresult("无法读取录音设备数量", e))?;

        let mut devices = Vec::with_capacity(count as usize);
        for index in 0..count {
            let device = unsafe { collection.Item(index) }
                .map_err(|e| map_hresult("无法读取录音设备项", e))?;
            let id_pwstr = unsafe { device.GetId() }
                .map_err(|e| map_hresult("无法读取录音设备标识", e))?;
            let _id_guard = PwstrGuard(id_pwstr);
            let id = unsafe { id_pwstr.to_string() }
                .map_err(|e| AudioError::Device(format!("解码录音设备标识失败：{e}")))?;
            let name = read_device_name(&device);
            devices.push(AudioDeviceInfo { id, name });
        }
        Ok(devices)
    }

    fn open_stream(
        &self,
        device_id: &str,
        clock: &dyn AudioClock,
    ) -> Result<Box<dyn AudioStream>, AudioError> {
        if device_id.trim().is_empty() {
            return Err(AudioError::InvalidArgument("请选择录音输入设备".into()));
        }
        let com = ComGuard::init()?;
        let enumerator = create_enumerator()?;
        let wide_id = HSTRING::from(device_id);
        let device = unsafe { enumerator.GetDevice(&wide_id) }
            .map_err(|e| map_hresult("找不到选定的录音设备或设备已拔出", e))?;

        // 仅允许打开录音输入设备，禁止误用输出端点或桌面混音。
        let endpoint: IMMEndpoint = device
            .cast()
            .map_err(|e| map_hresult("无法读取音频端点方向", e))?;
        let flow = unsafe { endpoint.GetDataFlow() }
            .map_err(|e| map_hresult("无法查询音频端点方向", e))?;
        if flow != eCapture {
            return Err(AudioError::InvalidArgument("请选择录音输入设备".into()));
        }

        let device_name = read_device_name(&device);
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| map_hresult("无法打开音频输入设备", e))?;

        let raw_format = unsafe { client.GetMixFormat() }
            .map_err(|e| map_hresult("无法读取设备原生音频格式", e))?;
        let _fmt_guard = CoTaskMemGuard(raw_format as *mut c_void);
        let (format, sample_format) = parse_mix_format(raw_format)?;

        // 校验采样解码器对原生格式的支持（即使设备当前静音也提前拒绝无效格式）。
        let _ = decode_pcm(None, 0, sample_format, true)?;

        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                0,
                BUFFER_DURATION_100NS,
                0,
                raw_format,
                None,
            )
        }
        .map_err(|e| map_hresult("无法以共享模式初始化音频采集，请检查设备占用与麦克风权限", e))?;

        let capture: IAudioCaptureClient = unsafe { client.GetService() }
            .map_err(|e| map_hresult("无法获取音频采集客户端", e))?;
        unsafe { client.Start() }.map_err(|e| map_hresult("无法启动音频采集", e))?;

        let anchor = QpcAnchor::capture(clock)?;
        Ok(Box::new(WasapiStream {
            format,
            sample_format,
            device_name,
            anchor,
            capture,
            client,
            _com: com,
        }))
    }
}

/// 单个已启动的 WASAPI 共享模式采集流。
pub struct WasapiStream {
    format: AudioFormat,
    sample_format: SampleFormat,
    device_name: String,
    anchor: QpcAnchor,
    capture: IAudioCaptureClient,
    client: IAudioClient,
    _com: ComGuard,
}

// SAFETY: `WasapiStream` 在 MTA 单元中创建且由所属采集会话独占使用，不在多线程间共享同一流实例。
unsafe impl Send for WasapiStream {}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

impl AudioStream for WasapiStream {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn read_packet(&mut self, clock: &dyn AudioClock) -> Result<ReadPoll, AudioError> {
        let available = unsafe { self.capture.GetNextPacketSize() }
            .map_err(|e| map_hresult("读取音频包长度失败，设备可能已断开", e))?;
        if available == 0 {
            return Ok(ReadPoll::Empty);
        }

        let mut data_ptr: *mut u8 = std::ptr::null_mut();
        let mut frames: u32 = 0;
        let mut flags: u32 = 0;
        let mut qpc_100ns: u64 = 0;
        unsafe {
            self.capture.GetBuffer(
                &mut data_ptr,
                &mut frames,
                &mut flags,
                None,
                Some(&mut qpc_100ns),
            )
        }
        .map_err(|e| map_hresult("读取音频缓冲区失败", e))?;
        let _release = CaptureReleaseGuard {
            capture: &self.capture,
            frames,
        };

        if frames == 0 {
            return Ok(ReadPoll::Empty);
        }
        if frames > self.format.sample_rate {
            return Err(AudioError::UnsupportedFormat("单块音频超过 1 秒，采集异常".into()));
        }

        let silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
        let discontinuity = (flags & (AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32)) != 0;
        let mut timestamp_error = (flags & (AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32)) != 0;

        // 保留系统时间戳错误标记；若驱动未填写 QPC（值为 0），同样视为时间戳不可靠并退回共享时钟当前时刻。
        let timestamp_ns = if timestamp_error || qpc_100ns == 0 {
            timestamp_error = true;
            clock.now_ns()
        } else {
            self.anchor.qpc_100ns_to_ns(qpc_100ns)
        };

        let sample_count = (frames as usize)
            .checked_mul(self.format.channels as usize)
            .ok_or_else(|| AudioError::UnsupportedFormat("音频样本数溢出".into()))?;
        let byte_len = sample_count
            .checked_mul(self.sample_format.bytes_per_sample())
            .ok_or_else(|| AudioError::UnsupportedFormat("音频字节数溢出".into()))?;

        let raw_slice = if silent || data_ptr.is_null() {
            None
        } else {
            // SAFETY: WASAPI `GetBuffer` 在 `ReleaseBuffer` 之前保证 `data_ptr` 至少包含
            // `frames * nBlockAlign == byte_len` 字节有效可读数据。
            Some(unsafe { std::slice::from_raw_parts(data_ptr, byte_len) })
        };

        let decoded = decode_pcm_checked(raw_slice, sample_count, self.sample_format, silent)?;
        // 若驱动输出了 NaN/Inf 浮点样本，在归零清洗的同时置 `discontinuity`，防止损坏数据被下游误判为正常静音。
        let discontinuity = discontinuity || decoded.had_non_finite;
        Ok(ReadPoll::Packet(RawAudioPacket {
            timestamp_ns,
            sample_rate: self.format.sample_rate,
            channels: self.format.channels,
            silent,
            discontinuity,
            timestamp_error,
            samples: decoded.samples,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::Audio::WAVEFORMATEXTENSIBLE_0;

    #[test]
    fn parse_mix_format_accepts_pcm_float_and_extensible_and_rejects_bad_align() {
        let pcm16 = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 48_000 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let (fmt, sample) = parse_mix_format(&pcm16).unwrap();
        assert_eq!(
            fmt,
            AudioFormat {
                sample_rate: 48_000,
                channels: 2
            }
        );
        assert_eq!(sample, SampleFormat::I16);

        let ext_float = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: 2,
                nSamplesPerSec: 96_000,
                nAvgBytesPerSec: 96_000 * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: 3,
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        };
        let (fmt, sample) = parse_mix_format(&ext_float as *const _ as *const WAVEFORMATEX).unwrap();
        assert_eq!(
            fmt,
            AudioFormat {
                sample_rate: 96_000,
                channels: 2
            }
        );
        assert_eq!(sample, SampleFormat::F32);

        let bad_align = WAVEFORMATEX {
            nBlockAlign: 6,
            ..pcm16
        };
        assert!(parse_mix_format(&bad_align).is_err());

        let bad_rate = WAVEFORMATEX {
            nSamplesPerSec: 4_000,
            ..pcm16
        };
        assert!(parse_mix_format(&bad_rate).is_err());
    }
}
