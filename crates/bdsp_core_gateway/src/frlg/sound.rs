//! 声音判闪：录音设备由 `audio_hub` 持续采集，打分在后台线程完成，流程线程只取结论（AUT.1）。
use audio_hub::{
    AudioBackend, AudioBuffer, AudioCapture, AudioStatus, CaptureConfig, WindowSnapshot,
};
use frlg_automation::{
    flow::Listening,
    sound::{
        AudioPacket, MAX_EDGE_MISSING_NS, MAX_PACKET_GAP_NS, SoundOutcome, TOO_QUIET,
        WindowEvaluation, WindowRequest, evaluate_window_builtin, only_silence,
    },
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
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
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
            clock: Arc::new(video_hub::monotonic_ns),
        }
    }

    /// 测试用：录音看上去一直正常，但始终没有结论。
    #[cfg(test)]
    pub(super) fn undecided(backend: Arc<dyn AudioBackend>) -> Self {
        Self::frozen(backend, Arc::default(), 0)
    }

    /// 测试用：缓存里已经录到 `buffer` 的内容，时钟停在 `now`（纳秒），因此不会听完。
    #[cfg(test)]
    pub(super) fn frozen(
        backend: Arc<dyn AudioBackend>,
        buffer: Arc<AudioBuffer>,
        now: u64,
    ) -> Self {
        Self {
            clock: Arc::new(move || now),
            buffer,
            ..Self::open(Some(backend), "mic")
        }
    }

    /// 在后台判断 `from` 到 `until`（与视频同一原点）这一段，取代上一段。
    pub(super) fn listen(&self, from: Duration, until: Duration) {
        let (from, until) = (from.as_nanos() as u64, until.as_nanos() as u64);
        let task = Task {
            shared: Arc::default(),
            from,
            until,
        };
        let shared = task.shared.clone();
        let mut judge = Judge::new(from, until);
        if let Err(reason) = &self.capture {
            shared.set(Listening::Done(WindowEvaluation::unclear(reason)));
        } else {
            let (buffer, clock) = (self.buffer.clone(), self.clock.clone());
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

    /// 查看进展，不等待。还没有结论时顺带看一眼录音是否完整，不经过后台线程，打分再慢也不耽误。
    pub(super) fn heard(&self) -> Listening {
        self.look(broken)
    }

    /// SPEC-FRLG：到原定的出场时刻问一次，此刻是否已经确定得不出“没听到”。返回 `true` 的一段，
    /// 出场键会在原时刻按下，之后即使恢复了声音也只记没听清或听到。
    ///
    /// 一直静音只在这里算数。途中查看时不算，否则开头安静一会儿的正常录音也会被判坏。
    pub(super) fn lost(&self) -> bool {
        self.look(spoiled).lost()
    }

    fn look(&self, check: fn(&WindowSnapshot, u64, u64) -> Option<String>) -> Listening {
        let task = self.task.borrow();
        let Some(task) = &*task else {
            return Listening::Done(WindowEvaluation::unclear("没有开始监听"));
        };
        let progress = task.shared.progress();
        if progress != Listening::Pending {
            return progress;
        }
        let window = self.buffer.snapshot_window(task.from, task.until);
        match check(&window, task.from, (self.clock)().min(task.until)) {
            Some(reason) => task.shared.spoil(reason),
            None => progress,
        }
    }
}

/// 流程持有的一段监听。换到下一段或运行结束时取消后台线程，不等它退出。
struct Task {
    shared: Arc<Shared>,
    from: u64,
    until: u64,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().1 = true;
        self.shared.wake.notify_all();
    }
}

struct Shared {
    /// 进展，是否已经取消，以及录音不完整的原因。
    state: Mutex<(Listening, bool, Option<String>)>,
    wake: Condvar,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            state: Mutex::new((Listening::Pending, false, None)),
            wake: Condvar::new(),
        }
    }
}

impl Shared {
    fn progress(&self) -> Listening {
        self.state.lock().unwrap().0.clone()
    }

    // SPEC-FRLG：报告过录音不完整，出场键就可能已经按下并切断音效，之后补齐了数据也不能说“没听到”。
    fn set(&self, mut progress: Listening) {
        let mut state = self.state.lock().unwrap();
        if let Some(reason) = &state.2 {
            match &mut progress {
                Listening::Pending => progress = Listening::Lost,
                Listening::Done(result) if result.outcome == SoundOutcome::NotHeard => {
                    result.outcome = SoundOutcome::Inconclusive {
                        reason: reason.clone(),
                    };
                }
                _ => {}
            }
        }
        state.0 = progress;
    }

