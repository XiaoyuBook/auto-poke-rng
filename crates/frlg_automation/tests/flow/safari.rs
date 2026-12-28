//! Issue #43：狩猎地带四个区的草丛和钓鱼：数据、放行条件、入园走路、抓捕顺序，以及作废重开前的判闪。
//!
//! 站位和走路路线没有实机确认，标为未经实机验证。北区和西区的草丛正式入口拿不到方案，这里用路线直接离线核对。
use super::{
    Random, case, fixture,
    grass::{GAMES, job_at, species_labels_are_built_in_for, use_version, wild},
    results, unstable,
};
use crate::device::{STOPPED, Virtual, run_job};
use crate::game::{Bite, Case, Encounter, Ending, Game, Safari, Scene, Sound, UNREADABLE, World};
use frlg_automation::{
    flow::{Job, Key, Kind, PartySlot, ROUTES, Route, Tv},
    grass::{Capture, Plan},
    project::RunOptions,
};
use frlg_rng::{data, pokemon::shiny};
use serde_json::{Value, json};

const RODS: [&str; 3] = ["OldRod", "GoodRod", "SuperRod"];
const AREAS: [&str; 4] = [
    "Safari Zone Center",
    "Safari Zone East",
    "Safari Zone North",
    "Safari Zone West",
];

/// 北区和西区草丛不能运行的原因，前端按原文换成自己的用语。
pub(super) const UNSAFE_SURF: &str =
    "上水途中遇到野生宝可梦时，可能在判闪之前误投一球，须先实机量出抓捕菜单出现的时间";

/// 途中要上水的草丛。钓鱼统一在中央区水边，不上水。
fn crosses_water(category: &str, location: &str) -> bool {
    category == "Grass" && ["Safari Zone North", "Safari Zone West"].contains(&location)
}

/// 能运行的各类目标，四个版本都有：中央区和东区的草丛，三种钓竿各一处。供未验证路线的用例使用。
pub(super) fn unverified_scenes() -> Vec<(Case, Job)> {
    let mut all = Vec::new();
    for game in GAMES {
        for (category, location) in [
            ("Grass", AREAS[0]),
            ("Grass", AREAS[1]),
            ("OldRod", AREAS[0]),
            ("GoodRod", AREAS[2]),
            ("SuperRod", AREAS[3]),
        ] {
            let route = find(game, category, location);
            let mut case = outing("single", route);
            let job = with_wilds(&mut case, route, &[60]);
            all.push((case, job));
        }
    }
    all
}

fn routes() -> Vec<(&'static Route, &'static str, &'static str)> {
    let rows = ROUTES.iter().filter_map(|route| {
        let (category, location) = route.target.place();
        Some((route, category, location?))
    });
    rows.filter(|(_, _, location)| location.starts_with("Safari Zone"))
        .collect()
}

fn find(game: &str, category: &str, location: &str) -> &'static Route {
    let rows = routes();
    let same = |row: &&(&'static Route, &str, &str)| {
        row.0.game == game && (row.1, row.2) == (category, location)
    };
    rows.iter().find(same).unwrap().0
}

/// 四个区各一条草丛，加一条钓鱼。
fn samples() -> Vec<&'static Route> {
    let mut rows: Vec<_> = AREAS.map(|area| find("fr_nx2", "Grass", area)).into();
    rows.push(find("fr_nx2", "SuperRod", AREAS[1]));
    rows
}

/// 对照数据的文件名前缀。
fn script(route: &Route) -> String {
    let (category, location) = route.target.place();
    let area = location.unwrap().rsplit(' ').next().unwrap().to_lowercase();
    let way = if category == "Grass" {
        "grass"
    } else {
        "fishing"
    };
    format!("safari_{area}_{way}")
}

/// 这条路线的场景：格数和上水的地方独立抄自附录 A.6，走错一格就遇不到。第一球就抓到。
fn outing(name: &str, route: &Route) -> Case {
    let mut case = case(name);
    case.debug = false;
    use_version(&mut case, route.game);
    let (category, location) = route.target.place();
    let fishing = category != "Grass";
    let tv = case.advances > 14400;
    let pond = (6, -11);
    let goal = match location.unwrap() {
        _ if fishing => pond,
        "Safari Zone Center" => (-2, -3),
        "Safari Zone East" => (16 + 2 + 9 + 12, -1 - 13 + 1),
        // 上水算一格，上岸后再走 8 格和 2 格。
        "Safari Zone North" => (6 - 6, -11 - 1 - 5 - 1 - 8 - 2),
        _ => (6 - 15 - 10 - 10 - 5 - 10, -11 - 1 - 5 + 2 + 3),
    };
    let surfs = !fishing && ["Safari Zone North", "Safari Zone West"].contains(&location.unwrap());
    case.setup.safari = Some(Safari {
        goal,
        shore: surfs.then_some((pond, "UP")),
        fates: vec![(0, Scene::Caught)],
        ..Safari::default()
    });
    case.setup.spot = 7;
    case.setup.pocket = (0, 0);
    if fishing {
        case.setup.bites = vec![Bite::Hooked(6000)];
    }
    case.setup.summary_cursor = match (fishing, tv) {
        (false, _) => 2,
        (true, true) => 3,
        (true, false) => 0,
    };
    case
}

fn fates(case: &mut Case, fates: &[(usize, Scene)]) {
    case.setup.safari.as_mut().unwrap().fates = fates.to_vec();
}

/// 把场景里的个体换成该地点能遇到的几只，落点离目标 `drifts` 帧。
fn with_wilds(case: &mut Case, route: &'static Route, drifts: &[i64]) -> Job {
    let location = route.target.place().1.unwrap();
    let seed = u16::from_str_radix(case.seed, 16).unwrap();
    let mut species = 0;
    case.setup.encounters = drifts
        .iter()
        .map(|drift| {
            let mon = (0..)
                .map(|skip| (case.advances as i64 + drift) as u32 + skip)
                .map(|at| wild((route, location), seed, at, 1))
                .find(|mon| shiny(mon.pid, case.tsv) == 0)
                .unwrap();
            species = mon.species;
            mon.encounter()
        })
        .collect();
    case.setup.candies = 100;
    job_at(case, route, species)
}

/// 中央区草丛第一只就以 `ending` 结束的场景。
pub(super) fn ending_in(ending: Ending) -> (Case, Job) {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    let mut case = outing("single", route);
    (case.mode, case.record) = ("连续校准", true);
    let job = with_wilds(&mut case, route, &[0, 6]);
    case.setup.encounters[0].ending = ending;
    (case, job)
}

/// 跑完一个场景。连续模式下作废会一直重来，默认到足够晚的时刻强行停止，用例因此失败而不是卡住。
fn play(case: Case, job: &Job, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
    run_job(case, job, |device| {
        device.world.stop_at = Some(20_000_000);
        edit(device);
    })
}

type Edge = (u64, String, bool);

/// 每个键和摇杆的按下与松开，归中展开成各键松开。
fn edges(world: &World) -> Vec<Edge> {
    let mut rows: Vec<Edge> = Vec::new();
    let mut held: Vec<String> = Vec::new();
    for (at, text) in &world.trace {
        if let Some(key) = text.strip_prefix("按下 ") {
            assert!(
                !held.iter().any(|name| name == key),
                "{at} ms 重复按下 {key}"
            );
            held.push(key.into());
            rows.push((*at, key.into(), true));
        } else if let Some(key) = text.strip_prefix("松开 ") {
            assert!(
                held.iter().any(|name| name == key),
                "{at} ms 松开没按的 {key}"
            );
            held.retain(|name| name != key);
            rows.push((*at, key.into(), false));
        } else if text == "摇杆 0" {
            held.push("STICK".into());
            rows.push((*at, "STICK".into(), true));
        } else if text == "归中" {
            rows.extend(held.drain(..).map(|key| (*at, key, false)));
        }
    }
    assert!(held.is_empty(), "结束时仍按着 {held:?}");
    rows
}

/// 各次按下的时刻和键名。
fn downs(world: &World) -> Vec<(u64, String)> {
    let rows = edges(world).into_iter().filter(|row| row.2);
    rows.map(|(at, key, _)| (at, key)).collect()
}

/// 每次入园推摇杆在 `rows` 里的位置，第 0 轮在前。
fn entries(rows: &[Edge]) -> Vec<usize> {
    let pushed = |i: &usize| rows[*i].1 == "STICK" && rows[*i].2;
    (0..rows.len()).filter(pushed).collect()
}

fn reference(route: &str, round: &str, tv: &str) -> Vec<Edge> {
    let text = fixture(&format!("flow/{route}.fr.{round}.{tv}.json"));
    let value: Value = serde_json::from_str(&text).unwrap();
    let rows = value["events"].as_array().unwrap().iter().map(|row| {
        let at = row["at_ms"].as_u64().unwrap();
        if row["kind"] == "stick" {
            assert_eq!((&row["side"], &row["x"]), (&json!("left"), &json!(128)));
            (at, "STICK".to_owned(), row["y"] == 0)
        } else {
            let key = row["key"].as_str().unwrap().to_owned();
            (at, key, row["pressed"] == true)
        }
    });
    rows.collect()
}

// 以首个边沿为零点，并从各给定位置起扣掉一段等待。
fn fixed(rows: &[Edge], waits: &[(usize, u64)]) -> Vec<Edge> {
    let start = rows[0].0;
    rows.iter()
        .enumerate()
        .map(|(index, (at, key, pressed))| {
            let waited: u64 = waits
                .iter()
                .filter(|(from, _)| index >= *from)
                .map(|(_, ms)| ms)
                .sum();
            (at - start - waited, key.clone(), *pressed)
        })
        .collect()
}

fn voids(world: &World) -> usize {
    let rows = world.trace.iter();
    rows.filter(|(_, text)| text.starts_with("日志 ") && text.contains("轮作废，"))
        .count()
}

/// 最后一次入园之后按过几次 HOME。现场保留时为 0。
fn homes(world: &World) -> usize {
    let rows = edges(world);
    let entry = entries(&rows).pop().unwrap();
    let pressed = |(_, key, down): &&Edge| key == "HOME" && *down;
    rows[entry..].iter().filter(pressed).count()
}

