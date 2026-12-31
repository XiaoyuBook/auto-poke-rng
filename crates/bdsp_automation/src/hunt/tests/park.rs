use super::*;
use crate::hunt::{
    DexSpeed, Flipped,
    park::{self, BEATS, Watch, darkest},
};
use bdsp_actions::{
    controller_port::{HatDir, SwitchReport},
    video_hub::{PixelFormat, PlaneLayout, RawFrame},
};

const SCRIPT: &str = include_str!("../../../../../script/玫瑰公园.txt");

/// 脚本停止连按前最后一次按下 A 的时刻，单位毫秒，从推上起算。
const SCRIPT_LAST_A: u64 = 12_156;

/// 主机实录（2026-12-30，洛奇亚）的两次白屏，单位毫秒，从推上起算。
/// `load` 是换场景白屏，之后走 1.4 秒到宝可梦面前，关掉叫声对话后闪白并加载战斗。
#[derive(Clone, Copy, Debug)]
struct Host {
    room_ms: u64,
    load_ms: u64,
    battle_ms: u64,
}

const RECORDED: Host = Host {
    room_ms: 7_800,
    load_ms: 2_300,
    battle_ms: 3_600,
};

impl Host {
    fn space(self) -> u64 {
        self.room_ms + self.load_ms
    }
    /// 走到面前、弹出叫声、再关掉的时刻。
    fn trigger(self) -> u64 {
        self.space() + 1_900
    }
    fn white(self, at: u64) -> bool {
        let trigger = self.trigger();
        (self.room_ms..self.space()).contains(&at)
            // 触发瞬间闪白一下，画面恢复后才开始战斗加载。
            || (trigger..trigger + 100).contains(&at)
            || (trigger + 1_600..self.battle()).contains(&at)
    }
    fn battle(self) -> u64 {
        self.trigger() + 1_600 + self.battle_ms
    }
}

fn frame(value: u8, at: u64) -> Arc<RawFrame> {
    Arc::new(RawFrame {
        source_id: "park".into(),
        frame_id: at + 1_000,
        frame_seq: at + 1_000,
        video_generation: 1,
        captured_at_ms: at,
        width: 64,
        height: 32,
        pixel_format: PixelFormat::Bgra8,
        planes: vec![PlaneLayout {
            offset: 0,
            stride: 256,
        }],
        bytes: Arc::new(vec![value; 64 * 32 * 4]),
    })
}

type Sent = Vec<(u64, SwitchReport)>;

/// 按 `host` 放映画面并跑完内置撞帧，返回结果、返回时刻和写出的全部状态。
fn play(host: Option<Host>) -> (Result<(), WorkflowFailure>, u64, Sent) {
    let h = Harness::new();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let (log, clock) = (sent.clone(), h.now.clone());
    h.transport
        .observe_reports(move |report| log.lock().unwrap().push((clock.now_ms(), report.clone())));
    let publish = |at: u64| {
        // 双按 HOME 占去推上之前的 359 毫秒。
        let white = host.is_some_and(|host| at >= 359 && host.white(at - 359));
        h.hub
            .publish(frame(if white { 255 } else { 60 }, at))
            .unwrap();
    };
    publish(0);
    let sleep = |duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
        publish(h.now.now_ms());
    };
    let ctx = h.context(&sleep);
    let result = park::run(&ctx, true, &mut || Ok(()), None, &ctx.permit.cancel_token());
    assert!(!h.controller.output().lease_active, "返回前须交还手柄");
    let sent = sent.lock().unwrap().clone();
    (result, h.now.now_ms(), sent)
}

fn presses(sent: &Sent) -> Vec<u64> {
    sent.iter()
        .filter(|(_, report)| report.buttons.contains(&SwitchButton::A))
        .map(|(at, _)| *at)
        .collect()
}

