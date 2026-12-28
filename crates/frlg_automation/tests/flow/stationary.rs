//! Issue #40：战斗类定点。按键与等待对照 0.0.3 数据，反查用由目标 Seed 附近生成的真实个体。
use super::{Random, fixture, presses, results};
use crate::device::{STOPPED, Virtual, run_job};
use crate::game::{
    Case, Encounter, Ending, Grown, HYPNO, Scene, Stationary, World, cases, hypno_case,
};
use frlg_automation::{
    flow::{Job, Key, Kind, Mode, Need, ROUTES, Route, Target, Tv},
    grass::{Capture, Measurement, Plan},
    project::{PlanSummary, RunOptions},
    scan,
};
use frlg_rng::{data, lcrng, pokemon, stats::stat_value};
use serde_json::{Value, json};

/// 附录 A.4 的一行，独立于路线表抄录，另加虚拟游戏的反应。
#[derive(Clone, Copy)]
pub(super) struct Row {
    version: &'static str,
    fixture: &'static str,
    category: &'static str,
    species: u16,
    level: u8,
    offset: i32,
    tv: i32,
    /// 虚拟游戏的画面都比脚本的固定等待早到 200 ms 左右。
    game: Stationary,
}

const fn direct(appear_ms: u64) -> Stationary {
    Stationary {
        talk: &["A"],
        trigger: 0,
        talk_ms: &[],
        appear_ms,
        send_out: "B",
        farewell: 0,
    }
}

const BIRD: Stationary = Stationary {
    talk: &["A", "A"],
    talk_ms: &[2300],
    ..direct(4700)
};

#[rustfmt::skip]
const ROWS: [Row; 10] = [
    Row { version: "fr_nx2", fixture: "hypno", category: "Stationary", species: 97, level: 30, offset: 2, tv: -5558, game: HYPNO },
    Row { version: "fr_nx2", fixture: "electrode", category: "Stationary", species: 101, level: 34, offset: 165, tv: -5558, game: direct(6700) },
    Row { version: "fr_nx2", fixture: "snorlax", category: "Stationary", species: 143, level: 30, offset: 169, tv: -5558, game: Stationary {
        talk: &["A", "A", "B", "A"], trigger: 3, talk_ms: &[800, 8800, 800], ..direct(6200)
    } },
    Row { version: "fr_nx2", fixture: "legendary_birds", category: "Legend", species: 144, level: 50, offset: 61, tv: -5558, game: BIRD },
    Row { version: "fr_nx2", fixture: "legendary_birds", category: "Legend", species: 145, level: 50, offset: 61, tv: -5558, game: BIRD },
    Row { version: "fr_nx2", fixture: "legendary_birds", category: "Legend", species: 146, level: 50, offset: 61, tv: -5558, game: BIRD },
    Row { version: "fr_nx2", fixture: "mewtwo", category: "Legend", species: 150, level: 70, offset: -201, tv: -5558, game: Stationary {
        talk: &["A", "B"], talk_ms: &[2800], ..direct(5700)
    } },
    Row { version: "fr_nx2", fixture: "lugia", category: "Event", species: 249, level: 70, offset: -384, tv: -5558, game: direct(11700) },
    Row { version: "fr_nx2", fixture: "ho_oh", category: "Event", species: 250, level: 70, offset: -587, tv: -5558, game: Stationary {
        talk: &["UP"], ..direct(11700)
    } },
    Row { version: "fr_nx2", fixture: "deoxys", category: "Event", species: 386, level: 30, offset: -837, tv: -6187, game: direct(13700) },
];

const HO_OH: u16 = 250;

/// 两个版本的全部目标。对照数据只录了火红，叶绿的按键、等级和补偿相同。
pub(super) fn both() -> impl Iterator<Item = Row> {
    let version = |version| ROWS.map(|row| Row { version, ..row });
    [version("fr_nx2"), version("lg_nx2")].into_iter().flatten()
}

