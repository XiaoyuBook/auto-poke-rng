//! PAD-05 通过真实定点倒计时驱动键盘通道和模拟串口。
#[allow(dead_code)]
#[path = "hunt/replay.rs"]
mod replay;

use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use bdsp_core_gateway::{GatewayError, GatewayHostPorts, HeadlessHostPorts, next_manual_edge};
use bdsp_rng::{
    generator::{Lead, ScanRange, StaticRequest, TrainerProfile, generate_static},
    species::encounter,
};
use controller_port::{
    ControllerError, ControllerPort, ManualChannelState, ManualInputChange, ManualInputEdge,
    SwitchButton, SwitchReport,
};
use core_scenarios::ViewPad;
use replay::{Replay, corpus, golden_seed};
use serde_json::{Value, json};
use video_hub::{CaptureSource, RawFrame, VideoError};

fn future_target_group(corpus: &Value) -> Value {
    let profile = TrainerProfile::default();
    let wanted = generate_static(
        &StaticRequest {
            seed: golden_seed(corpus),
            range: ScanRange {
                initial_adv: 0,
                extra_adv: 256,
                offset: 0,
            },
            encounter: *encounter(483, profile.version).unwrap(),
            profile,
            lead: Lead::None,
        },
        &[],
        None,
    )
    .unwrap()
    .into_iter()
    .find(|row| row.advances >= 60)
    .expect("应存在距当前至少 60 帧的未来候选");
    json!({"ivMin": wanted.ivs, "ivMax": wanted.ivs})
}

fn hunt_config(groups: Vec<Value>) -> Value {
    json!({
        "target":{"species":483,"groups":groups},"wakeBeforeCapture":false,"seedConfigId":"config_hunt_replay.json",
        "range":256,"maxWait":100000,"start":"capture","loop":{"kind":"once"},
        "delay":{"strategy":"fixed","base":0,"nextEstimate":0,"window":5},
        "shinyThresholdSec":0,"scripts":{"shiny":"shiny.txt"}
    })
}

fn wait_for_unlock(port: &ControllerPort) {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut changes = port.subscribe_output();
    loop {
        let output = changes.next_until(deadline).expect("等待收尾释放手柄");
        assert_ne!(output.manual_state, ManualChannelState::Enabled);
        if !output.input_locked() {
            return;
        }
    }
}

#[test]
fn reopening_virtual_pad_during_hunt_countdown_blocks_default_l() {
    let mut replay = Replay::new(|_, _, _| String::new(), |_| {});
    let port = replay.core.controller_port();
    let manual = port.manual_channel();
    let taps = port.subscribe_manual_tap();
    let press_l = |pressed| {
        // SPEC-LOCK: 复用原生钩子的键盘入队入口，默认物理 L 映射 Switch A。
        manual
            .submit_keyboard_with_age(
                ManualInputEdge {
                    connection_generation: port.output().connection_generation,
                    edge_seq: next_manual_edge(),
                    observed_at_ms: 0,
                    change: ManualInputChange::Button {
                        button: SwitchButton::A,
                        pressed,
                    },
                },
                Duration::ZERO,
            )
            .unwrap()
    };
    let corpus = corpus();
    assert_eq!(port.output().manual_state, ManualChannelState::Closed);
    // 选取距当前至少 60 帧的未来候选，保证停留在纯倒计时 waitTrigger 而不触发撞闪脚本。
    let run = replay.request(
        "hunt.start",
        json!({"config":hunt_config(vec![future_target_group(&corpus)])}),
    );
    replay.event("round.started", |_| true);
    replay.capture(1, &corpus);
    replay.event("phase", |event| event["phase"] == "waitTrigger");
    assert!(!port.output().lease_active, "倒计时不持有动作租约");
    let count_a = || {
        replay
            .reports()
            .iter()
            .filter(|report| report.buttons == [SwitchButton::A])
            .count()
    };
    let before = count_a();
    // SPEC-LOCK: 重开浮窗请求启用，是否拦截由串口仲裁决定。
    let _ = manual.set_state(ManualChannelState::Enabled);
    if press_l(true) {
        taps.recv_timeout(Duration::from_secs(2)).unwrap();
    }
    assert_eq!(count_a() - before, 0, "撞闪倒计时收到手动 A");
    assert!(!press_l(false));

    replay.request("task.stop", json!({"runId":run["runId"]}));
    replay.event("run.stopped", |event| {
        event["report"]["runId"] == run["runId"]
    });
    wait_for_unlock(&port);
    manual.set_state(ManualChannelState::Enabled).unwrap();
    assert!(press_l(true));
    taps.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(press_l(false));
    assert_eq!(count_a() - before, 1, "主动接管后只收到一次手动 A");
    replay.shutdown();
}

