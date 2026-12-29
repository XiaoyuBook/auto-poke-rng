//! 运行生命周期：任意时刻停止、停机回执与运行终态。

use super::*;
use crate::runs::RunTerminal;
use arbiter::{RunPermit, RunSlotState, StopOutcome};
use notifier::TerminalStatus;
use std::sync::{atomic::AtomicUsize, mpsc};

/// 一次运行登记后的令牌，用来在结束后取回它的停机回执。
fn receipt(gateway: &CoreGateway, permit: &RunPermit) -> Arc<StopOutcome> {
    gateway
        .arbiter
        .request_stop(permit, std::time::Instant::now())
        .expect("运行已结束或仍是当前运行")
        .try_outcome()
        .expect("运行收尾后回执已经发布")
}

fn assert_released(rig: &Rig, context: &str) {
    let output = rig.gateway.controller.output();
    assert!(
        !output.lease_active && !output.automation_reserved,
        "{context}"
    );
    assert_eq!(
        output.report,
        controller_port::SwitchReport::NEUTRAL,
        "{context}"
    );
    assert_eq!(rig.gateway.arbiter.state(), RunSlotState::Idle, "{context}");
    assert!(rig.gateway.stoppable_run().is_none(), "{context}");
    assert_eq!(rig.gateway.frlg_busy(), None, "{context}");
}

