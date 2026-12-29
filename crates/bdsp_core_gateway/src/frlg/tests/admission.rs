use super::*;

/// FR-27：准备期间断开或重连伊机控（连接代变化），交接按换代拒绝，零按键。
#[test]
fn fr27_controller_change_during_preparation_never_starts() {
    for command in ["devices.reconnectEasyCon", "devices.disconnectEasyCon"] {
        let rig = Rig::new("fr27-gen", Some(None));
        let ticket = rig.gateway.admit_checked().unwrap();
        rig.gateway
            .request(command, json!({"port": crate::VIRTUAL_EASYCON_PORT}))
            .unwrap();
        let error = rig
            .gateway
            .start_calibration(
                native::blocked_launch(&rig.dir),
                FrlgRunHooks {
                    initialization: init::unknown_screen_fixture(&rig.dir),
                },
                ticket,
            )
            .unwrap_err();
        // 换代先于令牌检查，即使断开同时取消了令牌，也报具体的设备原因（FR-46）。
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "CONTROLLER_LOST",
            "{command}"
        );
        assert_eq!(rig.presses(), 0, "{command}: {:?}", rig.trail());
    }
    // 连接代不同但未经取消（例如重连事件尚未传到）时，复核本身也拒绝。
    let rig = Rig::new("fr27-check", Some(None));
    let mut ticket = rig.gateway.admit_checked().unwrap();
    ticket.controller_generation += 1;
    let error = rig
        .gateway
        .start_calibration(
            native::blocked_launch(&rig.dir),
            FrlgRunHooks {
                initialization: init::unknown_screen_fixture(&rig.dir),
            },
            ticket,
        )
        .unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap()["code"],
        "CONTROLLER_LOST"
    );
    assert_eq!(rig.presses(), 0);
}

/// 准备完成后关窗，等到 `reached` 成立再交接，返回错误码。交接须不启动、零按键并交还手柄。
/// `fence_drain` 为真时占住设备转换锁，把排空停在“已宣布关窗、尚未取消运行”之间，直到交接返回。
fn hand_off_while_closing(fence_drain: bool, reached: fn(&CoreGateway) -> bool) -> Value {
    let rig = Rig::new("fr27-close", Some(None));
    let serial = controller_port::MockEasyConTransport::new();
    rig.gateway
        .controller_port()
        .connect_with("COM17", Box::new(serial.clone()))
        .unwrap();
    let ticket = rig.gateway.admit_checked().unwrap();
    let fence = fence_drain.then(|| rig.gateway.devices.transition.lock().unwrap());
    let gateway = rig.gateway.clone();
    let drain = std::thread::spawn(move || gateway.shutdown_drain());
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !reached(&rig.gateway) {
        assert!(std::time::Instant::now() < deadline, "关窗未到达指定阶段");
        std::thread::yield_now();
    }
    // 先存下结果，放锁后再断言。持锁时断言失败会让锁中毒，析构里的排空随之 panic，整个测试进程中止。
    let result = rig.gateway.start_calibration(
        native::blocked_launch(&rig.dir),
        FrlgRunHooks {
            initialization: init::unknown_screen_fixture(&rig.dir),
        },
        ticket,
    );
    let run = rig.gateway.stoppable_run();
    let locked = rig.gateway.controller.output().input_locked();
    drop(fence);
    let error = result.unwrap_err();
    assert!(run.is_none(), "任务没有启动");
    assert!(!locked, "手柄没有交还");
    // 凭据交还后排空能在预算内结束，串口由排空自己归中。
    drain.join().unwrap().unwrap();
    assert!(
        serial
            .reports()
            .iter()
            .all(|report| *report == controller_port::SwitchReport::NEUTRAL),
        "{:?}",
        serial.reports()
    );
    serde_json::to_value(&error).unwrap()["code"].clone()
}

/// FR-27：关窗已宣布、排空还没取消运行时交接，令牌仍有效，由创建工作线程的关窗检查拒绝。
/// 此时的错误码与关窗后其他请求相同。
#[test]
fn fr27_handoff_after_closing_but_before_the_drain_is_refused_as_shutting_down() {
    assert_eq!(
        hand_off_while_closing(true, |gateway| gateway.closing()),
        "SHUTTING_DOWN"
    );
}

