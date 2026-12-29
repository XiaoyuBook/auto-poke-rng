use super::*;

/// 对照：没有故障时，同一套画面会让流程按 HOME、确认游玩状态并继续按 X 关闭游戏。
/// 下面各用例的“没有新键”因此来自保护，而不是画面走不下去。
#[test]
fn without_faults_home_is_followed_by_the_next_key() {
    use controller_port::SwitchButton::{Home, X};
    let stage = Stage::new("hold-control");
    let keys = stage.keys.clone();
    stage.play(move |gateway, moment| {
        if moment.held && keys.lock().unwrap().len() == 2 {
            inject(gateway, "scripts.stop");
        }
    });
    stage.start();
    let state = stage.rig.wait_idle();
    assert_eq!(stage.keys(), [Home, X], "{state}");
    assert_eq!(state["status"], "idle", "{state}");
    assert!(state["error"].is_null(), "{state}");
}

/// FR-30 / SPEC-LOCK：按住 HOME 期间用户停止，立即归中并以无错的 idle 收尾，不再按下一键。
#[test]
fn stop_while_holding_home_ends_idle_without_another_key() {
    let stage = Stage::new("hold-stop");
    let fired = stage.play_with_fault_while_held("scripts.stop");
    stage.start();
    let state = stage.rig.wait_idle();
    assert!(fired.load(Ordering::Acquire), "停止须在按住期间到达");
    stage.assert_only_home("scripts.stop");
    assert_eq!(state["status"], "idle", "{state}");
    assert!(state["error"].is_null(), "{state}");
}

/// AUT.2 / SPEC-LOCK：按住 HOME 期间更换或断开伊机控，旧端点写出归中后才关闭，
/// 新连接不会收到本次运行的任何按键，终态说明手柄已断开或更换。
#[test]
fn controller_change_while_holding_home_neutralizes_and_stops() {
    for fault in ["devices.reconnectEasyCon", "devices.disconnectEasyCon"] {
        let stage = Stage::new("hold-easycon");
        let fired = stage.play_with_fault_while_held(fault);
        stage.start();
        let state = stage.rig.wait_idle();
        assert!(fired.load(Ordering::Acquire), "{fault}");
        stage.assert_only_home(fault);
        assert_eq!(state["status"], "error", "{fault}: {state}");
        assert_eq!(
            state["error"]["message"], "归中失败：伊机控已断开或更换",
            "{fault}"
        );
    }
}

#[test]
fn stop_during_first_subscription_is_registered() {
    let rig = Rig::new("subscribe-stop", Some(None));
    // SPEC-LOCK: 重连握手成功后会补发一帧归中，后续被拒绝的准备与启动不得再新增串口写入。
    let writes = serial_writes(&rig);
    *rig.gateway.frlg.subscribe_hook.lock().unwrap() = Some(Box::new(|gateway| {
        gateway.stop_current_run();
    }));
    assert!(rig.gateway.admit_checked().is_err(), "订阅期间的停止丢失");
    assert_eq!(serial_writes(&rig), writes);
    assert_eq!(rig.presses(), 0);
    assert!(rig.gateway.stoppable_run().is_none());
}

#[test]
fn stop_at_lease_and_subscription_boundaries_blocks_first_input() {
    for acquire in [true, false] {
        let rig = Rig::new("stop-handoff", Some(None));
        let serial = controller_port::MockEasyConTransport::new();
        rig.gateway
            .controller_port()
            .connect_with("COM17", Box::new(serial.clone()))
            .unwrap();
        let result = if acquire {
            // 取得租约时的归中已写出，回执尚未返回，停止须能取得会话锁。
            let slow = serial.block_next_write_completion();
            std::thread::scope(|scope| {
                let pending =
                    scope.spawn(|| rig.start_native(init::unknown_screen_fixture(&rig.dir)));
                assert!(
                    slow.wait_until_entered(std::time::Instant::now() + Duration::from_secs(5))
                );
                rig.gateway.stop_current_run();
                slow.release();
                pending.join().unwrap()
            })
        } else {
            *rig.gateway.frlg.resubscribe_hook.lock().unwrap() =
                Some(Box::new(|gateway| gateway.stop_current_run()));
            rig.start_native(init::unknown_screen_fixture(&rig.dir))
        };
        assert_eq!(
            serde_json::to_value(result.unwrap_err()).unwrap()["code"],
            "STOPPED"
        );
        assert!(
            serial
                .reports()
                .iter()
                .all(|report| *report == controller_port::SwitchReport::NEUTRAL)
        );
        assert!(rig.gateway.stoppable_run().is_none());
        assert!(!rig.gateway.controller.output().lease_active);
    }
}

