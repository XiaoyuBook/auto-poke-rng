//! 动作时钟、可取消等待及共享视频帧读取。

use std::{fmt, sync::Arc, time::Duration};

use controller_port::{ControllerError, ControllerLease, SwitchButton, SwitchReport, WriteCheck};
use video_hub::{FrameHub, FrameWake, RawFrame, VideoError};
use vision_ops::pixel::{ImageView, PixelError, PixelFormat, Plane};

/// 动作使用的单调时钟。涉及视频时，原点须与 `RawFrame::captured_at_ms` 相同。
pub trait ActionClock: Send + Sync {
    /// 返回自共享单调原点起的整数毫秒。
    fn now_ms(&self) -> u64;

    /// 复核当前单调毫秒。读钟会推进回放的实现须提供无副作用的读数。
    fn peek_ms(&self) -> u64 {
        self.now_ms()
    }

    /// 等待给定时长，回放可推进虚拟时间并发布到期帧。允许提前醒来。
    fn sleep(&self, duration: Duration);

    /// 空读后尝试按版本和剩余时长等待。已等待返回 true，false 交由原有时钟推进。
    fn try_wait_frame(&self, _wake: &FrameWake, _version: u64, _budget: Duration) -> bool {
        false
    }
}

/// 生产时钟，沿用视频采集的单调原点。
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemActionClock;

impl ActionClock for SystemActionClock {
    fn now_ms(&self) -> u64 {
        video_hub::monotonic_ms()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn try_wait_frame(&self, wake: &FrameWake, version: u64, budget: Duration) -> bool {
        wake.wait(version, budget, std::future::pending());
        true
    }
}

/// 将上层的时钟读数和等待实现注入动作，无须增加 workspace 依赖。
pub struct ClockFns<N, S> {
    pub now_ms: N,
    pub sleep: S,
}

impl<N, S> ActionClock for ClockFns<N, S>
where
    N: Fn() -> u64 + Send + Sync,
    S: Fn(Duration) + Send + Sync,
{
    fn now_ms(&self) -> u64 {
        (self.now_ms)()
    }

    fn sleep(&self, duration: Duration) {
        (self.sleep)(duration);
    }
}

/// `true` 表示上层已请求停止，需尽快退出当前动作。
pub trait CancelCheck: Send + Sync {
    fn is_cancelled(&self) -> bool;
}

impl<F: Fn() -> bool + Send + Sync> CancelCheck for F {
    fn is_cancelled(&self) -> bool {
        self()
    }
}

/// 定时、帧等待、按键或图像处理的公共失败类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionError {
    Cancelled,
    TimedOut,
    Video(VideoError),
    Pixel(PixelError),
    Controller(ControllerError),
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("动作已停止"),
            Self::TimedOut => f.write_str("动作等待超时"),
            Self::Video(err) => err.fmt(f),
            Self::Pixel(err) => err.fmt(f),
            Self::Controller(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for ActionError {}

impl From<PixelError> for ActionError {
    fn from(error: PixelError) -> Self {
        Self::Pixel(error)
    }
}

impl From<ControllerError> for ActionError {
    fn from(error: ControllerError) -> Self {
        Self::Controller(error)
    }
}

const POLL_MS: u64 = 10;

/// 同一动作运行的时钟与停止信号，可将副本交给独立的视频观察线程。
#[derive(Clone, Copy)]
pub struct ActionContext<'a> {
    clock: &'a dyn ActionClock,
    cancel: &'a dyn CancelCheck,
}

impl<'a> ActionContext<'a> {
    pub fn new(clock: &'a dyn ActionClock, cancel: &'a dyn CancelCheck) -> Self {
        Self { clock, cancel }
    }

    /// 当前共享单调毫秒。
    pub fn now_ms(self) -> u64 {
        self.clock.now_ms()
    }

    /// 复核当前共享单调毫秒，不推进由读钟驱动的回放。
    pub fn peek_ms(self) -> u64 {
        self.clock.peek_ms()
    }

