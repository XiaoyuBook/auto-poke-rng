//! Issue #39：领取类定点。对话按键取自 0.0.3 对照数据，个体按方法 1 从启动表正推。
use super::grass::{GIFT_SAVE, use_version};
use super::{Random, case, device, fixture, presses, results, unstable};
use crate::device::{STOPPED, Virtual, run_job};
use crate::game::{Case, Encounter, Ending, Game, Grown, Talk, UNREADABLE};
use frlg_automation::{
    flow::{Job, Key, Kind, Need, ROUTES, Route, Target},
    grass::Plan,
    project::{PlanSummary, RunOptions},
    scan::seed_rows,
};
use frlg_rng::{Ivs, data, lcrng, planner, pokemon, stats::stat_value};
use serde_json::Value;

/// 物种、类别、等级、补偿和对照数据的路线名及版本。前 13 个是火红，其余是叶绿。
/// 叶绿只录了按键不同的迷你龙和凯罗斯，其余与火红按键相同，共用火红的数据。
pub(super) const TARGETS: [(u16, &str, u8, i32, &str); 26] = [
    (138, "Fossil", 5, 162, "fossil"),
    (140, "Fossil", 5, 162, "fossil"),
    (142, "Fossil", 5, 162, "fossil"),
    (106, "Gift", 25, 166, "fighting_dojo"),
    (107, "Gift", 25, 166, "fighting_dojo"),
    (129, "Gift", 5, 161, "magikarp"),
    (131, "Gift", 25, 162, "lapras"),
    (133, "Gift", 25, 169, "eevee"),
    (63, "GameCorner", 9, 169, "game_corner_abra"),
    (35, "GameCorner", 8, 169, "game_corner_clefairy"),
    (147, "GameCorner", 18, 169, "game_corner_dratini"),
    (123, "GameCorner", 25, 169, "game_corner_scyther"),
    (137, "GameCorner", 26, 169, "game_corner_porygon"),
    (138, "Fossil", 5, 162, "fossil"),
    (140, "Fossil", 5, 162, "fossil"),
    (142, "Fossil", 5, 162, "fossil"),
    (106, "Gift", 25, 166, "fighting_dojo"),
    (107, "Gift", 25, 166, "fighting_dojo"),
    (129, "Gift", 5, 161, "magikarp"),
    (131, "Gift", 25, 162, "lapras"),
    (133, "Gift", 25, 169, "eevee"),
    (63, "GameCorner", 7, 169, "game_corner_abra"),
    (35, "GameCorner", 12, 169, "game_corner_clefairy"),
    (127, "GameCorner", 18, 169, "game_corner_pinsir"),
    (147, "GameCorner", 24, 169, "game_corner_dratini"),
    (137, "GameCorner", 18, 169, "game_corner_porygon"),
];

fn game(index: usize) -> &'static str {
    if index < 13 { "fr_nx2" } else { "lg_nx2" }
}

/// 该目标在路线表里的那一行。叶绿的行还不能运行，用例绕过 `Route::find` 直接取。
fn route(index: usize) -> &'static Route {
    let (species, category, ..) = TARGETS[index];
    let mut rows = ROUTES.iter().filter(|route| {
        route.game == game(index)
            && matches!(route.target, Target::Static { category: kind, species: id, .. } if (kind, id) == (category, species))
    });
    let row = rows.next().expect("路线表里没有该目标");
    assert!(rows.next().is_none(), "{species} 重复");
    row
}

/// 对照数据的按下时刻、键名和松开时刻。
fn reference(index: usize, round: &str, tv: bool) -> Vec<(u64, String, u64)> {
    let tv = if tv { "tv" } else { "no_tv" };
    let version = match (game(index), TARGETS[index].0) {
        ("lg_nx2", 127 | 147) => "lg",
        _ => "fr",
    };
    let name = TARGETS[index].4;
    let text = fixture(&format!("flow/{name}.{version}.{round}.{tv}.json"));
    let value: Value = serde_json::from_str(&text).unwrap();
    let events = value["events"].as_array().unwrap();
    events
        .chunks(2)
        .map(|pair| {
            let at = |index: usize| pair[index]["at_ms"].as_u64().unwrap();
            assert_eq!(pair[0]["key"], pair[1]["key"]);
            assert_eq!(pair[1]["pressed"], false);
            (at(0), pair[0]["key"].as_str().unwrap().to_owned(), at(1))
        })
        .collect()
}

