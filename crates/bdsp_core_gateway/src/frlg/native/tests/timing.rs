use super::*;

// H25：构造「已经按完键、解码队列才交付旧画面」的采集卡。前 10 张即使
// 帧序号递增且跨过 100 ms 稳定条件，也只能由第 11 张及以后的采集作决定。
#[test]
fn delayed_frames_cannot_authorize_new_input() {
    use std::cell::Cell;
    use video_hub::{PixelFormat, PlaneLayout};
    struct Receipt;
    impl arbiter::Clock for Receipt {
        fn now_ms(&self) -> u64 {
            1000
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    options.clock = Some(Arc::new(Receipt));
    let gateway = CoreGateway::new(options).unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    let bytes = Arc::new(vec![0; 1920 * 1080]);
    // R.4：新帧由 RunGate 逐次发布，两段观察的 2 秒期限不受机器快慢影响。
    let _clock = crate::frlg::sim::WaitClock::start();
    let mut last = 0;
    for startup in [false, true] {
        let receipt = Cell::new(0u64);
        let publish = || {
            let captured = receipt.get();
            let seq = last + captured / 100 + 1;
            hub.publish(Arc::new(RawFrame {
                source_id: "回放".into(),
                frame_seq: seq,
                frame_id: seq,
                video_generation: generation,
                captured_at_ms: captured,
                width: 1920,
                height: 1080,
                pixel_format: PixelFormat::Gray8,
                planes: vec![PlaneLayout {
                    offset: 0,
                    stride: 1920,
                }],
                bytes: bytes.clone(),
            }))
            .unwrap();
            receipt.set(captured + 100);
            Ok(())
        };
        publish().unwrap();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &publish);
        if startup {
            let decoder = StartupObserver::new(hub, gateway.clock.as_ref(), generation, &gate);
            assert!(decoder.observe_startup(Signal::Fade, 2000).unwrap());
            assert!(receipt.get() > 1100, "开场使用了松键前的暗转帧");
        } else {
            let job = blocked_launch(dir.path());
            let mut device = Device {
                job: &job,
                gateway: &gateway,
                generation,
                gate: &gate,
                video: &VideoWatch::default(),
                init: &init::unknown_screen_fixture(dir.path()),
                sink: &mut init::Offline,
                round: 0,
                frame: None,
            };
            let seen = Flow::new(&mut device, &job.job, crate::frlg::sim::game::learned())
                .observe("", 2000, |_| {
                    assert!(receipt.get() > 1100, "校准使用了松键前的画面");
                    Ok(Some(()))
                })
                .unwrap();
            let (_, first_ms) = seen.unwrap();
            assert!(first_ms > 1000 && first_ms + 100 < receipt.get());
        }
        last = hub.latest_meta(generation).unwrap().frame_seq;
    }
}

// SPEC-FRLG / AUT.3：读完元数据到取像素之间可能换帧。换来的帧序号更新、采集时刻却早于起始帧时，
// 拍到的仍是松键前的画面，不能据此授权下一键，要等到真正更晚采集的帧。
#[test]
fn a_frame_swapped_in_before_decoding_is_checked_again() {
    use std::cell::Cell;
    use video_hub::{PixelFormat, PlaneLayout};
    let dir = tempfile::tempdir().unwrap();
    let options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    let gateway = CoreGateway::new(options).unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    let bytes = Arc::new(vec![0; 1920 * 1080]);
    let publish = |seq, captured_at_ms| {
        hub.publish(Arc::new(RawFrame {
            source_id: "回放".into(),
            frame_seq: seq,
            frame_id: seq,
            video_generation: generation,
            captured_at_ms,
            width: 1920,
            height: 1080,
            pixel_format: PixelFormat::Gray8,
            planes: vec![PlaneLayout {
                offset: 0,
                stride: 1920,
            }],
            bytes: bytes.clone(),
        }))
        .unwrap();
    };
    publish(2, 1100);
    let checks = Cell::new(0);
    let guard = || {
        checks.set(checks.get() + 1);
        match checks.get() {
            // 第 1 次核对在读元数据之前，第 2 次在取像素之前。
            2 => publish(3, 900),
            // 第 3 次核对时像素已经取到，此后才有更晚采集的帧。
            3 => publish(4, 1200),
            _ => {}
        }
        Ok(())
    };
    let token = arbiter::CancelSource::new().token();
    let job = blocked_launch(dir.path());
    let mut device = Device {
        job: &job,
        gateway: &gateway,
        generation,
        gate: &RunGate::new(&token, &guard),
        video: &VideoWatch::default(),
        init: &init::unknown_screen_fixture(dir.path()),
        sink: &mut init::Offline,
        round: 0,
        frame: None,
    };
    let after = Frame {
        seq: 1,
        captured_ms: 1000,
    };
    let until = clock::uptime() + Duration::from_secs(60);
    let next = device.next_frame(after, until).unwrap().unwrap();
    assert_eq!((next.seq, next.captured_ms), (4, 1200));
}

#[test]
fn delayed_good_frame_returns_none_then_a_later_map_window_can_match() {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;
    use video_hub::{PixelFormat, PlaneLayout};

    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let hub = gateway.frame_hub();
    let generation = hub.generation();
    let bytes = Arc::new(vec![0; 1920 * 1080]);
    let next_seq = Cell::new(1u64);
    let next_ms = Cell::new(video_hub::monotonic_ms() + 1000);
    let publish_next = || {
        let seq = next_seq.get();
        let captured_at_ms = next_ms.get();
        next_seq.set(seq + 1);
        next_ms.set(captured_at_ms + 100);
        hub.publish(Arc::new(RawFrame {
            source_id: "解码延迟回放".into(),
            frame_seq: seq,
            frame_id: seq,
            video_generation: generation,
            captured_at_ms,
            width: 1920,
            height: 1080,
            pixel_format: PixelFormat::Gray8,
            planes: vec![PlaneLayout {
                offset: 0,
                stride: 1920,
            }],
            bytes: bytes.clone(),
        }))
        .unwrap();
        Ok(())
    };
    // 初始帧：observe 进入循环前会记住它的 seq 与 captured_at_ms。
    publish_next().unwrap();

    let cancel = arbiter::CancelSource::new();
    let token = cancel.token();
    // R.4：通过 RunGate 同步推进新帧，避免后台线程与 sleep(5ms) 竞争调度。
    let gate = RunGate::new(&token, &publish_next);
    let job = blocked_launch(dir.path());
    let init = init::unknown_screen_fixture(dir.path());
    let mut sink = init::Offline;
    let mut device = Device {
        job: &job,
        gateway: &gateway,
        generation,
        gate: &gate,
        video: &VideoWatch::default(),
        init: &init,
        sink: &mut sink,
        round: 0,
        frame: None,
    };
    let mut flow = Flow::new(&mut device, &job.job, crate::frlg::sim::game::learned());

    // SPEC-FRLG：抓获后地图确认允许连续多个窗口因物化越过期限而返回 Ok(None)，
    // 后续 B 窗口仍要继续等图。通过每实例 fresh_frame_hook 确认真正命中了 Deadline 分支。
    for window in 0..2 {
        let hook_fired = Arc::new(AtomicBool::new(false));
        let flag = hook_fired.clone();
        let budget_ms = 25u64;
        let overshoot = Instant::now() + Duration::from_millis(budget_ms + 25);
        *gateway.frlg.fresh_frame_hook.lock().unwrap() = Some(Box::new(move |_| {
            flag.store(true, Ordering::SeqCst);
            let now = Instant::now();
            if overshoot > now {
                std::thread::sleep(overshoot - now);
            }
        }));
        let read_calls = Cell::new(0usize);
        let result = flow
            .observe("", budget_ms, |_| {
                read_calls.set(read_calls.get() + 1);
                Ok(Some(()))
            })
            .unwrap();
        assert_eq!(
            result, None,
            "window {window} 应在 fresh_frame 期限耗尽后返回 None"
        );
        assert!(
            hook_fired.load(Ordering::SeqCst),
            "window {window} 必须真正进入 fresh_frame 并触发每实例钩子"
        );
        assert_eq!(
            read_calls.get(),
            0,
            "window {window} 越过期限的帧不得进入 read 识别回调"
        );
    }

    // 后续地图窗口无物化超时，RunGate 同步发布间隔 100 ms 的新帧，应立即命中返回 Some。
    assert!(flow.observe("", 500, |_| Ok(Some(()))).unwrap().is_some());
}

// SPEC-FRLG / SPEC-LOCK：归中失败时手柄可能仍按着。即使玩家同时按了停止、收尾的归中又成功了，
// 也要按设备故障上报，并且不能再按下一个键。
#[test]
fn a_failed_release_is_reported_even_when_stopped() {
    use crate::frlg::sim::{self, game};
    for stop in [None, Some(5020)] {
        let dir = tempfile::tempdir().unwrap();
        let mut options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
        options.clock = Some(Arc::new(sim::SimClock));
        let gateway = CoreGateway::new(options).unwrap();
        *gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(|flow| {
            flow.tap(Key::A, 0)?;
            flow.tap(Key::B, 0)
        }));
        let job = blocked_launch(dir.path());
        let cancel = arbiter::CancelSource::new();
        let token = cancel.token();
        let guard = || Ok(());
        let gate = RunGate::new(&token, &guard);
        let setup = game::cases().remove(0).setup;
        let mut world = game::World::new(setup, 5000);
        world.stop_at = stop;
        sim::start(&gateway, &token, world);
        let video = VideoWatch::default();
        let result = job.run_rounds(
            &gateway,
            gateway.frames.generation(),
            &gate,
            &video,
            (&init::unknown_screen_fixture(dir.path()), game::learned()),
            &mut sim::Pad {
                failing: 1,
                gone: None,
            },
        );
        let world = sim::finish();
        let error = result.unwrap_err();
        assert_eq!(
            error.code, "FRLG_CALIBRATION",
            "{stop:?}：{}",
            error.message
        );
        assert!(error.message.contains("归中失败"), "{}", error.message);
        assert!(video.0.get().is_some(), "{stop:?}");
        let downs = world
            .trace
            .iter()
            .filter(|(_, text)| text.starts_with("按下"));
        assert_eq!(downs.count(), 1, "{stop:?}");
    }
}
