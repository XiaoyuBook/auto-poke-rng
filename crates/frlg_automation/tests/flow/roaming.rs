//! Issue #44：游走三兽。走路、补喷雾和逃跑续寻对照 0.0.3 数据，个体按方法 1 从启动表正推。
//!
//! 这些路线缺识图图片，正式入口拿不到方案，这里用 [`Plan::for_route`] 直接给出路线。
//! 流程可能一直重来，所有场景都经过 [`play`]，带默认停止时刻：回归时是失败，不会卡住。
use super::{
    Random, case, device, fixture,
    grass::{GAMES, use_version},
    results,
};
use crate::device::{STOPPED, Virtual, run_job};
use crate::game::{Beast, Case, Encounter, Ending, Grown, Scene, Trip, World};
use frlg_automation::{
    builtin_images::find_label,
    flow::{Job, Key, Kind, Need, PartySlot, ROUTES, Route, Target, Tv},
    grass::{Capture, Plan},
    project::{PlanSummary, RunOptions},
    scan::seed_rows,
};
use frlg_rng::{data, lcrng, planner, pokemon, stats::stat_value};
use serde_json::{Value, json};

const BEASTS: [u16; 3] = [243, 244, 245];
/// 从落地到走进草丛第一段结束的步数：进场 18 步，喷完再走 4 步和第一段 6 步。
const FIRST_LEG: u32 = 18 + 4 + 6;
/// 没有单独指定停止时刻时，到这一刻强行停止（虚拟毫秒）。
const LIMIT_MS: u64 = 20_000_000;

/// 手柄的一次变化。摇杆记作「摇杆 坐标」。归中展开成仍按着的键逐一松开。
pub(super) type Edge = (u64, String);

/// 取出全部手柄变化，并核对结束时没有键按着、摇杆已回中。
pub(super) fn edges(world: &World) -> Vec<Edge> {
    let (mut rows, mut held, mut tilted) = (Vec::new(), Vec::<String>::new(), false);
    for (at, text) in &world.trace {
        let mut push = |text: String| rows.push((*at, text));
        if let Some(key) = text.strip_prefix("按下 ") {
            assert!(
                !held.iter().any(|held| held == key),
                "{at} ms 重复按下 {key}"
            );
            held.push(key.into());
            push(format!("按下 {key}"));
        } else if let Some(key) = text.strip_prefix("松开 ") {
            let index = held.iter().position(|held| held == key);
            held.remove(index.unwrap_or_else(|| panic!("{at} ms 松开没按着的 {key}")));
            push(format!("松开 {key}"));
        } else if let Some(y) = text.strip_prefix("摇杆 ") {
            tilted = y != "128";
            push(text.clone());
        } else if text == "归中" {
            held.drain(..).for_each(|key| push(format!("松开 {key}")));
            if std::mem::take(&mut tilted) {
                push("摇杆 128".into());
            }
        }
    }
    assert!(
        held.is_empty() && !tilted,
        "结束时没有归中：{held:?} {tilted}"
    );
    rows
}

/// 对照数据的手柄变化。
pub(super) fn reference(name: &str) -> Vec<Edge> {
    let value: Value = serde_json::from_str(&fixture(&format!("flow/{name}.json"))).unwrap();
    let rows = value["events"].as_array().unwrap().iter().map(|event| {
        let at = event["at_ms"].as_u64().unwrap();
        let text = if event["kind"] == "stick" {
            assert_eq!((&event["side"], &event["x"]), (&"left".into(), &128.into()));
            format!("摇杆 {}", event["y"])
        } else {
            let verb = if event["pressed"] == true {
                "按下"
            } else {
                "松开"
            };
            format!("{verb} {}", event["key"].as_str().unwrap())
        };
        (at, text)
    });
    rows.collect()
}

/// 换成相对第一条的时刻。
pub(super) fn relative(rows: &[Edge]) -> Vec<Edge> {
    let start = rows[0].0;
    rows.iter()
        .map(|(at, text)| (at - start, text.clone()))
        .collect()
}

pub(super) fn count(world: &World, text: &str) -> usize {
    let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
    rows.count()
}

pub(super) fn when(world: &World, text: &str) -> u64 {
    let mut rows = world.trace.iter().filter(|(_, row)| row.contains(text));
    rows.next().unwrap_or_else(|| panic!("没有「{text}」")).0
}

