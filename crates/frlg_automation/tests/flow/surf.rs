//! Issue #38：冲浪 45 个地点的数据、放行条件，以及画面持续浮动时的整条流程。
//!
//! 没有站位的地点在正式入口拿不到方案，这里直接给出路线离线核对，做法与草丛用例相同。
use super::grass::{
    GAMES, follows_the_script_everywhere, job_at, plan_at, species_labels_are_built_in,
    use_version, wild, wild_routes,
};
use super::{Random, presses, results, trigger, unstable};
use crate::device::{STOPPED, run_job};
use crate::game::{Case, World, learned};
use frlg_automation::{
    flow::{Need, ROUTES},
    grass::Plan,
    project::RunOptions,
};
use frlg_rng::data;

/// 每档停留的毫秒数：一直站不稳的，以及能站稳 1 秒以上、学得到参照但随后又变样的。
const WAVES: [u64; 5] = [100, 700, 1100, 1700, 2600];

/// 浮在水面上的一个场景。
pub(super) fn afloat(name: &str, wave_ms: u64) -> Case {
    let mut case = super::case(name);
    case.setup.afloat = true;
    case.setup.wave_ms = wave_ms;
    case
}

// 地点取自内置遭遇表，去掉狩猎地带，一个不多也一个不少。
#[test]
fn the_table_has_every_surfing_place() {
    for game in GAMES {
        let expected: Vec<_> = data::encounter_keys(game)
            .into_iter()
            .filter(|(location, category)| {
                category == "Surfing" && !location.starts_with("Safari Zone")
            })
            .map(|(location, _)| location)
            .collect();
        let mut actual: Vec<_> = wild_routes("Surfing")
            .iter()
            .filter(|(route, _)| route.game == game)
            .map(|(_, place)| *place)
            .collect();
        actual.sort_unstable();
        assert_eq!(actual, expected, "{game}");
        assert_eq!(actual.len(), 45, "{game}");
    }
}

// 附录 A.5：触发键和补偿与草丛相同。对照数据用例会扣掉实际执行的等待，看不出补偿写错，所以逐行核对。
// 每行都要提醒玩家先到水面上再存档。
#[test]
fn every_place_shares_the_grass_offsets_and_needs_water() {
    let first = &ROUTES[0];
    for (route, location) in wild_routes("Surfing") {
        assert_eq!(route.offset, first.offset, "{location}");
        assert_eq!(route.tv, first.tv, "{location}");
        assert_eq!(route.trigger, first.trigger, "{location}");
        assert_eq!(route.kind, first.kind, "{location}");
        assert_eq!(route.party, first.party, "{location}");
        assert!(route.needs.contains(&Need::OnWater), "{location}");
        for need in first.needs {
            assert!(
                matches!(need, Need::Standing(_)) || route.needs.contains(need),
                "{location} 缺少 {need:?}"
            );
        }
    }
    for route in ROUTES {
        let surfing = wild_routes("Surfing")
            .iter()
            .any(|(row, _)| std::ptr::eq(*row, route));
        assert_eq!(route.needs.contains(&Need::OnWater), surfing);
    }
}

// R.5 / SPEC-FRLG：没有站位的地点说明原因并拒绝，与神秘礼物和目标物种无关。中英文地点名结论相同。
#[test]
fn places_without_a_confirmed_standing_never_get_a_plan() {
    let case = super::case("single");
    for (route, location) in wild_routes("Surfing") {
        let zh = data::game_text()["location_en_to_zh"][location]
            .as_str()
            .unwrap();
        for species in data::encounter_species(location, "Surfing", route.game) {
            for name in [location, zh] {
                for gift in [false, true] {
                    let plan = plan_at(&case, route.game, "Surfing", name, species);
                    let options = RunOptions {
                        mystery_gift_enabled: gift,
                        ..Default::default()
                    };
                    let found = Plan::new(&plan, &options).err();
                    if route.blocked.is_some() {
                        // 前端按原文换成自己的用语。
                        let reason = match route.game {
                            "fr_nx2" => "待实机确认站位",
                            _ => "缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位",
                        };
                        assert_eq!(route.blocked, Some(reason), "{name}");
                        assert_eq!(found.as_deref(), route.blocked, "{name}");
                    } else {
                        assert_eq!(found.is_some(), gift, "{name} {found:?}");
                    }
                }
            }
        }
    }
}

