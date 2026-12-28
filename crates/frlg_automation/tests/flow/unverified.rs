//! Issue #104：未经实机验证的路线从 HOME 起完整跑一遍。首轮检查、重开、抓捕、读能力和反查都在内，
//! 四个版本的每类目标都跑，闪光一次也不能因重开丢掉。
use super::{
    gift, is_verified, presses, results, roaming, safari, sound, starter,
    togepi::{self, TOGEPI},
};
use crate::device::{STOPPED, Virtual, run_from_home};
use crate::game::{Case, Ending, Scene, Trip};
use frlg_automation::{
    flow::{Job, Kind, Mode, ROUTES, Route, Target},
    grass::Plan,
    project::PlanSummary,
};
use std::collections::BTreeMap;

/// 一直等待或一直重来的错误在这一刻强行停止，用例因此失败而不是卡住（虚拟毫秒）。
const LIMIT: u64 = 20_000_000;

pub(super) fn copy(case: &Case) -> Case {
    Case {
        setup: case.setup.clone(),
        ..*case
    }
}

/// 同一个方案重新生成一份，路线换成 `route`。
fn plan_on(job: &Job, route: &'static Route) -> Plan {
    let plan = &job.plan;
    let (category, location) = route.target.place();
    let method = match location {
        Some(_) => "All Wild Methods",
        None => "Static 1",
    };
    let summary = PlanSummary {
        game: route.game.into(),
        method: method.into(),
        category: category.into(),
        location: location.unwrap_or_default().into(),
        species_id: plan.target_species,
        seed: format!("{:04X}", plan.target_seed().value),
        advances: plan.target_advances() as u64,
        seed_mode: plan.mode,
        can_start: true,
        route_summary: String::new(),
    };
    Plan::for_route(route, &summary).unwrap()
}

/// 同一个任务，轮次策略换成 `mode`。
pub(super) fn in_mode(job: &Job, mode: Mode) -> Job {
    let plan = plan_on(job, job.plan.route());
    Job { plan, mode, ..*job }
}

