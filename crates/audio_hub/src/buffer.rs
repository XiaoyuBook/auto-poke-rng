//! 线程安全的音频环形缓存与窗口快照读取。
//!
//! 至少保留最近 30 秒音频历史（默认 35 秒），超出时淘汰最旧块并允许读者通过游标感知丢块。

use crate::{
    AudioError, AudioLevel, AudioStatus, RawAudioPacket, compute_level, validate_block_params,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

/// 环形缓存强制保底时长（30 秒，单位纳秒）。
pub const MIN_RETENTION_NS: u64 = 30_000_000_000;

/// 默认缓存保留时长（35 秒，单位纳秒），为 30 秒以上长窗口留足尾部余量。
pub const DEFAULT_RETENTION_NS: u64 = 35_000_000_000;

/// 默认缓存基础字节下限（64 MiB）；高采样率或多声道格式按实际速率自动扩展以保底覆盖保留时长。
pub const DEFAULT_MAX_BYTES: usize = 64 * 1024 * 1024;

/// 默认缓存基础块数下限（8,192 块）；短块流按实际平均块时长自动扩展（受 `HARD_MAX_BLOCKS` 封顶）。
pub const DEFAULT_MAX_BLOCKS: usize = 8_192;

/// 极端碎片包的块数硬上限（262,144 块，足以支撑 0.2 ms 极短块保留 35 秒，同时防止单样本包元数据失控）。
pub const HARD_MAX_BLOCKS: usize = 262_144;

/// 环形缓存淘汰边界配置。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BufferLimits {
    /// 保留时长（纳秒）。构造缓存时强制不低于 [`MIN_RETENTION_NS`]（30 秒）。
    pub retention_ns: u64,
    /// 基础 PCM 样本字节下限；实际淘汰上限按当前音频格式动态向上保底以完整覆盖 `retention_ns`。
    pub max_bytes: usize,
    /// 基础缓存块数下限；实际淘汰上限按已缓存块的平均时长动态向上保底（不超过 [`HARD_MAX_BLOCKS`]）。
    pub max_blocks: usize,
}

impl BufferLimits {
    /// 规范化配置，强制执行至少保留 30 秒的保底约束。
    pub fn normalized(mut self) -> Self {
        self.retention_ns = self.retention_ns.max(MIN_RETENTION_NS);
        self
    }

    /// 计算在给定采样率与声道数下完整覆盖 `retention_ns` 所需的有效字节上限（含 1 块缓冲余量）。
    pub fn effective_max_bytes(
        &self,
        sample_rate: u32,
        channels: u32,
        extra_block_bytes: usize,
    ) -> usize {
        let retention_ns = self.retention_ns.max(MIN_RETENTION_NS) as u128;
        let bytes_per_sec =
            (sample_rate as u128) * (channels as u128) * (std::mem::size_of::<f32>() as u128);
        let required = (bytes_per_sec * retention_ns)
            .div_ceil(1_000_000_000)
            .saturating_add(extra_block_bytes as u128);
        let required_usize = required.min(usize::MAX as u128) as usize;
        self.max_bytes.max(required_usize)
    }

    /// 计算在给定平均块时长（纳秒）下完整覆盖 `retention_ns` 所需的有效块数上限（受 `HARD_MAX_BLOCKS` 封顶）。
    pub fn effective_max_blocks(&self, avg_block_duration_ns: u64) -> usize {
        let retention_ns = self.retention_ns.max(MIN_RETENTION_NS) as u128;
        let dur = avg_block_duration_ns.max(1) as u128;
        let required = retention_ns.div_ceil(dur).saturating_add(2);
        let required_usize = required.min(HARD_MAX_BLOCKS as u128) as usize;
        self.max_blocks.max(required_usize).min(HARD_MAX_BLOCKS)
    }
}

impl Default for BufferLimits {
    fn default() -> Self {
        Self {
            retention_ns: DEFAULT_RETENTION_NS,
            max_bytes: DEFAULT_MAX_BYTES,
            max_blocks: DEFAULT_MAX_BLOCKS,
        }
    }
}

