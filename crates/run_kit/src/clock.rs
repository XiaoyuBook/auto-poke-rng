//! 运行线程共用的时钟与可取消等待。

use std::time::{Duration, Instant};

use arbiter::{CancelToken, Clock};
use video_hub::FrameWake;

use crate::timing::ActionClock;

/// 回放可推进单调时钟并发布到期帧。允许提前醒来，并应响应取消。
pub type AutomationSleeper<'a> = dyn Fn(Duration, &CancelToken) + Send + Sync + 'a;

/// 手动采集与并发识别共用任务令牌。帧等待监听取消和总线通知，虚拟钟还监听外部推进。
pub struct CaptureClock<'a> {
    pub clock: &'a dyn Clock,
    pub token: &'a CancelToken,
}

impl CaptureClock<'_> {
    fn wait_virtual(
        &self,
        wake: &FrameWake,
        version: u64,
        target_ms: u64,
        budget: Duration,
    ) -> bool {
        use std::{future::poll_fn, pin::pin, task::Poll};

        let Some((now_ms, advanced)) = self.clock.advance_signal() else {
            // 由读钟驱动的场景或注入的 sleeper 必须自行推进，不能等一个不存在的外部生产者。
            return false;
        };
        if now_ms >= target_ms {
            return true;
        }
        // SPEC-06/11：两个 Future 都保留到阻塞结束。时间先到、同刻稍后才发布也要分别复查。
        let mut tick = pin!(advanced.cancelled());
        let mut cancel = pin!(self.token.cancelled());
        let signal = poll_fn(|cx| {
            if cancel.as_mut().poll(cx).is_ready() {
                Poll::Ready(())
            } else {
                tick.as_mut().poll(cx)
            }
        });
        wake.wait(version, budget, signal);
        true
    }
}

impl ActionClock for CaptureClock<'_> {
    fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    fn sleep(&self, duration: Duration) {
        // SPEC-18：普通按键租期由虚拟时间决定，墙钟预算只用于复核其他停止条件。
        let target_ms = self
            .clock
            .peek_ms()
            .saturating_add(duration.as_millis().try_into().unwrap_or(u64::MAX));
        if self.clock.is_virtual()
            && self.wait_virtual(&FrameWake::default(), 0, target_ms, duration)
        {
            return;
        }
        self.token.wait_cancelled_until(Instant::now() + duration);
    }

    fn try_wait_frame(&self, wake: &FrameWake, version: u64, budget: Duration) -> bool {
        if self.clock.is_virtual() {
            let target_ms = self
                .clock
                .peek_ms()
                .saturating_add(budget.as_millis().try_into().unwrap_or(u64::MAX));
            return self.wait_virtual(wake, version, target_ms, budget);
        }
        wake.wait(version, budget, self.token.cancelled());
        true
    }

    fn peek_ms(&self) -> u64 {
        self.clock.peek_ms()
    }
}

/// 桌面流程使用的视频采集单调时钟。帧时间戳用毫秒，动作边界用同一原点的微秒。
#[derive(Clone, Copy, Debug, Default)]
pub struct VideoClock;

impl Clock for VideoClock {
    fn now_ms(&self) -> u64 {
        video_hub::monotonic_ms()
    }

