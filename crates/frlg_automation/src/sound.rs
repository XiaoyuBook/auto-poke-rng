//! 火红／叶绿闪光音效识别（附录 B.4、B.5）。
//!
//! 职责：加载参考音效 WAV、提取 8 kHz 频谱特征、滑窗计算相关性并评估遭遇音频窗口。
//! 判定采用未舍入的增强版参考音效（`enhanced`）分数 `>= 0.25`，同时计算并返回原版
//! （`original`）分数供日志复核；任何数据不完整情形都不会得出“没听到”。

use rustfft::{Fft, FftPlanner, num_complex::Complex64};
use std::{
    f64::consts::PI,
    fmt,
    fs,
    path::Path,
    sync::{Arc, OnceLock},
};

/// 增强版参考音效主判定阈值（附录 B.1）。判定时使用未舍入分数。
pub const SHINY_ENHANCED_THRESHOLD: f64 = 0.25;

/// 重采样目标采样率（Hz）。
pub const TARGET_SAMPLE_RATE: u32 = 8_000;

/// 单帧 STFT 窗长（点，32 ms @ 8 kHz）。
pub const FRAME_LEN: usize = 256;

/// 帧移步长（点，10 ms @ 8 kHz）。
pub const HOP_LEN: usize = 80;

/// 参与匹配的频点区间（3..=128，共 126 维）。
pub const FEATURE_BINS: usize = 126;

/// 频点起始下标（含）。
const FIRST_BIN: usize = 3;

/// 频点结束下标（含）。
const LAST_BIN: usize = 128;

/// 相邻音频块允许的最大衔接误差（50 ms，单位纳秒）。
pub const MAX_PACKET_GAP_NS: i64 = 50_000_000;

/// 遭遇窗口首尾允许的最大覆盖缺失（150 ms，单位纳秒）。
pub const MAX_EDGE_MISSING_NS: i64 = 150_000_000;

/// 实际窗口短于计划窗口的容忍上限（0.15 秒，单位纳秒）。
pub const MAX_PLAN_SHORTFALL_NS: i64 = 150_000_000;

/// 有效音频峰值下限（取 4 位小数后低于此值判为静音或音量过低）。
pub const MIN_PEAK_ROUNDED: f64 = 0.001;

/// 录音至少要有这么长才能与参考音效比对，按 8 kHz 的点数计：75 帧特征，即 0.772 秒，与参考音效等长。
/// 比它短的听完也只能得出“没听清”（附录 B.4、B.5）。
pub const MIN_MATCH_POINTS: usize = FRAME_LEN + 74 * HOP_LEN;

/// 静音或音量过低时“没听清”的原因。
pub const TOO_QUIET: &str = "音频静音或音量过低";

/// 内置原版参考音效 WAV 的预期 SHA-256（附录 B.7）。
pub const ORIGINAL_REFERENCE_SHA256: &str =
    "5dc155d346059534c2da974908086243d1b9f4f06fed735af69765fbe2ab9917";

/// 内置增强版参考音效 WAV 的预期 SHA-256（附录 B.7）。
pub const ENHANCED_REFERENCE_SHA256: &str =
    "13086c00b9c0ed6f17949ea65dc8cf4b63e84b54759dd7e9f32a1fe99407e6a2";

/// 内置原版参考音效 WAV 字节（48 kHz 双声道 16 位 PCM，148,268 字节）。
pub const ORIGINAL_REFERENCE_WAV: &[u8] =
    include_bytes!("../resources/audio/shiny-effect-original.wav");

/// 内置增强版参考音效 WAV 字节（48 kHz 双声道 16 位 PCM，148,268 字节）。
pub const ENHANCED_REFERENCE_WAV: &[u8] =
    include_bytes!("../resources/audio/shiny-effect-enhanced.wav");

/// 音效解析或特征提取的错误类型。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SoundErrorKind {
    /// 参数或音频内容不符合规格（对应归档版 `ValueError`）。
    ValueError,
    /// WAV 封装或格式头错误（对应归档版 `Error`）。
    FormatError,
}

/// 音效识别模块的显式错误。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SoundError {
    pub kind: SoundErrorKind,
    pub message: String,
}

impl SoundError {
    fn value(message: impl Into<String>) -> Self {
        Self {
            kind: SoundErrorKind::ValueError,
            message: message.into(),
        }
    }

    fn format(message: impl Into<String>) -> Self {
        Self {
            kind: SoundErrorKind::FormatError,
            message: message.into(),
        }
    }
}

impl fmt::Display for SoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SoundError {}

