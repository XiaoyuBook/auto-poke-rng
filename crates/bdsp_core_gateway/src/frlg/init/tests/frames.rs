use super::*;

// AUT.3 / #104：没有样本的系统页发键前确认不是游戏，没有样本的标题发键前确认是游戏。
#[test]
fn unseen_pages_are_rechecked_by_kind_before_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    let gateway = CoreGateway::new(options).unwrap();
    let hub = gateway.frames.as_ref();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    let video = crate::frlg::VideoWatch::default();
    let templates = Templates::new();
    let mut port = Port {
        gateway: &gateway,
        generation: hub.generation(),
        gate: &gate,
        sink: &mut Offline,
        look: Look {
            console: Console::Switch,
            leaf_green: true,
            no_pokedex: false,
            safari: false,
        },
        templates: &templates,
        debug: false,
        video: &video,
        frame: None,
        map: None,
        scores: String::new(),
    };
    let page = |shade: u8| vec![shade; 320 * 180];
    // 依据帧与当前帧不同才会真的比较画面。
    for (seq, (picture, system, game)) in [
        (game_picture(), false, true),
        (page(235), true, false),
        (page(50), true, false),
        // 启动途中的黑屏不是游戏，也不能在标题上按 A。
        (page(0), true, false),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = seq as u64 * 2 + 1;
        for (step, gray) in [page(120), picture].into_iter().enumerate() {
            let mut frame = gray_frame(hub.generation(), enlarge(&gray));
            frame.frame_seq = seq + step as u64;
            frame.frame_id = frame.frame_seq;
            frame.captured_at_ms = gateway.clock.now_ms();
            let frame = Arc::new(frame);
            hub.publish(frame.clone()).unwrap();
            if step == 0 {
                port.frame = Some(frame);
            }
        }
        let deadline = port.now_ms() + 60_000;
        assert_eq!(
            port.agrees(Screen::UnseenPage, deadline),
            Ok(system),
            "{seq}"
        );
        assert_eq!(
            port.agrees(Screen::UnseenTitle, deadline),
            Ok(game),
            "{seq}"
        );
    }
}

// SPEC-FRLG / AUT.3：发键前按最新一帧复核。有参照时必须仍是那处地图，菜单和对话框盖上来就不算；
// 没有参照时只要求游戏画幅还在，之后由菜单出现确认。
#[test]
fn the_map_is_rechecked_against_its_reference() {
    let dir = tempfile::tempdir().unwrap();
    let options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    let gateway = CoreGateway::new(options).unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    let clean = vision::map_fixture();
    let covered = |[x, y, w, h]: [usize; 4]| {
        let mut gray = clean.clone();
        for row in gray.chunks_exact_mut(320).skip(y).take(h) {
            row[x..x + w].fill(248);
        }
        gray
    };
    let map = LumaGrid::from_gray(&clean, 320, 180).unwrap();
    let mut seq = 0;
    for (name, gray, on_map, on_field) in [
        ("地图", clean.clone(), true, true),
        ("地名牌", covered([25, 0, 144, 36]), true, true),
        ("菜单", covered([214, 6, 80, 130]), false, true),
        ("对话框", covered([25, 130, 270, 50]), false, true),
        ("黑屏", vec![0; 320 * 180], false, false),
    ] {
        for (source, known, expected) in [
            (Screen::Map, Some(map), on_map),
            (Screen::Map, None, false),
            (Screen::Field, None, on_field),
        ] {
            let mut publish = |gray: &[u8]| {
                seq += 1;
                let mut frame = gray_frame(generation, enlarge(gray));
                (frame.frame_seq, frame.frame_id) = (seq, seq);
                let frame = Arc::new(frame);
                hub.publish(frame.clone()).unwrap();
                frame
            };
            let basis = publish(&clean);
            publish(&gray);
            let mut port = Port {
                gateway: &gateway,
                generation,
                gate: &gate,
                sink: &mut Offline,
                look: Look::default(),
                templates: &Templates::new(),
                debug: false,
                video: &crate::frlg::VideoWatch::default(),
                frame: Some(basis),
                map: known,
                scores: String::new(),
            };
            let deadline = port.now_ms() + 60_000;
            assert_eq!(
                port.agrees(source, deadline),
                Ok(expected),
                "{name} {source:?} 参照={}",
                known.is_some()
            );
        }
    }
}