struct FaultCapture(mpsc::Receiver<VideoError>);

impl CaptureSource for FaultCapture {
    fn next_frame(&mut self, timeout_ms: u64) -> Result<Arc<RawFrame>, VideoError> {
        Err(self
            .0
            .recv_timeout(Duration::from_millis(timeout_ms))
            .unwrap_or(VideoError::NoFrames))
    }

    fn stop(&mut self, _: u64) -> Result<(), VideoError> {
        Ok(())
    }
}

#[test]
fn reservation_releases_after_natural_round_end_and_video_fault_protection() {
    let corpus = corpus();
    for fault in [false, true] {
        let mut replay = Replay::new(|_, _, _| String::new(), |_| {});
        let (fault_tx, fault_rx) = mpsc::channel();
        if fault {
            replay
                .core
                .video_capture()
                .lock()
                .unwrap()
                .start(FaultCapture(fault_rx), 1_000)
                .unwrap();
            replay.frame(2, 0);
        }
        let port = replay.core.controller_port();
        let manual = port.manual_channel();
        let groups = if fault {
            vec![future_target_group(&corpus)]
        } else {
            vec![json!({"ivMin":[31,31,31,31,31,31]})]
        };
        let run = replay.request("hunt.start", json!({"config":hunt_config(groups)}));
        replay.event("round.started", |_| true);
        assert_eq!(
            manual.set_state(ManualChannelState::Enabled),
            Err(ControllerError::Busy)
        );
        let captured = replay.capture(1, &corpus);
        if fault {
            replay.event("phase", |event| event["phase"] == "waitTrigger");
            replay.frame(captured + 1, 2);
            let before = replay.reports().len();
            let gate = replay.serial.block_next_write();
            fault_tx
                .send(VideoError::Backend("测试采集故障".into()))
                .unwrap();
            assert!(gate.wait_until_entered(Instant::now() + replay::WAIT));
            // SPEC-LOCK: 真实硬故障归中未结算时不可抢回控制，保护 HOME 仍能发出。
            assert_eq!(
                manual.set_state(ManualChannelState::Enabled),
                Err(ControllerError::Busy)
            );
            gate.release();
            replay.release_after(before, |report| report.buttons == [SwitchButton::Home]);
        }
        let stopped = replay.event("run.stopped", |event| {
            event["report"]["runId"] == run["runId"]
        });
        if fault {
            assert_eq!(stopped["report"]["code"], "deviceLost");
        } else {
            assert_eq!(stopped["report"]["code"], "noCandidate");
        }
        // SPEC-LOCK: run.stopped 广播时任务预留必须已经释放，避免界面立刻接管撞上 Busy。
        assert!(!port.output().automation_reserved);
        manual.set_state(ManualChannelState::Enabled).unwrap();
        replay.shutdown();
    }
}

/// 浮窗在每个阶段的处置。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pad {
    /// 全程不碰浮窗，作为基准。
    None,
    /// 每个阶段都打开、试着操作、再关闭。
    Toggle,
    /// 第一个阶段打开后一直留着。
    Stay,
}

/// 一次回放写出的全部报告及其时刻（微秒），以及流程公布的阶段与结果。
#[derive(Debug, PartialEq)]
struct Trace {
    writes: Vec<(u64, SwitchReport)>,
    steps: Vec<Value>,
}