#[test]
fn second_subscription_failure_releases_before_return() {
    let rig = Rig::new("subscribe-error", None);
    let serial = controller_port::MockEasyConTransport::new();
    rig.gateway
        .controller_port()
        .connect_with("COM17", Box::new(serial.clone()))
        .unwrap();
    publish_screen(&rig.gateway, 1, 1920, 1080);
    let (tx, rx) = std::sync::mpsc::channel();
    *rig.gateway.frlg.resubscribe_hook.lock().unwrap() = Some(Box::new(move |gateway| {
        gateway.frames.advance_generation();
        tx.send(serial.block_next_write_completion()).unwrap();
    }));
    let (sent, observed) = std::sync::mpsc::channel();
    *rig.gateway.frlg.subscription_error_hook.lock().unwrap() = Some(Box::new(move |gateway| {
        let output = gateway.controller.output();
        sent.send((
            output.lease_active,
            output.automation_reserved,
            gateway.arbiter.interactive_tools().try_acquire().is_ok(),
        ))
        .unwrap();
    }));
    std::thread::scope(|scope| {
        let result = scope.spawn(|| rig.start_native(init::unknown_screen_fixture(&rig.dir)));
        let slow = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(slow.wait_until_entered(std::time::Instant::now() + Duration::from_secs(2)));
        slow.release();
        assert!(result.join().unwrap().is_err());
    });
    assert_eq!(
        observed.recv().unwrap(),
        (false, false, true),
        "返回订阅错误时资源仍被占用"
    );
    publish_screen(&rig.gateway, 1, 1920, 1080);
    let _retry = rig.gateway.admit_checked().unwrap();
}

#[test]
fn later_size_fault_cannot_replace_first_failure_frame() {
    let rig = Rig::new("first-fault", Some(None));
    *rig.gateway.frlg.init_step_error_hook.lock().unwrap() = Some(Box::new(|gateway| {
        let seq = gateway
            .frames
            .latest_meta(gateway.frames.generation())
            .unwrap()
            .frame_seq
            + 1000;
        publish_screen(gateway, seq, 1280, 720);
    }));
    rig.start_native(init::unknown_screen_fixture(&rig.dir))
        .unwrap();
    let state = rig.wait_idle();
    assert!(
        state["error"]["message"].as_str().unwrap().contains("超时"),
        "{state}"
    );
    let png =
        vision_ops::pixel::decode_image(&fs::read(rig.dir.join("initialization.png")).unwrap())
            .unwrap();
    assert_eq!((png.width(), png.height()), (1920, 1080), "{state}");
}

#[test]
fn transient_size_during_preparation_cannot_be_cleared_by_next_frame() {
    let rig = Rig::new("init-size", None);
    publish_screen(&rig.gateway, 1, 1920, 1080);
    let ticket = rig.gateway.admit_checked().unwrap();
    publish_screen(&rig.gateway, 2, 1280, 720);
    publish_screen(&rig.gateway, 3, 1920, 1080);
    assert!(ticket.check().unwrap_err().to_string().contains("1280×720"));
    assert_eq!(rig.presses(), 0);
}

#[test]
fn transient_size_during_match_saves_exact_fault_frame() {
    let rig = Rig::new("init-size-png", Some(None));
    let gateway = rig.gateway.clone();
    *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
        let seq = gateway
            .frames
            .latest_meta(gateway.frames.generation())
            .unwrap()
            .frame_seq
            + 1000;
        publish_screen(&gateway, seq, 1280, 720);
        publish_screen(&gateway, seq + 1, 1920, 1080);
    }));
    rig.start_native(init::unknown_screen_fixture(&rig.dir))
        .unwrap();
    let state = rig.wait_idle();
    assert_eq!(rig.presses(), 0);
    let png =
        vision_ops::pixel::decode_image(&fs::read(rig.dir.join("initialization.png")).unwrap())
            .unwrap();
    assert_eq!((png.width(), png.height()), (1280, 720), "{state}");
    assert!(
        state["error"]["message"]
            .as_str()
            .unwrap()
            .contains("1280×720")
    );
}

