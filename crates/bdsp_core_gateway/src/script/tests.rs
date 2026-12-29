use super::recording::{button_input, hat_key};
use super::*;
use crate::slot_order;

/// SPEC-LOCK：首条语句就出错或立即结束的脚本，可能在启动入口返回前已经收尾。
/// 界面仍须依次收到这次运行的忙碌和空闲。
#[test]
fn script_finished_before_the_start_returns_still_publishes_busy_then_idle() {
    for (text, status) in [("$a = 0\nWAIT 1 / $a\n", "error"), ("PRINT 完成\n", "idle")] {
        let dir = tempfile::tempdir().unwrap();
        let mut options = crate::GatewayOptions::new(dir.path(), dir.path());
        // 关闭后台扫描，避免它在脚本运行期间碰巧补发忙碌。
        options.manual_scan = true;
        let gateway = CoreGateway::new(options).unwrap();
        gateway
            .controller_port()
            .connect_with(
                "COM17",
                Box::new(controller_port::MockEasyConTransport::new()),
            )
            .unwrap();
        gateway.sync_controller();
        // 启动入口停在放行工作线程之后，直到脚本发布终态并交还交互工具槽。
        let terminal = gateway.subscribe_events();
        let worker = gateway.clone();
        gateway.script.0.lock().unwrap().started_hook = Some(Box::new(move || {
            loop {
                let event = terminal
                    .recv_timeout(Duration::from_secs(10))
                    .expect("脚本没有结束")
                    .event;
                if event["type"] == "script.state" && event["state"]["status"] != "running" {
                    break;
                }
            }
            // 收尾持会话锁发布终态并交还工具槽，取得该锁即表示两者都已完成。
            assert!(!worker.script_active());
            assert!(!worker.arbiter.interactive_tools().is_occupied());
        }));
        let events = gateway.subscribe_events();
        gateway
            .request("scripts.run", json!({"path": "p.ecs", "text": text}))
            .unwrap();
        let events: Vec<_> = events.try_iter().map(|e| e.event).collect();
        gateway.shutdown_drain().unwrap();
        let last = events.iter().rfind(|e| e["type"] == "script.state");
        assert_eq!(last.unwrap()["state"]["status"], status, "{text}");
        let activity: Vec<_> = events
            .iter()
            .filter(|e| e["type"] == "app.activity")
            .map(|e| {
                let activity = &e["activity"];
                (
                    activity["busy"].clone(),
                    activity["blockers"][0]["kind"].clone(),
                )
            })
            .collect();
        assert_eq!(
            activity,
            [(json!(true), json!("script")), (json!(false), Value::Null)],
            "{text}"
        );
    }
}

// SPEC-LOCK：交互槽归还后、终态发布前就获准的下一次脚本，运行态与按键须排在本次终态之后。
// 守住“会话锁持有到发布完”，先放锁再发布时，下一次的按键会早于本次终态。
#[test]
fn next_script_state_and_keys_follow_the_finished_run() {
    for text in ["WAIT 10\n", "WAIT 10\n$a = 0\n$b = 1 / $a\n"] {
        let dir = tempfile::tempdir().unwrap();
        let clock = std::sync::Arc::new(arbiter::VirtualClock::default());
        let mut options = crate::GatewayOptions::new(dir.path(), dir.path());
        options.manual_scan = true;
        options.clock = Some(clock.clone());
        let gateway = CoreGateway::new(options).unwrap();
        let serial = controller_port::MockEasyConTransport::new();
        let trail = slot_order::Trail::default();
        let keys = trail.clone();
        serial.observe_reports(move |report| {
            if report.buttons == [SwitchButton::A] {
                keys.push("按下 A");
            }
        });
        gateway
            .controller_port()
            .connect_with("COM17", Box::new(serial))
            .unwrap();
        slot_order::NextStart {
            command: "scripts.run",
            payload: json!({"path":"next.ecs","text":"A 10\n"}),
            ending: |event| {
                event["type"] == "script.state"
                    && matches!(event["state"]["status"].as_str(), Some("idle" | "error"))
            },
            locked: |gateway| gateway.script.0.try_lock().is_err(),
            label: |event| {
                (event["type"] == "script.state").then(|| match event["state"]["status"].as_str() {
                    Some("idle" | "error") => "终态",
                    _ => "运行态",
                })
            },
            evidence: "按下 A",
        }
        .arm(&gateway, &trail);
        let events = gateway.subscribe_events();
        gateway
            .request("scripts.run", json!({"path":"first.ecs","text":text}))
            .unwrap();
        // 启动请求已返回，脚本停在 WAIT。此后只有它的工作线程会取会话锁。
        loop {
            let event = events.recv_timeout(Duration::from_secs(10)).unwrap().event;
            if event["type"] == "script.state" && event["state"]["waitLeftMs"] == 10 {
                break;
            }
        }
        clock.advance_to(10);
        let seen = trail.wait_for("按下 A");
        assert_eq!(
            seen[..4.min(seen.len())],
            ["运行态", "终态", "运行态", "按下 A"],
            "{text}"
        );
        gateway.shutdown_drain().unwrap();
    }
}

// H14 / FR-28：运行、等待与暂停都立即可见，只有结束留给收尾发布。
#[test]
fn editor_progress_is_published_immediately_except_the_end() {
    use ScriptProgress::*;
    for visible in [Runnable, Waiting(10), Waiting(1), Paused] {
        assert!(publish_progress(visible), "{visible:?}");
    }
    assert!(!publish_progress(Finished));
}

#[test]
fn direction_changes_record_compilable_keys() {
    let mut recorder = ScriptRecorder::new(10);
    for (at, hat, pressed) in [
        (20, HatDir::UpRight, true),
        (30, HatDir::UpRight, false),
        (30, HatDir::DownLeft, true),
    ] {
        recorder
            .record(at, &button_input(hat_key(hat).unwrap(), pressed))
            .unwrap();
    }
    let text = recorder.finish(40).unwrap();
    assert!(text.contains("UPRIGHT DOWN\nWAIT 10\nUPRIGHT UP\nDOWNLEFT DOWN"));
    assert!(text.ends_with("DOWNLEFT UP"));
    assert!(compile_bundle(&ScriptBundle::standalone("recorded.txt", text)).is_ok());
}