/// 等本次运行收尾。每次复核都会推进虚拟时钟，只有 20 秒内没有任何推进才判定为卡住，
/// 因此测试机繁忙、识图变慢不算失败（R.4）。
fn wait_by_progress(stage: &Stage) -> Value {
    let mut last = (
        arbiter::Clock::now_ms(&*stage.clock),
        std::time::Instant::now(),
    );
    loop {
        if let Some(state) = stage.rig.gateway.script_state_if_idle() {
            return state;
        }
        let now = arbiter::Clock::now_ms(&*stage.clock);
        if now != last.0 {
            last = (now, std::time::Instant::now());
        }
        assert!(last.1.elapsed() < Duration::from_secs(20), "运行不再推进");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[derive(Clone, Copy, Debug)]
enum Stop {
    /// 两个停止命令共用的按编号停止。
    Numbered,
    /// 停止命令在另一条线程上处理，与正式宿主的工作线程相同。
    OtherThread,
    /// 页面上的停止按钮。
    Script,
    /// 前端按 `runId` 停止。
    Task,
}

/// SPEC-LOCK / FR-15、16、30、63 性质：准备期与运行期共用同一串复核。停止在任意一次复核到达，都只结束
/// 这一次运行：之后不再按新键、手柄归中、槽位与预留释放，并留下归中成功的停机回执。
/// 每次运行全程都在重放上一轮的迟到停止，它若误伤本轮，本轮就到不了选定的那一次复核。
#[test]
fn stopping_at_any_check_ends_only_that_run_and_leaves_a_receipt() {
    let stage = Stage::new("any-check");
    let gateway = stage.rig.gateway.clone();
    // 先不停止地走到第二个键，数出准备期与全程各有几次复核。画面和时钟只随复核推进，次数每次相同。
    let total = Arc::new(AtomicUsize::new(0));
    let preparing = Arc::new(AtomicUsize::new(0));
    let (all, before) = (total.clone(), preparing.clone());
    let keys = stage.keys.clone();
    stage.play(move |gateway, _| {
        all.fetch_add(1, Ordering::AcqRel);
        if gateway.frlg_busy() == Some("preparing") {
            before.fetch_add(1, Ordering::AcqRel);
        }
        if keys.lock().unwrap().len() == 2 {
            gateway.press_stop();
        }
    });
    stage.start();
    wait_by_progress(&stage);
    let (total, preparing) = (
        total.load(Ordering::Acquire),
        preparing.load(Ordering::Acquire),
    );
    assert!(
        preparing >= 4 && total > preparing + 20,
        "{preparing}/{total}"
    );

    // 准备期每一次复核都试，运行期随机取样。
    let mut seed = 0x9e37_79b9_u64;
    let mut random = move |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as usize
    };
    let moments: Vec<usize> = (1..=preparing)
        .chain((0..12).map(|_| preparing + 1 + random(total - preparing)))
        .collect();
    let mut previous = None::<RunPermit>;
    for (case, target) in moments.into_iter().enumerate() {
        let how = [Stop::Numbered, Stop::OtherThread, Stop::Script, Stop::Task][case % 4];
        let context = format!("第 {case} 例 第 {target}/{total} 次复核 {how:?}");
        let presses = stage.rig.presses();
        let checks = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(Mutex::new(None::<(RunPermit, usize)>));
        let (count, seen, stale) = (checks.clone(), stopped.clone(), previous.take());
        let keys = stage.keys.clone();
        stage.play(move |gateway, moment| {
            if let Some(stale) = &stale {
                assert!(stale.run_number() < moment.run);
                gateway.stop_run(stale.run_number());
                let id = json!({"runId": stale.run_id()});
                gateway.request("task.stop", id).unwrap();
            }
            let at = count.fetch_add(1, Ordering::AcqRel) + 1;
            if at == target {
                let permit = gateway.runs.permit().expect("复核期间必有登记");
                assert_eq!(permit.run_number(), moment.run);
                let held = keys.lock().unwrap().len();
                *seen.lock().unwrap() = Some((permit.clone(), held));
                match how {
                    Stop::Numbered => gateway.stop_run(moment.run),
                    Stop::OtherThread => std::thread::scope(|scope| {
                        scope.spawn(|| gateway.press_stop()).join().unwrap();
                    }),
                    Stop::Script => {
                        gateway.request("scripts.stop", json!({})).unwrap();
                    }
                    Stop::Task => {
                        let id = json!({"runId": permit.run_id()});
                        gateway.request("task.stop", id).unwrap();
                    }
                }
            }
        });
        let started = stage
            .rig
            .start_native(init::playing_fixture(&stage.rig.dir));
        assert_eq!(started.is_err(), target <= preparing, "{context}");
        match started {
            Err(error) => assert_eq!(error.code.as_deref(), Some("STOPPED"), "{context}"),
            Ok(()) => {
                let state = wait_by_progress(&stage);
                assert_eq!(state["status"], "idle", "{context}: {state}");
                assert!(state["error"].is_null(), "{context}: {state}");
            }
        }
        let (permit, pressed) = stopped.lock().unwrap().take().expect(&context);
        assert_eq!(
            stage.rig.presses() - presses,
            pressed,
            "{context}：停止后又按了键"
        );
        assert_released(&stage.rig, &context);
        let outcome = receipt(&gateway, &permit);
        assert!(outcome.report.failures.is_empty(), "{context}: {outcome:?}");
        assert_eq!(outcome.flush.len(), 1, "{context}: {outcome:?}");
        assert_eq!(outcome.flush[0].resource, "controller", "{context}");
        previous = Some(permit);
    }
}

/// SPEC-LOCK / FR-16、63 性质：停止来自另一线程，落在受理、预留、归中、订阅、交接和首次识图之间的任意位置，
/// 包括两次复核之间。结果只有“未启动”或“已停止”两种，都不发游戏键，并留下归中成功的回执。
#[test]
fn a_concurrent_stop_never_slips_through_the_handoff() {
    let rig = Rig::new("race-stop", Some(None));
    let mut rejected = 0;
    for case in 0..60_u64 {
        let gateway = rig.gateway.clone();
        let (armed, ready) = mpsc::channel();
        let stopper = std::thread::spawn(move || {
            armed.send(()).unwrap();
            let run = loop {
                if let Some(run) = gateway.stoppable_run() {
                    break run;
                }
                std::hint::spin_loop();
            };
            // 延迟只用来改变落点，断言不依赖它落在哪一步。
            let until = std::time::Instant::now() + Duration::from_micros(case * case * 2);
            while std::time::Instant::now() < until {
                std::hint::spin_loop();
            }
            let permit = gateway.runs.permit();
            gateway.stop_run(run);
            permit
        });
        ready.recv().unwrap();
        let started = rig.start_native(init::unknown_screen_fixture(&rig.dir));
        let permit = stopper.join().unwrap();
        let state = rig.wait_idle();
        match started {
            Err(error) => {
                rejected += 1;
                assert_eq!(error.code.as_deref(), Some("STOPPED"), "{case}: {error}");
            }
            Ok(()) => assert_eq!(state["status"], "idle", "{case}: {state}"),
        }
        assert!(state["error"].is_null(), "{case}: {state}");
        assert_eq!(rig.presses(), 0, "{case}");
        assert_released(&rig, &case.to_string());
        if let Some(permit) = permit {
            let outcome = receipt(&rig.gateway, &permit);
            assert!(outcome.report.failures.is_empty(), "{case}: {outcome:?}");
        }
    }
    assert!(rejected > 0, "至少要有一次落在准备期");
}

/// SPEC-LOCK：停止后运行线程仍卡在识图时，槽位保持 `Stopping` 且没有回执，其他任务不能插进来；
/// 归中之后回执才发布。归中失败写进回执，不能报成已归中。
#[test]
fn the_receipt_waits_for_the_controller_and_reports_a_failed_release() {
    for fail in [false, true] {
        let rig = Rig::new("receipt", Some(None));
        let (seen_tx, seen) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
            seen_tx.send(()).unwrap();
            let _ = wait.recv();
        }));
        rig.start_native(init::unknown_screen_fixture(&rig.dir))
            .unwrap();
        seen.recv_timeout(Duration::from_secs(10)).unwrap();
        let permit = rig.gateway.runs.permit().unwrap();
        rig.gateway.stop_run(permit.run_number());
        let ticket = rig
            .gateway
            .arbiter
            .request_stop(&permit, std::time::Instant::now())
            .unwrap();
        assert!(ticket.try_outcome().is_none());
        assert_eq!(rig.gateway.arbiter.state(), RunSlotState::Stopping);
        assert_eq!(
            rig.gateway.script_snapshot_event()["state"]["status"],
            "stopping"
        );
        let error = rig.gateway.admit_checked().err().unwrap();
        assert_eq!(error.code.as_deref(), Some("RUN_BUSY"));
        // 编辑器脚本、测种和识别都从交互工具槽准入。
        let tools = rig.gateway.arbiter.interactive_tools();
        assert_eq!(
            tools.try_acquire().err(),
            Some(arbiter::AdmissionError::AutomationBusy)
        );
        if fail {
            inject(&rig.gateway, "devices.reconnectEasyCon");
        }
        go.send(()).unwrap();
        let state = rig.wait_idle();
        let outcome = ticket.try_outcome().expect("收尾后必有回执");
        if fail {
            assert_eq!(state["status"], "error", "{state}");
            assert_eq!(outcome.report.failures.len(), 1, "{outcome:?}");
            let failure = &outcome.report.failures[0];
            assert_eq!(failure.code, "neutral_failed", "{outcome:?}");
        } else {
            assert_eq!(state["status"], "idle", "{state}");
            assert!(outcome.report.failures.is_empty(), "{outcome:?}");
        }
        assert_eq!(rig.presses(), 0);
        assert_released(&rig, &format!("归中失败={fail}"));
    }
}

