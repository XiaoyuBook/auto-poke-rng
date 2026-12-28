//! Issue #10 P6：在虚拟时钟上运行整条流程，约束按键序列、时刻、停止与归中。
//! 虚拟游戏和场景与网关的 `flow_matches_the_recorded_baseline` 共用。
#[path = "flow/candy.rs"]
mod candy;
#[path = "support/device.rs"]
mod device;
#[path = "support/game.rs"]
mod game;
#[path = "flow/gift.rs"]
mod gift;
#[path = "flow/grass.rs"]
mod grass;
#[path = "flow/inconclusive.rs"]
mod inconclusive;
#[path = "flow/leaf_green.rs"]
mod leaf_green;
#[path = "flow/roaming.rs"]
mod roaming;
#[path = "flow/rods.rs"]
mod rods;
#[path = "flow/safari.rs"]
mod safari;
#[path = "flow/shiny.rs"]
mod shiny;
#[path = "flow/sound.rs"]
mod sound;
#[path = "flow/starter.rs"]
mod starter;
#[path = "flow/stationary.rs"]
mod stationary;
#[path = "flow/surf.rs"]
mod surf;
#[path = "flow/switch_1.rs"]
mod switch_1;
#[path = "flow/togepi.rs"]
mod togepi;
#[path = "flow/unread.rs"]
mod unread;
#[path = "flow/unverified.rs"]
mod unverified;

use device::{STOPPED, Virtual, run, run_job, summary};
use frlg_automation::{
    flow::{Flow, Key, Mode, Need, ROUTES, Route, Target, Tv},
    grass::Plan,
    map_reference::{FallbackReason, LearnOutcome},
    project::RunOptions,
};
use game::{Case, Scene, World, cases, learned, learned_at};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn case(name: &str) -> Case {
    cases().into_iter().find(|case| case.name == name).unwrap()
}

// 固定种子的伪随机数，失败时按打印的参数即可重现（R.4）。
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % limit
    }
}

/// 按下的写出时刻、键名和随后归中的写出时刻。按下与归中必须一一交替。
fn presses(world: &World) -> Vec<(u64, &str, u64)> {
    let mut rows = Vec::new();
    let mut held = None;
    for (at, text) in &world.trace {
        if let Some(key) = text.strip_prefix("按下 ") {
            assert_eq!(held.replace((*at, key)), None, "{at} ms 未归中就再次按键");
        } else if text == "归中"
            && let Some((down, key)) = held.take()
        {
            rows.push((down, key, *at));
        }
    }
    assert_eq!(held, None, "最后一次按键没有归中");
    rows
}

fn results(world: &World) -> Vec<Value> {
    world
        .trace
        .iter()
        .filter_map(|(_, text)| text.strip_prefix("结果 "))
        .map(|text| serde_json::from_str(text.split_once(' ').unwrap().1).unwrap())
        .collect()
}

fn fixture(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::read_to_string(root.join(path)).unwrap()
}

// 基线由流程迁入本库之前的实现录下。网关自己的日志（首轮检查的步骤、停机日志和故障截图）不属于流程。
#[test]
fn every_case_matches_the_recorded_baseline() {
    for case in cases() {
        let name = case.name;
        let text = fixture(&format!("native_baseline/{name}.txt"));
        let expected: Vec<_> = text
            .lines()
            .filter(|row| {
                let text = row.split_once(' ').unwrap().1;
                !["日志 初始化", "日志 原生校准停止", "截图 failure"]
                    .iter()
                    .any(|own| text.starts_with(own))
            })
            .map(|row| row.replace(" FRLG_CALIBRATION ", " "))
            .collect();
        let (result, mut device) = run(case, |_| {});
        device.world.note(match result {
            Ok(()) => "正常结束".into(),
            Err(reason) => reason,
        });
        let actual: Vec<_> = device
            .world
            .trace
            .iter()
            .map(|(at, text)| format!("{at} {text}"))
            .collect();
        for (index, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
            assert_eq!(expected, actual, "{name} 第 {index} 条");
        }
        assert_eq!(expected.len(), actual.len(), "{name} 的记录条数");
    }
}

// SPEC-LOCK：停止可以落在任何一步。之后不再按键，已按下的键必须松开。
#[test]
fn stopping_at_any_moment_releases_everything_and_sends_no_more_keys() {
    let check = |name: &str, stop: u64, natural_end: u64| {
        let (result, device) = run(case(name), |device| device.world.stop_at = Some(stop));
        let rows = presses(&device.world);
        for (down, key, _) in &rows {
            assert!(*down < stop, "{name} 在 {stop} ms 停止后仍按下 {key}");
        }
        // SPEC-FRLG：写下闪光结论之后的停止只打断截图键，结果仍是遇闪。
        let rows = device.world.trace.iter();
        let shiny = rows.filter(|(_, text)| text.contains("检测到闪光")).count();
        if shiny > 0 {
            assert_eq!(result, Ok(()), "{name} 停在 {stop} ms");
            assert!(device.world.now <= stop + 10 || stop >= natural_end);
        } else if stop < natural_end {
            let reason = result.unwrap_err();
            assert!(reason.contains(STOPPED), "{name} 停在 {stop} ms：{reason}");
            // 停止后只剩收尾的写出和取帧，不能继续等待原来的步骤。
            assert!(device.world.now <= stop + 10, "{name} 停在 {stop} ms");
        }
    };
    let mut random = Random(20261227);
    for name in [
        "single",
        "single_tv",
        "verify",
        "shiny_sprite",
        "late_buffer",
        "no_buffer",
    ] {
        let (_, whole) = run(case(name), |_| {});
        let end = whole.world.now;
        for _ in 0..80 {
            check(name, 5000 + random.below(end - 5000), end);
        }
        // 每次按下和归中的前后 1 ms 是交接边界。
        for (down, _, up) in presses(&whole.world) {
            for stop in [down, down + 1, up, up + 1] {
                check(name, stop, end);
            }
        }
    }
}

