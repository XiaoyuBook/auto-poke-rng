//! 火红叶绿命令：选项、设置、方案、方法 14 对照、遭遇表对照与原生运行。

use std::{
    fs,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

use bdsp_core_gateway::{
    CoreGateway, GatewayEventEnvelope, GatewayOptions, SYNTHETIC_VIDEO_ID, VIRTUAL_EASYCON_PORT,
};
use serde_json::{Value, json};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes).unwrap();
        let path =
            std::env::temp_dir().join(format!("frlg-gateway-{:016X}", u64::from_ne_bytes(bytes)));
        fs::create_dir_all(path.join("scripts")).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn request(core: &CoreGateway, name: &str, payload: Value) -> Value {
    core.request(name, payload)
        .unwrap_or_else(|error| panic!("{name}: {error:?}"))
}

fn error_code(core: &CoreGateway, name: &str, payload: Value) -> String {
    let error = core.request(name, payload).expect_err(name);
    serde_json::to_value(&error).unwrap()["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// 带合成设备的网关并连上虚拟伊机控。`frlg.run` 受理即预留手柄（AUT.2），
/// 只核对读包、方案或参数错误的用例也要先连上伊机控，才会走到这些检查。
fn gateway_with_easycon(dir: &Temp) -> CoreGateway {
    let mut options = GatewayOptions::new(&dir.0, dir.0.join("scripts"));
    options.synthetic.enabled = true;
    let core = CoreGateway::new(options).unwrap();
    request(
        &core,
        "devices.connectEasyCon",
        json!({"port":VIRTUAL_EASYCON_PORT}),
    );
    core
}

/// 连接合成视频并等到首帧。R.4：连接命令返回时首帧可能还没到，要启动运行的用例须先等到画面，
/// 否则交接前的画面复核会按“视频还没有画面”拒绝。
#[track_caller]
fn connect_video_with_frame(core: &CoreGateway) {
    request(
        core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    let frames = core.frame_hub();
    let deadline = Instant::now() + Duration::from_secs(10);
    while video_hub::FrameHub::latest_meta(frames.as_ref(), frames.generation()).is_err() {
        assert!(Instant::now() < deadline, "视频没有画面");
        std::thread::yield_now();
    }
}

fn golbat() -> Value {
    json!({
        "game": "fr_nx",
        "sid": 38448,
        "method": "All Wild Methods",
        "category": "Grass",
        "location": "Cerulean Cave 1F",
        "pokemon": "Golbat",
        "minAdvances": 3000,
        "directMode": true,
        "directSeed": "7422",
        "directAdvances": 25296,
    })
}

#[test]
fn options_settings_plan_and_package_checks() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);

    let options = request(&core, "frlg.options", json!({}));
    assert_eq!(options["games"].as_array().unwrap().len(), 8);
    assert_eq!(options["natures"].as_array().unwrap().len(), 25);
    assert_eq!(options["statics"]["fr"]["Starter"][1], "Charmander");
    assert!(
        options["wild"]["fr"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["location"] == "Cerulean Cave 1F" && row["category"] == "Grass")
    );
    assert_eq!(options["speciesZh"]["Golbat"], "大嘴蝠");

    assert_eq!(request(&core, "frlg.settings", json!({})), json!({}));
    let settings = json!({"options":{"recordShinyVideo":true}, "request":{"game":"lg_nx2"}});
    request(&core, "frlg.saveSettings", json!({"settings":settings}));
    let saved = request(&core, "frlg.settings", json!({}));
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    // 请求按字段解析后保存完整形式。
    assert_eq!(saved["request"]["game"], "lg_nx2");
    assert_eq!(saved["request"]["maxAdvances"], 100000);
    assert_eq!(
        error_code(&core, "frlg.saveSettings", json!({"settings":[1]})),
        "INVALID_PAYLOAD"
    );

    let plan = request(&core, "frlg.plan", json!({"request":golbat()}));
    assert_eq!(plan["initial_seed"]["seed"], "7422", "{plan}");
    assert_eq!(plan["initial_seed"]["advances"], 25296);
    assert_eq!(plan["route_support"]["can_start"], true);
    assert!(plan["seedMode"].is_u64());

    let mut bad = golbat();
    bad["game"] = json!("emerald");
    assert_eq!(
        error_code(&core, "frlg.plan", json!({"request":bad})),
        "INVALID_REQUEST"
    );
    // 未知字段说明前后端契约不一致，直接拒绝而不是静默忽略。
    assert_eq!(
        error_code(&core, "frlg.plan", json!({"request":golbat(), "extra":1})),
        "INVALID_PAYLOAD"
    );
    request(&core, "frlg.cancelPlan", json!({}));
    // 已移除的脚本包命令与图像导入命令不可调用。
    assert!(
        core.request("frlg.package", json!({"packageDir": ""}))
            .is_err()
    );
    assert!(
        core.request("frlg.importImages", json!({"packageDir": ""}))
            .is_err()
    );
    core.shutdown_drain().unwrap();
}

#[track_caller]
fn wait_for(
    rx: &mpsc::Receiver<GatewayEventEnvelope>,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let event = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("等待网关事件超时")
            .event;
        if predicate(&event) {
            return event;
        }
    }
}

/// FR-01：内置识图库中全部方法 14 精灵标签回贴到 1080p 黑底帧，本标签与普通／闪光配对标签的分数
/// 和原版 `label_matcher.py`（OpenCV 4.12）逐个一致；不依赖外部脚本包。
#[test]
fn installed_method_14_labels_score_like_the_original_matcher() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ecs_runtime::{ImageLabel, LabelEvaluator, ScriptLocation};
    use run_kit::script_bridge::VisionLabelEvaluator;
    use std::{collections::BTreeMap, num::NonZeroUsize, sync::Arc};
    use video_hub::{FrameHub, LatestFrameHub, PixelFormat, PlaneLayout, RawFrame};
    use vision_ops::{image_label::LabelDialect, pixel::decode_image};

    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/frlg-method14-original.json")).unwrap();
    let mut labels = BTreeMap::new();
    for item in frlg_automation::builtin_images::builtin_labels() {
        if item.method != 14 {
            continue;
        }
        let [rx, ry, rw, rh] = item.area;
        labels.insert(
            item.name.to_owned(),
            ImageLabel {
                name: item.name.to_owned(),
                search_method: item.method,
                image_base64: STANDARD.encode(item.bytes),
                range_x: rx,
                range_y: ry,
                range_width: rw,
                range_height: rh,
                target_x: rx,
                target_y: ry,
                target_width: rw,
                target_height: rh,
                extra: Default::default(),
            },
        );
    }
    let hub = LatestFrameHub::new(NonZeroUsize::MIN);
    let at = ScriptLocation {
        file: "builtin".into(),
        line: 1,
    };
    let (mut checked, mut swapped) = (0, 0);
    for (index, row) in fixture["rows"].as_array().unwrap().iter().enumerate() {
        let name = row["label"].as_str().unwrap();
        let Some(label) = labels.get(name) else {
            continue;
        };
        let template = decode_image(&STANDARD.decode(&label.image_base64).unwrap()).unwrap();
        // 原图连同透明处的颜色一起回贴到搜索框居中位置（原版 target 相对 range 缩进 1 px），其余为黑色。
        let paste_x = label.range_x as usize
            + (label.range_width as usize).saturating_sub(template.width() as usize) / 2;
        let paste_y = label.range_y as usize
            + (label.range_height as usize).saturating_sub(template.height() as usize) / 2;
        let mut bytes = vec![0u8; 1920 * 1080 * 4];
        bytes.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        for y in 0..template.height() as usize {
            for x in 0..template.width() as usize {
                let s = ((paste_y + y) * 1920 + paste_x + x) * 4;
                let t = (y * template.width() as usize + x) * 4;
                bytes[s..s + 3].copy_from_slice(&template.bytes()[t..t + 3]);
            }
        }
        hub.publish(Arc::new(RawFrame {
            source_id: "method14".into(),
            frame_id: index as u64 + 1,
            frame_seq: index as u64 + 1,
            video_generation: hub.generation(),
            captured_at_ms: index as u64,
            width: 1920,
            height: 1080,
            pixel_format: PixelFormat::Rgba8,
            planes: vec![PlaneLayout {
                offset: 0,
                stride: 1920 * 4,
            }],
            bytes: Arc::new(bytes),
        }))
        .unwrap();
        let mut evaluator = VisionLabelEvaluator::new(&hub, hub.generation(), &labels)
            .with_dialect(LabelDialect::EasyCon164a);
        let own = evaluator.evaluate(name, &at).unwrap();
        let expected = row["self"].as_f64().unwrap();
        // OpenCV 单精度累加会把完全吻合算成 100.000003 再向上取整为 101；整数精确求值恰为 100。
        assert!(
            own == expected.ceil() as i32 || (own == 100 && expected > 99.99),
            "{name}: {own} 对原版 {expected}"
        );
        checked += 1;
        if let Some(pair) = row["pair"].as_str()
            && labels.contains_key(pair)
        {
            let score = evaluator.evaluate(pair, &at).unwrap();
            let expected = row["pair_score"].as_f64().unwrap();
            assert!(
                (f64::from(score) - expected.ceil()).abs() <= 1.0 && score <= own,
                "{name} 的配对 {pair}: {score} 对原版 {expected}"
            );
            swapped += 1;
        }
        // 经典编号保持零分，证明 1.6.4a 语义只由运行器选择开启。
        let mut classic = VisionLabelEvaluator::new(&hub, hub.generation(), &labels);
        assert_eq!(classic.evaluate(name, &at).unwrap(), 0);
    }
    assert_eq!(
        checked, 276,
        "内置 138 物种普通/闪光共 276 张方法 14 标签应全部核对"
    );
    assert_eq!(swapped, 276, "276 张精灵图均有对应普通/闪光配对");
}