#[test]
fn bad_mjpg_must_not_rescore_older_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    let old = Arc::new(gray_frame(generation, vec![0; 1920 * 1080]));
    hub.publish(old.clone()).unwrap();
    while video_hub::monotonic_ms() == 0 {
        std::thread::yield_now();
    }
    hub.publish_pending_jpeg_for_test(generation, 2, 1920, 1080, Arc::from([1u8, 2, 3]), None)
        .unwrap();
    assert_eq!(hub.latest_meta(generation).unwrap().frame_seq, 2);
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    let mut port = Port {
        gateway: &gateway,
        generation,
        gate: &gate,
        sink: &mut Offline,
        look: Look::default(),
        templates: &Templates::new(),
        debug: false,
        video: &crate::frlg::VideoWatch::default(),
        frame: Some(old),
        map: None,
        scores: String::new(),
    };
    let deadline = port.now_ms() + 120;
    let observed = port.observe(0, deadline, true);
    assert!(port.now_ms() >= deadline, "FR-78：单张坏帧应继续等到原期限");
    assert!(
        observed.is_err() && port.scores.is_empty(),
        "{observed:?} {}",
        port.scores
    );

    // FR-78：同代坏帧后有新帧到达时，读取须恢复且只返回新像素。
    // 用剩余预算回调精确控制新帧在解码回退之后发布，避免靠线程调度撞时序。
    for next in [3, 5, 7] {
        let published = std::cell::Cell::new(false);
        let deadline = port.now_ms() + 1000;
        let frame = fresh_frame(&gateway, generation, next - 1, &gate, || {
            if !published.replace(true) {
                let mut fresh = gray_frame(generation, vec![next as u8; 1920 * 1080]);
                fresh.frame_id = next;
                fresh.frame_seq = next;
                fresh.captured_at_ms = video_hub::monotonic_ms();
                hub.publish(Arc::new(fresh)).unwrap();
            }
            port.remaining(deadline)
        })
        .unwrap();
        assert_eq!(frame.frame_seq, next);
        assert_eq!(frame.bytes[0], next as u8);
        hub.publish_pending_jpeg_for_test(
            generation,
            next + 1,
            1920,
            1080,
            Arc::from([1u8, 2, 3]),
            None,
        )
        .unwrap();
    }
}

#[test]
fn deadline_after_materializing_a_good_frame_is_a_soft_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    hub.publish(Arc::new(gray_frame(generation, vec![0; 1920 * 1080])))
        .unwrap();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    // SPEC-FRLG：按需解码可能在 hub.latest 返回好帧后才越过期限，观察者应结束本窗口，
    // 让捕获后的地图确认继续尝试后续窗口，而不是把正常期限耗尽升级为视频故障。
    let result = fresh_frame(&gateway, generation, 1, &gate, || {
        Err(FreshFrameError::Deadline)
    });
    assert!(matches!(result, Err(FreshFrameError::Deadline)));
}

#[test]
fn failed_mjpg_materialization_remains_a_hard_read_error() {
    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    hub.publish_pending_jpeg_for_test(generation, 1, 1920, 1080, Arc::from([1_u8, 2, 3]), None)
        .unwrap();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    let result = fresh_frame(&gateway, generation, 1, &gate, || Ok(100));
    assert!(matches!(result, Err(FreshFrameError::Failed(reason)) if reason == "未收到画面"));
}