/// 场景属于哪个版本。叶绿的场景由 [`use_version`] 换过 Seed。
pub(super) fn game_of(case: &Case) -> &'static str {
    if ["12BB", "997D"].contains(&case.seed) {
        "lg_nx2"
    } else {
        "fr_nx2"
    }
}

pub(super) fn route_in(game: &str, species: u16) -> &'static Route {
    let mut found = ROUTES.iter().filter(|route| {
        route.game == game
            && matches!(route.target, Target::Static { species: id, .. } if id == species)
    });
    let route = found.next().expect("路线表里没有该目标");
    assert!(found.next().is_none());
    route
}

pub(super) fn plan_of(case: &Case, species: u16) -> PlanSummary {
    let game = game_of(case);
    let (category, _) = route_in(game, species).target.place();
    PlanSummary {
        game: game.into(),
        method: "Static 1".into(),
        category: category.into(),
        location: String::new(),
        species_id: species,
        ..device::summary(case)
    }
}

/// 方法 1 在目标后 `row` 行、`frames` 帧处生成的个体。游走三兽只保留第一个个体值字的低八位。
pub(super) fn born(case: &Case, species: u16, level: u8, row: usize, frames: u32) -> Encounter {
    let rows = seed_rows(game_of(case), case.seed_mode).unwrap();
    let target = u16::from_str_radix(case.seed, 16).unwrap();
    let at = rows.iter().position(|seed| seed.value == target).unwrap() + row;
    let mut state = lcrng::jump(u32::from(rows[at].value), case.advances as u32 + frames);
    let mut next = || u32::from(lcrng::next_u16(&mut state));
    let pid = next() | next() << 16;
    let (mut a, mut b) = (next(), next());
    if BEASTS.contains(&species) {
        (a, b) = (a & 255, 0);
    }
    let ivs = [a, a >> 5, a >> 10, b >> 5, b >> 10, b].map(|word| (word & 31) as u8);
    let base = data::personal(species, Some(game_of(case)));
    let nature = (pid % 25) as u8;
    let stats = |level: u8| {
        std::array::from_fn(|i| stat_value(i, base.stats[i], ivs[i], 0, level, Some(nature.into())))
    };
    let grown = (level + 1..=100).map(|level| Grown {
        level,
        stats: stats(level),
        learn: None,
        evolves: false,
        other: None,
        shiny: false,
    });
    Encounter {
        species,
        nature,
        gender: pokemon::gender(pid, base.gender_ratio),
        level,
        stats: stats(level),
        ending: Ending::Caught,
        grown: Vec::leak(grown.collect()),
    }
}

/// 一只游走目标的场景。个体比目标晚 3 行、多 12 帧，依次按 `endings` 结束各次遭遇。
fn scene(species: u16, tv: bool, endings: &[Ending]) -> Case {
    scene_in("fr_nx2", species, tv, endings)
}

fn scene_in(game: &str, species: u16, tv: bool, endings: &[Ending]) -> Case {
    let mut case = case(if tv { "single_tv" } else { "single" });
    use_version(&mut case, game);
    case.debug = false;
    let mon = born(&case, species, 50, 3, 12);
    let each = endings.iter().map(|&ending| Encounter { ending, ..mon });
    case.setup.encounters = each.collect();
    case.setup.candies = 50;
    case.setup.summary_cursor = 2;
    case.setup.tv_ms = 300;
    case.setup.trip = Some(Trip::Beast(Beast {
        meets: vec![FIRST_LEG - 1],
        appear_ms: 20,
        unread: false,
        repel_turn: None,
        edge: Scene::Zone,
    }));
    case
}

fn beast(case: &mut Case) -> &mut Beast {
    match &mut case.setup.trip {
        Some(Trip::Beast(beast)) => beast,
        _ => unreachable!(),
    }
}

/// 跑完一个场景，带默认停止时刻。
pub(super) fn play(
    case: Case,
    species: u16,
    edit: impl FnOnce(&mut Virtual),
) -> (Result<(), String>, Virtual) {
    let like = Case {
        mode: case.mode,
        tsv: case.tsv,
        record: case.record,
        debug: case.debug,
        ..super::case("single")
    };
    let job = Job {
        plan: Plan::for_route(route_in(game_of(&case), species), &plan_of(&case, species)).unwrap(),
        ..device::job(&like)
    };
    run_job(case, &job, |device| {
        device.world.stop_at = Some(LIMIT_MS);
        edit(device);
    })
}