impl Row {
    pub(super) fn route(&self) -> &'static Route {
        let mut found = ROUTES.iter().filter(|route| {
            route.game == self.version
                && matches!(route.target, Target::Static { species, .. } if species == self.species)
        });
        let route = found.next().expect("路线表里没有该定点");
        assert!(found.next().is_none(), "{} 重复", self.species);
        route
    }

    pub(super) fn summary(&self, tv: bool) -> PlanSummary {
        // 前者不看电视，后者看，与草丛的对照场景相同。
        let (fire, leaf, seed_mode, advances) = if tv {
            ("7422", "997D", 0, 25296)
        } else {
            ("B744", "12BB", 8, 11985)
        };
        let seed = if self.version == "fr_nx2" { fire } else { leaf };
        PlanSummary {
            game: self.version.into(),
            method: "Static 1".into(),
            category: self.category.into(),
            location: String::new(),
            species_id: self.species,
            seed: seed.into(),
            advances,
            seed_mode,
            can_start: true,
            route_summary: String::new(),
        }
    }

    pub(super) fn job(&self, tv: bool, mode: Mode) -> Job {
        Job {
            plan: Plan::for_route(self.route(), &self.summary(tv)).unwrap(),
            tsv: 38448,
            mode,
            record: false,
            debug: false,
        }
    }

    /// 目标 Seed 后 `rows` 行、目标帧后 `frames` 帧的方法 1 个体。
    pub(super) fn mon(&self, tv: bool, rows: usize, frames: u32) -> Encounter {
        let summary = self.summary(tv);
        let table = scan::seed_rows(&summary.game, summary.seed_mode).unwrap();
        let seed = u16::from_str_radix(&summary.seed, 16).unwrap();
        let at = table.iter().position(|row| row.value == seed).unwrap() + rows;
        let mut state = lcrng::jump(u32::from(table[at].value), summary.advances as u32 + frames);
        let mut next = || u32::from(lcrng::next_u16(&mut state));
        let pid = next() | next() << 16;
        let (a, b) = (next(), next());
        let ivs = [a, a >> 5, a >> 10, b >> 5, b >> 10, b].map(|value| (value & 31) as u8);
        let base = data::personal(self.species, Some(self.version));
        let nature = (pid % 25) as u8;
        Encounter {
            species: self.species,
            nature,
            gender: pokemon::gender(pid, base.gender_ratio),
            level: self.level,
            stats: std::array::from_fn(|i| {
                stat_value(i, base.stats[i], ivs[i], 0, self.level, Some(nature.into()))
            }),
            ending: Ending::Caught,
            grown: &[],
        }
    }

    pub(super) fn case(&self, tv: bool, encounters: Vec<Encounter>) -> Case {
        let mut case = cases().remove(0);
        case.setup.encounters = encounters;
        case.setup.stationary = Some(self.game);
        case.setup.summary_cursor = 0;
        // 脚本不看电视首屏。让首屏早于固定的 1000 ms 出现，两边等待才可比。
        case.setup.tv_ms = 300;
        if self.game.farewell > 0 {
            case.setup.after_catch = Scene::Dialog;
        }
        if tv {
            (case.seed, case.seed_mode, case.advances) = ("7422", 0, 25296);
        }
        case
    }

    /// 单轮跑一只普通个体。
    fn play(&self, tv: bool, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
        self.play_at(tv, 0, edit)
    }

    /// 同 [`play`](Self::play)，目标帧推后 `extra` 帧，落点仍比目标晚 12 帧。
    fn play_at(
        &self,
        tv: bool,
        extra: u32,
        edit: impl FnOnce(&mut Virtual),
    ) -> (Result<(), String>, Virtual) {
        let mut summary = self.summary(tv);
        summary.advances += u64::from(extra);
        let mut job = self.job(tv, Mode::Single);
        job.plan = Plan::for_route(self.route(), &summary).unwrap();
        run_job(self.case(tv, vec![self.mon(tv, 3, 12 + extra)]), &job, edit)
    }
}

fn row(name: &str) -> &'static Row {
    ROWS.iter().find(|row| row.fixture == name).unwrap()
}

fn log_time(world: &World, prefix: &str) -> u64 {
    let mut found = world
        .trace
        .iter()
        .filter(|(_, text)| text.starts_with(prefix));
    found.next().unwrap_or_else(|| panic!("没有「{prefix}」")).0
}

