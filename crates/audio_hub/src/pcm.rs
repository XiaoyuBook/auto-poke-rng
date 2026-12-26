//! 原生 PCM 格式校验、解码与实时电平计算。
//!
//! 支持 8/16/24/32 位整数与 32 位浮点，8～384 kHz，1～32 声道；不做重采样、增益或降噪。

use crate::{AudioError, AudioLevel};

/// 支持的最低采样率（Hz）。
pub const MIN_SAMPLE_RATE: u32 = 8_000;

/// 支持的最高采样率（Hz）。
pub const MAX_SAMPLE_RATE: u32 = 384_000;

/// 支持的最少声道数。
pub const MIN_CHANNELS: u32 = 1;

/// 支持的最多声道数。
pub const MAX_CHANNELS: u32 = 32;

/// 单块 `f32` PCM 样本的字节上限（16 MiB）。
pub const MAX_BLOCK_BYTES: usize = 16 * 1024 * 1024;

/// 静音电平阈值（峰值低于此值在音量表中标记为静音）。
const METER_SILENT_PEAK: f64 = 1e-5;

/// 支持的硬件原生采样编码格式。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SampleFormat {
    /// 8 位无符号整型 PCM（中点 128）。
    U8,
    /// 16 位有符号小端整型 PCM。
    I16,
    /// 24 位有符号小端整型 PCM。
    I24,
    /// 32 位有符号小端整型 PCM。
    I32,
    /// 32 位 IEEE 浮点 PCM。
    F32,
}

impl SampleFormat {
    /// 根据位深和是否浮点解析采样格式。
    pub fn from_bits(bits_per_sample: u16, is_float: bool) -> Result<Self, AudioError> {
        match (is_float, bits_per_sample) {
            (true, 32) => Ok(Self::F32),
            (false, 8) => Ok(Self::U8),
            (false, 16) => Ok(Self::I16),
            (false, 24) => Ok(Self::I24),
            (false, 32) => Ok(Self::I32),
            _ => Err(AudioError::UnsupportedFormat(format!(
                "不支持的音频采样格式：{} 位{}",
                bits_per_sample,
                if is_float { "浮点" } else { "整数" }
            ))),
        }
    }

    /// 单个样本占用的字节数。
    pub fn bytes_per_sample(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::I16 => 2,
            Self::I24 => 3,
            Self::I32 | Self::F32 => 4,
        }
    }
}

/// 校验单个音频块的采样率、声道数、样本总数与大小上限。
pub fn validate_block_params(
    sample_rate: u32,
    channels: u32,
    sample_count: usize,
) -> Result<(), AudioError> {
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate)
        || !(MIN_CHANNELS..=MAX_CHANNELS).contains(&channels)
    {
        return Err(AudioError::UnsupportedFormat(format!(
            "音频块格式超出支持范围：{sample_rate} Hz / {channels} 声道"
        )));
    }
    if sample_count == 0 || sample_count % channels as usize != 0 {
        return Err(AudioError::UnsupportedFormat("音频块样本数无效".into()));
    }
    let frames = sample_count / channels as usize;
    if frames > sample_rate as usize {
        return Err(AudioError::UnsupportedFormat("单块音频超过 1 秒，采集异常".into()));
    }
    let bytes = sample_count
        .checked_mul(std::mem::size_of::<f32>())
        .ok_or_else(|| AudioError::UnsupportedFormat("音频块字节数溢出".into()))?;
    if bytes > MAX_BLOCK_BYTES {
        return Err(AudioError::UnsupportedFormat("音频块超出大小上限".into()));
    }
    Ok(())
}

/// PCM 解码结果，同时报告是否检测到非有限浮点样本（NaN / Inf）。
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedPcm {
    /// 已解码并清洗为有限值的交错 `f32` 样本（范围 `[-1.0, 1.0]`）。
    pub samples: Vec<f32>,
    /// 解码过程中是否出现过 NaN 或 Inf；为 `true` 时对应样本已归零，调用方应同步将块标为 `discontinuity`。
    pub had_non_finite: bool,
}

