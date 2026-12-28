//! Issue #37：普通草丛 75 个地点的数据、放行条件和整条流程。
//!
//! 没有站位的地点在正式入口拿不到方案，这里用 [`Plan::for_route`] 直接给出路线，
//! 离线核对它们的按键和反查。
//! 确认站位后，把地点加进 `only_routes_in_the_table_get_a_plan` 的放行名单，这里的用例不用改。
use super::{Random, device, matches_the_script, presses, results};
use crate::device::{run_job, summary};
use crate::game::{Case, Encounter, Ending, Grown, World};
use frlg_automation::{
    builtin_images::{find_label, species_name_labels},
    flow::{Job, ROUTES, Route, Target},
    grass::{Capture, Plan},
    project::{PlanSummary, RunOptions},
};
use frlg_rng::{
    Ivs, data, lcrng, planner,
    pokemon::{EncounterType, encounter_slot, gender, shiny},
    stats::stat_value,
};
use serde_json::json;

/// 路线表支持的版本和主机，次序与路线表相同，Switch 2 在前。
pub(super) const GAMES: [&str; 4] = ["fr_nx2", "lg_nx2", "fr_nx", "lg_nx"];
/// #46：Switch 1 各行原因的开头。
pub(super) const NO_PAGES: &str = "缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片";

/// 站位没有确认的地点不能运行的原因，前端按原文换成自己的用语。
pub(super) fn waiting_reason(game: &str) -> String {
    let rest = if game.starts_with("lg") {
        "缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位"
    } else {
        "待实机确认站位"
    };
    if game.ends_with("nx2") {
        rest.into()
    } else {
        format!("{NO_PAGES}，{rest}")
    }
}

fn grass_routes() -> Vec<(&'static Route, &'static str)> {
    wild_routes("Grass")
}

/// 该版本某地点的物种。
fn species_at(route: &Route, location: &str, category: &str) -> Vec<u16> {
    data::encounter_species(location, category, route.game)
}

/// #45：对照场景按火红的启动表写成。叶绿换成同一启动模式里时刻最接近的 Seed，其余不变。
pub(super) fn use_version(case: &mut Case, game: &str) {
    if game.starts_with("lg") {
        case.seed = match case.seed_mode {
            8 => "12BB",
            0 => "997D",
            other => panic!("没有为模式 {other} 选过叶绿的 Seed"),
        };
    }
}

/// 各版本和主机里该遭遇方式的全部路线和地点，与冲浪用例共用。
pub(super) fn wild_routes(wanted: &str) -> Vec<(&'static Route, &'static str)> {
    let rows = ROUTES.iter().filter_map(|route| match route.target {
        Target::Wild {
            location, category, ..
        } if category == wanted => Some((route, location)),
        _ => None,
    });
    // 狩猎地带也属草丛类别，但走法和抓捕都不同。
    rows.filter(|(_, location)| !location.starts_with("Safari Zone"))
        .collect()
}

pub(super) fn plan_at(
    case: &Case,
    game: &str,
    category: &str,
    location: &str,
    species: u16,
) -> PlanSummary {
    PlanSummary {
        game: game.into(),
        category: category.into(),
        location: location.into(),
        species_id: species,
        ..summary(case)
    }
}

pub(super) fn job_at(case: &Case, route: &'static Route, species: u16) -> Job {
    let Target::Wild {
        location, category, ..
    } = route.target
    else {
        panic!("不是野生遭遇");
    };
    let plan = plan_at(case, route.game, category, location, species);
    // 共用的场景按火红生成其余参数，方案换成这条路线的。
    let base = Case {
        setup: case.setup.clone(),
        seed: "B744",
        seed_mode: 8,
        advances: 11985,
        ..*case
    };
    Job {
        plan: Plan::for_route(route, &plan).unwrap(),
        ..device::job(&base)
    }
}

