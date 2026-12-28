//! 火红叶绿的轮次记录（Issue #108）：真实网关跑虚拟场景，经 `records.*` 查询、清理和导出。

use super::super::{
    native::{Interrupt, offline, play_on},
    sim::game::{
        self, Beast, Case, Encounter, Ending, Safari, Scene, Talk, Trip, World, cases, egg_case,
        starter_case,
    },
    sound::{NoDevice, Sound},
};
use super::*;
use bdsp_ledger::{RoundKey, RoundOutcome, RoundSummary, TaskKind};
use frlg_automation::{
    flow::{ROUTES, Route},
    grass::Plan,
};
use tempfile::TempDir;

/// 走不完时到这一刻强行停止，用例才会失败而不是卡住。
const LIMIT: Interrupt = Interrupt::Stop(20_000_000);

fn plan(case: &Case, target: (&str, &str, u16)) -> Plan {
    let mut summary = sample_summary();
    summary.game = "fr_nx2".into();
    (summary.category, summary.location) = (target.0.into(), target.1.into());
    if target.1.is_empty() {
        summary.method = "Static 1".into();
    }
    summary.species_id = target.2;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let wanted = |route: &&Route| {
        let (category, location) = route.target.place();
        route.game == "fr_nx2"
            && category == target.0
            && location.unwrap_or_default() == target.1
            && route.target.species(route.game).contains(&target.2)
    };
    let route = ROUTES.iter().find(wanted).expect("路线表里有这个目标");
    Plan::for_route(route, &summary).unwrap()
}

const GRASS: (&str, &str, u16) = ("Grass", "Cerulean Cave 1F", 42);

fn named(name: &str) -> Case {
    cases().into_iter().find(|case| case.name == name).unwrap()
}

struct Played {
    /// 数据目录，用例结束时随之删除。
    _dir: TempDir,
    gateway: CoreGateway,
    world: World,
}

impl Played {
    fn ask(&self, command: &str, payload: Value) -> Value {
        self.gateway.request(command, payload).unwrap()
    }

    /// 由旧到新的轮次记录。
    fn rounds(&self) -> Vec<Value> {
        let mut rows = self
            .ask("records.rounds", json!({}))
            .as_array()
            .unwrap()
            .clone();
        rows.sort_by_key(|row| row["round"].as_u64());
        rows
    }

    /// 去掉含 `text` 的行之后的完整经过，含时刻、按键、日志、截图和结果。
    fn trace(&self, text: &str) -> Vec<(u64, String)> {
        let rows = self.world.trace.iter();
        rows.filter(|row| !row.1.contains(text)).cloned().collect()
    }
}

fn play_with(
    case: Case,
    target: (&str, &str, u16),
    interrupt: Interrupt,
    sound: Option<Sound>,
    before: impl FnOnce(&CoreGateway),
) -> Played {
    let dir = tempfile::tempdir().unwrap();
    let gateway = offline(dir.path());
    before(&gateway);
    play_in(dir, gateway, case, target, interrupt, sound)
}

fn play_in(
    dir: TempDir,
    gateway: CoreGateway,
    case: Case,
    target: (&str, &str, u16),
    interrupt: Interrupt,
    sound: Option<Sound>,
) -> Played {
    // 与正式运行一样放在数据目录下，记录里才是相对路径。
    let run = gateway.frlg_dir().join("native-runs/7");
    fs::create_dir_all(&run).unwrap();
    let plan = plan(&case, target);
    let world = play_on(&gateway, &run, case, plan, interrupt, sound);
    Played {
        _dir: dir,
        gateway,
        world,
    }
}

fn play(case: Case, target: (&str, &str, u16)) -> Played {
    play_with(case, target, LIMIT, None, |_| {})
}