/// FR-27：排空已取消准备中的运行后交接，按停止拒绝。
#[test]
fn fr27_handoff_after_the_drain_cancelled_the_run_is_refused_as_stopped() {
    let cancelled = |gateway: &CoreGateway| {
        let permit = gateway.runs.permit().expect("准备期间已登记");
        permit.cancel_token().is_cancelled()
    };
    assert_eq!(hand_off_while_closing(false, cancelled), "STOPPED");
}

/// AUT.2：`frlg.run` 受理即流程开始。伊机控未连接时直接拒绝、不登记不准备；
/// 已连接时受理后立刻预留手柄，准备失败（如目标帧低于下界）也随凭据撤销预留，
/// 之后手动通道可以重新启用，全程零游戏键。
#[test]
fn frlg_run_locks_the_controller_from_admission_and_releases_it_on_any_failure() {
    let rig = Rig::new("lock-admission", Some(None));
    let mut low_adv = rig.native_cmd();
    low_adv["request"]["minAdvances"] = json!(0);
    low_adv["request"]["directAdvances"] = json!(19);
    // 1. 未连接伊机控：受理前拒绝，不登记准备态。
    rig.gateway
        .request("devices.disconnectEasyCon", json!({}))
        .unwrap();
    let error = rig
        .gateway
        .request("frlg.run", low_adv.clone())
        .unwrap_err();
    assert!(error.to_string().contains("请先连接伊机控"), "{error:?}");
    assert_eq!(rig.gateway.frlg_busy(), None);
    // 2. 已连接：准备期间手柄已被预留；准备失败后预留随凭据撤销。
    rig.gateway
        .request(
            "devices.connectEasyCon",
            json!({"port": crate::VIRTUAL_EASYCON_PORT}),
        )
        .unwrap();
    let locked = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&locked);
    *rig.gateway.frlg.read_package_hook.lock().unwrap() =
        Some(Box::new(move |gateway: &CoreGateway| {
            let output = gateway.controller.output();
            *seen.lock().unwrap() = Some(output.automation_reserved && output.input_locked());
        }));
    let error = rig.gateway.request("frlg.run", low_adv).unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap()["code"],
        "PROJECT_FAILED"
    );
    assert_eq!(*locked.lock().unwrap(), Some(true), "准备期间应已预留手柄");
    let output = rig.gateway.controller.output();
    assert!(!output.automation_reserved && !output.input_locked());
    assert_eq!(rig.gateway.frlg_busy(), None);
    rig.gateway
        .controller
        .manual_channel()
        .set_state(controller_port::ManualChannelState::Enabled)
        .unwrap();
    assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
}

/// FR-33：没有 planId 的非直接指定请求不跑不可取消的完整搜索，立即拒绝。
#[test]
fn requests_without_a_plan_id_must_use_direct_mode() {
    let rig = Rig::new("fr33", None);
    let command = |direct: bool| {
        json!({
            "request": {
                "game": "fr_nx2", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "shiny": "Any", "minAdvances": 0, "maxAdvances": 2000,
                "directMode": direct, "directSeed": "7422", "directAdvances": 25296,
            },
            "options": {},
        })
    };
    let started = std::time::Instant::now();
    let eligibility = rig
        .gateway
        .request("frlg.eligibility", command(false))
        .unwrap();
    assert_eq!(eligibility["canRun"], false);
    assert_eq!(eligibility["code"], "INVALID_REQUEST");
    let error = rig.gateway.request("frlg.run", command(false)).unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap()["code"],
        "INVALID_REQUEST"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "不应先跑完整搜索"
    );
    // 直接指定模式照常通过方案与原生资格检查。
    let eligibility = rig
        .gateway
        .request("frlg.eligibility", command(true))
        .unwrap();
    assert_eq!(eligibility["canRun"], true, "{eligibility}");
}

