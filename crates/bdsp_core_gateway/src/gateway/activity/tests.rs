use super::*;

fn gateway(dir: &Path) -> CoreGateway {
    let mut options = GatewayOptions::new(dir, dir);
    // 关闭后台扫描，由用例决定每次读取和发布的先后。
    options.manual_scan = true;
    options.ocr = Some(Arc::new(vision_ops::ocr::MockOcrEngine::fixed("", 1.0)));
    CoreGateway::new(options).unwrap()
}

fn snapshot_busy(gateway: &CoreGateway) -> Value {
    let events = gateway.snapshot_bundle().events;
    let last = events.iter().rfind(|e| e["type"] == "app.activity");
    last.unwrap()["activity"]["busy"].clone()
}

#[test]
fn stale_activity_sample_cannot_override_a_later_release() {
    // SPEC-LOCK：观察线程读到忙碌后被抢占，请求线程释放并广播空闲，随后旧读取才发布。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(dir.path());
    let events = gateway.subscribe_events();
    let permit = gateway.arbiter.interactive_tools().try_acquire().unwrap();
    gateway.sync_activity();
    let stale = gateway.sample_activity();
    permit.complete();
    gateway.sync_activity();
    gateway.publish_activity(stale);
    let busy: Vec<_> = events
        .try_iter()
        .map(|e| e.event["activity"]["busy"].clone())
        .collect();
    assert_eq!(busy, [json!(true), json!(false)]);
    assert_eq!(snapshot_busy(&gateway), false);
}

#[test]
fn release_during_activity_read_keeps_the_later_idle_broadcast() {
    // SPEC-LOCK：读到忙碌后、读取返回前，另一方释放占用并广播空闲。序号若在读完后才登记，
    // 旧的忙碌会排在空闲之后。
    let dir = tempfile::tempdir().unwrap();
    let gateway = gateway(dir.path());
    let permit = gateway.arbiter.interactive_tools().try_acquire().unwrap();
    gateway.sync_activity();
    let stale = gateway.sample_activity_with(|| {
        let read = (gateway.activity_blockers(), gateway.closing());
        permit.complete();
        gateway.sync_activity();
        read
    });
    assert!(!stale.blockers.is_empty(), "反例须先读到忙碌");
    gateway.publish_activity(stale);
    assert_eq!(snapshot_busy(&gateway), false);
}

#[test]
fn last_activity_broadcast_matches_the_state_for_every_publish_order() {
    // SPEC-LOCK：占用与释放各读取一次，再按任意先后发布，最后一次广播都等于最终状态。
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for ends_busy in [false, true] {
        for order in ORDERS {
            let dir = tempfile::tempdir().unwrap();
            let gateway = gateway(dir.path());
            let mut permit = None;
            let mut samples = [0, 1, 2].map(|step| {
                permit = ((step % 2 == 0) == ends_busy)
                    .then(|| gateway.arbiter.interactive_tools().try_acquire().unwrap());
                Some(gateway.sample_activity())
            });
            for index in order {
                gateway.publish_activity(samples[index].take().unwrap());
            }
            assert_eq!(snapshot_busy(&gateway), ends_busy, "{order:?}");
        }
    }
}