fn beast_case() -> Case {
    let mut case = egg_case();
    let fled = Encounter {
        species: 243,
        level: 50,
        gender: 2,
        ending: Ending::Fled,
        ..case.setup.encounters[0]
    };
    let ending = Ending::SpriteShiny;
    case.setup.encounters = vec![fled, Encounter { ending, ..fled }];
    case.setup.trip = Some(Trip::Beast(Beast {
        meets: vec![30, 5],
        appear_ms: 1500,
        unread: false,
        repel_turn: Some(2),
        edge: Scene::Forest,
    }));
    case
}

fn gift_case() -> Case {
    let mut case = cases().remove(0);
    let eevee = Encounter {
        species: 133,
        nature: 0,
        gender: 0,
        level: 25,
        stats: [66, 36, 33, 31, 41, 36],
        ending: Ending::Caught,
        grown: &[],
    };
    case.setup.summary_cursor = 0;
    case.setup.encounters = vec![eevee];
    case.setup.talk = Some(Talk {
        keys: vec!["A".into(), "B".into()],
        trigger: 0,
        last: Encounter { level: 26, ..eevee },
        refused: false,
    });
    case
}

/// 狩猎地带连续校准：前 `fled` 只逃跑作废，下一只在精灵图判出闪光。
fn safari_case(fled: usize) -> Case {
    let mut case = named("continuous");
    let mon = Encounter {
        species: 32,
        ending: Ending::Caught,
        ..case.setup.encounters[0]
    };
    case.setup.encounters = vec![mon; fled + 1];
    case.setup.encounters[fled].ending = Ending::SpriteShiny;
    case.setup.spot = 7;
    case.setup.safari = Some(Safari {
        goal: (-2, -3),
        fates: vec![(2, Scene::Fled); fled],
        ..Safari::default()
    });
    case
}

const SAFARI: (&str, &str, u16) = ("Grass", "Safari Zone Center", 32);

// 每类目标各跑一次，逐项核对记录内容。没有的项缺省，不写成空值或零。
#[test]
fn every_kind_of_target_leaves_its_own_record() {
    for (case, target, outcome, detail, lag) in [
        (gift_case(), ("Gift", "", 133), "stopped", "多解", None),
        (
            named("single"),
            GRASS,
            "stopped",
            "校正后预计等待",
            Some("clear"),
        ),
        (
            egg_case(),
            ("Gift", "", 175),
            "stopped",
            "多解",
            Some("clear"),
        ),
        (beast_case(), ("Roaming", "", 243), "shiny", "精灵图", None),
        (safari_case(0), SAFARI, "shiny", "精灵图", None),
    ] {
        let (seed, advances) = (case.seed, case.advances);
        let played = play(case, target);
        let rows = played.rounds();
        assert_eq!(rows.len(), 1, "{target:?} {rows:?}");
        let row = &rows[0];
        assert_eq!(
            (&row["runId"], &row["round"], &row["kind"]),
            (&json!("1"), &json!(1), &json!("frlg"))
        );
        assert_eq!(row["frozen"]["species"], target.2);
        assert_eq!(row["outcome"], outcome, "{row}");
        assert!(row["startedAt"].as_u64() <= row["endedAt"].as_u64());
        let body = &row["frlg"];
        let end = &played.world.trace.last().unwrap().1;
        assert!(
            body["detail"].as_str().unwrap().contains(detail),
            "{end} {row}"
        );
        assert_eq!(
            (&body["game"], &body["category"], &body["targetSeed"]),
            (&json!("fr_nx2"), &json!(target.0), &json!(seed))
        );
        assert_eq!(body["targetAdvances"], advances);
        // #104：标记只取自路线表，有实机记录的只有华蓝洞窟 1F 草丛，这时整个字段不出现。
        let mark = (target != GRASS).then_some(&Value::Bool(true));
        assert_eq!(body.get("unverified"), mark, "{target:?}");
        let location = (!target.1.is_empty()).then(|| json!(target.1));
        assert_eq!(body.get("location"), location.as_ref());
        assert_eq!(body["retries"], 0);
        assert_eq!(body.get("retryReason"), None);
        assert_eq!(body.get("sound"), None);
        assert_eq!(body.get("lag"), lag.map(|lag| json!(lag)).as_ref(), "{row}");
        // 有结果文件的才引用，路径从数据目录起，指向的正是这一轮的结果。
        let saved = body.get("resultFile").map(|file| {
            let file = played.gateway.frlg_dir().join(file.as_str().unwrap());
            serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap()
        });
        assert_eq!(saved.is_none(), outcome == "shiny", "{row}");
        let hits = saved.map_or(Vec::new(), |saved| {
            saved["candidates"].as_array().unwrap().clone()
        });
        assert_eq!(row["candidateCount"], hits.len());
        if let [hit] = &hits[..] {
            assert_eq!(
                (&body["seed"], &body["advances"]),
                (&hit["seed"], &hit["advances"])
            );
        } else {
            // 多解时不挑一个充数。
            assert_eq!(body.get("advances"), None, "{row}");
        }
    }
}