/// 记录弹窗内容的宿主。
struct ToastHost {
    inner: crate::HeadlessHostPorts,
    shown: mpsc::Sender<notifier::TerminalEvent>,
}

impl crate::GatewayHostPorts for ToastHost {
    fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
        self.inner.write_clipboard(text)
    }
    fn save_path(&self, suggested_name: &str) -> Result<Option<PathBuf>, GatewayError> {
        self.inner.save_path(suggested_name)
    }
    fn toast(&self, event: &notifier::TerminalEvent) -> Result<(), GatewayError> {
        self.shown
            .send(event.clone())
            .map_err(GatewayError::from_error)
    }
    fn secret_cipher(&self) -> Arc<dyn notifier::SecretCipher> {
        self.inner.secret_cipher()
    }
}

/// SPEC-16：成功、失败、线程异常和停止各发布一次终态，编号与登记的运行一致。成功和失败都弹窗，
/// 手动停止按既有默认不弹。任何一种结束之后都能立即开始下一次。
#[test]
fn every_ending_publishes_one_terminal_and_success_and_failure_show_a_toast() {
    let (shown, toasts) = mpsc::channel();
    let rig = Rig::with("terminal", Some(None), move |options| {
        options.host = Arc::new(ToastHost {
            inner: crate::HeadlessHostPorts::default(),
            shown,
        });
    });
    rig.gateway
        .request("notify.saveSettings", json!({"enabled": true}))
        .unwrap();
    let terminals = rig.gateway.subscribe_run_terminal();
    let endings: [(&str, TerminalStatus, &str); 4] = [
        ("完成", TerminalStatus::Completed, "本次运行已完成"),
        ("故障", TerminalStatus::Failed, "未找到菜单"),
        ("异常", TerminalStatus::Failed, "运行线程异常终止"),
        ("停止", TerminalStatus::Stopped, "已按请求停止"),
    ];
    for (ending, status, detail) in endings {
        let events = rig.gateway.subscribe_events();
        *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new({
            let gateway = rig.gateway.clone();
            move |_| match ending {
                "故障" => Err("未找到菜单".into()),
                "异常" => panic!("测试用的运行线程异常"),
                "停止" => {
                    gateway.press_stop();
                    Ok(())
                }
                _ => Ok(()),
            }
        }));
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        let run = rig.gateway.admit_checked().unwrap();
        let id = run.run_number().to_string();
        let hooks = FrlgRunHooks {
            initialization: init,
        };
        run.start(native::blocked_launch(&rig.dir), hooks).unwrap();
        rig.wait_idle();
        assert_released(&rig, ending);
        // SPEC-LOCK：运行槽排空后的扫描仍须被预留挡住；界面终态必须先于首次空闲。
        let mut busy = false;
        let mut terminal = false;
        loop {
            let event = events.recv_timeout(Duration::from_secs(5)).unwrap().event;
            if event["type"] == "script.state"
                && matches!(event["state"]["status"].as_str(), Some("idle" | "error"))
            {
                terminal = true;
            }
            if event["type"] == "app.activity" {
                if event["activity"]["busy"] == true {
                    busy = true;
                } else if busy {
                    break;
                }
            }
        }
        assert!(terminal, "{ending}：空闲早于界面终态");
        // 终态先于空闲发布，此时必已在队列中，且只有一条。
        let published: Vec<RunTerminal> = terminals.try_iter().collect();
        assert_eq!(published.len(), 1, "{ending}");
        let event = &published[0].event;
        assert_eq!((event.run_id.as_str(), event.status), (id.as_str(), status));
        assert!(event.detail.contains(detail), "{ending}: {event:?}");
        if status != TerminalStatus::Stopped {
            let toast = toasts.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(&toast, event, "{ending}");
        }
    }
    rig.gateway.shutdown_drain().unwrap();
    assert!(toasts.try_recv().is_err(), "手动停止默认不弹窗");
}