// R.5：各地点每种宝可梦的精灵图和名字都已内置。数字、性格等共用标签由草丛用例核对。
#[test]
fn every_label_needed_by_a_surfing_target_is_built_in() {
    species_labels_are_built_in("Surfing");
}

/// 抓获后固定连按 22 次 B，间隔与 0.0.3 脚本相同，再按 X 用菜单确认。
fn closes_by_fixed_waits(world: &World, context: &str) {
    let rows = presses(world);
    let ball = trigger(&rows) + 9;
    let closing = &rows[ball..ball + 23];
    assert!(
        closing[..22].iter().all(|(_, key, _)| *key == "B"),
        "{context}"
    );
    assert_eq!(closing[22].1, "X", "{context}");
    for pair in closing.windows(2) {
        assert_eq!(pair[1].0 - pair[0].2, 500 + world.write_ms, "{context}");
    }
}

// SPEC-FRLG：画面一直浮动时每个地点都能跑完整条流程，按键时刻与冲浪对照数据一致，
// 反查出的个体与正推的一致。三种野生方法都可能出现，等级低时会走到喂糖。
#[test]
fn every_place_follows_the_script_while_the_picture_floats() {
    let fed = follows_the_script_everywhere(
        "Surfing",
        Random(38),
        |index, case| {
            case.setup.afloat = true;
            case.setup.wave_ms = WAVES[index % WAVES.len()];
        },
        closes_by_fixed_waits,
    );
    assert!(fed > 0, "没有一次走到喂糖");
}

// Issue #38：浮动较慢时，首轮检查可能恰好在站稳的 1 秒里学到参照，之后的画面却与它不符。
// 有没有学到、浮动多快，都不能让流程停在等地图上，也不能移动任何一键。
#[test]
fn a_reference_learned_afloat_never_holds_up_the_run() {
    let (route, location) = wild_routes("Surfing")[0];
    for name in ["single", "single_tv", "tv_menu", "continuous_tv"] {
        let run_with = |wave_ms: u64, known: bool| {
            let mut case = afloat(name, wave_ms);
            case.mode = "单轮";
            let seed = u16::from_str_radix(case.seed, 16).unwrap();
            let mon = wild((route, location), seed, case.advances as u32 + 6, 1);
            let encounter = mon.encounter();
            case.setup.candies = encounter.grown.len();
            case.setup.encounters = vec![encounter];
            let job = job_at(&case, route, mon.species);
            let (result, device) = run_job(case, &job, |device| {
                device.map = if known { learned() } else { unstable() };
            });
            assert_eq!(result, Ok(()), "{name} {wave_ms} {known}");
            closes_by_fixed_waits(&device.world, name);
            let rows: Vec<_> = presses(&device.world)
                .into_iter()
                .map(|(down, key, up)| (down, key.to_owned(), up))
                .collect();
            (rows, results(&device.world))
        };
        let usual = run_with(100, false);
        for wave_ms in WAVES {
            for known in [false, true] {
                assert!(
                    run_with(wave_ms, known) == usual,
                    "{name} 每档 {wave_ms} ms，学到参照：{known}"
                );
            }
        }
    }
}

// SPEC-LOCK：浮动画面下任意时刻停止，之后不再按键并已归中。
#[test]
fn stopping_afloat_releases_everything() {
    // 两个版本各抽 60 次，互不占用次数。
    for game in GAMES {
        let mut random = Random(3838);
        let mut routes = wild_routes("Surfing");
        routes.retain(|(route, _)| route.game == game);
        for index in 0..60 {
            let (route, location) = routes[random.below(routes.len() as u64) as usize];
            let mut case = afloat("single", WAVES[index % WAVES.len()]);
            use_version(&mut case, route.game);
            let seed = u16::from_str_radix(case.seed, 16).unwrap();
            let mon = wild((route, location), seed, case.advances as u32 + 5, 1);
            let encounter = mon.encounter();
            case.setup.candies = encounter.grown.len();
            case.setup.encounters = vec![encounter];
            let job = job_at(&case, route, mon.species);
            let stop = 5000 + random.below(200_000);
            let (result, device) = run_job(case, &job, |device| device.world.stop_at = Some(stop));
            if let Err(reason) = &result {
                assert!(reason.contains(STOPPED), "{location} {stop}：{reason}");
            }
            for (down, key, _) in presses(&device.world) {
                assert!(down < stop, "{location} 在 {stop} ms 停止后仍按下 {key}");
            }
        }
    }
}