fn brief(row: &Value) -> (u64, String, String) {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    (
        row["round"].as_u64().unwrap(),
        text(&row["outcome"]),
        text(&row["frlg"]["detail"]),
    )
}

// 连续校准每轮一条：普通个体与反查无解的写明为什么重开，最后一轮写遇闪停机。
// 记录只进历史：不占活跃轮，不发珍钻的运行终态，否则会多弹一次通知。
#[test]
fn each_restart_and_the_shiny_stop_are_recorded_in_order() {
    let played = play(named("continuous"), GRASS);
    let rows = played.rounds();
    let (last, restarted) = rows.split_last().unwrap();
    let expected = ["普通个体", "反查无解", "普通个体"];
    for (index, (row, reason)) in restarted.iter().zip(expected).enumerate() {
        assert_eq!(
            brief(row),
            (
                index as u64 + 1,
                "notShiny".into(),
                format!("{reason}，已重开下一轮")
            )
        );
        // 唯一解才写 Seed 与帧数，每轮只引用自己的结果。
        assert_eq!(row["frlg"].get("seed").is_some(), reason == "普通个体");
        assert_eq!(row["frlg"].get("advances").is_some(), reason == "普通个体");
        let file = match index {
            0 => "native-runs/7/result.json".into(),
            _ => format!("native-runs/7/rounds/{}/result.json", index + 1),
        };
        assert_eq!(row["frlg"]["resultFile"], file);
    }
    assert_eq!(restarted.len(), 3);
    let (round, outcome, detail) = brief(last);
    assert_eq!((round, outcome.as_str()), (4, "shiny"));
    assert!(detail.contains("精灵图检测到闪光"), "{detail}");
    // 上一轮的读数和判闪结论不会留到这一轮。
    assert_eq!(last["candidateCount"], 0);
    for field in ["seed", "advances", "lag", "resultFile"] {
        assert_eq!(last["frlg"].get(field), None, "{field}");
    }
    let snapshot = played.gateway.ledger.snapshot();
    assert!(snapshot.active().is_none() && snapshot.last_terminal().is_none());
}

// 御三家几轮候选合起来才定得出来：定不出的写分不清，定出来的写那一只，不写第一只。
#[test]
fn starters_record_the_located_candidate() {
    let played = play(starter_case(), ("Starter", "", 4));
    let rows = played.rounds();
    let outcomes: Vec<_> = rows.iter().map(|row| brief(row).1).collect();
    assert_eq!(outcomes, ["notShiny", "notShiny", "notShiny", "shiny"]);
    for row in &rows {
        assert_eq!(
            (&row["frlg"]["category"], &row["frozen"]["species"]),
            (&json!("Starter"), &json!(4))
        );
        // 领取没有战斗，两项判闪都没有结论。
        assert_eq!(
            (row["frlg"].get("sound"), row["frlg"].get("lag")),
            (None, None)
        );
    }
    for row in &rows[..2] {
        assert_eq!(brief(row).2, "分不清是哪一只，已重开下一轮");
        assert!(row["candidateCount"].as_u64().unwrap() > 1);
        assert_eq!(row["frlg"].get("advances"), None);
    }
    let settled = &rows[2]["frlg"];
    let file = played
        .gateway
        .frlg_dir()
        .join("native-runs/7/rounds/3/result.json");
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let hit = &saved["candidates"][saved["located"]["candidate"].as_u64().unwrap() as usize];
    assert_eq!(
        (&settled["seed"], &settled["advances"]),
        (&hit["seed"], &hit["advances"])
    );
    assert_eq!(brief(&rows[2]).2, "普通个体，已重开下一轮");
}