/// 正常结束的说明取流程写下的结论，不被其后的“结果已写入”盖掉；下一轮重新记录。
#[test]
fn the_completion_text_keeps_the_conclusion_of_the_round() {
    let outcome = Outcome::default();
    outcome.note("正在核对");
    outcome.note("Seed、消耗帧与目标物种一致，保留现场");
    outcome.settled.set(true);
    outcome.note("首轮校准完成，结果已写入 result.json");
    assert_eq!(
        outcome.text.borrow().as_deref(),
        Some("Seed、消耗帧与目标物种一致，保留现场")
    );
    outcome.settled.set(false);
    outcome.note("原生校准在能力页检测到闪光，保留现场");
    assert_eq!(
        outcome.text.take().as_deref(),
        Some("原生校准在能力页检测到闪光，保留现场")
    );
}

/// SPEC-FRLG：判出闪光之后，本轮写完结果、又说了别的话，结论都不变，收尾只能追加。
#[test]
fn the_shiny_conclusion_is_never_replaced() {
    const SHINY: &str = "原生校准在能力页检测到闪光，保留现场";
    for settled in [false, true] {
        let outcome = Outcome::default();
        outcome.note("第 1 轮能力没读出来，连续 1 轮");
        outcome.settled.set(settled);
        outcome.conclude(SHINY);
        outcome.note("候选有多解，保留全部帧位");
        outcome.settled.set(false);
        outcome.note("首轮校准完成，结果已写入 result.json");
        assert_eq!(outcome.text.borrow().as_deref(), Some(SHINY));
        outcome.append("归中失败：串口已断开");
        let text = outcome.text.take().unwrap();
        assert_eq!(text, format!("{SHINY}，归中失败：串口已断开"));
    }
}

/// SPEC-FRLG / SPEC-LOCK / SPEC-16：判出闪光后按住截图键时停止、断开伊机控或断流，以及之后流程报错、
/// 线程异常，终态、界面状态、日志和本轮记录都是遇闪。只写过截图键，手柄归中；归中失败照实写进回执，
/// 并追加在结论后面。
#[test]
fn a_shiny_stays_the_ending_whatever_happens_during_the_capture() {
    const SHINY: &str = "原生校准在战斗时差检测到闪光，保留现场";
    for (what, note) in [
        ("没有打断", None),
        ("scripts.stop", None),
        ("task.stop", None),
        ("devices.disconnectVideo", None),
        ("devices.reconnectVideo", None),
        ("devices.disconnectEasyCon", Some("归中失败")),
        ("devices.reconnectEasyCon", Some("归中失败")),
        ("之后报错", Some("磁盘已满")),
        ("之后异常", Some("运行线程异常终止")),
    ] {
        let stage = Stage::new("shiny-ending");
        let gateway = stage.rig.gateway.clone();
        let terminals = gateway.subscribe_run_terminal();
        let fired = if what.contains('.') {
            stage.play_with_fault_while_held(what)
        } else {
            stage.play(|_, _| {});
            Arc::new(AtomicBool::new(true))
        };
        *gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |flow| {
            flow.shiny("战斗时差");
            match what {
                "之后报错" => Err("磁盘已满".into()),
                "之后异常" => panic!("测试用的运行线程异常"),
                _ => Ok(()),
            }
        }));
        let mut init = init::unknown_screen_fixture(&stage.rig.dir);
        init.already_at_map = true;
        let run = gateway.admit_checked().unwrap();
        let permit = gateway.runs.permit().unwrap();
        let hooks = FrlgRunHooks {
            initialization: init,
        };
        let job = native::recording_launch(&stage.rig.dir);
        run.start(job, hooks).unwrap();
        let state = stage.rig.wait_idle();
        assert!(fired.load(Ordering::Acquire), "{what}");
        assert_eq!(state["status"], "idle", "{what}: {state}");
        assert!(state["error"].is_null(), "{what}: {state}");
        let published: Vec<RunTerminal> = terminals.try_iter().collect();
        assert_eq!(published.len(), 1, "{what}");
        let event = &published[0].event;
        assert_eq!(event.status, TerminalStatus::Completed, "{what}");
        assert!(event.detail.starts_with(SHINY), "{what}: {event:?}");
        match note {
            None => assert_eq!(event.detail, SHINY, "{what}"),
            Some(note) => assert!(event.detail.contains(note), "{what}: {event:?}"),
        }
        // 本轮记录与通知同一句。这里没有换轮，按键都记在第 0 轮。
        let keys = fs::read(stage.rig.dir.join("keys-0.json")).unwrap();
        let keys: Value = serde_json::from_slice(&keys).unwrap();
        assert_eq!(keys["ended"], event.detail, "{what}");
        // Issue #108：轮次记录同样写遇闪，说明与通知同一句，含追加的原因。
        let rows = gateway.request("records.rounds", json!({})).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1, "{what}: {rows}");
        assert_eq!(rows[0]["outcome"], "shiny", "{what}");
        assert_eq!(rows[0]["frlg"]["detail"], event.detail, "{what}");
        assert_eq!(stage.rig.presses(), 1, "{what}");
        assert_eq!(
            stage.keys(),
            [controller_port::SwitchButton::Capture],
            "{what}"
        );
        assert_released(&stage.rig, what);
        let trail = stage.rig.trail();
        assert!(trail.iter().any(|row| row == SHINY), "{what}");
        let told = trail.iter().any(|row| row.contains("收尾没有完成"));
        assert_eq!(told, note.is_some(), "{what}: {trail:?}");
        let outcome = receipt(&gateway, &permit);
        let failed = note == Some("归中失败");
        assert_eq!(outcome.report.failures.len(), usize::from(failed), "{what}");
    }
}

