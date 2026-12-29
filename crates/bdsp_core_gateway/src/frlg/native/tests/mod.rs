mod routes;
mod timing;

use super::*;

// Issue #10 P6：真实网关接虚拟游戏，按键、归中、日志、截图和结果逐条、逐毫秒与基线一致。
// 基线来自流程迁入 frlg_automation 之前的实现，不能用现有流程重新生成。
#[test]
fn flow_matches_the_recorded_baseline() {
    use crate::frlg::sim::game;
    for case in game::cases() {
        let dir = tempfile::tempdir().unwrap();
        let (name, mode) = (case.name, case.mode);
        let world = play(dir.path(), case);
        let text = world
            .trace
            .iter()
            .map(|(ms, text)| format!("{ms} {text}\n"))
            .collect::<String>();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../frlg_automation/tests/fixtures/native_baseline/{}.txt",
            name
        ));
        assert_eq!(fs::read_to_string(&file).unwrap(), text, "{}", name);
        // 每轮结果要落在该轮自己的目录，内容与记录一致。连续校准从第 2 轮起分目录。
        let results = world
            .trace
            .iter()
            .filter_map(|(_, text)| text.strip_prefix("结果 "));
        for (index, row) in results.enumerate() {
            let (name, value) = row.split_once(' ').unwrap();
            let folder = match index {
                1.. if mode == "连续校准" => format!("rounds/{}", index + 1),
                _ => String::new(),
            };
            let saved = fs::read(dir.path().join(folder).join(name)).unwrap();
            let saved: Value = serde_json::from_slice(&saved).unwrap();
            assert_eq!(saved, serde_json::from_str::<Value>(value).unwrap());
        }
    }
}

// SPEC-FRLG：连续三轮无解要留存三轮的读数。中间夹着任意多次没咬钩的作废，也不能把它们挤掉，
// 作废的轮次本身不建目录、不写结果。
#[test]
fn voided_rounds_never_push_out_the_recorded_ones() {
    use crate::frlg::sim::game::{self, Bite};
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::cases()
        .into_iter()
        .find(|case| case.name == "three_misses")
        .unwrap();
    let route = frlg_automation::flow::ROUTES
        .iter()
        .find(|route| route.target.place() == ("SuperRod", Some("Cerulean Cave 1F")))
        .unwrap();
    // 等级和能力都合法、但各层窗口里都没有的一只，流程因此反查无解。
    let area = frlg_rng::data::encounter("Cerulean Cave 1F", "SuperRod", "fr_nx2").unwrap();
    let slot = area.slots.iter().max_by_key(|slot| slot.max_level).unwrap();
    let base = frlg_rng::data::personal(slot.species, Some("fr_nx2")).stats;
    let mon = &mut case.setup.encounters[0];
    (mon.species, mon.level, mon.nature, mon.gender) = (slot.species, slot.max_level, 0, 0);
    mon.stats = std::array::from_fn(|i| {
        frlg_rng::stats::stat_value(i, base[i], 31, 0, slot.max_level, Some(0))
    });
    let mut summary = crate::frlg::sample_summary();
    summary.game = "fr_nx2".into();
    summary.category = "SuperRod".into();
    summary.species_id = slot.species;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let void = [Bite::Nothing(6000), Bite::Never];
    case.setup.bites = vec![Bite::Hooked(6000)];
    for _ in 0..3 {
        case.setup.bites.extend(void.repeat(4));
        case.setup.bites.push(Bite::Hooked(6000));
    }
    let plan = Plan::for_route(route, &summary).unwrap();
    // 认不出咬钩时会一直作废，到这一刻强行停止，用例才会失败而不是卡住。
    let world = play_plan(dir.path(), case, plan, Interrupt::Stop(20_000_000));
    let (_, end) = world.trace.last().unwrap();
    assert!(end.contains("连续三轮反查无解"), "{end}");
    let voids = world
        .trace
        .iter()
        .filter(|(_, text)| text.contains("轮作废，"));
    assert_eq!(voids.count(), 24);
    for (round, folder) in [(1, ""), (2, "rounds/2"), (3, "rounds/3")] {
        let saved = fs::read(dir.path().join(folder).join("result.json")).unwrap();
        let saved: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(
            (&saved["round"], &saved["consecutiveMisses"]),
            (&json!(round), &json!(round))
        );
        // 每次重来都重新记录按键，导出的一轮只有最后一次抛竿，不含前面作废的 8 次。
        let keys = dir.path().join(folder).join(format!("keys-{round}.json"));
        let keys: Value = serde_json::from_slice(&fs::read(keys).unwrap()).unwrap();
        let count = |key: &str| {
            let rows = keys["keys"].as_array().unwrap().iter();
            rows.filter(|row| row["key"] == key && row["pressed"] == true)
                .count()
        };
        assert_eq!(count("Y"), 1, "{round}");
        assert_eq!(keys["result"]["round"], round);
        assert!(keys["timing"].is_object());
        // 导出的脚本据此写明从哪个画面开始。
        assert_eq!(keys["retried"], true);
    }
    assert_eq!(fs::read_dir(dir.path().join("rounds")).unwrap().count(), 2);
}