/// 设备不耗时，与脚本对照用。
pub(super) fn free(device: &mut Virtual) {
    device.world.write_ms = 0;
    device.world.read_ms = 0;
}

/// 从正式轮的触发键（含）开始的手柄变化。
pub(super) fn after_trigger(world: &World, marker: &str) -> Vec<Edge> {
    let from = when(world, marker);
    edges(world)
        .into_iter()
        .filter(|row| row.0 >= from)
        .collect()
}

/// 第 0 轮停在触发键之前，之后按 HOME。两轮触发前的走法都与对照数据逐毫秒相同。
pub(super) fn approach_matches(world: &World, name: &str, marker: &str, tv: bool) {
    let suffix = if tv { "tv" } else { "no_tv" };
    let expected = reference(&format!("{name}.fr.round0.{suffix}"));
    let rows = edges(world);
    let measured = when(world, "日志 实测 F1");
    let trigger = when(world, marker);
    let result = &results(world)[0];
    let ticks = result["executed"]["tv"].as_u64().unwrap() * 100 / 6;
    for (at, tv_wait) in [(measured, 0), (trigger, ticks)] {
        let end = rows.iter().position(|row| row.0 >= at).unwrap();
        let mut found = relative(&rows[end - expected.len()..end]);
        // 看电视的等待各自扣掉，开关电视的 Y 是第一键。
        if tv {
            found.iter_mut().skip(2).for_each(|row| row.0 -= tv_wait);
        }
        assert_eq!(found, relative(&expected), "{name} {suffix}");
    }
}

fn both() -> impl Iterator<Item = (&'static str, u16)> {
    GAMES
        .into_iter()
        .flat_map(|game| BEASTS.map(|species| (game, species)))
}

// 附录 A.7：三只在两个版本里都在表里，数据逐项相符，规划器认得它们。
#[test]
fn the_table_has_the_three_beasts() {
    let listed = ROUTES.iter().filter(|route| route.kind == Kind::Roaming);
    assert_eq!(listed.count(), 6);
    for (game, species) in both() {
        let route = route_in(game, species);
        let name = data::species_name(species);
        assert!(planner::static_targets(game, "Roaming").contains(&name.as_str()));
        assert_eq!(route.target.place(), ("Roaming", None));
        assert!(route.target.allows(game, species, 50));
        assert_eq!((route.game, route.offset), (game, 166));
        assert_eq!(route.tv, Tv::Registered { offset: -5558 });
        assert_eq!((route.trigger, route.party), (Key::A, PartySlot::Last));
        for need in [Need::FreePartySlot, Need::MasterBallFirst] {
            assert!(route.needs.contains(&need));
        }
    }
}

// R.5：缺图的路线说明原因并拒绝，改设置也不能放行。缺的正好是喷雾用完的提示，补图后要改这里。
#[test]
fn beasts_are_refused_until_the_repel_image_exists() {
    for (game, species) in both() {
        let route = route_in(game, species);
        let mut case = case("single");
        use_version(&mut case, game);
        let missing: Vec<_> = route
            .labels()
            .iter()
            .filter(|label| find_label(label).is_none())
            .collect();
        assert_eq!(missing, [&"喷雾用完"]);
        for gift in [false, true] {
            let options = RunOptions {
                mystery_gift_enabled: gift,
                ..Default::default()
            };
            let found = Plan::new(&plan_of(&case, species), &options).err();
            assert_eq!(found.as_deref(), route.blocked);
            let lost = "缺少喷雾用完提示的识图图片，走路路线待实机确认";
            let reason = match game {
                "fr_nx2" => lost.to_owned(),
                _ => format!("缺少叶绿的 HOME 标题和标题画面图片，{lost}"),
            };
            assert_eq!(found, Some(reason));
        }
    }
}