#[test]
fn spec40_beats_match_the_script() {
    // SPEC-40：节奏照搬脚本。逐条重放脚本文本，与内置表比较每一毫秒的按键和摇杆。
    let (mut held, mut up, mut started) = (Vec::<&str>::new(), false, false);
    let mut expected = Vec::<(u8, u64)>::new();
    for line in SCRIPT.lines() {
        let words: Vec<_> = line
            .trim_start_matches('\u{feff}')
            .split_whitespace()
            .collect();
        match words[..] {
            ["HOME" | "A" | "B", "DOWN"] => {
                started = true;
                held.push(words[0]);
            }
            ["HOME" | "A" | "B", "UP"] => held.retain(|key| *key != words[0]),
            ["LS", "UP"] => up = true,
            ["LS", "RESET"] => break,
            ["WAIT", ms] if started => {
                let bit = |key, bit| u8::from(held.contains(&key)) * bit;
                let state = u8::from(up) + bit("A", 2) + bit("B", 4) + bit("HOME", 8);
                let ms: u64 = ms.parse().unwrap();
                match expected.last_mut() {
                    _ if ms == 0 => {}
                    Some(last) if last.0 == state => last.1 += ms,
                    _ => expected.push((state, ms)),
                }
            }
            _ => {}
        }
    }
    assert_eq!(BEATS.to_vec(), expected);
}

#[test]
fn spec40_mashes_until_battle_however_slow_the_load() {
    // 脚本从推上起 12.3 秒停止连按。换场景慢 1 秒以上的主机会停在叫声对话前，甚至走不到面前。
    for load_ms in [500, 2_300, 3_300, 10_000, 45_000, 240_000] {
        for battle_ms in [600, 3_600, 90_000] {
            let host = Host {
                load_ms,
                battle_ms,
                ..RECORDED
            };
            let (result, ended, sent) = play(Some(host));
            result.unwrap();
            let last = *presses(&sent).last().unwrap() - 359;
            assert!(
                (host.trigger() - 400..=host.trigger() + 100).contains(&last),
                "{host:?} 最后一次 A 在 {last}"
            );
            // 反例：脚本从推上起 12.3 秒按最后一下，这些主机此时还没触发。
            assert_eq!(load_ms >= 3_300, host.trigger() > SCRIPT_LAST_A, "{host:?}");
            // 换场景期间也不松开摇杆，触发后立即归中，此后零按键。
            let pushing = sent
                .iter()
                .filter(|(at, _)| (400..host.trigger()).contains(at));
            assert!(pushing.clone().count() > 50);
            assert!(pushing.into_iter().all(|(_, r)| r.left_stick.y == 0));
            assert_eq!(sent.last().unwrap().1, SwitchReport::NEUTRAL);
            // 战斗画面出来才返回，首段对话的 30 秒期限不含加载。
            let battle = host.battle() + 359;
            assert!((battle..battle + 200).contains(&ended), "{host:?} {ended}");
        }
    }
}

#[test]
fn spec40_recorded_run_keeps_the_script_cadence() {
    // 参考主机上，触发之前写出的按下时刻须与脚本一致。
    let (result, _, sent) = play(Some(RECORDED));
    result.unwrap();
    let mut due = 0;
    let mut expected = Vec::new();
    for (state, hold) in BEATS {
        if state & 2 != 0 && expected.last().is_none_or(|(end, _)| *end != due) {
            expected.push((due + hold, due));
        } else if state & 2 != 0 {
            expected.last_mut().unwrap().0 += hold;
        }
        due += hold;
    }
    let mut actual = Vec::<u64>::new();
    let mut held = false;
    for (at, report) in &sent {
        let now = report.buttons.contains(&SwitchButton::A);
        if now && !held {
            actual.push(*at);
        }
        held = now;
    }
    let expected: Vec<_> = expected.into_iter().map(|(_, at)| at).collect();
    assert!(actual.len() > 55, "只按了 {} 下", actual.len());
    assert_eq!(actual, expected[..actual.len()]);
}

#[test]
fn spec40_stops_when_nothing_happens() {
    // 没对准石台或没有石板时停机，不能无限按下去。
    let (result, ended, sent) = play(None);
    let error = result.unwrap_err();
    assert_eq!(error.code, StopCode::ScriptError);
    assert!(error.message.contains("石板"), "{}", error.message);
    assert!((60_000..60_200).contains(&ended), "{ended}");
    assert_eq!(sent.last().unwrap().1, SwitchReport::NEUTRAL);
}

#[test]
fn spec40_missed_trigger_sends_nothing() {
    let h = Harness::new();
    let sleep = |duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
    };
    let ctx = h.context(&sleep);
    let error = park::run(
        &ctx,
        true,
        &mut || Ok(()),
        Some(Box::new(|| false)),
        &ctx.permit.cancel_token(),
    )
    .unwrap_err();
    assert_eq!(error.code, StopCode::MissedTrigger);
    assert!(
        h.transport
            .reports()
            .iter()
            .all(|report| *report == SwitchReport::NEUTRAL)
    );
}