// 从触发键往前数第 0 轮的键数，往后到开菜单的 X 为止，都是对话。
fn talk(index: usize, last: Encounter) -> Talk {
    let trigger = reference(index, "round0", false).len();
    let keys = reference(index, "formal", false)
        .into_iter()
        .map(|(_, key, _)| key)
        .take_while(|key| key != "X")
        .collect();
    Talk {
        keys,
        trigger,
        last,
        refused: false,
    }
}

fn grown(game: &str, species: u16, nature: u8, ivs: Ivs, level: u8) -> [u16; 6] {
    let base = data::personal(species, Some(game)).stats;
    std::array::from_fn(|i| stat_value(i, base[i], ivs[i], 0, level, Some(nature.into())))
}

/// 方法 1 在离目标 `row` 行、`frames` 帧处生成的个体。
fn born(case: &Case, index: usize, level: u8, row: i32, frames: i32) -> (Encounter, Ivs) {
    let (game, species) = (game(index), TARGETS[index].0);
    let rows = seed_rows(game, case.seed_mode).unwrap();
    let target = u16::from_str_radix(case.seed, 16).unwrap();
    let target = rows.iter().position(|seed| seed.value == target).unwrap();
    let seed = rows[target.strict_add_signed(row as isize)].value;
    let at = (case.advances as u32).strict_add_signed(frames);
    method_1(game, species, level, seed, at)
}

/// 方法 1 从该 Seed 推进 `at` 帧生成的个体。
pub(super) fn method_1(
    game: &str,
    species: u16,
    level: u8,
    seed: u16,
    at: u32,
) -> (Encounter, Ivs) {
    let mut state = lcrng::jump(u32::from(seed), at);
    let mut next = || {
        state = lcrng::next(state);
        state >> 16
    };
    let pid = next() | next() << 16;
    let (first, second) = (next(), next());
    let ivs = [
        first,
        first >> 5,
        first >> 10,
        second >> 5,
        second >> 10,
        second,
    ]
    .map(|word| (word & 31) as u8);
    let nature = (pid % 25) as u8;
    let ratio = data::personal(species, Some(game)).gender_ratio;
    let levels = (level + 1..=level + 40).map(|level| Grown {
        level,
        stats: grown(game, species, nature, ivs, level),
        learn: None,
        evolves: false,
        other: None,
        shiny: false,
    });
    let mon = Encounter {
        species,
        nature,
        gender: pokemon::gender(pid, ratio),
        level,
        stats: grown(game, species, nature, ivs, level),
        ending: Ending::Caught,
        grown: Vec::leak(levels.collect()),
    };
    (mon, ivs)
}

pub(super) fn summary(case: &Case, game: &str, category: &str, species: u16) -> PlanSummary {
    PlanSummary {
        game: game.into(),
        method: "Static 1".into(),
        category: category.into(),
        location: String::new(),
        species_id: species,
        ..device::summary(case)
    }
}

/// 一个目标的场景。真实个体比目标晚 2 行、多 6 帧。
pub(super) fn scene(index: usize, tv: bool) -> (Case, Ivs) {
    let level = TARGETS[index].2;
    let mut case = case(if tv { "single_tv" } else { "single" });
    case.debug = false;
    use_version(&mut case, game(index));
    let (mon, ivs) = born(&case, index, level, 2, 6);
    case.setup.encounters = vec![mon];
    case.setup.summary_cursor = 0;
    // 末位原来是同一物种，只差 1 级：能力值范围拦不住它，只有等级核对能拦。
    let (last, _) = born(&case, index, level + 1, 2, 6);
    case.setup.talk = Some(talk(index, last));
    (case, ivs)
}

