use super::*;

/// FR-42：系统时间回拨后新目录的时间戳更小，清理也不能删掉正在运行的工程；性质：任意已有目录与任意新目录，
/// 清理后新目录仍在、总数不超过上限，留下的旧目录是名字最新的那几个，非本模块的目录不动。
#[test]
fn fr42_pruning_keeps_the_current_run_even_after_the_clock_goes_back() {
    let root = std::env::temp_dir().join(format!("frlg-prune-{}", std::process::id()));
    let mut seed = 0x2545_f491_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for trial in 0..200 {
        let runs = root.join(trial.to_string());
        fs::create_dir_all(runs.join("用户的笔记")).unwrap();
        // 最小反例（第 0 次）：已有 3 个旧目录时时间回拨，新目录名比它们都小。
        let (mut names, current): (Vec<String>, _) = if trial == 0 {
            (
                vec!["9001".into(), "9002".into(), "9003".into()],
                runs.join("5"),
            )
        } else {
            let old = (next() % 6) as usize;
            let names = (0..old)
                .map(|_| format!("{}", 9_000 + next() % 100))
                .collect();
            (names, runs.join(format!("{}-1", next() % 9_200)))
        };
        names.sort();
        names.dedup();
        for name in &names {
            fs::create_dir_all(runs.join(name)).unwrap();
        }
        fs::create_dir_all(&current).unwrap();
        prune_runs(&runs, 3, &current);
        assert!(current.is_dir(), "{trial}: 正在运行的工程被删");
        assert!(runs.join("用户的笔记").is_dir());
        let mut others: Vec<_> = names
            .iter()
            .filter(|name| runs.join(name) != current)
            .map(|name| (run_dir_order(name).unwrap(), name.clone()))
            .collect();
        others.sort();
        let kept = others.len().min(2);
        for (index, (_, name)) in others.iter().enumerate() {
            assert_eq!(
                runs.join(name).is_dir(),
                index >= others.len() - kept,
                "{trial}: {name}"
            );
        }
    }
    let _ = fs::remove_dir_all(root);
}

