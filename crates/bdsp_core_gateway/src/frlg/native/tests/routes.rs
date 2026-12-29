use super::*;

// #39：领取类整条流程经过真实网关。普通个体照常写结果，出闪后不按截图键，没领到时不反查。
#[test]
fn a_gift_runs_through_the_gateway() {
    use crate::frlg::sim::game::{self, Encounter, Ending, Talk};
    let eevee = Encounter {
        species: 133,
        nature: 0,
        gender: 0,
        level: 25,
        // 六项个体值都是 15 的伊布，25 级，性格无修正。
        stats: [66, 36, 33, 31, 41, 36],
        ending: Ending::Caught,
        grown: &[],
    };
    for (shiny, refused) in [(false, false), (true, false), (false, true)] {
        let mut case = game::cases().remove(0);
        case.record = true;
        case.setup.summary_cursor = 0;
        case.setup.encounters = vec![Encounter {
            ending: if shiny {
                Ending::SummaryShiny
            } else {
                Ending::Caught
            },
            ..eevee
        }];
        case.setup.talk = Some(Talk {
            keys: vec!["A".into(), "B".into()],
            trigger: 0,
            last: Encounter { level: 26, ..eevee },
            refused,
        });
        let dir = tempfile::tempdir().unwrap();
        let world = play_target(dir.path(), case, Interrupt::None, |plan| {
            plan.method = "Static 1".into();
            plan.category = "Gift".into();
            plan.location = String::new();
            plan.species_id = 133;
        });
        let count = |text: &str| {
            let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
            rows.count()
        };
        assert_eq!(count("按下 CAPTURE"), 0);
        assert_eq!(count("在能力页检测到闪光"), usize::from(shiny));
        // 停机原因在日志和结束原因里各有一次。
        assert_eq!(count("请确认已领到宝可梦") > 0, refused);
        let ordinary = !shiny && !refused;
        // 只有普通个体翻到能力页并写结果。
        assert_eq!(count("按下 RIGHT"), usize::from(ordinary));
        assert_eq!(dir.path().join("result.json").exists(), ordinary);
        if ordinary {
            let saved = fs::read(dir.path().join("result.json")).unwrap();
            let saved: Value = serde_json::from_slice(&saved).unwrap();
            assert_eq!(
                (&saved["species"], &saved["level"]),
                (&json!(133), &json!(25))
            );
            assert_eq!(saved["encounterNameMs"], Value::Null);
        }
    }
}