/// 交错排布的 `f32` PCM 音频。
#[derive(Clone, Debug, PartialEq)]
pub struct Pcm {
    /// 采样率（Hz）。
    pub sample_rate: u32,
    /// 声道数。
    pub channels: u32,
    /// 交错样本，范围为 `[-1.0, 1.0]`，长度应为 `frames * channels`。
    pub samples: Vec<f32>,
}

impl Pcm {
    /// 返回音频总帧数（每帧包含全部声道各一个样本）。声道数为 0 时返回 0。
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }
}

/// 按行存放的频谱特征矩阵（`rows × 126`）。
#[derive(Clone, Debug, PartialEq)]
pub struct SpectralFeatures {
    pub rows: usize,
    pub cols: usize,
    pub values: Vec<f32>,
}

/// 预计算完成的双参考音效特征（原版与增强版）。
#[derive(Clone, Debug)]
pub struct ReferenceTemplates {
    pub original: SpectralFeatures,
    pub enhanced: SpectralFeatures,
}

impl ReferenceTemplates {
    /// 从原版与增强版 PCM 构造参考模板。
    pub fn from_pcm(original: &Pcm, enhanced: &Pcm) -> Result<Self, SoundError> {
        Ok(Self {
            original: spectral_features(original)?,
            enhanced: spectral_features(enhanced)?,
        })
    }
}

/// 返回编译内置并经 SHA-256 核验的参考音效模板。
pub fn builtin_references() -> &'static ReferenceTemplates {
    static TEMPLATES: OnceLock<ReferenceTemplates> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        let original = load_reference_wav_bytes(ORIGINAL_REFERENCE_WAV)
            .expect("内置原版参考音效 WAV 损坏");
        let enhanced = load_reference_wav_bytes(ENHANCED_REFERENCE_WAV)
            .expect("内置增强版参考音效 WAV 损坏");
        ReferenceTemplates::from_pcm(&original, &enhanced).expect("内置参考音效特征计算失败")
    })
}

/// 单套参考音效的滑窗匹配结果（未舍入）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchScore {
    /// 全程最高逐帧点积均值（未舍入）。
    pub score: f64,
    /// 最高分对应的偏移位置，单位秒（步长 0.01 秒，并列取最早位置）。
    pub offset_seconds: f64,
}

/// 送入窗口评估的单个音频块视图。
#[derive(Clone, Copy, Debug)]
pub struct AudioPacket<'a> {
    /// 块起点单调时间戳，单位纳秒（与视频共享时钟原点）。
    pub timestamp_ns: i64,
    /// 采样率（Hz）。
    pub sample_rate: u32,
    /// 声道数。
    pub channels: u32,
    /// 交错 `f32` PCM 样本。
    pub samples: &'a [f32],
    /// 消费者读取该块前因缓存淘汰而丢失的块数。
    pub skipped: u64,
    /// 采集端报告的数据中断标记。
    pub discontinuity: bool,
    /// 采集端报告的时间戳不可靠标记。
    pub timestamp_error: bool,
    /// 采集端报告的静音标记。
    pub silent: bool,
}

impl AudioPacket<'_> {
    /// 返回本块包含的音频帧数。声道数为 0 时返回 0。
    fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    /// 计算本块尾端时间戳（纳秒）。使用 `i128` 防止大时长乘法溢出。
    fn end_ns(&self) -> Option<i64> {
        if self.sample_rate == 0 || self.channels == 0 {
            return None;
        }
        let duration =
            (self.frames() as i128 * 1_000_000_000_i128) / (self.sample_rate as i128);
        i64::try_from(self.timestamp_ns as i128 + duration).ok()
    }

    /// 本块落在 `[start_ns, end_ns)` 内的样本，按附录 B.4 精确裁剪，不相交时为空：
    /// 起点 = max(0, ⌊(窗口起点 − 块时间戳) × 采样率 ÷ 10^9⌋ + 1)
    /// 终点 = min(块长, ⌊(窗口终点 − 块时间戳) × 采样率 ÷ 10^9⌋)
    fn clipped(&self, start_ns: i64, end_ns: i64) -> &[f32] {
        let frame_at = |at: i64| {
            let offset = at as i128 - self.timestamp_ns as i128;
            floor_div(offset * self.sample_rate as i128, 1_000_000_000)
        };
        let from = (frame_at(start_ns) + 1).max(0);
        let to = frame_at(end_ns).min(self.frames() as i128);
        if to <= from {
            return &[];
        }
        let channels = self.channels as usize;
        &self.samples[from as usize * channels..to as usize * channels]
    }
}

