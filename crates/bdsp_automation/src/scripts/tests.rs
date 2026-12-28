//! 自动任务脚本在虚拟时钟上的按键序列、时刻与终态。
//!
//! 每个用例记录写入串口的报文及其毫秒、设备复核次数、脚本结束时刻和返回结果。复核次数固定了
//! 检查与轮询的先后和每次轮询的语句数，循环结构变化时即使按键碰巧相同也会失败。

use super::*;
use crate::ports::{AutomationLogLevel, AutomationSink, WorkflowEvent};
use arbiter::{AutomationRunSlot, Clock, ReadinessChecker, StopPlan, VirtualClock};
use bdsp_actions::controller_port::{ControllerPort, HatDir, MockEasyConTransport, SwitchReport};
use bdsp_actions::video_hub::{FrameHub, LatestFrameHub};
use bdsp_ledger::{Phase, RoundKey, RunLedger};
use std::{
    io,
    num::NonZeroUsize,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// 在指定时刻或脚本 `PRINT` 时注入的外部事件。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Inject {
    /// 玩家停止整轮任务。
    Cancel,
    /// 只叫停当前脚本副本。
    StopHit,
    /// 视频换代。
    Video,
    /// 下一次串口写入失败。
    WriteFailure,
}

/// 首键复核的结论。
#[derive(Clone, Copy, Debug, PartialEq)]
enum First {
    /// 不复核，开跑时即接管手柄。
    Unchecked,
    /// 运行线程和串口线程两次复核都通过。
    Pass,
    /// 运行线程复核时已迟到。
    LateOnRunner,
    /// 交给串口线程后才迟到。
    LateOnSerial,
}

struct World {
    now: Arc<VirtualClock>,
    transport: MockEasyConTransport,
    cancel: CancelToken,
    stop_hit: CancelToken,
    video: AtomicU64,
    checks: AtomicU64,
}

impl World {
    fn inject(&self, event: Inject) {
        match event {
            Inject::Cancel => drop(self.cancel.cancel()),
            Inject::StopHit => drop(self.stop_hit.cancel()),
            Inject::Video => self.video.store(2, Ordering::Relaxed),
            Inject::WriteFailure => self.transport.fail_next_write(io::Error::other("拔线")),
        }
    }
}

struct Sink<'a>(&'a World);

impl AutomationSink for Sink<'_> {
    fn on_event(&self, _: WorkflowEvent) {}
    fn on_log(
        &self,
        _: Phase,
        _: &'static str,
        _: Option<&RoundKey>,
        _: AutomationLogLevel,
        _: String,
    ) {
    }
    fn on_script_output(&self, _: bool, text: &str, _: &ScriptLocation, _: Option<&RoundKey>) {
        self.0.inject(match text {
            "停止" => Inject::Cancel,
            "叫停" => Inject::StopHit,
            "换代" => Inject::Video,
            "拔线" => Inject::WriteFailure,
            other => panic!("未知注入 {other}"),
        });
    }
}

fn describe(report: &SwitchReport) -> String {
    let mut parts: Vec<_> = report.buttons.iter().map(|b| format!("{b:?}")).collect();
    if report.hat != HatDir::Center {
        parts.push(format!("{:?}", report.hat));
    }
    for (side, stick) in [("LS", report.left_stick), ("RS", report.right_stick)] {
        if stick != SwitchReport::NEUTRAL.left_stick {
            parts.push(format!("{side}({},{})", stick.x, stick.y));
        }
    }
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join("+")
    }
}