/// FR-04：下限 0 时自动方案选出 19 帧，原生启动在首键前以具体原因拒绝低于反查下界 100 的方案；
/// 默认下限 3000 与原版一致选 F478 / 32325 / 模式 2。
#[test]
fn low_advance_plans_are_rejected_before_the_first_key() {
    let dir = Temp::new();
    let mut options = GatewayOptions::new(&dir.0, dir.0.join("scripts"));
    options.synthetic.enabled = true;
    let core = CoreGateway::new(options).unwrap();
    let mewtwo = |min: i64| {
        json!({"game":"fr_nx","tid":0,"sid":368,"method":"Static 1","category":"Legend",
               "pokemon":"Mewtwo","minAdvances":min,"maxAdvances":100000})
    };
    let low = request(&core, "frlg.plan", json!({"request": mewtwo(0)}));
    assert_eq!(
        (
            &low["initial_seed"]["seed"],
            &low["initial_seed"]["advances"],
            &low["seedMode"]
        ),
        (&json!("06FF"), &json!(19), &json!(8)),
        "{low}"
    );
    assert_eq!(low["runSupport"]["canRun"], true, "{low}");
    let default = request(&core, "frlg.plan", json!({"request": mewtwo(3000)}));
    assert_eq!(
        (
            &default["initial_seed"]["seed"],
            &default["initial_seed"]["advances"],
            &default["seedMode"]
        ),
        (&json!("F478"), &json!(32325), &json!(2)),
        "{default}"
    );
    request(
        &core,
        "devices.connectEasyCon",
        json!({"port":VIRTUAL_EASYCON_PORT}),
    );
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    // 原生校准同样在首键前以同一判定拒绝低于反查下界 100 的目标帧。
    let native_req = |advances: i64| {
        json!({
            "game": "fr_nx2", "sid": 38448, "method": "All Wild Methods",
            "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
            "minAdvances": 0, "directMode": true, "directSeed": "7422",
            "directAdvances": advances,
        })
    };
    let low_native = request(&core, "frlg.plan", json!({"request": native_req(19)}));
    let ok_native = request(&core, "frlg.plan", json!({"request": native_req(25296)}));
    let eligibility = request(
        &core,
        "frlg.eligibility",
        json!({"request": native_req(19), "planId": low_native["planId"]}),
    );
    assert_eq!(eligibility["canRun"], false, "{eligibility}");
    assert_eq!(eligibility["code"], "PROJECT_FAILED", "{eligibility}");
    assert!(
        eligibility["reason"]
            .as_str()
            .unwrap()
            .contains("目标帧低于反查下界 100"),
        "{eligibility}"
    );
    let fine = request(
        &core,
        "frlg.eligibility",
        json!({"request": native_req(25296), "planId": ok_native["planId"]}),
    );
    assert_eq!(fine, json!({"canRun": true, "reason": null}));
    let error = core
        .request(
            "frlg.run",
            json!({"request": native_req(19), "planId": low_native["planId"]}),
        )
        .expect_err("低于 100 帧必须拒绝");
    let wire = serde_json::to_value(&error).unwrap();
    assert_eq!(wire["code"], "PROJECT_FAILED", "{wire}");
    assert!(
        wire["message"]
            .as_str()
            .unwrap()
            .contains("目标帧低于反查下界 100"),
        "{wire}"
    );
    let runs = dir.0.join("frlg").join("native-runs");
    assert!(!runs.exists() || fs::read_dir(&runs).unwrap().next().is_none());
    let presses = request(&core, "logs.query", json!({"sources":["easycon"]}));
    assert!(
        presses.as_array().unwrap().iter().all(|row| row["text"]
            .as_str()
            .unwrap_or("")
            .ends_with("00 00 01 08 04 02 01 80")),
        "{presses}"
    );
    core.shutdown_drain().unwrap();
}

/// 开启过神秘礼物的存档不能运行的原因。
const GIFT_SAVE: &str = "存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面";

/// 能运行但未经实机验证的方案，资格检查的回答。
fn unverified() -> Value {
    json!({"canRun": true, "reason": null, "unverified": true})
}

/// Issue #37 / #38 / #104：草丛和冲浪地点没有实机确认的站位时能够运行，资格检查带未验证标记。
/// 开启过神秘礼物的存档，资格检查和启动都在第一次按键之前以同一原因拒绝。
#[test]
fn grass_places_without_a_standing_run_as_unverified() {
    places_run_as_unverified("fr_nx2", "Grass", 74);
}

#[test]
fn surfing_places_without_a_standing_run_as_unverified() {
    places_run_as_unverified("fr_nx2", "Surfing", 45);
}

/// Issue #45 / #104：叶绿的野生地点不核对版本，华蓝洞窟 1F 也带标记，不能沿用火红的实测站位。
#[test]
fn leaf_green_places_run_as_unverified() {
    places_run_as_unverified("lg_nx2", "Grass", 75);
    places_run_as_unverified("lg_nx2", "Surfing", 45);
}

/// Issue #45 / #104：叶绿的三种钓竿同样带标记。
#[test]
fn leaf_green_fishing_places_run_as_unverified() {
    for category in ["OldRod", "GoodRod", "SuperRod"] {
        places_run_as_unverified("lg_nx2", category, 45);
    }
}

/// Issue #45 / #104：叶绿的定点能运行并带标记，凤王和防御形态的代欧奇希斯缺图，两个入口给出同一原因。
/// R.5：目标只属于另一个版本时，搜索和启动都拒绝。被拒的不写手柄，也不建运行目录。
#[test]
fn leaf_green_targets_run_and_wrong_versions_are_refused_before_the_first_key() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    let presses = || request(&core, "logs.query", json!({"sources":["easycon"]}));
    let before = presses();
    let wanted = |game: &str, category: &str, pokemon: &str| {
        json!({
            "game": game, "sid": 38448, "method": "Static 1", "category": category,
            "location": "", "pokemon": pokemon, "minAdvances": 3000, "directMode": true,
            "directSeed": if game == "lg_nx2" { "997D" } else { "7422" }, "directAdvances": 25296,
        })
    };
    let (mut refused, mut accepted) = (0, 0);
    for category in [
        "Fossil",
        "Gift",
        "GameCorner",
        "Stationary",
        "Legend",
        "Event",
        "Roaming",
    ] {
        for name in frlg_rng::planner::static_targets("lg_nx2", category) {
            let run = json!({"request": wanted("lg_nx2", category, name)});
            let reply = request(&core, "frlg.eligibility", run.clone());
            let missing = match *name {
                "Ho-Oh" => "字符 '-' 的内置识图标签和精灵图，须在战斗画面截取",
                "Deoxys" => "防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取",
                _ => {
                    assert_eq!(reply, unverified(), "{name}");
                    accepted += 1;
                    continue;
                }
            };
            assert_eq!(reply["canRun"], false, "{name} {reply}");
            assert_eq!(reply["code"], "PROJECT_FAILED", "{name} {reply}");
            let reason = reply["reason"].as_str().unwrap();
            assert!(reason.contains(missing), "{name} {reason}");
            let error = core.request("frlg.run", run).expect_err(name);
            assert_eq!(error.code.as_deref(), Some("PROJECT_FAILED"), "{name}");
            assert_eq!(error.message, reason, "{name}");
            refused += 1;
        }
    }
    assert_eq!((accepted, refused), (25, 2));
    // 飞天螳螂只有火红有，凯罗斯只有叶绿有。
    for (game, name) in [("lg_nx2", "Scyther"), ("fr_nx2", "Pinsir")] {
        let request = wanted(game, "GameCorner", name);
        for command in ["frlg.plan", "frlg.run"] {
            let error = core
                .request(command, json!({"request": request}))
                .expect_err(name);
            assert_eq!(error.code.as_deref(), Some("INVALID_REQUEST"), "{name}");
            assert!(
                error.message.contains("2.0 不支持该版本的静态组合")
                    && error.message.contains(name),
                "{command} {error}"
            );
        }
    }
    assert_eq!(presses(), before, "被拒的启动不能写手柄");
    assert!(!dir.0.join("frlg").join("native-runs").exists());
    core.shutdown_drain().unwrap();
}