/// FR-16：停止按钮取消发起时的火红叶绿原生运行：
/// 阻塞识图后不再发键；准备中的请求不再启动；运行中立即停机归中。
/// 旧会话的停止不影响随后的新运行。
#[test]
fn stop_button_cancels_the_frlg_run_it_finds() {
    // 1. 阻塞识图：画面本可授权 HOME，放行后不发键、以 idle 收尾；同一网关下一次运行不受旧停止影响。
    let stage = Stage::new("esc-match");
    stage.play(|_, _| {});
    let rig = &stage.rig;
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
        let _ = seen_tx.send(());
        let _ = go_rx.recv();
    }));
    stage.start();
    seen_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    rig.gateway.press_stop();
    go_tx.send(()).unwrap();
    let state = rig.wait_idle();
    assert_eq!(state["status"], "idle", "{state}");
    assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
    rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    rig.wait_idle();

    // 2. 准备中：紧停之后交接被拒绝，零按键；准备登记撤销后可以重新开始。
    let rig = Rig::new("esc-prepare", Some(None));
    let ticket = rig.gateway.admit_checked().unwrap();
    rig.gateway.press_stop();
    let error = rig
        .gateway
        .start_calibration(
            native::blocked_launch(&rig.dir),
            FrlgRunHooks {
                initialization: init::unknown_screen_fixture(&rig.dir),
            },
            ticket,
        )
        .unwrap_err();
    assert_eq!(serde_json::to_value(&error).unwrap()["code"], "STOPPED");
    assert_eq!(rig.presses(), 0);
    rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    rig.wait_idle();

    // 3. 运行中：按住 HOME 期间紧停，立即归中并以无错的 idle 收尾，不再按下一键。
    let stage = Stage::new("esc-run");
    let fired = stage.play_with_fault_while_held("task.stop");
    stage.start();
    let state = stage.rig.wait_idle();
    assert!(fired.load(Ordering::Acquire), "紧停须在按住期间到达");
    stage.assert_only_home("task.stop");
    assert_eq!(state["status"], "idle", "{state}");
    assert!(state["error"].is_null(), "{state}");
}

/// FR-16：原生运行目录已写好、`frlg.run` 尚未返回时停止或换源：零按键、回收未启动的目录，
/// 之后的新请求仍可启动。
#[test]
fn stop_or_new_video_during_preparation_never_starts_the_run() {
    let projects = |rig: &Rig| {
        fs::read_dir(rig.dir.join("frlg").join("native-runs"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    for (command, code) in [
        ("scripts.stop", "STOPPED"),
        ("devices.reconnectVideo", "VIDEO_UNAVAILABLE"),
    ] {
        let rig = Rig::new("prepare", Some(None));
        let observed = std::sync::Arc::new(std::sync::Mutex::new(false));
        let seen = observed.clone();
        *rig.gateway.frlg.prepared_hook.lock().unwrap() =
            Some(Box::new(move |gateway: &CoreGateway| {
                let payload = if command == "devices.reconnectVideo" {
                    json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID})
                } else {
                    json!({})
                };
                gateway.request(command, payload).unwrap();
                *seen.lock().unwrap() = true;
            }));
        let error = rig
            .gateway
            .request("frlg.run", rig.native_cmd())
            .unwrap_err();
        assert!(*observed.lock().unwrap(), "{command}");
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            code,
            "{command}"
        );
        assert_eq!(rig.presses(), 0, "{command}: {:?}", rig.trail());
        assert_eq!(projects(&rig), 0, "{command}：未启动的目录应回收");
        assert!(!rig.gateway.script_active());
        // 换源后等新一代出画面，再发起新请求。
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while rig
            .gateway
            .frames
            .latest_meta(rig.gateway.frames.generation())
            .is_err()
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
        assert_eq!(projects(&rig), 1, "{command}");
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
    }
}