// 对照数据只录了火红，叶绿的按键相同。
// 设备不耗时的情况下与脚本对照：触发前的对话、触发后出门飞行、喷雾、走进草丛遇到、出场，逐毫秒相同；
// 投球和抓获之后各段内部逐毫秒相同，段与段之间等画面。
#[test]
fn every_beast_matches_the_script_reference() {
    for (game, species, tv) in both().flat_map(|(game, id)| [(game, id, false), (game, id, true)]) {
        let name = format!("{game} {species} 电视 {tv}");
        let (result, device) = play(
            scene_in(game, species, tv, &[Ending::Caught]),
            species,
            free,
        );
        assert_eq!(result, Ok(()), "{name}");
        let marker = "日志 定点推帧";
        approach_matches(&device.world, "roaming_beasts", marker, tv);
        let rows = after_trigger(&device.world, marker);
        let suffix = if tv { "tv" } else { "no_tv" };
        let formal = reference(&format!("roaming_beasts.fr.formal.{suffix}"));
        let skip = reference(&format!("roaming_beasts.fr.round0.{suffix}")).len();
        let formal = &formal[skip..];
        // 投球 7 键、抓获后的 22 次 B 和打开概览页。之后的翻页和喂糖脚本没有录。
        let ball = formal.len() - 2 * (7 + 22 + 7);
        let caught = ball + 14;
        assert_eq!(formal[ball].1, "按下 RIGHT");
        assert_eq!(rows[formal.len()].1, "按下 RIGHT", "{name}");
        for (part, from, to) in [
            ("触发到出场", 0, ball),
            ("投球", ball, caught),
            ("抓获之后", caught, formal.len()),
        ] {
            assert_eq!(
                relative(&rows[from..to]),
                relative(&formal[from..to]),
                "{name} {part}"
            );
        }
        // 出场后多出来的只有确认抓捕菜单的时间。
        let late = (rows[ball].0 - rows[0].0) - (formal[ball].0 - formal[0].0);
        assert!((100..160).contains(&late), "{name} 多等 {late} ms");
        assert_eq!(count(&device.world, "不在通常的"), 0, "{name}");
    }
}

// 喷雾用完：走满一瓶才补，补法和下一瓶的走法与脚本逐毫秒相同。
#[test]
fn an_empty_repel_is_replaced_and_the_search_goes_on() {
    let mut scene = scene(243, false, &[Ending::Caught]);
    // 第一瓶扣掉走进草丛的 4 步。每瓶另有 4 次进出门，共 8 步不计。第二瓶走完后，第三瓶的第一段遇到。
    beast(&mut scene).meets = vec![18 + 258 + 258 + 6 - 1];
    let (result, device) = play(scene, 243, free);
    assert_eq!(result, Ok(()));
    assert_eq!(device.world.game.sprayed(), 3);
    assert_eq!(count(&device.world, "喷雾用完，补一瓶"), 2);
    let rows = edges(&device.world);
    let refills: Vec<_> = device
        .world
        .trace
        .iter()
        .filter(|(_, text)| text.contains("喷雾用完，补一瓶"))
        .map(|(at, _)| rows.iter().position(|row| row.0 >= *at).unwrap())
        .collect();
    let script = reference("roaming_step_search_repel.fr.subflow.no_tv");
    let used = script.iter().position(|row| row.1 == "松开 B").unwrap() + 1;
    let refill = 2 * 17;
    let expected = &script[used..used + refill];
    let alone = reference("roaming_repel_step.fr.subflow.no_tv");
    assert_eq!(relative(expected), relative(&alone));
    for at in &refills {
        assert_eq!(relative(&rows[*at..at + refill]), relative(expected));
    }
    // 第一瓶已走掉 4 步，最后上下各剩 7 格，都要先转身。
    let last = &rows[refills[0] - 6..refills[0]];
    let held = |at: usize| (last[at + 1].0 - last[at].0, last[at].1.as_str());
    assert_eq!((held(1), held(3)), ((1013, "按下 DOWN"), (1013, "按下 UP")));
    // 对照数据从头开始走，第一段不用转身。接在上一瓶后面时要先掉头，多按 133 ms。
    let mut walked = relative(&script[..used]);
    walked.iter_mut().skip(2).for_each(|row| row.0 += 133);
    assert_eq!(relative(&rows[refills[0] + refill..refills[1]]), walked);
    // 补完接着走，遇到后照常出场。
    let next = refills[1] + refill;
    let after = &script[used + refill..used + refill + 6];
    assert_eq!(relative(&rows[next..next + 6]), relative(after));
    // 补喷雾的最后一键到再次跑动之间没有多余的等待。
    let gap = |rows: &[Edge], at: usize| rows[at].0 - rows[at - 1].0;
    assert_eq!(gap(&rows, next), gap(&script, used + refill));
}