// H24 / FR-40：设备已拒绝原生测量的 HOME，保存现场时到达的停止不能擦除首个失败。
#[test]
fn stop_while_saving_native_failure_preserves_error() {
    for stop in [false, true] {
        let rig = Rig::new("native-stop-png", Some(None));
        if stop {
            *rig.gateway.frlg.init_failure_hook.lock().unwrap() = Some(Box::new(|gateway| {
                gateway.stop_current_run();
            }));
        }
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        let run = FrlgRunHooks {
            initialization: init,
        };
        let ticket = rig.gateway.admit_checked().unwrap();
        rig.gateway
            .start_calibration(native::blocked_launch(&rig.dir), run, ticket)
            .unwrap();
        let state = rig.wait_idle();
        assert_eq!(state["status"], "error", "停止={stop} {state}");
        assert!(
            state["error"]["message"]
                .as_str()
                .unwrap()
                .contains("静止地图"),
            "{state}"
        );
        assert!(rig.dir.join("failure.png").is_file());
        assert_eq!(rig.presses(), 0);
        // FR-85：从真实请求入口导出故障。晚到停止不得抹去失败，归档应能脱离运行目录查看。
        let result = rig
            .gateway
            .request("frlg.exportDiagnostics", json!({}))
            .unwrap();
        let path = rig.dir.join("logs").join(result["file"].as_str().unwrap());
        let report: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(report["failure"], state["error"]["message"]);
        assert!(
            report["failurePng"]
                .as_str()
                .is_some_and(|data| data.starts_with("iVBOR"))
        );
        assert_eq!(report["plan"]["seedMode"], sample_summary().seed_mode);
        // 提交前复核失败仍要归中，只允许出现归中回执。
        let inputs = report["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e.get("input").is_some())
            .collect::<Vec<_>>();
        assert_eq!(inputs.len(), 1, "{inputs:?}");
        assert_eq!(inputs[0]["input"], "归中");
        assert!(inputs[0]["writtenMs"].as_u64().unwrap() >= inputs[0]["ms"].as_u64().unwrap());
    }
}

#[test]
fn stop_while_saving_initialization_failure_preserves_error() {
    let rig = Rig::new("init-stop-png", Some(None));
    *rig.gateway.frlg.init_failure_hook.lock().unwrap() = Some(Box::new(|gateway| {
        gateway.stop_current_run();
    }));
    rig.start_native(init::unknown_screen_fixture(&rig.dir))
        .unwrap();
    let state = rig.wait_idle();
    assert_eq!(state["status"], "error", "{state}");
    assert!(
        state["error"]["message"]
            .as_str()
            .unwrap()
            .contains("第 0 轮确认游戏画面或 HOME")
    );
    assert_eq!(rig.presses(), 0);
}

#[test]
fn initialization_stop_drains_match_without_input() {
    let rig = Rig::new("init-blocked", Some(None));
    let (started, ready) = std::sync::mpsc::channel();
    let (finished, drained) = std::sync::mpsc::channel();
    *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |cancel| {
        started.send(()).unwrap();
        cancel.wait_cancelled_until(std::time::Instant::now() + Duration::from_secs(5));
        finished.send(cancel.is_cancelled()).unwrap();
    }));
    rig.start_native(init::unknown_screen_fixture(&rig.dir))
        .unwrap();
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    rig.gateway.stop_current_run();
    assert!(drained.recv_timeout(Duration::from_secs(2)).unwrap());
    rig.wait_idle();
    assert_eq!(rig.presses(), 0);
    rig.gateway.shutdown_until(deadline).unwrap();
    assert!(std::time::Instant::now() < deadline);
}

#[test]
fn initialization_unknown_frame_stops_without_supervision_and_keeps_png() {
    let rig = Rig::new("init-screen", Some(None));
    rig.start_native(init::unknown_screen_fixture(&rig.dir))
        .unwrap();
    let state = rig.wait_idle();
    assert_eq!(state["status"], "error", "{state}");
    assert!(
        state["error"]["message"]
            .as_str()
            .unwrap()
            .contains("第 0 轮确认游戏画面或 HOME")
    );
    assert_eq!(rig.presses(), 0);
    let image =
        vision_ops::pixel::decode_image(&fs::read(rig.dir.join("initialization.png")).unwrap())
            .unwrap();
    assert_eq!((image.width(), image.height()), (1920, 1080));
    assert!(
        rig.trail()
            .iter()
            .any(|line| line.contains("初始化失败") && line.contains("bag="))
    );
}