/// FR-46：受理后预留前（接管）、准备、交接三个阶段分别执行停止、紧停、换视频、换伊机控：
/// 准备态从受理起就已登记（`app.activity.busy=true`），准备与交接时手柄已被预留（AUT.2），
/// 停止或换代后零游戏键、不留目录并释放预留，下一次独立请求仍可正常启动。
#[test]
fn fr46_stop_or_device_change_in_every_preparation_stage_never_starts() {
    let projects = |rig: &Rig| {
        fs::read_dir(rig.dir.join("frlg").join("native-runs"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    let wait_video = |rig: &Rig| {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while rig
            .gateway
            .frames
            .latest_meta(rig.gateway.frames.generation())
            .is_err()
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    for stage in ["prepare", "takeover", "prepared"] {
        for (action, code) in [
            ("scripts.stop", "STOPPED"),
            ("task.stop", "STOPPED"),
            ("devices.reconnectVideo", "VIDEO_UNAVAILABLE"),
            ("devices.reconnectEasyCon", "CONTROLLER_LOST"),
        ] {
            let rig = Rig::new("fr46", Some(None));
            let seen = std::sync::Arc::new(std::sync::Mutex::new(false));
            let mark = seen.clone();
            let hook: PreparedHook = Box::new(move |gateway: &CoreGateway| {
                let activity = gateway.request("app.activity", json!({})).unwrap();
                assert_eq!(activity["busy"], true, "{stage}/{action}: {activity}");
                assert_eq!(gateway.frlg_busy(), Some("preparing"), "{stage}/{action}");
                if stage != "takeover" {
                    // AUT.2：受理即流程开始，准备与交接前手柄都已被本次运行独占，
                    // 手动通道不能重新启用。
                    let output = gateway.controller.output();
                    assert!(
                        output.automation_reserved && output.input_locked(),
                        "{stage}/{action}"
                    );
                    assert!(
                        gateway
                            .controller
                            .manual_channel()
                            .set_state(controller_port::ManualChannelState::Enabled)
                            .is_err(),
                        "{stage}/{action}"
                    );
                }
                match action {
                    "task.stop" => inject(gateway, action),
                    "devices.reconnectVideo" => {
                        gateway
                            .request(
                                action,
                                json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID}),
                            )
                            .unwrap();
                    }
                    "devices.reconnectEasyCon" => {
                        gateway
                            .request(action, json!({"port": crate::VIRTUAL_EASYCON_PORT}))
                            .unwrap();
                    }
                    _ => {
                        gateway.request(action, json!({})).unwrap();
                    }
                }
                *mark.lock().unwrap() = true;
            });
            match stage {
                "prepare" => *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(hook),
                "takeover" => *rig.gateway.frlg.takeover_hook.lock().unwrap() = Some(hook),
                _ => *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(hook),
            }
            let error = rig
                .gateway
                .request("frlg.run", rig.native_cmd())
                .unwrap_err();
            assert!(*seen.lock().unwrap(), "{stage}/{action}");
            assert_eq!(
                serde_json::to_value(&error).unwrap()["code"],
                code,
                "{stage}/{action}"
            );
            assert_eq!(rig.presses(), 0, "{stage}/{action}: {:?}", rig.trail());
            assert_eq!(projects(&rig), 0, "{stage}/{action}");
            assert_eq!(rig.gateway.frlg_busy(), None, "{stage}/{action}");
            assert!(
                !rig.gateway.controller.output().input_locked(),
                "{stage}/{action}"
            );
            wait_video(&rig);
            rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
            assert_eq!(projects(&rig), 1, "{stage}/{action}");
            rig.gateway.request("scripts.stop", json!({})).unwrap();
            rig.wait_idle();
        }
    }
}

/// FR-63：准备期的停止请求绑定本次运行，预留手柄前后到达都返回 STOPPED、零游戏键，
/// 上轮迟到的停止不会误杀新一轮，且随后新一轮可正常启动。
#[test]
fn fr63_bound_stop_request_cancels_current_run_across_reservation_and_spares_next_run() {
    use std::sync::atomic::AtomicU64;
    let rig = Rig::new("fr63", Some(None));
    let cmd = rig.native_cmd();

    // 1. 交错 A：手柄已预留、尚未写运行目录时点停止 -> STOPPED、零按键。
    let captured_run1 = Arc::new(AtomicU64::new(0));
    let cap1 = Arc::clone(&captured_run1);
    *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |gw| {
        let run = gw.stoppable_run().expect("准备期应暴露运行编号");
        cap1.store(run, Ordering::Release);
        gw.press_stop();
    }));
    let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
    assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
    assert_eq!(rig.presses(), 0);
    assert!(rig.gateway.stoppable_run().is_none());

    // 2. 交错 B：运行目录已写好、交接前按 `runId` 停止本次运行 -> STOPPED、零按键。
    let cap1_check = Arc::clone(&captured_run1);
    *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |gw| {
        let run = gw.stoppable_run().expect("已预留阶段仍保留同运行编号");
        assert!(run > cap1_check.load(Ordering::Acquire));
        inject(gw, "task.stop");
    }));
    let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
    assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
    assert_eq!(rig.presses(), 0);

    // 3. 随后新一轮启动期间收到上轮编号的迟到停止 -> 不受影响、正常启动。
    let stale_run = captured_run1.load(Ordering::Acquire);
    *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |gw| {
        let current = gw.stoppable_run().expect("新一轮应有更大运行编号");
        assert!(current > stale_run);
        gw.request("task.stop", json!({"runId": stale_run.to_string()}))
            .unwrap();
    }));
    let started = rig.gateway.request("frlg.run", cmd).unwrap();
    assert!(started["project"].as_str().is_some());
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    rig.wait_idle();
}