// 目标逃跑：关掉提示，改成看画面来回走，喷雾用完就地补，再次遇到后抓获。次序和固定等待与脚本相同。
#[test]
fn a_fleeing_beast_is_searched_again() {
    let mut scene = scene(243, false, &[Ending::Fled, Ending::Caught]);
    let field = beast(&mut scene);
    field.meets = vec![FIRST_LEG - 1, 3];
    field.repel_turn = Some(3);
    let (result, device) = play(scene, 243, free);
    assert_eq!(result, Ok(()));
    assert_eq!(count(&device.world, "对方逃跑，继续寻找"), 1);
    let rows = edges(&device.world);
    let script = reference("roaming_flee_and_repel.fr.subflow.no_tv");
    // 脚本从遇到对方算起，第一键是出场的 B，前面是松开 B 之后的 500 和 1050。
    let met = when(&device.world, "正在核对野生精灵与名称");
    let first = rows.iter().position(|row| row.0 >= met).unwrap();
    assert_eq!(rows[first].0 - met, script[0].0);
    let rows = &rows[first..];
    let mut looked = Vec::new();
    for index in 1..script.len() {
        assert_eq!(rows[index].1, script[index].1, "第 {index} 条");
        let gap = rows[index].0 - rows[index - 1].0;
        let expected = script[index].0 - script[index - 1].0;
        if gap != expected {
            looked.push((script[index].1.as_str(), expected, gap));
        }
    }
    // 只有等画面的地方不同：确认逃跑和抓捕菜单、走到头、投球结果。脚本停下补喷雾之前还多等一次轮询（16 ms）。
    let walking = |key: &str| ["松开 UP", "松开 DOWN"].contains(&key);
    for (key, expected, gap) in looked {
        match (key, expected) {
            (key, 0 | 16 | 50) if walking(key) => {
                assert!((400..1250).contains(&gap), "{key} {gap}")
            }
            ("按下 B", 66) => assert_eq!(gap, 50),
            ("按下 B", 5500) | ("按下 RIGHT", 5000) => {
                assert!((100..160).contains(&(gap - expected)), "{key} {gap}");
            }
            ("按下 B", 100) => {}
            other => panic!("{other:?} 实际 {gap}"),
        }
    }
    // 换区和森林两种画面都算走到头。
    for edge in [Scene::Zone, Scene::Forest] {
        let mut scene = self::scene(244, false, &[Ending::Fled, Ending::Fled, Ending::Caught]);
        beast(&mut scene).meets = vec![FIRST_LEG - 1, 4, 5];
        beast(&mut scene).edge = edge;
        let (result, device) = play(scene, 244, |_| {});
        assert_eq!(result, Ok(()), "{edge:?}");
        assert_eq!(count(&device.world, "对方逃跑，继续寻找"), 2);
    }
}

// 遇到时机不论早晚都能接上：每一段都可能遇到，战斗文字也可能晚几秒才出现。遇到之后不再走路。
#[test]
fn a_battle_met_at_any_step_is_noticed() {
    let mut random = Random(44);
    for round in 0..60 {
        let mut scene = scene(245, round % 7 == 0, &[Ending::Caught]);
        let steps = random.below(700) as u32;
        beast(&mut scene).meets = vec![steps];
        beast(&mut scene).appear_ms = 20 + random.below(4000);
        let context = format!("{steps} 步 {:?}", scene.setup.trip);
        let (result, device) = play(scene, 245, |_| {});
        assert_eq!(result, Ok(()), "{context}");
        let value = &results(&device.world)[0];
        let hits = value["candidates"].as_array().unwrap();
        assert!(
            hits.iter()
                .any(|hit| hit["rowDelta"] == 3 && hit["frameDelta"] == 12),
            "{value}"
        );
        assert_eq!(value["encounterNameMs"], Value::Null);
    }
}

// 遇到别的宝可梦：普通的停在出场之前，不投球、不反查、不重开；闪光的照常判出并停机。
#[test]
fn another_species_is_never_caught() {
    for mode in ["单轮", "复测一次", "连续校准"] {
        for ending in [Ending::Caught, Ending::SpriteShiny] {
            let mut scene = scene(243, false, &[ending]);
            scene.mode = mode;
            scene.setup.encounters[0].species = 16;
            let (result, device) = play(scene, 243, |_| {});
            let last = edges(&device.world).pop().unwrap();
            assert_eq!(last.1, "松开 B", "停在松开 B 之后");
            if ending == Ending::SpriteShiny {
                assert_eq!(result, Ok(()));
                assert_eq!(count(&device.world, "检测到闪光，保留现场"), 1);
            } else {
                let error = result.unwrap_err();
                assert!(error.contains("不是游走目标"), "{error}");
            }
            assert!(results(&device.world).is_empty());
        }
    }
}

