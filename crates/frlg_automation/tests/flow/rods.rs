//! Issue #41：三种钓竿 45 个地点的数据、放行条件、咬钩判断和整条流程。
//!
//! 站位都没有实机确认，正式入口拿不到方案，这里用 [`Plan::for_route`] 直接给出路线离线核对。
use super::{
    Random, device, fixture,
    grass::{GAMES, job_at, use_version, waiting_reason, wild},
    presses, results, unstable,
};
use crate::device::{STOPPED, Virtual, run_job, summary};
use crate::game::{Bite, Case, Game, Scene, World};
use frlg_automation::{
    builtin_images::{builtin_labels, find_label, species_name_labels},
    flow::{Job, Key, Kind, Need, PartySlot, ROUTES, Route, Target, Tv},
    grass::Plan,
    project::{PlanSummary, RunOptions},
};
use frlg_rng::{data, planner, pokemon::shiny};
use serde_json::{Value, json};

const RODS: [(&str, &str, &str); 3] = [
    ("OldRod", "wild_old_rod", "破旧钓竿"),
    ("GoodRod", "wild_good_rod", "好钓竿"),
    ("SuperRod", "wild_super_rod", "厉害钓竿"),
];

/// 各版本和主机里这种钓竿的全部路线和地点，火红在前。
fn routes(wanted: &str) -> Vec<(&'static Route, &'static str)> {
    ROUTES
        .iter()
        .filter_map(|route| match route.target {
            Target::Wild {
                location, category, ..
            } if category == wanted => Some((route, location)),
            _ => None,
        })
        // 狩猎地带也属这三种类别，但要入园走路，见 safari.rs。
        .filter(|(_, location)| !location.starts_with("Safari Zone"))
        .collect()
}

fn plan_at(case: &Case, game: &str, category: &str, location: &str, species: u16) -> PlanSummary {
    PlanSummary {
        game: game.into(),
        category: category.into(),
        location: location.into(),
        species_id: species,
        ..summary(case)
    }
}

/// Y 登记钓竿、每次都咬钩的场景。背包读档后停在道具页首行。
fn fishing(name: &str) -> Case {
    let mut case = super::case(name);
    case.setup.bites = vec![Bite::Hooked(6000)];
    case.setup.pocket = (0, 0);
    case.setup.summary_cursor = if name.ends_with("_tv") { 2 } else { 0 };
    case
}

/// 用火红该地点的路线跑这个场景，遇到的个体由场景给出。
fn job(case: &Case, category: &str, location: &str, species: u16) -> Job {
    let (route, _) = routes(category)
        .into_iter()
        .find(|(_, place)| *place == location)
        .unwrap();
    let plan = plan_at(case, route.game, category, location, species);
    Job {
        plan: Plan::for_route(route, &plan).unwrap(),
        ..device::job(case)
    }
}

/// 跑完一个场景。作废重来没有次数上限，识别或轮次策略出错时会一直重来，
/// 所以默认到足够晚的时刻强行停止，用例因此失败而不是卡住。`edit` 可以另设停止时刻。
fn play(case: Case, job: &Job, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
    run_job(case, job, |device| {
        device.world.stop_at = Some(20_000_000);
        edit(device);
    })
}