pub(super) fn job(case: &Case, index: usize) -> Job {
    let (species, category, ..) = TARGETS[index];
    let summary = summary(case, game(index), category, species);
    let like = super::case("single");
    Job {
        plan: Plan::for_route(route(index), &summary).unwrap(),
        record: case.record,
        tsv: case.tsv,
        ..device::job(&Case {
            mode: case.mode,
            ..like
        })
    }
}

pub(super) fn play(
    case: Case,
    index: usize,
    edit: impl FnOnce(&mut Virtual),
) -> (Result<(), String>, Virtual) {
    let job = job(&case, index);
    run_job(case, &job, |device| {
        // 连续模式永远对不齐时要在虚拟时间里停下报错，不能把测试卡住。
        device.world.stop_at = Some(5_000_000);
        edit(device);
    })
}

// 正式轮里触发键的序号：对话之后第一次开菜单的 X 往前数。
fn trigger(rows: &[(u64, &str, u64)], talk: &Talk) -> usize {
    let start = rows.iter().rposition(|row| row.1 == "HOME").unwrap();
    // 看能力页的 X 之后固定是 DOWN 和 A，调奇偶的 X 之后是 B。
    let menu = (start..rows.len() - 1)
        .find(|&at| rows[at].1 == "X" && rows[at + 1].1 == "DOWN")
        .unwrap();
    menu - talk.keys.len() + talk.trigger
}

// 附录 A.3 与火红的定点清单：13 个目标都有路线，等级、补偿和准备要求齐全。
#[test]
fn every_gift_target_has_a_route() {
    for (version, targets) in ["fr_nx2", "lg_nx2"].into_iter().zip(TARGETS.chunks(13)) {
        let mut listed: Vec<_> = ["Fossil", "Gift", "GameCorner"]
            .into_iter()
            .flat_map(|category| planner::static_targets(version, category))
            // 波克比要骑车孵化，属于 T8。
            .filter(|name| **name != "Togepi")
            .map(|name| data::species_id(name).unwrap() as u16)
            .collect();
        let mut ids: Vec<_> = targets.iter().map(|target| target.0).collect();
        listed.sort();
        ids.sort();
        assert_eq!(ids, listed, "{version}");
    }
    let gifts = ROUTES
        .iter()
        .filter(|route| matches!(route.kind, Kind::Gift { .. }));
    // 两种主机各一份。
    assert_eq!(gifts.count(), 2 * TARGETS.len());
    for (index, (species, category, level, offset, _)) in TARGETS.into_iter().enumerate() {
        let plan = summary(&case("single"), game(index), category, species);
        let route = route(index);
        let found = Route::find(&plan, &RunOptions::default());
        // 两个版本都能运行，叶绿没有标题样本，标为未经实机验证。
        assert!(found.is_ok(), "{species}");
        assert_eq!(route.blocked, None, "{species}");
        assert_eq!(route.unverified, index >= 13, "{species}");
        assert!(matches!(
            route.target,
            Target::Static { species: id, level: at, .. } if (id, at) == (species, level)
        ));
        assert_eq!((route.offset, route.trigger), (offset, Key::A), "{species}");
        assert!(route.needs.contains(&Need::FreePartySlot), "{species}");
        let text: String = route.needs.iter().map(|need| need.describe()).collect();
        assert!(text.contains("面向") && text.contains("待实机确认"));
        if category == "GameCorner" {
            // 代币数独立于路线表抄录。
            let coins = match (game(index), species) {
                ("fr_nx2", 63) => 180,
                ("fr_nx2", 35) => 500,
                ("fr_nx2", 147) => 2800,
                ("fr_nx2", 123) => 5500,
                ("fr_nx2", 137) => 9999,
                ("lg_nx2", 63) => 120,
                ("lg_nx2", 35) => 750,
                ("lg_nx2", 127) => 2500,
                ("lg_nx2", 147) => 4600,
                ("lg_nx2", 137) => 6500,
                other => panic!("没有抄录 {other:?} 的代币数"),
            };
            assert!(text.contains(&format!("至少有 {coins} 枚代币")), "{text}");
        }
        // 只有刚领到时的物种和等级才算数，别的队员不能拿来反查。
        for id in 1..=251 {
            for lv in 1..=100 {
                let expected = (id, lv) == (species, level);
                assert_eq!(route.target.allows(route.game, id, lv), expected);
            }
        }
    }
}