/// 对照数据的按键：按下、键名、松开，以及电视和目标的等待毫秒数。
fn reference(name: &str, round: &str, tv: bool) -> (Vec<(u64, String, u64)>, u64, u64) {
    let tv = if tv { "tv" } else { "no_tv" };
    let text = fixture(&format!("flow/{name}.fr.{round}.{tv}.json"));
    let value: Value = serde_json::from_str(&text).unwrap();
    let rows = value["events"]
        .as_array()
        .unwrap()
        .chunks(2)
        .map(|pair| {
            assert_eq!(
                (&pair[0]["pressed"], &pair[1]["pressed"]),
                (&true.into(), &false.into())
            );
            assert_eq!(pair[0]["key"], pair[1]["key"]);
            let at = |index: usize| pair[index]["at_ms"].as_u64().unwrap();
            (at(0), pair[0]["key"].as_str().unwrap().to_owned(), at(1))
        })
        .collect();
    let wait = |field: &str| value["wait_ms"][field].as_u64().unwrap_or(0);
    (rows, wait("tv_ms"), wait("target_ms"))
}

/// 一段按键换成相对 `origin` 的时刻。
fn relative<K: ToString>(rows: &[(u64, K, u64)], origin: u64) -> Vec<(u64, String, u64)> {
    let shift = |(down, key, up): &(u64, K, u64)| (down - origin, key.to_string(), up - origin);
    rows.iter().map(shift).collect()
}

// 附录 A.4：路线表的数据逐项相符，十个目标都在表里，凤王按 UP 触发。
#[test]
fn the_table_has_every_target_with_its_own_values() {
    let listed = ROUTES
        .iter()
        .filter(|route| matches!(route.kind, Kind::Stationary(_)));
    // 两个版本、两种主机。
    assert_eq!(listed.count(), 4 * ROWS.len());
    for row in both() {
        let route = row.route();
        let Target::Static {
            category,
            species,
            level,
        } = route.target
        else {
            unreachable!()
        };
        assert_eq!(
            (route.game, category, species, level),
            (row.version, row.category, row.species, row.level)
        );
        assert_eq!(route.offset, row.offset, "{species}");
        let Tv::Registered { offset } = route.tv else {
            panic!("定点的电视应登记到 Y");
        };
        assert_eq!(offset, row.tv, "{species}");
        let up = species == HO_OH;
        assert_eq!(route.trigger, if up { Key::Up } else { Key::A });
        assert_eq!(route.needs.contains(&Need::OneStepUp), up);
        assert_eq!(route.needs.contains(&Need::FacingTarget), !up);
        for need in [Need::FreePartySlot, Need::MasterBallFirst] {
            assert!(route.needs.contains(&need), "{species} {need:?}");
        }
        assert!(!route.needs.contains(&Need::SweetScentLead));
        // 规划器认得这个目标，搜出的方案才能找到路线。
        let name = data::species_name(species);
        assert!(frlg_rng::planner::static_targets(row.version, category).contains(&name.as_str()));
    }
}