/// 全部声道样本的绝对值峰值，没有样本时为 0，含有无效（非有限）样本时为 `None`。
fn peak_of(samples: &[f32]) -> Option<f32> {
    samples.iter().try_fold(0.0_f32, |peak, value| {
        value.is_finite().then(|| peak.max(value.abs()))
    })
}

/// 附录 B.5：峰值取 4 位小数后低于 0.001 判为静音或音量过低。
pub fn too_quiet(peak: f32) -> bool {
    round_decimal(peak as f64, 4) < MIN_PEAK_ROUNDED
}

/// 重采样到 8 kHz 之后的点数（附录 B.4）。
fn points(frames: usize, sample_rate: u32) -> usize {
    ((frames as f64) * (TARGET_SAMPLE_RATE as f64) / (sample_rate as f64)).round_ties_even()
        as usize
}

/// 从 `start_ns` 到 `end_ns`（纳秒）已有的录音是否一直是静音或音量过低。只看音量，不打分。
///
/// 裁剪、峰值和音量下限都与听完整段时相同。已有的录音不足 [`MIN_MATCH_POINTS`]、含有无效样本或
/// 遇到第一块够响的声音时返回 `false`。各块的连续性和格式由调用方先行核对。
pub fn only_silence(packets: &[AudioPacket<'_>], start_ns: i64, end_ns: i64) -> bool {
    let mut length = 0;
    for packet in packets {
        if packet.sample_rate == 0 || packet.channels == 0 {
            return false;
        }
        let samples = packet.clipped(start_ns, end_ns);
        if !peak_of(samples).is_some_and(too_quiet) {
            return false;
        }
        length += samples.len() / packet.channels as usize;
    }
    let rate = packets.first().map_or(TARGET_SAMPLE_RATE, |packet| packet.sample_rate);
    points(length, rate) >= MIN_MATCH_POINTS
}

/// 音频窗口判定请求参数。
#[derive(Clone, Copy, Debug)]
pub struct WindowRequest<'a> {
    /// 窗口起点时间戳（纳秒）。
    pub start_ns: i64,
    /// 窗口终点时间戳（纳秒）。
    pub end_ns: i64,
    /// 计划窗口时长（纳秒）。若提供，实际窗口短于计划超过 0.15 秒且未听到时转为“没听清”；
    /// 已听到的保留“听到”（附录 B.5）。
    pub planned_duration_ns: Option<i64>,
    /// 上游或采集端报告的错误原因（如未选声音来源、读取失败）。存在时优先返回“没听清”。
    pub failure: Option<&'a str>,
}

/// 声音判闪的三态结果（附录 B.5）。
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SoundOutcome {
    /// 听到闪光音效（未舍入 `enhanced` 分数 `>= 0.25`）。
    Heard,
    /// 窗口完整且未听到闪光音效（未舍入 `enhanced` 分数 `< 0.25`）。
    NotHeard,
    /// 没听清，必带具体原因；不作为“没有出闪”的依据。
    Inconclusive { reason: String },
}

/// 日志展示用的舍入后数值（附录 B.4：分数和峰值 4 位小数，位置和时长 3 位小数）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLogFields {
    pub seconds: Option<f64>,
    pub peak: Option<f64>,
    pub original_score: Option<f64>,
    pub original_offset_seconds: Option<f64>,
    pub enhanced_score: Option<f64>,
    pub enhanced_offset_seconds: Option<f64>,
}

/// 音频窗口完整评估结果。
#[derive(Clone, Debug, PartialEq)]
pub struct WindowEvaluation {
    /// 最终三态结论。
    pub outcome: SoundOutcome,
    /// 有效裁切后的音频时长（秒，未舍入）。
    pub seconds: Option<f64>,
    /// 有效裁切后样本峰值（未舍入）。
    pub peak: Option<f64>,
    /// 原版参考音效匹配结果（未舍入，用于日志复核）。
    pub original: Option<MatchScore>,
    /// 增强版参考音效匹配结果（未舍入，作为主判定依据）。
    pub enhanced: Option<MatchScore>,
}

impl WindowEvaluation {
    /// 返回按附录 B.4 规则舍入后的日志字段（分数、峰值 4 位小数；位置、窗口长度 3 位小数）。
    pub fn log_fields(&self) -> WindowLogFields {
        WindowLogFields {
            seconds: self.seconds.map(|v| round_decimal(v, 3)),
            peak: self.peak.map(|v| round_decimal(v, 4)),
            original_score: self.original.map(|m| round_decimal(m.score, 4)),
            original_offset_seconds: self.original.map(|m| round_decimal(m.offset_seconds, 3)),
            enhanced_score: self.enhanced.map(|m| round_decimal(m.score, 4)),
            enhanced_offset_seconds: self.enhanced.map(|m| round_decimal(m.offset_seconds, 3)),
        }
    }

