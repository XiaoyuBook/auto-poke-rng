//! Issue #44：波克比。领蛋、核对 Seed、骑车孵化对照 0.0.3 数据，个体从启动表正推。
//!
//! 站位和骑车路线没有实机记录，正式入口拿不到方案，这里直接给出路线。
use super::{
    Random, case,
    grass::{use_version, wild, wild_routes},
    results,
    roaming::{
        Edge, GAMES, after_trigger, approach_matches, born, count, edges, free, game_of, plan_of,
        play, reference, relative, route_in, stops_cleanly, when,
    },
};
use crate::game::{Case, Egg, Encounter, Ending, Trip, UNREADABLE, World, egg_case};
use frlg_automation::{
    builtin_images::find_label,
    flow::{Key, Kind, Need, PartySlot, ROUTES, Route, Tv},
    grass::Plan,
    scan::seed_rows,
};
use serde_json::json;

pub(super) const TOGEPI: u16 = 175;
pub(super) const MARKER: &str = "日志 领取前推帧";
const PLACE: &str = "Five Island Water Labyrinth";
/// 203 个来回。
const RIDES: u32 = 203 * 2;

/// 该版本水之迷宫的冲浪，核对用的野生从它的遭遇表生成。
fn water(game: &str) -> (&'static Route, &'static str) {
    let mut rows = wild_routes("Surfing").into_iter();
    rows.find(|(route, place)| route.game == game && *place == PLACE)
        .unwrap()
}

/// 核对用的野生：离目标 `row` 行，触发后约 2000 帧。
fn witness(case: &Case, row: i32, frames: u32) -> Encounter {
    let game = game_of(case);
    let rows = seed_rows(game, case.seed_mode).unwrap();
    let target = u16::from_str_radix(case.seed, 16).unwrap();
    let at = rows.iter().position(|seed| seed.value == target).unwrap();
    let seed = rows[at.strict_add_signed(row as isize)].value;
    wild(water(game), seed, case.advances as u32 + frames, 1).encounter()
}

/// Seed 偏差依次为 `rows` 的几轮，最后一轮之后波克比孵出来。
fn scene(tv: bool, rows: &[i32], frames: u32) -> Case {
    scene_in("fr_nx2", tv, rows, frames)
}

pub(super) fn scene_in(game: &str, tv: bool, rows: &[i32], frames: u32) -> Case {
    let mut case = case(if tv { "single_tv" } else { "single" });
    use_version(&mut case, game);
    case.debug = false;
    let wilds = rows.iter().map(|&row| witness(&case, row, frames));
    case.setup.encounters = wilds.collect();
    case.setup.candies = 60;
    case.setup.tv_ms = 300;
    case.setup.trip = Some(Trip::Egg(Egg {
        surf: 1,
        hatch: born(&case, TOGEPI, 5, 0, 6),
        laps: RIDES,
    }));
    case
}

fn egg(case: &mut Case) -> &mut Egg {
    match &mut case.setup.trip {
        Some(Trip::Egg(egg)) => egg,
        _ => unreachable!(),
    }
}

/// 核对用的野生以 `witness` 结束、孵出的波克比以 `hatched` 结束的一轮。
pub(super) fn ending_in(witness: Ending, hatched: Ending) -> Case {
    let mut scene = scene(false, &[0], direct(false));
    scene.setup.encounters[0].ending = witness;
    egg(&mut scene).hatch.ending = hatched;
    scene
}

/// 不用喂糖就能定出 Seed 的一帧，对照按键时用。
fn direct(tv: bool) -> u32 {
    direct_in("fr_nx2", tv)
}

pub(super) fn direct_in(game: &str, tv: bool) -> u32 {
    let mut case = case(if tv { "single_tv" } else { "single" });
    use_version(&mut case, game);
    let plan = Plan::for_route(route_in(game, TOGEPI), &plan_of(&case, TOGEPI)).unwrap();
    (2000..2400)
        .find(|&frames| {
            let mon = witness(&case, 0, frames);
            let read = frlg_automation::grass::Capture {
                species: mon.species,
                nature: mon.nature,
                gender: mon.gender,
                level: mon.level,
                stats: mon.stats,
            };
            let hits = plan
                .search_witness(&frlg_witness(), read, || Ok(()))
                .unwrap();
            let seeds: Vec<_> = hits.iter().map(|hit| hit.position.row).collect();
            !seeds.is_empty() && seeds.iter().all(|row| *row == seeds[0])
        })
        .expect("没有合适的野生")
}