/// 让本轮立即正常结束的流程，画面从地图开始。
fn finish_at_once(rig: &Rig) -> init::Initialization {
    *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(|_| Ok(())));
    let mut init = init::unknown_screen_fixture(&rig.dir);
    init.already_at_map = true;
    init
}

/// SPEC-LOCK：登记一交还就能启动下一次，此刻上一次的终态必须已经发布，旧线程不会再改写状态。
/// 上一轮迟到的“停止中”同样不能落到新一轮上。
#[test]
fn a_released_registration_already_shows_the_final_state() {
    let rig = Rig::new("release-order", Some(None));
    let (seen, released) = mpsc::channel();
    let terminals = rig.gateway.subscribe_run_terminal();
    *rig.gateway.frlg.finish_hook.lock().unwrap() = Some(Box::new(move |gateway| {
        // SPEC-LOCK：通知终态已入队，此时仍持有预留；交还预留后界面才解锁。
        assert!(terminals.try_recv().is_ok());
        assert!(gateway.controller.output().automation_reserved);
        seen.send(gateway.runs.released()).unwrap();
    }));
    rig.start_native(finish_at_once(&rig)).unwrap();
    assert_eq!(rig.wait_idle()["status"], "idle");
    assert!(!released.recv().unwrap(), "发布终态之前登记已经交还");
    assert!(!rig.gateway.run_active());
    let run = 7;
    assert!(rig.gateway.begin_flow(run, false, || true));
    let status = || rig.gateway.script_snapshot_event()["state"]["status"].clone();
    rig.gateway.publish_flow_stopping(run - 1);
    assert_eq!(status(), "running");
    rig.gateway.publish_flow_stopping(run);
    assert_eq!(status(), "stopping");
    rig.gateway.finish_flow(Default::default(), || {});
}

/// SPEC-LOCK：火叶从准备、交接、识图、按住键到收尾的每一次复核都打开并关闭只看浮窗，
/// 手柄报告的次序和时刻与不开浮窗时相同；其间恢复控制被拒绝，浮窗停在待机。
#[test]
fn view_only_pad_at_every_check_leaves_the_run_unchanged() {
    use controller_port::{ManualChannelState, SwitchReport};
    let run = |pad: bool| {
        let stage = Stage::new("view-pad");
        let serial = controller_port::MockEasyConTransport::new();
        stage
            .rig
            .gateway
            .controller_port()
            .connect_with("COM17", Box::new(serial.clone()))
            .unwrap();
        let first = serial.reports().len();
        let times = Arc::new(Mutex::new(Vec::new()));
        let (log, clock) = (times.clone(), stage.clock.clone());
        serial.observe_reports(move |_| log.lock().unwrap().push(arbiter::Clock::now_ms(&*clock)));
        let preparing = Arc::new(AtomicUsize::new(0));
        let held = Arc::new(AtomicUsize::new(0));
        let (before, during) = (preparing.clone(), held.clone());
        let keys = stage.keys.clone();
        let mut generation = 0;
        let mut waits = None;
        let taken = Arc::new(AtomicBool::new(false));
        let breach = taken.clone();
        stage.play(move |gateway, moment| {
            if gateway.frlg_busy() == Some("preparing") {
                before.fetch_add(1, Ordering::AcqRel);
            } else {
                // 运行线程的等待只计虚拟时间，复核次数和按键时刻因此不受机器快慢影响（R.4）。
                waits.get_or_insert_with(sim::WaitClock::start);
            }
            if moment.held {
                during.fetch_add(1, Ordering::AcqRel);
            }
            // 受理后、预留前浮窗仍按空闲处理，此后全程只能查看。
            if pad && gateway.controller.output().automation_reserved {
                let manual = gateway.controller.manual_channel();
                generation += 1;
                manual.set_state(ManualChannelState::Standby).unwrap();
                gateway.gamepad_opening(generation);
                gateway.gamepad_opened(generation);
                // 复核在流程线程上执行，这里只记下结果，回到测试线程再断言。
                if manual.set_state(ManualChannelState::Enabled).is_ok()
                    || gateway.controller.output().manual_state != ManualChannelState::Standby
                {
                    breach.store(true, Ordering::Release);
                }
                manual.set_state(ManualChannelState::Closed).unwrap();
                gateway.gamepad_closed(generation);
            }
            if keys.lock().unwrap().len() == 2 {
                gateway.press_stop();
            }
        });
        stage.start();
        let state = wait_by_progress(&stage);
        assert_eq!(state["status"], "idle", "{state}");
        assert!(preparing.load(Ordering::Acquire) > 0 && held.load(Ordering::Acquire) > 0);
        assert!(!taken.load(Ordering::Acquire), "运行期间恢复了手动控制");
        assert_released(&stage.rig, "浮窗开关之后");
        let reports = serial.reports().split_off(first);
        let times = times.lock().unwrap().clone();
        assert_eq!(times.len(), reports.len());
        times.into_iter().zip(reports).collect::<Vec<_>>()
    };
    let baseline = run(false);
    let pressed = |r: &&(u64, SwitchReport)| r.1 != SwitchReport::NEUTRAL;
    assert_eq!(baseline.iter().filter(pressed).count(), 2);
    assert_eq!(run(true), baseline);
}