// 作废重开沿用同一轮号，只留一条记录，写明重开过几次和最近一次的原因。
#[test]
fn voided_attempts_share_one_record_and_are_counted() {
    for fled in 0..=3 {
        let played = play(safari_case(fled), SAFARI);
        let rows = played.rounds();
        assert_eq!(rows.len(), 1, "{fled}");
        let body = &rows[0]["frlg"];
        assert_eq!(
            (&rows[0]["round"], &body["retries"]),
            (&json!(1), &json!(fled))
        );
        assert_eq!(rows[0]["outcome"], "shiny");
        match fled {
            0 => assert_eq!(body.get("retryReason"), None),
            _ => assert!(
                body["retryReason"]
                    .as_str()
                    .unwrap()
                    .contains("第 1 轮作废，对方逃跑")
            ),
        }
        // 前几次的判闪结论随作废一起清掉，最后一次停在精灵图，没有走到时差。
        assert_eq!(body.get("lag"), None);
    }
}

// 停止、报错和能力没读出来各写各的结论。换轮之后、下一轮按键之前停下的，原因归刚结束的一轮，
// 不另留空的一轮。测量时停下的记作第 0 轮。
#[test]
fn stops_and_failures_keep_their_reason_in_the_right_round() {
    let stop = |at| {
        let played = play_with(
            named("continuous"),
            GRASS,
            Interrupt::Stop(at),
            None,
            |_| {},
        );
        let rows = played.rounds();
        rows.iter().map(brief).collect::<Vec<_>>()
    };
    assert_eq!(stop(6000), [(0, "userStopped".into(), "手动停止".into())]);
    let full = play(named("continuous"), GRASS);
    let second = full
        .world
        .trace
        .iter()
        .filter(|(_, text)| text.contains("正在核对野生精灵"))
        .nth(1)
        .unwrap()
        .0;
    let rows = stop(second);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!((rows[0].0, rows[0].1.as_str()), (1, "notShiny"));
    assert_eq!(rows[1], (2, "userStopped".into(), "手动停止".into()));

    let left = play_with(
        named("continuous"),
        GRASS,
        Interrupt::LeavePage,
        None,
        |_| {},
    );
    let rows = left.rounds();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (round, outcome, detail) = brief(&rows[0]);
    assert_eq!((round, outcome.as_str()), (1, "failed"));
    let end = &left.world.trace.last().unwrap().1;
    assert!(end.ends_with(&detail), "{end} / {detail}");

    let lost = play_with(
        named("continuous"),
        GRASS,
        Interrupt::Lose(second),
        None,
        |_| {},
    );
    let ended = brief(lost.rounds().last().unwrap());
    assert_eq!(ended, (2, "failed".into(), "视频已断开或换源".into()));

    let mut case = game::candy_case();
    case.mode = "连续校准";
    let unread = Encounter {
        stats: game::UNREADABLE,
        ..case.setup.encounters[0]
    };
    case.setup.encounters = vec![unread; 3];
    let rows = play(case, GRASS).rounds();
    assert_eq!(rows.len(), 3);
    for row in &rows[..2] {
        assert_eq!(brief(row).1, "notShiny");
        assert_eq!(brief(row).2, "能力没读出来，已重开下一轮");
        assert_eq!(
            (&row["candidateCount"], row["frlg"].get("seed")),
            (&json!(0), None)
        );
    }
    let (_, outcome, detail) = brief(&rows[2]);
    assert_eq!(outcome, "failed");
    assert!(detail.contains("能力没读出来"), "{detail}");
}