// 设备不耗时的情况下与 0.0.3 脚本对照。读档到触发键、触发键到自己的宝可梦出场、投球、
// 抓获后的对话直到选中宝可梦，各段内部逐毫秒相同；段与段之间等画面，只要求次序相同。
#[test]
fn every_target_matches_the_script_reference() {
    for row in both() {
        for tv in [false, true] {
            let name = format!("{} {} {} 电视 {tv}", row.version, row.fixture, row.species);
            // 对照数据没有开关菜单调奇偶，目标帧取两种奇偶中不用开菜单的那一个。
            let (result, device) = (0..2)
                .map(|extra| {
                    row.play_at(tv, extra, |device| {
                        device.world.write_ms = 0;
                        device.world.read_ms = 0;
                    })
                })
                .find(|(_, device)| results(&device.world)[0]["executed"]["menu"] == false)
                .unwrap();
            assert_eq!(result, Ok(()), "{name}");
            let rows = presses(&device.world);
            let (round0, tv0, _) = reference(row.fixture, "round0", tv);
            let (formal, tv_wait, target_wait) = reference(row.fixture, "formal", tv);
            let steps = round0.len();

            // 第 0 轮停在触发键之前，随后按 HOME 重开。读档的最后一键是 B，之后等 2500 ms。
            let measured = log_time(&device.world, "日志 实测 F1");
            let next = rows.iter().position(|row| row.0 >= measured).unwrap();
            assert_eq!(rows[next].1, "HOME", "{name}");
            let loaded = rows[next - steps - 1];
            assert_eq!(loaded.1, "B", "{name}");
            assert_eq!(
                relative(&rows[next - steps..next], loaded.2 + 2500),
                relative(&round0, 0),
                "{name} 第 0 轮"
            );
            assert_eq!(tv0, 0);
            // 最后一键之后的等待也要相同，否则测出的固定耗时会偏。
            let f2 = results(&device.world)[0]["f2Ms"].as_u64().unwrap();
            let approach: u64 = formal[steps].0 - tv_wait - target_wait;
            // 读档是按住 A 1000、等 500、按 B 50、等 2500。
            assert_eq!(f2, 1000 + 500 + 50 + 2500 + approach, "{name}");

            let trigger = rows
                .iter()
                .position(|row| row.0 >= log_time(&device.world, "日志 定点推帧"))
                .unwrap();
            let executed = &results(&device.world)[0]["executed"];
            let ticks = |field: &str| executed[field].as_u64().unwrap();
            // 扣掉两边各自的电视和目标等待。
            let fixed = |rows: Vec<(u64, String, u64)>, tv_wait: u64, wait: u64| {
                let shift = |(index, (down, key, up)): (usize, (u64, String, u64))| {
                    let mut late = if tv && index >= 1 { tv_wait } else { 0 };
                    if index >= steps {
                        late += wait;
                    }
                    (down - late, key, up - late)
                };
                rows.into_iter().enumerate().map(shift).collect::<Vec<_>>()
            };
            // 触发键、触发后的对话和出场。
            let ball = trigger + row.game.talk.len() - row.game.trigger + 1;
            let split = steps + ball - trigger;
            let origin = rows[trigger - steps - 1].2 + 2500;
            assert_eq!(
                fixed(
                    relative(&rows[trigger - steps..ball], origin),
                    ticks("tv") * 100 / 6,
                    ticks("f2") * 100 / 12
                ),
                fixed(relative(&formal[..split], 0), tv_wait, target_wait),
                "{name} 到出场为止"
            );
            // 出场后先等满固定时间，再用 100 ms 确认抓捕菜单。

            let confirm =
                (rows[ball].0 - rows[ball - 1].2) - (formal[split].0 - formal[split - 1].2);
            assert!(
                (100..160).contains(&confirm),
                "{name} 出场后多等 {confirm} ms"
            );
            let segment = |rows: Vec<(u64, String, u64)>| relative(&rows, rows[0].0);
            assert_eq!(
                segment(relative(&rows[ball..ball + 7], 0)),
                segment(relative(&formal[split..split + 7], 0)),
                "{name} 投球"
            );
            assert_eq!(formal[split].1, "RIGHT");
            // 抓获后的 B、打开菜单和选中宝可梦。能力页读完的 RIGHT 脚本没有录。
            assert_eq!(rows.last().unwrap().1, "RIGHT");
            assert_eq!(
                segment(relative(&rows[ball + 7..rows.len() - 1], 0)),
                segment(relative(&formal[split + 7..], 0)),
                "{name} 抓获之后"
            );
            // 菜单光标停在首行是定点的正常情况，不该提示异常。
            let mut trace = device.world.trace.iter();
            assert!(
                !trace.any(|(_, text)| text.contains("不在通常的")),
                "{name}"
            );
        }
    }
}

// 离线走通：每个目标都反查出唯一个体，偏差与生成时给定的一致，补偿按附录计入推帧。
#[test]
fn every_target_finds_the_true_individual() {
    for row in both() {
        for tv in [false, true] {
            let name = format!("{} {} {} 电视 {tv}", row.version, row.fixture, row.species);
            let (result, device) = row.play(tv, |_| {});
            assert_eq!(result, Ok(()), "{name}");
            let value = &results(&device.world)[0];
            let hits = value["candidates"].as_array().unwrap();
            assert_eq!(hits.len(), 1, "{name}");
            assert_eq!(
                (
                    &hits[0]["method"],
                    &hits[0]["rowDelta"],
                    &hits[0]["frameDelta"]
                ),
                (&1.into(), &3.into(), &12.into()),
                "{name}"
            );
            let int = |value: &Value| value.as_i64().unwrap();
            let executed = &value["executed"];
            let spent = int(&value["f1Ms"]) * 3 / 50 + int(&value["f2Ms"]) * 3 / 25;
            let menu = if executed["menu"] == true { 131 } else { 0 };
            let extra = if tv { i64::from(row.tv) - 675 } else { 0 };
            assert_eq!(
                int(&executed["tv"]) * 314 + int(&executed["f2"]) + menu,
                row.summary(tv).advances as i64 - spent + i64::from(row.offset) + extra,
                "{name}"
            );
        }
    }
}