fn frlg_witness() -> frlg_automation::flow::Target {
    frlg_automation::flow::Target::Wild {
        location: PLACE,
        category: "Surfing",
        encounter: frlg_rng::pokemon::EncounterType::Surfing,
        method: 199,
    }
}

// 附录 A.3、A.8：数据逐项相符，要用的图片都已内置。#104：站位和路线没有实机记录，标为未经实机验证。
#[test]
fn togepi_is_listed_as_unverified() {
    // 两个版本、两种主机。
    assert_eq!(ROUTES.iter().filter(|row| row.kind == Kind::Egg).count(), 4);
    for game in ["fr_nx2", "lg_nx2"] {
        let route = route_in(game, TOGEPI);
        assert_eq!(route.kind, Kind::Egg);
        assert_eq!(route.target.place(), ("Gift", None));
        assert!(route.target.allows(game, TOGEPI, 5));
        assert_eq!((route.game, route.offset), (game, 157));
        assert_eq!(route.tv, Tv::Registered { offset: -5558 });
        assert_eq!((route.trigger, route.party), (Key::A, PartySlot::Fifth));
        for need in [Need::SweetScentLead, Need::MasterBallFirst] {
            assert!(route.needs.contains(&need));
        }
        for label in route.labels() {
            assert!(find_label(label).is_some(), "{label}");
        }
        // 核对用的野生取自这个版本的遭遇表。
        let own = frlg_rng::data::encounter_species(PLACE, "Surfing", game);
        assert_eq!(route.battle_species(), own);
        let mut case = case("single");
        use_version(&mut case, game);
        assert_eq!((route.blocked, route.unverified), (None, true));
        let plan = Plan::new(&plan_of(&case, TOGEPI), &Default::default()).unwrap();
        assert!(std::ptr::eq(plan.route(), route));
    }
}

fn formal(tv: bool) -> Vec<Edge> {
    let suffix = if tv { "tv" } else { "no_tv" };
    let skip = reference(&format!("togepi.fr.round0.{suffix}")).len();
    reference(&format!("togepi.fr.formal.{suffix}")).split_off(skip)
}

// 设备不耗时的情况下与脚本对照：触发前、触发到核对用的野生出场、投球、抓获到打开概览页，
// 以及退出能力页、骑车到打开孵出个体的概览页，各段内部逐毫秒相同。
#[test]
fn togepi_matches_the_script_reference() {
    for (game, tv) in GAMES
        .into_iter()
        .flat_map(|game| [(game, false), (game, true)])
    {
        let name = format!("{game} 电视 {tv}");
        let scene = scene_in(game, tv, &[0], direct_in(game, tv));
        let (result, device) = play(scene, TOGEPI, free);
        assert_eq!(result, Ok(()), "{name}");
        let fed = device
            .world
            .trace
            .iter()
            .position(|(_, row)| row.contains("喂第"));
        let agreed = device
            .world
            .trace
            .iter()
            .position(|(_, row)| row.contains("开始孵蛋"));
        assert!(
            agreed.is_some() && fed.is_none_or(|fed| Some(fed) > agreed),
            "{name}"
        );
        approach_matches(&device.world, "togepi", MARKER, tv);
        let rows = after_trigger(&device.world, MARKER);
        let formal = formal(tv);
        // 投球 7 键、22 次 B、打开概览页 6 键。
        let ball = formal.len() - 2 * (7 + 22 + 6);
        assert_eq!(formal[ball].1, "按下 RIGHT");
        for (from, to) in [(0, ball), (ball, ball + 14), (ball + 14, formal.len())] {
            assert_eq!(
                relative(&rows[from..to]),
                relative(&formal[from..to]),
                "{name} 第 {from} 条起"
            );
        }
        let late = (rows[ball].0 - rows[0].0) - (formal[ball].0 - formal[0].0);
        assert!((100..160).contains(&late), "{name} 多等 {late} ms");

        // 翻到能力页的 RIGHT 之后就是退出和骑车。
        let rows = &rows[formal.len() + 2..];
        let suffix = if tv { "tv" } else { "no_tv" };
        let mut cycle = reference(&format!("togepi_cycle.fr.subflow.{suffix}"));
        // 脚本单独录这一段时光标在首行，实际刚看过野生的能力，光标已在 POKéMON，少按一次 DOWN。
        let menu = cycle.iter().rposition(|row| row.1 == "按下 X").unwrap();
        let extra = if tv {
            cycle.iter().position(|row| row.1 == "按下 X").unwrap() + 2
        } else {
            menu + 2
        };
        assert_eq!(cycle[extra].1, "按下 DOWN", "{name}");
        cycle.drain(extra..extra + 2);
        cycle[extra..].iter_mut().for_each(|row| row.0 -= 550);
        let (rows, after) = rows.split_at(cycle.len());
        assert_eq!(after[0].1, "按下 RIGHT", "{name}");
        assert_eq!(relative(rows), relative(&cycle), "{name} 骑车");
        let rides = rows.iter().filter(|row| row.1 == "摇杆 255").count();
        assert_eq!(rides, 203, "{name}");
        assert_eq!(count(&device.world, "不在通常的"), 0, "{name}");
    }
}