// FRLG-01 / Issue #10 P2 & P5：原生校准直接使用内置图库，全新空目录或残留旧文件均不影响准入与启动；
// 明确指定已删除的脚本入口与冲突模式在首个按键前明确拒绝，单轮/复测/连续三种原生模式均可正常启停。
#[test]
fn native_calibration_uses_embedded_images_without_import() {
    let rig = Rig::new("native-images", Some(None));
    // SPEC-LOCK: 以连接成功后的归中基线为准，校验所有资格检查与被拒绝路径零新增串口写入。
    let writes = serial_writes(&rig);
    let command = json!({
        "request":{
            "game":"fr_nx2","sid":38448,"method":"All Wild Methods",
            "category":"Grass","location":"Cerulean Cave 1F","pokemon":"Golbat",
            "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
        },
        "options":{"debugLogOutput":1,"recordShinyVideo":true}
    });
    let dir = rig.gateway.frlg_dir();
    let legacy_library = dir.join("images.frlg");
    // 即使没有外部脚本包、没有导入过 images.frlg 或磁盘残留损坏旧文件，内置图库都直接就绪且不删旧文件。
    for data in [None, Some(b"".as_slice()), Some(b"broken".as_slice())] {
        if let Some(bytes) = data {
            fs::create_dir_all(&dir).unwrap();
            fs::write(&legacy_library, bytes).unwrap();
        }
        let eligibility = rig
            .gateway
            .request("frlg.eligibility", command.clone())
            .unwrap();
        assert_eq!(eligibility["canRun"], true, "{eligibility}");
        assert_eq!(serial_writes(&rig), writes);
        assert_eq!(rig.gateway.frlg_busy(), None);
        assert!(!dir.join("native-runs").exists());
    }
    assert_eq!(fs::read(&legacy_library).unwrap(), b"broken");

    // 已删除的脚本命令返回未知命令。
    assert!(
        rig.gateway
            .request("frlg.importImages", json!({"packageDir": "D:/2.0"}))
            .is_err()
    );
    assert!(
        rig.gateway
            .request("frlg.package", json!({"packageDir": "D:/2.0"}))
            .is_err()
    );

    // 明确指定已移除的脚本入口、脚本包或标签故障保护必须返回清楚的中文错误，不能悄悄改跑原生流程。
    for (field, value) in [
        ("entry", json!("formal")),
        ("entry", json!("timeline")),
        ("nativeCalibration", json!(false)),
        ("supervision", json!(true)),
        ("packageDir", json!("D:/2.0")),
    ] {
        let mut script_req = command.clone();
        script_req[field] = value;
        let failed = rig
            .gateway
            .request("frlg.eligibility", script_req.clone())
            .unwrap();
        assert_eq!(failed["canRun"], false, "{failed}");
        assert_eq!(failed["code"], "ROUTE_UNSUPPORTED", "{failed}");
        assert!(
            failed["reason"]
                .as_str()
                .is_some_and(|r| r.contains("脚本")),
            "{failed}"
        );
        let run_err = rig.gateway.request("frlg.run", script_req).unwrap_err();
        assert_eq!(run_err.code.as_deref(), Some("ROUTE_UNSUPPORTED"));
        assert!(run_err.message.contains("脚本"), "{run_err:?}");
        assert_eq!(serial_writes(&rig), writes);
    }

    // FRLG-01：复测一次与连续校准互斥，冲突组合在首个游戏键前拒绝。
    for verify in [false, true] {
        for continuous in [false, true] {
            let mut trial = command.clone();
            trial["verifyCalibration"] = json!(verify);
            trial["continuousCalibration"] = json!(continuous);
            let result = rig
                .gateway
                .request("frlg.eligibility", trial.clone())
                .unwrap();
            if !(verify && continuous) {
                assert_eq!(result["canRun"], true, "{trial}");
            } else {
                assert_eq!(result["code"], "ROUTE_UNSUPPORTED", "{trial}");
                let failure = rig.gateway.request("frlg.run", trial).unwrap_err();
                assert_eq!(failure.code.as_deref(), Some("ROUTE_UNSUPPORTED"));
            }
            assert_eq!(serial_writes(&rig), writes);
        }
    }
    // R.5 / Issue #10 P2：凤王（250）在 native::prepare 与网关入口均于首个控制器输入前明确拒绝。
    let mut ho_oh = command.clone();
    ho_oh["request"] = json!({
        "game":"fr_nx2","sid":38448,"method":"Static 1",
        "category":"Event","location":"","pokemon":"Ho-Oh",
        "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
    });
    let ho_oh_elig = rig
        .gateway
        .request("frlg.eligibility", ho_oh.clone())
        .unwrap();
    assert_eq!(ho_oh_elig["canRun"], false, "{ho_oh_elig}");
    assert_eq!(ho_oh_elig["code"], "PROJECT_FAILED", "{ho_oh_elig}");
    assert!(
        ho_oh_elig["reason"]
            .as_str()
            .is_some_and(|r| r.contains("Ho-Oh") && r.contains("250")),
        "{ho_oh_elig}"
    );
    let ho_oh_run = rig.gateway.request("frlg.run", ho_oh).unwrap_err();
    assert_eq!(ho_oh_run.code.as_deref(), Some("PROJECT_FAILED"));
    assert!(ho_oh_run.message.contains("Ho-Oh") && ho_oh_run.message.contains("250"));
    assert_eq!(serial_writes(&rig), writes);

    // #39：火红的 13 个领取类定点都能通过资格检查，其他方法在按键前拒绝。
    // #104：同一目标在 Switch 1 上能运行，标为未经实机验证。标记只在未验证的路线上出现。
    for (category, names) in [
        ("Fossil", &["Omanyte", "Kabuto", "Aerodactyl"][..]),
        (
            "Gift",
            &["Hitmonlee", "Hitmonchan", "Magikarp", "Lapras", "Eevee"],
        ),
        (
            "GameCorner",
            &["Abra", "Clefairy", "Dratini", "Scyther", "Porygon"],
        ),
    ] {
        for name in names {
            let ask = |edit: Option<(&str, &str)>| {
                let mut gift = command.clone();
                gift["request"] = json!({
                    "game":"fr_nx2","sid":38448,"method":"Static 1",
                    "category":category,"location":"","pokemon":name,
                    "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
                });
                if let Some((key, value)) = edit {
                    gift["request"][key] = json!(value);
                }
                rig.gateway.request("frlg.eligibility", gift).unwrap()
            };
            assert_eq!(
                ask(None),
                json!({"canRun":true,"reason":null,"unverified":true}),
                "{name}"
            );
            assert_eq!(ask(Some(("method", "Static 4")))["canRun"], false, "{name}");
            assert_eq!(
                ask(Some(("game", "fr_nx"))),
                json!({"canRun":true,"reason":null,"unverified":true}),
                "{name}"
            );
        }
    }
    assert_eq!(serial_writes(&rig), writes);
    // #104：游走三兽、波克比、御三家、洛奇亚和代欧奇希斯都能运行并带标记。开启过神秘礼物的存档
    // 只有后两个能用，其余在两个入口给出同一原因，手柄没有动作。
    let menu = "存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面";
    for (category, name) in [
        ("Roaming", "Raikou"),
        ("Roaming", "Entei"),
        ("Roaming", "Suicune"),
        ("Gift", "Togepi"),
        ("Starter", "Bulbasaur"),
        ("Starter", "Charmander"),
        ("Starter", "Squirtle"),
        ("Event", "Lugia"),
        ("Event", "Deoxys"),
    ] {
        for gift in [false, true] {
            let mut asked = command.clone();
            asked["request"] = json!({
                "game":"fr_nx2","sid":38448,"method":"Static 1",
                "category":category,"location":"","pokemon":name,
                "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
            });
            asked["options"] = json!({"mysteryGiftEnabled": gift});
            let ask = rig.gateway.request("frlg.eligibility", asked.clone());
            let reply = ask.unwrap();
            if !gift || category == "Event" {
                assert_eq!(
                    reply,
                    json!({"canRun":true,"reason":null,"unverified":true})
                );
                continue;
            }
            assert_eq!(reply["reason"], menu, "{reply}");
            let error = rig.gateway.request("frlg.run", asked).unwrap_err();
            assert_eq!(error.code.as_deref(), Some("PROJECT_FAILED"));
            assert_eq!(error.message, menu);
            assert_eq!(serial_writes(&rig), writes);
        }
    }
    // R.5 / #104：叶绿的代欧奇希斯认不出普通还是闪光，两个入口给出同一原因，改设置也不能运行。
    for gift in [false, true] {
        let mut blocked = command.clone();
        blocked["request"] = json!({
            "game":"lg_nx2","sid":38448,"method":"Static 1",
            "category":"Event","location":"","pokemon":"Deoxys",
            "minAdvances":3000,"directMode":true,"directSeed":"997D","directAdvances":25296
        });
        blocked["options"] = json!({"mysteryGiftEnabled": gift});
        let reply = rig
            .gateway
            .request("frlg.eligibility", blocked.clone())
            .unwrap();
        assert_eq!(reply["canRun"], false, "{reply}");
        assert_eq!(reply["code"], "PROJECT_FAILED", "{reply}");
        assert_eq!(reply.get("unverified"), None, "{reply}");
        let forme = "缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取";
        assert_eq!(reply["reason"], forme);
        let error = rig.gateway.request("frlg.run", blocked).unwrap_err();
        assert_eq!(error.message, forme);
        assert_eq!(serial_writes(&rig), writes);
    }
    // #104：未验证的路线照常启动，日志写明未经验证，叶绿另写没有核对版本。已验证的不多写一行。
    for (game, seed, notes) in [
        ("fr_nx2", "7422", vec![]),
        ("fr_nx", "7422", vec!["未经实机验证"]),
        ("lg_nx2", "997D", vec!["未经实机验证", "未核对游戏版本"]),
    ] {
        let before = rig.trail().len();
        let mut trial = command.clone();
        trial["request"]["game"] = json!(game);
        trial["request"]["directSeed"] = json!(seed);
        let result = rig.gateway.request("frlg.run", trial).unwrap();
        let mark = (!notes.is_empty()).then_some(&Value::Bool(true));
        assert_eq!(result.get("unverified"), mark, "{game}");
        // 没有启动回执的窗口从运行态得到同一个标记，停下以后不再带着。
        let state = || rig.gateway.script_snapshot_event()["state"].clone();
        assert_eq!(state().get("unverified"), mark, "{game}");
        let trail = rig.trail();
        for note in ["未经实机验证", "未核对游戏版本"] {
            let said = trail[before..].iter().filter(|text| text.contains(note));
            assert_eq!(
                said.count(),
                usize::from(notes.contains(&note)),
                "{game} {note}"
            );
        }
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
        assert_eq!(state().get("unverified"), None, "{game}");
        assert_eq!(rig.presses(), 0, "{game}");
    }

    // 零外部脚本包、零导入快照下直接启动并停止原生单轮 / 复测一次 / 连续三种模式。
    for option in [
        None,
        Some("verifyCalibration"),
        Some("continuousCalibration"),
    ] {
        let mut trial = command.clone();
        // SPEC-FRLG：选没选声音来源都照常启动，日志写明用什么判闪。空白等于没有选。
        let device = option.map_or(" ", |_| "{mic}");
        trial["options"]["soundDevice"] = json!(device);
        if let Some(key) = option {
            trial[key] = json!(true);
        }
        let check = rig
            .gateway
            .request("frlg.eligibility", trial.clone())
            .unwrap();
        assert_eq!(check["canRun"], true, "{check}");
        let result = rig.gateway.request("frlg.run", trial).unwrap();
        let out = Path::new(result["project"].as_str().unwrap());
        assert!(out.join("plan.json").is_file());
        assert!(!out.join("main.ecs").exists());
        // SPEC-FRLG：启动时写明会保存按键，之后缺记录才能与旧版本区分。
        assert!(out.join("keys.json").is_file());
        let judged = match option {
            None => "没有选声音来源，只用画面判闪",
            Some(_) => "同时用画面和声音判闪",
        };
        let trail = rig.trail();
        let said = trail.iter().rfind(|text| text.contains("判闪")).unwrap();
        assert_eq!(said, judged);
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
        assert_eq!(rig.presses(), 0);
        assert_eq!(rig.gateway.frlg_busy(), None);
    }
}