/// Issue #46 / #104：Switch 1 的野生地点没有系统画面样本，按固定等待走，全部带标记。
#[test]
fn switch_1_places_run_as_unverified() {
    for (game, grass) in [("fr_nx", 74), ("lg_nx", 75)] {
        places_run_as_unverified(game, "Grass", grass);
        places_run_as_unverified(game, "Surfing", 45);
    }
}

#[test]
fn switch_1_fishing_places_run_as_unverified() {
    for game in ["fr_nx", "lg_nx"] {
        for category in ["OldRod", "GoodRod", "SuperRod"] {
            places_run_as_unverified(game, category, 45);
        }
    }
}

/// Issue #46 / #104：选了 Switch 1 时，定点和火红已实测的华蓝洞窟 1F 都能运行并带标记，只有缺精灵图的几个不能。
/// R.5：不能运行的在两个入口原因相同，全程不写手柄，也不建运行目录。
#[test]
fn switch_1_targets_run_except_for_missing_pictures() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    let presses = || request(&core, "logs.query", json!({"sources":["easycon"]}));
    let before = presses();
    let mut accepted = 0;
    let mut wanted = Vec::new();
    for (game, seed) in [("fr_nx", "7422"), ("lg_nx", "997D")] {
        for category in [
            "Fossil",
            "Gift",
            "GameCorner",
            "Stationary",
            "Legend",
            "Event",
            "Roaming",
        ] {
            for name in frlg_rng::planner::static_targets(game, category) {
                wanted.push(json!({
                    "game": game, "sid": 38448, "method": "Static 1", "category": category,
                    "location": "", "pokemon": name, "minAdvances": 3000,
                    "directMode": true, "directSeed": seed, "directAdvances": 25296,
                }));
            }
        }
    }
    assert_eq!(wanted.len(), 2 * 27);
    // `golbat` 就是英文火红、Switch 1 的华蓝洞窟 1F 草丛。
    wanted.push(golbat());
    for request_ in wanted {
        for gift in [false, true] {
            let run = json!({"request": request_, "options": {"mysteryGiftEnabled": gift}});
            let reply = request(&core, "frlg.eligibility", run.clone());
            let event = request_["category"] == "Event";
            let missing = match (&request_["pokemon"], &request_["game"]) {
                (name, _) if name == "Ho-Oh" => "Ho-Oh",
                (name, game) if name == "Deoxys" && game == "lg_nx" => "防御形态",
                _ if gift && !event => GIFT_SAVE,
                _ => {
                    assert_eq!(reply, unverified(), "{request_}");
                    accepted += 1;
                    continue;
                }
            };
            assert_eq!(reply["canRun"], false, "{reply}");
            assert_eq!(reply["code"], "PROJECT_FAILED", "{reply}");
            let reason = reply["reason"].as_str().unwrap();
            assert!(reason.contains(missing), "{request_} {reason}");
            let error = core.request("frlg.run", run).expect_err("不能运行");
            assert_eq!(error.code.as_deref(), Some("PROJECT_FAILED"));
            assert_eq!(error.message, reason);
        }
    }
    // 没开神秘礼物的 27 + 27 + 1 个去掉三个缺图的，开过的只剩洛奇亚两次和火红的代欧奇希斯。
    assert_eq!(accepted, 55 - 3 + 3);
    assert_eq!(presses(), before, "被拒的启动不能写手柄");
    assert!(!dir.0.join("frlg").join("native-runs").exists());
    core.shutdown_drain().unwrap();
}

fn places_run_as_unverified(game: &str, category: &str, count: usize) {
    let (table, seed) = if game.starts_with("lg") {
        ("lg", "997D")
    } else {
        ("fr", "7422")
    };
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    let presses = || request(&core, "logs.query", json!({"sources":["easycon"]}));
    let before = presses();
    let options = request(&core, "frlg.options", json!({}));
    let mut accepted = 0;
    for row in options["wild"][table].as_array().unwrap() {
        let location = row["location"].as_str().unwrap();
        // 这几处另有不能运行的原因，或已有实测站位，不带标记。
        if row["category"] != category
            || location.starts_with("Safari Zone")
            || category == "Grass"
                && (table == "fr" && location == "Cerulean Cave 1F"
                    || location.contains("Tanoby Ruins"))
        {
            continue;
        }
        let species = row["species"][0].as_u64().unwrap() as usize;
        let mut wanted = golbat();
        wanted["game"] = json!(game);
        wanted["directSeed"] = json!(seed);
        wanted["category"] = json!(category);
        wanted["location"] = json!(location);
        wanted["pokemon"] = options["species"][species].clone();
        let plan = request(&core, "frlg.plan", json!({"request": wanted}));
        let run = json!({"request": wanted, "planId": plan["planId"]});
        runs_unless_gifted(&core, run, location);
        accepted += 1;
    }
    assert_eq!(accepted, count);
    assert_eq!(presses(), before, "被拒的启动不能写手柄");
    assert!(!dir.0.join("frlg").join("native-runs").exists());
    core.shutdown_drain().unwrap();
}

/// Issue #43 / #104：两个版本、两种主机的狩猎地带能运行并带标记。R.5：北区和西区的草丛要上水，
/// 资格检查和启动都在第一次按键之前以同一原因拒绝。冲浪不在路线表里。
#[test]
fn safari_targets_run_as_unverified_except_across_water() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    let presses = || request(&core, "logs.query", json!({"sources":["easycon"]}));
    let before = presses();
    let options = request(&core, "frlg.options", json!({}));
    let reason = "上水途中遇到野生宝可梦时，可能在判闪之前误投一球，须先实机量出抓捕菜单出现的时间";
    let (mut accepted, mut refused) = (0, 0);
    for (table, game, seed) in [
        ("fr", "fr_nx2", "7422"),
        ("lg", "lg_nx2", "997D"),
        ("fr", "fr_nx", "7422"),
        ("lg", "lg_nx", "997D"),
    ] {
        for row in options["wild"][table].as_array().unwrap() {
            let location = row["location"].as_str().unwrap();
            let category = row["category"].as_str().unwrap();
            if !location.starts_with("Safari Zone") || category == "Surfing" {
                continue;
            }
            let species = row["species"][0].as_u64().unwrap() as usize;
            let mut wanted = golbat();
            wanted["game"] = json!(game);
            wanted["directSeed"] = json!(seed);
            wanted["category"] = json!(category);
            wanted["location"] = json!(location);
            wanted["pokemon"] = options["species"][species].clone();
            let plan = request(&core, "frlg.plan", json!({"request": wanted}));
            let run = json!({"request": wanted, "planId": plan["planId"]});
            if category != "Grass" || !["Safari Zone North", "Safari Zone West"].contains(&location)
            {
                runs_unless_gifted(&core, run, location);
                accepted += 1;
                continue;
            }
            assert_eq!(
                request(&core, "frlg.eligibility", run.clone()),
                json!({"canRun": false, "code": "PROJECT_FAILED", "reason": reason}),
                "{game} {category} {location}"
            );
            let error = core.request("frlg.run", run).expect_err(location);
            let wire = serde_json::to_value(&error).unwrap();
            assert_eq!(wire["code"], "PROJECT_FAILED", "{location} {wire}");
            assert_eq!(wire["message"], json!(reason), "{location}");
            refused += 1;
        }
    }
    assert_eq!((accepted, refused), (56, 8));
    assert_eq!(presses(), before, "被拒的启动不能写手柄");
    assert!(!dir.0.join("frlg").join("native-runs").exists());
    core.shutdown_drain().unwrap();
}

/// 没开神秘礼物时能运行并带标记。R.5：开启过的在两个入口以同一原因拒绝。
fn runs_unless_gifted(core: &CoreGateway, mut run: Value, location: &str) {
    assert_eq!(
        request(core, "frlg.eligibility", run.clone()),
        unverified(),
        "{location}"
    );
    run["options"] = json!({"mysteryGiftEnabled": true});
    assert_eq!(
        request(core, "frlg.eligibility", run.clone()),
        json!({"canRun": false, "code": "PROJECT_FAILED", "reason": GIFT_SAVE}),
        "{location}"
    );
    let error = core.request("frlg.run", run).expect_err(location);
    let wire = serde_json::to_value(&error).unwrap();
    assert_eq!(wire["code"], "PROJECT_FAILED", "{location} {wire}");
    assert_eq!(wire["message"], GIFT_SAVE, "{location}");
}