// 遭遇表里狩猎地带的草丛和三种钓竿一个不少，冲浪不做。
#[test]
fn the_table_has_every_safari_target_except_surfing() {
    for game in GAMES {
        let mut expected: Vec<_> = data::encounter_keys(game)
            .into_iter()
            .filter(|(location, category)| {
                location.starts_with("Safari Zone") && category != "Surfing"
            })
            .collect();
        expected.sort_unstable();
        let mut actual: Vec<_> = routes()
            .iter()
            .filter(|(route, ..)| route.game == game)
            .map(|(_, category, location)| (location.to_string(), category.to_string()))
            .collect();
        actual.sort_unstable();
        assert_eq!(actual, expected, "{game}");
        assert_eq!(actual.len(), 16, "{game}");
        // 四个区钓到的完全相同，才能像对照脚本那样统一在中央区钓。
        for rod in RODS {
            let slots = |area| {
                let area = data::encounter(area, rod, game).unwrap();
                let slots = area.slots.iter();
                slots
                    .map(|slot| (slot.species, slot.min_level, slot.max_level))
                    .collect::<Vec<_>>()
            };
            for area in AREAS {
                assert_eq!(slots(area), slots(AREAS[0]), "{game} {area} {rod}");
            }
        }
    }
}

// 附录 A.6：对照用例会扣掉实际执行的等待，看不出补偿写错，所以逐行核对。准备项不能要求大师球。
#[test]
fn every_row_uses_the_documented_offsets() {
    for (route, category, location) in routes() {
        let rod = category != "Grass";
        assert_eq!(route.kind, Kind::Safari { rod }, "{location}");
        assert_eq!(route.offset, if rod { 152 } else { -303 }, "{location}");
        let tv = if rod {
            Tv::Bag { offset: -5558 }
        } else {
            Tv::Baseline { baseline: -4643 }
        };
        assert_eq!(route.tv, tv, "{location}");
        assert_eq!((route.trigger, route.party), (Key::A, PartySlot::Last));
        let needs: Vec<_> = route.needs.iter().map(|need| need.describe()).collect();
        let has = |text: &str| needs.iter().any(|need| need.contains(text));
        assert!(!has("大师球") && has("入园费"), "{needs:?}");
        assert_eq!(has("甜甜香气"), !rod, "{location}");
        let surfs = !rod && ["Safari Zone North", "Safari Zone West"].contains(&location);
        assert_eq!(has("冲浪"), surfs, "{location} {needs:?}");
    }
}

// #104 / R.5：站位和路线没有实机确认的照常给方案并标未验证，开启过神秘礼物的存档除外。
// SPEC-FRLG：北区和西区的草丛途中要上水，可能在判闪之前误投一球，与存档和目标物种无关，一律在第一次按键之前拒绝。
// 中英文地点名结论相同。
#[test]
fn only_the_rows_crossing_water_are_refused() {
    let base = case("single");
    let mut refused = 0;
    for (route, category, location) in routes() {
        let surfs = crosses_water(category, location);
        assert_eq!(route.blocked, surfs.then_some(UNSAFE_SURF), "{location}");
        assert!(route.unverified && route.look().safari, "{location}");
        refused += usize::from(surfs);
        let zh = data::game_text()["location_en_to_zh"][location]
            .as_str()
            .unwrap();
        for species in route.target.species(route.game) {
            for name in [location, zh] {
                for mystery_gift_enabled in [false, true] {
                    let options = RunOptions {
                        mystery_gift_enabled,
                        ..Default::default()
                    };
                    let mut plan =
                        super::grass::plan_at(&base, route.game, category, name, species);
                    if route.game.starts_with("lg") {
                        plan.seed = "12BB".into();
                    }
                    let gift = mystery_gift_enabled.then_some(super::grass::GIFT_SAVE);
                    let reason = route.blocked.or(gift);
                    assert_eq!(Plan::new(&plan, &options).err().as_deref(), reason);
                }
            }
        }
    }
    // 每个版本两行。
    assert_eq!(refused, 8);
}

// R.5：可能遇到的每一种都有普通、闪光精灵图和名字标签，缺一张就判不了闪。
#[test]
fn every_safari_species_can_be_recognized() {
    for (route, category, location) in routes() {
        species_labels_are_built_in_for(route, location, category);
    }
}

/// 设备不耗时，跑完一轮并与对照数据逐个边沿比较，返回全部记录。
///
/// 触发点学不到参照，抓完后与脚本一样固定连按 22 次 B，所以从入园一直比到打开概览页。
/// 抓捕菜单和投球动画的长短由画面决定，这两处之后各另起一段。
fn matches_the_script(mut case: Case, job: &Job, tv: &str) -> World {
    let route = job.plan.route();
    let name = format!("{} {} {tv}", route.game, script(route));
    // 脚本不看首屏。让首屏早于固定的 1000 ms 出现，两边等待才可比。
    case.setup.tv_ms = 300;
    case.setup.afloat = true;
    let setup = case.setup.clone();
    let (result, device) = play(case, job, |device| {
        device.world.write_ms = 0;
        device.world.read_ms = 0;
        device.world.game = Game::new(setup);
        device.map = unstable();
    });
    assert_eq!(result, Ok(()), "{name}");
    let rows = edges(&device.world);
    let entries = entries(&rows);
    assert_eq!(entries.len(), 2, "{name}");
    let round0 = reference(&script(route), "round0", tv);
    let formal = reference(&script(route), "formal", tv);
    // 推摇杆之前是一次 B。站定后先等着学参照，这段用时不计入固定耗时，所以走路和触发前各比一段。
    let begin = entries[0] - 2;
    let ends = |i: &usize| *i > 24 && ["X", "Y"].contains(&&*round0[*i].1);
    let walked = (0..round0.len()).find(ends).unwrap();
    for range in [0..walked, walked..round0.len()] {
        let own = &rows[begin + range.start..begin + range.end];
        assert_eq!(fixed(own, &[]), fixed(&round0[range], &[]), "{name} 测量轮");
    }
    let first = &results(&device.world)[0];
    let extra = first["actualF2Ms"].as_i64().unwrap() - first["f2Ms"].as_i64().unwrap();
    let menu = first["executed"]["menu"] == true;
    assert_eq!(extra, if menu { 1100 } else { 0 }, "{name} 固定耗时");
    let executed = &results(&device.world)[0]["executed"];
    let ticks = |field: &str| executed[field].as_u64().unwrap();
    // 电视的等待从打开后的第一次 B 起，即背包里按 RIGHT、两次 A 之后。
    let bag = (0..round0.len()).rfind(|&i| round0[i].1 == "RIGHT" && tv == "tv");
    let watched = bag.map_or(usize::MAX, |at| at + 5);
    let begin = entries[1] - 2;
    // 触发和出场两键之后是抓捕菜单，投一球是 LEFT、UP、A 三键。先丢诱饵的种类多一键 RIGHT，
    // 对照数据只录了投球，各类顺序另有用例核对。
    let sent = round0.len() + 4;
    let thrown = sent + 6;
    let bait = device.world.game.safari_acts() == "/T";
    let extra = if bait { 2 } else { 0 };
    assert_eq!(
        fixed(
            &rows[begin..begin + sent],
            &[
                (watched, ticks("tv") * 100 / 6),
                (round0.len(), ticks("f2") * 100 / 12)
            ]
        ),
        fixed(&formal[..sent], &[(round0.len(), 3000)]),
        "{name} 正式轮"
    );
    if !bait {
        let own = &rows[begin + sent..begin + thrown];
        assert_eq!(
            fixed(own, &[]),
            fixed(&formal[sent..thrown], &[]),
            "{name} 投球"
        );
    }
    let own = &rows[begin + thrown + extra..begin + formal.len() + extra];
    assert_eq!(
        fixed(own, &[]),
        fixed(&formal[thrown..], &[]),
        "{name} 抓到之后"
    );
    device.world
}

// SPEC-FRLG：两个版本、两种主机的 64 行都跑完整条流程，看不看电视各一次。按键时刻与对照数据一致，
// 反查结果包含真实的那一只。
#[test]
fn every_row_follows_the_script_and_finds_the_true_individual() {
    let mut random = Random(43);
    let mut unique = 0;
    for (route, _, location) in routes() {
        for (name, tv) in [("single", "no_tv"), ("single_tv", "tv")] {
            let mut case = outing(name, route);
            let seed = u16::from_str_radix(case.seed, 16).unwrap();
            let method = [1, 2, 4][random.below(3) as usize];
            let (advances, mon) = loop {
                let at = case.advances as u32 + random.below(180) as u32 - 90;
                let mon = wild((route, location), seed, at, method);
                if shiny(mon.pid, case.tsv) == 0 {
                    break (at, mon);
                }
            };
            case.setup.encounters = vec![mon.encounter()];
            case.setup.candies = 100;
            let job = job_at(&case, route, mon.species);
            let world = matches_the_script(case, &job, tv);
            let result = &results(&world)[0];
            let candidates = result["candidates"].as_array().unwrap();
            assert!(
                candidates.iter().any(|hit| hit["advances"] == advances
                    && hit["seed"] == json!(format!("{seed:04X}"))
                    && hit["ivs"] == json!(mon.ivs)
                    && hit["method"] == 100 + method),
                "{} {location} {tv} {advances} 方法 {method}：{result}",
                route.game
            );
            unique += usize::from(candidates.len() == 1);
        }
    }
    assert!(unique > 30, "多数场次应当唯一：{unique}");
}

// Issue #43：走到触发点后重新学一张参照，只在第 0 轮，用时不计入固定耗时。
// 看完电视和抓完返回都与它比对，不与园外的参照比。
#[test]
fn the_spot_is_learned_once_and_used_for_every_return() {
    for route in samples() {
        for name in ["single", "single_tv", "continuous_tv"] {
            let mut case = outing(name, route);
            let job = with_wilds(&mut case, route, &[60, 24, 6]);
            // 最后一只留给闪光停机，运行才会自然结束。
            if name == "continuous_tv" {
                case.setup.encounters[2].ending = Ending::SpriteShiny;
            }
            let (result, device) = play(case, &job, |_| {});
            assert_eq!(result, Ok(()), "{} {name}", script(route));
            let notes = device.world.trace.iter();
            let learned = notes.filter(|(_, text)| text.contains("触发点：已学到"));
            assert_eq!(learned.count(), 1, "{name}");
            for result in results(&device.world) {
                let menu = result["executed"]["menu"] == true;
                let extra =
                    result["actualF2Ms"].as_i64().unwrap() - result["f2Ms"].as_i64().unwrap();
                assert_eq!(
                    extra,
                    if menu { 1104 } else { 0 },
                    "{} {name}",
                    script(route)
                );
            }
            // 认到地图就停，不按满 22 次 B。
            let keys = downs(&device.world);
            let ball = (1..keys.len()).find(|&i| keys[i].1 == "LEFT" && keys[i - 1].1 == "A");
            let ball = ball.unwrap();
            let end = keys[ball..].iter().position(|(_, key)| key == "X").unwrap();
            let keys = &keys[..ball + end];
            let closing = keys[ball..].iter().filter(|(_, key)| key == "B").count();
            assert!(closing < 22, "{closing}");
        }
    }
}