    /// 写进本轮结果文件的字段：结论、两套分数与位置、窗口长度和峰值，没有算出的为 `null`。
    pub fn to_json(&self) -> serde_json::Value {
        let fields = self.log_fields();
        let mut value = serde_json::json!({
            "enhanced": fields.enhanced_score,
            "enhancedAt": fields.enhanced_offset_seconds,
            "original": fields.original_score,
            "originalAt": fields.original_offset_seconds,
            "seconds": fields.seconds,
            "peak": fields.peak,
        });
        let (kind, reason) = match &self.outcome {
            SoundOutcome::Heard => ("heard", None),
            SoundOutcome::NotHeard => ("notHeard", None),
            SoundOutcome::Inconclusive { reason } => ("unclear", Some(reason)),
        };
        value["result"] = kind.into();
        if let Some(reason) = reason {
            value["reason"] = reason.as_str().into();
        }
        value
    }

    /// 给玩家看的一行：结论在前，随后是分数、匹配位置和窗口长度。
    pub fn describe(&self) -> String {
        let mut text = match &self.outcome {
            SoundOutcome::Heard => "声音判闪，听到闪光音效".to_owned(),
            SoundOutcome::NotHeard => "声音判闪，没听到闪光音效".to_owned(),
            SoundOutcome::Inconclusive { reason } => format!("声音判闪，没听清：{reason}"),
        };
        let fields = self.log_fields();
        if let (Some(enhanced), Some(original), Some(at)) = (
            fields.enhanced_score,
            fields.original_score,
            fields.enhanced_offset_seconds,
        ) {
            text += &format!("，分数 {enhanced:.4}，原版 {original:.4}，位置 {at:.3} 秒");
        }
        if let Some(seconds) = fields.seconds {
            text += &format!("，时长 {seconds:.3} 秒");
        }
        text
    }

    /// 没有听清的结果，`reason` 写明原因。
    pub fn unclear(reason: impl Into<String>) -> Self {
        Self::inconclusive(reason)
    }

    fn inconclusive(reason: impl Into<String>) -> Self {
        Self {
            outcome: SoundOutcome::Inconclusive {
                reason: reason.into(),
            },
            seconds: None,
            peak: None,
            original: None,
            enhanced: None,
        }
    }

    fn inconclusive_with_metrics(
        reason: impl Into<String>,
        seconds: f64,
        peak: f64,
    ) -> Self {
        Self {
            outcome: SoundOutcome::Inconclusive {
                reason: reason.into(),
            },
            seconds: Some(seconds),
            peak: Some(peak),
            original: None,
            enhanced: None,
        }
    }
}

/// 按十进制最近偶数舍入到指定小数位（与 C++ `std::to_chars(..., fixed, digits)` 口径一致）。
pub fn round_decimal(value: f64, digits: usize) -> f64 {
    if !value.is_finite() {
        return value;
    }
    let formatted = format!("{value:.digits$}");
    let parsed = formatted.parse::<f64>().unwrap_or(value);
    if parsed == 0.0 { 0.0 } else { parsed }
}

/// 从磁盘路径读取参考音效 WAV。路径为空或非普通文件时返回 `Ok(None)`。
pub fn load_reference_wav_path(path: &Path) -> Result<Option<Pcm>, SoundError> {
    if path.as_os_str().is_empty() || !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|_| SoundError::format("Cannot open WAV reference"))?;
    load_reference_wav_bytes(&bytes).map(Some)
}