// R.5：日版、没有这个目标的版本、开启过神秘礼物、其他类别与方法都在第一次按键之前拒绝。
// #104：叶绿和 Switch 1 能运行，标为未经实机验证。
#[test]
fn unsupported_gifts_are_rejected_before_any_key() {
    let options = RunOptions::default();
    for (species, category, ..) in TARGETS.into_iter().take(13) {
        let good = summary(&case("single"), "fr_nx2", category, species);
        assert!(Plan::new(&good, &options).is_ok());
        let refuse = |plan: &PlanSummary, options: &RunOptions, reason: &str| {
            let error = Plan::new(plan, options).err().unwrap();
            assert!(error.starts_with(reason), "{plan:?}：{error}");
        };
        for game in planner::SUPPORTED_GAMES {
            if game != "fr_nx2" {
                let mut plan = good.clone();
                plan.game = game.into();
                if game.starts_with("lg") {
                    plan.seed = "12BB".into();
                }
                let reason = match (game, species) {
                    ("lg_nx2" | "lg_nx", 123) => "叶绿没有这个目标",
                    ("lg_nx2" | "fr_nx" | "lg_nx", _) => {
                        assert!(Plan::new(&plan, &options).unwrap().route().unverified);
                        continue;
                    }
                    _ => "原生校准的路线表里没有这个目标",
                };
                refuse(&plan, &options, reason);
            }
        }
        let gift = RunOptions {
            mystery_gift_enabled: true,
            ..options.clone()
        };
        refuse(&good, &gift, GIFT_SAVE);
        for method in ["Static 2", "Static 4"] {
            let mut plan = good.clone();
            plan.method = method.into();
            refuse(&plan, &options, "定点目标请用 Static 1");
        }
        let mut plan = good.clone();
        plan.category = "Starter".into();
        refuse(&plan, &options, "原生校准的路线表里没有这个目标");
    }
    // 叶绿的凯罗斯、孵化的波克比和御三家都不在火红的 13 个目标里：前者只有叶绿有，后两种是另外的走法。
    let plan = summary(&case("single"), "fr_nx2", "GameCorner", 127);
    assert!(Route::find(&plan, &options).is_err());
    for (species, category) in [(175, "Gift"), (1, "Starter")] {
        let plan = summary(&case("single"), "fr_nx2", category, species);
        let route = Route::find(&plan, &options).unwrap();
        assert!(!matches!(route.kind, Kind::Gift { .. }) && route.unverified);
    }
}