// 网关测试共用的引梦貘人个体与这里生成的是同一只。
#[test]
fn the_shared_case_uses_the_generated_individual() {
    let (shared, mon) = (
        hypno_case().setup.encounters[0],
        row("hypno").mon(false, 3, 12),
    );
    let fields = |mon: &Encounter| (mon.species, mon.nature, mon.gender, mon.level, mon.stats);
    assert_eq!(fields(&shared), fields(&mon));
}

// SPEC-FRLG：定点反查出多只时照常喂糖，等级超出固定等级也能继续，剩一只后得到真实个体。
#[test]
fn a_tie_is_broken_by_feeding_candies() {
    let row = row("electrode");
    let job = row.job(true, Mode::Single);
    // 目标 Seed 晚 136 帧的这一只，34 级时与窗口内另一只的能力完全相同。
    let mon = row.mon(true, 0, 136);
    let read = Capture {
        species: mon.species,
        nature: mon.nature,
        gender: mon.gender,
        level: mon.level,
        stats: mon.stats,
    };
    let hits = job.plan.search(read, || Ok(())).unwrap();
    assert_eq!(hits.len(), 2);
    assert_ne!(hits[0].ivs, hits[1].ivs);
    let base = data::personal(mon.species, Some("fr_nx2")).stats;
    for hit in &hits {
        let grown = (1..=20).map(|step| {
            let level = mon.level + step;
            let nature = Some(mon.nature.into());
            Grown {
                level,
                stats: std::array::from_fn(|i| {
                    stat_value(i, base[i], hit.ivs[i], 0, level, nature)
                }),
                learn: None,
                evolves: false,
                other: None,
                shiny: false,
            }
        });
        let mut mon = mon;
        mon.grown = Vec::leak(grown.collect());
        let mut case = row.case(true, vec![mon]);
        case.setup.candies = 20;
        let (result, device) = run_job(case, &job, |_| {});
        assert_eq!(result, Ok(()));
        let value = &results(&device.world)[0];
        assert!(!value["candies"].as_array().unwrap().is_empty());
        let left = value["candidates"].as_array().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["ivs"], json!(hit.ivs));
    }
}

// 菜单调奇偶、连续校准都沿用共用流程：第二轮重新读档、再次对话，仍按同一张按键表。
#[test]
fn continuous_rounds_repeat_the_same_dialogue() {
    for name in ["hypno", "snorlax", "mewtwo", "electrode"] {
        let row = row(name);
        let mut last = row.mon(false, 1, 4);
        last.ending = Ending::SpriteShiny;
        let case = row.case(false, vec![row.mon(false, 3, 13), last]);
        let (result, device) = run_job(case, &row.job(false, Mode::Continuous), |_| {});
        assert_eq!(result, Ok(()), "{name}");
        assert_eq!(results(&device.world).len(), 1, "{name}");
        // 出闪停在战斗里：最后一键是触发后的对话，没有让自己的宝可梦出场。
        let rows = presses(&device.world);
        let keys: Vec<_> = rows.iter().map(|row| row.1).collect();
        assert!(keys.ends_with(row.game.talk), "{name} {keys:?}");
    }
}