/// 从 WAV 字节解析 16 位 PCM 参考音效（单声道或双声道，8～192 kHz，0.15～3 秒，非静音）。
pub fn load_reference_wav_bytes(bytes: &[u8]) -> Result<Pcm, SoundError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(SoundError::format("file does not start with RIFF id"));
    }
    let riff_declared = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let riff_end = bytes.len().min(8usize.saturating_add(riff_declared));

    let mut fmt_info: Option<(u16, u16, u32, u16)> = None;
    let mut data_slice: Option<(usize, usize)> = None;
    let mut offset = 12usize;

    while offset + 8 <= riff_end {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let body_start = offset + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());

        if id == b"fmt " && fmt_info.is_none() {
            if size < 16 || body_start + 16 > bytes.len() {
                return Err(SoundError::format("fmt chunk and/or data chunk missing"));
            }
            let format_tag = u16::from_le_bytes(bytes[body_start..body_start + 2].try_into().unwrap());
            let channels = u16::from_le_bytes(bytes[body_start + 2..body_start + 4].try_into().unwrap());
            let sample_rate =
                u32::from_le_bytes(bytes[body_start + 4..body_start + 8].try_into().unwrap());
            let bits_per_sample =
                u16::from_le_bytes(bytes[body_start + 14..body_start + 16].try_into().unwrap());
            fmt_info = Some((format_tag, channels, sample_rate, bits_per_sample));
        } else if id == b"data" && data_slice.is_none() {
            data_slice = Some((body_start, size.min(body_end - body_start)));
        }

        // RIFF 子块按偶数字节对齐，奇数长度后跟 1 字节填充。
        let padded = size.saturating_add(size & 1);
        offset = match body_start.checked_add(padded) {
            Some(next) if next > offset => next,
            _ => break,
        };
    }

    let (format_tag, channels, sample_rate, bits_per_sample) =
        fmt_info.ok_or_else(|| SoundError::format("fmt chunk and/or data chunk missing"))?;
    if format_tag != 1 {
        return Err(SoundError::format(format!("unknown format: {format_tag}")));
    }
    if bits_per_sample != 16
        || !(1..=2).contains(&channels)
        || !(8_000..=192_000).contains(&sample_rate)
    {
        return Err(SoundError::value(
            "参考音效需为16位PCM WAV，单声道或双声道",
        ));
    }

    let (data_start, data_len) =
        data_slice.ok_or_else(|| SoundError::format("fmt chunk and/or data chunk missing"))?;
    let frame_bytes = channels as usize * 2;
    let frames = data_len / frame_bytes;
    let seconds = frames as f64 / sample_rate as f64;
    if !(0.15..=3.0).contains(&seconds) {
        return Err(SoundError::value("参考音效需截取0.15至3秒的闪光音效"));
    }

    let expected_bytes = frames * frame_bytes;
    let available = bytes.len().saturating_sub(data_start).min(expected_bytes);
    if available % frame_bytes != 0 {
        return Err(SoundError::value("Invalid WAV sample count"));
    }
    let raw = &bytes[data_start..data_start + available];
    let mut samples = Vec::with_capacity(available / 2);
    let mut peak = 0.0_f32;
    for chunk in raw.chunks_exact(2) {
        let word = i16::from_le_bytes([chunk[0], chunk[1]]);
        let sample = word as f32 / 32_768.0_f32;
        peak = peak.max(sample.abs());
        samples.push(sample);
    }
    if peak < 0.001_f32 {
        return Err(SoundError::value("参考音效为静音"));
    }

    Ok(Pcm {
        sample_rate,
        channels: channels as u32,
        samples,
    })
}

/// 缓存 256 点复数正向 FFT 计划（只读、线程安全）。
fn fft_256() -> &'static Arc<dyn Fft<f64>> {
    static PLAN: OnceLock<Arc<dyn Fft<f64>>> = OnceLock::new();
    PLAN.get_or_init(|| FftPlanner::<f64>::new().plan_fft_forward(FRAME_LEN))
}

/// 缓存 256 点对称汉宁窗系数（附录 B.4）。
fn hanning_256() -> &'static [f64; FRAME_LEN] {
    static WINDOW: OnceLock<[f64; FRAME_LEN]> = OnceLock::new();
    WINDOW.get_or_init(|| {
        let mut values = [0.0_f64; FRAME_LEN];
        for (i, slot) in values.iter_mut().enumerate() {
            // 与归档版公式 `0.5 + 0.5 * cos(pi * (1 - 256 + 2 * i) / 255)` 逐点一致。
            *slot = 0.5 + 0.5 * (PI * (2 * i as i32 - 255) as f64 / 255.0).cos();
        }
        values
    })
}