// 设备不耗时的情况下，从读完档到打开概览页与 0.0.3 脚本逐键逐毫秒相同，第 0 轮和正式轮都比。
#[test]
fn every_gift_matches_the_script_reference() {
    for (index, target) in TARGETS.iter().enumerate() {
        for tv in [false, true] {
            let name = target.4;
            let (case, _) = scene(index, tv);
            let talk = case.setup.talk.clone().unwrap();
            let mut setup = case.setup.clone();
            // 脚本不看首屏。让首屏早于固定的 1000 ms 出现，两边等待才可比。
            setup.tv_ms = 300;
            let (result, device) = play(case, index, |device| {
                device.world.write_ms = 0;
                device.world.read_ms = 0;
                device.world.game = Game::new(setup);
            });
            assert_eq!(result, Ok(()), "{name} {tv}");
            let rows = presses(&device.world);
            let formal = reference(index, "formal", tv);
            let round0 = reference(index, "round0", tv);
            let steps = round0.len();
            assert_eq!(steps, talk.trigger + if tv { 2 } else { 0 });
            // 把两边各自的电视和目标等待扣掉，剩下的时刻必须相同。`origin` 是读档后的第一个可按键时刻。
            let fixed = |rows: Vec<(u64, String, u64)>, origin: u64, tv_wait: u64, wait: u64| {
                rows.into_iter()
                    .enumerate()
                    .map(|(index, (down, key, up))| {
                        let mut skip = origin;
                        if tv && index >= 1 {
                            skip += tv_wait;
                        }
                        if index >= steps {
                            skip += wait;
                        }
                        (down - skip, key, up - skip)
                    })
                    .collect::<Vec<_>>()
            };
            let own = |from: usize, count: usize| -> Vec<(u64, String, u64)> {
                rows[from..from + count]
                    .iter()
                    .map(|&(down, key, up)| (down, key.to_owned(), up))
                    .collect()
            };
            // 测量轮停在触发键之前，下一键是重开的 HOME。读档最后一键是 B，之后固定等 2500 ms。
            let homes: Vec<_> = (0..rows.len()).filter(|&at| rows[at].1 == "HOME").collect();
            // 依次是第 0 轮的两次、测量结束的一次和正式轮的一次。
            let measured = homes[homes.len() - 2];
            assert_eq!(rows[measured - steps - 1].1, "B", "{name} {tv}");
            let origin = rows[measured - steps - 1].2 + 2500;
            assert_eq!(
                fixed(own(measured - steps, steps), origin, 0, 0),
                fixed(round0, 0, 0, 0),
                "{name} {tv} 测量轮"
            );
            let executed = &results(&device.world)[0]["executed"];
            let ticks = |field: &str| executed[field].as_u64().unwrap();
            // 开关过一次菜单时，起点再后移 X,500 B,500。
            let menu = executed["menu"] == true;
            let first = trigger(&rows, &talk) - steps;
            let loaded = first - 1 - if menu { 2 } else { 0 };
            assert_eq!(rows[loaded].1, "B", "{name} {tv}");
            let origin = rows[loaded].2 + 2500 + if menu { 1100 } else { 0 };
            assert_eq!(
                fixed(
                    own(first, formal.len()),
                    origin,
                    ticks("tv") * 100 / 6,
                    ticks("f2") * 100 / 12
                ),
                fixed(formal.clone(), 0, if tv { 1000 } else { 0 }, 3000),
                "{name} {tv} 正式轮"
            );
        }
    }
}

// #39：能力页判出闪光就停机，之后没有任何按键，开了录像也不按截图键。
#[test]
fn a_shiny_on_the_stats_page_stops_without_another_key() {
    for index in 0..TARGETS.len() {
        for (tv, record, mode) in [
            (false, false, "单轮"),
            (false, true, "连续校准"),
            (true, true, "复测一次"),
        ] {
            let (mut case, _) = scene(index, tv);
            (case.record, case.mode) = (record, mode);
            case.setup.encounters[0].ending = Ending::SummaryShiny;
            let (result, device) = play(case, index, |_| {});
            assert_eq!(result, Ok(()), "{index} {mode}");
            let trace = &device.world.trace;
            let found = trace
                .iter()
                .position(|(_, text)| text.contains("在能力页检测到闪光"))
                .unwrap();
            let after = &trace[found..];
            assert!(
                !after.iter().any(|(_, text)| text.starts_with("按下")),
                "{index} {mode}：{after:?}"
            );
            let warned = after.iter().any(|(_, text)| text.contains("没有自动录像"));
            assert_eq!(warned, record, "{index}");
            // 停在概览页，没有翻页，也没有写成普通个体的结果。
            assert_eq!(presses(&device.world).last().unwrap().1, "A");
            assert!(results(&device.world).is_empty());
        }
    }
}