/// FR-50：方法 14 全透明模板（空遮罩）、越界区域与过大模板在原生识图校验时拒绝并指出标签；
/// 仅含一个 alpha=1 的像素通过边界检查；内置全部方法 14 标签均满足非空遮罩与区域约束。
#[test]
fn fr50_empty_alpha_mask_is_rejected_and_single_opaque_pixel_is_accepted() {
    let make_label = |name: &str, method: i32, area: [i32; 4]| ecs_assets::ImageLabel {
        name: name.into(),
        search_method: method,
        image_base64: String::new(),
        range_x: area[0],
        range_y: area[1],
        range_width: area[2],
        range_height: area[3],
        target_x: area[0],
        target_y: area[1],
        target_width: area[2],
        target_height: area[3],
        extra: Default::default(),
    };
    let encode = |bytes: [u8; 64]| -> Vec<u8> {
        let image = vision_ops::pixel::RgbaImage::new(4, 4, bytes.to_vec()).unwrap();
        vision_ops::pixel::encode_png(&image).unwrap()
    };
    let empty = [0u8; 64];
    let mut one = [0u8; 64];
    one[3] = 1;
    let label = make_label("042_大嘴蝠_闪", 14, [0, 0, 4, 4]);

    // 反例 1：全透明模板必须拒绝并指出标签名与原因。
    let err = check_label_bytes("042_大嘴蝠_闪", &label, Some(&encode(empty))).unwrap_err();
    assert!(
        err.contains("042_大嘴蝠_闪") && err.contains("不透明像素"),
        "{err}"
    );
    // 边界：仅 1 个 alpha=1 的像素视为有效模板。
    assert!(check_label_bytes("042_大嘴蝠_闪", &label, Some(&encode(one))).is_ok());

    // 反例 2：模板大于搜索范围、区域超出 1920×1080 画面均拒绝。
    let too_small = make_label("042_大嘴蝠_闪", 14, [0, 0, 3, 4]);
    let err = check_label_bytes("042_大嘴蝠_闪", &too_small, Some(&encode(one))).unwrap_err();
    assert!(err.contains("模板大于搜索范围"), "{err}");
    let out_of_bounds = make_label("042_大嘴蝠_闪", 14, [1917, 0, 4, 4]);
    assert!(check_label_bytes("042_大嘴蝠_闪", &out_of_bounds, Some(&encode(one))).is_err());

    // 全部内置方法 14 标签均通过同一区域与不透明像素校验。
    let mut checked = 0usize;
    for item in frlg_automation::builtin_images::builtin_labels() {
        if item.method != 14 {
            continue;
        }
        let lbl = make_label(item.name, item.method, item.area);
        let tpl = check_label_bytes(item.name, &lbl, Some(item.bytes))
            .unwrap_or_else(|e| panic!("内置标签 {} 校验失败：{e}", item.name))
            .expect("方法 14 应返回图像模板");
        assert!(vision_ops::image_label::has_opaque_mask_pixel(&tpl));
        checked += 1;
    }
    assert_eq!(checked, 276);
}