// 附录 A.6：四类顺序按实际遇到的种类选，最后一步抓到。每一步都先回到左上，间隔与对照数据一致。
#[test]
fn the_catching_order_follows_the_species_met() {
    let groups: [(&str, &[u16], &str); 4] = [
        (
            "rare",
            &[113, 115, 123, 127, 128, 148],
            "TTLLLTLLTLLLTLLTLLLTLLTLLLTLLTLLLTLLTLLLLRL",
        ),
        (
            "dratini",
            &[147],
            "TTLLTLLLTLLTLLTLLTLLLTLLTLLTLLTLLLTLLTLLLLRL",
        ),
        (
            "uncommon",
            &[47, 49, 119],
            "TTLLTLLLTLLTLLTLLLTLLTLLTLLLTLLTLLTLLLTLLRLL",
        ),
        (
            "default",
            &[29, 32, 48, 60, 129],
            "LLLLLLLLLLLLLLLLLLLLLLLLLLLLLL",
        ),
    ];
    // 目标始终是同一种，遇到的种类不同，说明不是按目标选。
    let route = find("fr_nx2", "Grass", AREAS[0]);
    for (file, species, order) in groups {
        let expected = reference(&format!("safari_capture_{file}"), "subflow", "no_tv");
        for &id in species {
            let mut case = outing("single", route);
            case.mode = "连续校准";
            let job = with_wilds(&mut case, route, &[60, 24]);
            case.setup.encounters[0].species = id;
            case.setup.encounters[0].ending = Ending::Caught;
            // 第二只留给闪光停机，运行才会自然结束。
            case.setup.encounters[1].ending = Ending::SpriteShiny;
            fates(&mut case, &[(usize::MAX, Scene::Caught)]);
            let (result, device) = play(case, &job, |device| {
                device.world.write_ms = 0;
                device.world.read_ms = 0;
            });
            assert_eq!(result, Ok(()), "{file} {id}");
            assert_eq!(device.world.game.safari_acts(), format!("/{order}"), "{id}");
            assert_eq!(voids(&device.world), 1, "{file} {id}");
            let rows = edges(&device.world);
            let len = expected.iter().position(|(_, key, _)| key == "B").unwrap();
            // 走路的 LEFT 前面是 B，出场的 A 之后才是抓捕。球投完就按 HOME 重开。
            let own = (1..rows.len()).find(|&i| rows[i].1 == "LEFT" && rows[i - 1].1 == "A");
            let own = &rows[own.unwrap()..];
            assert_eq!(own[len].1, "HOME", "{file} {id}");
            // 等画面的时间不同，每一步各自从 LEFT 起比。
            let split = |rows: &[Edge]| -> Vec<Vec<Edge>> {
                let starts: Vec<_> = (0..rows.len())
                    .filter(|&i| rows[i].1 == "LEFT" && rows[i].2)
                    .chain([rows.len()])
                    .collect();
                starts
                    .windows(2)
                    .map(|pair| fixed(&rows[pair[0]..pair[1]], &[]))
                    .collect()
            };
            assert_eq!(split(&own[..len]), split(&expected[..len]), "{file} {id}");
        }
    }
}

/// 数得清的一场：第几个动作之后是什么结果。
fn one(route: &'static Route, mode: &'static str, fate: (usize, Scene)) -> (Case, Job) {
    let mut case = outing("single", route);
    case.mode = mode;
    let job = with_wilds(&mut case, route, &[60]);
    fates(&mut case, &[fate]);
    (case, job)
}

// 验收：抓到、没抓到、逃跑三种分支。单轮和复测一次不自行多开一轮，报告原因后结束。
#[test]
fn caught_missed_and_fled_each_take_their_own_branch() {
    for route in samples() {
        for mode in ["单轮", "复测一次"] {
            for at in [0, 1, 7, 29] {
                let (case, job) = one(route, mode, (at, Scene::Fled));
                let (result, device) = play(case, &job, |_| {});
                assert_eq!(result, Err("对方逃跑，本轮作废".into()), "{mode} {at}");
                assert_eq!(device.world.game.safari_acts().len(), at + 2);
                // 附录 A.2：先等 500，再按一次 B 关掉提示。
                assert_eq!(downs(&device.world).last().unwrap().1, "B");
                assert_eq!(homes(&device.world), 0);
                assert!(results(&device.world).is_empty());
            }
            let (case, job) = one(route, mode, (usize::MAX, Scene::Caught));
            let (result, device) = play(case, &job, |_| {});
            assert_eq!(result, Err("球用完仍没有抓到，本轮作废".into()), "{mode}");
            let acts = device.world.game.safari_acts();
            assert_eq!(acts.matches('L').count(), 30, "{acts}");
            assert!(results(&device.world).is_empty());
        }
        for at in [0, 3, 28] {
            let (case, job) = one(route, "单轮", (at, Scene::Caught));
            let (result, device) = play(case, &job, |_| {});
            assert_eq!(result, Ok(()), "{at}");
            assert_eq!(results(&device.world).len(), 1);
            assert_eq!(voids(&device.world), 0);
        }
    }
}

// 逃跑的按键与对照数据一致：LEFT、UP、A，看到提示后等 500 再按 B，之后至少 5000 才重开。
#[test]
fn fleeing_closes_the_message_like_the_script() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    let mut case = outing("continuous", route);
    let job = with_wilds(&mut case, route, &[60, 24]);
    case.setup.encounters[1].ending = Ending::SpriteShiny;
    fates(&mut case, &[(0, Scene::Fled)]);
    let (result, device) = play(case, &job, |device| {
        device.world.write_ms = 0;
        device.world.read_ms = 0;
    });
    assert_eq!(result, Ok(()));
    let expected = reference("safari_capture_escape", "subflow", "no_tv");
    let rows = edges(&device.world);
    let left = |i: &usize| rows[*i].1 == "LEFT" && rows[*i].2;
    // 走路也有 LEFT，抓捕的 LEFT 后面紧跟 UP、A。
    let at = (0..rows.len()).filter(left).find(|&i| rows[i + 4].1 == "A");
    let own = &rows[at.unwrap()..];
    assert_eq!(fixed(&own[..6], &[]), fixed(&expected[..6], &[]));
    assert_eq!(own[6].1, "B");
    // 投球后等 1500，提示至少看 100，再等 500。
    let waited = own[6].0 - own[5].0;
    assert!((2100..8000).contains(&waited), "{waited}");
    let shown = own[4].0 + 5200;
    assert!(own[6].0 >= shown + 600, "看到提示后没有等满 500");
    assert_eq!(own[7].0 - own[6].0, expected[7].0 - expected[6].0);
    assert_eq!(own[8].1, "HOME");
    assert_eq!(own[8].0 - own[7].0, 5000);
}

// SPEC-FRLG：作废的轮次不写结果，不动校正历史、连续计数和遭遇耗时。在任意位置插入任意多次作废，
// 写出的各轮结果和没有作废时相同。没有隐藏的次数上限。
#[test]
fn voided_rounds_leave_no_trace_in_the_calibration() {
    let drifts = [60, 24, -12, 6];
    let route = find("fr_nx2", "Grass", AREAS[0]);
    for name in ["continuous", "continuous_tv"] {
        let run = |misses: &[usize]| {
            let mut case = outing(name, route);
            let job = with_wilds(&mut case, route, &drifts);
            let mut random = Random(misses.len() as u64);
            let (mut mons, mut ends) = (Vec::new(), Vec::new());
            for (index, mon) in case.setup.encounters.iter().enumerate() {
                for _ in 0..misses.get(index).copied().unwrap_or(0) {
                    mons.push(*mon);
                    let at = random.below(9) as usize;
                    ends.push([(at, Scene::Fled), (usize::MAX, Scene::Caught)][at % 2]);
                }
                mons.push(*mon);
                ends.push((0, Scene::Caught));
            }
            // 最后一只留给闪光停机，运行才会自然结束。
            mons.last_mut().unwrap().ending = Ending::SpriteShiny;
            case.setup.encounters = mons;
            fates(&mut case, &ends);
            let (result, device) = play(case, &job, |device| device.world.read_ms = 0);
            assert_eq!(result, Ok(()));
            assert_eq!(voids(&device.world), misses.iter().sum::<usize>());
            results(&device.world)
        };
        let expected = run(&[]);
        assert_eq!(expected.len(), 3);
        assert_ne!(expected[0]["executed"], expected[2]["executed"], "要有校正");
        for misses in [vec![1], vec![0, 5, 0, 2], vec![25, 0, 25, 1]] {
            let mut actual = run(&misses);
            for (actual, expected) in actual.iter_mut().zip(&expected) {
                // 实耗随采集相位有几毫秒出入，其余字段都由计划决定。
                for field in [
                    "actualF1Ms",
                    "actualF2Ms",
                    "actualOverheadMs",
                    "searchUs",
                    "encounterNameMs",
                    "previousOrdinaryMs",
                ] {
                    assert_eq!(actual[field].is_null(), expected[field].is_null());
                    actual[field] = expected[field].clone();
                }
            }
            assert_eq!(actual, expected, "{misses:?}");
        }
    }
}

// SPEC-FRLG：遇到闪光时停机，不投球、不丢诱饵和石头，也不按 HOME。精灵图、时差和能力页三处都算。
#[test]
fn a_shiny_is_never_thrown_at_or_closed() {
    for route in samples() {
        for name in ["continuous", "continuous_tv"] {
            for (ending, acts) in [
                (Ending::SpriteShiny, 0),
                (Ending::LateShiny, 0),
                // 能力页要抓到才看得见，第一步就抓到。
                (Ending::SummaryShiny, 1),
            ] {
                let mut case = outing(name, route);
                let job = with_wilds(&mut case, route, &[60]);
                case.setup.encounters[0].ending = ending;
                // 真投了球也不会抓到，判闪失效时会一直作废重来，由停止时刻结束并失败。
                if ending != Ending::SummaryShiny {
                    fates(&mut case, &[(0, Scene::Fled)]);
                }
                let (result, device) = play(case, &job, |_| {});
                let context = format!("{} {name} {ending:?}", script(route));
                assert_eq!(result, Ok(()), "{context}");
                let done = device.world.game.safari_acts().replace('/', "");
                assert_eq!(done.len(), acts, "{context} {done}");
                assert_eq!(homes(&device.world), 0, "{context}");
                assert_eq!(voids(&device.world), 0, "{context}");
                assert!(results(&device.world).is_empty(), "{context}");
            }
        }
    }
}