// 喂糖之后才看清星标，同样立即停下。
#[test]
fn a_shiny_seen_after_a_candy_also_stops_without_a_key() {
    let (mut case, _) = scene(5, false);
    case.setup.candies = 99;
    let mon = &mut case.setup.encounters[0];
    let mut levels = mon.grown.to_vec();
    levels[0].shiny = true;
    mon.grown = Vec::leak(levels);
    let (result, device) = play(case, 5, |_| {});
    assert_eq!(result, Ok(()));
    let trace = &device.world.trace;
    let found = trace
        .iter()
        .position(|(_, text)| text.contains("在能力页检测到闪光"))
        .unwrap();
    assert!(
        !trace[found..]
            .iter()
            .any(|(_, text)| text.starts_with("按下"))
    );
}

// 等级低时一次反查出很多只，逐颗喂糖后剩下的必须是真实个体。
#[test]
fn candies_find_the_true_individual() {
    // 两个版本分别计数。
    let mut unique = [0; 2];
    for index in 0..TARGETS.len() {
        let (mut case, ivs) = scene(index, false);
        case.setup.candies = 40;
        let (result, device) = play(case, index, |_| {});
        assert_eq!(result, Ok(()), "{index}");
        let result = &results(&device.world)[0];
        let left = result["candidates"].as_array().unwrap();
        let truth = left.iter().find(|row| row["ivs"] == serde_json::json!(ivs));
        let truth = truth.unwrap_or_else(|| panic!("{index} 丢了真实个体：{left:?}"));
        assert_eq!(
            (&truth["rowDelta"], &truth["frameDelta"]),
            (&2.into(), &6.into())
        );
        assert_eq!(truth["method"], 1);
        // 没有战斗，也就没有遭遇耗时。
        assert_eq!(result["encounterNameMs"], Value::Null);
        unique[index / 13] += u32::from(left.len() == 1);
    }
    assert!(
        unique.iter().all(|count| *count >= 10),
        "各版本得到唯一个体的目标数 {unique:?}"
    );
}

// 属性：任意落点的真实个体都在首次反查的候选里，或者更近的窗口先有解。
#[test]
fn the_search_never_loses_the_true_individual() {
    // 两个版本各抽 260 次。每个版本 13 个目标，与场景的奇偶错开，看不看电视都会抽到。
    for first in [0, 13] {
        let mut random = Random(39);
        let mut found = 0;
        for round in 0..260 {
            let index = first + round % 13;
            let (species, _, level, ..) = TARGETS[index];
            let mut case = case(if round % 2 == 0 {
                "single"
            } else {
                "single_tv"
            });
            use_version(&mut case, game(index));
            let row = random.below(41) as i32 - 20;
            let frames = random.below(201) as i32 - 100;
            let (mon, ivs) = born(&case, index, level, row, frames);
            let plan = job(&case, index).plan;
            let read = frlg_automation::grass::Capture {
                species,
                nature: mon.nature,
                gender: mon.gender,
                level,
                stats: mon.stats,
            };
            let hits = plan.search(read, || Ok(())).unwrap();
            // 首层窗口就含真实落点，任何一次缺失都是错误。
            assert!(
                hits.iter().any(|hit| {
                    let (_, r, f) = plan.offsets(hit).unwrap();
                    (r, f, hit.ivs) == (row, frames, ivs)
                }),
                "第 {round} 组 {species} {row} {frames}"
            );
            found += 1;
        }
        assert_eq!(found, 260);
    }
}

// 连续模式：普通个体照常校准并重开，直到对齐。
#[test]
fn continuous_gifts_restart_until_aligned() {
    for index in [0, 4, 6, 12, 23, 24] {
        let (mut case, _) = scene(index, false);
        (case.mode, case.setup.candies) = ("连续校准", 40);
        let level = TARGETS[index].2;
        let (aligned, _) = born(&case, index, level, 0, 0);
        case.setup.encounters.push(aligned);
        let (result, device) = play(case, index, |_| {});
        assert_eq!(result, Ok(()), "{index}");
        let rounds = results(&device.world);
        assert_eq!(rounds.len(), 2, "{index}");
        assert_eq!(rounds[0]["candidates"].as_array().unwrap().len(), 1);
        assert_ne!(rounds[1]["executed"], rounds[0]["executed"], "{index}");
        let trace = &device.world.trace;
        assert!(trace.iter().any(|(_, text)| text.contains("目标物种一致")));
    }
}

