//! FRLG-01：采集卡和主机每次恢复都可能有不同延迟。肩键跟随版权消失后的暗转，测量轮跟随标题。
use super::{FRAME_HEIGHT, FRAME_WIDTH, FrlgBuiltins, RunGate, frame_image, init};
use ecs_runtime::{AdapterError, ScriptValue};
use frlg_automation::initialization::{Screen, vision};
use std::time::{Duration, Instant};
use video_hub::FrameHub;

/// 原生开场与电视画面观察器：只依赖帧源、时钟和运行关卡，不依赖脚本外建接口或 OCR。
pub(crate) struct StartupObserver<'a> {
    hub: &'a dyn FrameHub,
    clock: &'a dyn arbiter::Clock,
    video_generation: u64,
    gate: &'a RunGate<'a>,
}

impl<'a> StartupObserver<'a> {
    pub(crate) fn new(
        hub: &'a dyn FrameHub,
        clock: &'a dyn arbiter::Clock,
        video_generation: u64,
        gate: &'a RunGate<'a>,
    ) -> Self {
        Self {
            hub,
            clock,
            video_generation,
            gate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Signal {
    Copyright,
    Fade,
    Title,
    TeachyTv,
    Map,
}

// H25 / AUT.3：解码队列可能在松键后送出按键前采集的画面。两种流程都以
// 当前采集时钟和已发布帧中较晚的一项为界，不能靠帧序号增长确认页面。
pub(super) fn observation_floor(meta: video_hub::FrameMeta, clock: &dyn arbiter::Clock) -> u64 {
    meta.captured_at_ms.max(clock.now_ms())
}

struct ObservationWindow {
    expected: Signal,
    seq: u64,
    captured: u64,
    stable_since: Option<u64>,
}

impl ObservationWindow {
    // H16：稳定四行字到暗转实测约 2.2 秒。只在确认版权页的那一刻为慢主机
    // 预留一次淡出和采集抖动的余量。看到暗转立即返回，首段黑场和标题均不能续期。
    fn extend_on_copyright(&self, before: Signal, now: Instant, deadline: Instant) -> Instant {
        if before == Signal::Copyright && self.expected == Signal::Fade {
            deadline.max(now + Duration::from_millis(2700))
        } else {
            deadline
        }
    }

    // AUT.3：每次等待都从调用时可见的最新帧之后开始。重复或解码回退的帧不累积。
    fn observe(&mut self, seq: u64, captured: u64, matches: bool) -> bool {
        if seq <= self.seq || captured <= self.captured {
            return false;
        }
        self.seq = seq;
        self.captured = captured;
        if !matches {
            self.stable_since = None;
            return false;
        }
        // H16：版权页出现与消失之间相隔约 2 秒。稳定的四行版权文字用于识别启动，
        // 其后第一张没有亮字的暗转帧才是肩键时机。初始黑场和过早按键均会选错启动路径。
        if self.expected == Signal::Fade {
            return true;
        }
        if captured - *self.stable_since.get_or_insert(captured) < 100 {
            return false;
        }
        if self.expected == Signal::Copyright {
            self.expected = Signal::Fade;
            return false;
        }
        true
    }
}

// H16：B744 / 11985 实测恢复后 1422 ms 仍在显示版权，过早按 R 得到表外 0710。
// 已连续看到文字还必须等暗转，恢复时的第一段黑屏不能触发。
#[test]
fn shoulder_waits_for_a_fade_after_stable_text() {
    for offset in [0, 50, 125, 210] {
        let mut window = ObservationWindow {
            expected: Signal::Copyright,
            seq: 0,
            captured: 0,
            stable_since: None,
        };
        let mut fired = None;
        for (i, (ms, copyright, dark)) in [
            (500, false, true),
            (650, false, true),
            (1300, true, false),
            (1422, true, false),
            (3399, true, false),
            (3450, false, false),
            (3540, false, true),
        ]
        .into_iter()
        .enumerate()
        {
            let hit = match window.expected {
                Signal::Copyright => copyright,
                Signal::Fade => dark,
                Signal::Title | Signal::TeachyTv | Signal::Map => panic!(),
            };
            if window.observe(i as u64 + 1, ms + offset, hit) {
                fired = Some(ms + offset);
                break;
            }
        }
        assert_eq!(fired, Some(3540 + offset));
    }
}

fn invalid(message: impl ToString) -> AdapterError {
    AdapterError {
        code: "FRLG_STARTUP".into(),
        message: message.to_string(),
    }
}

impl FrlgBuiltins<'_> {
    // 1 为版权后的暗转，2 为测量轮标题，3 为电视首屏，4 为退出后的地图。只观察画面。
    // 启动信号缺失时按计划执行。电视和地图信号缺失时后续键可能落在错误页面，直接停机。
    pub(super) fn wait_startup(&self, args: &[ScriptValue]) -> Result<ScriptValue, AdapterError> {
        use ScriptValue::Int;
        let [Int(signal @ (1..=4)), Int(ms)] = args else {
            return Err(invalid("无效的开场信号或等待参数"));
        };
        let timeout = u64::try_from(*ms).map_err(|_| invalid("开场等待不能为负"))?;
        let expected = match *signal {
            1 => Signal::Copyright,
            2 => Signal::Title,
            3 => Signal::TeachyTv,
            _ => Signal::Map,
        };
        let hit = self.observe_startup(expected, timeout)?;
        // H20：电视首屏缺失时继续发 B、X 和方向键可能误进教学节目。
        if !hit {
            match expected {
                Signal::TeachyTv => return Err(invalid("等待 TEACHY TV 首屏超时")),
                Signal::Map => return Err(invalid("退出 TEACHY TV 后未确认地图")),
                _ => {}
            }
        }
        Ok(Int(i32::from(hit)))
    }

    // FRLG-01：原生轮和兼容入口必须对同一采集边沿给出相同结论。
    pub(super) fn observe_startup(
        &self,
        signal: Signal,
        timeout: u64,
    ) -> Result<bool, AdapterError> {
        StartupObserver::new(self.hub, self.clock, self.video_generation, self.gate)
            .observe_startup(signal, timeout)
    }
}

impl StartupObserver<'_> {
    // FRLG-01：按单调采集时钟等待开场或电视画面，同一帧只计数一次。
    pub(super) fn observe_startup(
        &self,
        signal: Signal,
        timeout: u64,
    ) -> Result<bool, AdapterError> {
        let mut deadline = Instant::now() + Duration::from_millis(timeout);
        self.gate.pass()?;
        let Some(wake) = self.hub.frame_wake() else {
            return Ok(false);
        };
        let first = self
            .hub
            .latest_meta(self.video_generation)
            .map_err(invalid)?;
        let mut window = ObservationWindow {
            expected: signal,
            seq: first.frame_seq,
            captured: observation_floor(first, self.clock),
            stable_since: None,
        };
        loop {
            self.gate.pass()?;
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            let version = wake.version();
            let meta = self
                .hub
                .latest_meta(self.video_generation)
                .map_err(invalid)?;
            // 以采集时间限频，给识别线程与控制器保留调度余量，采集停住时仍可立即停止。
            if meta.frame_seq <= window.seq
                || meta.captured_at_ms.saturating_sub(window.captured) < 40
            {
                wake.wait(
                    version,
                    (deadline - now).min(Duration::from_millis(16)),
                    self.gate.cancel.cancelled(),
                );
                continue;
            }
            let frame = self.hub.latest(self.video_generation).map_err(invalid)?;
            if frame.video_generation != self.video_generation
                || (frame.width, frame.height) != (FRAME_WIDTH, FRAME_HEIGHT)
            {
                self.gate.pass()?;
                return Err(invalid("开场画面已换源或尺寸改变"));
            }
            // FR-78：解码回退时消费坏帧序号，保持原观察期限，旧像素不能触发肩键。
            if frame.frame_seq < meta.frame_seq {
                window.seq = meta.frame_seq;
                continue;
            }
            let gray = init::thumbnail(frame_image(&frame).map_err(invalid)?).map_err(invalid)?;
            let before = window.expected;
            let matched = match before {
                Signal::Copyright => vision::copyright(gray.bytes()),
                Signal::TeachyTv => vision::tv_screen(gray.bytes()) == Screen::TeachyTv,
                // 直采残余黑电平约 6，部分采集卡为 16。过滤孤立的噪点，排除仍有亮字的画面。
                Signal::Fade => gray.bytes().iter().filter(|&&v| v > 28).take(32).count() < 32,
                // 标题和地图只读内置画面区域，其他页面的外部标签不能提供肯定结果。
                Signal::Title | Signal::Map => {
                    let expected = if before == Signal::Title {
                        Screen::Title
                    } else {
                        Screen::Map
                    };
                    vision::recognize(gray.bytes(), |_| Ok(0), &mut String::new())
                        .map_err(invalid)?
                        == expected
                }
            };
            if let Some(trace) = &self.gate.trace {
                trace.frame(&frame);
                trace.event(
                    serde_json::json!({"ms":self.clock.now_ms(),"stage":format!("{before:?}"),
                    "seq":frame.frame_seq,"capturedMs":frame.captured_at_ms,"matched":matched}),
                );
            }
            self.gate.pass()?;
            if Instant::now() >= deadline {
                return Ok(false);
            }
            if window.observe(frame.frame_seq, frame.captured_at_ms, matched) {
                return Ok(true);
            }
            deadline = window.extend_on_copyright(before, now, deadline);
        }
    }
}

// H16：慢采集的暗转可晚于 3700 ms。已确认文字时等它消失，
// 标题和只见初始黑屏时仍受原有预算约束。检测到一次文字不能无限延长。
#[test]
fn slow_capture_can_place_the_fade_after_the_nominal_edge() {
    let origin = Instant::now();
    for nominal in [3684, 4684] {
        for offset in [0, 100, 250, 800, 1400] {
            let mut window = ObservationWindow {
                expected: Signal::Copyright,
                seq: 0,
                captured: 0,
                stable_since: None,
            };
            let mut deadline = origin + Duration::from_millis(nominal);
            let mut fired = None;
            for (i, (ms, matched)) in [
                (300, false),
                (1250, true),
                (1370, true),
                (3390, false),
                (3650, true),
            ]
            .into_iter()
            .enumerate()
            {
                let time = ms + offset;
                let now = origin + Duration::from_millis(time);
                if now >= deadline {
                    break;
                }
                let before = window.expected;
                if window.observe(1 + i as u64, time, matched) {
                    fired = Some(time);
                    break;
                }
                deadline = window.extend_on_copyright(before, now, deadline);
            }
            assert_eq!(fired, Some(3650 + offset), "原等待 {nominal} 偏移 {offset}");
            assert!(deadline <= origin + Duration::from_millis(nominal.max(1370 + offset + 2700)));
        }
    }
}

#[test]
fn signal_needs_fresh_frames_from_one_continuous_interval() {
    for interval in [1, 16, 33, 41, 99, 100, 140] {
        let mut window = ObservationWindow {
            expected: Signal::Title,
            seq: 10,
            captured: 500,
            stable_since: None,
        };
        assert!(!window.observe(10, 510, true));
        assert!(!window.observe(11, 500, true));
        assert!(!window.observe(12, 600, true));
        assert!(!window.observe(12, 1300, true));
        assert!(!window.observe(13, 580, true));
        assert!(!window.observe(14, 680, false));
        assert!(!window.observe(15, 780, true));
        assert_eq!(window.observe(16, 780 + interval, true), interval >= 100);
    }
}