// SPEC-LOCK：对话、演出和抓获后的剧情里任意时刻停止，之后不再按键并已归中。
#[test]
fn stopping_anywhere_releases_everything() {
    let mut random = Random(40);
    for name in ["hypno", "snorlax", "legendary_birds", "ho_oh"] {
        let row = row(name);
        let (_, whole) = row.play(false, |_| {});
        let end = whole.world.now;
        let mut stops: Vec<_> = (0..60).map(|_| 5000 + random.below(end - 5000)).collect();
        for (down, _, up) in presses(&whole.world) {
            stops.extend([down, down + 1, up, up + 1]);
        }
        for stop in stops {
            let (result, device) = row.play(false, |device| device.world.stop_at = Some(stop));
            for (down, key, _) in presses(&device.world) {
                assert!(down < stop, "{name} 在 {stop} ms 停止后仍按下 {key}");
            }
            if stop < end {
                assert!(result.unwrap_err().contains(STOPPED), "{name} {stop}");
                assert!(device.world.now <= stop + 10, "{name} {stop}");
            }
        }
    }
}

// SPEC-FRLG：名称晚于固定等待出现时，认清并排除闪光之后才出场；始终认不出就停机，不按出场键。
#[test]
fn the_name_is_read_before_sending_out() {
    for row in both() {
        for late in [0, 3000, 9000, 60000] {
            let mut case = row.case(false, vec![row.mon(false, 3, 12)]);
            let mut game = row.game;
            game.appear_ms += late;
            case.setup.stationary = Some(game);
            let (result, device) = run_job(case, &row.job(false, Mode::Single), |_| {});
            let rows = presses(&device.world);
            if late == 60000 {
                assert!(result.unwrap_err().contains("野生名称和精灵图"));
                let keys: Vec<_> = rows.iter().map(|row| row.1).collect();
                assert!(keys.ends_with(game.talk), "{}", row.fixture);
                continue;
            }
            assert_eq!(result, Ok(()), "{} {late}", row.fixture);
            let ball = rows
                .windows(2)
                .position(|p| (p[0].1, p[1].1) == ("RIGHT", "UP"));
            let sent = rows[ball.unwrap() - 1];
            assert_eq!(sent.1, "B");
            let named = log_time(&device.world, "日志 精灵和名称一致");
            assert!(sent.0 >= named, "{} {late}", row.fixture);
        }
    }
}

/// 全部定点各一个能走完单轮的场景，供声音判闪的用例使用。
pub(super) fn scenes() -> Vec<(String, Case, Job)> {
    both()
        .map(|row| {
            let name = format!("{} {}", row.version, row.species);
            let case = row.case(false, vec![row.mon(false, 3, 12)]);
            (name, case, row.job(false, Mode::Single))
        })
        .collect()
}

// SPEC-FRLG：四处判闪和未捕获都照常停机，之后不再按键。
#[test]
fn shiny_or_failed_battles_stop_at_once() {
    for row in both() {
        for (ending, last) in [
            (Ending::SpriteShiny, *row.game.talk.last().unwrap()),
            (Ending::LateShiny, "B"),
            (Ending::SummaryShiny, "A"),
            (Ending::Fainted, "B"),
            (Ending::Broke, "A"),
        ] {
            let mut mon = row.mon(false, 3, 12);
            mon.ending = ending;
            let case = row.case(false, vec![mon]);
            let (result, device) = run_job(case, &row.job(false, Mode::Continuous), |_| {});
            let shiny = !matches!(ending, Ending::Fainted | Ending::Broke);
            assert_eq!(result.is_ok(), shiny, "{} {ending:?}", row.fixture);
            assert_eq!(presses(&device.world).last().unwrap().1, last, "{ending:?}");
            assert!(results(&device.world).is_empty(), "{ending:?}");
        }
    }
}

