//! 火红叶绿运行线程的单调时刻与等待。测试可在本线程换成 [`super::sim`] 的虚拟时钟，
//! 按键时刻因此能逐毫秒对照，不受调度影响（R.4）。
use arbiter::CancelToken;
use std::time::{Duration, Instant};
use video_hub::FrameWake;

/// 当前单调时刻。
pub(super) fn now() -> Instant {
    #[cfg(test)]
    if let Some(now) = super::sim::now() {
        return now;
    }
    Instant::now()
}

/// 与视频采集同一原点的当前时刻，可直接和帧的采集时刻比较。
pub(super) fn uptime() -> Duration {
    #[cfg(test)]
    if let Some(uptime) = super::sim::uptime() {
        return uptime;
    }
    Duration::from_nanos(video_hub::monotonic_ns())
}

/// 不可取消的短等待，只用于按键时刻前的最后一小段。
pub(super) fn sleep(duration: Duration) {
    #[cfg(test)]
    if super::sim::wait(duration) {
        return;
    }
    std::thread::sleep(duration);
}

/// 等到 `until` 或运行被取消。
pub(super) fn wait_cancelled(cancel: &CancelToken, until: Instant) {
    #[cfg(test)]
    if super::sim::wait(until.saturating_duration_since(now())) {
        return;
    }
    cancel.wait_cancelled_until(until);
}

/// 等待新帧通知、取消或 `budget` 用尽。
pub(super) fn wait_frame(wake: &FrameWake, version: u64, budget: Duration, cancel: &CancelToken) {
    #[cfg(test)]
    if super::sim::wait_frame(budget) {
        return;
    }
    wake.wait(version, budget, cancel.cancelled());
}