/// FR-63：订阅画面期间点停止，启动请求须返回 `STOPPED`，不能先报启动成功再停下。
#[test]
fn a_stop_during_the_final_subscription_rejects_the_start() {
    let stage = Stage::new("subscribe-stop");
    stage.play(|_, _| {});
    *stage.rig.gateway.frlg.resubscribe_hook.lock().unwrap() =
        Some(Box::new(|gateway| gateway.press_stop()));
    let error = stage
        .rig
        .start_native(init::playing_fixture(&stage.rig.dir))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("STOPPED"));
    assert_eq!(stage.rig.presses(), 0);
    assert_released(&stage.rig, "订阅期间停止");
}

/// 珍钻任务先占运行槽、写盘后才登记。这段时间启动火叶也按“另有自动任务”拒绝，且不碰手柄。
#[test]
fn an_unregistered_task_in_the_slot_reports_run_busy() {
    let rig = Rig::new("slot-busy", Some(None));
    let permit = arbiter::ReadinessChecker::default()
        .check_and_prepare(&(), &rig.gateway.arbiter, arbiter::StopPlan::default())
        .admission
        .unwrap();
    assert!(!rig.gateway.run_active());
    let error = rig
        .gateway
        .request("frlg.run", rig.native_cmd())
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("RUN_BUSY"));
    assert!(!permit.cancel_token().is_cancelled());
    rig.gateway.drain_run(&permit);
}

/// 采集流关闭时一直卡住，直到 `free` 的另一端放开。
struct StuckAudio {
    opened: std::sync::mpsc::Sender<String>,
    free: Arc<Mutex<std::sync::mpsc::Receiver<()>>>,
}

struct StuckStream(Arc<Mutex<std::sync::mpsc::Receiver<()>>>);

impl audio_hub::AudioBackend for StuckAudio {
    fn list_devices(&self) -> Result<Vec<audio_hub::AudioDeviceInfo>, audio_hub::AudioError> {
        Ok(vec![audio_hub::AudioDeviceInfo {
            id: "{mic}".into(),
            name: "采集卡".into(),
        }])
    }

    fn open_stream(
        &self,
        device: &str,
        _: &dyn audio_hub::AudioClock,
    ) -> Result<Box<dyn audio_hub::AudioStream>, audio_hub::AudioError> {
        self.opened.send(device.into()).unwrap();
        Ok(Box::new(StuckStream(self.free.clone())))
    }
}

impl audio_hub::AudioStream for StuckStream {
    fn format(&self) -> audio_hub::AudioFormat {
        audio_hub::AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        }
    }

    fn device_name(&self) -> &str {
        "采集卡"
    }

    fn read_packet(
        &mut self,
        _: &dyn audio_hub::AudioClock,
    ) -> Result<audio_hub::ReadPoll, audio_hub::AudioError> {
        Ok(audio_hub::ReadPoll::Empty)
    }
}

impl Drop for StuckStream {
    fn drop(&mut self) {
        // 发送端放开或丢弃时返回。用例失败时发送端随之丢弃，不会一直卡住。
        let _ = self.0.lock().unwrap().recv();
    }
}