// 四处判闪与倒下、没抓住：再次遇到时同样有效，判出后没有按键。
#[test]
fn every_stop_after_an_encounter_keeps_the_scene() {
    for fled in [false, true] {
        for (ending, last) in [
            (Ending::SpriteShiny, None),
            (Ending::LateShiny, Some("松开 B")),
            (Ending::SummaryShiny, Some("松开 A")),
            (Ending::Fainted, Some("松开 B")),
            (Ending::Broke, Some("松开 A")),
        ] {
            let endings = [vec![Ending::Fled; usize::from(fled)], vec![ending]].concat();
            let mut scene = scene(244, false, &endings);
            scene.mode = "连续校准";
            beast(&mut scene).meets = vec![FIRST_LEG - 1, 2];
            let (result, device) = play(scene, 244, |_| {});
            let shiny = !matches!(ending, Ending::Fainted | Ending::Broke);
            assert_eq!(result.is_ok(), shiny, "{ending:?} {fled}");
            let rows = edges(&device.world);
            if let Some(last) = last {
                assert_eq!(rows.last().unwrap().1, last, "{ending:?} {fled}");
            }
            assert!(results(&device.world).is_empty(), "{ending:?} {fled}");
        }
    }
}

// 认不到喷雾用完：不补喷雾。连续校准沿用同一组时序重来，单轮和复测一次报告原因并结束。
#[test]
fn an_unread_repel_prompt_voids_the_round() {
    for mode in ["单轮", "复测一次", "连续校准"] {
        let mut scene = scene(243, false, &[Ending::Caught]);
        scene.mode = mode;
        beast(&mut scene).meets = vec![u32::MAX];
        beast(&mut scene).unread = true;
        let stop = 1_500_000;
        let (result, device) = play(scene, 243, |device| device.world.stop_at = Some(stop));
        let error = result.unwrap_err();
        assert_eq!(count(&device.world, "喷雾用完，补一瓶"), 0, "{mode}");
        assert!(results(&device.world).is_empty(), "{mode}");
        let voids = count(&device.world, "第 1 轮作废");
        if mode == "连续校准" {
            assert_eq!(error, STOPPED);
            assert!(voids >= 3, "{voids}");
            // 每次都按同一组时序重来，轮次编号不变。
            assert_eq!(count(&device.world, "原生第 2 轮"), 0);
            let waits: Vec<_> = device
                .world
                .trace
                .iter()
                .filter(|(_, text)| text.contains("定点推帧"))
                .map(|(_, text)| text.split('，').next().unwrap())
                .collect();
            assert!(waits.windows(2).all(|pair| pair[0] == pair[1]), "{waits:?}");
        } else {
            assert_eq!(voids, 0);
            assert_eq!(error, "喷雾步数走完，没有认到喷雾用完的提示，本轮作废");
            // 按 X 看到主菜单，确认还在地图上才作废。
            assert_eq!(edges(&device.world).last().unwrap().1, "松开 X");
        }
    }
}

// 最后一段刚遇到、战斗文字还没出现时，不能当作认不到喷雾而重开，否则会丢掉没判过闪的目标。
#[test]
fn a_battle_starting_at_the_end_of_a_bottle_is_never_voided() {
    for appear_ms in [20, 400, 900, 1500, 3000, 4500, 6500] {
        let mut scene = scene(243, false, &[Ending::SpriteShiny]);
        scene.mode = "连续校准";
        beast(&mut scene).meets = vec![18 + 258 - 1];
        beast(&mut scene).appear_ms = appear_ms;
        let (result, device) = play(scene, 243, |_| {});
        assert_eq!(result, Ok(()), "{appear_ms}");
        assert_eq!(count(&device.world, "作废"), 0, "{appear_ms}");
        assert_eq!(count(&device.world, "检测到闪光"), 1, "{appear_ms}");
    }
}

