//! 跨游戏通用录音采集、30 秒以上环形缓存与自动重连状态机。
//!
//! 职责边界：
//! - 仅从使用者选定的录音输入设备以 WASAPI 共享模式采集原生 PCM，不抓桌面混音、不做增益或降噪。
//! - 默认时钟直接复用 [`video_hub::monotonic_ns`]，保证音频与视频共享同一单调时间原点。
//! - 采集异常、读取失败或设备拔出时在内部自动退避重连，不影响视频与控制通道。

mod buffer;
mod capture;
mod pcm;
mod session;
#[cfg(windows)]
pub mod wasapi;

pub use buffer::{
    AudioBlock, AudioBuffer, AudioRead, BufferLimits, DEFAULT_MAX_BLOCKS, DEFAULT_MAX_BYTES,
    DEFAULT_RETENTION_NS, FaultEvent, HARD_MAX_BLOCKS, MIN_RETENTION_NS, WindowSnapshot,
};
pub use capture::AudioCapture;
pub use pcm::{
    DecodedPcm, MAX_BLOCK_BYTES, MAX_CHANNELS, MAX_SAMPLE_RATE, MIN_CHANNELS, MIN_SAMPLE_RATE,
    SampleFormat, compute_level, decode_pcm, decode_pcm_checked, validate_block_params,
};
pub use session::{
    AudioSession, CaptureConfig, DEFAULT_POLL_INTERVAL_NS, DEFAULT_RECONNECT_INITIAL_NS,
    DEFAULT_RECONNECT_MAX_NS, DEFAULT_STALL_TIMEOUT_NS, StepHint,
};

use std::fmt;

/// 音频采集时钟接口。默认实现与 [`video_hub`] 共享同一单调时钟原点，测试可替换为可控时钟。
pub trait AudioClock: Send + Sync {
    /// 返回当前单调时间戳，单位纳秒。
    fn now_ns(&self) -> u64;
}

/// 进程默认单调时钟，直接复用 [`video_hub::monotonic_ns`]。
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl AudioClock for SystemClock {
    fn now_ns(&self) -> u64 {
        video_hub::monotonic_ns()
    }
}

/// 音频采集流原生格式（采样率与声道数）。
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AudioFormat {
    /// 采样率（Hz，合法范围 8,000～384,000）。
    pub sample_rate: u32,
    /// 声道数（合法范围 1～32）。
    pub channels: u32,
}

impl AudioFormat {
    /// 校验采样率与声道数是否在支持范围内。
    pub fn validate(self) -> Result<(), AudioError> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&self.sample_rate)
            || !(MIN_CHANNELS..=MAX_CHANNELS).contains(&self.channels)
        {
            return Err(AudioError::UnsupportedFormat(format!(
                "不支持的音频格式：{} Hz / {} 声道",
                self.sample_rate, self.channels
            )));
        }
        Ok(())
    }
}

/// 录音输入设备信息。`id` 为稳定设备标识，`name` 供界面展示。
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
}

/// 实时音量表快照（用于界面音量条与静音状态提示）。
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AudioLevel {
    /// 所属连接代数（每次连接或重连成功后递增）。
    pub session_id: u64,
    /// 该会话内的音频块序号。
    pub sequence: u64,
    /// 当前块绝对值峰值（0.0～1.0）。
    pub peak: f64,
    /// 当前块均方根电平（0.0～1.0）。
    pub rms: f64,
    /// 是否静音（系统静音标记或峰值低于阈值）。
    pub silent: bool,
    /// 采集端是否报告数据中断。
    pub discontinuity: bool,
}

/// 采集会话当前状态快照。
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AudioStatus {
    /// 尚未启动采集。
    Idle,
    /// 正在首次连接选定设备。
    Connecting { device_id: String },
    /// 已连接并正在采集音频。
    Connected {
        device_id: String,
        device_name: String,
        session_id: u64,
        format: AudioFormat,
    },
    /// 发生断开、无数据或读取错误，等待退避后自动重连。
    Reconnecting {
        device_id: String,
        attempt: u32,
        last_error: String,
        next_retry_at_ns: u64,
    },
    /// 已主动停止采集。
    Stopped,
}

/// 采集模块显式错误。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AudioError {
    /// 参数无效（如空设备 ID）。
    InvalidArgument(String),
    /// 设备不存在、已拔出、被禁用或端点失效（触发自动重连）。
    DeviceRemoved(String),
    /// 音频流格式不受支持或块内容不合法。
    UnsupportedFormat(String),
    /// 设备底层 I/O、COM 或系统权限错误。
    Device(String),
}

impl AudioError {
    /// 简短错误码，便于结构化日志记录。
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidArgument(_) => "INVALID_ARGUMENT",
            Self::DeviceRemoved(_) => "AUDIO_DEVICE_REMOVED",
            Self::UnsupportedFormat(_) => "AUDIO_FORMAT",
            Self::Device(_) => "AUDIO_DEVICE",
        }
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArgument(msg)
            | Self::DeviceRemoved(msg)
            | Self::UnsupportedFormat(msg)
            | Self::Device(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for AudioError {}

/// 底层音频流一次读取返回的原始包（已转为交错 `f32` PCM）。
#[derive(Clone, Debug)]
pub struct RawAudioPacket {
    /// 与视频共享时钟原点的纳秒时间戳。
    pub timestamp_ns: u64,
    /// 采样率（Hz）。
    pub sample_rate: u32,
    /// 声道数。
    pub channels: u32,
    /// 系统报告静音。
    pub silent: bool,
    /// 系统报告数据中断。
    pub discontinuity: bool,
    /// 系统报告时间戳不可靠。
    pub timestamp_error: bool,
    /// 交错 `f32` 样本（范围 `[-1.0, 1.0]`）。
    pub samples: Vec<f32>,
}

/// 单次非阻塞读取结果。
#[derive(Clone, Debug)]
pub enum ReadPoll {
    /// 读取到一块音频数据。
    Packet(RawAudioPacket),
    /// 当前缓冲区没有待读数据。
    Empty,
}

/// 已打开的单次音频采集流。设备拔出、格式变更或读取出错时返回 `Err`，由上层释放并重连。
pub trait AudioStream: Send {
    /// 本次打开会话的原生格式。
    fn format(&self) -> AudioFormat;

    /// 当前设备友好名称。
    fn device_name(&self) -> &str;

    /// 非阻塞读取下一块音频数据。
    fn read_packet(&mut self, clock: &dyn AudioClock) -> Result<ReadPoll, AudioError>;
}

/// 可替换的音频设备后端。生产使用 WASAPI，测试使用模拟后端。
pub trait AudioBackend: Send + Sync {
    /// 枚举当前可用的录音输入设备（不包含输出回环）。
    fn list_devices(&self) -> Result<Vec<AudioDeviceInfo>, AudioError>;

    /// 以共享模式打开指定录音设备。
    fn open_stream(
        &self,
        device_id: &str,
        clock: &dyn AudioClock,
    ) -> Result<Box<dyn AudioStream>, AudioError>;
}
