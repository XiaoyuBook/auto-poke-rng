//! Issue #46：Switch 1 的路线、启动时刻和识图标签。没有 Switch 1 实机，这里只做离线核对。
//!
//! 走法和反查：野生地点由各批用例连同 Switch 2 一起跑，定点在这里与 Switch 2 的同一行对跑。
use super::{
    Random, case, gift, grass, presses, results, roaming, starter, stationary, togepi, unstable,
};
use crate::device::{self, Virtual, run_job, summary};
use crate::game::{Case, Ending, World};
use frlg_automation::{
    builtin_images::find_label,
    console::{Console, shoulder},
    flow::{Job, Mode, ROUTES, Route, Target, labels},
    grass::Plan,
    initialization::vision,
    project::{PlanSummary, RunOptions},
    scan::seed_rows,
};
use std::collections::BTreeMap;

/// 路线表的两半：Switch 2 在前，Switch 1 按同样次序在后。
fn halves() -> (&'static [Route], &'static [Route]) {
    ROUTES.split_at(ROUTES.len() / 2)
}

fn switch_1(game: &str) -> &'static str {
    match game {
        "fr_nx2" => "fr_nx",
        "lg_nx2" => "lg_nx",
        other => panic!("不是 Switch 2 的版本：{other}"),
    }
}

fn target(route: &Route) -> (&'static str, &'static str, u16, u8, u8) {
    match route.target {
        Target::Wild {
            location,
            category,
            method,
            ..
        } => (category, location, 0, 0, method),
        Target::Static {
            category,
            species,
            level,
        } => (category, "", species, level, 0),
    }
}

// 每一批都有 Switch 1 的行，除主机和未验证标记外与 Switch 2 的同一行完全相同，次序也相同。
#[test]
fn every_switch_2_row_has_a_switch_1_twin() {
    let (second, first) = halves();
    let mut batches = BTreeMap::new();
    for (old, new) in second.iter().zip(first) {
        let key = target(old);
        assert_eq!(new.game, switch_1(old.game), "{key:?}");
        assert_eq!(target(new), key);
        assert_eq!(new.approach as usize, old.approach as usize, "{key:?}");
        assert_eq!(new.trigger, old.trigger, "{key:?}");
        assert_eq!(new.kind, old.kind, "{key:?}");
        assert_eq!(new.tv, old.tv, "{key:?}");
        assert_eq!(new.offset, old.offset, "{key:?}");
        assert_eq!(new.party, old.party, "{key:?}");
        assert_eq!(new.needs, old.needs, "{key:?}");
        assert_eq!(new.blocked, old.blocked, "{key:?}");
        assert_eq!(new.battle_species(), old.battle_species(), "{key:?}");
        *batches.entry((new.game, key.0)).or_insert(0) += 1;
    }
    for game in ["fr_nx", "lg_nx"] {
        for (category, count) in [
            // 含狩猎地带四个区。
            ("Grass", 79),
            ("Surfing", 45),
            ("OldRod", 49),
            ("GoodRod", 49),
            ("SuperRod", 49),
            ("Stationary", 3),
            ("Legend", 4),
            ("Event", 3),
            ("Fossil", 3),
            // 含波克比。
            ("Gift", 6),
            ("Roaming", 3),
            ("GameCorner", 5),
            ("Starter", 3),
        ] {
            assert_eq!(batches[&(game, category)], count, "{game} {category}");
        }
    }
    assert_eq!(batches.values().sum::<i32>(), 2 * 301);
}

// #104：系统画面的样本补齐之前，Switch 1 每一行都标为未经实机验证，关闭确认和选择用户按固定等待走。
// Switch 2 的样本不能拿来代替，补齐时要连同识别用例一起改。
#[test]
fn every_switch_1_row_is_unverified_without_its_system_pages() {
    assert_ne!(vision::missing_samples(Console::Switch).count(), 0);
    let (second, first) = halves();
    for (old, new) in second.iter().zip(first) {
        assert!(new.unverified, "{:?}", target(new));
        assert!(!new.look().knows_dialogs() && old.look().knows_dialogs());
        assert_eq!(new.look().leaf_green, old.look().leaf_green);
    }
}