// 停止也可能落在写日志、存图或反查期间，那时没有等待会先发现它。按键前必须再核对一次。
#[test]
fn a_stop_noticed_just_before_a_press_sends_nothing() {
    let job = device::job(&case("single"));
    let mut device = Virtual::new(World::new(case("single").setup, 5000), Mode::Single);
    device.world.stop_at = Some(5000);
    let result = Flow::new(&mut device, &job, learned()).tap(Key::A, 0);
    assert_eq!(result, Err(STOPPED.into()));
    assert!(device.world.trace.is_empty(), "{:?}", device.world.trace);
}

// SPEC-LOCK：归中失败时手柄状态未知，必须报告设备故障并立即结束，停止不能盖过它。
#[test]
fn a_failed_release_ends_the_run_with_its_own_reason() {
    for stop in [None, Some(5020)] {
        let (result, device) = run(case("single"), |device| {
            device.stuck = true;
            device.world.stop_at = stop;
        });
        assert!(result.unwrap_err().contains("归中失败"), "{stop:?}");
        let downs = device
            .world
            .trace
            .iter()
            .filter(|(_, text)| text.starts_with("按下"));
        assert_eq!(downs.count(), 1, "{stop:?}");
    }
    let job = device::job(&case("single"));
    let mut device = Virtual::new(World::new(case("single").setup, 5000), Mode::Single);
    device.stuck = true;
    device.world.stop_at = Some(5020);
    let error = Flow::new(&mut device, &job, learned())
        .tap(Key::A, 0)
        .unwrap_err();
    assert!(error.contains("归中失败"), "{error}");
}

// 光标可以停在任意一行：先认当前行，再逐行移到 POKéMON，每一行都确认到位才按下一键。
#[test]
fn menus_start_from_any_row() {
    for name in ["single", "single_tv"] {
        for before in 0..7 {
            for after in 0..7 {
                let mut case = case(name);
                case.setup.cursor = before;
                case.setup.summary_cursor = after;
                let (result, device) = run(case, |_| {});
                assert_eq!(result, Ok(()), "{name} {before} {after}");
                let rows = presses(&device.world);
                // 能力页之前最后一次开菜单到确认之间，只按移到第 2 行所需的方向键。
                let last = rows.iter().rposition(|(_, key, _)| *key == "X").unwrap();
                let moves: Vec<_> = rows[last + 1..]
                    .iter()
                    .map(|(_, key, _)| *key)
                    .take_while(|key| *key != "A")
                    .collect();
                let expected = match after {
                    0 => vec!["DOWN"],
                    row => vec!["UP"; usize::from(row) - 1],
                };
                assert_eq!(moves, expected, "{name} {after}");
                let unusual = device
                    .world
                    .trace
                    .iter()
                    .filter(|(_, text)| text.contains("不在通常的"))
                    .count();
                assert_eq!(unusual == 0, before == 0 && after == 1, "{before} {after}");
            }
        }
    }
}

// 触发键之前识图与固定等待并行：识图变慢时，触发前各键的间隔不变。
#[test]
fn recognition_time_never_moves_the_keys_before_the_trigger() {
    let approach = |read_ms| {
        let (result, device) = run(case("single"), |device| device.world.read_ms = read_ms);
        assert_eq!(result, Ok(()), "识图 {read_ms} ms");
        let result = &results(&device.world)[0];
        assert_eq!(result["f1Ms"], 3500, "识图 {read_ms} ms");
        assert_eq!(result["f2Ms"], 8313, "识图 {read_ms} ms");
        assert_eq!(
            result["actualF2Ms"],
            result["f2Ms"].as_i64().unwrap() + 1104
        );
        let rows = presses(&device.world);
        let trigger = trigger(&rows);
        rows[trigger - 5..trigger]
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .collect::<Vec<_>>()
    };
    let usual = approach(3);
    for read_ms in [0, 1, 10, 30, 60, 120] {
        assert_eq!(approach(read_ms), usual, "识图 {read_ms} ms");
    }
}

// 正式轮的触发键：抓捕链开头的 RIGHT 之前依次是进抓捕菜单的 A 和触发的 A。
fn trigger(rows: &[(u64, &str, u64)]) -> usize {
    rows.windows(2)
        .position(|pair| pair[0].1 == "RIGHT" && pair[1].1 == "UP")
        .unwrap()
        - 2
}

// 设备不耗时的情况下与 0.0.3 脚本逐键对照。只比较两边都是固定等待的部分：
// 触发前的走法、触发后到第一次确认，以及投球的固定按键。
// 其后脚本固定连按 22 次 B，本流程看到地图就停，按搬迁前的行为为准。
#[test]
fn approach_and_ball_match_the_script_reference() {
    for (name, tv) in [("single", "no_tv"), ("single_tv", "tv")] {
        matches_the_script(case(name), &device::job(&case(name)), tv);
    }
}