    // 记下录音不完整的原因。同时已经有了结论的以结论为准。
    fn spoil(&self, reason: String) -> Listening {
        let mut state = self.state.lock().unwrap();
        if state.0 == Listening::Pending {
            state.0 = Listening::Lost;
            state.2 = Some(reason);
        }
        state.0.clone()
    }

    fn cancelled(&self) -> bool {
        self.state.lock().unwrap().1
    }

    fn pause(&self) {
        let state = self.state.lock().unwrap();
        let _ = self
            .wake
            .wait_timeout_while(state, STEP, |(_, cancelled, _)| !*cancelled)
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
            Listening::Pending | Listening::Lost => {}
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
        // 此刻没有连着设备，之后接通也只会给出更晚的声音，不用再等期限。
        let offline = || {
            let status = buffer.snapshot_window(self.until, self.until).status;
            matches!(
                status,
                AudioStatus::Connecting { .. } | AudioStatus::Reconnecting { .. }
            )
        };
        if now >= self.until && (arrived() || offline() || now >= self.until + TAIL_NS) {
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

// SPEC-FRLG：原定的出场时刻 `now` 到了，录音是否已经确定得不出“没听到”，返回原因。只看缓存里已有的记录，
// 不打分也不等待。`broken` 的各条之外，从 `from` 起一直静音或音量过低也算：录音设备选错或被静音时，
// 之后几乎不会再有声音，推迟出场键只会白白丢掉时差这道判断。
// 音量下限和算法与听完整段时相同。已有的录音比参考音效（0.772 秒）还短时不判：这么短的录音听完也得不出
// “没听到”，同样说明不了一直静音。游走的监听从最近一次没看到战斗文字时开始，到原定时刻至少 1.05 秒，
// 虚拟设备上约 2 秒以上，够判断。
// 只看已经送到的录音，最后一小块里才出现的声音看不到。为它等待会推迟按键，所以不等。
fn spoiled(window: &WindowSnapshot, from: u64, now: u64) -> Option<String> {
    broken(window, from, now).or_else(|| {
        only_silence(&packets(window), from as i64, now as i64).then(|| TOO_QUIET.into())
    })
}

// SPEC-FRLG：到 `now` 为止的录音是否已经不完整，返回原因，途中随时可以查看。
// 以下任一条成立即是，与听完整段时判“没听清”的条件一致（附录 B.5）：
// 1. 这一段里断开、超时或读取失败过，或一块声音也没有而设备还没接通；
// 2. 采集端报告丢过数据或时间戳不可靠；
// 3. 开头缺了一截；
// 4. 两块之间有缺口，或格式变了；
// 5. 超过期限没有新的声音，例如驱动卡住。
fn broken(window: &WindowSnapshot, from: u64, now: u64) -> Option<String> {
    if let Some(reason) = failure(window) {
        return Some(reason);
    }
    let mut end = from;
    for (index, block) in window.blocks.iter().enumerate() {
        if block.discontinuity {
            return Some("音频采集端报告数据不连续".into());
        }
        if block.timestamp_error {
            return Some("音频采集端报告时间戳不可靠".into());
        }
        let first = &window.blocks[0];
        if (block.sample_rate, block.channels) != (first.sample_rate, first.channels) {
            return Some("音频格式变化".into());
        }
        if index == 0 {
            if block.timestamp_ns > from + MAX_EDGE_MISSING_NS as u64 {
                return Some("音频未覆盖完整遭遇窗口".into());
            }
        } else if block.timestamp_ns.abs_diff(end) > MAX_PACKET_GAP_NS as u64 {
            return Some("音频时间不连续".into());
        }
        end = block.end_ns();
    }
    (now > end + TAIL_NS).then(|| "录音设备没有给出声音".into())
}

fn packets(window: &WindowSnapshot) -> Vec<AudioPacket<'_>> {
    let blocks = window.blocks.iter();
    blocks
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
        .collect()
}

fn evaluate(
    window: &WindowSnapshot,
    from: u64,
    until: u64,
    failure: Option<String>,
) -> WindowEvaluation {
    let request = WindowRequest {
        start_ns: from as i64,
        end_ns: until as i64,
        planned_duration_ns: None,
        failure: failure.as_deref(),
    };
    evaluate_window_builtin(&packets(window), request)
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