/// 按附录 B.4 计算音频的 8 kHz 频谱特征矩阵（每帧 126 维，各声道独立提取后求均值）。
pub fn spectral_features(pcm: &Pcm) -> Result<SpectralFeatures, SoundError> {
    if pcm.sample_rate == 0 || pcm.channels == 0 {
        return Err(SoundError::value("Invalid audio format"));
    }
    let channels = pcm.channels as usize;
    if !pcm.samples.len().is_multiple_of(channels) {
        return Err(SoundError::value("Invalid audio format"));
    }
    let frames = pcm.frames();
    let count = points(frames, pcm.sample_rate);
    if count < FRAME_LEN {
        return Err(SoundError::value("音频长度不足"));
    }

    let rows = (count - FRAME_LEN) / HOP_LEN + 1;
    let hanning = hanning_256();
    let fft = fft_256();
    let mut combined = vec![0.0_f32; rows * FEATURE_BINS];
    let mut resampled = vec![0.0_f64; count];
    let mut spectrum = [Complex64::new(0.0, 0.0); FRAME_LEN];
    let mut scratch = vec![Complex64::new(0.0, 0.0); fft.get_inplace_scratch_len()];

    for channel in 0..channels {
        // 1. 线性插值重采样到 8000 Hz；越界取最后一个样本，不加低通（附录 B.4）。
        for (i, dst) in resampled.iter_mut().enumerate() {
            let position = (i as f64) * (pcm.sample_rate as f64) / (TARGET_SAMPLE_RATE as f64);
            let first = (position as usize).min(frames - 1);
            let last = (first + 1).min(frames - 1);
            let value = pcm.samples[first * channels + channel] as f64;
            let next = pcm.samples[last * channels + channel] as f64;
            *dst = value + (position - first as f64) * (next - value);
        }

        // 2-5. 加对称汉宁窗、256 点实数输入 FFT、取 3..=128 频点对数幅值并零均值 L2 归一化。
        for row in 0..rows {
            let base = row * HOP_LEN;
            for i in 0..FRAME_LEN {
                spectrum[i] = Complex64::new(resampled[base + i] * hanning[i], 0.0);
            }
            fft.process_with_scratch(&mut spectrum, &mut scratch);

            let mut values = [0.0_f64; FEATURE_BINS];
            let mut mean = 0.0_f64;
            for bin in FIRST_BIN..=LAST_BIN {
                let c = spectrum[bin];
                let v = (c.re.hypot(c.im) * 20.0).ln_1p();
                values[bin - FIRST_BIN] = v;
                mean += v;
            }
            mean /= FEATURE_BINS as f64;

            let mut squared = 0.0_f64;
            for v in &mut values {
                *v -= mean;
                squared += *v * *v;
            }
            let norm = squared.sqrt().max(1e-8);
            let row_out = &mut combined[row * FEATURE_BINS..(row + 1) * FEATURE_BINS];
            for (dst, &v) in row_out.iter_mut().zip(values.iter()) {
                *dst += (v / norm) as f32;
            }
        }
    }

    // 6. 各声道特征求均值，避免反相波形在时域抵消；之后不再重新归一化。
    let scale = 1.0_f32 / (channels as f32);
    for value in &mut combined {
        *value *= scale;
    }

    Ok(SpectralFeatures {
        rows,
        cols: FEATURE_BINS,
        values: combined,
    })
}

/// 在预计算特征上滑窗匹配，返回全程最高分与最早偏移（秒，步长 0.01 秒）。
pub fn match_features(
    actual: &SpectralFeatures,
    reference: &SpectralFeatures,
) -> Result<MatchScore, SoundError> {
    if actual.cols != FEATURE_BINS || reference.cols != FEATURE_BINS || reference.rows == 0 {
        return Err(SoundError::value("Invalid audio format"));
    }
    if actual.rows < reference.rows {
        return Err(SoundError::value("窗口短于参考音效"));
    }

    let ref_rows = reference.rows;
    let ref_len = ref_rows * FEATURE_BINS;
    let max_offset = actual.rows - ref_rows;
    let mut best_score = f64::NEG_INFINITY;
    let mut best_row = 0usize;

    for row in 0..=max_offset {
        let slice = &actual.values[row * FEATURE_BINS..row * FEATURE_BINS + ref_len];
        let mut dot = 0.0_f64;
        for (&a, &r) in slice.iter().zip(reference.values.iter()) {
            dot += (a as f64) * (r as f64);
        }
        let score = dot / (ref_rows as f64);
        // 严格大于，确保并列时保留最早位置（附录 B.4）。
        if score > best_score {
            best_score = score;
            best_row = row;
        }
    }

    Ok(MatchScore {
        score: best_score,
        offset_seconds: (best_row as f64) * 0.01,
    })
}

/// 直接对两段 PCM 计算滑窗匹配分数与位置（附录 B.4）。
pub fn template_score(actual: &Pcm, reference: &Pcm) -> Result<MatchScore, SoundError> {
    let actual_features = spectral_features(actual)?;
    let ref_features = spectral_features(reference)?;
    match_features(&actual_features, &ref_features)
}

/// 向负无穷取整的整数除法（对应附录 B.4 裁剪公式中的 `⌊...⌋`）。
fn floor_div(numerator: i128, denominator: i128) -> i128 {
    numerator.div_euclid(denominator)
}