// 声音与时差各写各的结论，没听清不能写成没听到。
#[test]
fn sound_and_lag_are_recorded_separately() {
    let hear = |case, sound| {
        let played = play_with(case, GRASS, LIMIT, sound, |_| {});
        let row = played.rounds().pop().unwrap();
        let body = &row["frlg"];
        (
            row["outcome"].clone(),
            body["sound"].clone(),
            body["lag"].clone(),
        )
    };
    let deaf = || Some(Sound::open(None, "mic"));
    assert_eq!(
        hear(named("single"), None),
        (json!("stopped"), Value::Null, json!("clear"))
    );
    assert_eq!(
        hear(named("single"), deaf()),
        (json!("stopped"), json!("unclear"), json!("clear"))
    );
    assert_eq!(
        hear(named("shiny_late"), deaf()),
        (json!("shiny"), json!("unclear"), json!("shiny"))
    );
    // 判出闪光之后等分数时按停止，结论仍是出闪。
    let plain = play(named("shiny_sprite"), GRASS);
    let sound = Sound::undecided(Arc::new(NoDevice));
    let stop = Interrupt::Stop(plain.world.now + 1000);
    let played = play_with(named("shiny_sprite"), GRASS, stop, Some(sound), |_| {});
    let row = played.rounds().pop().unwrap();
    assert_eq!(row["outcome"], "shiny");
    assert_eq!(brief(&row).2, brief(&plain.rounds()[0]).2);
}

// 判出闪光后正按着截图键录像时停止或断流，这一轮的结论仍是出闪。
#[test]
fn an_interrupted_recording_is_still_recorded_as_shiny() {
    let plain = play(named("shiny_sprite"), GRASS);
    let mut rows = plain.world.trace.iter();
    let held = rows.find(|(_, text)| text == "按下 CAPTURE").unwrap().0 + 100;
    let shiny = brief(&plain.rounds()[0]);
    assert_eq!(shiny.1, "shiny");
    for interrupt in [
        Interrupt::Stop(held),
        Interrupt::Lose(held),
        Interrupt::Unplug(held),
        Interrupt::Cancel(held),
    ] {
        let cut = play_with(named("shiny_sprite"), GRASS, interrupt, None, |_| {});
        let missed = |row: &&(u64, String)| row.1.contains("自动录像没有完成");
        assert_eq!(cut.world.trace.iter().filter(missed).count(), 1);
        assert_eq!(cut.rounds().len(), 1);
        assert_eq!(brief(&cut.rounds()[0]), shiny, "{interrupt:?}");
    }
}

