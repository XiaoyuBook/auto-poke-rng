//! Issue #42：御三家。按键取自 0.0.3 对照数据，个体按方法 1 从启动表正推。
//! 一轮分不清是哪一只时，用最近几轮的候选一起定位（#10 附录 C.5），规则本身的属性见 `locate` 的单元测试。
use super::gift::method_1;
use super::grass::use_version;
use super::{Random, case, device, fixture, presses, results};
use crate::device::{STOPPED, Virtual, run_job};
use crate::game::{Case, Encounter, Ending, Game, Scene, Talk, UNREADABLE, starter_case};
use frlg_automation::{
    flow::{Job, Key, Kind, Need, PartySlot, ROUTES, Route, Target, Tv},
    grass::{Calibration, Capture, Measurement, Plan, Timing},
    locate::{Locator, Point},
    project::{PlanSummary, RunOptions},
    scan::{Candidate, Seed, seed_rows},
};
use frlg_rng::{data, planner, pokemon::shiny, stats::stat_value};
use serde_json::{Value, json};

const STARTERS: [u16; 3] = [1, 4, 7];
const GAMES: [&str; 2] = ["fr_nx2", "lg_nx2"];

/// 一直重来时到这一刻强行停止，用例才会失败而不是卡住。每轮约 200 秒。
const LIMIT: u64 = 6_000_000;

/// 该目标在路线表里的那一行。还不能运行，用例绕过 `Route::find` 直接取。
fn route(game: &str, species: u16) -> &'static Route {
    let mut rows = ROUTES.iter().filter(|route| {
        route.game == game
            && matches!(route.target, Target::Static { category: "Starter", species: id, .. } if id == species)
    });
    let row = rows.next().expect("路线表里没有该目标");
    assert!(rows.next().is_none(), "{game} {species} 重复");
    row
}

fn summary(case: &Case, game: &str, species: u16) -> PlanSummary {
    PlanSummary {
        game: game.into(),
        method: "Static 1".into(),
        category: "Starter".into(),
        location: String::new(),
        species_id: species,
        ..device::summary(case)
    }
}