/// Issue #41 / #104：三种钓竿的站位都没有实机确认，能运行并带标记。
#[test]
fn fishing_places_without_a_standing_run_as_unverified() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    let presses = || request(&core, "logs.query", json!({"sources":["easycon"]}));
    let before = presses();
    let options = request(&core, "frlg.options", json!({}));
    let mut accepted = 0;
    for row in options["wild"]["fr"].as_array().unwrap() {
        let location = row["location"].as_str().unwrap();
        let category = row["category"].as_str().unwrap();
        if !category.ends_with("Rod") || location.starts_with("Safari Zone") {
            continue;
        }
        let species = row["species"][0].as_u64().unwrap() as usize;
        let mut wanted = golbat();
        wanted["game"] = json!("fr_nx2");
        wanted["category"] = json!(category);
        wanted["location"] = json!(location);
        wanted["pokemon"] = options["species"][species].clone();
        let plan = request(&core, "frlg.plan", json!({"request": wanted}));
        let run = json!({"request": wanted, "planId": plan["planId"]});
        runs_unless_gifted(&core, run, location);
        accepted += 1;
    }
    assert_eq!(accepted, 135);
    assert_eq!(presses(), before, "被拒的启动不能写手柄");
    assert!(!dir.0.join("frlg").join("native-runs").exists());
    core.shutdown_drain().unwrap();
}

/// FR-09：运行按方案编号取用搜索结果，清单里的目标个体与页面所见一致；条件改动或编号失效时拒绝。
#[test]
fn runs_use_the_searched_plan_by_id() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    let native_golbat = json!({
        "game": "fr_nx2", "tid": 0, "sid": 38448, "method": "All Wild Methods",
        "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
        "minAdvances": 3000, "maxAdvances": 100000,
    });
    let plan = request(&core, "frlg.plan", json!({"request": native_golbat}));
    let id = plan["planId"].as_u64().unwrap();
    let mut changed = native_golbat.clone();
    changed["sid"] = json!(38449);
    assert_eq!(
        error_code(&core, "frlg.run", json!({"request": changed, "planId": id})),
        "PLAN_STALE"
    );
    assert_eq!(
        error_code(
            &core,
            "frlg.run",
            json!({"request": native_golbat, "planId": id + 99})
        ),
        "PLAN_EXPIRED"
    );
    let rx = core.subscribe_events();
    connect_video_with_frame(&core);
    let started = request(
        &core,
        "frlg.run",
        json!({"request": native_golbat, "planId": id}),
    );
    request(&core, "scripts.stop", json!({}));
    wait_for(&rx, |event| {
        event["type"] == "script.state"
            && (event["state"]["status"] == "idle" || event["state"]["status"] == "error")
    });
    let project = PathBuf::from(started["project"].as_str().unwrap());
    let saved_plan: Value =
        serde_json::from_str(&fs::read_to_string(project.join("plan.json")).unwrap()).unwrap();
    for (field, value) in [
        ("pid", plan["target"]["pid"].clone()),
        ("ivs", plan["target"]["ivs"].clone()),
        ("target_seed", plan["target"]["target_seed"].clone()),
    ] {
        // FR-45：键名写错时两边都是 null，断言形同虚设；先确认搜索结果里真有这一项。
        assert!(!value.is_null(), "{field}");
        assert_eq!(saved_plan["target"][field], value, "{field}");
    }
    assert_eq!(saved_plan["initial_seed"], plan["initial_seed"]);
    assert_eq!(started["plan"]["target"], plan["target"]);
    core.shutdown_drain().unwrap();
}

/// #36 / #104：四个英文版本都搜得出方案，方案带着编号，拿去检查时能运行，未验证标记与目标清单相同。
#[test]
fn every_english_version_runs_and_agrees_with_the_target_list() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();
    for (game, marked) in [
        ("fr_nx2", false),
        ("lg_nx2", true),
        ("fr_nx", true),
        ("lg_nx", true),
    ] {
        let groups = request(&core, "frlg.targets", json!({"game": game}));
        for (method, category, location, pokemon) in [
            ("Static 1", "Legend", "", "Mewtwo"),
            ("All Wild Methods", "Grass", "Cerulean Cave 1F", "Golbat"),
        ] {
            let wanted = json!({
                "game": game, "tid": 1, "sid": 2, "method": method, "category": category,
                "location": location, "pokemon": pokemon, "minAdvances": 3000,
            });
            let plan = request(&core, "frlg.plan", json!({"request": wanted}));
            let checked = json!({"request": wanted, "planId": plan["planId"]});
            let reply = request(&core, "frlg.eligibility", checked);
            assert_eq!(reply["canRun"], true, "{game} {pokemon} {reply}");
            // 定点都没有实机记录，草丛只有火红 Switch 2 的有。
            let mark = (marked || category == "Legend").then(|| json!(true));
            let mut listed = groups.as_array().unwrap().iter();
            let group = listed.find(|g| {
                let names = g["pokemon"].as_array().unwrap();
                (&g["category"], &g["location"]) == (&json!(category), &json!(location))
                    && names.contains(&json!(pokemon))
            });
            let group = group.unwrap();
            assert_eq!(group["reason"], reply["reason"]);
            assert_eq!(reply.get("unverified"), mark.as_ref(), "{game}");
            assert_eq!(group.get("unverified"), mark.as_ref(), "{game}");
        }
    }
}

/// #36：旧设置没有声音来源，读出来仍缺这一项，等于没有选，读取不写盘。改别的选项时
/// 按默认值补成空串，含义仍是没有选。改选时只动这一项，
/// 保存失败时原件逐字节不变。
#[test]
fn old_settings_have_no_sound_source_and_saving_one_keeps_everything_else() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();
    let path = dir.0.join("frlg").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // 移除脚本入口之前的版本写的设置。
    let old = json!({
        "packageDir": "D:/2.0", "entry": "formal",
        "options": {"debugLogOutput": 0, "recordShinyVideo": true, "paralysis": true},
        "saves": {"active": "1", "saves": [{"id": "1", "name": "火红", "game": "fr_nx2", "tid": 1, "sid": 2}]},
    });
    fs::write(&path, old.to_string()).unwrap();
    let settings = || request(&core, "frlg.settings", json!({}));
    assert_eq!(settings(), old);
    assert_eq!(fs::read(&path).unwrap(), old.to_string().as_bytes());
    let save = |patch: Value| json!({"settings": {"options": patch}});
    request(
        &core,
        "frlg.saveSettings",
        save(json!({"debugLogOutput": 1})),
    );
    assert_eq!(settings()["options"]["soundDevice"], "");
    fs::write(&path, old.to_string()).unwrap();

    request(
        &core,
        "frlg.saveSettings",
        save(json!({"soundDevice": "{mic}"})),
    );
    let mut wanted = old.clone();
    wanted["options"]["soundDevice"] = json!("{mic}");
    wanted["options"]["mysteryGiftEnabled"] = json!(false);
    assert_eq!(settings(), wanted);

    let bytes = fs::read(&path).unwrap();
    for bad in [json!(null), json!(["{mic}"]), json!("x".repeat(70_000))] {
        let code = error_code(
            &core,
            "frlg.saveSettings",
            save(json!({"soundDevice": bad})),
        );
        assert_eq!(code, "INVALID_PAYLOAD");
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    request(&core, "frlg.saveSettings", save(json!({"soundDevice": ""})));
    wanted["options"]["soundDevice"] = json!("");
    assert_eq!(settings(), wanted);
}