// SPEC-LOCK：任意时刻停止都归中，之后不再按键。
#[test]
fn stopping_a_gift_releases_everything() {
    let mut random = Random(3939);
    for index in 0..TARGETS.len() {
        let (case, _) = scene(index, index % 2 == 1);
        let copy = || Case {
            setup: case.setup.clone(),
            ..case
        };
        let (_, whole) = play(copy(), index, |_| {});
        let rows = presses(&whole.world);
        let start = trigger(&rows, case.setup.talk.as_ref().unwrap());
        let mut stops: Vec<_> = rows[start - 1..]
            .iter()
            .flat_map(|&(down, _, up)| [down, down + 1, up, up + 1])
            .collect();
        let (from, end) = (rows[start].0, whole.world.now);
        stops.extend((0..20).map(|_| from + random.below(end - from)));
        for stop in stops.into_iter().filter(|stop| *stop < end) {
            let (result, device) = play(copy(), index, |device| device.world.stop_at = Some(stop));
            assert!(result.unwrap_err().contains(STOPPED), "{index} {stop}");
            let rows = presses(&device.world);
            assert!(rows.iter().all(|(down, ..)| *down < stop), "{index} {stop}");
            assert!(device.world.now <= stop + 10, "{index} {stop}");
        }
    }
}

// 对话或选人途中任一键被吞，都停机且不再重开，不能拿别的画面继续。
#[test]
fn a_swallowed_key_stops_the_run() {
    for index in 0..TARGETS.len() {
        let (case, _) = scene(index, false);
        let copy = || Case {
            setup: case.setup.clone(),
            ..case
        };
        let (_, whole) = play(copy(), index, |_| {});
        let rows = presses(&whole.world);
        let talk = case.setup.talk.as_ref().unwrap();
        let first = trigger(&rows, talk) - talk.trigger;
        // 对话、开菜单的 X 与 DOWN、选人和打开概览的 5 键。
        let last = first + talk.keys.len() + 7;
        let homes = rows[..last].iter().filter(|row| row.1 == "HOME").count();
        for lost in first..last {
            // 允许重开的模式才能看出有没有误重开。
            let mut case = copy();
            case.mode = "复测一次";
            case.setup.swallowed = vec![lost];
            let (result, device) = play(case, index, |_| {});
            assert!(result.is_err(), "{index} 吞掉第 {} 键", lost - first);
            let rows = presses(&device.world);
            let again = rows.iter().filter(|row| row.1 == "HOME").count();
            assert_eq!(again, homes, "{index} {lost}");
        }
    }
}

// 没领到时末位是别的队员。等级不符就停在能力页，不能喂糖、反查或重开。
// 对话走完却没给宝可梦（代币不足、已经领过），和对着伊布的触发键被吞、人还在地图上，都走这里。
#[test]
fn another_party_member_is_never_used() {
    for (index, target) in TARGETS.iter().enumerate() {
        for mode in ["单轮", "复测一次", "连续校准"] {
            for swallowed in [false, true] {
                // 只有伊布在第一键就触发，吞掉它才会留在地图上。
                if swallowed && target.0 != 133 {
                    continue;
                }
                let (mut case, _) = scene(index, false);
                (case.mode, case.setup.candies) = (mode, 40);
                if swallowed {
                    let (whole, _) = scene(index, false);
                    let talk = whole.setup.talk.clone().unwrap();
                    let (_, usual) = play(whole, index, |_| {});
                    let lost = trigger(&presses(&usual.world), &talk);
                    case.setup.swallowed = vec![lost];
                } else {
                    case.setup.talk.as_mut().unwrap().refused = true;
                }
                let (result, device) = play(case, index, |_| {});
                let error = result.unwrap_err();
                assert!(
                    error.contains("请确认已领到宝可梦"),
                    "{index} {mode}：{error}"
                );
                assert!(results(&device.world).is_empty(), "{index} {mode}");
                // 停在概览页：选人的 UP、UP 和打开概览的两个 A 之后没有按键。
                let rows = presses(&device.world);
                let keys: Vec<_> = rows.iter().map(|row| row.1).collect();
                assert!(
                    keys.ends_with(&["DOWN", "A", "UP", "UP", "A", "A"]),
                    "{index} {mode}"
                );
                let trace = &device.world.trace;
                assert!(!trace.iter().any(|(_, text)| text.contains("神奇糖果")));
            }
        }
    }
}

