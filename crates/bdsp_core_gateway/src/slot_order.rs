//! 交互槽归还与结果发布的先后次序。用发布钩子停在事件刚送达的那一刻，不依赖线程调度。

use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

use serde_json::{Value, json};
use video_hub::{FrameHub, PixelFormat, PlaneLayout, RawFrame};

use crate::{CoreGateway, GatewayOptions};

const EVENT_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) fn gateway(dir: &tempfile::TempDir) -> CoreGateway {
    let mut options = GatewayOptions::new(dir.path(), dir.path());
    options.manual_scan = true;
    options.ocr = Some(Arc::new(vision_ops::ocr::MockOcrEngine::fixed("", 1.0)));
    CoreGateway::new(options).unwrap()
}

type Admission = (Value, Result<(), Option<String>>);

/// 每当 `wanted` 选中的事件送达，就在发布线程继续之前按启动入口的同一准入判定申请一次交互槽，
/// 交回事件与准入结果（失败为错误码）。
pub(crate) fn probe(
    gateway: &CoreGateway,
    wanted: impl Fn(&Value) -> bool + Send + Sync + 'static,
) -> mpsc::Receiver<Admission> {
    let (sender, admissions) = mpsc::channel();
    *gateway.emit_hook.lock().unwrap() = Some(Arc::new(move |gateway, event| {
        if wanted(event) {
            let admission = gateway
                .arbiter
                .interactive_tools()
                .try_acquire()
                .map(drop)
                .map_err(|error| crate::capture::interactive_admission_error(error).code);
            let _ = sender.send((event.clone(), admission));
        }
    }));
    admissions
}

/// 发布一帧画面并保存与它同尺寸的测种配置。
fn saved_seed(gateway: &CoreGateway) {
    let generation = gateway.frames.generation();
    gateway
        .frames
        .publish(Arc::new(RawFrame {
            source_id: generation.to_string(),
            video_generation: generation,
            frame_id: 1,
            frame_seq: 1,
            captured_at_ms: 1,
            width: 2,
            height: 2,
            pixel_format: PixelFormat::Gray8,
            planes: vec![PlaneLayout {
                offset: 0,
                stride: 2,
            }],
            bytes: Arc::new(vec![1, 100, 200, 255]),
        }))
        .unwrap();
    let rect = json!({"x":0,"y":0,"w":2,"h":2});
    let draft = gateway
        .request(
            "config.captureTemplate",
            json!({"configId":"config_slot.json","rect":rect,"frameId":"1"}),
        )
        .unwrap();
    gateway
        .request(
            "config.saveSeed",
            json!({"mode":"create","templateDraftId":draft["draftId"],
                "config":{"id":"config_slot.json","kind":"normal","roi":rect,"threshold":0.9,"npc":0}}),
        )
        .unwrap();
}

#[test]
fn capture_result_admits_the_next_start_at_once() {
    // SPEC-LOCK：手动采集和试测停止后，收到结果的那一刻再次启动必定获准。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(&dir);
    saved_seed(&gateway);
    let admissions = probe(&gateway, |event| event["type"] == "capture.result");
    for test in [false, true, false] {
        gateway
            .request(
                "capture.start",
                json!({"seedConfigId":"config_slot.json","mode":"seed","test":test}),
            )
            .unwrap();
        gateway.request("capture.stop", json!({})).unwrap();
        let (result, admission) = admissions.recv_timeout(EVENT_TIMEOUT).unwrap();
        assert_eq!(result["ok"], false);
        assert_eq!(admission, Ok(()), "结果早于交互槽归还，test={test}");
    }
}

#[test]
fn script_end_admits_the_next_run_at_once() {
    // SPEC-LOCK：编辑器脚本正常结束、出错或被停止，收到终态的那一刻再次启动必定获准。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(&dir);
    gateway
        .controller
        .connect_with(
            "COM20",
            Box::new(controller_port::MockEasyConTransport::new()),
        )
        .unwrap();
    let admissions = probe(&gateway, |event| {
        event["type"] == "script.state"
            && matches!(event["state"]["status"].as_str(), Some("idle" | "error"))
    });
    for (text, stop, status) in [
        ("WAIT 1\n", false, "idle"),
        ("$a = 0\n$b = 1 / $a\n", false, "error"),
        ("WAIT 60000\n", true, "idle"),
        ("WAIT 1\n", false, "idle"),
    ] {
        gateway
            .request("scripts.run", json!({"path":"slot.txt","text":text}))
            .unwrap();
        if stop {
            gateway.request("scripts.stop", json!({})).unwrap();
        }
        let (event, admission) = admissions.recv_timeout(EVENT_TIMEOUT).unwrap();
        assert_eq!(event["state"]["status"], status, "{event}");
        assert_eq!(admission, Ok(()), "终态早于交互槽归还：{text}");
    }
}