/// 把场景里的个体换成华蓝洞窟 1F 能钓到的几只，落点离目标 `drifts` 帧。
fn with_catches(case: &mut Case, drifts: &[i64]) -> Job {
    let (category, location) = ("SuperRod", "Cerulean Cave 1F");
    let (route, _) = routes(category)
        .into_iter()
        .find(|(_, place)| *place == location)
        .unwrap();
    let seed = u16::from_str_radix(case.seed, 16).unwrap();
    let mut species = 0;
    case.setup.encounters = drifts
        .iter()
        .map(|drift| {
            // 真正的闪光另有停机用例，往后挪到第一只普通个体。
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
    job(case, category, location, species)
}

/// 三种钓竿、两个版本各一个能走完单轮的场景，供声音判闪的用例使用。
pub(super) fn scenes() -> Vec<(String, Case, Job)> {
    let mut all = Vec::new();
    for (category, ..) in RODS {
        for game in GAMES {
            let mut case = fishing("single");
            use_version(&mut case, game);
            let place = routes(category)
                .into_iter()
                .find(|(route, place)| route.game == game && *place == "Cerulean Cave 1F")
                .unwrap();
            let seed = u16::from_str_radix(case.seed, 16).unwrap();
            let mon = wild(place, seed, case.advances as u32 + 12, 1);
            case.setup.encounters = vec![mon.encounter()];
            case.setup.candies = 100;
            let job = job_at(&case, place.0, mon.species);
            all.push((format!("{game} {category}"), case, job));
        }
    }
    all
}

/// 每次抛竿到下一次按键：Y 的写出、松开时刻，以及紧接着的键和写出时刻。
fn casts(world: &World) -> Vec<(u64, u64, String, u64)> {
    presses(world)
        .windows(2)
        .filter(|pair| pair[0].1 == "Y")
        .map(|pair| (pair[0].0, pair[0].2, pair[1].1.to_owned(), pair[1].0))
        .collect()
}

fn voids(world: &World) -> usize {
    let note = |text: &str| text.starts_with("日志 ") && text.contains("轮作废，");
    world.trace.iter().filter(|(_, text)| note(text)).count()
}

// 地点取自内置遭遇表，去掉狩猎地带，一个不多也一个不少。
#[test]
fn the_table_has_every_ordinary_fishing_place() {
    for game in GAMES {
        for (category, ..) in RODS {
            let expected: Vec<_> = data::encounter_keys(game)
                .into_iter()
                .filter(|(location, kind)| {
                    kind == category
                        && !location.starts_with("Safari Zone")
                        && data::encounter_species(location, category, game)
                            .iter()
                            .all(|&id| planner::species_issue(id).is_none())
                })
                .map(|(location, _)| location)
                .collect();
            let mut actual: Vec<_> = routes(category)
                .iter()
                .filter(|(route, _)| route.game == game)
                .map(|(_, place)| *place)
                .collect();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{game} {category}");
            assert_eq!(actual.len(), 45, "{game} {category}");
        }
    }
}

// 附录 A.1、A.5：三种钓竿只有遭遇表和登记的道具不同。对照用例会扣掉实际执行的等待，
// 看不出补偿写错，所以在这里逐行核对。
#[test]
fn every_place_uses_the_documented_offsets() {
    for (category, _, name) in RODS {
        for (route, location) in routes(category) {
            assert_eq!(route.offset, 152, "{location}");
            assert_eq!(route.tv, Tv::Bag { offset: -5558 }, "{location}");
            assert_eq!(route.trigger, Key::A, "{location}");
            assert_eq!(route.kind, Kind::Fishing, "{location}");
            assert_eq!(route.party, PartySlot::Last, "{location}");
            assert!(route.needs.contains(&Need::RodOnY(name)), "{location}");
            assert!(!route.needs.contains(&Need::SweetScentLead), "{location}");
            let Target::Wild {
                encounter, method, ..
            } = route.target
            else {
                unreachable!("{location} 只应是野生遭遇");
            };
            assert_eq!(
                encounter,
                frlg_rng::pokemon::EncounterType::from_name(category)
            );
            assert_eq!(method, 199);
        }
    }
}

// R.5 / SPEC-FRLG：没有站位的地点说明原因并拒绝，与神秘礼物和目标物种无关。中英文地点名结论相同。
#[test]
fn places_without_a_confirmed_standing_never_get_a_plan() {
    let case = super::case("single");
    for (category, ..) in RODS {
        for (route, location) in routes(category) {
            let reason = waiting_reason(route.game);
            assert_eq!(route.blocked, Some(&*reason), "{location}");
            let zh = data::game_text()["location_en_to_zh"][location]
                .as_str()
                .unwrap();
            for species in data::encounter_species(location, category, route.game) {
                for name in [location, zh] {
                    for gift in [false, true] {
                        let options = RunOptions {
                            mystery_gift_enabled: gift,
                            ..Default::default()
                        };
                        let plan = plan_at(&case, route.game, category, name, species);
                        assert_eq!(Plan::new(&plan, &options).err().as_deref(), route.blocked);
                    }
                }
            }
        }
    }
}

// R.5：两张咬钩提示图和每个可能钓到的物种都有内置图片。其余公用标签由草丛用例核对。
#[test]
fn every_label_needed_by_a_fishing_target_is_built_in() {
    for label in ["钓鱼咬钩", "钓鱼没咬钩"] {
        assert!(find_label(label).is_some(), "缺少 {label}");
        assert!(frlg_automation::flow::LABELS.contains(&label), "{label}");
    }
    for (category, ..) in RODS {
        for (route, location) in routes(category) {
            for id in data::encounter_species(location, category, route.game) {
                let prefix = format!("{id:03}_");
                let sprites: Vec<_> = builtin_labels()
                    .iter()
                    .map(|label| label.name)
                    .filter(|name| name.starts_with(&prefix))
                    .collect();
                let [normal, bright] = sprites[..] else {
                    panic!("{location} 图鉴 {id} 的精灵图应为普通和闪光各一张：{sprites:?}");
                };
                assert_eq!(format!("{normal}_闪"), bright, "{location}");
                for label in species_name_labels(id).unwrap() {
                    assert!(find_label(&label).is_some(), "{location} {id} 缺少 {label}");
                }
            }
        }
    }
}

// 首轮检查只核对登记在首行的电视。钓鱼登记的是钓竿，按电视核对会被误拒。
#[test]
fn only_a_registered_tv_is_checked_at_startup() {
    for (name, grass) in [("single", 0), ("single_tv", 1)] {
        let mut case = fishing(name);
        assert_eq!(device::job(&case).plan.shortcut(), grass, "{name}");
        let job = with_catches(&mut case, &[0]);
        assert_eq!(job.plan.tv(), name == "single_tv");
        assert_eq!(job.plan.shortcut(), 0, "{name}");
    }
}

type Row = (u64, String, u64);

fn reference(route: &str, round: &str, tv: &str) -> (Vec<Row>, u64, u64) {
    let text = fixture(&format!("flow/{route}.fr.{round}.{tv}.json"));
    let value: Value = serde_json::from_str(&text).unwrap();
    let rows = value["events"].as_array().unwrap().chunks(2).map(|pair| {
        let at = |index: usize| pair[index]["at_ms"].as_u64().unwrap();
        assert_eq!(pair[1]["pressed"], false);
        (at(0), pair[0]["key"].as_str().unwrap().to_owned(), at(1))
    });
    let wait = |field: &str| value["wait_ms"][field].as_u64().unwrap_or(0);
    (rows.collect(), wait("tv_ms"), wait("target_ms"))
}

// 以首键为零点，并从第 `tv_from` 键、第 `target_from` 键起各扣一段等待。
fn fixed(
    rows: &[Row],
    (tv_from, tv): (usize, u64),
    (target_from, target): (usize, u64),
) -> Vec<Row> {
    let start = rows[0].0;
    let shift = |index: usize| {
        let tv = if index >= tv_from { tv } else { 0 };
        start + tv + if index >= target_from { target } else { 0 }
    };
    rows.iter()
        .enumerate()
        .map(|(i, (down, key, up))| (down - shift(i), key.clone(), up - shift(i)))
        .collect()
}

/// 设备不耗时，跑完一轮并与对照数据逐键比较，返回全部记录。
///
/// 没有地图参照，抓完后与脚本一样固定连按 22 次 B，所以从抛竿前一直比到打开概览页。
/// 抓捕菜单和投球动画的长短由画面决定，这两处之后各另起一段。
fn matches_the_script(mut case: Case, job: &Job, route: &str, tv: &str) -> World {
    let name = format!("{route} {tv} {}", case.name);
    // 脚本不看首屏。让首屏早于固定的 1000 ms 出现，两边等待才可比。
    case.setup.tv_ms = 300;
    let setup = case.setup.clone();
    let (result, device) = play(case, job, |device| {
        device.world.write_ms = 0;
        device.world.read_ms = 0;
        device.world.game = Game::new(setup);
        device.map = unstable();
    });
    assert_eq!(result, Ok(()), "{name}");
    let rows: Vec<Row> = presses(&device.world)
        .into_iter()
        .map(|(down, key, up)| (down, key.to_owned(), up))
        .collect();
    let (round0, tv0, _) = reference(route, "round0", tv);
    let (formal, tv_formal, target) = reference(route, "formal", tv);
    let (steps, never) = (round0.len(), (usize::MAX, 0));
    // 打开电视的最后一个 A 是第 7 键，其后的键都随电视等待顺延。脚本把固定的 1000 ms 也算在电视等待里。
    let watched = |ms: u64| if tv == "tv" { (7, ms) } else { never };
    let base = |ms: u64| if tv == "tv" { ms - 1000 } else { 0 };
    let casts: Vec<_> = (0..rows.len()).filter(|&i| rows[i].1 == "Y").collect();
    assert_eq!(casts.len(), 2, "{name}");
    let first = casts[0] + 1 - steps;
    assert_eq!(
        fixed(&rows[first..=casts[0]], never, never),
        fixed(&round0, watched(base(tv0)), never),
        "{name} 测量轮"
    );
    let executed = &results(&device.world)[0]["executed"];
    let ticks = |field: &str| executed[field].as_u64().unwrap();
    let start = casts[1] + 1 - steps;
    // 收竿和出场。抓捕菜单出现得早晚由画面决定，投球七键另起一段。
    let sent = steps + 2;
    let thrown = sent + 7;
    assert_eq!(
        fixed(
            &rows[start..start + sent],
            watched(ticks("tv") * 100 / 6),
            (steps, ticks("f2") * 100 / 12)
        ),
        fixed(&formal[..sent], watched(base(tv_formal)), (steps, target)),
        "{name} 正式轮"
    );
    assert_eq!(
        fixed(&rows[start + sent..start + thrown], never, never),
        fixed(&formal[sent..thrown], never, never),
        "{name} 投球"
    );
    assert_eq!(
        fixed(&rows[start + thrown..start + formal.len()], never, never),
        fixed(&formal[thrown..], never, never),
        "{name} 抓到之后"
    );
    device.world
}

// SPEC-FRLG：每个地点都跑完整条流程，按键时刻与对照数据一致，反查结果包含真实的那一只。
fn every_place_follows_the_script(index: usize) {
    let (category, fixture, _) = RODS[index];
    let mut random = Random(41 + index as u64);
    let mut kept = [0; GAMES.len()];
    for (route, location) in routes(category) {
        for (name, tv) in [("single", "no_tv"), ("single_tv", "tv")] {
            let mut case = fishing(name);
            case.debug = false;
            use_version(&mut case, route.game);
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
            case.setup.candies = case.setup.encounters[0].grown.len();
            case.setup.bites = vec![Bite::Hooked(1000 + random.below(5400))];
            let job = job_at(&case, route, mon.species);
            let world = matches_the_script(case, &job, fixture, tv);
            let result = &results(&world)[0];
            let context = format!(
                "{} {location} {tv} {advances} 方法 {method}：{result}",
                route.game
            );
            let candidates = result["candidates"].as_array().unwrap();
            assert!(
                candidates.iter().any(|hit| hit["advances"] == advances
                    && hit["seed"] == json!(format!("{seed:04X}"))
                    && hit["ivs"] == json!(mon.ivs)
                    && hit["method"] == 100 + method),
                "{context}"
            );
            // SPEC-FRLG：低等级的候选可达上百只，其中有一只按表里 ID 算是闪光就不喂糖，保留现场。
            let maybe = world
                .trace
                .iter()
                .any(|(_, text)| text.contains("候选含闪光"));
            let game = GAMES.iter().position(|game| *game == route.game).unwrap();
            kept[game] += u32::from(maybe);
            // 个体值完全相同的几只喂糖也分不开，按多解停机。其余必须唯一。
            let first = &candidates[0]["ivs"];
            assert!(
                maybe || candidates.iter().all(|hit| &hit["ivs"] == first),
                "{context}"
            );
        }
    }
    assert!(
        kept.iter().all(|count| *count <= 9),
        "每个版本和主机应当只有少数场次保留现场：{kept:?}"
    );
}

#[test]
fn every_old_rod_place_follows_the_script() {
    every_place_follows_the_script(0);
}

#[test]
fn every_good_rod_place_follows_the_script() {
    every_place_follows_the_script(1);
}

#[test]
fn every_super_rod_place_follows_the_script() {
    every_place_follows_the_script(2);
}

// 附录 A.5：收竿时刻与鱼什么时候咬钩、识图快慢都无关，固定为按下 Y 后 6550 ms 加目标等待。
// 目标等待为 0 时也要来得及确认，否则同一时序的每一轮都会作废。
#[test]
fn the_strike_never_depends_on_the_bite() {
    let mut random = Random(4100);
    let mut shortest = u64::MAX;
    for round in 0..300 {
        let mut case = fishing("single");
        case.advances = 11985 + random.below(157) * 2;
        // 让一部分场次的目标等待落在 0～100 ms。
        let job = {
            let probe = with_catches(&mut case, &[5]);
            let (_, device) = play(clone(&case), &probe, |_| {});
            let f2 = results(&device.world)[0]["executed"]["f2"]
                .as_u64()
                .unwrap();
            case.advances -= f2 - f2.min(random.below(8) * 2);
            with_catches(&mut case, &[5])
        };
        case.setup.bites = vec![Bite::Hooked(200 + random.below(6100))];
        let read_ms = random.below(40);
        let (result, device) = play(case, &job, |device| {
            device.world.write_ms = 0;
            device.world.read_ms = read_ms;
        });
        assert_eq!(result, Ok(()), "第 {round} 组，识图 {read_ms} ms");
        let f2 = results(&device.world)[0]["executed"]["f2"]
            .as_u64()
            .unwrap();
        shortest = shortest.min(f2);
        let (cast, _, key, strike) = casts(&device.world).pop().unwrap();
        assert_eq!(
            (&*key, strike),
            ("A", cast + 6550 + f2 * 100 / 12),
            "第 {round} 组"
        );
        if round >= 40 && shortest == 0 {
            return;
        }
    }
    panic!("没有覆盖到目标等待为 0，最短 {shortest}");
}

// AUT.1：存一张调试截图要编码和写盘。咬钩提示恰好在目标时刻之前出现时，这段耗时不能把收竿拖晚，
// 只能准点收竿或作废。
#[test]
fn saving_debug_frames_never_delays_the_strike() {
    let (mut struck, mut void) = (0, 0);
    for bite in (6350..6700).step_by(5) {
        let mut case = fishing("single_tv");
        let job = with_catches(&mut case, &[60]);
        assert!(job.debug, "要在打开调试日志时核对");
        // 看电视的方案目标等待很短，提示贴着目标时刻出现。
        let (_, device) = play(clone(&case), &job, |device| device.world.write_ms = 0);
        let wait = results(&device.world)[0]["executed"]["f2"]
            .as_u64()
            .unwrap()
            * 100
            / 12;
        case.setup.bites = vec![Bite::Hooked(6000), Bite::Hooked(bite + wait)];
        let (result, device) = play(case, &job, |device| {
            device.world.write_ms = 0;
            device.save_ms = 300;
        });
        let (cast, _, key, strike) = casts(&device.world).pop().unwrap_or_default();
        if result == Ok(()) {
            assert_eq!((&*key, strike), ("A", cast + 6550 + wait), "{bite}");
            struck += 1;
        } else {
            assert_eq!(result, Err("到目标帧仍未咬钩，本轮作废".into()), "{bite}");
            void += 1;
        }
    }
    assert!(struck > 5 && void > 5, "两种结论都要覆盖：{struck} {void}");
}

fn clone(case: &Case) -> Case {
    Case {
        setup: case.setup.clone(),
        ..*case
    }
}

// Issue #41：作废的轮次不按收竿键，不写结果，不动校正历史、无解连计和遭遇耗时。
// 在任意位置插入任意多次作废，写出的各轮结果和没有作废时逐字相同。没有隐藏的次数上限。
#[test]
fn voided_rounds_leave_no_trace_in_the_calibration() {
    let drifts = [60, 24, -12, 6];
    let cast = |name: &str, bites: Vec<Bite>| {
        let mut case = fishing(name);
        let mut job = with_catches(&mut case, &drifts);
        // 第四只留给闪光停机，运行才会自然结束。
        case.setup.encounters[3].ending = crate::game::Ending::SpriteShiny;
        job.debug = false;
        case.setup.bites = bites;
        let (result, device) = play(case, &job, |device| device.world.read_ms = 0);
        assert_eq!(result, Ok(()));
        device.world
    };
    for name in ["continuous", "continuous_tv"] {
        let usual = cast(name, vec![Bite::Hooked(6000)]);
        let expected = results(&usual);
        assert_eq!(expected.len(), 3);
        assert_ne!(expected[0]["executed"], expected[2]["executed"], "要有校正");
        let mut random = Random(41);
        let mut most = 0;
        for _ in 0..12 {
            // 第一次抛竿是测量轮，不看提示。
            let mut bites = vec![Bite::Nothing(5000)];
            let mut misses = 0;
            for _ in 0..4 {
                for _ in 0..random.below(30) {
                    misses += 1;
                    bites.push(match random.below(3) {
                        0 => Bite::Never,
                        // 放弃之后才咬钩，收竿已经来不及。
                        1 => Bite::Hooked(40_000),
                        _ => Bite::Nothing(1000 + random.below(5400)),
                    });
                }
                bites.push(Bite::Hooked(1000 + random.below(5400)));
            }
            most = most.max(misses);
            let world = cast(name, bites);
            assert_eq!(voids(&world), misses);
            let casts = casts(&world);
            let struck = casts.iter().filter(|(_, _, key, _)| key == "A").count();
            assert_eq!(struck, 4, "只有咬钩的四轮收竿");
            // 其余每次抛竿之后的下一键都是重开的 HOME。
            assert!(
                casts
                    .iter()
                    .all(|(_, _, key, _)| key == "A" || key == "HOME")
            );
            let mut actual = results(&world);
            for (actual, expected) in actual.iter_mut().zip(&expected) {
                // 实耗随采集相位有几毫秒出入，其余字段都由计划决定。
                for field in ["actualF1Ms", "actualF2Ms", "actualOverheadMs", "searchUs"] {
                    actual[field] = expected[field].clone();
                }
                for field in ["encounterNameMs", "previousOrdinaryMs"] {
                    let ms = |value: &Value| value[field].as_i64();
                    assert_eq!(ms(actual).is_some(), ms(expected).is_some(), "{field}");
                    actual[field] = expected[field].clone();
                }
            }
            assert_eq!(actual, expected);
        }
        assert!(most > 40, "至少有一组作废很多次：{most}");
    }
}

// SPEC-LOOP / SPEC-FRLG：单轮和复测一次不自行多开一轮，报告原因后结束，之后没有按键。
// 三种作废的原因要分得清。
#[test]
fn a_void_round_ends_the_run_unless_continuous() {
    for mode in ["单轮", "复测一次"] {
        // 看电视的方案目标等待不到 3 秒，不看的有几十秒，两者放弃的原因不同。
        for (name, bite, reason) in [
            ("single", Bite::Nothing(6000), "鱼没有咬钩，本轮作废"),
            ("single", Bite::Never, "没有认出咬钩提示，本轮作废"),
            ("single_tv", Bite::Nothing(6000), "鱼没有咬钩，本轮作废"),
            ("single_tv", Bite::Never, "到目标帧仍未咬钩，本轮作废"),
            (
                "single_tv",
                Bite::Hooked(12_000),
                "到目标帧仍未咬钩，本轮作废",
            ),
        ] {
            let mut case = fishing(name);
            case.mode = mode;
            let job = with_catches(&mut case, &[60]);
            case.setup.bites = vec![bite];
            let (result, device) = play(case, &job, |_| {});
            assert_eq!(result, Err(reason.into()), "{mode} {name} {bite:?}");
            assert_eq!(presses(&device.world).last().unwrap().1, "Y", "{mode}");
            assert!(results(&device.world).is_empty());
        }
    }
    // 复测轮没咬钩同样结束，首轮的结果已经写下。
    let mut case = fishing("verify");
    let job = with_catches(&mut case, &[60, 0]);
    case.setup.bites = vec![Bite::Hooked(6000), Bite::Hooked(6000), Bite::Nothing(6000)];
    let (result, device) = play(case, &job, |_| {});
    assert_eq!(result, Err("鱼没有咬钩，本轮作废".into()));
    assert_eq!(results(&device.world).len(), 1);
}

// 附录 A.5：目标等待很长时，看满脚本的 1000 次仍认不出就作废，不一直等到目标帧。
#[test]
fn an_unseen_prompt_gives_up_before_a_distant_target() {
    for (bite, reason) in [
        (Bite::Never, "没有认出咬钩提示，本轮作废"),
        (Bite::Hooked(17_000), "没有认出咬钩提示，本轮作废"),
    ] {
        let mut case = fishing("single");
        case.advances = 14000;
        let job = with_catches(&mut case, &[60]);
        case.setup.bites = vec![bite];
        let (result, device) = play(case, &job, |_| {});
        assert_eq!(result, Err(reason.into()));
        let (_, _, up) = presses(&device.world).pop().unwrap();
        let waited = device.world.now - up;
        // 松开 Y 后 6400 ms，再加 10 秒。
        assert!((16_400..16_450).contains(&waited), "{waited}");
    }
    // 在放弃之前咬钩就照常等到目标帧。
    let mut case = fishing("single");
    case.advances = 14000;
    let job = with_catches(&mut case, &[60]);
    case.setup.bites = vec![Bite::Hooked(16_000)];
    assert_eq!(play(case, &job, |_| {}).0, Ok(()));
}

// SPEC-LOCK：等咬钩、等目标帧和作废重开期间的任意时刻停止，都不再按键并已归中。
#[test]
fn stopping_while_waiting_for_a_bite_releases_everything() {
    for (bite, name) in [
        (Bite::Hooked(6000), "single"),
        (Bite::Nothing(6000), "continuous"),
        (Bite::Never, "continuous"),
        (Bite::Hooked(6000), "single_tv"),
    ] {
        let until = |stop: Option<u64>| {
            let mut case = fishing(name);
            let job = with_catches(&mut case, &[60]);
            case.setup.bites = vec![bite];
            let (result, device) = play(case, &job, |device| {
                device.world.stop_at = stop.or(device.world.stop_at)
            });
            if let Some(stop) = stop {
                let reason = result.unwrap_err();
                assert!(
                    reason.ends_with(STOPPED),
                    "{name} {bite:?} {stop}：{reason}"
                );
                for (down, key, _) in presses(&device.world) {
                    assert!(down < stop, "{name} 在 {stop} ms 停止后仍按下 {key}");
                }
                assert!(device.world.now <= stop + 10, "{name} {stop}");
            }
            device.world
        };
        // 先找出第一个正式轮的抛竿和下一键。连续模式一直作废，不会自己结束，停在几轮之后。
        let whole = until(name.starts_with("continuous").then_some(400_000));
        let (cast, up, _, next) = casts(&whole)[1].clone();
        for stop in (cast..next + 200).step_by(197) {
            until(Some(stop));
        }
        for stop in [cast, cast + 1, up, up + 1, next, next + 1] {
            until(Some(stop));
        }
    }
}

// SPEC-LOCK：从头到尾任意时刻停止，包括从背包开关电视。
#[test]
fn stopping_at_any_moment_releases_everything() {
    let mut random = Random(414141);
    for name in ["single", "single_tv"] {
        for _ in 0..80 {
            let mut case = fishing(name);
            let job = with_catches(&mut case, &[60]);
            let stop = 5000 + random.below(220_000);
            let (result, device) = play(case, &job, |device| device.world.stop_at = Some(stop));
            if let Err(reason) = &result {
                assert!(reason.contains(STOPPED), "{name} {stop}：{reason}");
            }
            for (down, key, _) in presses(&device.world) {
                assert!(down < stop, "{name} 在 {stop} ms 停止后仍按下 {key}");
            }
        }
    }
}

// 从背包开电视时，菜单光标可以停在任意一行，逐行确认到 BAG 才按 A。
#[test]
fn the_bag_is_reached_from_any_menu_row() {
    for row in 0..7_u8 {
        let mut case = fishing("single_tv");
        let job = with_catches(&mut case, &[60]);
        case.setup.cursor = row;
        let (result, device) = play(case, &job, |_| {});
        assert_eq!(result, Ok(()), "{row}");
        let rows = presses(&device.world);
        let y = rows.iter().position(|(_, key, _)| *key == "Y").unwrap();
        let x = rows[..y]
            .iter()
            .rposition(|(_, key, _)| *key == "X")
            .unwrap();
        let moves: Vec<_> = rows[x + 1..y].iter().map(|(_, key, _)| *key).collect();
        let step = if row < 2 { "DOWN" } else { "UP" };
        let mut expected = vec![step; usize::from(row.abs_diff(2))];
        expected.extend(["A", "RIGHT", "A", "A", "B", "B", "B", "B", "B", "B"]);
        assert_eq!(moves, expected, "{row}");
    }
}

// 打开背包途中有一键被吞，光标没到预期的行就超时停机，不接着按下一键。
#[test]
fn a_swallowed_key_on_the_way_to_the_bag_stops_the_run() {
    let mut case = fishing("single_tv");
    let job = with_catches(&mut case, &[60]);
    let (_, usual) = play(clone(&case), &job, |_| {});
    let rows = presses(&usual.world);
    let y = rows.iter().position(|(_, key, _)| *key == "Y").unwrap();
    // 抛竿之前依次是 X、两次 DOWN、A、RIGHT、两次 A 和六次 B。
    for (index, key) in [(y - 13, "X"), (y - 12, "DOWN"), (y - 11, "DOWN")] {
        assert_eq!(rows[index].1, key);
        let mut case = clone(&case);
        case.setup.swallowed = vec![index];
        let (result, device) = play(case, &job, |_| {});
        let error = result.unwrap_err();
        assert!(error.contains("菜单光标未到"), "{key}：{error}");
        assert_eq!(presses(&device.world).len(), index + 1, "{key}");
    }
}

// H20：看不到电视首屏、退出后没有回到地图都要停下，不能接着抛竿。
#[test]
fn a_bag_tv_that_goes_wrong_stops_before_casting() {
    let mut case = fishing("single_tv");
    let job = with_catches(&mut case, &[60]);
    let (_, usual) = play(clone(&case), &job, |_| {});
    let rows = presses(&usual.world);
    let y = rows.iter().position(|(_, key, _)| *key == "Y").unwrap();
    // 吞掉打开电视的 A，再吞掉退出的全部 B。
    for (swallowed, reason, last) in [
        (vec![y - 7], "未确认 TEACHY TV 首屏", "A"),
        ((y - 6..y).collect(), "TEACHY TV 退出后未确认地图", "B"),
    ] {
        let mut case = clone(&case);
        case.setup.swallowed = swallowed;
        let (result, device) = play(case, &job, |_| {});
        assert_eq!(result, Err(reason.into()));
        assert_eq!(presses(&device.world).last().unwrap().1, last);
    }
}

// SPEC-FRLG：钓上来的闪光同样停机，之后没有按键。
#[test]
fn a_shiny_on_the_hook_stops_the_run() {
    let mut case = fishing("continuous");
    let job = with_catches(&mut case, &[60]);
    case.setup.encounters[0].ending = crate::game::Ending::SpriteShiny;
    let (result, device) = play(case, &job, |_| {});
    assert_eq!(result, Ok(()));
    let (_, _, key, strike) = casts(&device.world).pop().unwrap();
    assert_eq!(key, "A");
    assert_eq!(presses(&device.world).last().unwrap().0, strike);
    assert!(results(&device.world).is_empty());
}

// 虚拟画面与流程的约定：咬钩提示停到按 A，没咬钩的提示不会进入战斗。
#[test]
fn the_virtual_rod_only_battles_after_a_hook() {
    for (bite, battles) in [(Bite::Hooked(900), true), (Bite::Nothing(900), false)] {
        let mut case = fishing("single");
        case.setup.bites = vec![bite];
        let mut game = Game::new(case.setup);
        game.key(0, "Y");
        game.key(5000, "A");
        let shown = game.scene(20_000);
        assert_eq!(matches!(shown, Scene::Battle { .. }), battles, "{bite:?}");
    }
}