// 引梦貘人抓获后的剧情长短不定：认到游戏厅才打开菜单，一直认不到时有上限，不会无限按 B。
#[test]
fn hypno_waits_for_the_game_corner_with_a_limit() {
    let row = row("hypno");
    // 前 22 次 B 有 3 次用来关掉抓获画面，转场又吞掉 3 次，因此固定的按键最多关掉 29 句话。
    for farewell in [1, 12, 20, 29, 30, 31, 40, 45, 200] {
        let mut case = row.case(false, vec![row.mon(false, 3, 12)]);
        case.setup.stationary.as_mut().unwrap().farewell = farewell;
        let (result, device) = run_job(case, &row.job(false, Mode::Single), |_| {});
        let rows = presses(&device.world);
        let caught = log_time(&device.world, "日志 抓获成功");
        let after: Vec<_> = rows.iter().filter(|row| row.0 >= caught).collect();
        let closing = after.iter().take_while(|row| row.1 == "B").count();
        if farewell == 200 {
            assert_eq!(result, Err("抓获后的对话没有结束，未确认引梦游戏厅".into()));
            assert_eq!((closing, after.len()), (22 + 12 + 20, 22 + 12 + 20));
            continue;
        }
        assert_eq!(result, Ok(()), "{farewell}");
        assert_eq!(after[closing].1, "X");
        assert!(closing >= 22 + 13, "{farewell}：{closing}");
        // 多出来的每一次都是因为上一次还没认到。
        assert_eq!(closing > 22 + 13, farewell > 29, "{farewell}：{closing}");
    }
}

// 目标被抓走后地图与参照不再相符，不能因此停机；菜单打不开时仍要停。
#[test]
fn the_vanished_target_does_not_block_the_return() {
    for name in ["electrode", "deoxys"] {
        let row = row(name);
        let (result, _) = row.play(false, |_| {});
        assert_eq!(result, Ok(()));
        let mut case = row.case(false, vec![row.mon(false, 3, 12)]);
        case.setup.after_catch = Scene::Black;
        let (result, device) = run_job(case, &row.job(false, Mode::Single), |_| {});
        assert!(result.unwrap_err().contains("菜单光标未到"), "{name}");
        assert_eq!(presses(&device.world).last().unwrap().1, "X");
    }
}

// R.5：凤王缺图，叶绿的代欧奇希斯缺防御形态的精灵图，与日版、神秘礼物存档和别的搜索方法在按键前拒绝并写明原因。
// #104：其余都能生成方案。洛奇亚和代欧奇希斯的存档通常开启过神秘礼物，两种存档都放行。
#[test]
fn only_recognizable_targets_get_a_plan() {
    let options = RunOptions::default();
    for row in &ROWS {
        let summary = row.summary(false);
        let plan = Plan::new(&summary, &options);
        let event = row.category == "Event";
        assert_eq!(row.route().blocked.is_some(), row.species == HO_OH);
        assert!(row.route().unverified, "定点都没有实机记录");
        if row.species == HO_OH {
            let reason = plan.err().unwrap();
            assert!(
                reason.contains("Ho-Oh") && reason.contains("'-'"),
                "{reason}"
            );
        } else {
            assert_eq!(plan.unwrap().target_species, row.species);
        }
        let gift = RunOptions {
            mystery_gift_enabled: true,
            ..RunOptions::default()
        };
        let accepted = event && row.species != HO_OH;
        assert_eq!(Plan::new(&summary, &gift).is_ok(), accepted);
        for game in ["fr_nx", "lg_nx", "lg_nx2", "fr_jpn_nx2"] {
            let mut other = summary.clone();
            other.game = game.into();
            if game.starts_with("lg") {
                other.seed = "12BB".into();
            }
            let refused = Plan::new(&other, &options).err();
            let forme = "缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取";
            let expected = match (game, row.species) {
                (_, HO_OH) => {
                    assert!(refused.unwrap().contains("Ho-Oh"), "{game}");
                    continue;
                }
                ("fr_jpn_nx2", _) => Some("原生校准的路线表里没有这个目标"),
                (_, 386) if game.starts_with("lg") => Some(forme),
                _ => None,
            };
            assert_eq!(refused.as_deref(), expected, "{game}");
        }
        for method in ["Static 2", "Static 4"] {
            let mut other = summary.clone();
            other.method = method.into();
            assert!(Plan::new(&other, &options).is_err(), "{method}");
        }
        let mut other = summary.clone();
        other.category = "Gift".into();
        assert!(Plan::new(&other, &options).is_err());
    }
    // 固定耗时较长的目标，帧数不够时仍由预算检查拦下，不会截断成 0。
    let plan = Plan::for_route(row("deoxys").route(), &row("deoxys").summary(false)).unwrap();
    let elapsed = |f2_ms| Measurement { f1_ms: 3500, f2_ms };
    assert!(plan.waits(elapsed(4000), 0).is_ok());
    assert!(plan.waits(elapsed(100_000), 0).is_err());
}