/// SPEC-LOCK：运行一开始就打开选定的录音设备。设备关闭时卡住也不推迟归中、终态和下一次运行。
#[test]
fn a_stuck_recorder_never_holds_up_the_release() {
    let (opened, devices) = std::sync::mpsc::channel();
    let (free, gate) = std::sync::mpsc::channel();
    let rig = Rig::with("stuck-recorder", Some(None), |options| {
        options.audio = Some(Arc::new(StuckAudio {
            opened,
            free: Arc::new(Mutex::new(gate)),
        }));
    });
    let listed = rig.gateway.request("frlg.soundDevices", json!({})).unwrap();
    assert_eq!(listed, json!([{"id":"{mic}", "name":"采集卡"}]));
    for listening in [true, false] {
        let init = finish_at_once(&rig);
        let ticket = rig.gateway.admit_checked().unwrap();
        let hooks = FrlgRunHooks {
            initialization: init,
        };
        let (started, wait) = std::sync::mpsc::channel::<()>();
        let job = if listening {
            // 等设备确实打开之后流程才结束。
            *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |_| {
                wait.recv_timeout(Duration::from_secs(20)).unwrap();
                Ok(())
            }));
            native::listening_launch(&rig.dir, "{mic}")
        } else {
            native::blocked_launch(&rig.dir)
        };
        ticket.start(job, hooks).unwrap();
        if listening {
            let device = devices.recv_timeout(Duration::from_secs(20)).unwrap();
            assert_eq!(device, "{mic}");
            started.send(()).unwrap();
        }
        assert_eq!(rig.wait_idle()["status"], "idle");
        let output = rig.gateway.controller.output();
        assert!(!output.lease_active);
        assert_eq!(output.report, controller_port::SwitchReport::NEUTRAL);
    }
    // 第二次没有选录音设备，不打开任何设备。
    assert!(devices.try_recv().is_err());
    // 从请求入口启动时，选项里的录音设备要一直传到运行线程。
    let mut command = rig.native_cmd();
    command["options"]["soundDevice"] = json!("{mic}");
    rig.gateway.request("frlg.run", command).unwrap();
    let device = devices.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(device, "{mic}");
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    rig.wait_idle();
    drop(free);
}

/// 能打开的录音设备，`{gone}` 除外。打开和关闭各记一条，声音是固定的峰值 0.25。
struct Tone(std::sync::mpsc::Sender<String>);

struct ToneStream(std::sync::mpsc::Sender<String>, String);

impl audio_hub::AudioBackend for Tone {
    fn list_devices(&self) -> Result<Vec<audio_hub::AudioDeviceInfo>, audio_hub::AudioError> {
        Err(audio_hub::AudioError::Device("系统拒绝访问录音设备".into()))
    }

    fn open_stream(
        &self,
        device: &str,
        _: &dyn audio_hub::AudioClock,
    ) -> Result<Box<dyn audio_hub::AudioStream>, audio_hub::AudioError> {
        if device == "{gone}" {
            let reason = "找不到录音设备".into();
            return Err(audio_hub::AudioError::DeviceRemoved(reason));
        }
        self.0.send(format!("打开 {device}")).unwrap();
        Ok(Box::new(ToneStream(self.0.clone(), device.into())))
    }
}

impl audio_hub::AudioStream for ToneStream {
    fn format(&self) -> audio_hub::AudioFormat {
        audio_hub::AudioFormat {
            sample_rate: 48_000,
            channels: 1,
        }
    }

    fn device_name(&self) -> &str {
        "采集卡"
    }

    fn read_packet(
        &mut self,
        clock: &dyn audio_hub::AudioClock,
    ) -> Result<audio_hub::ReadPoll, audio_hub::AudioError> {
        std::thread::sleep(Duration::from_millis(5));
        Ok(audio_hub::ReadPoll::Packet(audio_hub::RawAudioPacket {
            timestamp_ns: clock.now_ns(),
            sample_rate: 48_000,
            channels: 1,
            silent: false,
            discontinuity: false,
            timestamp_error: false,
            samples: vec![0.25; 240],
        }))
    }
}

impl Drop for ToneStream {
    fn drop(&mut self) {
        let _ = self.0.send(format!("关闭 {}", self.1));
    }
}

/// #36：读音量时才打开设备，换设备或界面不再来读都会关掉。列不出或打不开时写明原因。
#[test]
fn the_sound_level_opens_and_closes_the_chosen_recorder() {
    let (seen, events) = std::sync::mpsc::channel();
    let rig = Rig::with("sound-level", None, |options| {
        options.audio = Some(Arc::new(Tone(seen)));
    });
    let next = || events.recv_timeout(Duration::from_secs(20)).unwrap();
    let level = |device: &str| {
        let payload = json!({"device": device});
        rig.gateway.request("frlg.soundLevel", payload)
    };
    let until = |device: &str, wanted: &str| {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let now = level(device).unwrap();
            // 接通后还要等第一块声音。
            if now["state"] == wanted && (wanted == "failed" || now["peak"] != 0.0) {
                return now;
            }
            assert!(std::time::Instant::now() < deadline, "{now}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let error = rig
        .gateway
        .request("frlg.soundDevices", json!({}))
        .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("AUDIO_UNAVAILABLE"));
    assert_eq!(error.message, "系统拒绝访问录音设备");
    let now = until("{a}", "connected");
    assert_eq!(
        now,
        json!({"state":"connected", "peak":0.25, "quiet":false})
    );
    assert_eq!(next(), "打开 {a}");
    let first = rig.gateway.frlg.meter.lock().unwrap().clone().unwrap();
    until("{b}", "connected");
    // 换设备当时就决定关闭上一个，不等它到期。
    assert!(!first.renew(video_hub::monotonic_ns()));
    let mut both = [next(), next()];
    both.sort();
    assert_eq!(both, ["关闭 {a}", "打开 {b}"]);
    let gone = until("{gone}", "failed");
    assert_eq!(gone["reason"], "找不到录音设备");
    assert_eq!(next(), "关闭 {b}");
    // 没有选设备时不打开任何东西。
    let error = level(" ").unwrap_err();
    assert_eq!(error.code.as_deref(), Some("AUDIO_UNAVAILABLE"));
    // 界面不再来读，到期后自己关掉。
    until("{a}", "connected");
    assert_eq!([next(), next()], ["打开 {a}", "关闭 {a}"]);
}

/// #36：系统没有录音功能时两个命令都写明原因，不冒充“一个设备也没有”。
#[test]
fn a_system_without_recording_says_so() {
    let rig = Rig::new("no-recording", None);
    if rig.gateway.audio.is_some() {
        return;
    }
    for (command, payload) in [
        ("frlg.soundDevices", json!({})),
        ("frlg.soundLevel", json!({"device":"{mic}"})),
    ] {
        let error = rig.gateway.request(command, payload).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("AUDIO_UNAVAILABLE"));
        assert_eq!(error.message, "此系统不支持录音");
    }
}