// SPEC-FRLG：闪光与否不能确定时停机并保留现场，不投球、不作废、不按 HOME：
// 名称和精灵图一直认不出，文字很晚才出现，或第一次出现菜单之前战斗就结束了。
#[test]
fn an_unjudged_encounter_is_never_closed() {
    for route in samples() {
        for (ending, unread, late_ms) in [
            (Ending::Caught, true, 0),
            (Ending::SpriteShiny, true, 0),
            (Ending::Fainted, false, 0),
            (Ending::SpriteShiny, false, 2000),
            (Ending::SpriteShiny, false, 7000),
            (Ending::SpriteShiny, false, 11_000),
            (Ending::SpriteShiny, false, 16_000),
            (Ending::SpriteShiny, false, 60_000),
            (Ending::LateShiny, false, 7000),
            (Ending::LateShiny, false, 60_000),
        ] {
            let mut case = outing("continuous", route);
            let job = with_wilds(&mut case, route, &[60]);
            case.setup.encounters[0].ending = ending;
            case.setup.late_ms = late_ms;
            fates(&mut case, &[(0, Scene::Fled)]);
            let (result, device) = play(case, &job, |device| device.unread = unread);
            let context = format!(
                "{} {ending:?} {unread} {late_ms}：{result:?}",
                script(route)
            );
            // 赶在期限内认出闪光的正常停机，其余报错停机。都不能是手动停止。
            assert!(result != Err(STOPPED.into()), "{context}");
            if ending == Ending::Fainted {
                let reason = "判闪还没有完成，战斗已结束，已保留当前画面";
                assert_eq!(result, Err(reason.into()), "{context}");
            }
            let judged = matches!(ending, Ending::SpriteShiny | Ending::LateShiny);
            assert!(result.is_err() || judged, "{context}");
            let acts = device.world.game.safari_acts();
            assert!(["", "/"].contains(&acts), "{context} {acts}");
            assert_eq!(homes(&device.world), 0, "{context}");
            assert_eq!(voids(&device.world), 0, "{context}");
        }
    }
}

/// 选了声音来源之后本轮会听到什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hearing {
    /// 没有选声音来源。
    Off,
    /// 到原定出场时刻录音已经断过，出场键不推迟。
    Broken,
    /// 听清，没有出闪音效。
    Clean,
    /// 出闪音效。
    Chime,
    /// 整段静音，到原定出场时刻就能认定，出场键不推迟。
    Muted,
    /// 刚过原定出场时刻录音就断，出场键已经推迟。
    BreakAfter,
    /// 出场键推迟之后，快听完时录音才断。
    LateBreak,
}

// SPEC-FRLG（#26 第 3 条）：作废重开之前，精灵图之外还要有声音或时差排除过闪光。
// 没选来源、录音早已断开或一直静音时时差照用，听清没听到时声音已判过，四种都按现有规则重开。
// 出场键推迟之后才没听清，两道都没有结论，没抓到或逃跑时停机保留现场，不按 B，也不按 HOME。听到则一球不投。
#[test]
fn a_void_round_needs_a_verdict_from_the_sound_or_the_timing() {
    use Hearing::*;
    for route in samples() {
        for (at, fate) in [
            (0, Scene::Fled),
            (3, Scene::Fled),
            (usize::MAX, Scene::Fled),
        ] {
            for lag in [0, 300, 1600] {
                let run = |mode: &'static str, sounds: Vec<(u64, u64, Sound)>, off: bool| {
                    let mut case = outing("continuous", route);
                    case.mode = mode;
                    // 附录 B.2 的实测时刻，名字比原定出场早不到 2.2 秒，出场键才会推迟。
                    case.setup.scent_ms = 9400;
                    let job = with_wilds(&mut case, route, &[60]);
                    let last = Encounter {
                        ending: Ending::SpriteShiny,
                        ..case.setup.encounters[0]
                    };
                    case.setup.encounters.push(last);
                    fates(&mut case, &[(at, fate)]);
                    play(case, &job, |device| {
                        device.sound_lag = (!off).then_some(lag);
                        device.world.sounds = sounds;
                    })
                };
                // 单轮跑一次，只为取得这一轮的窗口和原定的出场时刻。静音时出场键不推迟。
                let (_, probe) = run("单轮", vec![(0, u64::MAX, Sound::Silent)], false);
                let (from, until) = probe.window.unwrap();
                let planned = downs(&probe.world)
                    .into_iter()
                    .find(|row| row.0 > from)
                    .unwrap()
                    .0;
                assert!(planned + 100 < until, "{} 出场键应当推迟", script(route));
                for hearing in [Off, Broken, Clean, Muted, Chime, BreakAfter, LateBreak] {
                    let sounds = match hearing {
                        Off | Clean => vec![],
                        Broken => vec![(from + 100, from + 200, Sound::Lost)],
                        Chime => vec![(until - 1800, until - 1030, Sound::Shiny)],
                        BreakAfter => vec![(planned + 30, planned + 60, Sound::Lost)],
                        LateBreak => vec![(until - 40, until - 20, Sound::Lost)],
                        Muted => vec![(from, until, Sound::Silent)],
                    };
                    let (result, device) = run("连续校准", sounds, hearing == Off);
                    let acts = device.world.game.safari_acts();
                    let context =
                        format!("{} {at} {lag} {hearing:?} {acts} {result:?}", script(route));
                    let trips = entries(&edges(&device.world)).len();
                    match hearing {
                        Off | Broken | Clean | Muted => {
                            assert_eq!(result, Ok(()), "{context}");
                            assert_eq!((voids(&device.world), trips), (1, 3), "{context}");
                        }
                        Chime => {
                            assert_eq!(result, Ok(()), "{context}");
                            assert!(!acts.contains('L') && !acts.contains('T'), "{context}");
                            assert_eq!((voids(&device.world), trips), (0, 2), "{context}");
                        }
                        BreakAfter | LateBreak => {
                            let reason = "没有抓到，声音没听清，时差也看不出来，不能排除闪光，已保留当前画面";
                            assert_eq!(result, Err(reason.into()), "{context}");
                            assert_eq!((voids(&device.world), trips), (0, 2), "{context}");
                            // 最后一键是投球的 A，提示还留在画面上。
                            assert_eq!(downs(&device.world).last().unwrap().1, "A", "{context}");
                        }
                    }
                    assert_eq!(homes(&device.world), 0, "{context}");
                }
            }
        }
    }
}

// SPEC-FRLG：声音没有结论不影响抓到的一轮，能力页仍会判闪。抓到后照常读能力，结果里写明没听清。
#[test]
fn a_catch_with_an_unclear_sound_is_still_read() {
    for route in samples() {
        let mut case = outing("single", route);
        case.setup.scent_ms = 9400;
        let job = with_wilds(&mut case, route, &[60]);
        let (result, device) = play(case, &job, |device| {
            device.sound_lag = Some(0);
            device.world.sounds = vec![(0, u64::MAX, Sound::Silent)];
        });
        assert_eq!(result, Ok(()), "{}", script(route));
        let result = &results(&device.world)[0];
        assert_eq!(result["sound"]["result"], "unclear");
    }
}

// SPEC-FRLG：第一次出现菜单之前战斗就结束时，先把声音听完。听到按出闪停机，否则照旧报告判闪没有完成。
#[test]
fn a_battle_ending_before_the_menu_still_hears_the_chime() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    let run = |lag, chime: Option<u64>| {
        let mut case = outing("continuous", route);
        case.setup.scent_ms = 9400;
        let job = with_wilds(&mut case, route, &[60]);
        case.setup.encounters[0].ending = Ending::Fainted;
        play(case, &job, |device| {
            device.sound_lag = Some(lag);
            let shiny = chime.map(|until| (until - 1800, until - 1030, Sound::Shiny));
            device.world.sounds = shiny.into_iter().collect();
        })
    };
    for lag in [0, 300, 1600, 20_000] {
        let (result, device) = run(lag, None);
        let reason = "判闪还没有完成，战斗已结束，已保留当前画面";
        assert_eq!(result, Err(reason.into()), "{lag}");
        let (result, device) = run(lag, Some(device.window.unwrap().1));
        assert_eq!(result, Ok(()), "{lag}");
        assert_eq!(homes(&device.world), 0, "{lag}");
    }
}

// 投球前重新取帧复核。菜单已经消失时停下，不能把投球的按键发到别的画面，也不能当作没抓到。
#[test]
fn throwing_needs_the_menu_on_a_fresh_frame() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    for scene in [Scene::Black, Scene::HpWithoutMenu, Scene::Fled] {
        let (case, job) = one(route, "连续校准", (0, Scene::Fled));
        let (result, device) = play(case, &job, |device| device.on_recheck = Some(scene));
        assert_eq!(result, Err("请确认抓捕菜单".into()), "{scene:?}");
        assert_eq!(downs(&device.world).last().unwrap().1, "A", "{scene:?}");
        assert_eq!(homes(&device.world), 0, "{scene:?}");
    }
}

// SPEC-FRLG：投球结果认不出时停机，不能当作没抓到。
#[test]
fn an_unknown_result_stops_the_run() {
    for at in [0, 4, 29] {
        let route = find("fr_nx2", "Grass", AREAS[0]);
        let (mut case, job) = one(route, "连续校准", (at, Scene::Fainted));
        // 只投球的那一类，第 30 步就是最后一球。
        case.setup.encounters[0].species = 29;
        let (result, device) = play(case, &job, |_| {});
        assert_eq!(result, Err("等待投球结果超时".into()), "{at}");
        assert_eq!(homes(&device.world), 0);
        assert_eq!(voids(&device.world), 0);
    }
}