// Issue #44：走路和骑车经过真实网关。同时按着的键、单独松开和摇杆都要送到手柄并记进复现脚本，
// 途中停止后全部归中。
#[test]
fn walking_and_riding_run_through_the_gateway() {
    use crate::frlg::sim::game::{self, Beast, Encounter, Ending, Scene, Trip};
    use frlg_automation::flow::ROUTES;
    // 第一次走完，第二次停在再次遇到之前，那时正按着方向键。
    let mut walking = None;
    for (species, category, halt) in [
        (243, "Roaming", false),
        (243, "Roaming", true),
        (175, "Gift", false),
    ] {
        let stop = walking.filter(|_| halt);
        let mut case = game::egg_case();
        let mut summary = crate::frlg::sample_summary();
        summary.game = "fr_nx2".into();
        summary.method = "Static 1".into();
        summary.category = category.into();
        summary.location = String::new();
        summary.species_id = species;
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        if species == 243 {
            // 只走到再次遇到为止，用不到能力值。
            let fled = Encounter {
                species,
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
        }
        let route = ROUTES
            .iter()
            .find(|route| route.target.species(route.game) == [species])
            .unwrap();
        let plan = Plan::for_route(route, &summary).unwrap();
        let dir = tempfile::tempdir().unwrap();
        // 找不到时会一直走，到这一刻强行停止，用例才会失败而不是卡住。
        let interrupt = Interrupt::Stop(stop.unwrap_or(20_000_000));
        let world = play_plan(dir.path(), case, plan, interrupt);
        let count = |text: &str| {
            let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
            rows.count()
        };
        let end = &world.trace.last().unwrap().1;
        assert_eq!(end.contains("SCRIPT_STOPPED"), halt, "{end}");
        if species == 243 {
            let mut rows = world.trace.iter().rev();
            let met = rows.find(|(_, row)| row.contains("正在核对野生精灵"));
            walking = met.map(|(at, _)| at - 200);
        }
        let keys = fs::read(dir.path().join("keys-1.json")).unwrap();
        let record = serde_json::from_slice(&keys).unwrap();
        let keys: Value = serde_json::from_slice(&keys).unwrap();
        let keys = keys["keys"].as_array().unwrap();
        // 每个键和摇杆按时间顺序记录，结束时都已松开。
        let mut held = std::collections::BTreeMap::new();
        for row in keys {
            if let Some(key) = row["key"].as_str() {
                held.insert(key.to_owned(), row["pressed"] == true);
            } else {
                held.insert("摇杆".into(), row["y"] != 128);
            }
        }
        assert!(held.values().all(|down| !down), "{species} {held:?}");
        if species == 175 {
            assert_eq!(held.get("摇杆"), Some(&false));
            // 没有糖，孵出来的波克比反查出多只时按多解停下，结果照常写出。
            let rides = keys.iter().filter(|row| row["y"] == 255).count();
            assert_eq!(rides, 1 + 203);
            assert_eq!((count("开始孵蛋"), count("原生反查")), (1, 1), "{end}");
            assert!(dir.path().join("result.json").exists());
            // 导出的脚本能重放摇杆。
            let text = crate::frlg::export_script::script(&record, "1").unwrap();
            assert_eq!(text.matches("LS (128,0)").count(), 1 + 203, "{text}");
        } else {
            assert!(count("松开 DOWN") > 0);
            let sprayed = count("喷雾用完，补一瓶");
            assert_eq!((count("对方逃跑，继续寻找"), sprayed), (1, 1), "{end}");
            assert_eq!(count("检测到闪光，保留现场"), usize::from(!halt));
        }
    }
}

// #104：叶绿、Switch 1 和缺喷雾提示图的游走三兽经过真实网关，从重开走到判闪或反查。
// 结果文件写明未经验证，已验证的路线没有这一项。没有的标签不会送去匹配。
#[test]
fn unverified_routes_run_through_the_gateway_and_are_marked() {
    use crate::frlg::sim::game::{self, Beast, Encounter, Ending, Scene, Trip};
    use frlg_automation::flow::ROUTES;
    for (game, category, marked) in [
        ("fr_nx2", "Grass", false),
        ("fr_nx", "Grass", true),
        ("lg_nx2", "Grass", true),
        ("lg_nx", "Grass", true),
        ("lg_nx", "Roaming", true),
    ] {
        let mut case = game::cases().remove(0);
        let mut summary = crate::frlg::sample_summary();
        summary.game = game.into();
        summary.seed = if game.starts_with("lg") {
            "12BB"
        } else {
            case.seed
        }
        .into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let beast = category == "Roaming";
        if beast {
            summary.method = "Static 1".into();
            summary.category = category.into();
            summary.location = String::new();
            summary.species_id = 243;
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
                repel_turn: None,
                edge: Scene::Forest,
            }));
            crate::frlg::sim::lack("喷雾用完");
        }
        let route = ROUTES
            .iter()
            .find(|route| route.game == game && route.target.place().0 == category)
            .unwrap();
        let plan = Plan::for_route(route, &summary).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let world = play_plan(dir.path(), case, plan, Interrupt::Stop(20_000_000));
        // 草丛场景的个体取自火红的启动表，叶绿反查不到它，写完结果再停。
        let end = if game.starts_with("lg") && !beast {
            "FRLG_CALIBRATION 已按原版范围扩窗，未找到对应的 Seed 和帧"
        } else {
            "正常结束"
        };
        assert_eq!(world.trace.last().unwrap().1, end, "{game} {category}");
        assert_eq!(world.game.lost, 0, "{game} {category}");
        // 导出的复现脚本开头同样写明，记录里没有标记的不写。
        let bytes = fs::read(dir.path().join("keys-1.json")).unwrap();
        let record = serde_json::from_slice(&bytes).unwrap();
        let text = crate::frlg::export_script::script(&record, "1").unwrap();
        let said = text.lines().any(|line| line == "# 该目标未经实机验证");
        assert_eq!(said, marked, "{game} {category}");
        let saved = fs::read(dir.path().join("result.json"));
        if beast {
            // 再次遇到时判出闪光，保留现场，没有结果。
            assert!(saved.is_err());
            let notes = world.trace.iter();
            let notes = notes.filter(|(_, text)| text.contains("认不出喷雾用完的提示"));
            assert_eq!(notes.count(), 1);
            continue;
        }
        let saved: Value = serde_json::from_slice(&saved.unwrap()).unwrap();
        let mark = marked.then_some(&Value::Bool(true));
        assert_eq!(saved.get("unverified"), mark, "{game}");
    }
}