// R.5 / #46 验收：逐个列出 Switch 1 要用的标签。素材包里的都在，缺的是系统画面的缩略图样本。
// 清单独立抄写，漏加、改名或误用 Switch 2 的标签都会在这里暴露。
#[test]
fn switch_1_labels_are_listed_one_by_one() {
    let (second, first) = halves();
    let set = |routes: &'static [Route], console| -> Vec<&str> {
        let mut all: Vec<_> = routes
            .iter()
            .flat_map(labels)
            .chain(vision::labels(console))
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let mut expected = vec![
        "主页",
        "正确退出",
        "HOME_BUFFER正确退出",
        "错误退出",
        "正在关闭",
        "正在关闭_暗",
        "快捷第一位",
        "快捷第二位",
        "快捷第三位",
        "TEXT_SPEED_FAST",
        "TEXT_SPEED_MID",
        "TEXT_SPEED_SLOW",
        "BATTLE_SCENE_OFF",
        "BATTLE_SCENE_ON",
        "SOUND_MONO",
        "SOUND_STEREO",
        "BUTTON_MODE_HELP",
        "BUTTON_MODE_LA",
        "BUTTON_MODE_LR",
        "抓捕就绪",
        "时差检测",
        "我方HP",
        "某一方死了",
        "野生逃跑",
        "抓获成功",
        "晃0下",
        "晃1下",
        "晃2下",
        "晃3下",
        "出闪",
        "神奇糖果",
        "学习招式",
        "想要学习招式",
        "正在进化",
        "引梦游戏厅",
        "钓鱼咬钩",
        "钓鱼没咬钩",
        // 狩猎地带、游走三兽和波克比另列的。
        "野生出现",
        "2号道路",
        "换区",
        "森林",
        "喷雾用完",
        "冲浪",
    ];
    expected.sort_unstable();
    let (needed, other) = (set(first, Console::Switch), set(second, Console::Switch2));
    assert_eq!(needed, expected);
    let absent: Vec<_> = needed
        .iter()
        .filter(|name| find_label(name).is_none())
        .collect();
    // 喷雾用完的提示两种主机都没有图，见游走三兽的用例。
    assert_eq!(absent, [&"喷雾用完"]);
    // 只有四张系统标签因主机而异，图片不是同一张，不能互相顶替。
    let own: Vec<_> = needed.iter().filter(|name| !other.contains(name)).collect();
    assert_eq!(own.len(), 4);
    for name in own {
        let twin = find_label(&format!("{name}_NS2")).unwrap();
        assert!(other.contains(&twin.name), "{name}");
        assert_ne!(
            find_label(name).unwrap().image_sha256,
            twin.image_sha256,
            "{name}"
        );
    }
    // 缺少的样本：HOME 游戏名、Online 图标、游玩中与未运行的按键提示、关闭确认的文字与按钮、选择用户。
    let missing: Vec<_> = vision::missing_samples(Console::Switch).collect();
    assert_eq!(
        missing,
        ["home", "online", "play", "ready", "dialog", "focus", "user"]
    );
    assert_eq!(vision::missing_samples(Console::Switch2).count(), 0);
}

/// 华蓝洞窟 1F 草丛在该版本和主机上的方案，不经放行检查。
fn grass_plan(game: &'static str, mode: u8, seed: u16) -> Result<Plan, String> {
    let plan = PlanSummary {
        game: game.into(),
        seed: format!("{seed:04X}"),
        seed_mode: mode,
        ..summary(&case("single"))
    };
    let route = ROUTES.iter().find(|route| {
        route.game == game && target(route).0 == "Grass" && target(route).1 == "Cerulean Cave 1F"
    });
    Plan::for_route(route.unwrap(), &plan)
}