// SPEC-FRLG：走路途中跳出的野生宝可梦还没有判闪。不论在第几格遇到、文字认不认得出，
// 都不对它投球，也不按 HOME，停机保留现场。
#[test]
fn an_ambush_on_the_way_is_never_thrown_at_or_closed() {
    for route in samples() {
        let rod = route.kind == Kind::Safari { rod: true };
        for name in ["continuous", "continuous_tv"] {
            for (trip, late_ms) in [
                (0, 0),
                (0, 900),
                (0, 4000),
                (0, 60_000),
                (1, 0),
                (1, 4000),
                (1, 60_000),
            ] {
                for step in 1..=17 {
                    let mut case = outing(name, route);
                    let job = with_wilds(&mut case, route, &[60]);
                    let ending = Ending::SpriteShiny;
                    case.setup.encounters[0].ending = ending;
                    case.setup.late_ms = late_ms;
                    case.setup.safari.as_mut().unwrap().ambush = Some((trip, step));
                    fates(&mut case, &[(0, Scene::Fled)]);
                    let (result, device) = play(case, &job, |_| {});
                    let total = if route.target.place().1 == Some(AREAS[0]) && !rod {
                        5
                    } else {
                        17
                    };
                    let context = format!("{} {name} {trip} {late_ms} {step}", script(route));
                    if step > total {
                        // 走不到那么远，照常判闪。文字一直不出现的在别的用例核对。
                        assert_eq!(result.is_ok(), late_ms < 60_000, "{context}");
                        continue;
                    }
                    assert!(result.is_err(), "{context}");
                    assert_ne!(result, Err(STOPPED.into()), "{context}");
                    let acts = device.world.game.safari_acts();
                    assert!(!acts.contains(['L', 'T', 'R', 'X']), "{context} {acts}");
                    // 遇到的那一趟之后没有再入园。
                    assert_eq!(entries(&edges(&device.world)).len(), trip + 1, "{context}");
                    assert_eq!(homes(&device.world), 0, "{context}");
                }
            }
        }
    }
}

// SPEC-FRLG：狩猎地带没咬钩也会作废重开。认到提示才算确认没有在战斗，提示一直认不出时还要能打开主菜单。
#[test]
fn a_void_cast_is_confirmed_before_restarting() {
    let route = find("fr_nx2", "SuperRod", AREAS[2]);
    for (name, bite, last) in [
        ("continuous", Bite::Nothing(6000), "Y"),
        ("continuous_tv", Bite::Nothing(6000), "Y"),
        // 到目标帧还没有咬钩，等提示出现才重开。
        ("continuous_tv", Bite::Hooked(12_000), "Y"),
    ] {
        let mut case = outing(name, route);
        let job = with_wilds(&mut case, route, &[60, 24]);
        case.setup.encounters[1].ending = Ending::SpriteShiny;
        case.setup.bites = vec![bite, bite, bite, Bite::Hooked(6000)];
        let (result, device) = play(case, &job, |_| {});
        assert_eq!(result, Ok(()), "{name} {bite:?}");
        assert_eq!(voids(&device.world), 2, "{name} {bite:?}");
        let keys = downs(&device.world);
        for pair in keys.windows(2).filter(|pair| pair[1].1 == "HOME").skip(2) {
            assert!([last, "A", "RIGHT"].contains(&&*pair[0].1), "{pair:?}");
        }
    }
    // 站在触发点却一直没有提示，画面停在抛竿，也打不开菜单：停机，不重开。
    let mut case = outing("continuous", route);
    let job = with_wilds(&mut case, route, &[60]);
    case.setup.bites = vec![Bite::Hooked(6000), Bite::Never];
    let (result, device) = play(case, &job, |_| {});
    let error = result.unwrap_err();
    assert!(error.contains("没有确认仍在地图上"), "{error}");
    assert_eq!(homes(&device.world), 0);
}

// SPEC-FRLG：上水要连按 5 次 A，A 会关掉遇敌的文字，再按就投出球。识图多慢、文字认不认得出、什么时候出现，
// 都不能对途中遇到的闪光投球，也不能按 HOME。
#[test]
fn surfing_never_throws_at_an_ambush_however_slow_the_recognition_is() {
    let words: &[&str] = &["野生出现", "时差检测"];
    for area in [AREAS[2], AREAS[3]] {
        let route = find("fr_nx2", "Grass", area);
        for read in [3, 100, 150, 170, 200, 250, 300, 450] {
            for mute in [&[], words] {
                for step in [9, 13, 15, 16, 17] {
                    for late_ms in (0..3000).step_by(230) {
                        let mut case = outing("continuous", route);
                        case.setup.buffer_ms = 5000;
                        let job = with_wilds(&mut case, route, &[60]);
                        case.setup.encounters[0].ending = Ending::SpriteShiny;
                        case.setup.late_ms = late_ms;
                        case.setup.safari.as_mut().unwrap().ambush = Some((0, step));
                        fates(&mut case, &[(0, Scene::Fled)]);
                        let (result, device) = play(case, &job, |device| {
                            device.world.read_ms = read;
                            device.mute = mute;
                        });
                        let context = format!("{area} {read} {mute:?} {step} {late_ms}");
                        assert!(result.is_err(), "{context}");
                        assert_ne!(result, Err(STOPPED.into()), "{context}");
                        let acts = device.world.game.safari_acts();
                        assert!(!acts.contains(['L', 'T', 'R', 'X']), "{context} {acts}");
                        assert_eq!(homes(&device.world), 0, "{context}");
                    }
                }
            }
        }
    }
}

/// 北区和西区走到水边附近遇到闪光时的一场。一趟只遇敌一次，后面不会再遇到别的把继续走完盖住。
struct Shore {
    menu_ms: u64,
    read: u64,
    mute: &'static [&'static str],
    trip: usize,
    step: i32,
    late_ms: u64,
    /// 投球后菜单残留、按 B 后结果文字残留的毫秒数。
    linger: (u64, u64),
    /// 误投后的结局、多久出现，以及抓到后按几次 B 回到地图。
    fate: (Scene, u64, u8),
}

impl Shore {
    fn play(&self, route: &'static Route) -> (Result<(), String>, Virtual) {
        self.play_with(route, |_| {})
    }

    fn play_with(
        &self,
        route: &'static Route,
        edit: impl FnOnce(&mut Virtual),
    ) -> (Result<(), String>, Virtual) {
        let mut case = outing("continuous", route);
        case.setup.buffer_ms = 5000;
        let job = with_wilds(&mut case, route, &[60]);
        case.setup.encounters[0].ending = Ending::SpriteShiny;
        case.setup.late_ms = self.late_ms;
        let safari = case.setup.safari.as_mut().unwrap();
        safari.ambush = Some((self.trip, self.step));
        safari.menu_ms = self.menu_ms;
        safari.menu_linger_ms = Some(self.linger.0);
        safari.text_linger_ms = Some(self.linger.1);
        safari.once = true;
        let (scene, result_ms, closes) = self.fate;
        (safari.result_ms, safari.closes) = (result_ms, closes);
        fates(&mut case, &[(0, scene)]);
        play(case, &job, |device| {
            device.world.read_ms = self.read;
            device.mute = self.mute;
            edit(device);
        })
    }
}

const WORDS: &[&str] = &["野生出现", "时差检测"];
const STEPS: [(usize, i32); 4] = [(0, 15), (0, 17), (1, 9), (1, 17)];

// SPEC-FRLG：已知限制。上水的按键与对照脚本一致，不另外确认还在地图上。从关掉遇敌文字的那次按 A 算起，
// 菜单在 400 ms 以内出现时一定不投球，更晚时仍可能投出一球。真机上的间隔没有实测过，放行北区和西区之前要先量。
#[test]
fn known_limit_surfing_is_only_safe_when_the_battle_menu_appears_within_400_ms() {
    for area in [AREAS[2], AREAS[3]] {
        let route = find("fr_nx2", "Grass", area);
        for menu_ms in [300, 350, 390, 400] {
            for read in [3, 9, 15, 18, 24, 30, 60, 150, 300] {
                for mute in [&[], WORDS] {
                    for (trip, step) in STEPS {
                        for late_ms in (0..3000).step_by(370) {
                            let fate = (Scene::Fled, 5200, 0);
                            let shore = Shore {
                                menu_ms,
                                read,
                                mute,
                                trip,
                                step,
                                late_ms,
                                linger: (30, 30),
                                fate,
                            };
                            let (result, device) = shore.play(route);
                            let context =
                                format!("{area} {menu_ms} {read} {mute:?} {trip} {step} {late_ms}");
                            assert!(result.is_err(), "{context}");
                            assert_ne!(result, Err(STOPPED.into()), "{context}");
                            let acts = device.world.game.safari_acts();
                            assert!(!acts.contains(['L', 'T', 'R', 'X']), "{context} {acts}");
                            assert_eq!(homes(&device.world), 0, "{context}");
                            assert_eq!(entries(&edges(&device.world)).len(), trip + 1);
                        }
                    }
                }
            }
        }
    }
}

/// 误投之后各种结局的统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Stray {
    /// 投了球的场数，下面几项应当都是 0。
    thrown: usize,
    /// 按了 HOME，把没判过闪的宝可梦丢掉。
    home: usize,
    /// 按了触发键。
    trigger: usize,
    /// 投了第二球。
    again: usize,
    /// 停下时没有说明已保留画面。
    silent: usize,
}

impl Stray {
    /// 记下第 `trip` 趟途中遇敌的一场，没有投球的不计。
    fn add(&mut self, trip: usize, result: Result<(), String>, device: &Virtual) {
        let acts = device.world.game.safari_acts();
        let first = acts.split('/').nth(1).unwrap_or("");
        if first.is_empty() {
            return;
        }
        let rows = edges(&device.world);
        let walk = &rows[entries(&rows)[trip]..];
        // 入园 9 次、上水 5 次之外的 A 只会是开菜单和触发键。
        let keys = walk.iter().filter(|(_, key, down)| key == "A" && *down);
        self.thrown += 1;
        self.home += usize::from(walk.iter().any(|(_, key, _)| key == "HOME"));
        self.trigger += usize::from(keys.count() > 9 + 5);
        self.again += usize::from(first.len() > 1);
        let reason = result.err().unwrap_or_default();
        self.silent += usize::from(!reason.contains("已保留当前画面"));
    }
}