// #86：领取没有战斗画面能正面认出普通。能力没读出来时无法排除闪光，连续校准也停机，不重开。
// 出闪标志认不出的真实闪光、喂糖后才读不出来的都在内。
#[test]
fn a_gift_with_unread_stats_is_never_abandoned() {
    for index in 0..TARGETS.len() {
        for fed in [false, true] {
            let (mut case, _) = scene(index, false);
            (case.mode, case.setup.candies) = ("连续校准", 99);
            let mon = &mut case.setup.encounters[0];
            if fed {
                let mut levels = mon.grown.to_vec();
                levels[0].stats = UNREADABLE;
                mon.grown = Vec::leak(levels);
            } else {
                mon.stats = UNREADABLE;
            }
            let (result, device) = play(case, index, |_| {});
            let trace = &device.world.trace;
            // 不用喂糖就唯一的目标走不到第二种情形。
            if fed && !trace.iter().any(|(_, text)| text.contains("神奇糖果")) {
                continue;
            }
            let error = result.unwrap_err();
            assert!(error.contains("六项能力未能完整识别"), "{index}：{error}");
            assert!(!trace.iter().any(|(_, text)| text.contains("原生第 2 轮")));
            assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
        }
    }
}

// 队伍满时领到的送进电脑，末位恰好是同等级的别的宝可梦：等级核对拦不住，靠六项能力不合物种发现。
// 领到的那只没有看过，不能当作能力没读出来而重开。
#[test]
fn a_party_member_of_the_same_level_is_never_used() {
    let mut tried = 0;
    for (index, &(species, _, level, ..)) in TARGETS.iter().enumerate() {
        for other in (1..=251).step_by(7).filter(|&id| id != species) {
            let (mut case, _) = scene(index, false);
            case.mode = "连续校准";
            let version = game(index);
            let last = Encounter {
                species: other,
                stats: grown(version, other, 0, [15; 6], level),
                level,
                nature: 0,
                ..case.setup.encounters[0]
            };
            // 能力恰好也落在目标物种的取值范围内时分辨不出，准备要求里已提醒。
            let fits = (0..6).all(|i| {
                (0..32).any(|iv| grown(version, species, 0, [iv; 6], level)[i] == last.stats[i])
            });
            if fits {
                continue;
            }
            tried += 1;
            let talk = case.setup.talk.as_mut().unwrap();
            (talk.last, talk.refused) = (last, true);
            let (result, device) = play(case, index, |_| {});
            let error = result.unwrap_err();
            assert!(
                error.contains("六项能力未能完整识别"),
                "{species} {other}：{error}"
            );
            assert!(results(&device.world).is_empty());
            assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
        }
    }
    assert!(tried > 200, "{tried}");
}

// 没有学到地图参照也能领取：看电视退出用固定等待，领取后本来就由菜单确认。
#[test]
fn gifts_work_without_a_map_reference() {
    for index in 0..TARGETS.len() {
        for tv in [false, true] {
            let (_, usual) = play(scene(index, tv).0, index, |_| {});
            let (result, device) =
                play(scene(index, tv).0, index, |device| device.map = unstable());
            assert_eq!(result, Ok(()), "{index} {tv}");
            assert_eq!(presses(&device.world), presses(&usual.world), "{index}");
        }
    }
}
