//! 声音判闪：录音设备由 `audio_hub` 持续采集，打分在后台线程完成，流程线程只取结论（AUT.1）。
use audio_hub::{
    AudioBackend, AudioBuffer, AudioCapture, AudioStatus, CaptureConfig, WindowSnapshot,
};
use frlg_automation::{
    flow::Listening,
    sound::{AudioPacket, SoundOutcome, WindowEvaluation, WindowRequest, evaluate_window_builtin},
};
use std::{
    cell::RefCell,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::Duration,
};

const SECOND: u64 = 1_000_000_000;
/// 两次检查新声音的间隔。
const STEP: Duration = Duration::from_millis(100);
/// 边听边判时每次回看的长度。参考音效长 0.77 秒，余下的留给检查间隔和打分耗时。
const RECENT_NS: u64 = SECOND * 3 / 2;
/// 监听结束后等最后一块声音到达的期限。正常几十毫秒内就到，超过即按“没听清”处理。
/// 出场后至少有 3 秒固定等待，到期仍赶得上投球之前（AUT.1）。
const TAIL_NS: u64 = SECOND;

/// 一次运行选定的录音设备。采集贯穿整次运行，断开后由 `audio_hub` 自动重连，下一轮即可恢复。
///
/// 析构会等采集线程退出，驱动卡住时可能要几秒，所以由运行关卡持有，在手柄归中之后才释放（SPEC-LOCK）。
pub(super) struct Sound {
    buffer: Arc<AudioBuffer>,
    capture: Result<AudioCapture, String>,
    task: RefCell<Option<Task>>,
    /// 后台判断用的时钟，单位纳秒，与视频同一原点。
    clock: fn() -> u64,
}

impl Sound {
    /// 开始从 `device` 采集。立即返回，设备打不开也不妨碍运行，每轮按“没听清”写明原因。
    pub(super) fn open(backend: Option<Arc<dyn AudioBackend>>, device: &str) -> Self {
        let capture = backend
            .ok_or_else(|| "此系统不支持录音".to_owned())
            .and_then(|backend| {
                AudioCapture::start(backend, CaptureConfig::new(device)).map_err(|e| e.to_string())
            });
        Self {
            buffer: match &capture {
                Ok(capture) => capture.buffer(),
                Err(_) => Arc::default(),
            },
            capture,
            task: RefCell::default(),
            clock: video_hub::monotonic_ns,
        }
    }

    /// 测试用：一直没有结论的录音设备。
    #[cfg(test)]
    pub(super) fn undecided(backend: Arc<dyn AudioBackend>) -> Self {
        Self {
            clock: || 0,
            ..Self::open(Some(backend), "mic")
        }
    }

    /// 在后台判断 `from` 到 `until`（与视频同一原点）这一段，取代上一段。
    pub(super) fn listen(&self, from: Duration, until: Duration) {
        let task = Task::default();
        let shared = task.0.clone();
        let mut judge = Judge::new(from.as_nanos() as u64, until.as_nanos() as u64);
        if let Err(reason) = &self.capture {
            shared.set(Listening::Done(WindowEvaluation::unclear(reason)));
        } else {
            let (buffer, clock) = (self.buffer.clone(), self.clock);
            // 线程异常退出或没能创建时也要给出结论，否则流程会一直等在投球之前。
            let finish = Finish(shared);
            let _ = thread::Builder::new()
                .name("frlg-sound".into())
                .spawn(move || {
                    while !finish.0.cancelled() {
                        let progress = judge.step(&buffer, clock());
                        let done = matches!(progress, Listening::Done(_));
                        finish.0.set(progress);
                        if done {
                            break;
                        }
                        finish.0.pause();
                    }
                });
        }
        self.task.replace(Some(task));
    }

    pub(super) fn heard(&self) -> Listening {
        match &*self.task.borrow() {
            Some(task) => task.0.state.lock().unwrap().0.clone(),
            None => Listening::Done(WindowEvaluation::unclear("没有开始监听")),
        }
    }
}

/// 流程持有的一段监听。换到下一段或运行结束时取消后台线程，不等它退出。
#[derive(Default)]
struct Task(Arc<Shared>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().1 = true;
        self.0.wake.notify_all();
    }
}

struct Shared {
    /// 进展，以及是否已经取消。
    state: Mutex<(Listening, bool)>,
    wake: Condvar,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            state: Mutex::new((Listening::Pending, false)),
            wake: Condvar::new(),
        }
    }
}

impl Shared {
    fn set(&self, progress: Listening) {
        self.state.lock().unwrap().0 = progress;
    }

    fn cancelled(&self) -> bool {
        self.state.lock().unwrap().1
    }

    fn pause(&self) {
        let state = self.state.lock().unwrap();
        let _ = self
            .wake
            .wait_timeout_while(state, STEP, |(_, cancelled)| !*cancelled)
            .unwrap();
    }
}