/// 跑完一轮并与该遭遇方式的一份对照数据比较，返回全部记录。场景须能正常结束。
fn matches_the_script(case: Case, job: &frlg_automation::flow::Job, tv: &str) -> World {
    let name = case.name;
    let file = match job.plan.route().target {
        Target::Wild {
            category: "Surfing",
            ..
        } => "wild_surf",
        _ => "wild_grass",
    };
    let reference = |round: &str| {
        let text = fixture(&format!("flow/{file}.fr.{round}.{tv}.json"));
        let value: Value = serde_json::from_str(&text).unwrap();
        let rows: Vec<_> = value["events"]
            .as_array()
            .unwrap()
            .chunks(2)
            .map(|pair| {
                let at = |index: usize| pair[index]["at_ms"].as_u64().unwrap();
                assert_eq!(pair[1]["pressed"], false);
                (at(0), pair[0]["key"].as_str().unwrap().to_owned(), at(1))
            })
            .collect();
        let wait = |field: &str| value["wait_ms"][field].as_u64().unwrap_or(0);
        (rows, wait("tv_ms"), wait("target_ms"))
    };
    let mut setup = case.setup.clone();
    let (result, device) = run_job(case, job, |device| {
        device.world.write_ms = 0;
        device.world.read_ms = 0;
        device.world.game = {
            // 脚本不看首屏。让首屏早于固定的 1000 ms 出现，两边等待才可比。
            setup.tv_ms = 300;
            game::Game::new(setup)
        };
    });
    assert_eq!(result, Ok(()), "{name}");
    let rows = presses(&device.world);
    let trigger = trigger(&rows);
    let (round0, tv0, _) = reference("round0");
    let (formal, tv_wait, target_wait) = reference("formal");
    let steps = round0.len();
    // 把两边各自的电视和目标等待扣掉，剩下的固定时刻必须相同。
    let fixed = |rows: &[(u64, &str, u64)], tv_wait: u64, target_wait: u64| {
        let start = rows[0].0;
        rows.iter()
            .enumerate()
            .map(|(index, &(down, key, up))| {
                let mut wait = start;
                if tv == "tv" && index >= 1 {
                    wait += tv_wait;
                }
                if index >= steps {
                    wait += target_wait;
                }
                (down - wait, key.to_owned(), up - wait)
            })
            .collect::<Vec<_>>()
    };
    let borrow = |rows: &[(u64, String, u64)]| -> Vec<(u64, &'static str, u64)> {
        rows.iter()
            .map(|(down, key, up)| (*down, &*key.clone().leak(), *up))
            .collect()
    };
    // 测量轮停在触发键之前，随后按 HOME 重开。
    let home = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.1 == "HOME")
        .map(|(index, _)| index)
        .find(|&index| index > 0 && rows[index - 1].1 == "DOWN")
        .unwrap();
    assert_eq!(
        fixed(&rows[home - steps..home], 0, 0),
        fixed(&borrow(&round0), tv0, 0),
        "{name} 测量轮"
    );
    let executed = &results(&device.world)[0]["executed"];
    let ticks = |field: &str| executed[field].as_u64().unwrap();
    assert_eq!(
        fixed(
            &rows[trigger - steps..trigger + 2],
            ticks("tv") * 100 / 6,
            ticks("f2") * 100 / 12
        ),
        fixed(&borrow(&formal)[..steps + 2], tv_wait, target_wait),
        "{name} 正式轮"
    );
    let ball = |rows: &[(u64, &str, u64)]| fixed(rows, 0, 0);
    assert_eq!(
        ball(&rows[trigger + 2..trigger + 9]),
        ball(&borrow(&formal)[steps + 2..steps + 9]),
        "{name} 投球"
    );
    device.world
}

// H27：写出耗时不能挤掉短按的有效脉宽。肩键松开对齐绝对时刻，不随写出耗时后移。
#[test]
fn slow_writes_keep_full_pulses_and_absolute_releases() {
    for write in [0, 1, 16, 49, 50, 80, 100, 160] {
        let mut case = case("shiny_sprite");
        // 写出慢会晚到选人确认之后，放宽命中窗口只为走完整条流程。
        case.setup.buffer_ms = 2000;
        let (result, device) = run(case, |device| device.world.write_ms = write);
        assert_eq!(result, Ok(()), "写出 {write} ms");
        let rows = presses(&device.world);
        let mut shoulders = 0;
        let mut index = 0;
        while index < rows.len() {
            let (down, key, up) = rows[index];
            let pulse = match key {
                "HOME" => 100,
                "CAPTURE" => 1500,
                "R" => {
                    // 肩键松开、封面键和开场 A 都对齐绝对时刻，写出耗时从保持段扣除。
                    shoulders += 1;
                    let origin = rows[index - 1].2 + write;
                    assert_eq!(up, origin + 29770, "写出 {write} ms");
                    let (cover, start) = (rows[index + 1], rows[index + 2]);
                    assert_eq!((cover.1, cover.2 - cover.0), ("X", 3000));
                    assert_eq!((start.1, start.2 - start.0), ("A", 1000));
                    assert_eq!(start.0 - cover.0, 3500, "写出 {write} ms");
                    index += 3;
                    continue;
                }
                _ => 50,
            };
            assert_eq!(up - down - write, pulse, "写出 {write} ms，{key}");
            index += 1;
        }
        assert_eq!(shoulders, 2);
        assert_eq!(rows.last().unwrap().1, "CAPTURE");
    }
}

// FR-76 / FR-82：合法但全窗无解的读数。连续模式最多三轮，期间沿用原时序，每轮都留下完整结果。
#[test]
fn empty_searches_keep_the_timing_and_record_each_attempt() {
    for mode in ["单轮", "复测一次", "连续校准"] {
        let mut case = case("no_match");
        case.mode = mode;
        let stats = case.setup.encounters[0].stats;
        // 测量轮看到版权页暗转，之后各轮没有看到，两组记录必须可以区分。
        let (result, device) = run(case, |device| {
            device.copyright = [true, false, false, false].into();
        });
        let error = result.unwrap_err();
        let values = results(&device.world);
        let rounds = if mode == "连续校准" { 3 } else { 1 };
        assert_eq!(values.len(), rounds, "{mode}");
        assert_eq!(error.contains("连续三轮反查无解"), rounds == 3, "{error}");
        for (index, value) in values.iter().enumerate() {
            assert_eq!(value["round"], index + 1);
            assert_eq!(value["candidates"], json!([]));
            assert_eq!(value["stats"], json!(stats));
            assert_eq!(value["searchWindows"].as_array().unwrap().len(), 5);
            assert_eq!(value["hitWindow"], Value::Null);
            assert_eq!(value["consecutiveMisses"], index + 1);
            assert_eq!(value["measurementShoulder"]["observed"], true);
            assert_eq!(value["shoulder"]["key"], "R");
            assert_eq!(value["shoulder"]["observed"], false);
            assert_eq!(value["shoulder"]["downMs"], 3700);
            assert_eq!(value["appliedRows"], 0);
            assert_eq!(value["appliedFrames"], 0);
            assert_eq!(value["executed"], values[0]["executed"]);
            if index + 1 < rounds {
                assert_eq!(value["estimate"], value["executed"]);
                assert_eq!(value["estimateError"], Value::Null);
            } else {
                assert_eq!(value["estimateError"], error);
            }
        }
        // 最后一次反查之后不再按键。
        let last = |prefix: &str| {
            let trace = &device.world.trace;
            trace
                .iter()
                .rposition(|(_, text)| text.starts_with(prefix))
                .unwrap()
        };
        assert!(last("按下") < last("日志 原生反查"), "{mode}");
    }
}

