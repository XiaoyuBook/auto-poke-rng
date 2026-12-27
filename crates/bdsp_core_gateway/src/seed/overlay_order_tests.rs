//! 画面覆盖层广播的先后次序。后台扫描关闭，由用例决定每次读取和发布的先后。

use super::*;
use crate::GatewayOptions;
use video_hub::{FrameHub, PixelFormat, PlaneLayout};

fn gateway(dir: &tempfile::TempDir) -> CoreGateway {
    let mut options = GatewayOptions::new(dir.path(), dir.path());
    options.manual_scan = true;
    options.ocr = Some(Arc::new(vision_ops::ocr::MockOcrEngine::fixed("", 1.0)));
    let core = CoreGateway::new(options).unwrap();
    let generation = core.frames.generation();
    core.frames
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
    core
}

/// 走玩家入口截取模板并展开编辑卡。
fn open_card(core: &CoreGateway) {
    let rect = json!({"x":0,"y":0,"w":2,"h":2});
    let draft = core
        .request(
            "config.captureTemplate",
            json!({"configId":"config_order.json","rect":rect,"frameId":"1"}),
        )
        .unwrap();
    core.request(
        "config.previewRoi",
        json!({
            "configId":"config_order.json","roi":rect,"threshold":0.8,
            "templateDraftId":draft["draftId"]
        }),
    )
    .unwrap();
}

/// 走玩家收起编辑卡入口。请求返回时空覆盖层已广播。
fn close_card(core: &CoreGateway) {
    core.request("config.previewRoi", json!({"clear":true,"keepDrafts":true}))
        .unwrap();
}

fn shown(core: &CoreGateway) -> Value {
    let events = core.snapshot_bundle().events;
    let last = events.iter().rfind(|e| e["type"] == "overlay");
    last.unwrap()["overlay"].clone()
}

/// 与后台扫描相同：先登记，再按当前帧计算草稿框。
fn sample_draft(core: &CoreGateway) -> OverlaySample {
    let frame = core.lookup_frame(None, None).unwrap();
    core.sample_overlay_with(|| core.frame_overlay(&frame))
        .expect("反例须先算出草稿框")
}

fn blink(core: &CoreGateway) -> OverlaySample {
    let rect = VisionRect {
        x: 0,
        y: 0,
        width: 2,
        height: 2,
    };
    let sample = BlinkSample {
        roi: rect,
        hit: rect,
        score: 0.95,
        threshold: 0.8,
        blinking: false,
    };
    core.record_blink_sample(core.frames.generation(), None, sample)
        .expect("首次匹配须推送")
}

#[test]
fn stale_draft_overlay_cannot_override_a_later_close() {
    // SPEC-15：后台扫描算出草稿框后被抢占，玩家收起编辑卡并广播空覆盖层，随后旧框才发布。
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(&dir);
    open_card(&core);
    let events = core.subscribe_events();
    let stale = sample_draft(&core);
    assert_eq!(stale.event["overlay"]["matchPreview"], true);
    close_card(&core);
    core.publish_overlay(stale);
    let sent: Vec<_> = events
        .try_iter()
        .filter(|e| e.event["type"] == "overlay")
        .map(|e| e.event["overlay"].clone())
        .collect();
    assert_eq!(sent, [json!({})]);
    assert_eq!(shown(&core), json!({}));
}

#[test]
fn close_during_overlay_read_keeps_the_empty_overlay() {
    // SPEC-15：读到草稿后、匹配算完前收起编辑卡。序号若在读完后才登记，旧框会排在空覆盖层之后。
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(&dir);
    open_card(&core);
    let frame = core.lookup_frame(None, None).unwrap();
    let stale = core
        .sample_overlay_with(|| {
            let event = core.frame_overlay(&frame);
            close_card(&core);
            event
        })
        .expect("反例须先算出草稿框");
    core.publish_overlay(stale);
    assert_eq!(shown(&core), json!({}));
}

#[test]
fn last_overlay_broadcast_matches_the_draft_for_every_publish_order() {
    // SPEC-15：展开与收起各读取一次，再按任意先后发布，最后一次广播都等于最终草稿状态。
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for ends_open in [false, true] {
        for order in ORDERS {
            let dir = tempfile::tempdir().unwrap();
            let core = gateway(&dir);
            open_card(&core);
            let draft = core.seed.0.lock().unwrap().preview.clone();
            let mut samples = [0, 1, 2].map(|step| {
                // 直接改草稿、不走请求，使广播次序只取决于下面的发布。
                let open = (step % 2 == 0) == ends_open;
                core.seed.0.lock().unwrap().preview = draft.clone().filter(|_| open);
                core.sample_overlay_with(|| Some(core.current_overlay()))
            });
            for index in order {
                core.publish_overlay(samples[index].take().unwrap());
            }
            assert_eq!(shown(&core)["matchPreview"] == true, ends_open, "{order:?}");
        }
    }
}

#[test]
fn stale_blink_overlay_cannot_override_a_later_stop() {
    // SPEC-15：采集线程记下匹配后被抢占，停止流程清除并广播空覆盖层，随后旧识别框才发布。
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(&dir);
    let stale = blink(&core);
    core.clear_blink_sample(None);
    assert_eq!(shown(&core), json!({}));
    core.publish_overlay(stale);
    assert_eq!(shown(&core), json!({}));
}

#[test]
fn draft_read_before_capture_cannot_override_the_live_blink() {
    // SPEC-15：采集开始前算出的草稿框晚到时，画面仍显示实际采集的识别框。
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(&dir);
    open_card(&core);
    let stale = sample_draft(&core);
    let live = blink(&core);
    core.publish_overlay(live);
    core.publish_overlay(stale);
    assert_eq!(shown(&core)["matchPreview"], false);
}

#[test]
fn later_samples_of_other_states_do_not_discard_the_overlay() {
    // SPEC-15：各种状态独立排序。活动和手柄状态读取得更晚、发布得更早时，空覆盖层仍要送达。
    let dir = tempfile::tempdir().unwrap();
    let core = gateway(&dir);
    open_card(&core);
    core.seed.0.lock().unwrap().preview = None;
    let empty = core
        .sample_overlay_with(|| Some(core.current_overlay()))
        .unwrap();
    // 另两种状态的序号要超过此前全部覆盖层读取，若共用计数就会在这里暴露。
    for _ in 0..8 {
        core.sync_activity();
        core.sync_controller();
    }
    assert_eq!(shown(&core)["matchPreview"], true);
    core.publish_overlay(empty);
    assert_eq!(shown(&core), json!({}));
}