/// FR-06 / CFG.1–4：原件损坏、重复字段或类型错误时，读取和保存都拒绝，原件逐字节不变；
/// 保存只改请求里的已知字段，其他字段（含未知扩展）原样保留；并发保存串行合并，不留临时文件。
#[test]
fn settings_saves_merge_by_field_and_never_overwrite_a_broken_original() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();
    let path = dir.0.join("frlg").join("settings.json");
    request(
        &core,
        "frlg.saveSettings",
        json!({"settings": {"options": {
            "debugLogOutput": 0, "recordShinyVideo": true, "soundDevice": "{mic}"
        }}}),
    );
    // 原件带未知扩展字段：保存另一项后保留。
    let mut original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    original["future"] = json!({"nested": [1, {"x": null}]});
    fs::write(&path, original.to_string()).unwrap();
    request(
        &core,
        "frlg.saveSettings",
        json!({"settings": {"options": {"mysteryGiftEnabled": true}}}),
    );
    let saved = request(&core, "frlg.settings", json!({}));
    assert_eq!(saved["options"]["debugLogOutput"], 0);
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    assert_eq!(saved["options"]["mysteryGiftEnabled"], true);
    assert_eq!(saved["options"]["soundDevice"], "{mic}");
    assert_eq!(saved["future"], json!({"nested": [1, {"x": null}]}));

    let broken: [&[u8]; 7] = [
        b"{\"options\":",
        b"[1,2]",
        b"{\"options\":{},\"options\":{}}",
        b"{\"request\":{\"sid\":1,\"sid\":2}}",
        b"{\"options\":1}",
        b"{\"request\":[\"fr_nx\"]}",
        b"{\"options\":{\"recordShinyVideo\":\"yes\"}}",
    ];
    for bytes in broken {
        fs::write(&path, bytes).unwrap();
        assert_eq!(
            error_code(&core, "frlg.settings", json!({})),
            "CONFIG_INVALID",
            "{}",
            String::from_utf8_lossy(bytes)
        );
        for patch in [json!({}), json!({"options": {"recordShinyVideo": false}})] {
            assert_eq!(
                error_code(&core, "frlg.saveSettings", json!({"settings": patch})),
                "CONFIG_INVALID",
                "{}",
                String::from_utf8_lossy(bytes)
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    // 请求本身无效：未知字段、已删除脚本字段、null、类型错误都拒绝，原件不变。
    fs::write(&path, b"{\"options\":{\"debugLogOutput\":1}}").unwrap();
    for patch in [
        json!({"unknown": 1}),
        json!({"packageDir": "D:/2.0"}),
        json!({"entry": "formal"}),
        json!({"supervision": true}),
        json!({"options": null}),
        json!({"request": {"game": "fr_nx", "extra": 1}}),
        json!({"options": {"debugLogOutput": "full"}}),
    ] {
        assert_eq!(
            error_code(&core, "frlg.saveSettings", json!({"settings": patch})),
            "INVALID_PAYLOAD",
            "{patch}"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            b"{\"options\":{\"debugLogOutput\":1}}"
        );
    }

    // FR-21：对象字段只改提交的子字段，合并后整体校验。空对象不改动任何子字段。
    fs::write(&path, b"{}").unwrap();
    request(
        &core,
        "frlg.saveSettings",
        json!({"settings": {
            "request": {"game": "lg_nx2", "sid": 38448, "minAdvances": 3000},
            "options": {"recordShinyVideo": true, "debugLogOutput": 0},
        }}),
    );
    for patch in [
        json!({"request": {"tid": 17}, "options": {"mysteryGiftEnabled": true}}),
        json!({"request": {}, "options": {}}),
    ] {
        request(&core, "frlg.saveSettings", json!({"settings": patch}));
        let saved = request(&core, "frlg.settings", json!({}));
        let (request_, options) = (&saved["request"], &saved["options"]);
        assert_eq!(
            (
                &request_["game"],
                &request_["sid"],
                &request_["minAdvances"],
                &request_["tid"]
            ),
            (&json!("lg_nx2"), &json!(38448), &json!(3000), &json!(17)),
            "{patch}"
        );
        assert_eq!(
            (
                &options["recordShinyVideo"],
                &options["debugLogOutput"],
                &options["mysteryGiftEnabled"]
            ),
            (&json!(true), &json!(0), &json!(true)),
            "{patch}"
        );
    }
    // 违反取值范围或提交已移除字段时整次拒绝，原件逐字节不变。
    let before = fs::read(&path).unwrap();
    for patch in [
        json!({"options": {"debugLogOutput": 2}}),
        json!({"options": {"nxModel": 3}}),
        json!({"options": {"framParityScheme": 1}}),
        json!({"request": {"sid": 65536}}),
        json!({"request": {"ivMin": [0]}}),
        json!({"request": {"ivMax": [31, 31, 31, 31, 31, 32]}}),
        json!({"request": {"seedMode": 10}}),
        json!({"options": {"recordShinyVideo": false}, "request": {"tid": -1}}),
    ] {
        assert_eq!(
            error_code(&core, "frlg.saveSettings", json!({"settings": patch})),
            "INVALID_PAYLOAD",
            "{patch}"
        );
        assert_eq!(fs::read(&path).unwrap(), before, "{patch}");
    }

    // 并发保存不同字段：全部合并进最终文件，目录里只剩设置文件。
    std::thread::scope(|scope| {
        for index in 0..8 {
            let core = &core;
            scope.spawn(move || {
                let patch = match index % 3 {
                    0 => json!({"request": {"tid": 100 + index}}),
                    1 => json!({"options": {"debugLogOutput": 1}}),
                    _ => json!({"options": {"recordShinyVideo": true}}),
                };
                request(core, "frlg.saveSettings", json!({"settings": patch}));
            });
        }
    });
    let saved = request(&core, "frlg.settings", json!({}));
    assert!(saved["request"]["tid"].as_u64().unwrap() >= 100);
    assert_eq!(saved["options"]["debugLogOutput"], 1);
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    let files: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files, ["settings.json"]);
    core.shutdown_drain().unwrap();
}

/// FR-10：叶绿英文 Switch、超梦、TID 0 / SID 257、0–100000 帧，自动搜索得到 AF80 / 1249，
/// FR-83：跳过无法映射的 AF80 / 1249，自动选择与手选模式 2 相同的路线。
#[test]
fn fr83_automatic_mode_skips_unmappable_routes() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();
    let mewtwo = json!({"game":"lg_nx","tid":0,"sid":257,"method":"Static 1","category":"Legend",
        "pokemon":"Mewtwo","minAdvances":0,"maxAdvances":100000});
    let automatic = request(&core, "frlg.plan", json!({"request": mewtwo}));
    assert_eq!(automatic["seedMode"], 2);
    assert_eq!(automatic["initial_seed"]["seed"], "9F12");
    assert_eq!(automatic["initial_seed"]["advances"], 46493);
    let mut manual = mewtwo.clone();
    manual["seedMode"] = json!(2);
    let plan = request(&core, "frlg.plan", json!({"request": manual}));
    assert_eq!(
        (
            &plan["initial_seed"]["seed"],
            &plan["initial_seed"]["advances"]
        ),
        (&json!("9F12"), &json!(46493))
    );
    assert_eq!(plan["seedMode"], 2);
    core.shutdown_drain().unwrap();
}