// AUT.3：只有连续新帧跨过 100 ms 才算确认，返回该段首帧的采集时刻。
// 画面按随机时间表切换，结论与逐帧推算的结果一致。
#[test]
fn observation_follows_any_screen_schedule() {
    let job = device::job(&case("single"));
    let mut random = Random(7);
    let mut confirmed = 0;
    for round in 0..400 {
        let mut device = Virtual::new(World::new(case("single").setup, 5000), Mode::Single);
        device.world.game.show(5000, Scene::Black);
        let mut at = 5000;
        for _ in 0..12 {
            at += 10 + random.below(90);
            let scene = [Scene::Map, Scene::Black][random.below(2) as usize];
            device.world.game.show(at, scene);
        }
        let seen = Flow::new(&mut device, &job, learned())
            .observe("", 1000, |port| {
                Ok(learned().is_map(&port.luma()?).then_some(()))
            })
            .unwrap();
        // 采集每 17 ms 一帧，6 ms 后可读，再花 3 ms 识别。
        let mut since = None;
        let mut expected = None;
        for captured in (0..6000).step_by(17).filter(|at| *at > 5000) {
            if captured + 6 + 3 >= 6000 {
                break;
            }
            if device.world.game.scene(captured) != Scene::Map {
                since = None;
            } else if captured - *since.get_or_insert(captured) >= 100 {
                expected = since;
                break;
            }
        }
        assert_eq!(seen.map(|(_, first)| first), expected, "第 {round} 组");
        confirmed += u32::from(seen.is_some());
    }
    assert!(
        (50..350).contains(&confirmed),
        "两种结论都要覆盖：{confirmed}"
    );
}

// AUT.3：识别在期限之后才完成的结果必须丢弃，不能用它授权下一次按键。
#[test]
fn a_result_finished_after_the_deadline_is_dropped() {
    let job = device::job(&case("single"));
    let mut outcomes = [0, 0];
    for judge_ms in [0, 20, 60] {
        for budget in (10..500).step_by(7) {
            let mut device = Virtual::new(World::new(case("single").setup, 5000), Mode::Single);
            device.judge_ms = judge_ms;
            let seen = Flow::new(&mut device, &job, learned())
                .observe("", budget, |port| {
                    Ok(learned().is_map(&port.luma()?).then_some(()))
                })
                .unwrap();
            if seen.is_some() {
                assert!(device.world.now < 5000 + budget, "{judge_ms} {budget}");
            }
            outcomes[usize::from(seen.is_some())] += 1;
        }
    }
    assert!(outcomes.iter().all(|&count| count > 20), "{outcomes:?}");
}

// AUT.3：反查和写盘期间画面可能切换。重开前认不出本次捕获的能力页就停下，不能按 HOME。
#[test]
fn restarting_needs_the_same_stats_page() {
    for name in ["verify", "continuous"] {
        let (result, device) = run(case(name), |device| device.after_store = Some(Scene::Map));
        let error = result.unwrap_err();
        assert!(error.contains("重开前未能重新确认"), "{name}：{error}");
        assert_eq!(results(&device.world).len(), 1);
        let rows = presses(&device.world);
        assert_eq!(rows.last().unwrap().1, "RIGHT", "{name}");
    }
}

// SPEC-FRLG：读到能力值还不够，六项必须与本轮捕获完全相同才允许发 HOME。
#[test]
fn restarting_rejects_different_stats() {
    for name in ["verify", "continuous"] {
        for index in 0..6 {
            let mut stats = case(name).setup.encounters[0].stats;
            stats[index] += 1;
            let (result, device) = run(case(name), |device| device.stats_after_store = Some(stats));
            let error = result.unwrap_err();
            assert!(error.contains("重开前未能重新确认"), "{name}：{error}");
            let rows = presses(&device.world);
            assert_eq!(rows.last().unwrap().1, "RIGHT", "{name} {index}");
        }
    }
}

// SPEC-LOCK：反查可能算很久，途中的停止要立即生效，不能等算完。
#[test]
fn a_stop_during_the_search_ends_it() {
    for checks in 0..4 {
        let (result, device) = run(case("no_match"), |device| {
            device.stop_in_search = Some(checks);
        });
        assert_eq!(result, Err(STOPPED.into()), "第 {checks} 次核对");
        let trace = &device.world.trace;
        assert!(!trace.iter().any(|(_, text)| text.contains("原生反查")));
        assert!(results(&device.world).is_empty());
        presses(&device.world);
    }
}