/// SPEC-LOCK：从准备到收尾跑完一轮定点，每个阶段按 `pad` 处置浮窗。`stop` 在倒计时点停止按钮。
fn run_with_pad(pad: Pad, stop: bool) -> Trace {
    let corpus = corpus();
    // 准备阶段：运行已占用手柄、尚未登记，宿主正在接管键盘。
    let (entered, at_takeover) = mpsc::channel();
    let (resume, wait) = mpsc::channel::<()>();
    let mut replay = Replay::new(
        |_, _, _| String::new(),
        move |options| {
            options.host = Arc::new(PausedTakeover {
                inner: HeadlessHostPorts::default(),
                entered,
                wait: Mutex::new(wait),
            });
        },
    );
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (log, clock) = (writes.clone(), replay.clock.clone());
    replay.serial.observe_reports(move |report| {
        let at = arbiter::Clock::now_us(&*clock);
        log.lock().unwrap().push((at, report.clone()));
    });
    let steps = replay.core.subscribe_events();
    let port = replay.core.controller_port();
    let mut view = ViewPad::new(&replay.core);
    let mut opened = false;
    let mut visit = |stage: &str| {
        if pad == Pad::None {
            return;
        }
        assert!(port.output().automation_reserved, "{stage}");
        let before = port.output().report;
        if !std::mem::replace(&mut opened, pad == Pad::Stay) {
            view.open();
        }
        view.assert_locked();
        if pad == Pad::Toggle {
            view.close();
        }
        assert_eq!(port.output().report, before, "{stage}：浮窗改动了手柄状态");
    };

    let mut config = hunt_config(vec![future_target_group(&corpus)]);
    config["start"] = json!("script");
    config["scripts"]["seed"] = json!("seed.txt");
    let run = thread::scope(|scope| {
        let core = &replay.core;
        let start = scope.spawn(|| core.request("hunt.start", json!({"config": config})));
        // 发送端归这一段所有：断言失败时随之丢弃，启动线程得以结束，用例失败而不是卡住。
        let resume = resume;
        at_takeover.recv_timeout(replay::WAIT).unwrap();
        visit("准备");
        resume.send(()).unwrap();
        start.join().unwrap().unwrap()
    });
    let pressed = replay.pressed_index(0, |r| r.buttons == [SwitchButton::Zl]);
    visit("脚本按住键");
    // 收尾归中正在写串口时开关浮窗，写完后才能继续。
    // 松键时刻从按下时刻算起：倒计时可能多推进一步才看到按键，不影响按下和松开的时刻。
    let writing = |replay: &Replay, visit: &mut dyn FnMut(&str), stage: &str| {
        let gate = replay.serial.block_next_write();
        let pressed_us = writes.lock().unwrap().last().unwrap().0;
        replay.clock.tick_to(pressed_us / 1_000 + 100);
        assert!(gate.wait_until_entered(Instant::now() + replay::WAIT));
        visit(stage);
        gate.release();
    };
    writing(&replay, &mut visit, "脚本松键");
    assert!(
        replay
            .serial
            .wait_for_reports(pressed + 2, Instant::now() + replay::WAIT)
    );
    replay.event("phase", |event| event["phase"] == "capture");
    visit("脚本间隙");
    replay.capture(1, &corpus);
    replay.event("phase", |event| event["phase"] == "search");
    visit("搜索");
    let locked = replay.event("target.locked", |_| true);
    replay.event("phase", |event| event["phase"] == "waitTrigger");
    visit("倒计时");
    if stop {
        replay.request("task.stop", json!({"runId": run["runId"]}));
    } else {
        // 倒计时按虚拟时钟推进到首键，两次运行的步长相同。
        let from = replay.capture_fence;
        while replay.reports().len() <= from {
            replay
                .clock
                .tick_to(arbiter::Clock::now_ms(&*replay.clock) + 5);
        }
        replay.pressed_index(from, |r| r.buttons == [SwitchButton::A]);
        visit("撞闪按住键");
        writing(&replay, &mut visit, "收尾归中");
    }
    let stopped = replay.event("run.stopped", |event| {
        event["report"]["runId"] == run["runId"]
    });
    assert_eq!(
        stopped["report"]["code"],
        if stop { "userStopped" } else { "completed" },
        "{stopped}"
    );
    wait_for_unlock(&port);
    assert_eq!(port.output().report, SwitchReport::NEUTRAL);
    if pad == Pad::Stay {
        // 运行结束后浮窗停在待机，不会自动回到控制。
        assert_eq!(port.output().manual_state, ManualChannelState::Standby);
    }
    replay.shutdown();
    let writes = writes.lock().unwrap().clone();
    // 只比较流程自己公布的阶段和结果，手柄画面与活动广播按采样合并，条数不固定。
    let steps = steps
        .try_iter()
        .map(|envelope| envelope.event)
        .filter_map(|event| match event["type"].as_str() {
            Some("phase") => Some(json!([event["round"], event["phase"]])),
            Some("run.stopped") => Some(json!([
                event["report"]["code"],
                event["report"]["title"],
                event["report"]["detail"],
                event["report"]["inputsStopped"],
                event["report"]["controllerNeutral"],
            ])),
            _ => None,
        })
        .chain([locked["candidate"]["adv"].clone()])
        .collect();
    Trace { writes, steps }
}