// 菜单来得晚的各场，返回误投五种结局各自的统计。`linger` 是菜单和结果文字的残留。
fn stray(area: &str, linger: (u64, u64)) -> [Stray; 5] {
    let route = find("fr_nx2", "Grass", area);
    let fates = [
        (Scene::Fled, 0),
        (Scene::Caught, 1),
        (Scene::Caught, 2),
        (Scene::Caught, 3),
        (Scene::ReadyWithoutHp, 0),
    ];
    let menus = [
        410, 450, 500, 550, 600, 700, 800, 1000, 1250, 1400, 1500, 1800, 2200, 3000,
    ];
    let mut table = [Stray::default(); 5];
    let mut runs = 0;
    for menu_ms in menus {
        for read in [3, 18, 60, 150, 300] {
            for mute in [&[], WORDS] {
                for (trip, step) in STEPS {
                    for late_ms in (0..3000).step_by(740) {
                        // 结局轮流取，出现的时刻错开，落在走路的不同位置。
                        let kind = (runs + runs / fates.len()) % fates.len();
                        let (scene, closes) = fates[kind];
                        let fate = (scene, 3000 + (runs as u64 * 137) % 6000, closes);
                        runs += 1;
                        let shore = Shore {
                            menu_ms,
                            read,
                            mute,
                            trip,
                            step,
                            late_ms,
                            linger,
                            fate,
                        };
                        let (result, device) = shore.play(route);
                        table[kind].add(trip, result, &device);
                    }
                }
            }
        }
    }
    table
}

// SPEC-FRLG：菜单来得晚而误投了一球之后，不论逃跑、抓到还是没抓到，都要停机保留现场，不按 HOME、不按触发键，
// 也不再投第二球。对方还没有判过闪，抓到后重开会把它丢掉。菜单残留多久都一样，不能靠它停下。
#[test]
fn a_stray_ball_while_surfing_always_stops_the_run() {
    let cells = [AREAS[2], AREAS[3]].map(|area| [0, 30, 60, 100].map(|menu| (area, menu)));
    // 各格互不相关，分到几个线程只为省时间。
    let tables: Vec<_> = std::thread::scope(|scope| {
        let workers = cells.map(|row| {
            scope.spawn(move || row.map(|(area, menu)| (menu, stray(area, (menu, 34)))))
        });
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    });
    for (menu, table) in tables {
        for row in table {
            // 五种结局都要真的误投过。
            assert!(row.thrown > 10, "{menu} {table:?}");
            let expected = Stray {
                thrown: row.thrown,
                ..Stray::default()
            };
            assert_eq!(row, expected, "{menu} {table:?}");
        }
    }
}

// 误投后的结果逐 15 ms 错开出现的时刻，抓到后按一次 B 就回到地图。`text` 是按 B 后结果文字的残留。
fn stray_results(area: &str, text: u64) -> Stray {
    let route = find("fr_nx2", "Grass", area);
    let mut row = Stray::default();
    for read in [60, 300] {
        for (trip, step) in [(0, 17), (1, 17)] {
            let shore = |late_ms, result_ms| Shore {
                menu_ms: 600,
                read,
                mute: WORDS,
                trip,
                step,
                late_ms,
                linger: (0, text),
                fate: (Scene::Caught, result_ms, 1),
            };
            let throws = |late_ms: &u64| {
                let (_, device) = shore(*late_ms, 5200).play(route);
                device.world.game.safari_acts().contains('L')
            };
            let late_ms = (0..3000).step_by(50).find(throws).unwrap();
            for result_ms in (3000..9000).step_by(15) {
                let (result, device) = shore(late_ms, result_ms).play(route);
                row.add(trip, result, &device);
            }
        }
    }
    row
}

// SPEC-FRLG：没抓到时先出现挣脱的提示，四种各自都能让流程停下，并说明可能已经投过球。
// 之后菜单还会再出现，所以要看停机的原因。
#[test]
fn each_shake_label_stops_the_walk_on_its_own() {
    for area in [AREAS[2], AREAS[3]] {
        let route = find("fr_nx2", "Grass", area);
        for label in ["晃0下", "晃1下", "晃2下", "晃3下"] {
            for (trip, step) in [(0, 17), (1, 17)] {
                let shore = |late_ms| Shore {
                    menu_ms: 600,
                    read: 60,
                    mute: WORDS,
                    trip,
                    step,
                    late_ms,
                    linger: (0, 34),
                    fate: (Scene::ReadyWithoutHp, 5200, 0),
                };
                let mut thrown = 0;
                for late_ms in (0..3000).step_by(50) {
                    // 虚拟画面只给出「晃2下」，把它换成要核对的那一种。
                    let swap = (label != "晃2下").then_some(("晃2下", label));
                    let (result, device) =
                        shore(late_ms).play_with(route, |device| device.relabel = swap);
                    if !device.world.game.safari_acts().contains('L') {
                        continue;
                    }
                    thrown += 1;
                    let reason = "上水时可能已经投过球，对方还没有判闪，已保留当前画面";
                    assert_eq!(result, Err(reason.into()), "{area} {label} {late_ms}");
                    assert_eq!(homes(&device.world), 0, "{area} {label} {late_ms}");
                }
                assert!(thrown > 0, "{area} {label}");
            }
        }
    }
}

// SPEC-FRLG：已知限制。误投的结果会被走路时按的 B 关掉。关掉后文字至少残留一帧（34 ms）时一定认得出；
// 一帧都不残留时，在按 B 前最后一次取帧之后才出现的结果会漏认，包括识图期间，以及剩余时间不够再认一帧的空等。
// 漏认后测量轮照常按 HOME，正式轮照常按触发键。
#[test]
fn known_limit_a_result_closed_without_a_trace_is_missed() {
    let counted = |area: &str, text| {
        let row = stray_results(area, text);
        assert_eq!((row.thrown, row.again), (1600, 0), "{area} {text}");
        (row.home, row.trigger, row.silent)
    };
    for (area, missed) in [(AREAS[2], (42, 84, 84)), (AREAS[3], (41, 82, 82))] {
        assert_eq!(counted(area, 34), (0, 0, 0), "{area}");
        assert_eq!(counted(area, 0), missed, "{area}");
    }
}

// SPEC-FRLG：走路时三种标志各自都能让流程停下。后面还有别的确认会补上，所以要看停机的原因。
#[test]
fn each_battle_sign_stops_the_walk_on_its_own() {
    let all = ["野生出现", "时差检测", "抓捕就绪"];
    let route = find("fr_nx2", "Grass", AREAS[1]);
    for (index, mute) in [
        &["时差检测", "抓捕就绪"][..],
        &["野生出现", "抓捕就绪"],
        &["野生出现", "时差检测"],
    ]
    .into_iter()
    .enumerate()
    {
        for trip in [0, 1] {
            let mut case = outing("continuous", route);
            let job = with_wilds(&mut case, route, &[60]);
            case.setup.encounters[0].ending = Ending::SpriteShiny;
            // 东区后面还要走很久，文字和菜单都来得及出现。
            case.setup.safari.as_mut().unwrap().ambush = Some((trip, 5));
            let (result, _) = play(case, &job, |device| device.mute = mute);
            let reason = "走路途中遇到了野生宝可梦，还没有判闪，已保留当前画面";
            assert_eq!(result, Err(reason.into()), "只认得出 {}", all[index]);
        }
    }
}

// #10 附录 A.6：走路用时用来折算电视推帧，不能含识图多花、之后会扣回的时间，否则识图越慢落点越偏。
#[test]
fn slow_recognition_never_changes_the_television_budget() {
    for area in AREAS {
        let route = find("fr_nx2", "Grass", area);
        let run = |read| {
            let mut case = outing("single_tv", route);
            case.advances = 40_000;
            case.setup.buffer_ms = 3000;
            let job = with_wilds(&mut case, route, &[60]);
            let (result, device) = play(case, &job, |device| {
                device.world.write_ms = 0;
                device.world.read_ms = read;
            });
            assert_eq!(result, Ok(()), "{area} {read}");
            let executed = &results(&device.world)[0]["executed"];
            let ticks = |field: &str| executed[field].as_i64().unwrap();
            let menu = if executed["menu"] == true { 131 } else { 0 };
            ticks("tv") * 314 + ticks("f2") + menu
        };
        let usual = run(0);
        for read in [30, 60, 150, 300] {
            let now = run(read);
            assert!((now - usual).abs() <= 1, "{area} {read} {now} {usual}");
        }
    }
}

// SPEC-FRLG / AUT.1：识图太慢、来不及触发的一轮也要作废重开。钓鱼不用电视时路上没有认过主菜单，
// 可能正在和没判过闪的宝可梦战斗，先确认没有才能按 HOME。
#[test]
fn a_missed_cast_is_confirmed_before_restarting() {
    let route = find("fr_nx2", "SuperRod", AREAS[0]);
    let run = |advances: u64, read: u64, ambush| {
        let mut case = outing("continuous", route);
        case.advances = advances;
        let job = with_wilds(&mut case, route, &[-60, -24]);
        case.setup.encounters[0].ending = Ending::SpriteShiny;
        case.setup.safari.as_mut().unwrap().ambush = ambush;
        fates(&mut case, &[(0, Scene::Fled)]);
        play(case, &job, |device| {
            device.slow_walk = read;
            // 一直来不及时会不断重来，停在几轮之后。
            device.world.stop_at = Some(1_500_000);
        })
    };
    let mut missed = 0;
    for advances in (4500..5000).step_by(20) {
        for read in [600, 800, 1000] {
            let (_, safe) = run(advances, read, None);
            let late = |(_, text): &&(u64, String)| text.contains("轮作废，识图太慢");
            // 没有遇敌时照常作废重来。
            missed += safe.world.trace.iter().filter(late).count();
            for step in [15, 16, 17] {
                let (result, device) = run(advances, read, Some((1, step)));
                let rows = edges(&device.world);
                // 目标太近时在测量轮之后就因预算不足停下，走不到这里。
                if entries(&rows).len() < 2 {
                    continue;
                }
                let context = format!("{advances} {read} {step}：{result:?}");
                assert!(
                    result.is_err() && result != Err(STOPPED.into()),
                    "{context}"
                );
                assert_eq!(homes(&device.world), 0, "{context}");
                assert_eq!(voids(&device.world), 0, "{context}");
            }
        }
    }
    assert!(missed > 10, "没有覆盖到来不及触发：{missed}");
}