// 投球前重新取帧复核。菜单已经消失或看不到队首 HP 时停下，不能把投球的按键发到别的画面。
#[test]
fn throwing_needs_the_menu_and_hp_on_a_fresh_frame() {
    for scene in [Scene::Black, Scene::ReadyWithoutHp, Scene::HpWithoutMenu] {
        let (result, device) = run(case("single"), |device| device.on_recheck = Some(scene));
        let error = result.unwrap_err();
        assert!(
            error.contains("请确认抓捕菜单和队首 HP"),
            "{scene:?}：{error}"
        );
        let rows = presses(&device.world);
        assert!(rows.iter().all(|(_, key, _)| *key != "RIGHT"), "{scene:?}");
    }
}

// SPEC-FRLG：未捕获、逃跑或一方倒下都立即停机并保留现场，不等到超时。
#[test]
fn every_failed_battle_sign_stops_at_once() {
    let signs = [
        ("fainted", "某一方死了", "野生逃跑", "战斗已结束"),
        ("broke_free", "晃2下", "晃0下", "未捕获"),
        ("broke_free", "晃2下", "晃1下", "未捕获"),
        ("broke_free", "晃2下", "晃3下", "未捕获"),
        ("broke_free", "晃2下", "野生逃跑", "未捕获"),
        ("broke_free", "晃2下", "某一方死了", "未捕获"),
    ];
    for (name, from, to, reason) in signs {
        let (_, usual) = run(case(name), |_| {});
        let (result, device) = run(case(name), |device| device.relabel = Some((from, to)));
        let error = result.unwrap_err();
        assert!(error.contains(reason), "{to}：{error}");
        assert_eq!(device.world.now, usual.world.now, "{to}");
        assert_eq!(presses(&device.world), presses(&usual.world), "{to}");
    }
}

// 退出标志不是预期的那一种时不能当作普通退出重试，停在系统界面等玩家处理。
#[test]
fn a_wrong_exit_page_is_never_retried() {
    let (result, device) = run(case("single"), |device| {
        device.wrong_exit = true;
    });
    let error = result.unwrap_err();
    assert!(error.contains("没有确认 HOME_BUFFER"), "{error}");
    let rows = presses(&device.world);
    let homes = rows.iter().filter(|(_, key, _)| *key == "HOME").count();
    assert_eq!((homes, rows.last().unwrap().1), (2, "HOME"));
}

// 抓获后连按 B 有上限。始终回不到地图就停机，不能当作已经回到地图。
#[test]
fn a_dialogue_that_never_closes_stops_the_run() {
    let (_, usual) = run(case("single"), |_| {});
    let rows = presses(&usual.world);
    let ball = trigger(&rows) + 9;
    assert_eq!((rows[ball - 1].1, rows[ball].1), ("A", "B"));
    let mut stuck = case("single");
    stuck.setup.swallowed = (ball..ball + 100).collect();
    let (result, device) = run(stuck, |_| {});
    assert_eq!(result, Err("捕获后未确认静止地图".into()));
    let rows = presses(&device.world);
    assert_eq!(rows.len(), ball + 22);
    assert!(rows[ball..].iter().all(|(_, key, _)| *key == "B"));
}

// R.5：只有路线表里的地点能拿到方案。没有方案就没有流程，也就不会按键。
#[test]
fn only_routes_in_the_table_get_a_plan() {
    let locations = |game: &str, category: &str| -> Vec<String> {
        frlg_rng::data::encounter_keys(game)
            .into_iter()
            .filter(|(_, kind)| kind == category)
            .map(|(location, _)| location)
            .collect()
    };
    let mut accepted = 0;
    for game in frlg_rng::planner::SUPPORTED_GAMES {
        for method in ["All Wild Methods", "Wild 1", "Static 1"] {
            for category in [
                "Grass", "OldRod", "GoodRod", "SuperRod", "Surfing", "Starter",
            ] {
                let mut names = locations(game, category);
                assert_eq!(names.is_empty(), category == "Starter", "{game} {category}");
                names.push("Cerulean Cave 1F".into());
                names.push("Safari Zone Center".into());
                for location in names {
                    let mut plan = summary(&case("single_tv"));
                    plan.game = game.to_string();
                    if game.starts_with("lg") {
                        plan.seed = "997D".into();
                    }
                    plan.method = method.into();
                    plan.category = category.into();
                    plan.location = location;
                    let grass = category == "Grass";
                    let listed = ["fr_nx2", "lg_nx2", "fr_nx", "lg_nx"].contains(&game)
                        && method != "Static 1"
                        && category != "Starter";
                    // #104：普通草丛、冲浪和三种钓竿的全部地点都能运行，四个版本相同。
                    // 狩猎地带没有冲浪，北区和西区的草丛要上水，另写原因。
                    let safari = plan.location.starts_with("Safari Zone");
                    let surfs = grass
                        && ["Safari Zone North", "Safari Zone West"]
                            .contains(&plan.location.as_str());
                    let expected = listed
                        && !(safari && category == "Surfing")
                        && !surfs
                        // 未知图腾石室只有草丛，遗迹外的水面照常能冲浪和钓鱼。
                        && !(grass && plan.location.contains("Tanoby Ruins"));
                    let mut options = RunOptions::default();
                    for gift in [false, true] {
                        options.mystery_gift_enabled = gift;
                        let found = Route::find(&plan, &options);
                        assert_eq!(found.is_ok(), expected && !gift, "{plan:?} {gift}");
                        if let Err(reason) = found {
                            // 前端按这段开头换成自己的用语。
                            let start = if expected {
                                grass::GIFT_SAVE
                            } else if listed && surfs {
                                safari::UNSAFE_SURF
                            } else {
                                "原生校准的路线表里没有这个目标"
                            };
                            assert!(reason.starts_with(start), "{plan:?} {reason}");
                            assert_eq!(Plan::new(&plan, &options).err(), Some(reason));
                        }
                    }
                    accepted += u32::from(expected);
                }
            }
        }
    }
    // 四个版本，两种野生方法。每类另含重复列出的华蓝洞窟 1F，除冲浪外还有重复的狩猎地带中央区。
    assert_eq!(accepted, 4 * 2 * (76 + 3 + 46 + 3 * (46 + 5)));
}