struct Finish(Arc<Shared>);

impl Drop for Finish {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        let mut result = WindowEvaluation::unclear("声音判断线程异常结束");
        match state.0 {
            Listening::Done(_) => return,
            // 已经听到的不因后来的异常作废。
            Listening::Shiny => result.outcome = SoundOutcome::Heard,
            Listening::Pending => {}
        }
        state.0 = Listening::Done(result);
    }
}

/// 一段声音的判断过程，时刻均为纳秒。时间由调用方给出，不读时钟。
struct Judge {
    from: u64,
    until: u64,
    /// 边听边判到了哪里，`None` 表示还没有看过。
    checked: Option<u64>,
    /// 提前听到闪光时的结果。
    heard: Option<WindowEvaluation>,
}

impl Judge {
    fn new(from: u64, until: u64) -> Self {
        Self {
            from,
            until,
            checked: None,
            heard: None,
        }
    }

    // SPEC-FRLG：边听边判只认“听到”，其余结论等听完整段。中途断开过的一段不能断定没有出闪，
    // 但断开前后完整听到的音效仍然算数。
    fn step(&mut self, buffer: &AudioBuffer, now: u64) -> Listening {
        let arrived = || {
            !buffer
                .snapshot_window(self.until, u64::MAX)
                .blocks
                .is_empty()
        };
        if now >= self.until && (arrived() || now >= self.until + TAIL_NS) {
            let window = buffer.snapshot_window(self.from, self.until);
            let whole = evaluate(&window, self.from, self.until, failure(&window));
            return Listening::Done(match self.heard.take() {
                Some(heard) if whole.outcome != SoundOutcome::Heard => heard,
                _ => whole,
            });
        }
        if self.heard.is_none() {
            let window = buffer.snapshot_window(self.from, self.until);
            let end = window.blocks.last().map_or(0, |block| block.end_ns());
            let end = end.min(self.until);
            // 认出名字之前的声音第一次一起看，之后只看新到的一小段，打分耗时因此不随窗口变长。
            let start = self
                .checked
                .map_or(self.from, |_| self.from.max(end.saturating_sub(RECENT_NS)));
            if end > self.checked.unwrap_or(self.from) {
                self.checked = Some(end);
                let mut part = evaluate(&window, start, end, None);
                if part.outcome == SoundOutcome::Heard {
                    // 位置改为相对整段的开头，与听完整段时的口径一致。
                    let skipped = (start - self.from) as f64 / SECOND as f64;
                    for score in [&mut part.original, &mut part.enhanced]
                        .into_iter()
                        .flatten()
                    {
                        score.offset_seconds += skipped;
                    }
                    self.heard = Some(part);
                }
            }
        }
        if self.heard.is_some() {
            Listening::Shiny
        } else {
            Listening::Pending
        }
    }
}

// 附录 B.5：读取失败的原因。期间没有故障记录但一块声音也没有时，按设备当前的状态说明。
fn failure(window: &WindowSnapshot) -> Option<String> {
    let reason = window.first_fault_reason().map(str::to_owned);
    reason.or_else(|| match &window.status {
        _ if !window.blocks.is_empty() => None,
        AudioStatus::Reconnecting { last_error, .. } => Some(last_error.clone()),
        AudioStatus::Connecting { .. } => Some("录音设备还没有接通".into()),
        _ => None,
    })
}

fn evaluate(
    window: &WindowSnapshot,
    from: u64,
    until: u64,
    failure: Option<String>,
) -> WindowEvaluation {
    let packets: Vec<_> = window
        .blocks
        .iter()
        .map(|block| AudioPacket {
            timestamp_ns: block.timestamp_ns as i64,
            sample_rate: block.sample_rate,
            channels: block.channels,
            samples: &block.samples,
            skipped: 0,
            discontinuity: block.discontinuity,
            timestamp_error: block.timestamp_error,
            silent: block.silent,
        })
        .collect();
    let request = WindowRequest {
        start_ns: from as i64,
        end_ns: until as i64,
        planned_duration_ns: None,
        failure: failure.as_deref(),
    };
    evaluate_window_builtin(&packets, request)
}

/// 测试用：总是打不开的录音设备。
#[cfg(test)]
pub(super) struct NoDevice;

#[cfg(test)]
impl AudioBackend for NoDevice {
    fn list_devices(&self) -> Result<Vec<audio_hub::AudioDeviceInfo>, audio_hub::AudioError> {
        Ok(Vec::new())
    }

    fn open_stream(
        &self,
        _: &str,
        _: &dyn audio_hub::AudioClock,
    ) -> Result<Box<dyn audio_hub::AudioStream>, audio_hub::AudioError> {
        Err(audio_hub::AudioError::DeviceRemoved(
            "找不到录音设备".into(),
        ))
    }
}

#[cfg(test)]
mod tests;