fn restarts(world: &World) -> usize {
    count(world, "日志 原生第") - 1
}

// 附录 C.6：Seed 对了才孵，随后反查出真实的波克比。喂糖时野生在末位、波克比在第 5 格，选错就读不出来。
#[test]
fn a_right_seed_is_hatched_and_the_true_individual_is_found() {
    let mut random = Random(175);
    let mut fed = 0;
    // 两个版本各 12 次。
    for round in 0..24 {
        let game = GAMES[round / 12];
        let tv = round % 4 == 3;
        let frames = 1500 + random.below(2500) as u32;
        let mut scene = scene_in(game, tv, &[0], frames);
        egg(&mut scene).surf = 1 + random.below(20) as u32;
        let (result, device) = play(scene, TOGEPI, |_| {});
        // 反查出多只时可能碰巧含闪光或个体值相同，都按现有规则停下。
        if count(&device.world, "开始孵蛋") == 0 {
            assert!(count(&device.world, "候选") > 0, "{frames} {result:?}");
            continue;
        }
        assert_eq!(result, Ok(()), "{frames}");
        fed += count(&device.world, "喂第");
        let value = results(&device.world).pop().unwrap();
        assert_eq!(value["species"], 175);
        let hits = value["candidates"].as_array().unwrap();
        let found = |hit: &serde_json::Value| hit["rowDelta"] == 0 && hit["frameDelta"] == 6;
        assert!(hits.iter().any(found), "{frames} {value}");
    }
    assert!(fed > 0, "没有一次走到喂糖");
}

// Seed 不对：不孵蛋，写下核对结果，只修正 Seed。连续校准和复测的第一轮重开，单轮就此结束。
#[test]
fn a_wrong_seed_is_corrected_without_hatching() {
    for (mode, again) in [("单轮", false), ("复测一次", true), ("连续校准", true)] {
        for row in [-3, 2, 9] {
            // 第一轮偏 `row` 行，第二轮对准。
            let mut scene = scene(false, &[row, 0], direct(false));
            scene.mode = mode;
            let (result, device) = play(scene, TOGEPI, |device| {
                device.world.stop_at = Some(2_500_000);
            });
            let values = results(&device.world);
            let first = &values[0];
            assert_eq!(first["seedCheck"], true, "{mode} {row}");
            // #104：只核对了 Seed 的一轮也看得出跑的是未经实机验证的路线。
            assert_eq!(first["unverified"], true, "{mode} {row}");
            let hits = first["candidates"].as_array().unwrap();
            assert!(!hits.is_empty() && hits.iter().all(|hit| hit["rowDelta"] == row));
            // 推帧不变，封面等待按表里的行距改变，方向与偏差相反。首次最多四行。
            for field in ["tv", "f2", "menu"] {
                assert_eq!(first["estimate"][field], first["executed"][field]);
            }
            let wait = |name: &str| first[name]["seedMs"].as_i64().unwrap();
            assert_eq!(
                (wait("executed") - wait("estimate")).signum(),
                i64::from(row.signum())
            );
            if again {
                assert!(restarts(&device.world) >= 2, "{mode} {row}");
                assert!(count(&device.world, "开始孵蛋") >= 1, "{mode} {row}");
                let shown = when(&device.world, "这颗蛋不是目标");
                let rides = |row: &&(u64, String)| row.0 < shown && row.1 == "按下 Y";
                assert_eq!(edges(&device.world).iter().filter(rides).count(), 0);
            } else {
                assert_eq!(result, Ok(()));
                assert_eq!(restarts(&device.world), 1, "{row}");
                assert_eq!(count(&device.world, "开始孵蛋"), 0);
                assert_eq!(edges(&device.world).last().unwrap().1, "松开 RIGHT");
            }
        }
    }
}