/// FR-11 / FR-12：方案带出能否运行与原因；日版只开放搜索；闪光筛选给出原版的四项。
#[test]
fn plans_report_run_support_and_hidden_options_never_reach_the_script() {
    let dir = Temp::new();
    let mut options = GatewayOptions::new(&dir.0, dir.0.join("scripts"));
    options.synthetic.enabled = true;
    let core = CoreGateway::new(options).unwrap();
    let catalog = request(&core, "frlg.options", json!({}));
    assert_eq!(
        catalog["shinyFilters"],
        json!(["Any", "Star", "Square", "Star/Square"])
    );
    assert_eq!(catalog["abilities"][42], json!(["Inner Focus"]));
    assert_eq!(catalog["abilityZh"]["Inner Focus"], "精神力");
    assert!(catalog.get("captureSpecies").is_none());
    assert!(catalog.get("entries").is_none());

    let support =
        |req: Value| request(&core, "frlg.plan", json!({"request": req}))["runSupport"].clone();
    assert_eq!(support(golbat()), json!({"canRun": true, "reason": null}));
    let starter = json!({"game":"fr_nx","sid":38448,"method":"Static 1","category":"Starter",
        "pokemon":"Charmander","minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296});
    assert_eq!(support(starter), json!({"canRun": true, "reason": null}));
    let japanese = json!({"game":"fr_jpn_nx","sid":38448,"method":"Static 1","category":"Starter",
        "pokemon":"Bulbasaur","minAdvances":3000,"maxAdvances":100000});
    let jp_plan = request(&core, "frlg.plan", json!({"request": japanese.clone()}));
    let jp = jp_plan["runSupport"].clone();
    assert_eq!(jp["canRun"], false);
    assert!(
        jp["reason"]
            .as_str()
            .unwrap()
            .contains("日版目前只支持搜索")
    );

    request(
        &core,
        "devices.connectEasyCon",
        json!({"port":VIRTUAL_EASYCON_PORT}),
    );
    request(
        &core,
        "devices.connectVideo",
        json!({"api":"auto", "device":SYNTHETIC_VIDEO_ID}),
    );
    assert_eq!(
        error_code(
            &core,
            "frlg.run",
            json!({"request": japanese, "planId": jp_plan["planId"]})
        ),
        "ROUTE_UNSUPPORTED"
    );
    core.shutdown_drain().unwrap();
}

/// FR-38：界面提交的设置与 `frlg.*` 命令统一校验未知键、具名对象与取值范围；
/// 空设置局部保存搜索条件时以界面缺省的最小帧 3000 为底；原件里新版本或旧版写入的未知扩展字段可读且保留。
#[test]
fn settings_and_commands_validate_nested_keys_enums_and_ranges() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();
    let path = dir.0.join("frlg").join("settings.json");

    // 空设置只提交 TID：最小帧取界面缺省 3000，而不是 API 缺省 0。
    request(
        &core,
        "frlg.saveSettings",
        json!({"settings": {"request": {"tid": 1}}}),
    );
    assert_eq!(
        request(&core, "frlg.settings", json!({}))["request"]["minAdvances"],
        3000
    );

    let before = fs::read(&path).unwrap();
    for patch in [
        json!({"request": {"game": "ruby"}}),
        json!({"request": {"method": "Fishing"}}),
        json!({"request": {"shiny": "Rainbow"}}),
        json!({"request": {"nature": "Brave!"}}),
        json!({"request": {"gender": "X"}}),
        json!({"request": {"hiddenType": "Sound"}}),
        json!({"request": {"directSeed": "GGGG"}}),
        json!({"request": {"directSeed": "10000"}}),
        json!({"request": {"directAdvances": -1}}),
        json!({"request": {"directMode": true}}),
        json!({"request": {"maxIvCombinations": 25_000_001}}),
        json!({"options": {"debugLogOutput": 9}}),
        json!({"options": {"partyEmptySlots": 9}}),
        json!({"options": {"japaneseStarter": true}}),
    ] {
        assert_eq!(
            error_code(&core, "frlg.saveSettings", json!({"settings": patch})),
            "INVALID_PAYLOAD",
            "{patch}"
        );
        assert_eq!(fs::read(&path).unwrap(), before, "{patch}");
    }

    // 原件里本版不认识的嵌套字段：读取不报错，保存其他子字段时原样保留（CFG.4）。
    let mut original: Value = serde_json::from_slice(&before).unwrap();
    original["options"] = json!({
        "recordShinyVideo": false,
        "future": {"x": 1},
        "reverseExpansion": {"layers": 1, "seedTolerances": [1, 2, 3], "frameHalfWidths": [4, 5, 6], "future": true},
    });
    original["request"]["future"] = json!("v2");
    fs::write(&path, original.to_string()).unwrap();
    let read = request(&core, "frlg.settings", json!({}));
    assert_eq!(read["options"]["future"], json!({"x": 1}));
    request(
        &core,
        "frlg.saveSettings",
        json!({"settings": {"options": {"recordShinyVideo": true}, "request": {"tid": 2}}}),
    );
    let saved = request(&core, "frlg.settings", json!({}));
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    assert_eq!(saved["options"]["future"], json!({"x": 1}));
    assert_eq!(saved["options"]["reverseExpansion"]["future"], true);
    assert_eq!(
        saved["options"]["reverseExpansion"]["frameHalfWidths"],
        json!([4, 5, 6])
    );
    assert_eq!(saved["request"]["future"], "v2");
    assert_eq!(saved["request"]["tid"], 2);

    // 命令：按位置写的结构体、子对象未知键与非文字 entry 都拒绝。
    let mut golbat = golbat();
    golbat["directMode"] = json!(true);
    golbat["directSeed"] = json!("7422");
    golbat["directAdvances"] = json!(25296);
    let command = |patch: Value| {
        let mut command = json!({"request": golbat.clone(), "options": {}});
        for (key, value) in patch.as_object().unwrap() {
            command[key] = value.clone();
        }
        command
    };
    for name in ["frlg.eligibility", "frlg.run"] {
        for patch in [
            json!({"entry": {"timeline": null}}),
            json!({"request": ["fr_nx", 0, 38448]}),
            json!({"options": [false, true]}),
            json!({"options": {"unknownOption": 1}}),
            json!({"options": {"falseSwipe": true}}),
        ] {
            assert_eq!(
                error_code(&core, name, command(patch.clone())),
                "INVALID_PAYLOAD",
                "{name} {patch}"
            );
        }
    }
    let mut extra = golbat.clone();
    extra["unknownKey"] = json!(1);
    assert_eq!(
        error_code(&core, "frlg.plan", json!({"request": extra})),
        "INVALID_PAYLOAD"
    );
    assert_eq!(
        error_code(&core, "frlg.plan", json!({"request": ["fr_nx"]})),
        "INVALID_PAYLOAD"
    );

    // validate()：特性名不属于该物种、直接指定的野生遭遇不存在，都在规划时拒绝。
    let mut wrong = golbat.clone();
    wrong["ability"] = json!("Levitate");
    assert_eq!(
        error_code(&core, "frlg.plan", json!({"request": wrong})),
        "INVALID_REQUEST"
    );
    let mut ability = golbat.clone();
    ability["ability"] = json!(" Inner Focus ");
    request(&core, "frlg.plan", json!({"request": ability}));
    for (location, category) in [
        ("x\n$出闪录像 = 1", "Grass"),
        ("Cerulean Cave 1F", "Surfing"),
        ("Pallet Town", "Grass"),
    ] {
        let mut wild = golbat.clone();
        wild["location"] = json!(location);
        wild["category"] = json!(category);
        assert_eq!(
            error_code(&core, "frlg.plan", json!({"request": wild})),
            "INVALID_REQUEST",
            "{location} {category}"
        );
    }
}

/// FR-54：关闭指定模式后，`frlg.plan` 与 `frlg.saveSettings` 共用同一份直连草稿校验。
/// 已填写的非法 `directSeed` 或负数 `directAdvances` 在自动模式下同样被一致拒绝，避免“搜索运行成功但保存失败”。
#[test]
fn fr54_plan_and_save_share_direct_draft_validation_when_direct_mode_is_off() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();
    let base = json!({
        "game": "fr_nx", "tid": 0, "sid": 368, "method": "Static 1", "category": "Legend",
        "pokemon": "Mewtwo", "minAdvances": 3000, "maxAdvances": 100000, "directMode": false,
    });
    for (patch, want_msg) in [
        (json!({"directSeed": "ZZ"}), "指定 Seed 必须是十六进制数"),
        (
            json!({"directSeed": "10000"}),
            "指定 Seed 必须在 0000-FFFF 范围内",
        ),
        (json!({"directAdvances": -1}), "指定消耗帧必须为非负整数"),
    ] {
        let mut req = base.clone();
        for (k, v) in patch.as_object().unwrap() {
            req[k] = v.clone();
        }
        let plan_err = serde_json::to_value(
            core.request("frlg.plan", json!({"request": req}))
                .expect_err("plan 应拒绝非法直连草稿"),
        )
        .unwrap();
        let save_err = serde_json::to_value(
            core.request("frlg.saveSettings", json!({"settings": {"request": req}}))
                .expect_err("saveSettings 应拒绝非法直连草稿"),
        )
        .unwrap();
        assert!(
            plan_err["message"].as_str().unwrap().contains(want_msg),
            "{patch}: {plan_err}"
        );
        assert!(
            save_err["message"].as_str().unwrap().contains(want_msg),
            "{patch}: {save_err}"
        );
    }
    // 有效或留空的草稿在自动模式下两入口均放行。
    for patch in [
        json!({"directSeed": null, "directAdvances": null}),
        json!({"directSeed": "", "directAdvances": null}),
        json!({"directSeed": "7422", "directAdvances": 25296}),
    ] {
        let mut req = base.clone();
        for (k, v) in patch.as_object().unwrap() {
            req[k] = v.clone();
        }
        request(&core, "frlg.plan", json!({"request": req}));
        request(
            &core,
            "frlg.saveSettings",
            json!({"settings": {"request": req}}),
        );
    }
    core.shutdown_drain().unwrap();
}