    fn now_us(&self) -> u64 {
        // SPEC-08/14：解释器交接与首键检查使用实际单调读数，避免毫秒取整放行迟到输入。
        video_hub::monotonic_us()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::{ActionContext, ActionError, FrameCursor};
    use std::{future::poll_fn, num::NonZeroUsize, pin::pin, sync::mpsc, thread};
    use video_hub::{FrameHub, LatestFrameHub, VideoError};

    #[test]
    fn virtual_wait_subscribes_before_parking_and_rechecks_each_exit() {
        // 在取到本刻度的信号、尚未注册 waker 时触发事件，刻意覆盖提前到达的通知。
        struct Driven {
            time: arbiter::VirtualClock,
            subscribed: mpsc::Sender<u64>,
        }
        impl Clock for Driven {
            fn now_ms(&self) -> u64 {
                self.time.now_ms()
            }
            fn is_virtual(&self) -> bool {
                true
            }
            fn advance_signal(&self) -> Option<(u64, CancelToken)> {
                let pair = self.time.advance_signal().unwrap();
                self.subscribed.send(pair.0).unwrap();
                Some(pair)
            }
        }

        for event in ["推进", "取消", "换代", "期限"] {
            let (subscribed, waits) = mpsc::channel();
            let driven = Driven {
                time: arbiter::VirtualClock::default(),
                subscribed,
            };
            let token = CancelToken::default();
            let clock = CaptureClock {
                clock: &driven,
                token: &token,
            };
            let hub = LatestFrameHub::new(NonZeroUsize::MIN);
            let (done, result) = mpsc::channel();
            let limit = Duration::from_secs(5);
            thread::scope(|scope| {
                scope.spawn(|| {
                    let cancelled = || token.is_cancelled();
                    let ctx = ActionContext::new(&clock, &cancelled);
                    let outcome = match event {
                        "推进" | "取消" => ctx.wait_ms(100),
                        _ => FrameCursor::new(&hub, 1).next(ctx, 0, 100).map(|_| ()),
                    };
                    done.send(outcome).unwrap();
                });
                let registered = waits.recv_timeout(limit);
                if registered.is_err() {
                    token.cancel();
                }
                assert_eq!(registered, Ok(0), "虚拟等待未订阅推进信号");
                assert!(driven.time.advance_to_us(999));
                let expected = match event {
                    "取消" => {
                        token.cancel();
                        Err(ActionError::Cancelled)
                    }
                    "换代" => {
                        hub.advance_generation();
                        Err(ActionError::Video(VideoError::FrameExpired))
                    }
                    "期限" => {
                        driven.time.advance_to(101);
                        Err(ActionError::TimedOut)
                    }
                    _ => {
                        driven.time.advance_to(100);
                        Ok(())
                    }
                };
                let actual = result.recv_timeout(limit);
                token.cancel();
                assert_eq!(actual, Ok(expected), "{event}");
            });
        }
    }

    #[test]
    fn parent_and_local_cancel_share_the_frame_waiter_at_every_registration_boundary() {
        for parent in [false, true] {
            for when in ["注册前", "注册中", "注册后"] {
                let root = CancelToken::default();
                let child = root.child_token();
                let target = if parent { &root } else { &child };
                let hub = LatestFrameHub::new(NonZeroUsize::MIN);
                let wake = hub.frame_wake().unwrap();
                let (registered, ready) = mpsc::channel();
                let (done, finished) = mpsc::channel();
                let limit = Duration::from_secs(3);
                if when == "注册前" {
                    target.cancel();
                }
                thread::scope(|scope| {
                    scope.spawn(|| {
                        let mut cancelled = pin!(child.cancelled());
                        let signal = poll_fn(|cx| {
                            let result = cancelled.as_mut().poll(cx);
                            if when == "注册中" {
                                target.cancel();
                            }
                            registered.send(()).unwrap();
                            result
                        });
                        done.send(wake.wait(wake.version(), Duration::from_secs(15), signal))
                            .unwrap();
                    });
                    ready.recv_timeout(limit).unwrap();
                    if when == "注册后" {
                        target.cancel();
                    }
                    assert!(finished.recv_timeout(limit).unwrap());
                });
                assert!(child.is_cancelled());
                assert_eq!(root.is_cancelled(), parent);
            }
        }
    }

    #[test]
    fn virtual_wait_returns_when_advance_signal_already_reached_the_target() {
        struct RacedClock {
            advanced: std::sync::atomic::AtomicBool,
        }

        impl Clock for RacedClock {
            fn now_ms(&self) -> u64 {
                if self.advanced.load(std::sync::atomic::Ordering::Acquire) {
                    100
                } else {
                    0
                }
            }

            fn is_virtual(&self) -> bool {
                true
            }

            fn advance_signal(&self) -> Option<(u64, CancelToken)> {
                self.advanced
                    .store(true, std::sync::atomic::Ordering::Release);
                Some((100, CancelToken::default()))
            }
        }

        let clock = RacedClock {
            advanced: std::sync::atomic::AtomicBool::new(false),
        };
        let token = CancelToken::default();
        let capture_clock = CaptureClock {
            clock: &clock,
            token: &token,
        };
        let action = ActionContext::new(&capture_clock, &|| false);
        assert_eq!(action.wait_ms(100), Ok(()));
    }

    #[test]
    fn virtual_wait_does_not_register_when_signal_is_already_at_target() {
        struct ReachedClock;

        impl Clock for ReachedClock {
            fn now_ms(&self) -> u64 {
                100
            }

            fn is_virtual(&self) -> bool {
                true
            }

            fn advance_signal(&self) -> Option<(u64, CancelToken)> {
                Some((100, CancelToken::default()))
            }
        }

        let clock = ReachedClock;
        let token = CancelToken::default();
        let capture = CaptureClock {
            clock: &clock,
            token: &token,
        };
        let wake = FrameWake::default();
        let (done, finished) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(|| {
                done.send(capture.wait_virtual(&wake, 0, 100, Duration::from_secs(5)))
                    .unwrap();
            });
            assert!(finished.recv_timeout(Duration::from_millis(200)).is_ok());
            token.cancel();
        });
    }
}