/// 各启动模式的肩键和封面键，按 `$Seed模式` 0～9 排列。
const MODES: [(Option<&str>, &str); 10] = [
    (None, "A"),
    (None, "A"),
    (None, "X"),
    (None, "X"),
    (Some("R"), "A"),
    (Some("L"), "A"),
    (Some("R"), "A"),
    (Some("L"), "A"),
    (Some("R"), "X"),
    (Some("L"), "X"),
];

// #46 验收：启动段的按键和时刻与各主机的参数一致。期望值直接写数字，不取自产品代码。
// 肩键：Switch 1 都在 4700 按下、30520 松开；Switch 2 的 R 在 3700、L 在 4700 按下，29770 松开。
// 封面键在启动表时刻加 33 ms，Switch 1 的表比 Switch 2 晚 750 ms。
#[test]
fn the_startup_follows_each_consoles_timing() {
    let mut random = Random(46);
    let mut modes = [0; 10];
    for (version, second) in [("fr_nx", "fr_nx2"), ("lg_nx", "lg_nx2")] {
        for (mode, (extra, cover)) in MODES.into_iter().enumerate() {
            let table = seed_rows(version, mode as u8).unwrap();
            // 模式 3 在内置的启动表里没有数据，两种主机都用不了。
            if table.is_empty() {
                continue;
            }
            modes[mode] += 1;
            for _ in 0..3 {
                // 重复的 Seed 取表内第一个位置。离开场太近的不够走完肩键，边界另有用例。
                let (value, ms) = loop {
                    let seed = table[random.below(table.len() as u64) as usize];
                    let first = table.iter().find(|row| row.value == seed.value).unwrap();
                    if first.ms > 31_000 {
                        break (first.value, first.ms as u64);
                    }
                };
                for (game, r, release, row) in
                    [(version, 4700, 30520, ms), (second, 3700, 29770, ms - 750)]
                {
                    let shoulder = extra.map(|key| {
                        let down = if key == "R" { r } else { 4700 };
                        (key, down, release)
                    });
                    let plan = grass_plan(game, mode as u8, value).unwrap();
                    let context = format!("{game} 模式 {mode} Seed {value:04X}");
                    starts_on_time(plan, shoulder, (cover, row + 33), &context);
                }
            }
        }
    }
    assert_eq!(modes, [2, 2, 2, 0, 2, 2, 2, 2, 2, 2]);
}

/// 跑到第一次正式启动，核对从恢复游戏的 A 到关闭回忆的 B。肩键的时刻从 A 松开起算，封面键从按下起算。
fn starts_on_time(
    plan: Plan,
    shoulder: Option<(&str, u64, u64)>,
    (cover, at): (&str, u64),
    context: &str,
) {
    let job = Job {
        plan,
        debug: true,
        ..device::job(&case("fainted"))
    };
    // 只看启动段。让一方倒下，流程在反查之前就停。
    let (_, device) = run_job(case("fainted"), &job, |device| {
        device.world.write_ms = 0;
        device.world.read_ms = 0;
        device.copyright = [false, false].into();
    });
    // SPEC-FRLG：只有火红测量轮可认标题，正式轮必须等到表中时刻。
    assert_eq!(
        device.title_checks,
        usize::from(job.plan.route().game.starts_with("fr_")),
        "{context}"
    );
    let covers: Vec<_> = device
        .world
        .trace
        .iter()
        .filter(|(_, text)| text.contains("原生封面"))
        .collect();
    assert_eq!(covers.len(), 2, "{context}");
    assert!(covers[1].1.contains("节省 0 ms"), "{context}");
    if job.plan.route().game.starts_with("lg_") {
        assert!(covers[0].1.contains("节省 0 ms"), "{context}");
    }
    let rows = presses(&device.world);
    let start = rows.iter().rposition(|row| row.1 == "HOME").unwrap() + 1;
    let (from, key, origin) = rows[start];
    assert_eq!((key, origin - from), ("A", 50), "{context}");
    let mut expected = Vec::new();
    if let Some((key, down, up)) = shoulder {
        expected.push((origin + down, key, origin + up));
    }
    let pressed = from + at;
    expected.push((pressed, cover, pressed + 3000));
    expected.push((pressed + 3500, "A", pressed + 4500));
    expected.push((pressed + 5000, "B", pressed + 5050));
    let actual = &rows[start + 1..start + 1 + expected.len()];
    assert_eq!(actual, expected, "{context}");
}