// SPEC-FRLG：出闪动画会吞掉出场键，菜单因此一直不出现。等不到菜单只能停机，不能作废重开。
#[test]
fn a_menu_that_never_appears_stops_the_run() {
    for route in samples() {
        let (mut case, job) = one(route, "连续校准", (0, Scene::Fled));
        case.setup.safari.as_mut().unwrap().no_menu = true;
        let (result, device) = play(case, &job, |_| {});
        assert_eq!(result, Err("等待抓捕菜单超时".into()));
        assert_eq!(device.world.game.safari_acts(), "/");
        assert_eq!((homes(&device.world), voids(&device.world)), (0, 0));
    }
}

/// 出错或停止之后：没有再按键，全部松开。`edges` 已核对结束时没有按着的键。
fn nothing_after(world: &World, at: u64, context: &str) {
    for (down, key) in downs(world) {
        assert!(down <= at, "{context} 在 {at} ms 之后仍按下 {key}");
    }
}

// SPEC-LOCK：入园、走路、上水、看电视、抛竿、投球途中的任意时刻停止，都全部归中且不再按键。
#[test]
fn stopping_at_any_moment_releases_everything() {
    let mut random = Random(4343);
    for route in samples() {
        for name in ["continuous", "continuous_tv"] {
            let until = |stop: u64| {
                let mut case = outing(name, route);
                let job = with_wilds(&mut case, route, &[60, 24]);
                fates(&mut case, &[(4, Scene::Fled), (9, Scene::Caught)]);
                let (result, device) = play(case, &job, |device| device.world.stop_at = Some(stop));
                (result, device.world)
            };
            // 第二轮抓到之前够长，覆盖一次作废重开。
            let (_, whole) = until(600_000);
            let check = |stop: u64| {
                let (result, world) = until(stop);
                let context = format!("{} {name} 停在 {stop}", script(route));
                let reason = result.unwrap_err();
                assert!(reason.ends_with(STOPPED), "{context}：{reason}");
                for (down, key) in downs(&world) {
                    assert!(down < stop, "{context} 之后仍按下 {key}");
                }
                assert!(world.now <= stop + 10, "{context}");
            };
            for _ in 0..60 {
                check(5000 + random.below(400_000));
            }
            // 同时按着两个键、推着摇杆时的交接边界。
            let rows = edges(&whole);
            let entry = entries(&rows)[1];
            for (at, _, _) in rows[entry - 2..].iter().take(60).step_by(3) {
                for stop in [*at, at + 1] {
                    check(stop);
                }
            }
        }
    }
}

// SPEC-LOCK：任意一次写手柄或识图报错，都以该原因结束，全部归中，之后没有按键。
#[test]
fn a_failed_write_or_read_releases_everything() {
    let mut random = Random(43_043);
    let mut failed = 0;
    for route in samples() {
        for name in ["continuous", "continuous_tv"] {
            let play = |edit: &dyn Fn(&mut Virtual)| {
                let mut case = outing(name, route);
                let job = with_wilds(&mut case, route, &[60, 24]);
                case.setup.encounters[1].ending = Ending::SpriteShiny;
                fates(&mut case, &[(12, Scene::Fled)]);
                play(case, &job, |device| edit(device))
            };
            let (result, whole) = play(&|_| {});
            assert_eq!(result, Ok(()));
            let count = |world: &World, wanted: &[&str]| {
                let rows = world.trace.iter();
                rows.filter(|(_, text)| wanted.iter().any(|name| text.starts_with(name)))
                    .count() as u64
            };
            let writes = count(&whole.world, &["按下", "松开", "摇杆", "归中"]);
            for round in 0..80 {
                let write = round % 2 == 0;
                let at = random.below(if write { writes } else { 4000 }) as usize;
                let (result, device) = play(&|device| {
                    if write {
                        device.fail_write = Some(at);
                    } else {
                        device.fail_score = Some(at);
                    }
                });
                let context = format!("{} {name} {write} 第 {at} 次", script(route));
                let Err(reason) = result else {
                    // 重开游戏的按键不经过流程的写入计数；识图次数也可能用不完。
                    continue;
                };
                failed += 1;
                assert!(
                    reason.contains("写入失败") || reason.contains("识图失败"),
                    "{context}：{reason}"
                );
                let last = device.world.trace.iter().rev();
                let last = last.take_while(|(_, text)| text != "归中");
                for (at, text) in last {
                    assert!(!text.starts_with("按下") && !text.starts_with("摇杆"));
                    nothing_after(&device.world, *at, &context);
                }
                // `edges` 核对最后全部松开。
                edges(&device.world);
            }
        }
    }
    assert!(failed > 600, "多数场次应当真的出错：{failed}");
}

// SPEC-LOCK：同时按着 B 和方向键时归中失败，按设备故障上报，停止不能盖过它。
#[test]
fn a_failed_release_while_running_is_reported() {
    let route = find("fr_nx2", "Grass", AREAS[1]);
    let run = |edit: &dyn Fn(&mut Virtual)| {
        let mut case = outing("single", route);
        let job = with_wilds(&mut case, route, &[60]);
        play(case, &job, |device| edit(device))
    };
    let (_, whole) = run(&|_| {});
    let rows = edges(&whole.world);
    let right = rows.iter().find(|(_, key, _)| key == "RIGHT").unwrap().0;
    let writes = whole.world.trace.iter().filter(|(at, text)| {
        *at <= right
            && ["按下", "松开", "摇杆", "归中"]
                .iter()
                .any(|name| text.starts_with(name))
    });
    // 重开游戏的按下不计入写入次数，从后往前找到停止时的那次归中。
    let near = writes.count();
    let mut reported = 0;
    for index in near.saturating_sub(20)..near + 2 {
        let (result, device) = run(&|device| {
            device.world.stop_at = Some(right + 300);
            device.fail_write = Some(index);
        });
        let reason = result.unwrap_err();
        reported += u32::from(reason.contains("写入失败") && device.world.now >= right + 300);
    }
    assert!(reported > 0);
}

/// 从入园到触发键的毫秒数，扣掉本轮执行的电视、目标等待和开关菜单。
fn approach_ms(world: &World) -> u64 {
    let rows = edges(world);
    let entry = entries(&rows)[1];
    let load = rows[..entry - 2].iter().rposition(|(_, key, _)| key == "A");
    let sent = rows.iter().rposition(|(_, key, down)| key == "A" && *down);
    let begin = rows[load.unwrap()].0;
    let throw = rows
        .iter()
        .enumerate()
        .skip(entry)
        .filter(|(_, row)| row.2)
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    // 触发键和出场的 A 之后紧跟抓捕的 LEFT、UP。
    let trigger = throw
        .windows(4)
        .find(|at| {
            let key = |i: usize| (&*rows[at[i]].1, rows[at[i]].0);
            key(0).0 == "A" && key(1).0 == "A" && key(2).0 == "LEFT" && key(3).0 == "UP"
        })
        .map(|at| at[0])
        .unwrap();
    assert!(sent.unwrap() > trigger);
    let executed = &results(world)[0]["executed"];
    let ticks = |field: &str| executed[field].as_u64().unwrap();
    let menu = if executed["menu"] == true { 1100 } else { 0 };
    rows[trigger].0 - begin - ticks("tv") * 100 / 6 - ticks("f2") * 100 / 12 - menu
}

// AUT.1：识图、判断画面和存截图各花 60、150、300 ms，触发键仍准时落在目标时刻。
#[test]
fn slow_recognition_never_moves_the_trigger() {
    for route in samples() {
        for name in ["single", "single_tv"] {
            let run = |(read, judge, save): (u64, u64, u64), advances: u64| {
                let mut case = outing(name, route);
                // 目标足够远，电视首屏不会晚于计划的等待。
                case.advances = advances;
                case.debug = true;
                // 识图慢会晚到选人确认之后，放宽命中窗口只为走完整条流程。
                case.setup.buffer_ms = 3000;
                // 判断画面太慢时抓完后来不及认出地图，那时触发早已结束，改用固定等待走完。
                case.setup.afloat = judge > 0;
                let job = with_wilds(&mut case, route, &[60]);
                let (result, device) = play(case, &job, |device| {
                    device.world.write_ms = 0;
                    device.world.read_ms = read;
                    device.judge_ms = judge;
                    if judge > 0 {
                        device.map = unstable();
                    }
                    device.save_ms = save;
                });
                let context = format!("{} {name} {read} {judge} {save}", script(route));
                assert_eq!(result, Ok(()), "{context}");
                let result = &results(&device.world)[0];
                let menu = if result["executed"]["menu"] == true {
                    1100
                } else {
                    0
                };
                let extra =
                    result["actualF2Ms"].as_i64().unwrap() - result["f2Ms"].as_i64().unwrap();
                assert_eq!(extra, menu, "{context}");
                approach_ms(&device.world)
            };
            // 奇偶不同，开关菜单的有无各一次。
            for advances in if name == "single" {
                [13000, 13001]
            } else {
                [40000, 40001]
            } {
                let usual = run((0, 0, 0), advances);
                for ms in [60, 150, 300] {
                    for costs in [(ms, 0, 0), (0, ms, 0), (0, 0, ms), (ms / 2, ms / 2, ms)] {
                        assert_eq!(run(costs, advances), usual, "{} {costs:?}", script(route));
                    }
                }
            }
        }
    }
}

// AUT.1：目标等待接近 0 时没有余量可扣，识图多花的时间要从打开队伍页的等待里扣回，触发键仍然准时。
#[test]
fn a_target_right_after_the_approach_is_still_on_time() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    let run = |advances: u64, read: u64| {
        let mut case = outing("single", route);
        case.advances = advances;
        case.setup.buffer_ms = 3000;
        // 落点偏早，跑完后推算下一轮时预算只增不减。
        let job = with_wilds(&mut case, route, &[-60]);
        let (result, device) = play(case, &job, |device| {
            device.world.write_ms = 0;
            device.world.read_ms = read;
        });
        assert_eq!(result, Ok(()), "{advances} {read}");
        let executed = &results(&device.world)[0]["executed"];
        let menu = if executed["menu"] == true { 131 } else { 0 };
        let spare = executed["f2"].as_u64().unwrap() + menu;
        (spare, approach_ms(&device.world))
    };
    let (far, usual) = run(12_000, 0);
    for spare in [0, 2, 8] {
        let near = 12_000 - far + spare;
        for read in [0, 60, 150, 300] {
            let (f2, at) = run(near, read);
            assert_eq!(f2, spare, "{near} {read}");
            assert_eq!(at, usual, "{near} {read}");
        }
    }
}