/// 将原生采样字节解码为交错 `f32` PCM（范围 `[-1.0, 1.0]`），并报告是否清洗过非有限样本。
///
/// - 当 `silent` 为 `true` 时直接产出全零样本，兼容 WASAPI 静音块返回空指针的约定。
/// - 非有限浮点值（NaN / Inf）归零并置 `had_non_finite = true`，避免损坏样本被下游误当正常静音。
/// - 越界有限浮点值钳制到 `[-1.0, 1.0]`。
pub fn decode_pcm_checked(
    data: Option<&[u8]>,
    sample_count: usize,
    format: SampleFormat,
    silent: bool,
) -> Result<DecodedPcm, AudioError> {
    if silent {
        return Ok(DecodedPcm {
            samples: vec![0.0_f32; sample_count],
            had_non_finite: false,
        });
    }
    if sample_count == 0 {
        return Ok(DecodedPcm {
            samples: Vec::new(),
            had_non_finite: false,
        });
    }
    let raw = data.ok_or_else(|| AudioError::UnsupportedFormat("音频缓冲区为空".into()))?;
    let stride = format.bytes_per_sample();
    let required = sample_count
        .checked_mul(stride)
        .ok_or_else(|| AudioError::UnsupportedFormat("音频缓冲区长度溢出".into()))?;
    if raw.len() < required {
        return Err(AudioError::UnsupportedFormat(format!(
            "音频缓冲区字节不足：需要 {required} 字节，实际 {} 字节",
            raw.len()
        )));
    }

    let mut output = Vec::with_capacity(sample_count);
    let mut had_non_finite = false;
    for chunk in raw[..required].chunks_exact(stride) {
        let value = match format {
            SampleFormat::U8 => (chunk[0] as i32 - 128) as f32 / 128.0_f32,
            SampleFormat::I16 => i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32_768.0_f32,
            SampleFormat::I24 => {
                let mut v =
                    (chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i32) << 16);
                if (v & 0x80_0000) != 0 {
                    v -= 0x100_0000;
                }
                v as f32 / 8_388_608.0_f32
            }
            SampleFormat::I32 => {
                let v = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                (v as f64 / 2_147_483_648.0_f64) as f32
            }
            SampleFormat::F32 => f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
        };
        if value.is_finite() {
            output.push(value.clamp(-1.0_f32, 1.0_f32));
        } else {
            had_non_finite = true;
            output.push(0.0_f32);
        }
    }
    Ok(DecodedPcm {
        samples: output,
        had_non_finite,
    })
}

/// 将原生采样字节解码为交错 `f32` PCM（范围 `[-1.0, 1.0]`）。
pub fn decode_pcm(
    data: Option<&[u8]>,
    sample_count: usize,
    format: SampleFormat,
    silent: bool,
) -> Result<Vec<f32>, AudioError> {
    decode_pcm_checked(data, sample_count, format, silent).map(|decoded| decoded.samples)
}

/// 根据单个音频块计算实时音量表读数。
pub fn compute_level(
    session_id: u64,
    sequence: u64,
    samples: &[f32],
    silent_flag: bool,
    discontinuity: bool,
) -> AudioLevel {
    if samples.is_empty() {
        return AudioLevel {
            session_id,
            sequence,
            peak: 0.0,
            rms: 0.0,
            silent: true,
            discontinuity,
        };
    }
    let mut peak = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    for &s in samples {
        let v = if s.is_finite() { s as f64 } else { 0.0 };
        peak = peak.max(v.abs());
        sum_sq += v * v;
    }
    let rms = (sum_sq / samples.len() as f64).sqrt();
    AudioLevel {
        session_id,
        sequence,
        peak,
        rms,
        silent: silent_flag || peak < METER_SILENT_PEAK,
        discontinuity,
    }
}
