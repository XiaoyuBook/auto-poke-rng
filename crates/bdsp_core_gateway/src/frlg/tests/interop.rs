#![cfg(test)]

use super::*;

/// FR-02 / FR-07：没有视频、或画面不是 1920×1080 时在首键前拒绝；纯编辑器脚本不受影响。
#[test]
fn frlg_runs_need_1080p_video_before_the_first_key() {
    let script = "A 30\nWAIT 30\n";
    for (name, video, rejected) in [
        ("none", None, Some("视频还没有画面")),
        ("720p", Some(Some((1280, 720))), Some("1280×720")),
        ("1080p", Some(None), None),
    ] {
        let rig = Rig::new(name, video);
        match (rig.gateway.request("frlg.run", rig.native_cmd()), rejected) {
            (Err(error), Some(reason)) => {
                let wire = serde_json::to_value(&error).unwrap();
                assert_eq!(wire["code"], "VIDEO_UNAVAILABLE", "{name}");
                assert!(wire["message"].as_str().unwrap().contains(reason), "{wire}");
                assert_eq!(rig.presses(), 0, "{name}");
                // 同样的脚本走编辑器不要求视频。
                rig.gateway
                    .request("scripts.run", json!({"path": "probe.ecs", "text": script}))
                    .unwrap();
                rig.wait_idle();
                assert_eq!(rig.presses(), 1, "{name}");
            }
            (Ok(_), None) => {
                rig.gateway.request("scripts.stop", json!({})).unwrap();
                rig.wait_idle();
                assert_eq!(rig.presses(), 0);
            }
            (result, _) => panic!("{name}: {:?}", result.err()),
        }
    }
}

/// FR-13：火红叶绿原生运行不可暂停，界面据此隐藏暂停按钮；编辑器脚本仍可暂停。
#[test]
fn frlg_runs_cannot_be_paused() {
    let rig = Rig::new("pause", Some(None));
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |cancel| {
        let _ = seen_tx.send(());
        cancel.wait_cancelled_until(std::time::Instant::now() + Duration::from_secs(5));
        let _ = go_rx.try_recv();
    }));
    rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
    seen_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        rig.gateway.script_snapshot_event()["state"]["canPause"],
        false
    );
    let error = rig.gateway.request("scripts.pause", json!({})).unwrap_err();
    assert_eq!(
        serde_json::to_value(&error).unwrap()["code"],
        "NOT_PAUSABLE"
    );
    assert_eq!(
        rig.gateway.script_snapshot_event()["state"]["status"],
        "running"
    );
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    let _ = go_tx.send(());
    rig.wait_idle();
    // 编辑器脚本仍可暂停。
    rig.gateway
        .request(
            "scripts.run",
            json!({"path": "p.ecs", "text": "WAIT 5000\n"}),
        )
        .unwrap();
    assert_eq!(
        rig.gateway.script_snapshot_event()["state"]["canPause"],
        true
    );
    rig.gateway.request("scripts.pause", json!({})).unwrap();
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    rig.wait_idle();
}

/// FR-27：准备期占住交互工具槽并预留控制器：编辑器脚本与录制被拒，手动串口被封住
/// （浮窗据此只能查看）；停止后交接被拒且不写串口，撤销后一切恢复。
#[test]
fn fr27_preparation_excludes_other_tools_and_stop_cancels_without_serial_writes() {
    let rig = Rig::new("fr27-mutex", Some(None));
    let ticket = rig.gateway.admit_checked().unwrap();
    assert!(
        rig.gateway.controller.output().input_locked(),
        "浮窗依赖的锁定"
    );
    assert_eq!(rig.gateway.frlg_busy(), Some("preparing"));
    // FR-34：前端凭这一项在准备期锁住游戏切换。
    let activity = rig.gateway.request("app.activity", json!({})).unwrap();
    assert!(
        activity["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "script"
                && item["stage"] == "preparing"
                && item["cancellable"] == true),
        "{activity}"
    );
    assert!(
        rig.gateway
            .request("scripts.run", json!({"path": "p.ecs", "text": "A 30\n"}))
            .is_err()
    );
    assert!(
        rig.gateway
            .request("scripts.record", json!({"action": "start"}))
            .is_err()
    );
    assert!(rig.gateway.admit_checked().is_err(), "同时只能准备一次");
    // 停止按钮按当前运行编号停止。
    rig.gateway.press_stop();
    let writes = serial_writes(&rig);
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
    assert_eq!(serial_writes(&rig), writes, "{:?}", rig.trail());
    assert!(!rig.gateway.controller.output().input_locked());
    assert_eq!(rig.gateway.frlg_busy(), None);
    rig.gateway
        .request("scripts.run", json!({"path": "p.ecs", "text": "A 30\n"}))
        .unwrap();
    rig.wait_idle();
    assert_eq!(rig.presses(), 1);
}

/// FR-59：编辑器 `scripts.run` 与热改 `scripts.resume` 在接管或生效前拒绝未绑定的宿主能力，零游戏按键。
#[test]
fn fr59_unbound_external_capabilities_are_rejected_before_first_key() {
    // 1. 编辑器脚本拒绝 OCR，零按键。
    let rig = Rig::new("fr59-editor", None);
    let error = rig
        .gateway
        .request(
            "scripts.run",
            json!({"path": "ocr.ecs", "text": "A 30\n$s = OCR(0,0,1,1,'eng')\nB 30\n"}),
        )
        .unwrap_err();
    let wire = serde_json::to_value(&error).unwrap();
    assert!(
        wire["message"].as_str().unwrap().contains("ocr.ecs:2")
            && wire["message"].as_str().unwrap().contains("OCR"),
        "{wire}"
    );
    assert_eq!(rig.presses(), 0);
    // 2. 热编辑恢复拒绝引入 OCR，原运行保持不变。
    rig.gateway
        .request(
            "scripts.run",
            json!({"path": "edit.ecs", "text": "WAIT 5000\n"}),
        )
        .unwrap();
    rig.gateway.request("scripts.pause", json!({})).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while rig.gateway.script_snapshot_event()["state"]["status"] != "paused" {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let resumed = rig
        .gateway
        .request(
            "scripts.resume",
            json!({"text": "WAIT 5000\n$s = OCR(0,0,1,1,'eng')\n"}),
        )
        .unwrap();
    assert_eq!(resumed["ok"], false, "{resumed}");
    assert!(
        resumed["reason"].as_str().unwrap().contains("OCR"),
        "{resumed}"
    );
    rig.gateway.request("scripts.stop", json!({})).unwrap();
    rig.wait_idle();
}