// AUT.1：识图慢到扣不回来时不触发，本轮作废，不能把迟到当成落点偏差。
#[test]
fn a_missed_target_is_never_triggered() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    let run = |advances: u64, read: u64| {
        let mut case = outing("single_tv", route);
        case.advances = advances;
        case.setup.buffer_ms = 5000;
        let job = with_wilds(&mut case, route, &[60]);
        play(case, &job, |device| device.world.read_ms = read)
    };
    let (_, usual) = run(40_000, 3);
    let f2 = results(&usual.world)[0]["executed"]["f2"].as_u64().unwrap();
    // 圈数不变，目标等待缩到最短的 60 帧。
    let (result, device) = run(40_000 - (f2 - 60), 520);
    assert_eq!(result, Err("识图太慢，错过了目标时刻，本轮作废".into()));
    // 停在选中甜甜香气，触发键没有按下。
    assert_eq!(downs(&device.world).last().unwrap().1, "DOWN");
    assert_eq!(homes(&device.world), 0);
}

// 附录 A.6：草丛用电视时按基线折算。走路越久可用帧越少，不看固定耗时；换算后总推帧不变。
#[test]
fn grass_television_follows_the_baseline() {
    for area in AREAS {
        let route = find("fr_nx2", "Grass", area);
        for advances in [22_000_u64, 25_296, 40_001, 61_234] {
            let mut case = outing("single_tv", route);
            case.advances = advances;
            let job = with_wilds(&mut case, route, &[60]);
            let (result, device) = play(case, &job, |_| {});
            assert_eq!(result, Ok(()), "{area} {advances}");
            let rows = edges(&device.world);
            let entry = entries(&rows)[0];
            // 走路从第一次按住 B 算到最后一次松开 B。
            let holds: Vec<_> = (entry..rows.len())
                .filter(|&i| rows[i].1 == "B" && rows[i].2 && rows[i + 1].1 != "B")
                .take_while(|&i| rows[i].0 < rows[entry].0 + 60_000)
                .map(|i| rows[i].0)
                .collect();
            let begin = holds[0];
            let x = rows[entry..]
                .iter()
                .find(|(_, key, _)| key == "X")
                .unwrap()
                .0;
            let end = rows
                .iter()
                .filter(|(at, key, down)| key == "B" && !down && *at < x)
                .next_back()
                .unwrap()
                .0;
            let walk = (end - begin) as i64;
            let budget = advances as i64 + 4643 - (walk - 2200) * 3 / 25;
            let executed = &results(&device.world)[0]["executed"];
            let ticks = |field: &str| executed[field].as_i64().unwrap();
            let menu = if executed["menu"] == true { 131 } else { 0 };
            // 打开电视后固定的 1000 ms 合 60 圈。
            let spent = (ticks("tv") + 60) * 314 + ticks("f2") + menu;
            assert!(
                (spent - budget).abs() <= 1,
                "{area} {advances} {spent} {budget}"
            );
            assert!(ticks("f2") >= 60, "留出扣回识图耗时的余地");
        }
    }
}

// R.5：走路太久、目标又不够远时，电视连固定的 1000 ms 都等不满。在第一次按键之前就拒绝。
#[test]
fn a_television_target_too_close_is_refused_before_the_first_key() {
    let case = case("single_tv");
    let mut nearest = Vec::new();
    for area in AREAS {
        let route = find("fr_nx2", "Grass", area);
        let species = route.target.species(route.game)[0];
        let refused = |advances| {
            let mut plan = super::grass::plan_at(&case, route.game, "Grass", area, species);
            plan.advances = advances;
            Plan::for_route(route, &plan).err()
        };
        assert_eq!(refused(14_400), None, "{area} 不用电视");
        let first = (14_401..30_000).find(|&at| refused(at).is_none()).unwrap();
        for at in (14_401..first).step_by(97) {
            let reason = refused(at).unwrap();
            assert_eq!(reason, "当前设备实测固定耗时超过目标帧预算", "{area} {at}");
        }
        nearest.push(first);
    }
    // 走得越远，最近能用电视的目标越远。
    assert_eq!(nearest, [14_401, 15_486, 16_015, 16_794]);
}

// SPEC-FRLG：抓到后分不清是哪一只、能力没读出来，与其他在战斗里判过闪的目标一样重开，连续三轮停机。
// 糖用完时停在背包，回到能力页要认园内多出一行的主菜单。
#[test]
fn a_catch_without_a_unique_individual_follows_the_shared_rule() {
    let unclear = "分不清是哪一只";
    let unread = "能力没读出来";
    for route in samples() {
        let mut case = outing("continuous", route);
        let job = with_wilds(&mut case, route, &[60]);
        let location = route.target.place().1.unwrap();
        let seed = u16::from_str_radix(case.seed, 16).unwrap();
        // 找一只反查出多个候选、都不是闪光的。
        let twin = (case.advances as u32 + 24..)
            .map(|at| wild((route, location), seed, at, 1).encounter())
            .find(|mon| {
                let read = Capture {
                    species: mon.species,
                    nature: mon.nature,
                    gender: mon.gender,
                    level: mon.level,
                    stats: mon.stats,
                };
                let hits = job.plan.search(read, || Ok(())).unwrap();
                hits.len() > 1 && hits.iter().all(|hit| shiny(hit.pid, case.tsv) == 0)
            })
            .unwrap();
        let blurred = Encounter {
            stats: UNREADABLE,
            ..case.setup.encounters[0]
        };
        let last = Encounter {
            ending: Ending::SpriteShiny,
            ..case.setup.encounters[0]
        };
        let run = |encounters| {
            let mut case = outing("continuous", route);
            // 没有糖可喂。
            case.setup.candies = 0;
            case.setup.encounters = encounters;
            play(case, &job, |_| {})
        };
        let (result, device) = run(vec![twin, blurred, twin, last]);
        let reasons = format!("依次为{unclear}、{unread}、{unclear}");
        assert!(result.unwrap_err().contains(&reasons), "{}", script(route));
        let rounds = results(&device.world);
        let seen: Vec<_> = rounds.iter().map(|round| &round["inconclusive"]).collect();
        assert_eq!(seen, [unclear, unread, unclear]);
        assert!(
            rounds
                .iter()
                .all(|round| round["executed"] == rounds[0]["executed"])
        );
        assert_eq!(entries(&edges(&device.world)).len(), 4);
        assert_eq!(homes(&device.world), 0);

        // 不满三轮时继续，之后遇闪仍停机保留现场。
        let (result, device) = run(vec![twin, blurred, last]);
        assert_eq!(result, Ok(()), "{}", script(route));
        assert_eq!(entries(&edges(&device.world)).len(), 4);
        assert_eq!(homes(&device.world), 0);
    }
}

// 游戏规则：用完最后一球会被送回园外，主菜单恢复平常的样子。按键被吞时数出来的球数不准，
// 不能据此判断在园内还是园外。只有认到触发点的地图才读能力，否则停机，不打开菜单，也不会选错行。
#[test]
fn catching_with_the_last_ball_never_guesses_the_menu_row() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    let scene = |mode: &str, swallowed: Vec<usize>, at: usize, afloat: bool| {
        let mut case = outing(mode, route);
        // 遇到的是只投球的那一类，第 30 步是最后一球。
        let seed = u16::from_str_radix(case.seed, 16).unwrap();
        let mon = (case.advances as u32..)
            .map(|at| wild((route, AREAS[0]), seed, at, 1))
            .find(|mon| {
                [29, 32, 48, 102, 111].contains(&mon.species) && shiny(mon.pid, case.tsv) == 0
            })
            .unwrap();
        case.setup.encounters = vec![mon.encounter()];
        case.setup.candies = 100;
        case.setup.afloat = afloat;
        case.setup.swallowed = swallowed;
        fates(&mut case, &[(at, Scene::Caught)]);
        let job = job_at(&case, route, mon.species);
        play(case, &job, |device| {
            if afloat {
                device.map = unstable();
            }
        })
    };
    let stopped = Err("球可能已用完，不能确定是否还在园内，已保留当前画面".to_owned());
    for afloat in [false, true] {
        // 真的用完 30 球。
        let (result, device) = scene("single", vec![], 29, afloat);
        assert_eq!(result, stopped, "{afloat}");
        assert_eq!(downs(&device.world).last().unwrap().1, "B", "{afloat}");
        assert_eq!(homes(&device.world), 0, "{afloat}");
        // 连续校准同样停机，不能当成没有唯一个体的一轮重开。
        let (result, again) = scene("continuous", vec![], 29, afloat);
        assert_eq!(result, stopped, "{afloat}");
        assert_eq!(entries(&edges(&again.world)).len(), 2, "{afloat}");
        assert_eq!(homes(&again.world), 0, "{afloat}");

        // 第 3 球的 A 被吞：流程走完第 30 步才抓到，园里其实还剩一球，人还在原地。
        let keys = downs(&device.world);
        let first = (1..keys.len()).find(|&i| keys[i].1 == "LEFT" && keys[i - 1].1 == "A");
        let third = first.unwrap() + 2 * 3 + 2;
        assert_eq!(keys[third].1, "A");
        // 被吞的序号只数按键，不含入园推的摇杆。
        let sticks = keys[..third]
            .iter()
            .filter(|(_, key)| key == "STICK")
            .count();
        let (result, device) = scene("single", vec![third - sticks], 28, afloat);
        assert_eq!(device.world.game.safari_acts().len(), 1 + 29, "{afloat}");
        if afloat {
            assert_eq!(result, stopped);
            assert_eq!(downs(&device.world).last().unwrap().1, "B");
        } else {
            // 认到触发点的地图，说明还在园内，照常按园内的行数读能力。
            assert_eq!(result, Ok(()));
            assert_eq!(results(&device.world).len(), 1);
        }
    }
    // 不到 30 步抓到时一定还有球，学不到参照也照常读能力。
    let (result, device) = scene("single", vec![], 28, true);
    assert_eq!(result, Ok(()));
    assert_eq!(results(&device.world).len(), 1);
}

// 园内主菜单的光标停在任意一行，都逐行移到 POKéMON 或 BAG，每行确认到位才按 A。
#[test]
fn the_park_menu_starts_from_any_row() {
    let route = find("fr_nx2", "Grass", AREAS[0]);
    for name in ["single", "single_tv"] {
        for row in 0..7 {
            let mut case = outing(name, route);
            let job = with_wilds(&mut case, route, &[60]);
            case.setup.cursor = row;
            let (result, _) = play(case, &job, |_| {});
            assert_eq!(result, Ok(()), "{name} {row}");
        }
    }
}