/// FR-02 / FR-55：原生运行中视频断开、换源或短暂改尺寸，下一次发键前必须停止、归中，
/// 并报告一次原因。分别在首次识图时（尚未发键）和按住 HOME 期间（已发一键）触发。
#[test]
fn video_loss_stops_the_run_before_the_next_key() {
    for (fault, reason) in VIDEO_FAULTS {
        for held in [false, true] {
            let stage = Stage::new("loss");
            let rig = &stage.rig;
            let fired = if held {
                stage.play_with_fault_while_held(fault)
            } else {
                stage.play(|_, _| {});
                let fired = Arc::new(AtomicBool::new(false));
                let (mark, gateway) = (fired.clone(), rig.gateway.clone());
                *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
                    inject(&gateway, fault);
                    mark.store(true, Ordering::Release);
                }));
                fired
            };
            stage.start();
            let state = rig.wait_idle();
            let context = format!("{fault} 按住={held}");
            assert!(fired.load(Ordering::Acquire), "{context}");
            if held {
                stage.assert_only_home(&context);
            } else {
                assert_eq!(rig.presses(), 0, "{context}: {:?}", rig.trail());
            }
            // FR-28：故障收尾的状态是 error，不是带错误的 idle。
            assert_eq!(state["status"], "error", "{context}: {state}");
            let message = state["error"]["message"].as_str().unwrap();
            assert!(message.contains(reason), "{context}: {message}");
            assert!(!message.contains("归中失败"), "{context}: {message}");
            let trail = rig.trail();
            assert_eq!(
                trail
                    .iter()
                    .filter(|row| row.starts_with("原生校准停止：") && row.contains(reason))
                    .count(),
                1,
                "{context}: {trail:?}"
            );
            let last = trail
                .iter()
                .rev()
                .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
                .unwrap();
            assert!(last.ends_with(NEUTRAL), "{context}: {last}");
        }
    }
}

/// FR-40 / SPEC-LOCK：正式校准按住按键期间视频故障或停止，当次按键立即归中，同一故障不拦下松键：
/// 错误只写故障原因、不拼入“归中失败”，后续按键在写出前被拒绝。无故障时两键都写出，作为对照。
#[test]
fn fault_while_holding_a_key_releases_it_without_a_release_error() {
    use controller_port::SwitchButton::{A, Home};
    use frlg_automation::flow::Key;
    for (fault, reason) in [(None, None), (Some("scripts.stop"), None)]
        .into_iter()
        .chain(VIDEO_FAULTS.map(|(fault, reason)| (Some(fault), Some(reason))))
    {
        let stage = Stage::new("fr40-hold");
        let fired = match fault {
            Some(fault) => stage.play_with_fault_while_held(fault),
            None => {
                stage.play(|_, _| {});
                Arc::new(AtomicBool::new(true))
            }
        };
        let released = Arc::new(AtomicBool::new(false));
        let (mark, gateway) = (released.clone(), stage.rig.gateway.clone());
        *stage.rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |run| {
            let first = run.tap(Key::Home, 0);
            // 归中须由本次按键自己完成，不能留到整轮收尾。
            let report = gateway.controller.output().report;
            mark.store(
                report == controller_port::SwitchReport::NEUTRAL,
                Ordering::Release,
            );
            let second = run.tap(Key::A, 0);
            first.and(second)
        }));
        let mut init = init::playing_fixture(&stage.rig.dir);
        init.already_at_map = true;
        stage.rig.start_native(init).unwrap();
        let state = stage.rig.wait_idle();
        assert!(fired.load(Ordering::Acquire), "{fault:?}");
        assert!(
            released.load(Ordering::Acquire),
            "{fault:?}：按键返回时未归中"
        );
        if fault.is_none() {
            assert_eq!(stage.keys(), [Home, A]);
        } else {
            stage.assert_only_home(&format!("{fault:?}"));
        }
        match reason {
            None => {
                assert_eq!(state["status"], "idle", "{fault:?}: {state}");
                assert!(state["error"].is_null(), "{fault:?}: {state}");
            }
            Some(reason) => {
                assert_eq!(state["status"], "error", "{fault:?}: {state}");
                let message = state["error"]["message"].as_str().unwrap();
                assert!(message.contains(reason), "{fault:?}: {message}");
                assert!(!message.contains("归中失败"), "{fault:?}: {message}");
            }
        }
    }
}