/// FR-63（R.4、AUT.1/2）：两个靠后的检查点——
/// 1) 最后一次 `PreparingRun::check` 返回未停止、正在取得动作租约时点停止，
///    `frlg.run` 必须释放租约与预留并返回 `STOPPED`，零游戏键且下一轮可正常启动；
/// 2) 首键写出前的最后一次关卡复核才读到停止，必须拦截、零游戏键并安全归中；
///    只收到旧轮编号的停止时首键照常发出。
#[test]
fn fr63_late_stop_between_check_acquire_and_first_key_guard_sends_zero_keys() {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    // 检查点 1：取得租约时的归中正在写串口，说明最后一次复核已经通过；此刻停止，
    // 必须返回 STOPPED、零按键且释放预留。
    let rig = Rig::new("fr63-late", Some(None));
    let serial = controller_port::MockEasyConTransport::new();
    rig.gateway
        .controller_port()
        .connect_with("COM17", Box::new(serial.clone()))
        .unwrap();
    let cmd = rig.native_cmd();
    let (blocked, writes) = std::sync::mpsc::channel();
    *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new({
        let serial = serial.clone();
        move |_| blocked.send(serial.block_next_write_completion()).unwrap()
    }));
    let err = std::thread::scope(|scope| {
        let pending = scope.spawn(|| rig.gateway.request("frlg.run", cmd.clone()));
        let slow = writes.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            slow.wait_until_entered(std::time::Instant::now() + Duration::from_secs(5)),
            "取得租约时应写归中"
        );
        rig.gateway.press_stop();
        slow.release();
        pending.join().unwrap().unwrap_err()
    });
    assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
    assert!(
        serial
            .reports()
            .iter()
            .all(|report| *report == controller_port::SwitchReport::NEUTRAL),
        "检查点 1 不得发出游戏键: {:?}",
        serial.reports()
    );
    assert!(rig.gateway.stoppable_run().is_none());
    assert!(!rig.gateway.controller.output().automation_reserved);
    assert!(!rig.gateway.controller.output().lease_active);
    rig.gateway.request("frlg.run", cmd).unwrap();
    rig.gateway.press_stop();
    rig.wait_idle();

    // 检查点 2：先完整跑到按住首键，数出此前共有几次关卡复核。画面和时钟只随复核推进，
    // 同一现场重跑的次数相同，因此可以让停止恰好在首键前的最后一次复核到达。
    let stage = Stage::new("fr63-first-key");
    let before_key = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&before_key);
    let mut pressed = false;
    stage.play(move |gateway, moment| {
        // 按住首键后停止本轮，计数到此为止。
        pressed |= moment.held;
        if pressed {
            gateway.press_stop();
        } else {
            counter.fetch_add(1, Ordering::AcqRel);
        }
    });
    stage.start();
    assert_eq!(stage.rig.wait_idle()["status"], "idle");
    stage.assert_only_home("计数轮");
    let last_check = before_key.load(Ordering::Acquire);

    let stopped = Arc::new(AtomicU64::new(0));
    let (slot, checks) = (Arc::clone(&stopped), AtomicUsize::new(0));
    stage.play(move |gateway, moment| {
        if checks.fetch_add(1, Ordering::AcqRel) + 1 == last_check {
            slot.store(moment.run, Ordering::Release);
            gateway.press_stop();
        }
    });
    stage.start();
    let state = stage.rig.wait_idle();
    assert!(stopped.load(Ordering::Acquire) > 0, "停止应在首键前到达");
    assert_eq!(state["status"], "idle", "{state}");
    assert!(state["error"].is_null(), "{state}");
    assert!(stage.keys().is_empty(), "{:?}", stage.keys());
    // 只有计数轮的那一次 HOME。
    assert_eq!(stage.rig.presses(), 1, "{:?}", stage.rig.trail());

    // 对照：只有旧轮编号的停止反复到达，新一轮照常发出首键。
    let stale = Arc::clone(&stopped);
    stage.play(move |gateway, moment| {
        let old = stale.load(Ordering::Acquire);
        assert_ne!(old, moment.run);
        gateway
            .request("task.stop", json!({"runId": old.to_string()}))
            .unwrap();
        if moment.held {
            inject(gateway, "scripts.stop");
        }
    });
    stage.start();
    stage.rig.wait_idle();
    assert_eq!(stage.keys(), [controller_port::SwitchButton::Home]);
}