fn location_of(route: &Route) -> &'static str {
    route.target.place().1.unwrap_or_default()
}

// 路线表自检：目标不重复，遭遇表存在，登记电视的路线要提醒玩家放好电视。
#[test]
fn the_route_table_is_consistent() {
    // 其他用例和网关以首行作为实测过的基准路线，新增的批次和版本都接在后面。
    assert_eq!(ROUTES[0].game, "fr_nx2");
    assert_eq!(
        ROUTES[0].target.place(),
        ("Grass", Some("Cerulean Cave 1F"))
    );
    assert_eq!(ROUTES[0].blocked, None);
    assert!(!ROUTES[0].unverified);
    for (index, route) in ROUTES.iter().enumerate() {
        let key = |route: &Route| match route.target {
            Target::Wild {
                location, category, ..
            } => (route.game, category, location, 0),
            Target::Static {
                category, species, ..
            } => (route.game, category, "", species),
        };
        if let Target::Wild {
            location, category, ..
        } = route.target
        {
            assert!(frlg_rng::data::encounter(location, category, route.game).is_some());
            // 附录 A.5、A.6：草丛和冲浪的补偿为负，三种钓竿为正。
            assert_eq!(route.offset < 0, !category.ends_with("Rod"));
            assert_ne!(route.offset, 0);
        }
        for other in &ROUTES[index + 1..] {
            assert_ne!(key(route), key(other));
        }
        // 登记在 Y 的电视和留给钓竿的 Y 只能二选一，准备项要与走法一致。
        let safari = location_of(route).starts_with("Safari Zone");
        let (on_y, bag) = match route.tv {
            Tv::Registered { offset } => {
                assert!(offset < 0);
                (true, false)
            }
            Tv::Bag { offset } => {
                assert!(offset < 0);
                (false, true)
            }
            // #42：只有御三家不看电视，那时也还没有糖。
            Tv::Never => {
                assert_eq!(route.target.place().0, "Starter");
                (false, false)
            }
            Tv::Baseline { baseline } => {
                assert!(baseline < 0 && safari);
                (false, true)
            }
        };
        assert_eq!(route.needs.contains(&Need::TeachyTvOnY), on_y);
        assert_eq!(route.needs.contains(&Need::TeachyTvInBag), bag);
        let rod = |need: &Need| matches!(need, Need::RodOnY(_));
        // 狩猎地带草丛的 Y 空着，电视照样从背包打开，见附录 A.1。
        assert_eq!(
            route.needs.iter().any(rod),
            bag && route.target.place().0 != "Grass"
        );
        assert_eq!(route.needs.contains(&Need::RareCandyFirst), on_y || bag);
        for need in route.needs {
            assert!(!need.describe().is_empty());
        }
    }
}

// R.3 / R.5：每一行要么写明不能运行的原因，要么能拿到方案。原因只取自 `blocked`，不改写也不另行推断。
#[test]
fn every_row_is_either_blocked_with_a_reason_or_gets_a_plan() {
    for route in ROUTES {
        let (category, location) = route.target.place();
        for species in route.target.species(route.game) {
            let mut plan = summary(&case("single"));
            plan.game = route.game.into();
            if location.is_none() {
                plan.method = "Static 1".into();
            }
            plan.category = category.into();
            plan.location = location.unwrap_or_default().into();
            plan.species_id = species;
            if route.game.starts_with("lg") {
                plan.seed = "12BB".into();
            }
            let refused = Plan::new(&plan, &RunOptions::default()).err();
            assert_eq!(refused.as_deref(), route.blocked, "{location:?} {species}");
        }
        if let Some(reason) = route.blocked {
            assert!(!reason.trim().is_empty(), "{location:?}");
        }
    }
}

/// 有实机记录、不用标未验证的路线，独立抄写自 `docs/HARDWARE_VALIDATION.md`：只有英文火红 Switch 2 的华蓝洞窟 1F 草丛。
fn is_verified(route: &Route) -> bool {
    route.game == "fr_nx2" && route.target.place() == ("Grass", Some("Cerulean Cave 1F"))
}

// #104 验收：每一行的分类。能运行的不是已验证的就带未验证标记；不能运行的只有两种：
// 认不出普通和闪光的两个目标，原因写明缺哪张图、在哪个画面截；
// 狩猎地带北区和西区的草丛，上水时可能在判闪之前误投一球，原因写明先量什么。
#[test]
fn every_row_is_verified_unverified_or_lacks_a_named_picture() {
    let mut counts = std::collections::BTreeMap::new();
    for route in ROUTES {
        let context = format!("{} {:?}", route.game, route.target.place());
        assert_eq!(route.unverified, !is_verified(route), "{context}");
        let surfs = [
            ("Grass", Some("Safari Zone North")),
            ("Grass", Some("Safari Zone West")),
        ]
        .contains(&route.target.place());
        assert_eq!(
            route.blocked == Some(safari::UNSAFE_SURF),
            surfs,
            "{context}"
        );
        let species = route.target.species(route.game);
        let missing = match species[..] {
            [250] => Some("字符 '-' 的内置识图标签和精灵图"),
            [386] if route.game.starts_with("lg") => Some("防御形态的普通和闪光精灵图"),
            _ => None,
        };
        assert_eq!(
            route.blocked.is_some(),
            missing.is_some() || surfs,
            "{context}"
        );
        if let Some((reason, picture)) = route.blocked.zip(missing) {
            assert!(reason.contains(picture), "{reason}");
            assert!(reason.contains("战斗画面截取"), "{reason}");
        }
        // 提醒只写在未验证的路线上，已验证路线的日志不变。
        assert_eq!(route.notices().is_empty(), !route.unverified, "{context}");
        if route.unverified {
            assert!(route.notices()[0].contains("未经实机验证"), "{context}");
        }
        let row = counts.entry(route.game).or_insert([0; 3]);
        row[match (route.blocked, route.unverified) {
            (Some(_), _) => 2,
            (None, true) => 1,
            (None, false) => 0,
        }] += 1;
    }
    let expected = [
        ("fr_nx", [0, 298, 3]),
        ("fr_nx2", [1, 297, 3]),
        ("lg_nx", [0, 297, 4]),
        ("lg_nx2", [0, 297, 4]),
    ];
    assert_eq!(counts.into_iter().collect::<Vec<_>>(), expected);
}