// SPEC-FRLG：重开前须排除闪光。战斗文字认不出，或晚到等待结束之后才出现时，看不到主菜单就不能证明
// 还在地图上，必须停机保留现场，不能按 HOME 把没判过闪的目标关掉。
#[test]
fn an_unseen_battle_is_never_closed() {
    let check = |context: String, meets: u32, appear_ms: u64, unread: bool| {
        let mut scene = scene(243, false, &[Ending::SpriteShiny]);
        scene.mode = "连续校准";
        beast(&mut scene).meets = vec![meets];
        beast(&mut scene).appear_ms = appear_ms;
        let (result, device) = play(scene, 243, |device| {
            if unread {
                device.relabel = Some(("野生出现", "引梦游戏厅"));
            }
        });
        let error = result.unwrap_err();
        assert!(error.contains("没有确认仍在地图上"), "{context}：{error}");
        let from = when(&device.world, "日志 定点推帧");
        let keys = edges(&device.world);
        let closed = keys.iter().any(|row| row.0 > from && row.1 == "按下 HOME");
        assert!(!closed, "{context}");
        assert_eq!(count(&device.world, "作废"), 0, "{context}");
    };
    for steps in [30, 100, 200, 18 + 258 - 1] {
        check(format!("第 {steps} 步，认不出"), steps, 20, true);
    }
    for appear_ms in [7000, 8000, 9000, 20_000] {
        check(
            format!("{appear_ms} ms 后出现"),
            18 + 258 - 1,
            appear_ms,
            false,
        );
    }
}

/// 首次反查的候选里，与这一只个体值完全相同的有几只，含它自己。
fn twins(scene: &Case, mon: &Encounter) -> usize {
    let plan = Plan::for_route(
        route_in(game_of(scene), mon.species),
        &plan_of(scene, mon.species),
    )
    .unwrap();
    let read = Capture {
        species: mon.species,
        nature: mon.nature,
        gender: mon.gender,
        level: mon.level,
        stats: mon.stats,
    };
    let hits = plan.search(read, || Ok(())).unwrap();
    // 100 级时六项能力都相同，说明个体值相同。
    let base = data::personal(mon.species, Some("fr_nx2")).stats;
    let last = mon.grown.last().unwrap();
    let same = hits.iter().filter(|hit| {
        (0..6).all(|i| {
            stat_value(i, base[i], hit.ivs[i], 0, 100, Some(mon.nature.into())) == last.stats[i]
        })
    });
    same.count()
}

// SPEC-FRLG：游走三兽只有 HP 和攻击两项个体值有效，窗口里常有个体值完全相同的几只，喂糖也分不开。
// #26 第 4 条：这样的轮次不参与校准，不能挑一只来修正。沿用原时序接着下一轮，连续三轮停机。
#[test]
fn beasts_with_the_same_ivs_stop_as_ambiguous() {
    let mut scene = scene(243, false, &[Ending::Caught]);
    scene.mode = "连续校准";
    let mon = (0..100)
        .map(|frames| born(&scene, 243, 50, 3, frames))
        .find(|mon| twins(&scene, mon) > 1)
        .unwrap();
    scene.setup.encounters = vec![mon];
    // 计数失灵时到这一刻强行停止，用例才会失败而不是卡住。
    let (result, device) = play(scene, 243, |device| {
        device.world.stop_at = Some(6_000_000);
    });
    let error = result.unwrap_err();
    assert!(error.contains("连续三轮没有反查出唯一个体"), "{error}");
    assert_eq!(count(&device.world, "原生第 4 轮"), 0);
    let values = results(&device.world);
    assert_eq!(values.len(), 3);
    for value in &values {
        assert!(value["candidates"].as_array().unwrap().len() > 1);
        assert_eq!(value["executed"], values[0]["executed"]);
        assert_eq!(
            (&value["appliedRows"], &value["appliedFrames"]),
            (&json!(0), &json!(0))
        );
    }
    assert!(values[2]["estimate"].is_null());
}

// 连续校准：第一轮普通个体读完照常修正，下一轮从头再走一遍。逃跑次数不影响轮次。
#[test]
fn continuous_rounds_correct_and_search_again() {
    let mut scene = scene(
        245,
        false,
        &[Ending::Fled, Ending::Caught, Ending::SpriteShiny],
    );
    scene.mode = "连续校准";
    beast(&mut scene).meets = vec![FIRST_LEG - 1, 2, FIRST_LEG + 90];
    let mon = (0..100)
        .map(|frames| born(&scene, 245, 50, 3, frames))
        .find(|mon| twins(&scene, mon) == 1)
        .unwrap();
    for (one, ending) in
        scene
            .setup
            .encounters
            .iter_mut()
            .zip([Ending::Fled, Ending::Caught, Ending::SpriteShiny])
    {
        *one = Encounter { ending, ..mon };
    }
    let (result, device) = play(scene, 245, |_| {});
    assert_eq!(result, Ok(()));
    let values = results(&device.world);
    assert_eq!(values.len(), 1);
    assert_eq!(
        (&values[0]["round"], &values[0]["species"]),
        (&1.into(), &245.into())
    );
    assert_ne!(values[0]["estimate"], values[0]["executed"]);
    assert_eq!(count(&device.world, "原生第 2 轮"), 1);
}

