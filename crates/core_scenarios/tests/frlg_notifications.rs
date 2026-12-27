//! 火红叶绿运行终态经弹窗与 QQ 两条渠道送达。通知只发往本机回环端口。
#[path = "hunt/qq.rs"]
mod qq;

/// `qq.rs` 与定点回放共用的等待上限。
mod replay {
    pub const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
}

use std::{sync::mpsc, thread, time::Instant};

use bdsp_core_gateway::{CoreGateway, GatewayOptions, SYNTHETIC_VIDEO_ID, VIRTUAL_EASYCON_PORT};
use notifier::TerminalStatus;
use serde_json::{Value, json};

/// SPEC-16：运行中断开视频，弹窗与 QQ 收到同一条失败终态，编号与 `frlg.run` 返回的一致，且只发一次。
#[test]
fn a_failed_frlg_run_reaches_the_toast_and_qq_once() {
    let dir = std::env::temp_dir().join(format!("frlg-notify-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    let local = qq::LocalQq::new();
    let (toast, toasts) = mpsc::channel();
    let mut options = GatewayOptions::new(&dir, dir.join("scripts"));
    options.synthetic.enabled = true;
    local.configure(&mut options, toast);
    let core = CoreGateway::new(options).unwrap();
    let request = |name: &str, payload: Value| {
        core.request(name, payload)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"))
    };
    request("notify.saveSettings", json!({"enabled": true}));
    request(
        "notify.saveQqSettings",
        json!({"appId":"fixture","secret":"fixture-secret","userEnabled":true,"enabled":true,"onFailed":true}),
    );
    request(
        "devices.connectEasyCon",
        json!({"port": VIRTUAL_EASYCON_PORT}),
    );
    request(
        "devices.connectVideo",
        json!({"api": "auto", "device": SYNTHETIC_VIDEO_ID}),
    );
    let frames = core.frame_hub();
    let deadline = Instant::now() + replay::WAIT;
    while video_hub::FrameHub::latest_meta(frames.as_ref(), frames.generation()).is_err() {
        assert!(Instant::now() < deadline, "视频没有画面");
        thread::yield_now();
    }
    let run = request(
        "frlg.run",
        json!({
            "request": {
                "game": "fr_nx2", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        }),
    );
    request("devices.disconnectVideo", json!({}));
    let shown = toasts.recv_timeout(replay::WAIT).unwrap();
    assert_eq!(shown.run_id, run["runId"].as_str().unwrap());
    assert_eq!(shown.status, TerminalStatus::Failed);
    assert!(shown.detail.contains("视频"), "{shown:?}");
    local.receive("/auth/app/getAppAccessToken");
    let message = local.receive("/api/v2/users/player/messages").json();
    let text = message.to_string();
    assert!(
        text.contains(&shown.title) && text.contains("视频"),
        "{text}"
    );
    local.assert_no_repeat();
    core.shutdown_drain().unwrap();
    assert!(toasts.try_recv().is_err());
    let _ = std::fs::remove_dir_all(dir);
}