fn unstable() -> LearnOutcome {
    LearnOutcome::Fallback(FallbackReason::Unstable {
        longest_stable_ms: 200,
        frames_observed: 800,
    })
}

// Issue #32：退出电视和抓捕结束后，只有与参照相符的画面才算回到地图。
#[test]
fn nothing_but_the_map_confirms_a_return() {
    let mut scenes = vec![
        Scene::Dialog,
        Scene::RedFlash,
        Scene::Black,
        Scene::Party,
        Scene::Caught,
        Scene::Title,
        Scene::Battle {
            species: 47,
            shiny: false,
        },
    ];
    scenes.extend((0..7).map(Scene::Menu));
    scenes.extend((0..=90).step_by(5).map(Scene::Fade));
    for scene in scenes {
        let mut tv = case("single_tv");
        tv.setup.after_tv = scene;
        let (result, device) = run(tv, |_| {});
        assert_eq!(
            result,
            Err("TEACHY TV 退出后未确认地图".into()),
            "{scene:?}"
        );
        assert_eq!(presses(&device.world).last().unwrap().1, "B", "{scene:?}");

        // 抓完后连按的 B 会正常关掉菜单、回到地图，这种画面只在上面的单次退出里核对。
        if matches!(scene, Scene::Menu(_)) {
            continue;
        }
        let mut caught = case("single");
        caught.setup.after_catch = scene;
        let (result, device) = run(caught, |_| {});
        assert_eq!(result, Err("捕获后未确认静止地图".into()), "{scene:?}");
        assert_eq!(presses(&device.world).last().unwrap().1, "B", "{scene:?}");
    }
}

// Issue #32：换地点只换参照，按键和时刻逐条不变。拿别处的参照则认不出，不能继续。
#[test]
fn any_place_works_with_its_own_reference() {
    for name in ["single", "single_tv", "continuous_tv"] {
        let (_, usual) = run(case(name), |_| {});
        for place in 1..12 {
            let at_place = || {
                let mut case = case(name);
                (case.setup.place, case.setup.spot) = (place, place);
                case
            };
            let (result, device) = run(at_place(), |device| device.map = learned_at(place));
            assert_eq!(result, Ok(()), "{name} {place}");
            assert_eq!(device.world.trace, usual.world.trace, "{name} {place}");
            let (result, _) = run(at_place(), |_| {});
            assert!(result.is_err(), "{name} {place}");
        }
    }
}

// Issue #32：学不到参照时退回固定等待。触发键及之前每一键的时刻与有参照时完全相同，
// 抓获后固定连按 22 次 B，再由 X 打开的菜单确认已回到地图。
#[test]
fn without_a_reference_the_trigger_time_is_unchanged() {
    for name in ["single", "single_tv", "tv_menu", "single_l"] {
        for afloat in [false, true] {
            // single_l 的读数本来就反查无解，结论也要与有参照时相同。
            let (expected, usual) = run(case(name), |_| {});
            let mut case = case(name);
            case.setup.afloat = afloat;
            let (result, device) = run(case, |device| device.map = unstable());
            assert_eq!(result, expected, "{name} {afloat}");
            let (usual_rows, rows) = (presses(&usual.world), presses(&device.world));
            let ball = trigger(&rows) + 9;
            assert_eq!(rows[..ball], usual_rows[..ball], "{name} {afloat}");
            let closing = &rows[ball..ball + 23];
            assert!(closing[..22].iter().all(|(_, key, _)| *key == "B"));
            assert_eq!(closing[22].1, "X");
            for pair in closing.windows(2) {
                assert_eq!(pair[1].0 - pair[0].2, 501, "{name} {afloat}");
            }
            for field in ["f1Ms", "f2Ms", "actualF2Ms", "executed", "stats"] {
                assert_eq!(
                    results(&device.world)[0][field],
                    results(&usual.world)[0][field]
                );
            }
        }
    }
}

// Issue #32：没有参照时菜单就是唯一的确认。看不到菜单必须停机，不能接着按 A。
#[test]
fn without_a_reference_a_missing_menu_stops_the_run() {
    for (name, tv) in [("single", false), ("single_tv", true)] {
        for scene in [Scene::Black, Scene::Dialog, Scene::Title] {
            let mut case = case(name);
            if tv {
                case.setup.after_tv = scene;
            } else {
                case.setup.after_catch = scene;
            }
            let (result, device) = run(case, |device| device.map = unstable());
            let error = result.unwrap_err();
            // 对话框和标题画面不会打开菜单，标题会响应 X 而离开。
            assert!(error.contains("菜单光标未到"), "{name} {scene:?}：{error}");
            assert_eq!(presses(&device.world).last().unwrap().1, "X");
        }
    }
}

// 走一段路再触发的路线。读档站位与触发点是两处地图。
fn walk_then_scent(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.tap(Key::Right, 700)?;
    flow.learn_spot()?;
    (ROUTES[0].approach)(flow)
}

