//! 手柄输出广播的先后次序。后台扫描关闭，由用例决定每次读取和发布的先后。

use super::*;
use crate::{GatewayOptions, synthetic::VIRTUAL_EASYCON_PORT};
use std::time::{Duration, Instant};

fn gateway(dir: &tempfile::TempDir) -> CoreGateway {
    let mut options = GatewayOptions::new(dir.path(), dir.path());
    options.synthetic.enabled = true;
    options.manual_scan = true;
    options.ocr = Some(Arc::new(vision_ops::ocr::MockOcrEngine::fixed("", 1.0)));
    let gateway = CoreGateway::new(options).unwrap();
    gateway
        .request(
            "devices.connectEasyCon",
            json!({"port":VIRTUAL_EASYCON_PORT}),
        )
        .unwrap();
    gateway
}

/// 按下 A 并等串口线程写出。按键请求只负责入队，返回时输出可能还没变化。
fn press_a(gateway: &CoreGateway) {
    let mut outputs = gateway.controller.subscribe_output();
    gateway
        .request("controller.key", json!({"key":"A","pressed":true}))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while outputs
        .next_until(deadline)
        .expect("按键未写出")
        .report
        .buttons
        != [SwitchButton::A]
    {}
}

/// 走玩家松键入口。请求返回时归中已写出并广播。
fn release(gateway: &CoreGateway) {
    gateway.request("controller.release", json!({})).unwrap();
}

fn sample(gateway: &CoreGateway) -> ControllerSample {
    gateway.sample_controller_with(|| gateway.controller.output().report)
}

fn shown_buttons(gateway: &CoreGateway) -> Value {
    let events = gateway.snapshot_bundle().events;
    let last = events.iter().rfind(|e| e["type"] == "controller.output");
    last.unwrap()["buttons"].clone()
}

#[test]
fn stale_controller_sample_cannot_override_a_later_neutral() {
    // SPEC-LOCK：观察线程读到按下后被抢占，请求线程归中并广播，随后旧读取才发布。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(&dir);
    press_a(&gateway);
    gateway.sync_controller();
    let events = gateway.subscribe_events();
    let stale = sample(&gateway);
    assert_eq!(stale.report.buttons, [SwitchButton::A]);
    release(&gateway);
    gateway.publish_controller(stale);
    let shown: Vec<_> = events
        .try_iter()
        .filter(|e| e.event["type"] == "controller.output")
        .map(|e| e.event["buttons"].clone())
        .collect();
    assert_eq!(shown, [json!([])]);
    assert_eq!(shown_buttons(&gateway), json!([]));
}

#[test]
fn neutral_during_controller_read_keeps_the_later_neutral_broadcast() {
    // SPEC-LOCK：读到按下后、读取返回前，另一方归中并广播。序号若在读完后才登记，
    // 旧的按下会排在归中之后。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(&dir);
    press_a(&gateway);
    gateway.sync_controller();
    let stale = gateway.sample_controller_with(|| {
        let report = gateway.controller.output().report;
        release(&gateway);
        report
    });
    assert_eq!(stale.report.buttons, [SwitchButton::A], "反例须先读到按下");
    gateway.publish_controller(stale);
    assert_eq!(shown_buttons(&gateway), json!([]));
}

#[test]
fn last_controller_broadcast_matches_the_output_for_every_publish_order() {
    // SPEC-LOCK：按下与归中各读取一次，再按任意先后发布，最后一次广播都等于最终输出。
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for ends_pressed in [false, true] {
        for order in ORDERS {
            let dir = tempfile::tempdir().unwrap();
            let gateway = gateway(&dir);
            let mut samples = [0, 1, 2].map(|step| {
                if (step % 2 == 0) == ends_pressed {
                    press_a(&gateway);
                } else {
                    release(&gateway);
                }
                Some(sample(&gateway))
            });
            for index in order {
                gateway.publish_controller(samples[index].take().unwrap());
            }
            let expected = if ends_pressed {
                json!(["A"])
            } else {
                json!([])
            };
            assert_eq!(shown_buttons(&gateway), expected, "{order:?}");
        }
    }
}

#[test]
fn later_activity_sample_does_not_discard_the_controller_broadcast() {
    // SPEC-LOCK：两种状态各自排序。活动状态读取得更晚、发布得更早时，手柄输出仍要送达。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(&dir);
    press_a(&gateway);
    gateway.sync_controller();
    // 只归中、不广播，使送达与否只取决于下面这次发布。
    gateway.release_manual().unwrap();
    let neutral = sample(&gateway);
    // 活动状态的序号要超过此前全部手柄输出读取，两者若共用计数就会在这里暴露。
    for _ in 0..8 {
        gateway.sync_activity();
    }
    assert_eq!(shown_buttons(&gateway), json!(["A"]));
    gateway.publish_controller(neutral);
    assert_eq!(shown_buttons(&gateway), json!([]));
}