// 地点取自内置遭遇表，去掉狩猎地带和搜索不支持的未知图腾，一个不多也一个不少。
#[test]
fn the_table_has_every_ordinary_grass_place() {
    for game in GAMES {
        let expected: Vec<_> = data::encounter_keys(game)
            .into_iter()
            .filter(|(location, category)| {
                category == "Grass"
                    && !location.starts_with("Safari Zone")
                    && data::encounter_species(location, category, game)
                        .iter()
                        .all(|&id| planner::species_issue(id).is_none())
            })
            .map(|(location, _)| location)
            .collect();
        let mut actual: Vec<_> = grass_routes()
            .iter()
            .filter(|(route, _)| route.game == game)
            .map(|(_, place)| *place)
            .collect();
        actual.sort_unstable();
        assert_eq!(actual, expected, "{game}");
        assert_eq!(actual.len(), 75, "{game}");
    }
}

// 附录 A.5：各地点的触发键和补偿都与华蓝洞窟 1F 相同。对照数据用例会扣掉实际执行的等待，
// 看不出补偿写错，所以在这里逐行核对。
#[test]
fn every_place_shares_the_measured_offsets() {
    let first = &ROUTES[0];
    for (route, location) in grass_routes() {
        assert_eq!(route.offset, first.offset, "{location}");
        assert_eq!(route.tv, first.tv, "{location}");
        assert_eq!(route.trigger, first.trigger, "{location}");
        assert_eq!(route.kind, first.kind, "{location}");
        assert_eq!(route.party, first.party, "{location}");
    }
}

// R.5 / SPEC-FRLG：没有站位的地点说明原因并拒绝，与神秘礼物和目标物种无关。中英文地点名结论相同。
#[test]
fn places_without_a_confirmed_standing_never_get_a_plan() {
    let case = super::case("single");
    for (route, location) in grass_routes() {
        let zh = data::game_text()["location_en_to_zh"][location]
            .as_str()
            .unwrap();
        for species in data::encounter_species(location, "Grass", route.game) {
            for name in [location, zh] {
                for gift in [false, true] {
                    let plan = plan_at(&case, route.game, "Grass", name, species);
                    let options = RunOptions {
                        mystery_gift_enabled: gift,
                        ..Default::default()
                    };
                    let found = Plan::new(&plan, &options).err();
                    if route.blocked.is_some() {
                        // 华蓝洞窟 1F 的站位在火红上实测过，Switch 1 只差系统画面。
                        let reason = match (route.game, location) {
                            ("fr_nx", "Cerulean Cave 1F") => NO_PAGES.into(),
                            _ => waiting_reason(route.game),
                        };
                        assert_eq!(route.blocked, Some(&*reason), "{name}");
                        assert_eq!(found.as_deref(), route.blocked, "{name}");
                    } else {
                        assert_eq!(found.is_some(), gift, "{name} {found:?}");
                    }
                }
            }
        }
    }
}

// R.5：逐个目标列出战斗和能力页要用的标签，缺一个都会在按过键之后才失败。
// 流程自己的提示图由网关按 `labels` 核对。
#[test]
fn every_label_needed_by_a_grass_target_is_built_in() {
    let known = |label: &str| find_label(label).is_some();
    let mut common = vec!["野生出现", "公图标", "母图标", "LV_个位_空"]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    common.extend(data::NATURES.iter().map(|name| format!("性格{name}")));
    for (route, _) in grass_routes() {
        common.extend(frlg_automation::flow::labels(route).map(str::to_owned));
    }
    common.sort_unstable();
    common.dedup();
    for stat in ["LV", "HP", "ATK", "DEF", "SPA", "SPD", "SPE"] {
        common.extend((0..=9).map(|digit| format!("{stat}_个位_{digit}")));
        let first = u8::from(stat == "LV");
        common.extend((first..=9).map(|digit| format!("{stat}_十位_{digit}")));
        // 能力值可以到三位数，喂糖后更常见。HP 最高 4 开头，其余 3 开头。
        let hundreds = match stat {
            "LV" => 0,
            "HP" => 4,
            _ => 3,
        };
        common.extend((1..=hundreds).map(|digit| format!("{stat}_百位_{digit}")));
    }
    for label in &common {
        assert!(known(label), "缺少 {label}");
    }
    species_labels_are_built_in("Grass");
}