// Issue #43：狩猎地带经过真实网关。同时按着的 B、单独松开的方向键和摇杆都要送到手柄并记进复现脚本，
// 逃跑作废重来后只留最后一次的按键，途中停止后全部归中。
#[test]
fn the_safari_zone_runs_through_the_gateway() {
    use crate::frlg::sim::game::{self, Ending, Safari, Scene};
    use frlg_automation::flow::ROUTES;
    let location = "Safari Zone Center";
    let place = ("Grass", Some(location));
    let route = ROUTES.iter().find(|route| route.target.place() == place);
    let mut walking = None;
    for halt in [false, true] {
        let mut case = game::cases()
            .into_iter()
            .find(|case| case.name == "continuous")
            .unwrap();
        // 用不到能力值：第一次逃跑，第二次出闪停机。
        for mon in &mut case.setup.encounters {
            mon.species = 32;
            mon.ending = Ending::Caught;
        }
        case.setup.encounters.truncate(2);
        case.setup.encounters[1].ending = Ending::SpriteShiny;
        case.setup.spot = 7;
        case.setup.safari = Some(Safari {
            goal: (-2, -3),
            fates: vec![(2, Scene::Fled)],
            ..Safari::default()
        });
        let mut summary = crate::frlg::sample_summary();
        summary.game = "fr_nx2".into();
        summary.category = "Grass".into();
        summary.location = location.into();
        summary.species_id = 32;
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let plan = Plan::for_route(route.unwrap(), &summary).unwrap();
        let dir = tempfile::tempdir().unwrap();
        // 判闪失效时会一直作废重来，到这一刻强行停止，用例才会失败而不是卡住。
        let stop = walking.filter(|_| halt).unwrap_or(20_000_000);
        let world = play_plan(dir.path(), case, plan, Interrupt::Stop(stop));
        let end = &world.trace.last().unwrap().1;
        assert_eq!(end.contains("SCRIPT_STOPPED"), halt, "{end}");
        let count = |text: &str| {
            let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
            rows.count()
        };
        // 停在同时按着 B 和方向键的时候。
        let left = |(_, row): &&(u64, String)| row == "按下 LEFT";
        walking = walking.or(world.trace.iter().rfind(left).map(|(at, _)| at + 100));
        let bytes = fs::read(dir.path().join("keys-1.json")).unwrap();
        let record = serde_json::from_slice(&bytes).unwrap();
        let keys: Value = serde_json::from_slice(&bytes).unwrap();
        let mut held = std::collections::BTreeMap::new();
        for row in keys["keys"].as_array().unwrap() {
            if let Some(key) = row["key"].as_str() {
                held.insert(key.to_owned(), row["pressed"] == true);
            } else {
                held.insert("摇杆".into(), row["y"] != 128);
            }
        }
        assert!(held.values().all(|down| !down), "{held:?}");
        assert_eq!(
            (held.get("摇杆"), held.get("LEFT")),
            (Some(&false), Some(&false))
        );
        assert_eq!(count("轮作废，对方逃跑"), 1, "{end}");
        assert_eq!(world.game.safari_acts(), "/LLL");
        let text = crate::frlg::export_script::script(&record, "1").unwrap();
        // 导出的一轮只含作废后重来的那次入园。
        assert_eq!(text.matches("LS (128,0)").count(), 1, "{text}");
        assert!(text.contains("上一次作废时的画面"));
        assert_eq!(count("检测到闪光，保留现场"), usize::from(!halt));
    }
}

