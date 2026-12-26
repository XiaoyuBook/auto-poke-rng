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

/// 默认缓存最大字节数（64 MiB，足以容纳 48～192 kHz 双声道 35 秒历史）。
pub const DEFAULT_MAX_BYTES: usize = 64 * 1024 * 1024;

/// 默认缓存最大块数（8,192 块；10 ms 一块时 35 秒约 3,500 块）。
pub const DEFAULT_MAX_BLOCKS: usize = 8_192;

/// 环形缓存淘汰边界配置。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BufferLimits {
    /// 保留时长（纳秒）。生产默认至少 30 秒。
    pub retention_ns: u64,
    /// 总 PCM 样本字节上限。
    pub max_bytes: usize,
    /// 最大缓存块数。
    pub max_blocks: usize,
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

    /// 返回本块末尾时间戳（纳秒）。
    pub fn end_ns(&self) -> u64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return self.timestamp_ns;
        }
        let duration =
            (self.frames() as u128 * 1_000_000_000_u128) / (self.sample_rate as u128);
        self.timestamp_ns.saturating_add(duration.min(u64::MAX as u128) as u64)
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

    /// 按指定上限创建缓存。
    pub fn with_limits(limits: BufferLimits) -> Self {
        Self {
            inner: Mutex::new(Inner {
                limits,
                blocks: VecDeque::new(),
                faults: VecDeque::new(),
                bytes: 0,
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

    /// 校验并发布一个音频块，按时长、字节与块数上限淘汰最旧块。
    pub fn publish(
        &self,
        session_id: u64,
        raw: RawAudioPacket,
        received_ns: u64,
    ) -> Result<Arc<AudioBlock>, AudioError> {
        validate_block_params(raw.sample_rate, raw.channels, raw.samples.len())?;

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

        inner.bytes += block.pcm_bytes();
        inner.blocks.push_back(Arc::clone(&block));
        inner.latest_level = Some(level);

        // 按接收时间窗淘汰最旧块，避免个别 timestamp_error 块的异常时间戳误清整条历史。
        let limits = inner.limits;
        while inner.blocks.len() > 1 {
            let front = inner.blocks.front().unwrap();
            let over_count = inner.blocks.len() > limits.max_blocks;
            let over_bytes = inner.bytes > limits.max_bytes;
            let over_time = received_ns.saturating_sub(front.received_ns) > limits.retention_ns;
            if !(over_count || over_bytes || over_time) {
                break;
            }
            let evicted = inner.blocks.pop_front().unwrap();
            inner.bytes -= evicted.pcm_bytes();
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