// R.5：Seed 时刻不够走完肩键时，在第一次按键之前拒绝。界限随主机移动，被拒的是表里同一批 Seed。
#[test]
fn seeds_too_early_for_the_shoulder_are_refused_on_both_consoles() {
    let (mut refused, mut accepted) = (0, 0);
    for (mode, (extra, _)) in MODES.into_iter().enumerate() {
        for (game, release) in [("fr_nx", 30520), ("fr_nx2", 29770)] {
            let table = seed_rows(game, mode as u8).unwrap();
            for row in table.iter().take(400) {
                let first = table.iter().find(|seed| seed.value == row.value).unwrap();
                let late = extra.is_none() || first.ms + 33 >= release;
                let plan = grass_plan(game, mode as u8, row.value);
                assert_eq!(plan.is_ok(), late, "{game} 模式 {mode} {} ms", first.ms);
                if let Err(reason) = plan {
                    assert_eq!(reason, "目标 Seed 时间不足以完成肩键启动");
                    refused += 1;
                } else {
                    accepted += 1;
                }
            }
        }
    }
    assert!(refused > 0 && accepted > 0, "{refused} {accepted}");
    assert_eq!(shoulder(Console::Switch).release_ms, 30520);
    assert_eq!(shoulder(Console::Switch2).release_ms, 29770);
}

/// 从读档的 A 按下到触发键为止，各键相对读档的时刻。`round` 0 是测量轮，停在触发键之前。
fn walk(world: &World, round: usize) -> Vec<(u64, String, u64)> {
    let rows = presses(world);
    let loads: Vec<_> = (0..rows.len())
        .filter(|&at| rows[at].1 == "A" && rows[at].2 - rows[at].0 == 1000)
        .collect();
    let steps = rows[loads[0]..]
        .iter()
        .position(|row| row.1 == "HOME")
        .unwrap();
    let start = loads[round];
    let origin = rows[start].0;
    rows[start..start + steps + round]
        .iter()
        .map(|&(down, key, up)| (down - origin, key.to_owned(), up - origin))
        .collect()
}

/// 同一个目标在两种主机上各跑一次：读档到触发键逐毫秒相同，其后按键次序和反查结果相同，
/// 启动等待差 750 ms。
fn runs_alike(
    (old, new): (&Job, &Job),
    context: &str,
    play: impl Fn(&Job) -> (Result<(), String>, Virtual),
) {
    let [second, first] = [old, new].map(|job| {
        let (result, device) = play(job);
        assert_eq!(result, Ok(()), "{context}");
        device.world
    });
    for round in [0, 1] {
        assert_eq!(walk(&second, round), walk(&first, round), "{context}");
    }
    let keys = |world: &World| -> Vec<String> {
        let rows = presses(world);
        rows.into_iter().map(|(_, key, _)| key.to_owned()).collect()
    };
    assert_eq!(keys(&second), keys(&first), "{context}");
    let (mut second, mut first) = (results(&second).remove(0), results(&first).remove(0));
    let wait = |value: &serde_json::Value| value["executed"]["seedMs"].as_i64().unwrap();
    assert_eq!(wait(&first) - wait(&second), 750, "{context}");
    assert!(!first["candidates"].as_array().unwrap().is_empty());
    for value in [&mut second, &mut first] {
        let seed = value["executed"]["seedMs"].take();
        assert!(seed.is_i64());
    }
    for field in [
        "candidates",
        "executed",
        "species",
        "level",
        "stats",
        "homeBufferMs",
    ] {
        assert_eq!(second[field], first[field], "{context} {field}");
        assert!(!first[field].is_null(), "{context} {field}");
    }
}