/// FR-18：最后一批动作已正常完成、收尾前视频断开，不能认定为正常结束：状态直接变为 error
/// 并报告视频原因，收尾前不发布无错的空闲态。视频正常时同一收尾以无错的 idle 结束。
#[test]
fn video_lost_during_the_last_batch_is_not_a_completed_run() {
    for fault in [
        None,
        Some("devices.disconnectVideo"),
        Some("devices.reconnectVideo"),
    ] {
        let rig = Rig::new("fr18-loss", Some(None));
        let events = rig.gateway.subscribe_events();
        let gateway = rig.gateway.clone();
        *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |_| {
            if let Some(fault) = fault {
                inject(&gateway, fault);
            }
            Ok(())
        }));
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        rig.start_native(init).unwrap();
        let state = rig.wait_idle();
        let trail = rig.trail();
        assert_eq!(rig.presses(), 0, "{fault:?}: {trail:?}");
        if fault.is_none() {
            assert_eq!(state["status"], "idle", "{state}");
            assert!(state["error"].is_null(), "{state}");
            continue;
        }
        // FR-28：故障收尾的状态是 error，不是带错误的 idle。
        assert_eq!(state["status"], "error", "{fault:?}: {state}");
        assert_eq!(
            state["error"]["message"], "视频已断开或换源",
            "{fault:?}: {state}"
        );
        assert_eq!(
            trail
                .iter()
                .filter(|row| row.starts_with("原生校准停止：") && row.contains("视频"))
                .count(),
            1,
            "{fault:?}: {trail:?}"
        );
        // FR-28：收尾前不发布无错的空闲态（否则界面会先解锁启动按钮）。
        let states: Vec<_> = events
            .try_iter()
            .map(|envelope| envelope.event)
            .filter(|event| event["type"] == "script.state")
            .map(|event| event["state"].clone())
            .collect();
        assert!(
            !states
                .iter()
                .any(|state| state["status"] == "idle" && state["error"].is_null()),
            "{fault:?}: {states:?}"
        );
        assert_eq!(states.last().unwrap()["status"], "error", "{fault:?}");
    }
}

/// FR-30：识图阻塞时停止，放行后立即中断：画面本可授权 HOME，但不再发出，
/// 并按停止（idle）收尾而非报错。
#[test]
fn fr30_stop_during_blocked_recognition_withholds_the_pending_home() {
    let stage = Stage::new("fr30-match");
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
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    go_tx.send(()).unwrap();
    let state = rig.wait_idle();
    assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
    // 停止不是错误。
    assert_eq!(state["status"], "idle", "{state}");
    assert!(state["error"].is_null(), "{state}");
}

/// FR-30：同一视频代改成 1280×720 时，开场观察器与原生初始化都按视频问题停止并登记，
/// 不在错位像素上继续识别。
#[test]
fn fr30_same_generation_resolution_change_stops_ocr_and_labels() {
    let rig = Rig::new("fr30-720", Some(Some((1280, 720))));
    let video_generation = rig.gateway.frames.generation();
    let hub = rig.gateway.frames.as_ref();
    // 同一视频代里的画面是 720p（WGC 同代改分辨率时的情形）。
    assert!(check_video(hub, video_generation).is_err());
    let cancel = arbiter::CancelSource::new().token();
    let lost = std::cell::RefCell::new(Vec::new());
    let guard = || {
        check_video(hub, video_generation).map_err(|reason| {
            lost.borrow_mut().push(reason.clone());
            AdapterError {
                code: "VIDEO_UNAVAILABLE".into(),
                message: reason,
            }
        })
    };
    let gate = RunGate::new(&cancel, &guard);
    let observer =
        startup::StartupObserver::new(hub, rig.gateway.clock.as_ref(), video_generation, &gate);
    let error = observer
        .observe_startup(startup::Signal::Title, 500)
        .unwrap_err();
    assert_eq!(error.code, "VIDEO_UNAVAILABLE");
    assert!(lost.borrow()[0].contains("1280×720"));

    // 原生初始化关卡同样拒绝同代 720p 画面。
    let init = init::unknown_screen_fixture(&rig.dir);
    let video = VideoWatch::default();
    let mut sink = init::Offline;
    let error = init
        .run(&rig.gateway, video_generation, &gate, &video, &mut sink)
        .unwrap_err();
    assert!(error.message.contains("1280×720"), "{error:?}");
}