/// #36 / R.3：选目标时说能运行的，资格检查也要放行；说不能的，两边原因相同。逐个版本核对全部目标。
#[test]
fn every_listed_target_agrees_with_the_eligibility_check() {
    let rig = Rig::new("targets", None);
    let request = |command: &str, payload| rig.gateway.request(command, payload);
    let (mut ready, mut refused, mut unsearchable) = (0, 0, 0);
    // 同一组里结论相同，逐组取头尾两个；种类很多的野生地点之间也不会漏掉哪一种原因。
    for game in SUPPORTED_GAMES {
        let groups = request("frlg.targets", json!({"game": game})).unwrap();
        for group in groups.as_array().unwrap() {
            let names = group["pokemon"].as_array().unwrap();
            let wild = group["location"] != "";
            for name in [&names[0], &names[names.len() - 1]] {
                let (reason, needs) = (&group["reason"], group["needs"].as_array().unwrap());
                assert_eq!(needs.is_empty(), !reason.is_null(), "{group}");
                let method = if wild { "All Wild Methods" } else { "Static 1" };
                let command = json!({"request": {
                    "game": game, "sid": 38448, "method": method, "category": group["category"],
                    "location": group["location"], "pokemon": name, "minAdvances": 3000,
                    "directMode": true, "directSeed": if game.starts_with("fr") {"7422"} else {"997D"},
                    "directAdvances": 25296,
                }});
                // 能不能搜索与真正的搜索一致，搜不了的原因也相同。
                let plan = json!({"request": command["request"]});
                let search = request("frlg.plan", plan).err().map(|e| json!(e.message));
                if group["searchable"] == false {
                    assert_eq!(search.as_ref(), Some(reason), "{game} {group}");
                    unsearchable += 1;
                    continue;
                }
                assert!(search.is_none_or(|e| e != *reason), "{game} {group}");
                assert_ne!(name, "Unown");
                let reply = request("frlg.eligibility", command).unwrap();
                if game.contains("_jpn_") {
                    assert_eq!(group["category"], "Starter");
                    assert_eq!(reason, "日版目前只支持搜索方案，自动运行暂未接入");
                    continue;
                }
                assert_eq!(&reply["reason"], reason, "{game} {group}");
                assert_eq!(reply["canRun"], reason.is_null());
                // #104：未经实机验证的标记两边相同，都取自路线表。
                assert_eq!(reply.get("unverified"), group.get("unverified"), "{group}");
                *(if reason.is_null() {
                    &mut ready
                } else {
                    &mut refused
                }) += 1;
            }
        }
    }
    assert!(
        ready > 500 && refused > 20 && unsearchable > 0,
        "{ready} {refused}"
    );
    let error = request("frlg.targets", json!({"game": "bd"})).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("INVALID_PAYLOAD"));
}

#[test]
fn frlg_device_owner_matches_the_reference_through_release() {
    // SPEC-LOCK：准备期没有按键租约，仍应与运行期一样显示编辑器占用。
    fn check(gateway: &CoreGateway, owner: Option<&str>) {
        gateway.sync_devices();
        let reference = gateway.reference_devices();
        let snapshot = gateway.snapshot_bundle();
        let status = snapshot
            .events
            .iter()
            .find(|e| e["type"] == "device.status")
            .unwrap();
        assert_eq!(
            reference["easycon"].get("busyBy"),
            owner.map(Value::from).as_ref()
        );
        assert_eq!(status["devices"]["easycon"], reference["easycon"]);
    }
    let rig = Rig::with("frlg-owner", Some(None), |options| {
        options.manual_scan = true
    });
    let run = rig.gateway.admit_checked().unwrap();
    check(&rig.gateway, Some("editor"));
    let mut initialization = init::unknown_screen_fixture(&rig.dir);
    initialization.already_at_map = true;
    let gateway = rig.gateway.clone();
    *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |_| {
        check(&gateway, Some("editor"));
        Ok(())
    }));
    run.start(
        native::blocked_launch(&rig.dir),
        FrlgRunHooks { initialization },
    )
    .unwrap();
    assert_eq!(rig.wait_idle()["status"], "idle");
    check(&rig.gateway, None);
}