/// 该遭遇方式各地点每种宝可梦的精灵图和名字标签都已内置。
pub(super) fn species_labels_are_built_in(category: &str) {
    for (route, location) in wild_routes(category) {
        species_labels_are_built_in_for(route, location, category);
    }
}

/// 同上，只核对一行。
pub(super) fn species_labels_are_built_in_for(route: &Route, location: &str, category: &str) {
    for id in species_at(route, location, category) {
        let prefix = format!("{id:03}_");
        let sprites: Vec<_> = frlg_automation::builtin_images::builtin_labels()
            .iter()
            .map(|label| label.name)
            .filter(|name| name.starts_with(&prefix))
            .collect();
        let [normal, bright] = sprites[..] else {
            panic!("{location} 图鉴 {id} 的精灵图应为普通和闪光各一张：{sprites:?}");
        };
        assert_eq!(format!("{normal}_闪"), bright, "{location}");
        for label in species_name_labels(id).unwrap() {
            assert!(
                find_label(&label).is_some(),
                "{location} 图鉴 {id} 缺少 {label}"
            );
        }
    }
}

/// 甜甜香气在某一帧生成的个体。这里按生成顺序正推，与流程里的反查互相独立。
pub(super) struct Wild {
    game: &'static str,
    pub species: u16,
    level: u8,
    nature: u8,
    gender: u8,
    pub(super) pid: u32,
    pub(super) ivs: Ivs,
}