/// 在接管键盘的那一刻停住启动，直到放行。发送端丢弃时直接继续。
struct PausedTakeover {
    inner: HeadlessHostPorts,
    entered: mpsc::Sender<()>,
    wait: Mutex<mpsc::Receiver<()>>,
}

impl GatewayHostPorts for PausedTakeover {
    fn takeover(&self) -> Result<(), GatewayError> {
        let _ = self.entered.send(());
        let _ = self.wait.lock().unwrap().recv();
        Ok(())
    }
    fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
        self.inner.write_clipboard(text)
    }
    fn save_path(&self, name: &str) -> Result<Option<std::path::PathBuf>, GatewayError> {
        self.inner.save_path(name)
    }
    fn toast(&self, event: &notifier::TerminalEvent) -> Result<(), GatewayError> {
        self.inner.toast(event)
    }
    fn secret_cipher(&self) -> Arc<dyn notifier::SecretCipher> {
        self.inner.secret_cipher()
    }
}

/// SPEC-LOCK：准备、搜索、倒计时、脚本间隙、按键和收尾期间开关只看浮窗，串口写入与时刻逐项相同；
/// 期间点击恢复控制、按映射键都被拦截，停止按钮照常停机归中。
#[test]
fn view_only_pad_leaves_every_stage_of_a_hunt_unchanged() {
    for stop in [false, true] {
        let baseline = run_with_pad(Pad::None, stop);
        assert_eq!(baseline.writes.last().unwrap().1, SwitchReport::NEUTRAL);
        for pad in [Pad::Toggle, Pad::Stay] {
            assert_eq!(run_with_pad(pad, stop), baseline, "{pad:?} stop={stop}");
        }
    }
}

/// SPEC-LOCK：浮窗显示的就是控制器已写出的报告，流程自己的按键也会广播给它。
#[test]
fn view_only_pad_shows_the_keys_the_task_really_sends() {
    let replay = Replay::new(|_, _, _| String::new(), |_| {});
    let events = replay.core.subscribe_events();
    let mut config = hunt_config(vec![json!({})]);
    config["start"] = json!("script");
    config["scripts"]["seed"] = json!("seed.txt");
    replay.request("hunt.start", json!({"config": config}));
    replay.pressed_index(0, |r| r.buttons == [SwitchButton::Zl]);
    // 流程按住键之后才打开浮窗，重连快照里也要有当前按键。
    let mut view = ViewPad::new(&replay.core);
    view.open();
    let shown = |buttons: Value| {
        let deadline = Instant::now() + replay::WAIT;
        loop {
            let event = events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("等待手柄画面更新")
                .event;
            if event["type"] == "controller.output" && event["buttons"] == buttons {
                return;
            }
        }
    };
    shown(json!(["ZL"]));
    let snapshot = replay.core.snapshot_bundle().events;
    assert!(
        snapshot
            .iter()
            .any(|e| e["type"] == "controller.output" && e["buttons"] == json!(["ZL"]))
    );
    replay.release_after(0, |r| r.buttons == [SwitchButton::Zl]);
    shown(json!([]));
    view.close();
    core_scenarios::press_stop(&replay.core);
    replay.shutdown();
}