// SPEC-FRLG：喂糖经过真实网关时，方向键、每颗糖后的截图和本轮结果都照常写出。
#[test]
fn candies_run_through_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let world = play(dir.path(), crate::frlg::sim::game::candy_case());
    let count = |text: &str| world.trace.iter().filter(|(_, row)| row == text).count();
    assert_eq!(count("按下 LEFT"), 2);
    assert_eq!(count("截图 stats"), 1);
    assert_eq!(count("截图 stats-candy1"), 1);
    assert_eq!(count("正常结束"), 1);
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.path().join("result.json")).unwrap()).unwrap();
    assert_eq!(saved["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(saved["candies"][0]["level"], 47);
    assert!(saved["estimate"].is_object());
}

// Issue #86：能力没读出来和糖用完的轮次经过真实网关时，三轮的结果、截图和按键都按轮次留存。
#[test]
fn inconclusive_rounds_run_through_the_gateway() {
    use crate::frlg::sim::game::{self, Encounter};
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::candy_case();
    case.mode = "连续校准";
    case.setup.candies = 0;
    let bag = case.setup.encounters[0];
    let unread = Encounter {
        stats: game::UNREADABLE,
        ..bag
    };
    case.setup.encounters = vec![unread, bag, unread];
    // 计数失灵时会一直重来，到这一刻强行停止，用例才会失败而不是卡住。
    let world = play_until(dir.path(), case, Interrupt::Stop(4_000_000));
    let (_, end) = world.trace.last().unwrap();
    assert!(
        end.contains("依次为能力没读出来、分不清是哪一只、能力没读出来"),
        "{end}"
    );
    for (round, folder, lack) in [
        (1, "", "能力没读出来"),
        (2, "rounds/2", "分不清是哪一只"),
        (3, "rounds/3", "能力没读出来"),
    ] {
        let folder = dir.path().join(folder);
        let read = |name: String| -> Value {
            serde_json::from_slice(&fs::read(folder.join(name)).unwrap()).unwrap()
        };
        let saved = read("result.json".into());
        assert_eq!(saved["inconclusive"], lack);
        assert_eq!(saved["consecutiveMisses"], round);
        assert_eq!(saved["stats"].is_null(), round != 2);
        // Issue #96：没读出来的一轮写明是哪一项、哪一位，其余轮次没有这个字段。
        let reason = saved.get("unreadReason").map(|text| text.as_str().unwrap());
        assert_eq!(reason.is_some(), round != 2);
        // 第一轮之后还要重开，只写先卡住的一项。第三轮停机，补读六项。
        match round {
            1 => assert_eq!(reason, Some("HP个位最高只有 84 分")),
            2 => {}
            _ => assert!(reason.unwrap().starts_with("HP个位最高只有 84 分；攻击")),
        }
        // 回到能力页的按键记在刚结束的一轮，导出的下一轮从 HOME 开始。
        let keys = read(format!("keys-{round}.json"));
        let rows = keys["keys"].as_array().unwrap();
        assert_eq!(rows[0]["key"], "HOME", "{round}");
        if round == 1 {
            assert_eq!(rows.last().unwrap()["key"], "LEFT");
        }
        // 起点按上一轮实际停下的页面写：没读出来的一轮停在信息页，从背包回来的停在能力页。
        let text = crate::frlg::export_script::script(&serde_json::from_value(keys).unwrap(), "1");
        let from = [
            "测量轮结束时的地图",
            "上一轮结束时的信息页",
            "上一轮结束时的能力页",
        ];
        assert!(text.unwrap().contains(from[round - 1]), "{round}");
    }
    let shots = world
        .trace
        .iter()
        .filter(|row| row.1 == "截图 stats-unread");
    assert_eq!(shots.count(), 2);
}

// Issue #86：喂糖后才没读出来的一轮也停在信息页，此时结果里的六项仍是捕获时的读数。
#[test]
fn a_replay_after_an_unread_candy_starts_from_the_info_page() {
    use crate::frlg::sim::game;
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::candy_case();
    case.mode = "连续校准";
    let mon = &mut case.setup.encounters[0];
    let mut grown = mon.grown.to_vec();
    grown[0].stats = game::UNREADABLE;
    mon.grown = Vec::leak(grown);
    play_until(dir.path(), case, Interrupt::Stop(4_000_000));
    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(dir.path().join(name)).unwrap()).unwrap()
    };
    let first = read("result.json");
    assert_eq!(first["inconclusive"], "能力没读出来");
    assert!(first["stats"].is_array());
    let keys = serde_json::from_value(read("rounds/2/keys-2.json")).unwrap();
    let text = crate::frlg::export_script::script(&keys, "1").unwrap();
    assert!(text.contains("上一轮结束时的信息页"), "{text}");
}