/// 同一个目标在 Switch 1 上的方案。
fn twin(job: &Job, plan: PlanSummary) -> Job {
    let (second, first) = halves();
    let at = second
        .iter()
        .position(|route| std::ptr::eq(route, job.plan.route()))
        .unwrap();
    let plan = PlanSummary {
        game: switch_1(&plan.game).into(),
        ..plan
    };
    Job {
        plan: Plan::for_route(&first[at], &plan).unwrap(),
        ..*job
    }
}

fn quick(device: &mut Virtual) {
    device.world.write_ms = 0;
    device.world.read_ms = 0;
    // 抓完后按固定次数关对话，按键次序不随画面相位变化。
    device.map = unstable();
}

/// 电视首屏早于固定的 1000 ms 亮出。#104：两种主机重开的用时不同，采集相位也就不同，
/// 等首屏的用时会差几毫秒，只有固定等待才能逐毫秒比较。
fn early_tv(mut case: Case) -> Case {
    case.setup.tv_ms = 300;
    case
}

fn copy(case: &Case) -> Case {
    Case {
        setup: case.setup.clone(),
        ..*case
    }
}

// 附录 A.3、A.4：两个版本的战斗类定点和领取类目标，看电视和不看电视都跑。
#[test]
fn every_static_target_runs_alike_on_both_consoles() {
    let mut runs = 0;
    for row in stationary::both() {
        for tv in [false, true] {
            let old = row.job(tv, Mode::Single);
            let new = twin(&old, row.summary(tv));
            let context = format!("{} {:?}", new.plan.route().game, target(new.plan.route()));
            runs_alike((&old, &new), &context, |job| {
                run_job(early_tv(row.case(tv, vec![row.mon(tv, 3, 12)])), job, quick)
            });
            runs += 1;
        }
    }
    for index in 0..26 {
        for tv in [false, true] {
            let case = early_tv(gift::scene(index, tv).0);
            let old = gift::job(&case, index);
            let (category, _, species, ..) = target(old.plan.route());
            let plan = gift::summary(&case, old.plan.route().game, category, species);
            let new = twin(&old, plan);
            let context = format!("{} {:?}", new.plan.route().game, target(new.plan.route()));
            runs_alike((&old, &new), &context, |job| {
                run_job(copy(&case), job, |device| {
                    quick(device);
                    device.world.stop_at = Some(5_000_000);
                })
            });
            runs += 1;
        }
    }
    assert_eq!(runs, 2 * 2 * 23);
}

// #42：御三家。开关菜单调奇偶的和不开的都跑，主机不影响触发之前的时刻。
#[test]
fn starters_run_alike_on_both_consoles() {
    let mut menus = [0; 2];
    for scenario in starter::Scenario::all() {
        for flipped in [false, true] {
            let (case, plan) = scenario.single(flipped);
            let old = scenario.job(&case);
            let new = twin(&old, plan);
            let context = format!("{} {:?}", new.plan.route().game, target(new.plan.route()));
            let menu = std::cell::Cell::new(false);
            runs_alike((&old, &new), &context, |job| {
                let played = run_job(copy(&case), job, |device| {
                    quick(device);
                    device.world.stop_at = Some(5_000_000);
                });
                menu.set(results(&played.1.world)[0]["executed"]["menu"] == true);
                played
            });
            menus[usize::from(menu.get())] += 1;
        }
    }
    assert_eq!(menus, [6, 6]);
}