    /// 在耗时操作前后检查停止。收到停止返回 `Cancelled`。
    pub fn check(self) -> Result<(), ActionError> {
        if self.cancel.is_cancelled() {
            Err(ActionError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// 按绝对单调毫秒等待。返回实际迟到毫秒数，已到时立即返回。
    /// 每次最多等待 10ms 后复查停止及绝对时钟，避免累积调度误差。
    pub fn wait_until(self, due_ms: u64) -> Result<u64, ActionError> {
        loop {
            self.check()?;
            let now = self.now_ms();
            if now >= due_ms {
                return Ok(now - due_ms);
            }
            self.clock
                .sleep(Duration::from_millis((due_ms - now).min(POLL_MS)));
        }
    }

    /// 从当前时刻等待指定毫秒数，可在等待中停止。
    pub fn wait_ms(self, millis: u64) -> Result<(), ActionError> {
        self.wait_until(self.now_ms().saturating_add(millis))
            .map(|_| ())
    }

    /// 在已归中的租约内按下并松开一个按钮。对话推进通常发送 `SwitchButton::A`。
    /// 持续时间为毫秒，写入失败或停止时返回对应错误。
    pub fn tap_button(
        self,
        lease: &ControllerLease,
        button: SwitchButton,
        hold_ms: u64,
    ) -> Result<(), ActionError> {
        self.tap_report(
            lease,
            SwitchReport {
                buttons: vec![button],
                ..SwitchReport::NEUTRAL
            },
            hold_ms,
        )
    }

    /// 发一次完整按下状态，再发送中立报告。调用方须独占租约且手柄已经归中。
    /// 保持时间从按下写入完成后起算。停止发生在按下期间仍尝试松键，
    /// 如租约已由上层停止或失效，则由租约所有者的归中或断连回执接管。
    pub fn tap_report(
        self,
        lease: &ControllerLease,
        pressed: SwitchReport,
        hold_ms: u64,
    ) -> Result<(), ActionError> {
        self.press_and_release(lease, hold_ms, || lease.send_report(pressed))
    }

    /// 与 [`Self::tap_report`] 相同，但由串口线程在写出按下前执行 `check`。
    /// 未通过时返回 `Withheld`，按下和松开都不写，手柄仍是中立，租约继续有效。
    pub fn tap_report_checked(
        self,
        lease: &ControllerLease,
        pressed: SwitchReport,
        hold_ms: u64,
        check: WriteCheck,
    ) -> Result<(), ActionError> {
        self.press_and_release(lease, hold_ms, || lease.send_report_checked(pressed, check))
    }

    fn press_and_release(
        self,
        lease: &ControllerLease,
        hold_ms: u64,
        press: impl FnOnce() -> Result<(), ControllerError>,
    ) -> Result<(), ActionError> {
        self.check()?;
        press()?;
        let waited = self.wait_ms(hold_ms);
        let released = lease.send_report(SwitchReport::NEUTRAL);
        waited?;
        released?;
        self.check()
    }
}

/// 当前视频代的独立读游标。仅接受序号递增的帧，保留最近接受的帧号。
pub struct FrameCursor<'a> {
    hub: &'a dyn FrameHub,
    generation: u64,
    last_seq: Option<u64>,
    skipped_frames: u64,
}

impl<'a> FrameCursor<'a> {
    /// 建立游标时不读取视频。每次重新连接应构造新游标并传入新代数。
    pub fn new(hub: &'a dyn FrameHub, generation: u64) -> Self {
        Self {
            hub,
            generation,
            last_seq: None,
            skipped_frames: 0,
        }
    }

    /// 已接受的相邻帧之间缺少的序号总数。首帧没有参照，不计入缺口。
    pub fn skipped_frames(&self) -> u64 {
        self.skipped_frames
    }

    fn accept(&mut self, seq: u64) {
        if let Some(last) = self.last_seq {
            self.skipped_frames = self.skipped_frames.saturating_add(seq - last - 1);
        }
        self.last_seq = Some(seq);
    }

    /// 等待下一张独立帧。`not_before_ms` 和 `deadline_ms` 均为包含边界的绝对单调毫秒。
    /// 旧帧和暂时无帧会继续等待。换代、源错误、停止和超时直接返回。
    pub fn next(
        &mut self,
        ctx: ActionContext<'_>,
        not_before_ms: u64,
        deadline_ms: u64,
    ) -> Result<Arc<RawFrame>, ActionError> {
        self.next_with_deadline(ctx, not_before_ms, || deadline_ms)
    }

    /// 等待下一张独立帧，每轮读取最新期限。起始和截止均是含边界的绝对单调毫秒。
    /// 成功时推进游标，断流、换代、停止或超时返回对应错误。
    pub fn next_with_deadline(
        &mut self,
        ctx: ActionContext<'_>,
        not_before_ms: u64,
        deadline_ms: impl Fn() -> u64,
    ) -> Result<Arc<RawFrame>, ActionError> {
        self.next_from(ctx, not_before_ms, deadline_ms, |frame| {
            Ok(Some((frame.frame_seq, frame.captured_at_ms, frame)))
        })
    }

    /// 按 [`Self::next_with_deadline`] 的门禁等待，由 `take` 从最新帧取出一项及其序号和采集毫秒。
    /// `take` 返回 `None` 表示暂无可取的项，返回错误则直接结束等待。
    // SPEC-06：单槽与局部缓存共用同一等待和门禁。先读通知版本，再核对实时快照并取一项。
    pub fn next_from<T>(
        &mut self,
        ctx: ActionContext<'_>,
        not_before_ms: u64,
        deadline_ms: impl Fn() -> u64,
        mut take: impl FnMut(Arc<RawFrame>) -> Result<Option<(u64, u64, T)>, ActionError>,
    ) -> Result<T, ActionError> {
        let wake = self.hub.frame_wake();
        loop {
            let observed = wake.map(|wake| (wake, wake.version()));
            ctx.check()?;
            let now = ctx.now_ms();
            // SPEC-11: 脚本和取帧并发，首段等待期间脚本结束后需立即启用真实期限。
            let deadline_ms = deadline_ms();
            if now > deadline_ms {
                return Err(ActionError::TimedOut);
            }
            let result = self.hub.latest(self.generation);
            ctx.check()?;
            match result {
                Ok(frame) if frame.video_generation != self.generation => {
                    return Err(ActionError::Video(VideoError::FrameExpired));
                }
                Ok(frame) => {
                    if let Some((seq, at, item)) = take(frame)?
                        && (not_before_ms..=deadline_ms).contains(&at)
                        && self.last_seq.is_none_or(|last| seq > last)
                    {
                        self.accept(seq);
                        return Ok(item);
                    }
                }
                Err(VideoError::NoFrames) => {}
                Err(err) => return Err(ActionError::Video(err)),
            }
            if now == deadline_ms {
                return Err(ActionError::TimedOut);
            }
            // SPEC-06/11：版本在读快照前取得。未收到通知时最多等 10 ms，复查推导的断流和动态期限。
            let due = now.saturating_add(POLL_MS).min(deadline_ms);
            if let Some((wake, version)) = observed {
                let remaining = due.saturating_sub(ctx.peek_ms());
                if remaining == 0 || wake.version() != version {
                    continue;
                }
                // SPEC-15：同一虚拟毫秒也可能先空读再入环，必须让发布通知直接打断取帧等待。
                if ctx
                    .clock
                    .try_wait_frame(wake, version, Duration::from_millis(remaining))
                {
                    continue;
                }
            }
            ctx.wait_until(due)?;
        }
    }
}

/// 将视频帧映射为零拷贝视觉视图。各平面的偏移、行距与源帧一致。
pub fn frame_image(frame: &RawFrame) -> Result<ImageView<'_>, ActionError> {
    frame.validate_layout().map_err(ActionError::Video)?;
    let format = match frame.pixel_format {
        video_hub::PixelFormat::Bgra8 => PixelFormat::Bgra8,
        video_hub::PixelFormat::Rgba8 => PixelFormat::Rgba8,
        video_hub::PixelFormat::Gray8 => PixelFormat::Gray8,
        video_hub::PixelFormat::Yuy2 => PixelFormat::Yuy2,
        video_hub::PixelFormat::Nv12 => PixelFormat::Nv12,
    };
    let plane = |index: usize| Plane {
        offset: frame.planes[index].offset,
        stride: frame.planes[index].stride,
    };
    Ok(ImageView::new(
        &frame.bytes,
        frame.width,
        frame.height,
        format,
        plane(0),
        (format == PixelFormat::Nv12).then(|| plane(1)),
    )?)
}