/// SPEC-LOCK：在给定时刻停止，之后不再按键或推摇杆，全部松开，也不继续原来的步骤。
pub(super) fn stops_cleanly(case: Case, species: u16, stop: u64, end: u64) {
    let (result, device) = play(case, species, |device| device.world.stop_at = Some(stop));
    // edges 已核对结束时全部归中。
    for (at, text) in edges(&device.world) {
        let release = text.starts_with("松开") || text == "摇杆 128";
        assert!(release || at < stop, "在 {stop} ms 停止后仍有「{text}」");
    }
    if stop < end {
        assert_eq!(result, Err(STOPPED.into()), "停在 {stop} ms");
        assert!(device.world.now <= stop + 10, "停在 {stop} ms");
    }
}

// SPEC-LOCK / #44：走路、来回找和补喷雾期间任意时刻停止都归中，之后不再按键。
#[test]
fn stopping_anywhere_on_the_way_releases_everything() {
    let build = || {
        let mut scene = scene(243, false, &[Ending::Fled, Ending::Caught]);
        // 走完一瓶补一次，遇到后逃跑，看画面走时再补一次。
        beast(&mut scene).meets = vec![18 + 258 + 40, 4];
        beast(&mut scene).repel_turn = Some(3);
        scene
    };
    let (result, whole) = play(build(), 243, |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(whole.world.game.sprayed(), 3);
    let end = whole.world.now;
    let from = when(&whole.world, "日志 定点推帧");
    let mut random = Random(4400);
    for _ in 0..80 {
        stops_cleanly(build(), 243, from + random.below(end - from), end);
    }
    // 每次按下和松开的前后 1 ms 是交接边界，抽查其中一部分。
    let rows = after_trigger(&whole.world, "日志 定点推帧");
    for _ in 0..80 {
        let (at, _) = rows[random.below(rows.len() as u64) as usize];
        for stop in [at, at + 1] {
            stops_cleanly(build(), 243, stop, end);
        }
    }
}

// SPEC-LOCK：同时按着 B 和方向键时归中失败，要按设备故障上报，停止不能盖过它。
#[test]
fn a_failed_release_while_walking_is_reported() {
    let (_, whole) = play(scene(243, false, &[Ending::Caught]), 243, |_| {});
    let fly = when(&whole.world, "前往草丛");
    let rows = edges(&whole.world);
    let walk = rows
        .windows(2)
        .find(|pair| pair[0].0 > fly && pair[0].1 == "按下 B" && pair[1].1 == "按下 DOWN")
        .unwrap()[1]
        .0;
    let (result, device) = play(scene(243, false, &[Ending::Caught]), 243, |device| {
        device.world.stop_at = Some(walk + 100);
        device.stuck_from = Some(walk);
    });
    let error = result.unwrap_err();
    assert!(error.contains("归中失败"), "{error}");
    assert!(device.world.now <= walk + 110);
}

// 触发键对准目标时刻：识图和调试截图再慢，触发前各键和触发时刻都不变（AUT.1）。
#[test]
fn slow_recognition_never_delays_the_trigger() {
    let trigger = |read_ms: u64| {
        let mut scene = scene(243, false, &[Ending::Caught]);
        scene.debug = true;
        let (result, device) = play(scene, 243, |device| {
            device.world.read_ms = read_ms;
        });
        assert_eq!(result, Ok(()), "{read_ms}");
        let marked = when(&device.world, "日志 定点推帧");
        let value = &results(&device.world)[0];
        let wait = value["executed"]["f2"].as_u64().unwrap() * 100 / 12;
        let rows = after_trigger(&device.world, "日志 定点推帧");
        assert_eq!((rows[0].0, rows[0].1.as_str()), (marked + wait, "按下 A"));
        (value["f2Ms"].clone(), value["executed"].clone())
    };
    let usual = trigger(0);
    for read_ms in [3, 30, 60] {
        assert_eq!(trigger(read_ms).0, usual.0, "{read_ms}");
    }
}