#[test]
fn spec40_fades_and_flash_are_not_battle_loading() {
    let mut watch = Watch::new(0);
    // 渐白、加载、渐显：只到神秘空间，没有触发。
    for (at, value) in [(0, 60), (100, 214), (200, 255), (900, 210), (1_000, 100)] {
        assert!(!watch.see(value, at));
    }
    assert!(!watch.triggered());
    // 触发时的闪白立即停手，但还没加载完。
    assert!(!watch.see(255, 2_000));
    assert!(watch.triggered());
    assert!(!watch.see(100, 2_100));
    assert!(!watch.see(255, 3_000));
    assert!(watch.see(100, 6_000));
}

#[test]
fn spec40_one_dark_spot_is_not_white() {
    let mut mixed = (*frame(255, 0)).clone();
    assert_eq!(darkest(&mixed).unwrap(), 255);
    let mut bytes = (*mixed.bytes).clone();
    // 石台房间的窗户很亮，画面里仍有暗处。
    bytes[16 * 256 + 32 * 4..16 * 256 + 34 * 4].fill(40);
    mixed.bytes = Arc::new(bytes);
    assert_eq!(darkest(&mixed).unwrap(), 40);
}

#[test]
fn spec40_only_park_species_without_a_script() {
    let config = |species, script: Option<&str>| {
        let mut config = HuntConfig::default();
        config.target.species = species;
        config
            .scripts
            .insert("shiny".into(), script.map(str::to_owned));
        config
    };
    assert!(park::builtin(&config(249, None)));
    assert!(park::builtin(&config(249, Some(" "))));
    assert!(!park::builtin(&config(249, Some("玫瑰公园.txt"))));
    assert!(!park::builtin(&config(493, None)));
}

/// 放大中的画面：两侧黑边，附一个位置框。
fn zoomed_frame(at: u64) -> Arc<RawFrame> {
    let mut shown = (*frame(100, at)).clone();
    let mut bytes = (*shown.bytes).clone();
    for y in 0..32 {
        for x in 0..64 {
            let edge = (40..=52).contains(&x)
                && (18..=26).contains(&y)
                && (x == 40 || x == 52 || y == 18 || y == 26);
            let value = match () {
                () if !(4..60).contains(&x) => 0,
                () if edge => 255,
                () => 100,
            };
            bytes[y * 256 + x * 4..][..4].fill(value);
        }
    }
    shown.bytes = Arc::new(bytes);
    Arc::new(shown)
}