/// FR-86 / R.4：枚举好/坏 MJPG 帧与期限前后相位边界，并验证每实例测试钩子互相隔离，不依赖墙钟竞争。
#[test]
fn fr86_mjpg_materialization_and_deadline_phase_matrix() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Clone, Copy, Debug)]
    enum FrameKind {
        DecodedGood,
        PendingGoodMjpg,
        PendingBadMjpgNoPrior,
        PendingBadMjpgAfterPrior,
    }

    #[derive(Clone, Copy, Debug)]
    enum Phase {
        BeforeDeadline,
        AtOrAfterDeadline,
    }

    let good_jpeg = video_hub::LatestFrameHub::encode_test_jpeg(1920, 1080, 17);
    let bad_jpeg: Arc<[u8]> = Arc::from([1_u8, 2, 3]);

    for kind in [
        FrameKind::DecodedGood,
        FrameKind::PendingGoodMjpg,
        FrameKind::PendingBadMjpgNoPrior,
        FrameKind::PendingBadMjpgAfterPrior,
    ] {
        for phase in [Phase::BeforeDeadline, Phase::AtOrAfterDeadline] {
            let dir = tempfile::tempdir().unwrap();
            let gateway = CoreGateway::new(crate::GatewayOptions::new(
                dir.path(),
                dir.path().join("scripts"),
            ))
            .unwrap();
            let hub = gateway.frames.as_ref();
            let generation = hub.generation();
            let expected_seq = match kind {
                FrameKind::DecodedGood => {
                    hub.publish(Arc::new(gray_frame(generation, vec![11; 1920 * 1080])))
                        .unwrap();
                    1
                }
                FrameKind::PendingGoodMjpg => {
                    hub.publish_pending_jpeg_for_test(
                        generation,
                        2,
                        1920,
                        1080,
                        good_jpeg.clone(),
                        None,
                    )
                    .unwrap();
                    2
                }
                FrameKind::PendingBadMjpgNoPrior => {
                    hub.publish_pending_jpeg_for_test(
                        generation,
                        1,
                        1920,
                        1080,
                        bad_jpeg.clone(),
                        None,
                    )
                    .unwrap();
                    1
                }
                FrameKind::PendingBadMjpgAfterPrior => {
                    hub.publish(Arc::new(gray_frame(generation, vec![1; 1920 * 1080])))
                        .unwrap();
                    hub.publish_pending_jpeg_for_test(
                        generation,
                        2,
                        1920,
                        1080,
                        bad_jpeg.clone(),
                        None,
                    )
                    .unwrap();
                    2
                }
            };

            let hook_hits = Arc::new(AtomicUsize::new(0));
            let hits_clone = hook_hits.clone();
            let deadline_crossed = Arc::new(AtomicBool::new(false));
            let crossed_clone = deadline_crossed.clone();
            *gateway.frlg.fresh_frame_hook.lock().unwrap() = Some(Box::new(move |_| {
                hits_clone.fetch_add(1, Ordering::SeqCst);
                if matches!(phase, Phase::AtOrAfterDeadline) {
                    crossed_clone.store(true, Ordering::SeqCst);
                }
            }));

            let token = arbiter::CancelSource::new().token();
            let gate = RunGate::new(&token, &|| Ok(()));
            let recovered = std::cell::Cell::new(false);
            let result = fresh_frame(&gateway, generation, expected_seq, &gate, || {
                if deadline_crossed.load(Ordering::SeqCst) {
                    return Err(FreshFrameError::Deadline);
                }
                // FR-78：坏 MJPG 回退到旧帧号且未到期限时，等下一张有效帧到达后恢复。
                if matches!(kind, FrameKind::PendingBadMjpgAfterPrior) && !recovered.replace(true) {
                    let mut next = gray_frame(generation, vec![99; 1920 * 1080]);
                    next.frame_id = 3;
                    next.frame_seq = 3;
                    hub.publish(Arc::new(next)).unwrap();
                }
                Ok(100)
            });

            match (kind, phase) {
                (FrameKind::DecodedGood | FrameKind::PendingGoodMjpg, Phase::BeforeDeadline) => {
                    let frame = result.expect("期限前有效帧应成功返回");
                    assert_eq!(frame.frame_seq, expected_seq, "{kind:?}/{phase:?}");
                    assert_eq!(hook_hits.load(Ordering::SeqCst), 1, "{kind:?}/{phase:?}");
                }
                (FrameKind::PendingBadMjpgAfterPrior, Phase::BeforeDeadline) => {
                    let frame = result.expect("期限前坏帧回退后收到新帧应恢复");
                    assert_eq!(frame.frame_seq, 3, "{kind:?}/{phase:?}");
                    assert_eq!(hook_hits.load(Ordering::SeqCst), 1, "{kind:?}/{phase:?}");
                }
                (
                    FrameKind::DecodedGood
                    | FrameKind::PendingGoodMjpg
                    | FrameKind::PendingBadMjpgAfterPrior,
                    Phase::AtOrAfterDeadline,
                ) => {
                    assert!(
                        matches!(result, Err(FreshFrameError::Deadline)),
                        "{kind:?}/{phase:?}: {result:?}"
                    );
                    assert_eq!(hook_hits.load(Ordering::SeqCst), 1, "{kind:?}/{phase:?}");
                }
                (FrameKind::PendingBadMjpgNoPrior, _) => {
                    assert!(
                        matches!(result, Err(FreshFrameError::Failed(ref reason)) if reason == "未收到画面"),
                        "{kind:?}/{phase:?}: {result:?}"
                    );
                    assert_eq!(hook_hits.load(Ordering::SeqCst), 0, "{kind:?}/{phase:?}");
                }
            }
        }
    }

    // 实例隔离：给 gateway_a 安装的 fresh_frame_hook 不会影响并行/独立的 gateway_b。
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let gw_a = CoreGateway::new(crate::GatewayOptions::new(
        dir_a.path(),
        dir_a.path().join("scripts"),
    ))
    .unwrap();
    let gw_b = CoreGateway::new(crate::GatewayOptions::new(
        dir_b.path(),
        dir_b.path().join("scripts"),
    ))
    .unwrap();
    let a_fired = Arc::new(AtomicBool::new(false));
    let a_flag = a_fired.clone();
    *gw_a.frlg.fresh_frame_hook.lock().unwrap() = Some(Box::new(move |_| {
        a_flag.store(true, Ordering::SeqCst);
    }));
    let gen_b = gw_b.frames.generation();
    gw_b.frames
        .publish(Arc::new(gray_frame(gen_b, vec![7; 1920 * 1080])))
        .unwrap();
    let token = arbiter::CancelSource::new().token();
    let gate = RunGate::new(&token, &|| Ok(()));
    let frame_b = fresh_frame(&gw_b, gen_b, 1, &gate, || Ok(100)).unwrap();
    assert_eq!(frame_b.frame_seq, 1);
    assert!(!a_fired.load(Ordering::SeqCst));
    assert!(gw_a.frlg.fresh_frame_hook.lock().unwrap().is_some());
}