/// 使用内置双参考音效评估一次遭遇音频窗口（附录 B.1、B.4、B.5）。
pub fn evaluate_window_builtin(
    packets: &[AudioPacket<'_>],
    request: WindowRequest<'_>,
) -> WindowEvaluation {
    evaluate_window(packets, request, Some(builtin_references()))
}

/// 评估一次遭遇音频窗口（附录 B.1、B.4、B.5）。
///
/// - 判定使用未舍入的增强版参考音效（`enhanced`）分数 `>= 0.25`。
/// - 同时计算并返回原版参考音效（`original`）分数供复核。
/// - 满足附录 B.5 任一不完整条件时返回 `SoundOutcome::Inconclusive { reason }`，
///   仅当窗口比计划短于 0.15 秒以上但已听到闪光音效时保留 `SoundOutcome::Heard`。
pub fn evaluate_window(
    packets: &[AudioPacket<'_>],
    request: WindowRequest<'_>,
    references: Option<&ReferenceTemplates>,
) -> WindowEvaluation {
    if let Some(failure) = request.failure.filter(|msg| !msg.is_empty()) {
        return WindowEvaluation::inconclusive(failure);
    }

    let mut selected = Vec::new();
    for packet in packets {
        if packet.sample_rate == 0
            || packet.channels == 0
            || packet.samples.len() % packet.channels as usize != 0
        {
            return WindowEvaluation::inconclusive("音频格式无效");
        }
        let Some(end_ns) = packet.end_ns() else {
            return WindowEvaluation::inconclusive("音频时间戳溢出");
        };
        if packet.timestamp_ns < request.end_ns && end_ns > request.start_ns {
            selected.push((*packet, end_ns));
        }
    }

    if selected.is_empty() {
        return WindowEvaluation::inconclusive("窗口内没有音频数据");
    }

    let first_rate = selected[0].0.sample_rate;
    let first_channels = selected[0].0.channels;
    let mut prior_end: Option<i64> = None;
    let mut covered_start: Option<i64> = None;
    let mut samples = Vec::new();

    for (packet, end_ns) in selected {
        if packet.skipped > 0 {
            return WindowEvaluation::inconclusive("读取落后，音频块已被缓存淘汰");
        }
        if packet.discontinuity {
            return WindowEvaluation::inconclusive("音频采集端报告数据不连续");
        }
        if packet.timestamp_error {
            return WindowEvaluation::inconclusive("音频采集端报告时间戳不可靠");
        }
        if packet.sample_rate != first_rate || packet.channels != first_channels {
            return WindowEvaluation::inconclusive("音频格式变化");
        }
        if let Some(prev_end) = prior_end
            && (packet.timestamp_ns as i128 - prev_end as i128).abs() > MAX_PACKET_GAP_NS as i128
        {
            return WindowEvaluation::inconclusive("音频时间不连续");
        }

        prior_end = Some(end_ns);
        covered_start.get_or_insert(packet.timestamp_ns);

        samples.extend_from_slice(packet.clipped(request.start_ns, request.end_ns));
    }

    let covered_start = covered_start.unwrap();
    let covered_end = prior_end.unwrap();
    if (covered_start as i128) > (request.start_ns as i128 + MAX_EDGE_MISSING_NS as i128)
        || (covered_end as i128) < (request.end_ns as i128 - MAX_EDGE_MISSING_NS as i128)
        || samples.is_empty()
    {
        return WindowEvaluation::inconclusive("音频未覆盖完整遭遇窗口");
    }

    let Some(peak) = peak_of(&samples) else {
        return WindowEvaluation::inconclusive("音频样本无效");
    };

    let pcm = Pcm {
        sample_rate: first_rate,
        channels: first_channels,
        samples,
    };
    let seconds = pcm.frames() as f64 / pcm.sample_rate as f64;
    let peak_f64 = peak as f64;

    if too_quiet(peak) {
        return WindowEvaluation::inconclusive_with_metrics(TOO_QUIET, seconds, peak_f64);
    }

    let Some(refs) = references else {
        return WindowEvaluation::inconclusive_with_metrics(
            "缺少已确认的闪光参考音效",
            seconds,
            peak_f64,
        );
    };

    let actual_features = match spectral_features(&pcm) {
        Ok(features) => features,
        Err(err) => {
            return WindowEvaluation::inconclusive_with_metrics(err.message, seconds, peak_f64);
        }
    };
    let original = match match_features(&actual_features, &refs.original) {
        Ok(score) => score,
        Err(err) => {
            return WindowEvaluation::inconclusive_with_metrics(err.message, seconds, peak_f64);
        }
    };
    let enhanced = match match_features(&actual_features, &refs.enhanced) {
        Ok(score) => score,
        Err(err) => {
            return WindowEvaluation::inconclusive_with_metrics(err.message, seconds, peak_f64);
        }
    };

    // 附录 B.1/B.5：判定用未舍入的 enhanced 分数 >= 0.25。
    // 窗口比计划短了超过 0.15 秒且没有听到时判为“没听清”；已经听到的保留“听到”。
    let outcome = if enhanced.score >= SHINY_ENHANCED_THRESHOLD {
        SoundOutcome::Heard
    } else if let Some(planned_ns) = request.planned_duration_ns {
        let actual_ns = (request.end_ns as i128 - request.start_ns as i128).max(0);
        let shortfall_ns = (planned_ns as i128 - actual_ns).max(0);
        if shortfall_ns > MAX_PLAN_SHORTFALL_NS as i128 {
            SoundOutcome::Inconclusive {
                reason: "提前截止，未覆盖计划音频窗口".into(),
            }
        } else {
            SoundOutcome::NotHeard
        }
    } else {
        SoundOutcome::NotHeard
    };

    WindowEvaluation {
        outcome,
        seconds: Some(seconds),
        peak: Some(peak_f64),
        original: Some(original),
        enhanced: Some(enhanced),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content_digest, hex};

    #[test]
    fn builtin_reference_wavs_match_appendix_b7_sha256_and_shape() {
        assert_eq!(ORIGINAL_REFERENCE_WAV.len(), 148_268);
        assert_eq!(ENHANCED_REFERENCE_WAV.len(), 148_268);
        assert_eq!(
            hex(&content_digest(ORIGINAL_REFERENCE_WAV)),
            ORIGINAL_REFERENCE_SHA256
        );
        assert_eq!(
            hex(&content_digest(ENHANCED_REFERENCE_WAV)),
            ENHANCED_REFERENCE_SHA256
        );

        let refs = builtin_references();
        assert_eq!(refs.original.rows, 75);
        assert_eq!(refs.original.cols, FEATURE_BINS);
        assert_eq!(refs.enhanced.rows, 75);
        assert_eq!(refs.enhanced.cols, FEATURE_BINS);
    }

    #[test]
    fn decision_uses_unrounded_enhanced_threshold_0_25() {
        // 构造一个刚好在 0.25 边界两侧的场景：用内置 enhanced 与噪声混合，二分定位未舍入分数
        // 分别落在 (0.24995, 0.25) 与 [0.25, 0.25005) 内，验证四舍五入为 0.2500 时不会误判。
        let enhanced_pcm = load_reference_wav_bytes(ENHANCED_REFERENCE_WAV).unwrap();
        let refs = builtin_references();

        // 确定性伪随机噪声，与参考音效同长。
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut noise = Vec::with_capacity(enhanced_pcm.samples.len());
        for _ in 0..enhanced_pcm.samples.len() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let u = ((state >> 33) as f32) / (u32::MAX as f32 / 2.0) - 1.0;
            noise.push(u * 0.5);
        }

        let eval_mix = |alpha: f32| -> WindowEvaluation {
            let mixed: Vec<f32> = enhanced_pcm
                .samples
                .iter()
                .zip(noise.iter())
                .map(|(&s, &n)| s * alpha + n * (1.0 - alpha))
                .collect();
            let packet = AudioPacket {
                timestamp_ns: 1_000_000_000,
                sample_rate: enhanced_pcm.sample_rate,
                channels: enhanced_pcm.channels,
                samples: &mixed,
                skipped: 0,
                discontinuity: false,
                timestamp_error: false,
                silent: false,
            };
            evaluate_window(
                &[packet],
                WindowRequest {
                    start_ns: 1_000_000_000,
                    end_ns: 1_772_000_000,
                    planned_duration_ns: None,
                    failure: None,
                },
                Some(refs),
            )
        };

        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            let score = eval_mix(mid).enhanced.unwrap().score;
            if score < SHINY_ENHANCED_THRESHOLD {
                lo = mid;
            } else {
                hi = mid;
            }
        }

        let below = eval_mix(lo);
        let below_score = below.enhanced.unwrap().score;
        assert!(below_score < SHINY_ENHANCED_THRESHOLD, "below={below_score}");
        assert_eq!(round_decimal(below_score, 4), 0.25);
        assert_eq!(below.outcome, SoundOutcome::NotHeard);

        let above = eval_mix(hi);
        let above_score = above.enhanced.unwrap().score;
        assert!(above_score >= SHINY_ENHANCED_THRESHOLD, "above={above_score}");
        assert_eq!(round_decimal(above_score, 4), 0.25);
        assert_eq!(above.outcome, SoundOutcome::Heard);
    }
}