// 附录 A.7、A.8：游走三兽和波克比，走路和骑车用摇杆，所以比全部手柄变化。
// 触发键之前逐毫秒相同；其后要等画面，只比次序。
#[test]
fn beasts_and_togepi_run_alike_on_both_consoles() {
    let mut runs = 0;
    let beasts = roaming::both().map(|(game, species)| (game, species, "日志 定点推帧"));
    let eggs = roaming::GAMES.map(|game| (game, togepi::TOGEPI, togepi::MARKER));
    for (game, species, marker) in beasts.chain(eggs) {
        for tv in [false, true] {
            let case = if species == togepi::TOGEPI {
                togepi::scene_in(game, tv, &[0], togepi::direct_in(game, tv))
            } else {
                roaming::scene_in(game, species, tv, &[Ending::Caught])
            };
            let plan = roaming::plan_of(&case, species);
            let old = Job {
                plan: Plan::for_route(roaming::route_in(game, species), &plan).unwrap(),
                ..device::job(&super::case("fainted"))
            };
            let new = twin(&old, plan);
            let context = format!("{} {species} {tv}", new.plan.route().game);
            let [second, first] = [&old, &new].map(|job| {
                let (result, device) = run_job(copy(&case), job, |device| {
                    roaming::free(device);
                    device.world.stop_at = Some(20_000_000);
                });
                assert_eq!(result, Ok(()), "{context}");
                let world = device.world;
                let (rows, at) = (roaming::edges(&world), roaming::when(&world, marker));
                // 正式轮读档的 A 按住 1000 ms，从它按下算起。
                let end = rows.iter().position(|row| row.0 >= at).unwrap();
                let start = (1..end)
                    .rfind(|&i| rows[i].1 == "松开 A" && rows[i].0 - rows[i - 1].0 == 1000)
                    .unwrap();
                let walk = roaming::relative(&rows[start - 1..=end]);
                let order: Vec<_> = rows.into_iter().map(|row| row.1).collect();
                let result = results(&world).remove(0);
                (walk, order, result)
            });
            assert_eq!(second.0, first.0, "{context}");
            assert_eq!(second.1, first.1, "{context}");
            assert_eq!(second.2["candidates"], first.2["candidates"], "{context}");
            assert!(!first.2["candidates"].as_array().unwrap().is_empty());
            let wait = |value: &serde_json::Value| value["executed"]["seedMs"].as_i64().unwrap();
            assert_eq!(wait(&first.2) - wait(&second.2), 750, "{context}");
            runs += 1;
        }
    }
    assert_eq!(runs, 2 * 2 * 4);
}

// #46：退出标志按主机选用。Switch 1 的错误退出标志出现时同样停在系统界面，不发下一键。
#[test]
fn a_wrong_exit_stops_the_run_on_either_console() {
    for game in ["fr_nx", "fr_nx2"] {
        let job = Job {
            plan: grass_plan(game, 8, 0xB744).unwrap(),
            ..device::job(&case("single"))
        };
        let (result, device) = run_job(case("single"), &job, |device| device.wrong_exit = true);
        let reason = result.unwrap_err();
        assert!(reason.contains("已停在系统界面"), "{game} {reason}");
        assert_eq!(presses(&device.world).last().unwrap().1, "HOME", "{game}");
    }
}

// R.5 / #104：资格检查和启动共用的入口只拒绝缺图的几行，原因原样取自路线表。
// 开启过神秘礼物的存档只有洛奇亚和代欧奇希斯能用。
#[test]
fn switch_1_plans_are_accepted_except_for_missing_pictures() {
    let (_, first) = halves();
    for route in first {
        let (category, location, species, ..) = target(route);
        for species in route.target.species(route.game) {
            for mystery_gift_enabled in [false, true] {
                let plan = PlanSummary {
                    game: route.game.into(),
                    method: if location.is_empty() {
                        "Static 1".into()
                    } else {
                        "All Wild Methods".into()
                    },
                    category: category.into(),
                    location: location.into(),
                    species_id: species,
                    ..summary(&case("single"))
                };
                let options = RunOptions {
                    mystery_gift_enabled,
                    ..Default::default()
                };
                let mut plan = plan;
                if route.game.starts_with("lg") {
                    plan.seed = "12BB".into();
                }
                let gift = mystery_gift_enabled && category != "Event";
                let expected = route.blocked.or(gift.then_some(grass::GIFT_SAVE));
                let found = Plan::new(&plan, &options).err();
                assert_eq!(found.as_deref(), expected, "{plan:?}");
            }
        }
        assert!(species == 0 || route.target.species(route.game) == [species]);
    }
}