// 附录 C.6 / SPEC-FRLG：读数对不上任何候选、没抓到、上不了水都停机，写明原因，不孵蛋也不重开。
#[test]
fn an_unconfirmed_seed_stops_the_run() {
    let frames = direct(false);
    let check = |edit: &dyn Fn(&mut Case), reason: &str, stored: usize| {
        let mut scene = scene(false, &[0], frames);
        scene.mode = "连续校准";
        edit(&mut scene);
        let (result, device) = play(scene, TOGEPI, |_| {});
        let error = result.unwrap_err();
        assert!(error.contains(reason), "{reason}：{error}");
        assert_eq!(results(&device.world).len(), stored, "{reason}");
        assert_eq!(count(&device.world, "开始孵蛋"), 0, "{reason}");
        assert_eq!(restarts(&device.world), 1, "{reason}");
    };
    check(
        &|case| case.setup.encounters = vec![witness(case, 0, 9000)],
        "反查无解",
        1,
    );
    check(
        &|case| case.setup.encounters[0].ending = Ending::Broke,
        "未捕获",
        0,
    );
    check(&|case| egg(case).surf = 21, "未确认已在水面上", 0);
}

// 附录 C.6：糖不够、仍指向多个 Seed 就停机。判为闪光的任一处都保留现场，之后没有按键。
#[test]
fn candies_and_shinies_during_the_seed_check() {
    // 找一只要喂糖的野生。
    let (frames, needed) = (1500..1700)
        .find_map(|frames| {
            let (_, device) = play(scene(false, &[0], frames), TOGEPI, |device| {
                device.world.stop_at = Some(700_000);
            });
            let fed = count(&device.world, "喂第");
            (fed > 0 && count(&device.world, "开始孵蛋") == 1).then_some((frames, fed))
        })
        .expect("没有需要喂糖的野生");
    assert!(needed <= 20);
    let mut dry = scene(false, &[0], frames);
    dry.setup.candies = needed - 1;
    let (result, device) = play(dry, TOGEPI, |_| {});
    let error = result.unwrap_err();
    assert!(error.contains("仍不能确定本轮的 Seed"), "{error}");
    assert_eq!(results(&device.world).len(), 1);

    let mut slow = scene(false, &[0], frames);
    slow.setup.encounters[0].ending = Ending::SummaryShiny;
    let (result, device) = play(slow, TOGEPI, |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(edges(&device.world).last().unwrap().1, "松开 A");
    assert!(results(&device.world).is_empty());

    // 喂糖后才看清野生的出闪标志：之后停止也按遇闪结束，核对的结果照常写下，不孵蛋也不再按键。
    let mut fed = scene(false, &[0], frames);
    fed.record = true;
    let mon = &mut fed.setup.encounters[0];
    let mut grown = mon.grown.to_vec();
    grown[0].shiny = true;
    mon.grown = Vec::leak(grown);
    use crate::device::Fault;
    let mut stop = None;
    for fault in [
        None,
        None,
        Some(Fault::Cancelled),
        Some(Fault::Unplugged),
        Some(Fault::VideoLost),
    ] {
        let interrupted = stop.is_some();
        let case = Case {
            setup: fed.setup.clone(),
            ..fed
        };
        let (result, device) = play(case, TOGEPI, |device| {
            if let Some(fault) = fault {
                device.fault = Some((stop.unwrap(), fault));
            } else {
                device.world.stop_at = stop.or(device.world.stop_at);
            }
        });
        assert_eq!(result, Ok(()), "{interrupted}");
        assert_eq!(count(&device.world, "在能力页检测到闪光"), 1);
        assert_eq!(
            count(&device.world, "自动录像没有完成"),
            usize::from(interrupted)
        );
        assert_eq!(results(&device.world).len(), 1, "{interrupted}");
        assert_eq!(edges(&device.world).last().unwrap().1, "松开 CAPTURE");
        assert_eq!(count(&device.world, "开始孵蛋"), 0);
        assert_eq!(count(&device.world, "复算候选含闪光"), 0);
        assert_eq!(count(&device.world, "之后的步骤没有完成"), 0);
        stop = Some(when(&device.world, "按下 CAPTURE") + 700);
    }

    let mut sprite = scene(false, &[0], frames);
    sprite.setup.encounters[0].ending = Ending::SpriteShiny;
    let (result, device) = play(sprite, TOGEPI, |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(count(&device.world, "检测到闪光，保留现场"), 1);

    let mut hatched = scene(false, &[0], direct(false));
    hatched.mode = "连续校准";
    egg(&mut hatched).hatch.ending = Ending::SummaryShiny;
    let (result, device) = play(hatched, TOGEPI, |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(edges(&device.world).last().unwrap().1, "松开 A");
    assert_eq!(count(&device.world, "在能力页检测到闪光"), 1);
    assert!(results(&device.world).is_empty());
}

// SPEC-FRLG：核对用的候选按表里 ID 算可能是闪光时保留现场，Seed 对不对都不孵蛋、不喂糖、不重开。
#[test]
fn a_possibly_shiny_witness_keeps_the_scene() {
    for row in [0, 3] {
        let mut scene = scene(false, &[row, 0], direct(false));
        scene.mode = "连续校准";
        let rows = seed_rows("fr_nx2", scene.seed_mode).unwrap();
        let target = u16::from_str_radix(scene.seed, 16).unwrap();
        let at = rows.iter().position(|seed| seed.value == target).unwrap() + row as usize;
        let frame = scene.advances as u32 + direct(false);
        let pid = wild(water("fr_nx2"), rows[at].value, frame, 1).pid;
        // 让真实的那只恰好算成闪光。
        scene.tsv = (pid >> 16) as u16 ^ pid as u16;
        let (result, device) = play(scene, TOGEPI, |_| {});
        assert_eq!(result, Ok(()), "{row}");
        assert_eq!(count(&device.world, "复算候选含闪光，保留现场"), 1);
        for text in ["开始孵蛋", "喂第", "原生第 2 轮"] {
            assert_eq!(count(&device.world, text), 0, "{row} {text}");
        }
        let value = &results(&device.world)[0];
        assert_eq!(
            (&value["seedCheck"], &value["estimate"]),
            (&json!(true), &json!(null))
        );
    }
}

// 识图慢时也要认得出已经上水：一帧花 300 ms 仍凑得齐两张不同的新帧。
#[test]
fn slow_recognition_still_confirms_the_water() {
    for read_ms in [60, 150, 300] {
        let (_, device) = play(scene(false, &[0], direct(false)), TOGEPI, |device| {
            device.world.read_ms = read_ms;
            device.world.stop_at = Some(1_000_000);
        });
        assert!(
            count(&device.world, "正在核对野生精灵与名称") > 0,
            "{read_ms}"
        );
    }
}

// 蛋没有孵出来时读不到能力页，停机而不是把别的队员当成波克比。
#[test]
fn an_unhatched_egg_stops_the_run() {
    let mut short = scene(false, &[0], direct(false));
    egg(&mut short).laps = RIDES + 1;
    let (result, device) = play(short, TOGEPI, |_| {});
    assert!(result.is_err());
    assert_eq!(count(&device.world, "原生反查"), 0);
    assert!(results(&device.world).is_empty());
}

// 复核读数写进结果，字段可直接看出是核对用的野生。
#[test]
fn the_seed_check_records_what_it_read() {
    let mut scene = scene(false, &[4], direct(false));
    scene.mode = "单轮";
    let read = scene.setup.encounters[0];
    let (_, device) = play(scene, TOGEPI, |_| {});
    let value = &results(&device.world)[0];
    assert_eq!(value["species"], json!(read.species));
    assert_eq!(value["stats"], json!(read.stats));
    assert_eq!(value["round"], 1);
}

// 网关测试共用的野生和波克比与这里生成的是同一只。
#[test]
fn the_shared_case_uses_the_generated_individuals() {
    let shared = egg_case();
    let made = scene(false, &[0], direct(false));
    let fields = |mon: Encounter| (mon.species, mon.nature, mon.gender, mon.level, mon.stats);
    assert_eq!(
        fields(shared.setup.encounters[0]),
        fields(made.setup.encounters[0])
    );
    let hatch = |mut case: Case| fields(egg(&mut case).hatch);
    assert_eq!(hatch(shared), hatch(made));
}

// SPEC-LOCK / #44：上水、核对和骑车期间任意时刻停止都归中，之后不再按键或推摇杆。
#[test]
fn stopping_anywhere_while_raising_the_egg_releases_everything() {
    let build = || scene(false, &[0], direct(false));
    let (result, whole) = play(build(), TOGEPI, |_| {});
    assert_eq!(result, Ok(()));
    let end = whole.world.now;
    let from = when(&whole.world, MARKER);
    let rows = after_trigger(&whole.world, MARKER);
    let sticks: Vec<_> = rows
        .iter()
        .filter(|row| row.1.starts_with("摇杆"))
        .collect();
    let mut random = Random(1750);
    for round in 0..60 {
        let stop = if round % 2 == 0 {
            from + random.below(end - from)
        } else {
            sticks[random.below(sticks.len() as u64) as usize].0 + random.below(2)
        };
        stops_cleanly(build(), TOGEPI, stop, end);
    }
}

// #86：核对出 Seed 不对的一轮有自己的修正，不算没有唯一个体，不计数也不清零。
// 孵出后分不清的三轮中间夹着它，仍在第三次停机。
#[test]
fn a_wrong_seed_is_not_an_inconclusive_round() {
    let mut scene = scene(false, &[0, 3, 0, 0, 0], direct(false));
    scene.mode = "连续校准";
    // 5 级的能力值很粗，不喂糖一定反查出多只。
    scene.setup.candies = 0;
    // 计数失灵时到这一刻强行停止，用例才会失败而不是卡住。每轮约 17 分钟。
    let (result, device) = play(scene, TOGEPI, |device| {
        device.world.stop_at = Some(8_000_000);
    });
    let error = result.unwrap_err();
    let lack = ["分不清是哪一只"; 3].join("、");
    assert!(error.contains(&format!("依次为{lack}")), "{error}");
    let values = results(&device.world);
    let counts: Vec<_> = values
        .iter()
        .map(|value| value["consecutiveMisses"].as_u64())
        .collect();
    assert_eq!(counts, [Some(1), None, Some(2), Some(3)]);
    assert_eq!(values[1]["seedCheck"], true);
    // 分不清的轮次沿用原时序，只有核对 Seed 的一轮改变它。
    assert_eq!(values[1]["executed"], values[0]["executed"]);
    assert_ne!(values[1]["estimate"], values[1]["executed"]);
    assert_eq!(values[2]["executed"], values[1]["estimate"]);
    assert_eq!(values[3]["executed"], values[2]["executed"]);
}

// #86：核对用的野生或孵出的波克比能力没读出来时都停机，不写结果，不重开。
// 波克比没有战斗画面能正面认出普通，读不到能力就无法排除闪光。
#[test]
fn unread_stats_always_stop_an_egg_run() {
    for hatched in [false, true] {
        unread_stats_stop(hatched);
    }
}

fn unread_stats_stop(hatched: bool) {
    let mut scene = scene(false, &[0], direct(false));
    scene.mode = "连续校准";
    if hatched {
        egg(&mut scene).hatch.stats = UNREADABLE;
    } else {
        scene.setup.encounters[0].stats = UNREADABLE;
    }
    let (result, device) = play(scene, TOGEPI, |device| {
        device.world.stop_at = Some(4_000_000);
    });
    assert_eq!(result, Err("六项能力未能完整识别，请检查能力页".into()));
    assert_eq!(count(&device.world, "开始孵蛋"), usize::from(hatched));
    assert!(results(&device.world).is_empty());
    assert_eq!(restarts(&device.world), 1);
    assert_eq!(edges(&device.world).last().unwrap().1, "松开 RIGHT");
}