/// FR-64：灯火山红宝石之路两层楼梯的规划结果与入库的 0.0.3 遭遇表数据逐槽一致
/// （无错位、不产出超上限 Lv.44 小拳石）。
#[test]
fn fr64_mt_ember_stairs_plan_and_real_package_encounters_align() {
    let dir = Temp::new();
    let core = CoreGateway::new(GatewayOptions::new(&dir.0, dir.0.join("scripts"))).unwrap();

    // 1. 评审复现参数：fr_nx，All Wild Methods，Grass，Geodude，TID/SID=0，Any，3000..=100000。
    let query = |location: &str| {
        json!({
            "game": "fr_nx", "tid": 0, "sid": 0, "method": "All Wild Methods",
            "category": "Grass", "location": location, "pokemon": "Geodude",
            "shiny": "Any", "minAdvances": 3000, "maxAdvances": 100000
        })
    };
    let b1f_plan = request(
        &core,
        "frlg.plan",
        json!({"request": query("Mt Ember Ruby Path B1F")}),
    );
    let b1f_stairs_plan = request(
        &core,
        "frlg.plan",
        json!({"request": query("Mt Ember Ruby Path B1F Stairs")}),
    );
    let b1f_lvl = b1f_stairs_plan["target"]["level"].as_u64().unwrap();
    assert!(
        b1f_lvl <= 42,
        "B1F Stairs 整表最高等级应为 42，实际规划为 Lv.{b1f_lvl}: {b1f_stairs_plan}"
    );
    assert_eq!(b1f_stairs_plan["target"], b1f_plan["target"]);
    assert_eq!(b1f_stairs_plan["initial_seed"], b1f_plan["initial_seed"]);

    let b2f_plan = request(
        &core,
        "frlg.plan",
        json!({"request": query("Mt Ember Ruby Path B2F")}),
    );
    let b2f_stairs_plan = request(
        &core,
        "frlg.plan",
        json!({"request": query("Mt Ember Ruby Path B2F Stairs")}),
    );
    assert_eq!(b2f_stairs_plan["target"], b2f_plan["target"]);
    assert_eq!(b2f_stairs_plan["initial_seed"], b2f_plan["initial_seed"]);

    // 2. 直接读取入库的 0.0.3 遭遇表数据（原 10 号库地点码与 26 号库打包槽位），离线对拍火红/叶绿全部 12+5 槽位。
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/frlg-encounters-0.0.3.json")).unwrap();
    let loc_code = |zh_name: &str| -> u32 {
        fixture["location_codes"][zh_name]
            .as_u64()
            .unwrap_or_else(|| panic!("遭遇表数据缺少地点码 {zh_name}")) as u32
    };
    let b1f_code = loc_code("灯火山（红宝石之路）B1F");
    let b1f_stairs_code = loc_code("灯火山（红宝石之路）B1F楼梯");
    let b2f_code = loc_code("灯火山（红宝石之路）B2F");
    let b2f_stairs_code = loc_code("灯火山（红宝石之路）B2F楼梯");
    assert_eq!((b1f_code, b1f_stairs_code), (111, 111));
    assert_eq!((b2f_code, b2f_stairs_code), (112, 112));
    let keys: Vec<u32> = fixture["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect();
    let packed: Vec<u32> = fixture["packed_slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect();
    for (game, game_code) in [("fr_nx", 1u32), ("lg_nx", 2u32)] {
        for (category, method_code, expected_slots) in
            [("Grass", 101u32, 12usize), ("RockSmash", 103u32, 5usize)]
        {
            for (location, loc_code) in [
                ("Mt Ember Ruby Path B1F", b1f_code),
                ("Mt Ember Ruby Path B1F Stairs", b1f_stairs_code),
                ("Mt Ember Ruby Path B2F", b2f_code),
                ("Mt Ember Ruby Path B2F Stairs", b2f_stairs_code),
            ] {
                let key = (game_code * 256 + method_code) * 256 + loc_code;
                let table_idx = keys.iter().position(|&k| k == key).unwrap_or_else(|| {
                    panic!("0.0.3 缺少遇敌表键 {key} ({game} {category} {location})")
                });
                let rust_enc = frlg_rng::data::encounter(location, category, game).unwrap();
                assert_eq!(rust_enc.slots.len(), expected_slots);
                for (slot_idx, slot) in rust_enc.slots.iter().enumerate() {
                    let raw = packed[table_idx * 12 + slot_idx];
                    let ecs_species = (raw & 511) as u16;
                    let ecs_min = ((raw >> 9) & 127) as u8;
                    let ecs_max = (raw >> 16) as u8;
                    assert_eq!(
                        (slot.species, slot.min_level, slot.max_level),
                        (ecs_species, ecs_min, ecs_max),
                        "0.0.3 对拍不符：{game} {category} {location} slot {slot_idx}"
                    );
                }
            }
        }
    }
    core.shutdown_drain().unwrap();
}

/// Issue #10 P5：真实格式的旧设置（含全部已删除脚本字段与脚本入口）与旧方案目录可照常读取、
/// 不丢失其余设置、不删除用户目录中的旧文件；旧方案的脚本入口与显式脚本运行请求必须返回中文错误，
/// 不能悄悄改跑原生流程。
#[test]
fn legacy_settings_and_saved_script_plans_remain_readable_and_never_fallback_to_native() {
    let dir = Temp::new();
    let frlg_dir = dir.0.join("frlg");
    let legacy_run_dir = frlg_dir.join("runs").join("20261220-120000");
    fs::create_dir_all(&legacy_run_dir).unwrap();

    // 1. 写入真实格式的旧版用户目录文件：precalibration.json（schema 2）、images.frlg、runs/*/plan.json 与 main.ecs。
    let legacy_precal = json!({
        "schema": 2,
        "entries": {
            "fr_nx2|All Wild Methods|Grass|Cerulean Cave 1F|8": {
                "seed_ns1": 0,
                "seed_ns2": -3,
                "frame_ns1": 0,
                "frame_ns2": 12
            }
        }
    })
    .to_string();
    let legacy_images = b"FRLGIMG1-legacy-do-not-delete".to_vec();
    let legacy_main_ecs = b"# legacy script main.ecs\nWAIT 1000\n".to_vec();
    let legacy_plan_manifest = json!({
        "schema": "frlg-run-project/v1",
        "source": "D:/frlg-auto-rng/files",
        "template": "NS火叶全自动一键乱数2.0.ecs",
        "plan": {
            "request": {
                "game": "fr_nx2",
                "tid": 12345,
                "sid": 38448,
                "method": "All Wild Methods",
                "category": "Grass",
                "location": "Cerulean Cave 1F",
                "pokemon": "Golbat",
                "maxAdvances": 100000,
                "minAdvances": 3000,
                "ivMin": [0, 0, 0, 0, 0, 0],
                "ivMax": [31, 31, 31, 31, 31, 31],
                "shiny": "Star/Square",
                "nature": "Any",
                "gender": "Any",
                "ability": "Any",
                "hiddenType": "Any",
                "initialSeedResultCount": 10,
                "maxIvCombinations": 5000000,
                "seedMode": null,
                "directMode": true,
                "directSeed": "7422",
                "directAdvances": 25296,
                "dunsparceThreeSegment": false
            },
            "initial_seed": {
                "seed": "7422",
                "advances": 25296
            }
        },
        "user_values": {
            "游戏版本": 1,
            "麻痹": 1,
            "点到为止": 1,
            "出闪后继续抓捕": 1,
            "道具乱数模式": 0
        },
        "advanced_values": {
            "帧奇偶修正方案": 1,
            "非目标闪光停止": 1
        },
        "precalibration": {
            "enabled": true,
            "context_key": "fr_nx2|8",
            "frame_enabled": true
        },
        "runtime_overrides": {
            "non_target_shiny": {
                "policy": "non_target_shiny_v1",
                "routes": "wild",
                "origin": "application_authored"
            }
        }
    })
    .to_string();

    let precal_path = frlg_dir.join("precalibration.json");
    let images_path = frlg_dir.join("images.frlg");
    let old_plan_path = legacy_run_dir.join("plan.json");
    let old_main_path = legacy_run_dir.join("main.ecs");
    fs::write(&precal_path, &legacy_precal).unwrap();
    fs::write(&images_path, &legacy_images).unwrap();
    fs::write(&old_plan_path, &legacy_plan_manifest).unwrap();
    fs::write(&old_main_path, &legacy_main_ecs).unwrap();

    // 2. 写入真实格式的旧版 settings.json（含全部 18 项原选项、packageDir、entry、supervision、request 与 saves）。
    let make_legacy_settings = |entry_name: &str| {
        json!({
            "packageDir": "D:/frlg-auto-rng/files",
            "entry": entry_name,
            "supervision": true,
            "request": {
                "game": "fr_nx2",
                "tid": 12345,
                "sid": 38448,
                "method": "All Wild Methods",
                "category": "Grass",
                "location": "Cerulean Cave 1F",
                "pokemon": "Golbat",
                "maxAdvances": 100000,
                "minAdvances": 3000,
                "ivMin": [0, 0, 0, 0, 0, 0],
                "ivMax": [31, 31, 31, 31, 31, 31],
                "shiny": "Star/Square",
                "nature": "Any",
                "gender": "Any",
                "ability": "Any",
                "hiddenType": "Any",
                "initialSeedResultCount": 10,
                "maxIvCombinations": 5000000,
                "seedMode": null,
                "directMode": true,
                "directSeed": "7422",
                "directAdvances": 25296,
                "dunsparceThreeSegment": false
            },
            "options": {
                "nxModel": 2,
                "paralysis": true,
                "falseSwipe": true,
                "continueCaptureAfterShiny": true,
                "homeBufferAdaptiveThreshold": true,
                "seedStartupScheme": 1,
                "japaneseStarter": false,
                "seedCalibrationScheme": 0,
                "updatePrecalibration": true,
                "itemRngMode": true,
                "partyEmptySlots": 2,
                "debugLogOutput": 0,
                "frameParityScheme": 0,
                "mysteryGiftEnabled": true,
                "reverseExpansion": {
                    "layers": 3,
                    "seedTolerances": [20, 25, 30],
                    "frameHalfWidths": [500, 1000, 3000]
                },
                "togepiSeedReverseFrameHalfWidth": 1200,
                "recordShinyVideo": true,
                "stopOnNonTargetShiny": true
            },
            "saves": {
                "active": "main",
                "saves": [
                    {"id": "main", "name": "英文火红", "game": "fr_nx2", "tid": 12345, "sid": 38448}
                ]
            }
        })
    };

    let core = gateway_with_easycon(&dir);
    connect_video_with_frame(&core);

    let settings_path = frlg_dir.join("settings.json");
    for entry_name in ["formal", "timeline"] {
        fs::write(&settings_path, make_legacy_settings(entry_name).to_string()).unwrap();

        // 照常读取旧设置，不报错、不丢失其余设置，也不悄悄把脚本入口改写成原生。
        let loaded = request(&core, "frlg.settings", json!({}));
        assert_eq!(loaded["entry"], entry_name);
        assert_eq!(loaded["packageDir"], "D:/frlg-auto-rng/files");
        assert_eq!(loaded["supervision"], true);
        assert_eq!(loaded["request"]["game"], "fr_nx2");
        assert_eq!(loaded["request"]["sid"], 38448);
        assert_eq!(loaded["options"]["debugLogOutput"], 0);
        assert_eq!(loaded["options"]["mysteryGiftEnabled"], true);
        assert_eq!(loaded["options"]["recordShinyVideo"], true);
        assert_eq!(loaded["options"]["continueCaptureAfterShiny"], true);
        assert_eq!(loaded["saves"]["active"], "main");
        assert_eq!(loaded["saves"]["saves"][0]["tid"], 12345);

        // 更新保留选项后，其他保留设置与磁盘旧字段均不丢失。
        request(
            &core,
            "frlg.saveSettings",
            json!({"settings": {"options": {"recordShinyVideo": false}}}),
        );
        let after_save = request(&core, "frlg.settings", json!({}));
        assert_eq!(after_save["options"]["recordShinyVideo"], false);
        assert_eq!(after_save["options"]["debugLogOutput"], 0);
        assert_eq!(after_save["options"]["mysteryGiftEnabled"], true);
        assert_eq!(after_save["request"]["pokemon"], "Golbat");
        assert_eq!(after_save["saves"]["saves"][0]["name"], "英文火红");
        assert_eq!(after_save["entry"], entry_name);
        assert_eq!(after_save["options"]["falseSwipe"], true);

        // 读取旧方案的 request 仍可正常规划。
        let old_manifest: Value =
            serde_json::from_str(&fs::read_to_string(&old_plan_path).unwrap()).unwrap();
        assert_eq!(old_manifest["template"], "NS火叶全自动一键乱数2.0.ecs");
        let planned = request(
            &core,
            "frlg.plan",
            json!({"request": old_manifest["plan"]["request"]}),
        );
        assert_eq!(planned["initial_seed"]["seed"], "7422");
        assert_eq!(planned["initial_seed"]["advances"], 25296);

        // 把旧设置中保存的脚本入口原样提交到资格与运行，必须返回明确中文错误且零按键，不悄悄改跑原生。
        let script_req = json!({
            "packageDir": loaded["packageDir"],
            "entry": loaded["entry"],
            "supervision": loaded["supervision"],
            "request": loaded["request"],
            "planId": planned["planId"],
            "options": loaded["options"],
        });
        let elig = request(&core, "frlg.eligibility", script_req.clone());
        assert_eq!(elig["canRun"], false, "{elig}");
        assert_eq!(elig["code"], "ROUTE_UNSUPPORTED", "{elig}");
        assert!(
            elig["reason"]
                .as_str()
                .unwrap()
                .contains("已移除 2.0 脚本入口"),
            "{elig}"
        );
        let run_err = serde_json::to_value(
            core.request("frlg.run", script_req)
                .expect_err("旧脚本入口不得改跑原生流程"),
        )
        .unwrap();
        assert_eq!(run_err["code"], "ROUTE_UNSUPPORTED", "{run_err}");
        assert_eq!(run_err["message"], elig["reason"], "{run_err}");
    }

    // 3. 枚举所有显式脚本入口变体：一律返回明确中文错误、零按键、不建原生运行目录。
    let native_req = json!({
        "game": "fr_nx2",
        "tid": 12345,
        "sid": 38448,
        "method": "All Wild Methods",
        "category": "Grass",
        "location": "Cerulean Cave 1F",
        "pokemon": "Golbat",
        "minAdvances": 3000,
        "directMode": true,
        "directSeed": "7422",
        "directAdvances": 25296,
    });
    for payload in [
        json!({"entry": "formal", "request": native_req, "options": {}}),
        json!({"entry": "timeline", "request": native_req, "options": {}}),
        json!({"nativeCalibration": false, "request": native_req, "options": {}}),
        json!({"supervision": true, "request": native_req, "options": {}}),
        json!({"packageDir": "D:/2.0", "request": native_req, "options": {}}),
    ] {
        let elig = request(&core, "frlg.eligibility", payload.clone());
        assert_eq!(elig["canRun"], false, "{payload}: {elig}");
        assert_eq!(elig["code"], "ROUTE_UNSUPPORTED", "{payload}: {elig}");
        assert!(
            elig["reason"].as_str().unwrap().contains("不再"),
            "{payload}: {elig}"
        );
        let run_err = serde_json::to_value(
            core.request("frlg.run", payload.clone())
                .expect_err("显式脚本入口必须拒绝"),
        )
        .unwrap();
        assert_eq!(run_err["code"], "ROUTE_UNSUPPORTED", "{payload}: {run_err}");
        assert_eq!(run_err["message"], elig["reason"], "{payload}: {run_err}");
    }

    // 4. 拍板第 7 条移除的脚本专用功能开关提交给运行或资格时必须拒绝，不得静默忽略。
    for removed_opt in [
        json!({"continueCaptureAfterShiny": true}),
        json!({"paralysis": true}),
        json!({"falseSwipe": true}),
        json!({"itemRngMode": true}),
        json!({"stopOnNonTargetShiny": false}),
    ] {
        for cmd in ["frlg.eligibility", "frlg.run"] {
            assert_eq!(
                error_code(
                    &core,
                    cmd,
                    json!({"request": native_req, "options": removed_opt})
                ),
                "INVALID_PAYLOAD",
                "{cmd} {removed_opt}"
            );
        }
    }

    // 截至目前所有脚本入口均被拒绝，未产生任何非归中按键，也未创建任何原生运行目录。
    let native_runs = frlg_dir.join("native-runs");
    assert!(!native_runs.exists());
    let logs = request(&core, "logs.query", json!({"sources": ["easycon"]}));
    assert!(
        logs.as_array().unwrap().iter().all(|row| row["text"]
            .as_str()
            .unwrap_or("")
            .ends_with("00 00 01 08 04 02 01 80")),
        "{logs}"
    );

    // 5. 正向对照：纯原生请求照常通过资格并可启动，且用户目录中的旧文件一个不删。
    let ok_elig = request(
        &core,
        "frlg.eligibility",
        json!({"request": native_req, "options": {"recordShinyVideo": true, "debugLogOutput": 1}}),
    );
    assert_eq!(ok_elig, json!({"canRun": true, "reason": null}));
    let rx = core.subscribe_events();
    let started = request(
        &core,
        "frlg.run",
        json!({"request": native_req, "options": {"recordShinyVideo": true, "debugLogOutput": 1}}),
    );
    assert!(started["project"].as_str().is_some());
    request(&core, "scripts.stop", json!({}));
    wait_for(&rx, |event| {
        event["type"] == "script.state"
            && (event["state"]["status"] == "idle" || event["state"]["status"] == "error")
    });

    // 用户目录里的旧文件逐字节保持不变。
    assert_eq!(fs::read_to_string(&precal_path).unwrap(), legacy_precal);
    assert_eq!(fs::read(&images_path).unwrap(), legacy_images);
    assert_eq!(
        fs::read_to_string(&old_plan_path).unwrap(),
        legacy_plan_manifest
    );
    assert_eq!(fs::read(&old_main_path).unwrap(), legacy_main_ecs);
    core.shutdown_drain().unwrap();
}

/// CFG.4：旧脚本字段已不参与解释，磁盘上即使类型不对也不能让整份设置读不出来；
/// 保存其他项时逐个原样保留，不改写也不丢弃。
#[test]
fn legacy_script_fields_with_wrong_types_are_readable_and_kept_on_save() {
    let dir = Temp::new();
    let core = gateway_with_easycon(&dir);
    let path = dir.0.join("frlg").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let odd = [
        json!(null),
        json!(1),
        json!("other"),
        json!("yes"),
        json!([1]),
        json!({"a": 1}),
    ];
    // 首项是原始反例，其后让每个旧字段轮流取到各种类型。
    let cases = std::iter::once([json!(1), json!("other"), json!("yes")])
        .chain((0..odd.len()).map(|i| [0, 1, 2].map(|k| odd[(i + k) % odd.len()].clone())));
    for [package, entry, paralysis] in cases {
        let original = json!({
            "packageDir": package,
            "entry": entry,
            "supervision": entry,
            "request": golbat(),
            "options": {"paralysis": paralysis, "recordShinyVideo": false},
        });
        fs::write(&path, original.to_string()).unwrap();
        assert_eq!(request(&core, "frlg.settings", json!({})), original);
        request(
            &core,
            "frlg.saveSettings",
            json!({"settings": {"options": {"recordShinyVideo": true}}}),
        );
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for key in ["packageDir", "entry", "supervision", "request"] {
            assert_eq!(saved[key], original[key], "{key}: {original}");
        }
        assert_eq!(saved["options"]["paralysis"], paralysis, "{original}");
        assert_eq!(saved["options"]["recordShinyVideo"], true, "{original}");
    }
    core.shutdown_drain().unwrap();
}