/// 不可变共享音频块。
#[derive(Clone, Debug)]
pub struct AudioBlock {
    /// 所属连接代数（每次连接或重连成功后递增）。
    pub session_id: u64,
    /// 同会话内严格递增序号（从 1 开始）。
    pub sequence: u64,
    /// 块起点单调时间戳（纳秒，与视频共享原点）。
    pub timestamp_ns: u64,
    /// 块写入缓存时的单调时间戳（纳秒，与视频共享原点）。
    pub received_ns: u64,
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
    /// 交错 `f32` PCM 样本。
    pub samples: Vec<f32>,
}

impl AudioBlock {
    /// 返回本块包含的帧数。
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    /// 返回本块对应的音频帧时长（纳秒）。
    pub fn duration_ns(&self) -> u64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return 0;
        }
        let duration =
            (self.frames() as u128 * 1_000_000_000_u128) / (self.sample_rate as u128);
        duration.min(u64::MAX as u128) as u64
    }

    /// 返回本块末尾时间戳（纳秒）。
    pub fn end_ns(&self) -> u64 {
        self.timestamp_ns.saturating_add(self.duration_ns())
    }

    fn pcm_bytes(&self) -> usize {
        self.samples.len() * std::mem::size_of::<f32>()
    }
}

/// 按游标增量读取得到的单块结果，附带被缓存淘汰的块数。
#[derive(Clone, Debug)]
pub struct AudioRead {
    pub block: Arc<AudioBlock>,
    /// 本块之前因缓存淘汰而跳过未读的块数。
    pub skipped: u64,
}

/// 采集链路上的断开、超时或读取失败记录。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FaultEvent {
    /// 故障发生时的单调时间戳（纳秒）。
    pub at_ns: u64,
    /// 所属连接代数（连接前失败为 0）。
    pub session_id: u64,
    /// 可记录的人类可读原因。
    pub reason: String,
}

/// 指定时间窗口 `[start_ns, end_ns)` 的音频只读快照。
#[derive(Clone, Debug)]
pub struct WindowSnapshot {
    /// 与 `[start_ns, end_ns)` 相交的有序音频块。
    pub blocks: Vec<Arc<AudioBlock>>,
    /// 落在 `[start_ns, end_ns)` 期间的采集故障记录。
    pub faults: Vec<FaultEvent>,
    /// 读取快照时的采集状态。
    pub status: AudioStatus,
}

impl WindowSnapshot {
    /// 若窗口期间发生过采集断开/读取失败，返回第一条故障原因。
    pub fn first_fault_reason(&self) -> Option<&str> {
        self.faults.first().map(|f| f.reason.as_str())
    }
}

struct Inner {
    limits: BufferLimits,
    blocks: VecDeque<Arc<AudioBlock>>,
    faults: VecDeque<FaultEvent>,
    bytes: usize,
    total_duration_ns: u128,
    current_session_id: u64,
    session_sequence: u64,
    status: AudioStatus,
    status_version: u64,
    latest_level: Option<AudioLevel>,
}

/// 一写多读的线程安全音频缓存与状态中心。
pub struct AudioBuffer {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl AudioBuffer {
    /// 使用默认 35 秒上限创建缓存。
    pub fn new() -> Self {
        Self::with_limits(BufferLimits::default())
    }

    /// 按指定上限创建缓存；强制执行 `retention_ns >= MIN_RETENTION_NS`（30 秒）保底。
    pub fn with_limits(limits: BufferLimits) -> Self {
        Self {
            inner: Mutex::new(Inner {
                limits: limits.normalized(),
                blocks: VecDeque::new(),
                faults: VecDeque::new(),
                bytes: 0,
                total_duration_ns: 0,
                current_session_id: 0,
                session_sequence: 0,
                status: AudioStatus::Idle,
                status_version: 0,
                latest_level: None,
            }),
            changed: Condvar::new(),
        }
    }