// Issue #42：御三家经过真实网关时，几轮候选一起定位，每一轮的结果和截图照常留存。
// 开关菜单、领取和读能力的按键都送到手柄。
#[test]
fn starters_are_located_through_the_gateway() {
    use crate::frlg::sim::game;
    let dir = tempfile::tempdir().unwrap();
    let case = game::starter_case();
    let mut summary = crate::frlg::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.category = "Starter".into();
    summary.location = String::new();
    summary.species_id = 4;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let mut routes = frlg_automation::flow::ROUTES.iter();
    let route = routes
        .find(|route| route.target.species(route.game) == [4])
        .unwrap();
    let plan = Plan::for_route(route, &summary).unwrap();
    // 定不出来时会一直重来，到这一刻强行停止，用例才会失败而不是卡住。
    let world = play_plan(dir.path(), case, plan, Interrupt::Stop(4_000_000));
    let count = |text: &str| {
        let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
        rows.count()
    };
    assert_eq!(count("正常结束"), 1, "{:?}", world.trace.last());
    assert_eq!(count("在能力页检测到闪光"), 1);
    for (folder, settled) in [("", false), ("rounds/2", false), ("rounds/3", true)] {
        let file = dir.path().join(folder).join("result.json");
        let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert!(saved["candidates"].as_array().unwrap().len() > 1);
        assert_eq!(saved["located"].is_object(), settled, "{folder}");
        assert_eq!(saved["inconclusive"].is_string(), !settled, "{folder}");
        assert_eq!(saved["consecutiveMisses"], 0);
    }
}

// #104：领取之后的主菜单是 6 行，真实识别返回“已领取”。虚拟画面与它一致，
// 流程换算成普通菜单才能打开队伍读能力。
#[test]
fn the_menu_after_claiming_is_converted_through_the_gateway() {
    use crate::frlg::sim::game;
    use frlg_automation::initialization::Screen;
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::starter_case();
    case.mode = "单轮";
    let mut summary = crate::frlg::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.category = "Starter".into();
    summary.location = String::new();
    summary.species_id = 4;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let mut routes = frlg_automation::flow::ROUTES.iter();
    let route = routes
        .find(|route| route.target.species(route.game) == [4])
        .unwrap();
    let plan = Plan::for_route(route, &summary).unwrap();
    crate::frlg::sim::record_menus();
    // 认不出菜单时会超时停机，不会一直等。
    let world = play_plan(dir.path(), case, plan, Interrupt::Stop(4_000_000));
    let menus = crate::frlg::sim::menus();
    // 这条路线领取之前只按固定时刻开关菜单，不识图，识别到的都是领取之后的 6 行菜单。
    let claimed = |screen: &Screen| matches!(screen, Screen::Claimed(_));
    assert!(!menus.is_empty() && menus.iter().all(claimed), "{menus:?}");
    let end = &world.trace.last().unwrap().1;
    assert!(dir.path().join("result.json").exists(), "{end}");
}

// Issue #40：战斗类定点经过真实网关时，触发前后的对话、抓获后的剧情和结果文件都照常。
#[test]
fn stationary_targets_run_through_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let world = play_target(
        dir.path(),
        crate::frlg::sim::game::hypno_case(),
        Interrupt::None,
        |plan| {
            plan.method = "Static 1".into();
            plan.category = "Stationary".into();
            plan.location = String::new();
            plan.species_id = 97;
        },
    );
    let count = |text: &str| world.trace.iter().filter(|(_, row)| row == text).count();
    assert_eq!(count("正常结束"), 1, "{:?}", world.trace.last());
    assert_eq!(count("截图 stats"), 1);
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.path().join("result.json")).unwrap()).unwrap();
    assert_eq!(saved["species"], 97);
    let hits = saved["candidates"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (&hits[0]["rowDelta"], &hits[0]["frameDelta"]),
        (&json!(3), &json!(12))
    );
}
