//! 交互槽归还与结果发布的先后次序。用发布钩子停在事件刚送达的那一刻，不依赖线程调度。

use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use video_hub::{FrameHub, PixelFormat, PlaneLayout, RawFrame};

use crate::{CoreGateway, GatewayOptions};

const EVENT_TIMEOUT: Duration = Duration::from_secs(20);
/// 终态发布前留给“没有等锁的扫描”跑完的时间，只用来暴露错误。
const SCAN_GRACE: Duration = Duration::from_millis(200);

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

/// 跨线程的先后记录。相邻的相同标签只记一次，周期刷新不影响比较。
#[derive(Clone, Default)]
pub(crate) struct Trail(Arc<(Mutex<Vec<String>>, Condvar)>);

impl Trail {
    pub(crate) fn push(&self, label: &str) {
        let mut labels = self.0.0.lock().unwrap();
        if labels.last().is_none_or(|last| last != label) {
            labels.push(label.to_owned());
        }
        self.0.1.notify_all();
    }

    /// 等到 `label` 出现，返回当时的全部记录。
    pub(crate) fn wait_for(&self, label: &str) -> Vec<String> {
        let (labels, timeout) = self
            .0
            .1
            .wait_timeout_while(self.0.0.lock().unwrap(), EVENT_TIMEOUT, |labels| {
                labels.iter().all(|seen| seen != label)
            })
            .unwrap();
        assert!(!timeout.timed_out(), "没有等到 {label}：{labels:?}");
        labels.clone()
    }
}

/// 在本次收尾发布 `ending` 选中的首个事件之前，由另一线程启动下一次同类任务。
pub(crate) struct NextStart {
    pub(crate) command: &'static str,
    pub(crate) payload: Value,
    pub(crate) ending: fn(&Value) -> bool,
    /// 该类任务的会话锁此刻是否被持有。
    pub(crate) locked: fn(&CoreGateway) -> bool,
    /// 事件的记录标签，空则不记。
    pub(crate) label: fn(&Value) -> Option<&str>,
    /// 下一次任务独有的标签。
    pub(crate) evidence: &'static str,
}

impl NextStart {
    /// 会话锁被持有时，等下一次取得交互槽就放行发布，它须等本次发布完。锁已放开时，
    /// 等下一次留下 `evidence` 再放行，抢先的事件因此必定排在本次之前，用例按次序失败而不是碰运气。
    pub(crate) fn arm(self, gateway: &CoreGateway, trail: &Trail) {
        let Self {
            command,
            payload,
            ending,
            locked,
            label,
            evidence,
        } = self;
        let seen = trail.clone();
        *gateway.emit_hook.lock().unwrap() = Some(Arc::new(move |_, event| {
            if let Some(label) = label(event) {
                seen.push(label);
            }
        }));
        let trail = trail.clone();
        let fired = AtomicBool::new(false);
        *gateway.before_emit_hook.lock().unwrap() = Some(Arc::new(move |gateway, event| {
            if !ending(event) || fired.swap(true, Ordering::AcqRel) {
                return;
            }
            let held = locked(gateway);
            let (next, payload) = (gateway.clone(), payload.clone());
            thread::spawn(move || next.request(command, payload).unwrap());
            if held {
                let deadline = Instant::now() + EVENT_TIMEOUT;
                while !gateway.arbiter.interactive_tools().is_occupied() {
                    assert!(Instant::now() < deadline, "下一次启动没有取得交互槽");
                    thread::yield_now();
                }
            } else {
                trail.wait_for(evidence);
            }
        }));
    }
}

/// 发布一帧画面并保存与它同尺寸的测种配置。
pub(crate) fn saved_seed(gateway: &CoreGateway) {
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

/// 停止一次脚本或采集，并在其终态发布前插入一次后台扫描，返回忙碌之后“终态”与“空闲”的先后。
fn order_with_scan_before_the_result(capture: bool) -> Vec<&'static str> {
    const SCAN: &str = "模拟后台扫描";
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(&dir);
    gateway
        .controller
        .connect_with(
            "COM20",
            Box::new(controller_port::MockEasyConTransport::new()),
        )
        .unwrap();
    saved_seed(&gateway);
    let is_result = move |event: &Value| {
        if capture {
            event["type"] == "capture.result"
        } else {
            event["type"] == "script.state"
                && matches!(event["state"]["status"].as_str(), Some("idle" | "error"))
        }
    };
    // 扫描到达会话锁或广播完都会给信号。
    // 其他线程的空闲读取也会经过这个钩子，只认扫描线程。
    let (progress, reached) = mpsc::channel();
    let blocked = progress.clone();
    *gateway.idle_blocked_hook.lock().unwrap() = Some(Arc::new(move || {
        if thread::current().name() == Some(SCAN) {
            let _ = blocked.send(());
        }
    }));
    let reached = Mutex::new(reached);
    let fired = AtomicBool::new(false);
    *gateway.before_emit_hook.lock().unwrap() = Some(Arc::new(move |gateway, event| {
        if !is_result(event) || fired.swap(true, Ordering::AcqRel) {
            return;
        }
        let (scan, done) = (gateway.clone(), progress.clone());
        thread::Builder::new()
            .name(SCAN.into())
            .spawn(move || {
                scan.sync_activity();
                let _ = done.send(());
            })
            .unwrap();
        let reached = reached.lock().unwrap();
        reached.recv_timeout(EVENT_TIMEOUT).expect("扫描没有进展");
        // 到达会话锁的信号先于真正取锁。终态发布前再留一段时间，没有等锁的扫描会在此期间广播空闲，
        // 用例按次序失败。等锁的扫描到放锁前都不会前进，这段时间的长短不影响正确代码的结果。
        let _ = reached.recv_timeout(SCAN_GRACE);
    }));
    let events = gateway.subscribe_events();
    let (start, payload, stop) = if capture {
        let payload = json!({"seedConfigId":"config_slot.json","mode":"seed","test":false});
        ("capture.start", payload, "capture.stop")
    } else {
        let payload = json!({"path":"slot.txt","text":"WAIT 60000\n"});
        ("scripts.run", payload, "scripts.stop")
    };
    gateway.request(start, payload).unwrap();
    gateway.request(stop, json!({})).unwrap();
    let mut busy = false;
    let order = std::iter::from_fn(|| events.recv_timeout(EVENT_TIMEOUT).ok())
        .filter_map(|envelope| {
            let event = envelope.event;
            if event["type"] == "app.activity" {
                let was = std::mem::replace(&mut busy, event["activity"]["busy"] == true);
                (was && !busy).then_some("空闲")
            } else {
                is_result(&event).then_some("终态")
            }
        })
        .take(2)
        .collect();
    gateway.shutdown_drain().unwrap();
    order
}

#[test]
fn script_end_is_published_before_the_idle_activity() {
    // SPEC-LOCK：交互槽归还后、脚本终态发布前，后台扫描读到槽已空。空闲仍须排在终态之后。
    assert_eq!(order_with_scan_before_the_result(false), ["终态", "空闲"]);
}

#[test]
fn capture_result_is_published_before_the_idle_activity() {
    // SPEC-LOCK：采集收尾同样先归还槽再发布，空闲须排在采集结果之后。
    assert_eq!(order_with_scan_before_the_result(true), ["终态", "空闲"]);
}