/// 回放一次脚本。返回按写出顺序排列的“毫秒 报文”，以及“结果 @结束毫秒 #复核次数”。
fn replay(text: &str, first: First, timed: &[(u64, Inject)]) -> (Vec<String>, String) {
    let slot = AutomationRunSlot::default();
    let permit = ReadinessChecker::<()>::default()
        .check_and_prepare(&(), &slot, StopPlan::default())
        .admission
        .unwrap();
    let controller = ControllerPort::new();
    let transport = MockEasyConTransport::new();
    let controller_gen = controller
        .connect_with("COM17", Box::new(transport.clone()))
        .unwrap();
    let world = World {
        now: Arc::new(VirtualClock::default()),
        transport: transport.clone(),
        cancel: permit.cancel_token(),
        stop_hit: CancelToken::default(),
        video: AtomicU64::new(1),
        checks: AtomicU64::new(0),
    };
    let keys = Arc::new(Mutex::new(Vec::new()));
    transport.observe_reports({
        let (now, keys) = (world.now.clone(), keys.clone());
        move |report| {
            let line = format!("{} {}", now.now_ms(), describe(report));
            keys.lock().unwrap().push(line);
        }
    });
    let hub: Arc<dyn FrameHub> = Arc::new(LatestFrameHub::new(NonZeroUsize::MIN));
    let clock: Arc<dyn Clock> = world.now.clone();
    let pending = Mutex::new(timed.to_vec());
    let sleeper = |duration: Duration, _: &CancelToken| {
        world.now.advance_by(duration);
        pending.lock().unwrap().retain(|&(at, event)| {
            let due = world.now.now_ms() >= at;
            if due {
                world.inject(event);
            }
            !due
        });
    };
    let video_generation = || {
        world.checks.fetch_add(1, Ordering::Relaxed);
        world.video.load(Ordering::Relaxed)
    };
    let sink = Sink(&world);
    let ledger = RunLedger::new();
    let ctx = AutomationContext {
        permit: &permit,
        slot: &slot,
        clock: &clock,
        wall_now_ms: &|| 1_000,
        frame_hub: &hub,
        video_generation: &video_generation,
        expected_video_gen: 1,
        controller: &controller,
        expected_controller_gen: controller_gen,
        ocr: None,
        ledger: &ledger,
        sink: &sink,
        sleeper: Some(&sleeper),
    };
    let script = FrozenScript::compile(&ScriptBundle::standalone("循环.ecs", text)).unwrap();
    let mut check = |_: &ScriptLocation| match first {
        First::LateOnRunner => Err(AdapterError {
            code: "MISSED_TRIGGER".into(),
            message: "首键迟到".into(),
        }),
        _ => Ok(Some(
            Box::new(move || first != First::LateOnSerial) as WriteCheck
        )),
    };
    let result = script.run_hunt_hit(
        &ctx,
        None,
        (first != First::Unchecked).then_some(&mut check as &mut FirstInputCheck<'_>),
        None,
        (None, None),
        &world.stop_hit,
    );
    assert!(!controller.output().lease_active, "脚本结束后须交还租约");
    let outcome = match result {
        Ok(()) => "完成".into(),
        Err(error) => format!("{:?} {}", error.code, error.message),
    };
    let end = format!(
        "{outcome} @{} #{}",
        world.now.now_ms(),
        world.checks.load(Ordering::Relaxed)
    );
    let keys = std::mem::take(&mut *keys.lock().unwrap());
    (keys, end)
}

const HOLD: &str = "A DOWN\nWAIT 100\nB 50\nWAIT 25\nA UP\nX 30";

#[test]
fn spec_lock_automation_script_loop_keeps_keys_times_and_outcomes() {
    use First::*;
    use Inject::*;
    // 每行：名称、脚本、首键复核、定时注入、报文、结果。
    #[rustfmt::skip]
    let cases: &[(&str, &str, First, &[(u64, Inject)], &str, &str)] = &[
        ("正常", HOLD, Unchecked, &[], "0 -, 0 A, 100 B+A, 150 A, 175 -, 175 X, 205 -", "完成 @205 #41"),
        ("正常且复核通过", HOLD, Pass, &[], "0 A, 100 B+A, 150 A, 175 -, 175 X, 205 -", "完成 @205 #39"),
        ("组合与摇杆", "LS UP\nWAIT 15\nUP DOWN\nRIGHT DOWN\nWAIT 7\nUP UP\nLS RESET\nWAIT 3\nRIGHT UP", Unchecked, &[], "0 -, 0 LS(128,0), 15 Up+LS(128,0), 15 UpRight+LS(128,0), 22 Right+LS(128,0), 22 Right, 25 -", "完成 @25 #22"),
        ("跨轮询批次", "FOR 100\n$a = $a + 1\nNEXT\nA 10\nFOR 100\n$a = $a + 1\nNEXT\nB 10", Unchecked, &[], "0 -, 0 A, 10 -, 10 B, 20 -", "完成 @20 #44"),
        ("等待中停止", HOLD, Unchecked, &[(40, Cancel)], "0 -, 0 A, 40 -", "UserStopped 运行已取消 @40 #10"),
        ("等待中换代", HOLD, Unchecked, &[(40, Video)], "0 -, 0 A, 40 -", "DeviceLost 视频源已在软件中断开或更换 @40 #13"),
        ("等待中叫停", HOLD, Unchecked, &[(40, StopHit)], "0 -, 0 A, 40 -", "完成 @40 #13"),
        ("等待中叫停且复核", HOLD, Pass, &[(40, StopHit)], "0 A, 40 -", "完成 @40 #11"),
        ("停止与叫停同时", HOLD, Unchecked, &[(40, StopHit), (40, Cancel)], "0 -, 0 A, 40 -", "UserStopped 运行已取消 @40 #10"),
        ("短按中叫停", HOLD, Unchecked, &[(120, StopHit)], "0 -, 0 A, 100 B+A, 120 -", "完成 @120 #25"),
        ("等待后写入失败", HOLD, Unchecked, &[(40, WriteFailure)], "0 -, 0 A", "DeviceLost 伊机控已断开或更换 @100 #22"),
        ("首键写入失败", "WAIT 20\nA 50", Pass, &[(10, WriteFailure)], "", "DeviceLost 伊机控已断开或更换 @20 #10"),
        ("只有短按", "A 50", Unchecked, &[], "0 -, 0 A, 50 -", "完成 @50 #15"),
        ("运行线程复核迟到", "WAIT 20\nA 50\nB 50", LateOnRunner, &[], "", "MissedTrigger 循环.ecs:2: 首键迟到 @20 #8"),
        ("串口线程复核迟到", "WAIT 20\nA 50\nB 50", LateOnSerial, &[], "", "MissedTrigger 循环.ecs:2: 手柄指令已过时机，未写出 @20 #10"),
        ("首键前叫停且复核", "WAIT 20\nA 50", Pass, &[(10, StopHit)], "", "MissedTrigger 首键写出前判闪已叫停脚本 @10 #5"),
        ("首键前叫停", "WAIT 20\nA 50", Unchecked, &[(10, StopHit)], "0 -", "完成 @10 #7"),
        ("首键前停止且复核", "WAIT 20\nA 50", Pass, &[(10, Cancel)], "", "UserStopped 运行已取消 @10 #3"),
        ("同次轮询停止", "A DOWN\nPRINT 停止\nB DOWN\nWAIT 10", Unchecked, &[], "0 -, 0 A, 0 -", "UserStopped 运行已取消 @0 #6"),
        ("同次轮询叫停", "A DOWN\nPRINT 叫停\nB DOWN\nWAIT 10", Unchecked, &[], "0 -, 0 A, 0 -", "完成 @0 #11"),
        ("同次轮询叫停后结束", "A DOWN\nPRINT 叫停\nB DOWN", Unchecked, &[], "0 -, 0 A, 0 -", "完成 @0 #10"),
        ("同次轮询首键前叫停", "PRINT 叫停\nA DOWN", Pass, &[], "", "MissedTrigger 首键写出前判闪已叫停脚本 @0 #6"),
        ("同次轮询停止后结束", "A DOWN\nPRINT 停止", Unchecked, &[], "0 -, 0 A, 0 -", "UserStopped 运行已取消 @0 #6"),
        ("同次轮询写入失败", "A DOWN\nPRINT 拔线\nB DOWN\nWAIT 10", Unchecked, &[], "0 -, 0 A", "DeviceLost 伊机控已断开或更换 @0 #10"),
        ("无等待循环中叫停", "A DOWN\nPRINT 叫停\nWHILE 1 == 1\n$a = $a + 1\nEND", Unchecked, &[], "0 -, 0 A, 0 -", "完成 @0 #9"),
        ("运行时报错", "A DOWN\nWAIT 10\n$b = 0\n$a = 1 / $b\nB DOWN", Unchecked, &[], "0 -, 0 A, 10 -", "ScriptError 循环.ecs:4: 除数不能为 0 @10 #11"),
        ("报错与停止同时", "A DOWN\nPRINT 停止\n$b = 0\n$a = 1 / $b", Unchecked, &[], "0 -, 0 A, 0 -", "UserStopped 运行已取消 @0 #6"),
    ];
    for &(name, text, first, timed, keys, end) in cases {
        let actual = replay(text, first, timed);
        assert_eq!(
            (actual.0.join(", ").as_str(), actual.1.as_str()),
            (keys, end),
            "{name}"
        );
    }
}

/// SPEC-LOCK/12：在任意 10 ms 边界停止、换代或叫停，此前的按键与完整回放逐项相同，此后只归中一次。
#[test]
fn spec_lock_interrupting_at_any_slice_keeps_the_prefix_and_ends_neutral() {
    let (full, _) = replay(HOLD, First::Unchecked, &[]);
    let at = |line: &str| line.split_once(' ').unwrap().0.parse::<u64>().unwrap();
    for event in [Inject::Cancel, Inject::Video, Inject::StopHit] {
        // 等待按 10 ms 分片，175 ms 处的抬键前有一段 5 ms 尾片。
        for stop in (10..=200).step_by(10) {
            let (keys, end) = replay(HOLD, First::Unchecked, &[(stop, event)]);
            // 停止在到点后的首个分片醒来时生效。
            let stopped_at = keys.last().map(|line| at(line)).unwrap();
            let mut expected: Vec<_> = full
                .iter()
                .filter(|line| at(line) < stop)
                .cloned()
                .collect();
            if expected.last().is_some_and(|line| !line.ends_with(" -")) {
                expected.push(format!("{stopped_at} -"));
            }
            assert_eq!(keys, expected, "{event:?} {stop} {end}");
            assert!(stopped_at < stop + 10, "{event:?} {stop}");
        }
    }
}