// 孵蛋先用水面的野生核对 Seed。Seed 不对时读的是那只野生，它比蛋晚遇到，帧数与目标没有可比性，
// 只能写下 Seed。核对通过后骑车途中停下的，已经确认的 Seed 也要留下。
#[test]
fn a_seed_check_records_the_seed_but_not_the_wild_frame() {
    // 表里往后 2 行的 Seed，核对用的野生仍指向 B744。
    let mut case = egg_case();
    case.seed = "47C0";
    let egg = ("Gift", "", 175);
    let played = play(case, egg);
    let row = &played.rounds()[0];
    let file = played.gateway.frlg_dir().join("native-runs/7/result.json");
    let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(saved["seedCheck"], true);
    assert_eq!(saved["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&row["round"], &row["frlg"]["seed"]),
        (&json!(1), &json!("B744"))
    );
    assert_eq!(row["frlg"].get("advances"), None, "{row}");

    let whole = play(egg_case(), egg);
    let mut rows = whole.world.trace.iter();
    let riding = rows.find(|(_, text)| text.contains("开始孵蛋")).unwrap().0 + 60_000;
    let cut = play_with(egg_case(), egg, Interrupt::Stop(riding), None, |_| {});
    let row = &cut.rounds()[0];
    assert_eq!(row["outcome"], "userStopped");
    assert_eq!(row["frlg"]["seed"], egg_case().seed, "{row}");
    assert_eq!(row["frlg"].get("advances"), None);
}

fn filler(run: &str, round: u32) -> RoundSummary {
    let text = json!({"runId":run, "round":round, "startedAt":1, "endedAt":2, "kind":"frlg", "outcome":"stopped",
        "frozen":{"delay":0,"strategy":"fixed","species":42,"scriptWaitFrames":0},
        "candidateCount":0, "warnings":[], "researchCount":0});
    serde_json::from_value(text).unwrap()
}

const UNSAVED: &str = "的轮次记录没有写入";

// 记录写不进去时，按键、时刻、日志、截图、结果和结束原因与写得进去时逐条相同，只多一条说明。
// 账本里预先占住本次运行的最大轮号，之后的每一条都会被拒绝。
#[test]
fn a_rejected_record_changes_nothing_but_one_log_line() {
    type Scene = (Box<dyn Fn() -> Case>, (&'static str, &'static str, u16));
    let mut scenes: Vec<Scene> = vec![
        (Box::new(egg_case), ("Gift", "", 175)),
        (Box::new(beast_case), ("Roaming", "", 243)),
        (Box::new(gift_case), ("Gift", "", 133)),
        (Box::new(|| safari_case(2)), SAFARI),
        (Box::new(starter_case), ("Starter", "", 4)),
    ];
    for name in cases().into_iter().map(|case| case.name) {
        scenes.push((Box::new(move || named(name)), GRASS));
    }
    for (case, target) in scenes {
        let name = case().name;
        let good = play(case(), target);
        let bad = play_with(case(), target, LIMIT, None, |gateway| {
            gateway.ledger.record_round(filler("1", u32::MAX)).unwrap();
        });
        assert_eq!(bad.trace(UNSAVED), good.world.trace, "{name}");
        let said = bad.world.trace.iter().filter(|row| row.1.contains(UNSAVED));
        assert_eq!(said.count(), good.rounds().len(), "{name}");
        assert_eq!(bad.rounds().len(), 1, "{name}");
    }
}

/// 一轮已结束的珍钻记录。
fn bdsp_round(gateway: &CoreGateway, run: &str, round: u32) {
    let key = RoundKey::new(run, round);
    let frozen = serde_json::from_value(
        json!({"delay":74,"strategy":"mode","species":387,"scriptWaitFrames":0}),
    )
    .unwrap();
    gateway
        .ledger
        .start_round(
            key.clone(),
            TaskKind::Hunt,
            bdsp_ledger::Phase::Search,
            5,
            frozen,
        )
        .unwrap();
    gateway
        .ledger
        .finish_round(&key, 6, RoundOutcome::NotShiny)
        .unwrap();
}

// 清理的三种范围对火叶记录同样有效，珍钻与火叶混在一起时互不牵连。清过的轮次不会再写回来。
#[test]
fn all_three_clear_scopes_cover_mixed_records() {
    let keys = |played: &Played| {
        let rows = played.rounds();
        let mut keys: Vec<_> = rows
            .iter()
            .map(|row| {
                let run = row["runId"].as_str().unwrap().to_owned();
                (run, row["round"].as_u64().unwrap())
            })
            .collect();
        keys.sort();
        keys
    };
    let key = |run: &str, round| (run.to_owned(), round);
    let mixed = || {
        play_with(named("continuous"), GRASS, LIMIT, None, |gateway| {
            bdsp_round(gateway, "0", 1);
            bdsp_round(gateway, "0", 2);
        })
    };
    let played = mixed();
    let all = keys(&played);
    assert_eq!(all.len(), 6);
    // 旧的珍钻记录没有火叶内容，字段整个不出现。
    let hunts = played.ask("records.rounds", json!({"runId":"0"}));
    for row in hunts.as_array().unwrap() {
        assert_eq!((&row["kind"], row.get("frlg")), (&json!("hunt"), None));
    }
    let clear = |scope| played.ask("records.clear", scope)["cleared"].clone();
    assert_eq!(clear(json!({"runId":"1","round":2})), 1);
    assert_eq!(clear(json!({"runId":"1","round":2})), 0);
    assert!(!keys(&played).contains(&key("1", 2)));
    assert_eq!(keys(&played).len(), 5);
    assert_eq!(clear(json!({"runId":"1"})), 3);
    assert_eq!(keys(&played), [key("0", 1), key("0", 2)]);
    let again = played.gateway.ledger.record_round(filler("1", 4));
    assert!(again.is_err(), "清过的轮次又写了回来");
    let played = mixed();
    assert_eq!(played.ask("records.clear", json!({}))["cleared"], 6);
    assert!(played.rounds().is_empty());
}

// 导出与珍钻同一张表，火叶内容放在末列，珍钻那一行该列为空。
#[test]
fn records_are_exported_in_the_shared_table() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(crate::HeadlessHostPorts::default());
    let mut options = GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    options.host = host.clone();
    options.clock = Some(Arc::new(super::super::sim::SimClock));
    let gateway = CoreGateway::new(options).unwrap();
    bdsp_round(&gateway, "0", 1);
    let played = play_in(dir, gateway, named("single"), GRASS, LIMIT, None);
    assert_eq!(
        played.ask("records.copy", json!({"scope":"session"}))["rows"],
        2
    );
    let text = host.clipboard();
    let rows: Vec<_> = text
        .lines()
        .map(|row| row.split('\t').collect::<Vec<_>>())
        .collect();
    assert_eq!(rows[0].last(), Some(&"frlg"));
    assert!(rows.iter().all(|row| row.len() == rows[0].len()));
    assert!(rows[1].last().unwrap().contains("fr_nx2"));
    assert_eq!(rows[2].last(), Some(&""));
    // 火叶没有 Delay，两列留空，不能写成 0 帧、固定策略。珍钻照旧。
    let column = |name| rows[0].iter().position(|head| *head == name).unwrap();
    let (delay, strategy) = (column("delay"), column("strategy"));
    assert_eq!((rows[1][delay], rows[1][strategy]), ("", ""));
    assert_eq!((rows[2][delay], rows[2][strategy]), ("74", "mode"));
}