/// 从锁定目标跑完整段撞闪。`ignored` 为主机头几次没认出的双按 HOME，`zoomed` 为开始时是否放大。
/// 返回触发帧到来的时刻、各次按 HOME 的时刻、推上的时刻和放大是否已经退出。
fn locked_hit(zoomed: bool, ignored: usize, start_at: u64) -> (u64, Vec<u64>, u64, bool) {
    let h = Harness::new();
    // 按 HOME 的各个时刻、推上的时刻。
    let seen = Arc::new(Mutex::new((Vec::<u64>::new(), None::<u64>)));
    let (log, clock) = (seen.clone(), h.now.clone());
    let held = Mutex::new(false);
    h.transport.observe_reports(move |report| {
        let home = report.buttons == [SwitchButton::Home];
        let mut log = log.lock().unwrap();
        if home && !std::mem::replace(&mut *held.lock().unwrap(), home) {
            log.0.push(clock.now_ms());
        }
        *held.lock().unwrap() = home;
        if report.left_stick.y == 0 {
            log.1.get_or_insert(clock.now_ms());
        }
    });
    // 双按 HOME 开关放大，没放大时按就会打开。
    let is_zoomed = || {
        let pairs = seen.lock().unwrap().0.len() / 2;
        zoomed ^ (pairs.saturating_sub(ignored) % 2 == 1)
    };
    let publish = |at: u64| {
        let up = seen.lock().unwrap().1;
        let shown = if is_zoomed() {
            zoomed_frame(at)
        } else if up.is_some_and(|up| RECORDED.white(at.saturating_sub(up))) {
            frame(255, at)
        } else {
            frame(60, at)
        };
        h.hub.publish(shown).unwrap();
    };
    h.now.advance_by(std::time::Duration::from_millis(start_at));
    publish(200 + h.now.now_ms());
    let sleep = |duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
        publish(200 + h.now.now_ms());
    };
    let ctx = h.context(&sleep);
    let mut run = fixture_run(
        ctx.expected_video_gen,
        ctx.expected_controller_gen,
        LoopMode::Once,
    );
    run.config.target.species = 249;
    run.config.range = 40;
    run.prepared.scripts.clear();
    run.prepared.first_round.delay = 5;
    run.prepared.first_round.script_wait_frames = 0;
    let provider = Provider::default();
    let runner = HuntRunner::new(run, &provider);
    let key = RoundKey::new(ctx.permit.run_id(), 1);
    let anchor = AdvAnchor {
        state: SeedPair64(1, 2).into(),
        advances: 0,
        measured_at_sec: 0.0,
        mode: AdvanceMode::Tracking { npc: 0 },
    };
    let mut round = start_search(&runner, &ctx, &key);
    let mut position = Position {
        seed: SeedPair64(1, 2),
        anchor,
    };
    let request = round.request(
        position.seed,
        ScanRange {
            initial_adv: 35,
            extra_adv: 0,
            offset: 0,
        },
        Lead::None,
    );
    let row = generate_static(&request, &[], None).unwrap().remove(0);
    let selection = Selection {
        candidate: candidate_row(
            &row,
            1,
            "测试",
            Lead::None,
            CandidateSource::Normal,
            Some(true),
            true,
        ),
        trigger: 30,
    };
    let due = time_to_adv_sec(&anchor, selection.trigger).unwrap();
    let stop = ctx.permit.cancel_token();
    let hit = round.hit(&mut position, &selection, &mut || {}, &stop);
    assert!(hit.unwrap(), "错过了触发帧");
    let (homes, up) = seen.lock().unwrap().clone();
    let up = up.expect("没有推上");
    // 画面时刻比时钟快 200 毫秒。
    assert!(h.now.now_ms() + 200 >= up + RECORDED.battle());
    ((due * 1000.0).ceil() as u64, homes, up, !is_zoomed())
}

#[test]
fn spec40_leaves_zoom_while_waiting_and_starts_on_time() {
    // SPEC-40：等触发帧时先退出放大并确认，主机没认出双按就再按。推上的时刻与原脚本一致。
    for ignored in [0, 1] {
        let (due, homes, up, clear) = locked_hit(true, ignored, 0);
        assert!(clear);
        assert_eq!(homes.len(), 2 * (ignored + 1));
        assert!(*homes.last().unwrap() + 1_000 < due, "{homes:?} {due}");
        assert_eq!(up, due + 359);
    }
}

#[test]
fn spec40_never_opens_zoom_by_mistake() {
    // SPEC-40：本来就没有放大时不按 HOME，否则会把放大打开，之后的按键都到不了游戏。
    let (due, homes, up, clear) = locked_hit(false, 0, 0);
    assert!(clear && homes.is_empty(), "{homes:?}");
    assert_eq!(up, due + 359);
}

#[test]
fn spec40_leaves_zoom_at_the_trigger_when_time_is_short() {
    // SPEC-40：剩下的时间不够确认时，仍在触发帧双按 HOME，不能因此错过触发帧。
    let (due, ..) = locked_hit(true, 0, 0);
    let (late, homes, up, clear) = locked_hit(true, 0, due - 5_000);
    assert_eq!(late, due);
    assert!(clear);
    assert_eq!((homes[0], homes.len(), up), (due, 2, due + 359));
}

#[test]
fn spec41_a_round_reopens_without_a_seed_script() {
    // SPEC-41：没有测种脚本但能由程序重开时，首轮和后续轮次都走重开，而不是报缺脚本。
    let h = Harness::new();
    let sleep = |duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
    };
    let ctx = h.context(&sleep);
    for rod in [None, Some(HatDir::Right)] {
        let mut run = fixture_run(
            ctx.expected_video_gen,
            ctx.expected_controller_gen,
            LoopMode::Once,
        );
        run.config.start = StartPoint::Script;
        run.config.target.species = 384;
        run.prepared.first_round.species = 384;
        run.prepared.first_round.target.as_mut().unwrap().species = 384;
        run.prepared.scripts.clear();
        run.config.scripts.clear();
        run.prepared.park_rod = rod;
        assert_eq!(run.can_reopen(), rod.is_some());
        let frozen = HuntRunFrozen::new(&run.config, run.prepared);
        assert_eq!(frozen.is_ok(), rod.is_some(), "{:?}", frozen.err());
        let Ok(run) = frozen else { continue };
        // 没有接上文字识别时停在重开这一步，不会改去找脚本。
        let report = HuntRunner::new(run, &Provider::default())
            .run(&ctx)
            .unwrap();
        assert_eq!(report.code, StopCode::ScriptError);
        assert!(format!("{report:?}").contains("OCR"), "{report:?}");
    }
}