/// 同一目标在 Switch 1 上的行。
fn on_switch_1(route: &'static Route) -> &'static Route {
    let at = ROUTES.iter().position(|row| std::ptr::eq(row, route));
    let twin = &ROUTES[at.unwrap() + ROUTES.len() / 2];
    assert_eq!(route.game, format!("{}2", twin.game));
    twin
}

/// 每个版本、每种主机、每类目标的场景。能运行的才列，凤王和叶绿的代欧奇希斯不在其中。
pub(super) fn scenes() -> Vec<(Case, Job)> {
    // 草丛、冲浪、钓竿和狩猎地带四个版本都有，其余只有 Switch 2 的。
    let mut all: Vec<_> = sound::battles()
        .into_iter()
        .map(|row| (row.1, row.2))
        .collect();
    for index in 0..26 {
        let case = gift::scene(index, false).0;
        let job = gift::job(&case, index);
        all.push((case, job));
    }
    for scenario in starter::Scenario::all() {
        for flipped in [false, true] {
            let case = scenario.single(flipped).0;
            let job = scenario.job(&case);
            all.push((case, job));
        }
    }
    for (game, species) in roaming::both() {
        let case = roaming::scene_in(game, species, false, &[Ending::Caught]);
        let job = roaming::job(&case, species);
        all.push((case, job));
    }
    for game in roaming::GAMES {
        let case = togepi::scene_in(game, false, &[0], togepi::direct_in(game, false));
        let job = roaming::job(&case, TOGEPI);
        all.push((case, job));
    }
    let twins: Vec<_> = all
        .iter()
        .filter(|(_, job)| {
            job.plan.route().game.ends_with("nx2")
                && matches!(job.plan.route().target, Target::Static { .. })
        })
        .map(|(case, job)| {
            let plan = plan_on(job, on_switch_1(job.plan.route()));
            (copy(case), Job { plan, ..*job })
        })
        .collect();
    all.extend(twins);
    all.extend(safari::unverified_scenes());
    all.retain(|(_, job)| job.plan.route().blocked.is_none());
    all
}

pub(super) fn name(job: &Job) -> String {
    let route = job.plan.route();
    format!(
        "{} {} {}",
        route.game,
        route.target.place().0,
        job.plan.target_species
    )
}

/// 与实机一致的图库：没有喷雾用完的提示。
fn play(case: Case, job: &Job) -> (Result<(), String>, Virtual) {
    run_from_home(case, job, |device| {
        device.world.stop_at = Some(LIMIT);
        device.lacks = Some("喷雾用完");
    })
}

// 四个版本的每类目标：从正在游戏的画面起，首轮检查、第 0 轮、正式轮、抓捕或领取、读能力、反查一路走完。
// 结果只在未验证的路线上写标记。
#[test]
fn every_kind_of_target_runs_from_home_to_the_search() {
    let mut kinds = BTreeMap::new();
    for (case, job) in scenes() {
        let (route, context) = (job.plan.route(), name(&job));
        let (result, device) = play(case, &in_mode(&job, Mode::Single));
        assert_eq!(result, Ok(()), "{context}");
        let stored = results(&device.world);
        let last = stored.last().unwrap();
        assert!(
            !last["candidates"].as_array().unwrap().is_empty(),
            "{context}"
        );
        for value in &stored {
            let mark = (!is_verified(route)).then_some(&serde_json::Value::Bool(true));
            assert_eq!(value.get("unverified"), mark, "{context}");
        }
        assert_eq!(device.world.game.lost, 0, "{context}");
        *kinds
            .entry((route.game, route.target.place().0))
            .or_insert(0) += 1;
    }
    // 每个版本：草丛和钓竿含狩猎地带，中央区、东区草丛和三种钓竿各一处；另有冲浪、定点、神兽、配信、化石、领取、兑奖、御三家、游走。
    for game in ["fr_nx2", "lg_nx2", "fr_nx", "lg_nx"] {
        let event = if game.starts_with("lg") { 1 } else { 2 };
        for (category, count) in [
            ("Grass", 3),
            ("Surfing", 1),
            ("OldRod", 2),
            ("GoodRod", 2),
            ("SuperRod", 2),
            ("Stationary", 3),
            ("Legend", 4),
            ("Event", event),
            ("Fossil", 3),
            ("Gift", 6),
            ("GameCorner", 5),
            ("Starter", 6),
            ("Roaming", 3),
        ] {
            assert_eq!(
                kinds.get(&(game, category)),
                Some(&count),
                "{game} {category}"
            );
        }
    }
}

// SPEC-FRLG / #104 验收：连续校准第一轮遇闪，或先重开一轮再遇闪，闪光都不能被重开或被 HOME 关掉。
#[test]
fn a_shiny_is_never_lost_on_any_unverified_route() {
    let (mut runs, mut kept, mut restarted) = (0, 0, 0);
    let unverified = scenes()
        .into_iter()
        .filter(|(_, job)| job.plan.route().unverified);
    for (case, job) in unverified {
        let battle = job.plan.route().kind;
        let endings: &[Ending] = match battle {
            Kind::Gift { .. } | Kind::Starter => &[Ending::SummaryShiny],
            _ => &[Ending::SpriteShiny, Ending::LateShiny, Ending::SummaryShiny],
        };
        for &ending in endings {
            for ordinary in [0, 1] {
                let context = format!("{} {ending:?} 前有 {ordinary} 轮", name(&job));
                let mut case = copy(&case);
                let first = case.setup.encounters[0];
                let shiny = crate::game::Encounter { ending, ..first };
                case.setup.encounters = vec![first; ordinary];
                case.setup.encounters.push(shiny);
                if let Some(Trip::Egg(egg)) = &mut case.setup.trip
                    && ordinary == 1
                {
                    // 先抓的那只核对 Seed，孵出来的才出闪。
                    egg.hatch.ending = Ending::SummaryShiny;
                }
                let job = in_mode(&job, Mode::Continuous);
                let (result, device) = play(case, &job);
                assert_eq!(device.world.game.lost, 0, "{context}");
                assert_ne!(result, Err(STOPPED.into()), "{context}");
                runs += 1;
                // 首轮就多解停机的不会走到第二轮，没有遇到闪光。
                let said = device.world.trace.iter();
                let said = said.filter(|(_, text)| text.contains("检测到闪光，保留现场"));
                kept += said.count();
                restarted += usize::from(results(&device.world).len() == 1 && result.is_ok());
                if ordinary == 0 {
                    assert_eq!(result, Ok(()), "{context}");
                    assert!(results(&device.world).is_empty(), "{context}");
                }
            }
        }
    }
    println!("未验证路线遇闪 {runs} 次，保留现场 {kept} 次，其中先重开过一轮 {restarted} 次");
    assert!(
        kept * 2 > runs && restarted > 100,
        "{runs} {kept} {restarted}"
    );
}

// #104：没有喷雾用完的图片时，走完一瓶没有遇到就先确认仍在地图上，再作废重开。
// 不补喷雾，也不会去问图库里没有的标签（虚拟设备会当场报错）。
#[test]
fn a_beast_not_met_within_one_bottle_restarts_the_round() {
    for mode in [Mode::Single, Mode::Continuous] {
        let mut case = roaming::scene_in("fr_nx2", 243, false, &[Ending::Caught]);
        roaming::beast(&mut case).meets = vec![u32::MAX];
        let job = roaming::job(&case, 243);
        let (result, device) = run_from_home(case, &in_mode(&job, mode), |device| {
            device.world.stop_at = Some(1_500_000);
            device.lacks = Some("喷雾用完");
        });
        let count = |text: &str| roaming::count(&device.world, text);
        assert_eq!(count("喷雾用完，补一瓶"), 0);
        if mode == Mode::Single {
            assert_eq!(result, Err("喷雾步数走完，没有遇到目标，本轮作废".into()));
        } else {
            assert_eq!(result, Err(STOPPED.into()));
            assert!(count("第 1 轮作废，喷雾步数走完，没有遇到目标") >= 2);
        }
        assert_eq!(device.world.game.lost, 0);
    }
}

// #104：对方逃跑后照常续寻，写明喷雾用完后不会自动补。
#[test]
fn a_fled_beast_is_searched_on_with_a_warning() {
    let mut case = roaming::scene_in("lg_nx2", 244, false, &[Ending::Fled, Ending::Caught]);
    roaming::beast(&mut case).meets = vec![roaming::FIRST_LEG - 1, 4];
    let job = roaming::job(&case, 244);
    let (result, device) = play(case, &job);
    assert_eq!(result, Ok(()));
    assert_eq!(
        roaming::count(&device.world, "警告 认不出喷雾用完的提示"),
        1
    );
}

/// 从头跑一个场景，只关心首轮检查。
fn inspect(game: &str, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
    let (case, job) = scenes()
        .into_iter()
        .find(|(_, job)| job.plan.route().game == game)
        .unwrap();
    run_from_home(case, &job, |device| {
        device.world.stop_at = Some(LIMIT);
        edit(device);
    })
}

// #104：Switch 1 的关闭确认和选择用户等满原有期限才按下一键，叶绿等满片头才在标题按 A。
// 按键与认得画面时完全相同。
#[test]
fn unseen_pages_only_change_the_waits() {
    let keys = |game: &str| {
        let (result, device) = inspect(game, |_| {});
        assert_eq!(result, Ok(()), "{game}");
        let rows = presses(&device.world);
        // 首轮检查到第 0 轮的 HOME 为止。
        let end = rows.iter().skip(1).position(|row| row.1 == "HOME").unwrap() + 1;
        let rows: Vec<_> = rows[..=end]
            .iter()
            .map(|row| (row.0, row.1.to_owned(), row.2))
            .collect();
        rows
    };
    let names = |rows: &[(u64, String, u64)]| -> Vec<String> {
        rows.iter().map(|row| row.1.clone()).collect()
    };
    let gap = |rows: &[(u64, String, u64)], at: usize| rows[at + 1].0 - rows[at].2;
    let usual = keys("fr_nx2");
    // HOME、X 关闭、A 确认、A 启动、A 选人，火红再按一次 A 跳过片头，然后 A 离开标题。
    assert_eq!(names(&usual)[..7], ["HOME", "X", "A", "A", "A", "A", "A"]);
    for (game, dialogs, title) in [
        ("fr_nx", false, true),
        ("lg_nx2", true, false),
        ("lg_nx", false, false),
    ] {
        let rows = keys(game);
        let mut expected = names(&usual);
        if !title {
            // 不认片头，也就不去跳过它。
            expected.remove(5);
        }
        assert_eq!(names(&rows), expected, "{game}");
        let near = |at: usize, ms: u64| (ms..ms + 60).contains(&gap(&rows, at));
        assert_eq!(near(1, 4000), !dialogs, "{game} 关闭确认");
        assert_eq!(near(3, 15_000), !dialogs, "{game} 选择用户");
        assert_eq!(near(4, 50_000), !title, "{game} 标题");
    }
}

// FR-79 / #104：等满之后画面属于另一类就停机，不按下一键。
#[test]
fn an_unseen_page_of_the_wrong_kind_stops_before_the_next_key() {
    for (game, keys, shown, reason) in [
        // 按 X 之后画面仍是游戏。
        ("fr_nx", 2, Scene::Map, "画面仍是游戏"),
        // 跳过了选人，直接进了游戏。
        ("fr_nx", 4, Scene::Title, "跳过选择用户"),
        // 选人之后一直停在系统页或黑屏。
        ("lg_nx2", 5, Scene::Home, "画面不是游戏"),
        ("lg_nx2", 5, Scene::Black, "画面不是游戏"),
    ] {
        let (_, usual) = inspect(game, |_| {});
        let at = presses(&usual.world)[keys - 1].2;
        let (result, device) = inspect(game, |device| device.show_at = Some((at, shown)));
        let error = result.unwrap_err();
        assert!(error.contains(reason), "{game} {shown:?}：{error}");
        assert_eq!(presses(&device.world).len(), keys, "{game} {shown:?}");
    }
}

// SPEC-LOCK / #104：在没有样本的页面上等待时停止，立即结束并归中，不再按键。
#[test]
fn stopping_on_an_unseen_page_sends_no_more_keys() {
    for game in ["fr_nx", "lg_nx2", "lg_nx"] {
        let (_, usual) = inspect(game, |_| {});
        let rows = presses(&usual.world);
        for at in 1..5 {
            for stop in [rows[at].0, rows[at].2 + 1, rows[at].2 + 3000] {
                let (result, device) = inspect(game, |device| device.world.stop_at = Some(stop));
                let error = result.unwrap_err();
                assert!(error.contains(STOPPED), "{game} {stop}：{error}");
                assert!(presses(&device.world).iter().all(|row| row.0 < stop));
                assert!(device.world.now <= stop + 10, "{game} {stop}");
            }
        }
    }
}

// #104：没有样本的关闭确认按 A 之后，弹窗迟迟不退时认出来的是背后的 HOME。
// 这不算意外画面，照原有期限等游戏关闭，等不到才停机，期间不补按键。
#[test]
fn home_behind_an_unseen_dialog_is_waited_out() {
    for game in ["fr_nx", "lg_nx"] {
        let (_, usual) = inspect(game, |_| {});
        let pressed = presses(&usual.world)[2].2;
        let (result, device) = inspect(game, |device| {
            device.show_at = Some((pressed, Scene::Close))
        });
        let error = result.unwrap_err();
        assert!(!error.contains("意外画面"), "{game}：{error}");
        assert_eq!(presses(&device.world).len(), 3, "{game}");
        let waited = device.world.now - pressed;
        assert!((60_000..61_000).contains(&waited), "{game} {waited}");
    }
}

// R.5 / #104：存档已经领取过御三家时主菜单多出 POKéMON 一行，领取之前 OPTION 的位置变成了 SAVE。
// 首轮检查认出来就停机说明原因，打开菜单之后不再按任何键。
#[test]
fn a_save_with_a_starter_stops_before_the_save_row() {
    let starters = scenes()
        .into_iter()
        .filter(|(_, job)| job.plan.route().kind == Kind::Starter);
    let mut games = std::collections::BTreeSet::new();
    for (mut case, job) in starters {
        let context = name(&job);
        case.setup.claimed = true;
        let (result, device) = play(case, &job);
        let error = result.unwrap_err();
        assert!(error.contains("已经领取过御三家"), "{context}：{error}");
        assert_eq!(presses(&device.world).last().unwrap().1, "X", "{context}");
        games.insert(job.plan.route().game);
    }
    assert_eq!(games.len(), 4);
}