/// `method` 为 1、2 或 4，区别在两个个体值字的取法。
pub(super) fn wild(
    (route, location): (&'static Route, &str),
    seed: u16,
    advances: u32,
    method: u8,
) -> Wild {
    let game = route.game;
    let (category, _) = route.target.place();
    let area = data::encounter(location, category, game).unwrap();
    let kind = EncounterType::from_name(category);
    let mut state = lcrng::jump(u32::from(seed), advances);
    let mut next = || u32::from(lcrng::next_u16(&mut state));
    let slot = &area.slots[encounter_slot(next(), kind)];
    let span = u32::from(slot.max_level - slot.min_level) + 1;
    let level = slot.min_level + (next() % span) as u8;
    let nature = next() % 25;
    let pid = loop {
        let low = next();
        let pid = next() << 16 | low;
        if pid % 25 == nature {
            break pid;
        }
    };
    let words = [next(), next(), next()];
    let (first, second) = match method {
        1 => (words[0], words[1]),
        2 => (words[1], words[2]),
        _ => (words[0], words[2]),
    };
    let iv = |word: u32, index: u32| (word >> (index * 5) & 31) as u8;
    Wild {
        game,
        species: slot.species,
        level,
        nature: nature as u8,
        gender: gender(pid, data::personal(slot.species, Some(game)).gender_ratio),
        pid,
        // 顺序为 HP、攻击、防御、特攻、特防、速度，速度在第二个字的最低位。
        ivs: [
            iv(first, 0),
            iv(first, 1),
            iv(first, 2),
            iv(second, 1),
            iv(second, 2),
            iv(second, 0),
        ],
    }
}

impl Wild {
    fn stats(&self, level: u8) -> [u16; 6] {
        let base = data::personal(self.species, Some(self.game)).stats;
        let nature = Some(usize::from(self.nature));
        std::array::from_fn(|i| stat_value(i, base[i], self.ivs[i], 0, level, nature))
    }

    /// 虚拟游戏里的这一只，糖足够喂到 100 级。
    pub(super) fn encounter(&self) -> Encounter {
        let grown: Vec<_> = (self.level + 1..=100)
            .map(|level| Grown {
                level,
                stats: self.stats(level),
                learn: None,
                evolves: false,
                other: None,
                shiny: false,
            })
            .collect();
        Encounter {
            species: self.species,
            nature: self.nature,
            gender: self.gender,
            level: self.level,
            stats: self.stats(self.level),
            ending: Ending::Caught,
            grown: Vec::leak(grown),
        }
    }
}

// SPEC-FRLG：每个地点都跑完整条流程。落点偏离目标几十帧、三种方法都可能出现，
// 等级低时会先反查出多只，喂糖后必须剩下真实的那一只。按键时刻与草丛对照数据一致。
#[test]
fn every_place_follows_the_script_and_finds_the_true_individual() {
    let fed = follows_the_script_everywhere("Grass", Random(37), |_, _| {}, |_, _| {});
    assert!(fed > 0, "没有一次走到喂糖");
}

/// 该遭遇方式的每个地点各跑看电视和不看电视两种，返回走到喂糖的次数。
/// `edit` 按序号改场景，`check` 在每次跑完后追加核对。
pub(super) fn follows_the_script_everywhere(
    category: &str,
    mut random: Random,
    edit: impl Fn(usize, &mut Case),
    check: impl Fn(&World, &str),
) -> usize {
    let mut fed = 0;
    for (index, (route, location)) in wild_routes(category).into_iter().enumerate() {
        for (name, tv) in [("single", "no_tv"), ("single_tv", "tv")] {
            let mut case = super::case(name);
            case.debug = false;
            use_version(&mut case, route.game);
            let seed = u16::from_str_radix(case.seed, 16).unwrap();
            let method = [1, 2, 4][random.below(3) as usize];
            let (advances, mon) = loop {
                let at = case.advances as u32 + random.below(180) as u32 - 90;
                let mon = wild((route, location), seed, at, method);
                // 真正的闪光另有停机用例。首次反查的候选里混有闪光时按规则不喂糖，也不在这里核对。
                let shown = mon.encounter();
                let read = Capture {
                    species: shown.species,
                    nature: shown.nature,
                    gender: shown.gender,
                    level: shown.level,
                    stats: shown.stats,
                };
                let plan = job_at(&case, route, mon.species).plan;
                let hits = plan.search(read, || Ok(())).unwrap();
                if shiny(mon.pid, case.tsv) == 0
                    && hits.iter().all(|hit| shiny(hit.pid, case.tsv) == 0)
                {
                    break (at, mon);
                }
            };
            let encounter = mon.encounter();
            case.setup.candies = encounter.grown.len();
            case.setup.encounters = vec![encounter];
            edit(index, &mut case);
            let job = job_at(&case, route, mon.species);
            let world = matches_the_script(case, &job, tv);
            let result = &results(&world)[0];
            let context = format!(
                "{} {location} {tv} {advances} 方法 {method}：{result}",
                route.game
            );
            fed += usize::from(result["candies"].is_array());
            let candidates = result["candidates"].as_array().unwrap();
            assert!(
                candidates.iter().any(|hit| hit["advances"] == advances
                    && hit["seed"] == json!(format!("{seed:04X}"))
                    && hit["ivs"] == json!(mon.ivs)
                    && hit["method"] == 100 + method),
                "{context}"
            );
            // 个体值完全相同的几只喂糖也分不开，按多解停机。其余必须唯一。
            let first = &candidates[0]["ivs"];
            assert!(
                candidates.len() == 1 || candidates.iter().all(|hit| &hit["ivs"] == first),
                "{context}"
            );
            check(&world, &context);
        }
    }
    fed
}

// SPEC-LOCK：新地点同样在任意时刻停止后归中，之后没有按键。
#[test]
fn stopping_at_a_new_place_releases_everything() {
    // 每个版本和主机各抽 60 次，互不占用次数。
    for game in GAMES {
        let mut random = Random(3737);
        let mut routes = grass_routes();
        routes.retain(|(route, _)| route.game == game);
        for _ in 0..60 {
            let (route, location) = routes[random.below(routes.len() as u64) as usize];
            let mut case = super::case("single");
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
                assert!(
                    reason.contains(device::STOPPED),
                    "{location} {stop}：{reason}"
                );
            }
            // `presses` 已核对每次按下都有归中。
            for (down, key, _) in presses(&device.world) {
                assert!(down < stop, "{location} 在 {stop} ms 停止后仍按下 {key}");
            }
        }
    }
}