// 正式启动的运行：记录的编号就是 `frlg.run` 返回的编号，发布运行终态时最后一条已经写好，
// 收到通知打开记录页就能看到。首轮检查时停下的也留一条，记作第 0 轮。
#[test]
fn a_real_run_is_recorded_before_its_final_state_is_published() {
    let stage = Stage::new("record-order");
    let gateway = stage.rig.gateway.clone();
    let (seen, recorded) = std::sync::mpsc::channel();
    // 钩子在持有运行登记时触发，只能直接读账本，走命令入口会等同一把锁。
    *gateway.frlg.finish_hook.lock().unwrap() = Some(Box::new(move |gateway| {
        let snapshot = gateway.ledger.snapshot();
        let rows: Vec<_> = snapshot
            .history(None)
            .map(|round| serde_json::to_value(&*round.summary).unwrap())
            .collect();
        seen.send(rows).unwrap();
    }));
    let number = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let admitted = number.clone();
    stage.play(move |gateway, moment| {
        admitted.store(moment.run, Ordering::Release);
        if gateway.frlg_busy() == Some("running") {
            gateway.stop_run(moment.run);
        }
    });
    stage.start();
    stage.rig.wait_idle();
    let rows = recorded.recv().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["runId"], number.load(Ordering::Acquire).to_string());
    assert_eq!(
        brief(&rows[0]),
        (0, "userStopped".into(), "手动停止".into())
    );
}