/// 对照数据的按下时刻、键名和松开时刻。
fn reference(name: &str) -> Vec<(u64, String, u64)> {
    let text = fixture(&format!("flow/{name}.no_tv.json"));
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

/// 一只御三家在一个版本上的场景。
#[derive(Clone, Copy)]
pub(super) struct Scenario {
    game: &'static str,
    species: u16,
}

impl Scenario {
    pub(super) fn all() -> impl Iterator<Item = Self> {
        GAMES
            .into_iter()
            .flat_map(|game| STARTERS.map(|species| Self { game, species }))
    }

    fn table(self) -> (Vec<Seed>, usize) {
        let mut like = case("single");
        use_version(&mut like, self.game);
        let rows = seed_rows(self.game, like.seed_mode).unwrap();
        let seed = u16::from_str_radix(like.seed, 16).unwrap();
        let target = rows.iter().position(|row| row.value == seed).unwrap();
        (rows, target)
    }

    /// 离目标 `row` 行、`frames` 帧处的个体。
    fn born(self, (row, frames): (i32, i64)) -> Encounter {
        let (rows, target) = self.table();
        let seed = rows[target.strict_add_signed(row as isize)].value;
        let at = u32::try_from(case("single").advances as i64 + frames).unwrap();
        method_1(self.game, self.species, 5, seed, at).0
    }

    /// 连续校准依次领到这些个体。道具页首行放着糖，也不能去喂。
    fn case(self, mons: &[Encounter]) -> Case {
        let mut case = case("single");
        (case.mode, case.debug) = ("连续校准", false);
        use_version(&mut case, self.game);
        let keys = reference("starter.fr.formal");
        case.setup.starter = true;
        case.setup.candies = 99;
        case.setup.summary_cursor = 0;
        case.setup.encounters = mons.to_vec();
        case.setup.talk = Some(Talk {
            keys: keys
                .into_iter()
                .map(|row| row.1)
                .take_while(|key| key != "X")
                .collect(),
            trigger: reference("starter.fr.round0").len(),
            last: Encounter {
                level: 6,
                ..mons[0]
            },
            refused: false,
        });
        case
    }

    fn plan(self, case: &Case) -> Plan {
        let summary = summary(case, self.game, self.species);
        Plan::for_route(route(self.game, self.species), &summary).unwrap()
    }

    /// 单轮就对准目标的场景和它的方案。`flipped` 时目标帧加 1，奇偶随之翻转。
    pub(super) fn single(self, flipped: bool) -> (Case, PlanSummary) {
        let mut case = self.case(&[self.born((0, 0))]);
        case.mode = "单轮";
        case.advances += u64::from(flipped);
        let summary = summary(&case, self.game, self.species);
        (case, summary)
    }

    pub(super) fn job(self, case: &Case) -> Job {
        let like = super::case("single");
        Job {
            plan: self.plan(case),
            record: case.record,
            tsv: case.tsv,
            ..device::job(&Case {
                mode: case.mode,
                ..like
            })
        }
    }

    fn play(self, case: Case, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
        let job = self.job(&case);
        run_job(case, &job, |device| {
            device.world.stop_at = Some(LIMIT);
            edit(device);
        })
    }

    /// 以目标为中心反查这只个体的全部候选。
    fn hits(self, mon: &Encounter) -> Vec<Candidate> {
        self.plan(&self.case(&[*mon]))
            .search(read(mon), || Ok(()))
            .unwrap()
    }

    /// 首轮反查出多只、都不是闪光的个体，从 `random` 指定处找起。
    fn ambiguous(self, random: &mut Random) -> Encounter {
        for _ in 0..TRIES {
            let mon = self.born((random.below(9) as i32 - 4, random.below(161) as i64 - 80));
            let hits = self.hits(&mon);
            if hits.len() > 1 && hits.iter().all(|hit| shiny(hit.pid, TSV) == 0) {
                return mon;
            }
        }
        panic!("没有找到分不清的个体");
    }

    /// 合法但全部窗口都没有候选的读数。
    fn nowhere(self) -> Encounter {
        let mut random = Random(7);
        for _ in 0..TRIES {
            // 个体值取两端时，同一能力值对应的个体值最少，最容易一个候选也没有。
            let nature = random.below(25) as u8;
            let base = data::personal(self.species, Some(self.game)).stats;
            let mon = Encounter {
                nature,
                stats: std::array::from_fn(|i| {
                    let iv = 31 * random.below(2) as u8;
                    stat_value(i, base[i], iv, 0, 5, Some(nature.into()))
                }),
                ..self.born((0, 0))
            };
            let plan = self.plan(&self.case(&[mon]));
            if plan
                .search(read(&mon), || Ok(()))
                .is_ok_and(|hits| hits.is_empty())
            {
                return mon;
            }
        }
        panic!("没有找到反查无解的读数");
    }
}

const TSV: u16 = 38448;
/// 挑选合用个体最多试几次。规则变了会找不到，要报错而不是一直找。
const TRIES: u32 = 200;

fn read(mon: &Encounter) -> Capture {
    Capture {
        species: mon.species,
        nature: mon.nature,
        gender: mon.gender,
        level: mon.level,
        stats: mon.stats,
    }
}

fn copy(case: &Case) -> Case {
    Case {
        setup: case.setup.clone(),
        ..*case
    }
}

fn said(device: &Virtual, text: &str) -> usize {
    let rows = device.world.trace.iter();
    rows.filter(|(_, line)| line.contains(text)).count()
}

/// 正式轮读档的 B 松开后等满 2500 ms 的时刻，以及此后到下一次 HOME 为止的按键。
fn walk(device: &Virtual) -> (u64, Vec<(u64, String, u64)>) {
    let rows = presses(&device.world);
    let start = rows.iter().rposition(|row| row.1 == "HOME").unwrap();
    let load = (start..rows.len())
        .find(|&at| rows[at].1 == "A" && rows[at].2 - rows[at].0 >= 1000)
        .unwrap();
    assert_eq!(rows[load + 1].1, "B");
    let keys = rows[load + 2..].iter();
    (
        rows[load + 1].2 + 2500,
        keys.map(|&(down, key, up)| (down, key.to_owned(), up))
            .collect(),
    )
}

/// 目标帧加 1，奇偶随之翻转，开不开菜单也就相反。
fn other_parity(case: &mut Case) {
    case.advances += 1;
}

// 附录 A.3：四个版本各三只，补偿、触发键、队伍位置和准备项齐全。R.5：主菜单认不出来，一行也不放行。
#[test]
fn every_starter_has_a_blocked_route() {
    let listed = ROUTES.iter().filter(|route| route.kind == Kind::Starter);
    assert_eq!(listed.count(), 4 * STARTERS.len());
    let menu = "缺少没有图鉴时的主菜单图片";
    let title = "缺少叶绿的 HOME 标题和标题画面图片";
    let pages = "缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片";
    for (game, reason) in [
        ("fr_nx2", menu.to_owned()),
        ("lg_nx2", format!("{title}，{menu}")),
        ("fr_nx", format!("{pages}，{menu}")),
        ("lg_nx", format!("{pages}，{title}，{menu}")),
    ] {
        let mut names: Vec<_> = planner::static_targets(game, "Starter")
            .iter()
            .map(|name| data::species_id(name).unwrap() as u16)
            .collect();
        names.sort_unstable();
        assert_eq!(names, STARTERS, "{game}");
        for species in STARTERS {
            let route = route(game, species);
            assert_eq!(route.kind, Kind::Starter);
            assert_eq!((route.trigger, route.offset), (Key::A, 162));
            assert_eq!((route.tv, route.party), (Tv::Never, PartySlot::First));
            assert!(route.battle_species().is_empty());
            let text: String = route.needs.iter().map(|need| need.describe()).collect();
            assert!(text.contains("大木研究所") && text.contains("队伍里没有宝可梦"));
            for need in [Need::FreePartySlot, Need::TeachyTvOnY, Need::RareCandyFirst] {
                assert!(!route.needs.contains(&need), "{game} {species}");
            }
            for level in 1..=100 {
                assert_eq!(route.target.allows(game, species, level), level == 5);
            }
            for mystery_gift_enabled in [false, true] {
                let options = RunOptions {
                    mystery_gift_enabled,
                    ..Default::default()
                };
                let plan = summary(&case("single"), game, species);
                assert_eq!(Plan::new(&plan, &options).err(), Some(reason.clone()));
            }
        }
    }
}

// 验收标准：设备不耗时的情况下，从读完档到打开概览页与 0.0.3 脚本逐键逐毫秒相同。
// 第 0 轮、正式轮、开关菜单调整奇偶的正式轮都比。
#[test]
fn every_starter_matches_the_script_reference() {
    let mut menus = [0; 2];
    for scenario in Scenario::all() {
        for flipped in [false, true] {
            let (case, _) = scenario.single(flipped);
            let setup = case.setup.clone();
            let (result, device) = scenario.play(case, |device| {
                (device.world.write_ms, device.world.read_ms) = (0, 0);
                device.world.game = Game::new(setup);
            });
            assert_eq!(result, Ok(()));
            let executed = &results(&device.world)[0]["executed"];
            assert_eq!(executed["tv"], 0);
            let menu = executed["menu"] == true;
            menus[usize::from(menu)] += 1;
            let wait = executed["f2"].as_u64().unwrap() * 100 / 12;

            let round0 = reference("starter.fr.round0");
            let formal = reference(if menu {
                "parity_menu_starter.fr.formal"
            } else {
                "starter.fr.formal"
            });
            let (origin, rows) = walk(&device);
            // 触发键之后的时刻扣掉目标等待。开关菜单的 1100 ms 已含在脚本的 3000 ms 里，不另扣。
            let trigger = round0.len() + if menu { 2 } else { 0 };
            let fixed = |rows: &[(u64, String, u64)], origin: u64, wait: u64| -> Vec<_> {
                let rows = rows.iter().enumerate();
                rows.map(|(index, (down, key, up))| {
                    let skip = origin + if index >= trigger { wait } else { 0 };
                    (down - skip, key.clone(), up - skip)
                })
                .collect()
            };
            // 脚本录到打开概览页为止，本流程接着翻到能力页。
            assert_eq!(
                fixed(&rows[..formal.len()], origin, wait),
                fixed(&formal, 0, 3000),
                "菜单 {menu}"
            );

            // 测量轮停在触发键之前，不开菜单，下一键是重开的 HOME。
            let all = presses(&device.world);
            let homes: Vec<_> = (0..all.len()).filter(|&at| all[at].1 == "HOME").collect();
            let end = homes[homes.len() - 2];
            let start = end - round0.len();
            assert_eq!(all[start - 1].1, "B");
            let origin = all[start - 1].2 + 2500;
            let measured: Vec<_> = all[start..end]
                .iter()
                .map(|&(down, key, up)| (down - origin, key.to_owned(), up - origin))
                .collect();
            assert_eq!(measured, round0);
        }
    }
    assert_eq!(menus, [6, 6]);
}

// 附录 A.3：扣掉的是菜单实际花掉的毫秒。菜单出得多慢，触发时刻都与不开菜单时一样，走法跟着顺延。
#[test]
fn a_slow_menu_never_moves_the_trigger() {
    let scenario = Scenario {
        game: "fr_nx2",
        species: 4,
    };
    let run = |menu_ms: u64, read_ms: u64| {
        let mut case = scenario.case(&[scenario.born((0, 0))]);
        case.mode = "单轮";
        case.setup.menu_ms = menu_ms;
        if results(&scenario.play(copy(&case), |_| {}).1.world)[0]["executed"]["menu"] == false {
            other_parity(&mut case);
        }
        let (result, device) = scenario.play(case, |device| device.world.read_ms = read_ms);
        assert_eq!(result, Ok(()), "{menu_ms} {read_ms}");
        let executed = &results(&device.world)[0]["executed"];
        assert_eq!(executed["menu"], true);
        let wait = executed["f2"].as_u64().unwrap() * 100 / 12;
        let (origin, rows) = walk(&device);
        let keys: Vec<_> = rows.iter().map(|row| row.1.as_str()).collect();
        assert_eq!(keys[..6], ["X", "B", "A", "A", "A", "A"]);
        // 前三下 A 的固定时长是 4150 ms，每下另有 1 ms 写出。
        let approach = rows[2].0 - origin;
        (approach, rows[5].0 - origin - wait)
    };
    let (_, usual) = run(90, 3);
    let mut approaches = Vec::new();
    for menu_ms in [90, 300, 480, 620, 900, 1500, 1700] {
        for read_ms in [0, 3, 60] {
            let (approach, trigger) = run(menu_ms, read_ms);
            assert_eq!(trigger, usual, "{menu_ms} {read_ms}");
            approaches.push(approach);
        }
    }
    approaches.sort_unstable();
    // 菜单确实有快有慢，走法从 1.1 秒之后顺延到近 2.5 秒之后。
    assert!(approaches[0] < 1200 && *approaches.last().unwrap() > 2300);
}

// R.5：目标等待不够开关菜单时不按触发键。固定时长都不够的在算时序时就拒绝，
// 实际开得更慢的停在触发键之前，个体没有生成，也就没有可能错过的闪光。
#[test]
fn a_menu_longer_than_the_wait_stops_before_the_trigger() {
    let scenario = Scenario {
        game: "fr_nx2",
        species: 7,
    };
    let (mut refused, mut stopped, mut finished) = (0, 0, 0);
    for advances in (1040..1500).step_by(7) {
        let mut case = scenario.case(&[scenario.born((0, 0))]);
        (case.mode, case.advances) = ("单轮", advances);
        case.setup.menu_ms = 1500;
        let (result, device) = scenario.play(case, |_| {});
        let talked = {
            let rows = presses(&device.world);
            let start = rows.iter().rposition(|row| row.1 == "HOME").unwrap();
            rows[start..].iter().filter(|row| row.1 == "A").count()
        };
        match result {
            Err(error) if error.contains("实测固定耗时超过目标帧预算") => refused += 1,
            Err(error) => {
                assert!(error.contains("开关菜单的用时超过了目标等待"), "{error}");
                // 恢复游戏、读档和走到触发点的三下，没有触发的那一下。
                assert_eq!(talked, 1 + 1 + 3, "{advances}");
                assert!(results(&device.world).is_empty());
                stopped += 1;
            }
            Ok(()) => finished += 1,
        }
    }
    assert!(
        refused > 0 && stopped > 0 && finished > 0,
        "{refused} {stopped} {finished}"
    );
}

// 推帧数不扣菜单，也不会给出连固定时长都装不下的时序。与普通定点相比只差菜单那 131 帧。
#[test]
fn the_budget_leaves_the_menu_to_the_clock() {
    let mut random = Random(131);
    let (mut menus, mut refused) = (0, 0);
    let mut plan = summary(&case("single"), "fr_nx2", 1);
    for _ in 0..4000 {
        plan.advances = 100 + random.below(16_000);
        let made = Plan::for_route(route("fr_nx2", 1), &plan).unwrap();
        // 目标帧再远也不看电视。
        assert!(!made.tv());
        assert_eq!(made.shortcut(), 0);
        let measured = Measurement {
            f1_ms: 3000 + random.below(1000) as i32,
            f2_ms: 5000 + random.below(4000) as i32,
        };
        let budget = plan.advances as i64 + 162
            - i64::from(measured.f1_ms) * 3 / 50
            - i64::from(measured.f2_ms) * 3 / 25;
        let menu = budget.rem_euclid(2) == 1;
        // 开关一次菜单至少 1100 ms，也就是 132 帧。
        let fits = budget >= if menu { 132 } else { 0 };
        match made.waits(measured, 0) {
            Ok(waits) => {
                assert!(fits, "{budget}");
                assert_eq!(
                    (waits.tv, i64::from(waits.f2), waits.menu),
                    (0, budget, menu)
                );
                menus += u32::from(menu);
            }
            Err(error) => {
                assert!(
                    !fits && error.contains("超过目标帧预算"),
                    "{budget} {error}"
                );
                refused += 1;
            }
        }
    }
    assert!(menus > 1000 && refused > 100, "{menus} {refused}");
}

/// 附录 C.5 的窗口：行、帧半宽。
const WINDOWS: [(usize, u32); 3] = [(20, 100), (25, 100), (25, 500)];

// 附录 C.5 第 5 条：以预测落点为中心，先 ±20 行、±100 帧，再放宽到 ±25 行，最后 ±500 帧，不再扩大。
// 首个有解的窗口保留全部候选，真实个体在窗口里就不会丢。
#[test]
fn the_search_follows_the_appendix_windows() {
    let mut random = Random(500);
    let mut ends = [0; 4];
    for sample in 0..240 {
        let scenario = Scenario::all().nth(sample % 6).unwrap();
        let (rows, target) = scenario.table();
        let shift = (
            random.below(31) as i32 - 15,
            random.below(1001) as i64 - 500,
        );
        let away = (
            random.below(57) as i32 - 28,
            random.below(1301) as i64 - 650,
        );
        let mon = scenario.born((shift.0 + away.0, shift.1 + away.1));
        let plan = scenario.plan(&scenario.case(&[mon]));
        let mut seen = Vec::new();
        let hits = plan
            .search_from(
                read(&mon),
                shift,
                || Ok(()),
                |rows, frames| seen.push((rows, frames)),
            )
            .unwrap();
        let middle = target.strict_add_signed(shift.0 as isize);
        let center = (case("single").advances as i64 + shift.1) as u32;
        let expected: Vec<_> = WINDOWS
            .iter()
            .map(|&(width, half)| {
                (
                    [middle - width, (middle + width).min(rows.len() - 1)],
                    [center - half, center + half],
                )
            })
            .take(seen.len())
            .collect();
        assert_eq!(seen, expected, "第 {sample} 组");
        assert!(!hits.is_empty() || seen.len() == 3, "第 {sample} 组");
        let within = WINDOWS.iter().position(|&(width, half)| {
            away.0.unsigned_abs() as usize <= width && away.1.unsigned_abs() <= u64::from(half)
        });
        if within.is_some_and(|layer| layer < seen.len()) {
            let truth = (shift.0 + away.0, shift.1 + away.1);
            assert!(
                hits.iter().any(|hit| {
                    let (_, row, frames) = plan.offsets(hit).unwrap();
                    (row, i64::from(frames)) == truth
                }),
                "第 {sample} 组丢了真实个体"
            );
        }
        ends[if hits.is_empty() { 3 } else { seen.len() - 1 }] += 1;
    }
    assert!(ends[0] > 100 && ends[2] > 0, "{ends:?}");
    // 中心越过表头或第 0 帧时取边界，不会出错。
    let scenario = Scenario::all().next().unwrap();
    let mon = scenario.born((0, 0));
    let plan = scenario.plan(&scenario.case(&[mon]));
    for shift in [(-1_000_000, -1_000_000), (1_000_000, 0)] {
        let mut seen = Vec::new();
        plan.search_from(
            read(&mon),
            shift,
            || Ok(()),
            |rows, frames| seen.push((rows, frames)),
        )
        .unwrap();
        assert!(
            seen.iter()
                .all(|(rows, frames)| rows[0] <= rows[1] && frames[0] <= frames[1])
        );
    }
}

/// 手工换算：Seed 按「实际行数加累计修正」查启动表。
fn landing(rows: &[Seed], target: usize, at: (i32, i64), applied: (i32, i64)) -> Point {
    let row = at.0 + applied.0;
    Point {
        ms: rows[target.strict_add_signed(row as isize)].ms,
        frames: at.1 + applied.1,
        row,
    }
}

/// 闭环模拟的一轮：个体，以及对照模型算出的结论。
struct Round {
    mon: Encounter,
    applied: (i32, i64),
    executed: Timing,
    /// 真实落点离目标的行数和帧数。
    truth: (i32, i64),
    /// 反查出的候选，离目标的行数和帧数。
    hits: Vec<(i32, i64)>,
    /// 用来校准的是第几个候选。
    picked: Option<usize>,
}

/// 设备带固定偏差 `bias` 和抖动：每轮的落点是自然落点减去已生效的修正。按附录 C.5 逐轮推算，
/// 直到对齐、出现可能是闪光的候选，或满 `limit` 轮。
fn closed_loop(
    scenario: Scenario,
    random: &mut Random,
    (measured, cost): (Measurement, i32),
    bias: (i32, i64),
    limit: usize,
) -> Vec<Round> {
    let (rows, target) = scenario.table();
    let plan = scenario.plan(&scenario.case(&[scenario.born((0, 0))]));
    let mut history = Calibration::new(&plan, measured, cost);
    let mut locator = Locator::default();
    // 离目标多远：定出过就按定出的，否则按上一次校准的落点。
    let mut settled = None;
    let mut all = Vec::new();
    while all.len() < limit {
        let applied = history.applied();
        let executed = history.timing().unwrap();
        let truth = (
            bias.0 + random.below(5) as i32 - 2 - applied.0,
            bias.1 + random.below(13) as i64 - 6 - applied.1,
        );
        let mon = scenario.born(truth);
        let expected = match locator.region() {
            Some(_) => locator.expected(),
            None => settled.unwrap_or((0, 0)),
        };
        let shift = (expected.0 - applied.0, expected.1 - applied.1);
        let hits = plan
            .search_from(read(&mon), shift, || Ok(()), |_, _| {})
            .unwrap();
        let at: Vec<_> = hits
            .iter()
            .map(|hit| plan.offsets(hit).unwrap())
            .map(|(_, row, frames)| (row, i64::from(frames)))
            .collect();
        let points: Vec<_> = at
            .iter()
            .map(|&at| landing(&rows, target, at, applied))
            .collect();
        let risky = hits.iter().any(|hit| shiny(hit.pid, TSV) != 0);
        locator.record(&points);
        let picked = match at.len() {
            _ if risky => None,
            1 => Some(0),
            _ => locator.pick(&points),
        };
        all.push(Round {
            mon,
            applied,
            executed,
            truth,
            hits: at,
            picked,
        });
        if risky {
            break;
        }
        if let Some(index) = picked {
            settled = Some((points[index].row, points[index].frames));
            if history
                .observe(&hits[index..=index], TSV)
                .unwrap()
                .is_none()
            {
                break;
            }
        }
    }
    all
}

// 验收标准：整条流程连着跑。每一轮执行的时序、累计修正、反查范围里的候选、有没有定出来都与对照模型一致；
// 定出的绝大多数就是真实的那一只，之后的落点回到目标附近。
#[test]
fn rounds_are_located_and_calibrated_together() {
    let mut random = Random(4200);
    let (mut right, mut wrong, mut waited, mut shared) = (0, 0, 0, 0);
    let (mut before, mut closed) = (false, 0);
    for sample in 0..36 {
        let scenario = Scenario::all().nth(sample % 6).unwrap();
        // 先跑一轮取得这台设备的固定耗时。
        let (_, probe) = scenario.play(
            Case {
                mode: "单轮",
                ..scenario.case(&[scenario.born((0, 0))])
            },
            |_| {},
        );
        let first = &results(&probe.world)[0];
        let whole = |field: &str| first[field].as_i64().unwrap() as i32;
        let device = (
            Measurement {
                f1_ms: whole("f1Ms"),
                f2_ms: whole("f2Ms"),
            },
            whole("overheadMs"),
        );
        let bias = (random.below(13) as i32 - 6, random.below(161) as i64 - 80);
        let rounds = closed_loop(scenario, &mut random, device, bias, 14);
        let mut mons: Vec<_> = rounds.iter().map(|round| round.mon).collect();
        // 模型没有提前结束时，最后遇到出闪标志而停机。
        mons.push(Encounter {
            ending: Ending::SummaryShiny,
            ..mons[0]
        });
        let (result, device) = scenario.play(scenario.case(&mons), |_| {});
        assert_eq!(result, Ok(()), "第 {sample} 组");
        let saved = results(&device.world);
        assert_eq!(saved.len(), rounds.len(), "第 {sample} 组");
        for (index, (value, round)) in saved.iter().zip(&rounds).enumerate() {
            let tag = format!("第 {sample} 组第 {} 轮", index + 1);
            let params = |t: Timing| json!({"seedMs":t.seed_ms,"tv":t.waits.tv,"f2":t.waits.f2,"menu":t.waits.menu});
            assert_eq!(value["executed"], params(round.executed), "{tag}");
            assert_eq!(value["appliedRows"], round.applied.0, "{tag}");
            assert_eq!(value["appliedFrames"], round.applied.1, "{tag}");
            let rows = value["candidates"].as_array().unwrap();
            let at: Vec<_> = rows
                .iter()
                .map(|row| {
                    (
                        row["rowDelta"].as_i64().unwrap() as i32,
                        row["frameDelta"].as_i64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(at, round.hits, "{tag}");
            assert_eq!(value["consecutiveMisses"], 0, "{tag}");
            let located = value
                .get("located")
                .map(|row| row["candidate"].as_u64().unwrap() as usize);
            assert_eq!(located, round.picked.filter(|_| at.len() > 1), "{tag}");
            let unsure = value.get("inconclusive").is_some();
            match round.picked {
                Some(index) => {
                    assert!(!unsure, "{tag}");
                    shared += usize::from(at.len() > 1);
                    *(if at[index] == round.truth {
                        &mut right
                    } else {
                        &mut wrong
                    }) += 1;
                }
                // 分不清的一轮不改参数，下一轮原样再来。
                None if unsure => {
                    waited += 1;
                    assert_eq!(value["estimate"], value["executed"], "{tag}");
                }
                None => assert_eq!(index + 1, rounds.len(), "{tag}"),
            }
        }
        assert_eq!(said(&device, "喂第"), 0, "第 {sample} 组");
        // 扣掉目标等待后，每一轮从读完档到触发键都一样久。上一轮开过菜单，不能算到这一轮头上。
        let keys = presses(&device.world);
        let loads: Vec<_> = (0..keys.len())
            .filter(|&at| keys[at].1 == "A" && keys[at].2 - keys[at].0 >= 1000)
            .collect();
        let mut fixed = Vec::new();
        for (value, &load) in saved.iter().zip(&loads[1..]) {
            let executed = &value["executed"];
            let menu = executed["menu"] == true;
            let trigger = keys[load + if menu { 7 } else { 5 }].0;
            fixed.push(trigger - keys[load + 1].2 - executed["f2"].as_u64().unwrap() * 100 / 12);
            closed += usize::from(before && !menu);
            before = menu;
        }
        before = false;
        assert!(
            fixed.iter().all(|ms| *ms == fixed[0]),
            "第 {sample} 组 {fixed:?}"
        );
    }
    assert!(closed > 10, "开过菜单后不开菜单的只有 {closed} 轮");
    assert!(shared > 150 && waited > 30, "{shared} {waited}");
    assert!(wrong * 10 < right, "认对 {right} 轮，认错 {wrong} 轮");
}

/// 一轮的结局。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// 分不清是哪一只。
    Unsure,
    NoMatch,
    Unique,
}

/// 首次反查分不清的一只和唯一的一只。唯一的那只校准之后，分不清的这只换了累计修正再来一次，
/// 三轮合起来也定不出共同偏差，用例里只看计数。
fn unsure_and_unique(scenario: Scenario, random: &mut Random) -> (Encounter, Encounter) {
    let (rows, target) = scenario.table();
    let landings = |mon: &Encounter, applied| -> Vec<Point> {
        let plan = scenario.plan(&scenario.case(&[*mon]));
        let hits = scenario.hits(mon);
        let at = hits.iter().map(|hit| plan.offsets(hit).unwrap());
        at.map(|(_, row, frames)| landing(&rows, target, (row, frames.into()), applied))
            .collect()
    };
    for _ in 0..TRIES {
        // 首次校准一步到位，下一轮的预测落点仍是目标，反查范围不变。
        let truth = (random.below(5) as i32 - 2, 20 + random.below(60) as i64);
        let unique = scenario.born(truth);
        let hits = scenario.hits(&unique);
        if hits.len() != 1 || shiny(hits[0].pid, TSV) != 0 {
            continue;
        }
        let unsure = scenario.ambiguous(random);
        let mut locator = Locator::default();
        let again = landings(&unsure, truth);
        for points in [landings(&unsure, (0, 0)), landings(&unique, (0, 0)), again] {
            locator.record(&points);
        }
        if locator.region().is_none() {
            return (unsure, unique);
        }
    }
    panic!("没有找到合用的两只");
}

// SPEC-FRLG / #26 第 4 条：御三家分不清的一轮不计入连续失败，也不清零；反查无解照样计入，连续三轮停机。
#[test]
fn unsure_rounds_neither_count_nor_clear() {
    use Outcome::*;
    let scenario = Scenario {
        game: "fr_nx2",
        species: 1,
    };
    let mut random = Random(26);
    let nowhere = scenario.nowhere();
    let (unsure, unique) = unsure_and_unique(scenario, &mut random);
    let mut plays = vec![
        vec![NoMatch, Unsure, NoMatch, Unsure, NoMatch],
        vec![Unsure, Unsure, Unsure, Unsure, NoMatch, NoMatch, NoMatch],
        vec![NoMatch, NoMatch, Unique, NoMatch, Unsure, NoMatch, NoMatch],
    ];
    for _ in 0..24 {
        let mut rounds: Vec<_> = (0..8)
            .map(|_| [Unsure, NoMatch, NoMatch][random.below(3) as usize])
            .collect();
        // 唯一的一轮至多一次，之后分不清的那只再出现时仍定不出来。
        if random.below(2) == 0 {
            rounds[random.below(8) as usize] = Unique;
        }
        plays.push(rounds);
    }
    let mut stopped = 0;
    for rounds in plays {
        let mut mons: Vec<_> = rounds
            .iter()
            .map(|round| match round {
                Unsure => unsure,
                NoMatch => nowhere,
                Unique => unique,
            })
            .collect();
        mons.push(Encounter {
            ending: Ending::SummaryShiny,
            ..unique
        });
        let (result, device) = scenario.play(scenario.case(&mons), |_| {});
        let saved = results(&device.world);
        let mut misses = 0;
        let mut ran = 0;
        // 几轮无解之间夹着分不清的，日志和停机原因不能说成连续。
        let mut mixed = false;
        for (value, round) in saved.iter().zip(&rounds) {
            match round {
                Unsure => mixed |= misses > 0,
                NoMatch => {
                    misses += 1;
                    let word = if mixed { "累计" } else { "连续" };
                    let text = format!("第 {} 轮反查无解，{word} {misses} 轮", ran + 1);
                    assert_eq!(said(&device, &text), 1, "{rounds:?} {text}");
                }
                Unique => (misses, mixed) = (0, false),
            }
            assert_eq!(value["consecutiveMisses"], misses, "{rounds:?} 第 {ran} 轮");
            assert_eq!(value.get("inconclusive").is_some(), *round == Unsure);
            ran += 1;
        }
        assert_eq!(saved.len(), ran);
        if misses == 3 {
            stopped += 1;
            assert!(
                result.unwrap_err().contains(if mixed {
                    "累计三轮反查无解，中间夹着分不清的轮次"
                } else {
                    "连续三轮反查无解"
                }),
                "{rounds:?}"
            );
            assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
        } else {
            assert_eq!(result, Ok(()), "{rounds:?}");
            assert_eq!(ran, rounds.len());
        }
    }
    assert!(stopped > 5, "{stopped}");
}

// #42：C.5 没有写一直定不出来时怎样结束，取保守做法。累计 12 轮分不清就停机保留现场，
// 途中定出过一次就重新计数。停机前的结果照常写完，不发 HOME。
#[test]
fn twelve_unsure_rounds_stop_the_run() {
    let scenario = Scenario {
        game: "lg_nx2",
        species: 7,
    };
    let mut random = Random(12);
    let (unsure, unique) = unsure_and_unique(scenario, &mut random);
    let nowhere = scenario.nowhere();
    for (lead, before) in [
        (vec![], 0),
        (vec![unsure, unsure, unsure, unsure, unsure, unique], 6),
        // 无解的一轮不影响累计。
        (vec![unsure, nowhere], 1),
    ] {
        let mut mons = lead.clone();
        mons.push(unsure);
        let (result, device) = scenario.play(scenario.case(&mons), |_| {});
        let error = result.unwrap_err();
        assert!(error.contains("已有 12 轮分不清是哪一只"), "{error}");
        let saved = results(&device.world);
        let kept = if before == 6 { 6 } else { lead.len() - before };
        assert_eq!(saved.len(), kept + 12, "{before}");
        let last = saved.last().unwrap();
        assert_eq!(last["estimate"], Value::Null);
        assert_eq!(last["estimateError"], error);
        assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
    }
}

// 单轮和复测一次只有一两轮，谈不上一起定位。分不清就报告候选并结束，结束方式与其他目标相同。
#[test]
fn other_modes_end_after_an_unsure_round() {
    let mut random = Random(5);
    for scenario in Scenario::all() {
        let mon = scenario.ambiguous(&mut random);
        for mode in ["单轮", "复测一次"] {
            let mut case = scenario.case(&[mon]);
            case.mode = mode;
            let (result, device) = scenario.play(case, |_| {});
            assert_eq!(result, Ok(()));
            assert_eq!(results(&device.world).len(), 1);
            assert_eq!(said(&device, "候选有多解"), 1);
            assert_eq!(said(&device, "原生第 2 轮"), 0);
            assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
        }
    }
}

// SPEC-FRLG：分不清是常态，也不放宽判闪。能力页有出闪标志、能力没读出来、候选按表里 ID 可能是闪光、
// 领到的不是 5 级，都第一次就停机，不重开。之前有几轮分不清都一样。
#[test]
fn nothing_possibly_shiny_is_ever_abandoned() {
    let mut random = Random(8192);
    for scenario in Scenario::all() {
        let first = scenario.ambiguous(&mut random);
        let mon = scenario.ambiguous(&mut random);
        for before in [vec![], vec![first], vec![first; 4]] {
            let play = |last: Encounter, tsv: u16, refused: bool| {
                let mut mons = before.clone();
                mons.push(last);
                let mut case = scenario.case(&mons);
                (case.tsv, case.record) = (tsv, true);
                case.setup.talk.as_mut().unwrap().refused = refused;
                scenario.play(case, |_| {})
            };
            let kept = |device: &Virtual| {
                assert_eq!(said(device, &format!("原生第 {} 轮", before.len() + 2)), 0);
                presses(&device.world).last().unwrap().1.to_owned()
            };
            // 判出后不再按任何键，录像键也不按。
            let marked = Encounter {
                ending: Ending::SummaryShiny,
                ..mon
            };
            let (result, device) = play(marked, TSV, false);
            assert_eq!((result, kept(&device).as_str()), (Ok(()), "A"));
            assert_eq!(said(&device, "没有自动录像"), 1);
            assert_eq!(results(&device.world).len(), before.len());

            let unread = Encounter {
                stats: UNREADABLE,
                ..mon
            };
            let (result, device) = play(unread, TSV, false);
            assert!(result.unwrap_err().contains("六项能力未能完整识别"));
            assert_eq!(kept(&device), "RIGHT");
            assert_eq!(results(&device.world).len(), before.len());

            // 任何一个候选可能是闪光都算，不看它是不是定位出来的那一个。
            for hit in scenario.hits(&mon) {
                let tsv = (hit.pid >> 16) as u16 ^ hit.pid as u16;
                if scenario
                    .hits(&first)
                    .iter()
                    .any(|hit| shiny(hit.pid, tsv) != 0)
                {
                    continue;
                }
                let (result, device) = play(mon, tsv, false);
                assert_eq!((result, kept(&device).as_str()), (Ok(()), "RIGHT"));
                assert_eq!(said(&device, "候选含闪光，保留现场"), 1);
                let saved = results(&device.world);
                assert_eq!(saved.last().unwrap().get("inconclusive"), None);
            }
            if before.is_empty() {
                let (result, device) = play(mon, TSV, true);
                assert!(result.unwrap_err().contains("请确认已领到宝可梦"));
                assert_eq!(kept(&device), "A");
            }
        }
    }
}

// AUT.3：写结果期间画面变了、六项能力与刚才不同，或已经离开能力页，都不发 HOME。
#[test]
fn restarting_needs_the_same_individual_on_screen() {
    let mut random = Random(33);
    let scenario = Scenario {
        game: "fr_nx2",
        species: 7,
    };
    let mon = scenario.ambiguous(&mut random);
    let mut stats = mon.stats;
    stats[5] += 1;
    let edits: [&dyn Fn(&mut Virtual); 3] = [
        &|device| device.after_store = Some(Scene::Dialog),
        &|device| device.after_store = Some(Scene::Info),
        &|device| device.stats_after_store = Some(stats),
    ];
    for edit in edits {
        let (result, device) = scenario.play(scenario.case(&[mon]), |device| edit(device));
        assert!(result.unwrap_err().contains("重开前未能重新确认"));
        assert_eq!(results(&device.world).len(), 1);
        assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
    }
}

// SPEC-LOCK：任意时刻停止都归中，之后不再按键。
#[test]
fn stopping_a_starter_releases_everything() {
    let mut random = Random(4242);
    for scenario in Scenario::all() {
        let mon = scenario.ambiguous(&mut random);
        let case = scenario.case(&[mon, scenario.born((1, 30))]);
        let (_, whole) = scenario.play(copy(&case), |device| {
            device.world.stop_at = Some(600_000);
        });
        let end = whole.world.now.min(600_000);
        let rows = presses(&whole.world);
        let mut stops: Vec<_> = (0..12).map(|_| 5000 + random.below(end - 5000)).collect();
        // 每次按下和归中的前后 1 ms 是交接边界，抽一部分。
        let edges = rows.iter().filter(|_| random.below(6) == 0);
        stops.extend(edges.flat_map(|&(down, _, up)| [down, down + 1, up, up + 1]));
        for stop in stops.into_iter().filter(|stop| *stop < end) {
            let (result, device) =
                scenario.play(copy(&case), |device| device.world.stop_at = Some(stop));
            assert!(result.unwrap_err().contains(STOPPED), "{stop}");
            assert!(
                presses(&device.world).iter().all(|row| row.0 < stop),
                "{stop}"
            );
            assert!(device.world.now <= stop + 10, "{stop}");
        }
    }
}

// 从对话到打开能力页任一键被吞，都停机且不再重开，不能拿别的画面继续。
#[test]
fn a_swallowed_key_stops_the_run() {
    let mut random = Random(9);
    for scenario in Scenario::all() {
        let case = scenario.case(&[scenario.ambiguous(&mut random)]);
        let (_, whole) = scenario.play(copy(&case), |_| {});
        let rows = presses(&whole.world);
        let loads: Vec<_> = (0..rows.len())
            .filter(|&at| rows[at].1 == "A" && rows[at].2 - rows[at].0 >= 1000)
            .collect();
        // 第 0 轮之后第一次正式轮，读档之后的键。
        let first = loads[1] + 2;
        let end = first
            + rows[first..]
                .iter()
                .position(|row| row.1 == "HOME")
                .unwrap();
        let homes = rows[..end].iter().filter(|row| row.1 == "HOME").count();
        // 调奇偶的 X 和 B 最多两键，吞掉 B 会停在菜单里，后面的 A 走错页面，同样停机。
        for lost in first..end {
            let mut case = copy(&case);
            case.setup.swallowed = vec![lost];
            let (result, device) = scenario.play(case, |_| {});
            assert!(result.is_err(), "吞掉第 {} 键", lost - first);
            let rows = presses(&device.world);
            let again = rows.iter().filter(|row| row.1 == "HOME").count();
            assert_eq!(again, homes, "吞掉第 {} 键", lost - first);
        }
    }
}

// 信息页换成别的读数也拦得住：等级不是 5 就不认。
#[test]
fn another_level_on_the_info_page_is_refused() {
    let scenario = Scenario {
        game: "fr_nx2",
        species: 4,
    };
    let mon = scenario.born((0, 0));
    for level in [1, 4, 6, 50] {
        let (result, device) = scenario.play(scenario.case(&[Encounter { level, ..mon }]), |_| {});
        assert!(result.unwrap_err().contains("未能一致识别"), "{level}");
        assert!(results(&device.world).is_empty());
    }
}

// 与网关共用的场景：前两轮分不清，第三轮定出来，落点就是场景里写明的那一个。
#[test]
fn the_shared_scene_settles_on_the_third_round() {
    let scenario = Scenario {
        game: "fr_nx2",
        species: 4,
    };
    let case = starter_case();
    let truths = [(3, 9), (1, 11), (2, 10)];
    for (mon, truth) in case.setup.encounters.iter().zip(truths) {
        let born = scenario.born(truth);
        assert_eq!((read(mon), mon.species), (read(&born), 4), "{truth:?}");
    }
    let (result, device) = scenario.play(case, |_| {});
    assert_eq!(result, Ok(()));
    let saved = results(&device.world);
    assert_eq!(saved.len(), 3);
    for value in &saved[..2] {
        assert_eq!(value["inconclusive"], "分不清是哪一只");
        assert_eq!(value.get("located"), None);
    }
    let located = &saved[2]["located"];
    assert_eq!(
        (&located["rounds"], &located["agreed"]),
        (&json!(3), &json!(3))
    );
    let chosen = &saved[2]["candidates"][located["candidate"].as_u64().unwrap() as usize];
    assert_eq!(
        (&chosen["rowDelta"], &chosen["frameDelta"]),
        (&json!(2), &json!(10))
    );
    assert_eq!(said(&device, "最近 3 轮的共同偏差定出 Seed"), 1);
    assert_ne!(saved[2]["estimate"], saved[2]["executed"]);
}

// SPEC-FRLG：已经攒够能对上的轮次时，候选含闪光也不能靠定位认成另一只普通的而重开。
// 第三轮的任何一个候选可能是闪光，都停机保留现场。
#[test]
fn a_settled_offset_never_overrules_a_possibly_shiny_candidate() {
    let scenario = Scenario {
        game: "fr_nx2",
        species: 4,
    };
    let mons = starter_case().setup.encounters;
    let mut tried = 0;
    for hit in scenario.hits(&mons[2]) {
        let tsv = (hit.pid >> 16) as u16 ^ hit.pid as u16;
        let earlier = mons[..2].iter().flat_map(|mon| scenario.hits(mon));
        if earlier.into_iter().any(|hit| shiny(hit.pid, tsv) != 0) {
            continue;
        }
        tried += 1;
        let mut case = starter_case();
        case.tsv = tsv;
        let (result, device) = scenario.play(case, |_| {});
        assert_eq!(result, Ok(()));
        assert_eq!(said(&device, "候选含闪光，保留现场"), 1);
        assert_eq!(said(&device, "原生第 4 轮"), 0);
        let saved = results(&device.world);
        assert_eq!(saved.len(), 3);
        assert_eq!(saved[2].get("located"), None);
        assert_eq!(saved[2]["estimate"], Value::Null);
        assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
    }
    assert!(tried > 3, "{tried}");
}

// #42：加上累计修正后有候选超出启动表时，那个候选没有时刻可比。少掉的可能正是真实的那一只，
// 所以整轮不参与，不能只丢掉越界的。
#[test]
fn a_round_reaching_past_the_table_takes_no_part() {
    let (game, species) = ("fr_nx2", 4);
    let scenario = Scenario { game, species };
    let (rows, _) = scenario.table();
    // 离表尾最近、且 Seed 在表里第一次出现的一行。重复的 Seed 按第一个位置计算。
    let target = (0..rows.len() - 3)
        .rev()
        .find(|&at| rows.iter().position(|row| row.value == rows[at].value) == Some(at))
        .unwrap();
    let edge = (rows.len() - 1 - target) as i32;
    assert!((3..18).contains(&edge), "{edge}");
    let seed: &'static str = format!("{:04X}", rows[target].value).leak();
    let at = case("single").advances as i64;
    let born = |row: i64, frames: i64| {
        let value = rows[(target as i64 + row) as usize].value;
        method_1(game, species, 5, value, (at + frames) as u32).0
    };
    let place = |mons: &[Encounter]| {
        let mut case = scenario.case(mons);
        case.seed = seed;
        case
    };
    let plan = scenario.plan(&place(&[born(0, 0)]));
    let hits = |mon: &Encounter| -> Vec<(i32, bool)> {
        let hits = plan.search(read(mon), || Ok(())).unwrap();
        let rows = hits.iter().map(|hit| {
            let row = plan.offsets(hit).unwrap().1;
            (row, shiny(hit.pid, TSV) != 0)
        });
        rows.collect()
    };
    // 先有一轮唯一的把累计修正推到 +3 行，再来一轮：有的候选加上它就超出表尾，有的不超。
    let mut random = Random(5);
    let lead = (0..5000)
        .map(|_| born(3, 20 + random.below(60) as i64))
        .find(|mon| hits(mon) == [(3, false)])
        .expect("没有找到唯一的个体");
    let mixed = (0..5000)
        .map(|_| born(random.below(20) as i64 - 15, random.below(161) as i64 - 80))
        .find(|mon| {
            let hits = hits(mon);
            let past = hits.iter().filter(|hit| hit.0 + 3 > edge).count();
            past > 0 && past < hits.len() && hits.iter().all(|hit| !hit.1)
        })
        .expect("没有找到跨出表尾的个体");
    let shiny = Encounter {
        ending: Ending::SummaryShiny,
        ..lead
    };
    let (result, device) = scenario.play(place(&[lead, mixed, shiny]), |_| {});
    assert_eq!(result, Ok(()));
    let saved = results(&device.world);
    assert_eq!((saved.len(), &saved[1]["appliedRows"]), (2, &json!(3)));
    assert_eq!(saved[1]["inconclusive"], "分不清是哪一只");
    assert_eq!(said(&device, "个候选，不参与定位"), 1);
}

// #34：御三家没有战斗，选了声音来源也不听。连跑几轮，按键、时刻和结果与没选时完全相同。
#[test]
fn starters_never_listen() {
    let scenario = Scenario {
        game: "fr_nx2",
        species: 4,
    };
    let [silent, chosen] = [None, Some(300)].map(|lag| {
        let (result, device) = scenario.play(starter_case(), |device| device.sound_lag = lag);
        assert_eq!(result, Ok(()));
        assert!(device.window.is_none());
        device.world.trace
    });
    assert_eq!(silent, chosen);
}