    /// 返回当前采集状态与状态版本号。
    pub fn status(&self) -> AudioStatus {
        self.inner.lock().unwrap().status.clone()
    }

    /// 返回当前状态版本号，供等待状态变化使用。
    pub fn status_version(&self) -> u64 {
        self.inner.lock().unwrap().status_version
    }

    /// 等待状态满足给定谓词或超时。用于后台线程与测试无忙等、无竞态同步。
    pub fn wait_status<F>(&self, mut predicate: F, timeout: Duration) -> AudioStatus
    where
        F: FnMut(&AudioStatus) -> bool,
    {
        let guard = self.inner.lock().unwrap();
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, timeout, |inner| !predicate(&inner.status))
            .unwrap();
        guard.status.clone()
    }

    /// 等待首个或最新实时音量表读数就绪，最多等待 `timeout`。
    pub fn wait_level(&self, timeout: Duration) -> Option<AudioLevel> {
        let guard = self.inner.lock().unwrap();
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, timeout, |inner| inner.latest_level.is_none())
            .unwrap();
        guard.latest_level
    }

    /// 等待状态版本号变化，最多等待 `timeout`。用于后台线程与测试无忙等同步。
    pub fn wait_status_change(&self, since_version: u64, timeout: Duration) -> AudioStatus {
        let guard = self.inner.lock().unwrap();
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, timeout, |inner| inner.status_version == since_version)
            .unwrap();
        guard.status.clone()
    }

    /// 更新当前采集状态并唤醒等待方。
    pub fn set_status(&self, status: AudioStatus) {
        let mut inner = self.inner.lock().unwrap();
        if inner.status != status {
            inner.status = status;
            inner.status_version = inner.status_version.wrapping_add(1);
            self.changed.notify_all();
        }
    }

    /// 返回最近一次发布的实时音量表读数。
    pub fn latest_level(&self) -> Option<AudioLevel> {
        self.inner.lock().unwrap().latest_level
    }

    /// 返回当前缓存块数与总字节数。
    pub fn stats(&self) -> (usize, usize) {
        let inner = self.inner.lock().unwrap();
        (inner.blocks.len(), inner.bytes)
    }

    /// 记录一次采集故障（断开、超时、读取失败等），按保留窗口淘汰过期记录。
    pub fn record_fault(&self, at_ns: u64, session_id: u64, reason: impl Into<String>) {
        let mut inner = self.inner.lock().unwrap();
        let retention = inner.limits.retention_ns;
        inner.faults.push_back(FaultEvent {
            at_ns,
            session_id,
            reason: reason.into(),
        });
        while inner.faults.len() > 1
            && at_ns.saturating_sub(inner.faults.front().unwrap().at_ns) > retention
        {
            inner.faults.pop_front();
        }
        self.changed.notify_all();
    }

    /// 校验并发布一个音频块，按当前格式动态预算与保留时长淘汰最旧块（至少保留 30 秒）。
    ///
    /// 若样本中出现非有限数（NaN / Inf），自动归零清洗并将该块标记为 `discontinuity = true`，
    /// 避免坏数据被下游误当作正常音频。
    pub fn publish(
        &self,
        session_id: u64,
        mut raw: RawAudioPacket,
        received_ns: u64,
    ) -> Result<Arc<AudioBlock>, AudioError> {
        validate_block_params(raw.sample_rate, raw.channels, raw.samples.len())?;

        // 兜底清洗任意后端直接送入的非有限样本，同步置 discontinuity 通知下游。
        let mut had_non_finite = false;
        for sample in &mut raw.samples {
            if !sample.is_finite() {
                *sample = 0.0;
                had_non_finite = true;
            }
        }
        if had_non_finite {
            raw.discontinuity = true;
        }

        let mut inner = self.inner.lock().unwrap();
        if inner.current_session_id != session_id {
            inner.current_session_id = session_id;
            inner.session_sequence = 0;
        }
        inner.session_sequence += 1;
        let sequence = inner.session_sequence;
        let level = compute_level(
            session_id,
            sequence,
            &raw.samples,
            raw.silent,
            raw.discontinuity,
        );

        let block = Arc::new(AudioBlock {
            session_id,
            sequence,
            timestamp_ns: raw.timestamp_ns,
            received_ns,
            sample_rate: raw.sample_rate,
            channels: raw.channels,
            silent: raw.silent,
            discontinuity: raw.discontinuity,
            timestamp_error: raw.timestamp_error,
            samples: raw.samples,
        });

        let block_bytes = block.pcm_bytes();
        let block_duration = block.duration_ns() as u128;
        inner.bytes += block_bytes;
        inner.total_duration_ns += block_duration;
        inner.blocks.push_back(Arc::clone(&block));
        inner.latest_level = Some(level);

        // 按接收时间窗与当前格式动态预算淘汰最旧块，保证所有受支持格式与短块流都能保留至少 30 秒，
        // 同时避免个别 timestamp_error 块的异常时间戳误清整条历史。
        let limits = inner.limits;
        let effective_max_bytes =
            limits.effective_max_bytes(block.sample_rate, block.channels, block_bytes);
        while inner.blocks.len() > 1 {
            let avg_duration_ns =
                (inner.total_duration_ns / (inner.blocks.len() as u128)).max(1) as u64;
            let effective_max_blocks = limits.effective_max_blocks(avg_duration_ns);
            let front = inner.blocks.front().unwrap();
            let over_count = inner.blocks.len() > effective_max_blocks;
            let over_bytes = inner.bytes > effective_max_bytes;
            let over_time = received_ns.saturating_sub(front.received_ns) > limits.retention_ns;
            if !(over_count || over_bytes || over_time) {
                break;
            }
            let evicted = inner.blocks.pop_front().unwrap();
            inner.bytes -= evicted.pcm_bytes();
            inner.total_duration_ns = inner
                .total_duration_ns
                .saturating_sub(evicted.duration_ns() as u128);
        }

        // 同步清理已滑出保留窗口的旧故障记录。
        while inner.faults.len() > 1
            && received_ns.saturating_sub(inner.faults.front().unwrap().at_ns) > limits.retention_ns
        {
            inner.faults.pop_front();
        }

        self.changed.notify_all();
        Ok(block)
    }

    /// 按会话和序号游标非阻塞读取后续音频块，返回被淘汰跳过的块数。
    pub fn read_after(
        &self,
        session_id: u64,
        mut after_sequence: u64,
        max_blocks: usize,
    ) -> Vec<AudioRead> {
        if max_blocks == 0 {
            return Vec::new();
        }
        let inner = self.inner.lock().unwrap();
        let mut result = Vec::new();
        for block in &inner.blocks {
            if block.session_id != session_id || block.sequence <= after_sequence {
                continue;
            }
            let skipped = if after_sequence == 0 {
                0
            } else {
                block.sequence.saturating_sub(after_sequence + 1)
            };
            result.push(AudioRead {
                block: Arc::clone(block),
                skipped,
            });
            after_sequence = block.sequence;
            if result.len() >= max_blocks {
                break;
            }
        }
        result
    }

    /// 截取与 `[start_ns, end_ns)` 相交的全部已缓存音频块与该时间段内的故障记录。
    pub fn snapshot_window(&self, start_ns: u64, end_ns: u64) -> WindowSnapshot {
        let inner = self.inner.lock().unwrap();
        let blocks = inner
            .blocks
            .iter()
            .filter(|b| b.timestamp_ns < end_ns && b.end_ns() > start_ns)
            .cloned()
            .collect();
        let faults = inner
            .faults
            .iter()
            .filter(|f| f.at_ns >= start_ns && f.at_ns <= end_ns)
            .cloned()
            .collect();
        WindowSnapshot {
            blocks,
            faults,
            status: inner.status.clone(),
        }
    }
}

impl Default for AudioBuffer {
    fn default() -> Self {
        Self::new()
    }
}