// SPEC-FRLG：选了声音来源时，流程的监听要真正接到录音设备。录音正常时出场键等到认出名字后 2.2 秒。
// 没有录音功能时每轮立即得到没听清，结论写进日志和结果，出场键仍在原来的时刻按，时差才能照常兜底。
#[test]
fn a_chosen_recorder_is_really_listened_to() {
    use crate::frlg::sim::game;
    let play_from = |sound: Option<Sound>, stop| {
        let mut case = game::cases().remove(0);
        case.setup.scent_ms = 9400;
        let mut summary = crate::frlg::sample_summary();
        summary.game = "fr_nx2".into();
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let plan = Plan::new(&summary, &Default::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let world = play_heard(dir.path(), case, plan, Interrupt::Stop(stop), sound);
        // 中途停止的没有结果。
        let saved = fs::read(dir.path().join("result.json")).unwrap_or(b"{}".into());
        let saved: Value = serde_json::from_slice(&saved).unwrap();
        let named = world
            .trace
            .iter()
            .position(|(_, text)| text.contains("精灵和名称一致"));
        let pressed = |row: &&(u64, String)| row.1 == "按下 A";
        let (before, after) = world.trace.split_at(named.unwrap());
        let trigger = before.iter().rfind(pressed).unwrap().0;
        let sent = after.iter().find(pressed);
        let notes = world.trace.iter();
        let notes = notes.filter(|(_, text)| text.contains("声音判闪，没听清：此系统不支持录音"));
        let ended = (sent.unwrap().0, notes.count(), saved["sound"].clone());
        (trigger, ended)
    };
    let play = |sound, stop| play_from(sound, stop).1;
    let (plain, silent, nothing) = play(None, 20_000_000);
    assert_eq!((silent, nothing), (0, Value::Null));
    let (sent, notes, sound) = play(Some(Sound::open(None, "mic")), 20_000_000);
    assert_eq!(notes, 1);
    assert_eq!(sound["result"], "unclear");
    assert_eq!(sound["reason"], "此系统不支持录音");
    assert_eq!(sent, plain);
    // 录音正常但一直没有结论，停在投球之前，由停止结束。
    let sound = Sound::undecided(Arc::new(crate::frlg::sound::NoDevice));
    let (sent, ..) = play(Some(sound), plain + 60_000);
    assert!((1500..1650).contains(&(sent - plain)), "{plain} {sent}");
    // 从触发键录到原定的出场时刻：一直静音的在原来的时刻按键，有声音的照常推迟。
    let (trigger, _) = play_from(None, 20_000_000);
    for (level, late) in [(0.0, false), (0.02, true)] {
        let buffer = Arc::new(audio_hub::AudioBuffer::new());
        for at in (trigger - 500..plain).step_by(20) {
            let block = audio_hub::RawAudioPacket {
                timestamp_ns: at * 1_000_000,
                sample_rate: 48_000,
                channels: 2,
                silent: false,
                discontinuity: false,
                timestamp_error: false,
                samples: vec![level; 1920],
            };
            buffer.publish(1, block, (at + 20) * 1_000_000).unwrap();
        }
        let device = Arc::new(crate::frlg::sound::NoDevice);
        let sound = Sound::frozen(device, buffer, plain * 1_000_000);
        let (sent, ..) = play(Some(sound), plain + 60_000);
        let shift = if late { 1500..1650 } else { 0..1 };
        assert!(shift.contains(&(sent - plain)), "{level} {plain} {sent}");
    }
}

// SPEC-FRLG / SPEC-16：判出闪光后等声音分数时玩家停止或视频断开，任务仍按遇闪正常结束，
// 通知才会写明出闪。
#[test]
fn an_interruption_while_scoring_never_hides_the_shiny() {
    use crate::frlg::sim::game;
    let find = || {
        let mut cases = game::cases().into_iter();
        cases.find(|case| case.name == "shiny_sprite").unwrap()
    };
    let play = |interrupt, sound| {
        let case = find();
        let mut summary = crate::frlg::sample_summary();
        summary.game = "fr_nx2".into();
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let plan = Plan::new(&summary, &Default::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        play_heard(dir.path(), case, plan, interrupt, sound)
    };
    let plain = play(Interrupt::Stop(20_000_000), None);
    let rows = |world: &game::World| {
        let rows = world.trace.iter().map(|(_, text)| text.clone());
        rows.collect::<Vec<_>>()
    };
    assert_eq!(rows(&plain).last().unwrap(), "正常结束");
    let at = plain.now + 1000;
    for interrupt in [Interrupt::Stop(at), Interrupt::Lose(at)] {
        // 录音设备一直没有结论，只能由停止或断流结束等待。
        let sound = Sound::undecided(Arc::new(crate::frlg::sound::NoDevice));
        let ended = play(interrupt, Some(sound));
        assert!(ended.now >= at);
        assert_eq!(rows(&ended), rows(&plain));
    }
}

// 各类目标判出闪光的虚拟场景，都是连续校准并开录像。
fn shiny_scene(name: &str) -> (crate::frlg::sim::game::Case, Plan) {
    use crate::frlg::sim::game::{self, Encounter, Ending, Safari, Scene, Talk};
    let ending = if ["领取", "定点能力页"].contains(&name) {
        Ending::SummaryShiny
    } else {
        Ending::SpriteShiny
    };
    let mut summary = crate::frlg::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.location = String::new();
    let mut case = match name {
        "领取" => {
            (summary.category, summary.species_id) = ("Gift".into(), 133);
            let mut case = game::cases().remove(0);
            let eevee = Encounter {
                species: 133,
                level: 25,
                ..case.setup.encounters[0]
            };
            case.setup.summary_cursor = 0;
            case.setup.encounters = vec![eevee];
            case.setup.talk = Some(Talk {
                keys: vec!["A".into(), "B".into()],
                trigger: 0,
                last: eevee,
                refused: false,
            });
            case
        }
        "定点精灵图" | "定点能力页" => {
            (summary.category, summary.species_id) = ("Stationary".into(), 97);
            game::hypno_case()
        }
        "孵蛋" => {
            (summary.category, summary.species_id) = ("Gift".into(), 175);
            game::egg_case()
        }
        "狩猎地带" => {
            summary.method = "All Wild Methods".into();
            (summary.category, summary.species_id) = ("Grass".into(), 32);
            summary.location = "Safari Zone Center".into();
            let mut case = game::cases().remove(0);
            case.setup.encounters[0].species = 32;
            case.setup.spot = 7;
            case.setup.safari = Some(Safari {
                goal: (-2, -3),
                fates: vec![(0, Scene::Caught)],
                ..Safari::default()
            });
            case
        }
        _ => unreachable!("{name}"),
    };
    (case.mode, case.record, case.debug) = ("连续校准", true, false);
    case.setup.encounters[0].ending = ending;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let mut routes = frlg_automation::flow::ROUTES.iter();
    let route = routes
        .find(|route| {
            route.game == "fr_nx2"
                && if name == "狩猎地带" {
                    route.target.place() == ("Grass", Some("Safari Zone Center"))
                } else {
                    route.target.species(route.game) == [summary.species_id]
                }
        })
        .unwrap();
    (case, Plan::for_route(route, &summary).unwrap())
}

// SPEC-FRLG：经过真实网关，判出闪光后在按住截图键期间停止、取消、断开伊机控或断流，任务都按遇闪正常结束。
// 本轮记录写明遇闪，截图键照常归中，之后不再按键，游戏也不重开。
#[test]
fn an_interrupted_capture_still_ends_as_shiny() {
    use crate::frlg::sim::game;
    for name in ["领取", "定点精灵图", "定点能力页", "孵蛋", "狩猎地带"] {
        let play = |interrupt| {
            let (case, plan) = shiny_scene(name);
            let dir = tempfile::tempdir().unwrap();
            let world = play_plan(dir.path(), case, plan, interrupt);
            let keys = fs::read(dir.path().join("keys-1.json")).unwrap();
            let keys: Value = serde_json::from_slice(&keys).unwrap();
            (world, keys)
        };
        let shiny = |world: &game::World| {
            let mut rows = world.trace.iter();
            rows.position(|(_, text)| text.contains("检测到闪光，保留现场"))
        };
        // 结论丢失时会一直重开，到这一刻强行停止，用例才会失败而不是卡住。
        let (whole, record) = play(Interrupt::Stop(20_000_000));
        let found = shiny(&whole).unwrap_or_else(|| panic!("{name} {:?}", whole.trace.last()));
        let (from, line) = whole.trace[found].clone();
        let line = line.strip_prefix("日志 ").unwrap();
        assert_eq!(record["ended"], line, "{name}");
        assert_eq!(whole.trace.last().unwrap().1, "正常结束", "{name}");
        let holds = name != "领取";
        for at in [from + 1, from + 20, from + 800, from + 1450] {
            for interrupt in [
                Interrupt::Stop(at),
                Interrupt::Cancel(at),
                Interrupt::Unplug(at),
                Interrupt::Lose(at),
            ] {
                let context = format!("{name} {interrupt:?} 在结论后 {} ms", at - from);
                let (world, record) = play(interrupt);
                assert_eq!(world.trace.last().unwrap().1, "正常结束", "{context}");
                assert_eq!(record["ended"], line, "{context}");
                assert_eq!(world.trace[..=found], whole.trace[..=found], "{context}");
                let after = world.trace[found..].iter().map(|(_, text)| text.as_str());
                let after: Vec<_> = after
                    .filter(|text| text.starts_with("按下") || *text == "归中")
                    .collect();
                let expected: &[&str] = if holds {
                    &["按下 CAPTURE", "归中"]
                } else {
                    &[]
                };
                assert_eq!(after, expected, "{context}");
                let notes = world.trace.iter();
                let notes = notes.filter(|(_, text)| text.contains("自动录像没有完成"));
                assert_eq!(notes.count(), usize::from(holds), "{context}");
                assert!(world.now < at + 100 || !holds, "{context}");
            }
        }
    }
}