fn walking_job(name: &str) -> frlg_automation::flow::Job {
    let route = Box::leak(Box::new(Route {
        approach: walk_then_scent,
        ..ROUTES[0]
    }));
    let case = case(name);
    let mut job = device::job(&case);
    job.plan = Plan::for_route(route, &summary(&case)).unwrap();
    job
}

// Issue #32：走到触发点后重新学一张。看电视退出时仍在读档站位，抓完返回时在触发点。
// 学习只在第 0 轮进行，用时不计入固定耗时，两轮的固定段因此一致。
#[test]
fn walking_routes_learn_the_trigger_spot_once() {
    for name in ["single", "single_tv", "continuous_tv"] {
        let mut case = case(name);
        case.setup.spot = 7;
        let (result, device) = run_job(case, &walking_job(name), |_| {});
        assert_eq!(result, Ok(()), "{name}");
        let trace = &device.world.trace;
        let notes = trace
            .iter()
            .filter(|(_, text)| text.contains("触发点：已学到"));
        assert_eq!(notes.count(), 1, "{name}");
        for result in results(&device.world) {
            let menu = if result["executed"]["menu"] == true {
                1104
            } else {
                0
            };
            let extra = result["actualF2Ms"].as_i64().unwrap() - result["f2Ms"].as_i64().unwrap();
            assert_eq!(extra, menu, "{name}");
        }
        // 第 0 轮走路后多出 X、B 两键，正式轮没有。
        let rows = presses(&device.world);
        let walks: Vec<_> = rows
            .windows(3)
            .filter(|keys| keys[0].1 == "RIGHT" && keys[1].1 == "X")
            .map(|keys| keys[2].1)
            .collect();
        assert_eq!(walks[0], "B", "{name}");
        assert!(
            walks[1..].iter().all(|key| *key == "DOWN"),
            "{name} {walks:?}"
        );
    }
}

// Issue #32：触发点学不到就对触发点退回固定等待，不能拿读档站位的参照充数。
#[test]
fn a_spot_that_cannot_be_learned_uses_the_fixed_wait() {
    for swallowed in [false, true] {
        let mut case = case("single");
        case.setup.spot = 7;
        case.setup.afloat = !swallowed;
        let (_, usual) = run_job(case, &walking_job("single"), |_| {});
        let mut case = self::case("single");
        case.setup.spot = 7;
        case.setup.afloat = !swallowed;
        if swallowed {
            // 吞掉学习时的 X，之后的 X 照常打开菜单。
            let rows = presses(&usual.world);
            let walk = rows.iter().position(|(_, key, _)| *key == "RIGHT").unwrap();
            case.setup.swallowed = vec![walk + 1];
        }
        let (result, device) = run_job(case, &walking_job("single"), |device| {
            if !swallowed {
                device.map = unstable();
            }
        });
        assert_eq!(result, Ok(()), "{swallowed}");
        let trace = &device.world.trace;
        let reason = if swallowed {
            "没有看到菜单"
        } else {
            "只稳定"
        };
        assert!(
            trace
                .iter()
                .any(|(_, text)| text.contains("触发点：没有学到") && text.contains(reason)),
            "{swallowed}"
        );
        let rows = presses(&device.world);
        let ball = trigger(&rows) + 9;
        assert!(rows[ball..ball + 22].iter().all(|(_, key, _)| *key == "B"));
        let result = &results(&device.world)[0];
        assert_eq!(
            result["f2Ms"].as_i64().unwrap() + 1104,
            result["actualF2Ms"].as_i64().unwrap()
        );
    }
}

// SPEC-LOCK：学习触发点期间的任意时刻停止，之后不再按键并已归中。
#[test]
fn stopping_while_learning_the_spot_releases_everything() {
    let start = |stop| {
        let mut case = case("single");
        case.setup.spot = 7;
        run_job(case, &walking_job("single"), |device| {
            device.world.stop_at = stop
        })
    };
    let (_, whole) = start(None);
    let rows = presses(&whole.world);
    let walk = rows.iter().position(|(_, key, _)| *key == "RIGHT").unwrap();
    for stop in (rows[walk].0..rows[walk + 3].2).step_by(13) {
        let (result, device) = start(Some(stop));
        assert_eq!(result, Err(STOPPED.into()), "{stop}");
        assert!(presses(&device.world).iter().all(|(down, ..)| *down < stop));
        assert!(device.world.now <= stop + 10, "{stop}");
    }
}

// Issue #32：走进新区域时可能先黑屏，亮起后还会弹出地名牌并吞掉 X，两者都要等过去才学。
// 学完关掉菜单后留足 500 ms，下一次开菜单才不会被吞。
#[test]
fn learning_the_spot_waits_out_black_screens_and_nameplates() {
    for walk_ms in [400, 2500, 5000] {
        for plate in [false, true] {
            let mut case = case("single");
            (case.setup.spot, case.setup.walk_ms, case.setup.plate) = (7, walk_ms, plate);
            // 只看第 0 轮：正式轮没有学习，走路的固定等待由路线自己留够。
            let mut device = Virtual::new(World::new(case.setup, 5000), Mode::Single);
            let job = walking_job("single");
            let mut flow = Flow::new(&mut device, &job, learned());
            flow.tap(Key::Right, 0).unwrap();
            flow.learn_spot().unwrap();
            let ended = device.world.now;
            let trace = &device.world.trace;
            assert!(
                trace
                    .iter()
                    .any(|(_, text)| text.contains("触发点：已学到")),
                "{walk_ms} {plate}：{trace:?}"
            );
            let rows = presses(&device.world);
            let keys: Vec<_> = rows.iter().map(|(_, key, _)| *key).collect();
            assert_eq!(keys, ["RIGHT", "X", "B"], "{walk_ms} {plate}");
            assert!(rows[1].0 >= rows[0].0 + walk_ms + if plate { 2700 } else { 1000 });
            assert!(ended >= rows[2].2 + 500);
        }
    }
}