#[test]
fn spec42_reverse_runs_only_when_switched_on() {
    // SPEC-42：没有选脚本且没有开启时仍不反查；开启后须有能力区域，运行时走程序而不是报缺脚本。
    let h = Harness::new();
    let sleep = |duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
    };
    let ctx = h.context(&sleep);
    for (species, auto, script, builtin) in [
        (384, false, None, false),
        (384, true, None, true),
        (384, true, Some("反查.txt"), false),
        (493, true, None, false),
    ] {
        let mut run = fixture_run(
            ctx.expected_video_gen,
            ctx.expected_controller_gen,
            LoopMode::Once,
        );
        run.config.target.species = species;
        run.config.reverse_auto = auto;
        run.config
            .scripts
            .insert("reverse".into(), script.map(str::to_owned));
        assert_eq!(
            park::builtin_reverse(&run.config),
            builtin,
            "{species} {auto}"
        );
        if species != 384 || script.is_some() {
            continue;
        }
        run.prepared.first_round.species = 384;
        run.prepared.first_round.target.as_mut().unwrap().species = 384;
        run.prepared.ocr_regions.summary = None;
        let frozen = HuntRunFrozen::new(&run.config, run.prepared);
        assert_eq!(frozen.is_err(), builtin, "{:?}", frozen.err());
    }
}

#[test]
fn spec43_learns_the_real_speed_from_a_correction() {
    // SPEC-43：从起点帧推进 9000 估计帧，实际 8100 帧，另有 100 帧自然流逝。
    let at = |advances, ticks: f64| AdvAnchor {
        state: SeedPair64(1, 2).into(),
        advances,
        measured_at_sec: 50.0 + ticks * bdsp_rng::blink::TRACKING_PERIOD_SEC,
        mode: AdvanceMode::Tracking { npc: 0 },
    };
    let run = |frames| DexSpeed {
        scale: 1.0,
        pending: Some(Flipped {
            from: 1_000,
            started_sec: 50.0,
            frames,
        }),
    };
    let mut speed = run(9_000);
    assert!(speed.learn(&at(9_200, 100.0), 0).unwrap().abs_diff(8_100) <= 1);
    assert!((speed.scale - 0.9).abs() < 0.001, "{}", speed.scale);
    // 每段只核对一次。
    assert_eq!(speed.learn(&at(20_000, 200.0), 0), None);
    // 只翻了几页，或偏离到不可能的程度，都不采用。
    for (frames, advances) in [(180, 1_500), (9_000, 200_000), (9_000, 1_100)] {
        let mut speed = run(frames);
        speed.learn(&at(advances, 100.0), 0);
        assert_eq!(speed.scale, 1.0, "{frames} {advances}");
    }
}

#[test]
fn spec43_waits_in_place_when_a_page_is_too_much() {
    // SPEC-43：不足一页时原地等到等待上限以内，不碰手柄。
    let h = Harness::new();
    let sleep = |duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
    };
    let ctx = h.context(&sleep);
    let mut run = fixture_run(
        ctx.expected_video_gen,
        ctx.expected_controller_gen,
        LoopMode::Once,
    );
    run.config.max_wait = 100;
    run.prepared.advance_rod = Some(bdsp_actions::controller_port::HatDir::Right);
    let provider = Provider::default();
    let runner = HuntRunner::new(run, &provider);
    let key = RoundKey::new(ctx.permit.run_id(), 1);
    let mut round = start_search(&runner, &ctx, &key);
    let sent = h.transport.reports().len();
    let next = round.advance(1_000, 400, 900_000, false, false).unwrap();
    assert_eq!(next, AdvanceRecovery::Relocate { hint: 1_300 });
    assert_eq!(h.now.now_ms(), 300 * 1_018);
    assert_eq!(h.transport.reports().len(), sent);
}
