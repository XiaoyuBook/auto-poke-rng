//! 从请求入口导出复现脚本，以及旧版本运行历史与诊断包的兼容。

use super::*;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn export(rig: &Rig, payload: Value) -> Result<Value, GatewayError> {
    rig.gateway.request("frlg.exportScript", payload)
}

/// SPEC-FRLG：正常结束、失败和手动停止的运行都留下按键记录，结束即可导出并在脚本页读到，
/// 缺省导出最近一轮。失败诊断自带同一份脚本。
#[test]
fn every_ending_leaves_a_script_the_editor_can_open() {
    let rig = Rig::new("export-endings", Some(None));
    let runs = rig.dir.join("frlg").join("native-runs");
    for (index, (ending, said)) in [
        ("完成", "正常结束"),
        ("故障", "未找到菜单"),
        ("停止", "手动停止"),
    ]
    .into_iter()
    .enumerate()
    {
        *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new({
            let gateway = rig.gateway.clone();
            move |flow| {
                flow.tap(frlg_automation::flow::Key::A, 0)?;
                match ending {
                    "故障" => return Err("未找到菜单".into()),
                    "停止" => gateway.stop_current_run(),
                    _ => {}
                }
                Ok(())
            }
        }));
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        let run = (1000 + index).to_string();
        let dir = runs.join(&run);
        fs::create_dir_all(&dir).unwrap();
        let ticket = rig.gateway.admit_checked().unwrap();
        let hooks = FrlgRunHooks {
            initialization: init,
        };
        ticket.start(native::blocked_launch(&dir), hooks).unwrap();
        rig.wait_idle();

        let made = export(&rig, json!({})).unwrap();
        assert_eq!((&made["run"], &made["round"]), (&json!(run), &json!(0)));
        let path = made["path"].as_str().unwrap();
        let listed = rig.gateway.request("scripts.list", json!({})).unwrap();
        assert!(
            listed.as_array().unwrap().iter().any(|f| f["path"] == path),
            "{listed}"
        );
        let opened = rig
            .gateway
            .request("scripts.read", json!({"path":path}))
            .unwrap();
        let text = opened["text"].as_str().unwrap();
        assert!(text.contains(&format!("结束：{said}")), "{text}");
        let keys: Vec<_> = text.lines().filter(|line| line.starts_with("A ")).collect();
        assert_eq!(keys, ["A DOWN", "A UP"], "{text}");
        if ending == "故障" {
            let file = rig
                .gateway
                .request("frlg.exportDiagnostics", json!({}))
                .unwrap();
            let file = rig.dir.join("logs").join(file["file"].as_str().unwrap());
            let report: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            assert_eq!(report["replay"], json!({"round":0, "script":text}));
            let inputs: Vec<_> = report["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|event| event.get("input"))
                .collect();
            assert_eq!(
                inputs,
                [&json!({"key":"A", "pressed":true}), &json!("归中")]
            );
        }
        // 重复导出沿用同一份，玩家改过的脚本不被覆盖。
        assert_eq!(export(&rig, json!({})).unwrap()["path"], path);
        rig.gateway
            .request("scripts.save", json!({"path":path, "text":"# 我的改动"}))
            .unwrap();
        let again = export(&rig, json!({"run":run, "round":0})).unwrap();
        assert_ne!(again["path"], path);
        let kept = rig
            .gateway
            .request("scripts.read", json!({"path":path}))
            .unwrap();
        assert_eq!(kept["text"], "# 我的改动");
    }
}

/// 没有按键记录的旧运行照常列出，只是不能导出；较新的旧格式运行不挡住默认导出。旧诊断包原样导出。
#[test]
fn old_history_and_diagnostics_still_open() {
    let rig = Rig::new("export-legacy", None);
    assert_eq!(
        rig.gateway.request("frlg.runs", json!({})).unwrap(),
        json!([])
    );
    let code = |payload| {
        let error = serde_json::to_value(export(&rig, payload).unwrap_err()).unwrap();
        (error["code"].clone(), error["message"].to_string())
    };
    assert!(code(json!({})).1.contains("暂无可导出的运行"));

    let runs = rig.dir.join("frlg").join("native-runs");
    write(&runs.join("2000/plan.json"), "{}");
    write(&runs.join("2000/result.json"), "{}");
    write(&runs.join("2000/rounds/7/result.json"), "{}");
    write(&runs.join("2001/verification.json"), "{}");
    write(&runs.join("用户的笔记/result.json"), "{}");
    let (_, reason) = code(json!({}));
    assert!(reason.contains("旧版本的运行没有按键记录"), "{reason}");

    let keys = |round: u64| {
        json!({"version":1, "round":round, "plan":null, "timing":null, "result":null,
            "ended":"正常结束", "keys":[
                {"ms":10, "writtenMs":11, "key":"A", "pressed":true},
                {"ms":60, "writtenMs":62, "key":"A", "pressed":false}]})
        .to_string()
    };
    write(&runs.join("1999/keys-0.json"), &keys(0));
    write(&runs.join("1999/rounds/12/keys-12.json"), &keys(12));
    let old = |round| {
        json!({"round":round, "recorded":false,
        "reason":"旧版本的运行没有按键记录，不能导出"})
    };
    let new = |round| json!({"round":round, "recorded":true});
    assert_eq!(
        rig.gateway.request("frlg.runs", json!({})).unwrap(),
        json!([
            {"run":"1999", "rounds":[new(0), new(12)]},
            {"run":"2000", "rounds":[old(1), old(7)]},
            {"run":"2001", "rounds":[old(2)]},
        ])
    );
    let made = export(&rig, json!({})).unwrap();
    assert_eq!((&made["run"], &made["round"]), (&json!("1999"), &json!(12)));
    let first = export(&rig, json!({"run":"1999", "round":0})).unwrap();
    assert_eq!(first["round"], 0);
    let text = rig
        .gateway
        .request("scripts.read", json!({"path":first["path"]}))
        .unwrap();
    assert!(
        text["text"]
            .as_str()
            .unwrap()
            .ends_with("A DOWN\nWAIT 51\nA UP\n")
    );

    assert!(code(json!({"run":"2000", "round":1})).1.contains("旧版本"));
    assert!(
        code(json!({"run":"1999", "round":3}))
            .1
            .contains("已被清理")
    );
    // 编号不在历史里就拒绝，不会拼成路径。
    assert!(
        code(json!({"run":"../native-runs/1999"}))
            .1
            .contains("已被清理")
    );
    assert_eq!(code(json!({"round":0})).0, "INVALID_PAYLOAD");
    write(
        &runs.join("2002/keys-0.json"),
        &keys(0).replace("\"version\":1", "\"version\":9"),
    );
    let (code_name, reason) = code(json!({"run":"2002"}));
    assert_eq!(code_name, "SCRIPT_EXPORT_FAILED");
    assert!(reason.contains("其他版本"), "{reason}");
    // 最近几份损坏、来自其他版本或没有按键时，缺省导出退到上一份可用的。
    write(&runs.join("2003/keys-0.json"), "{");
    let mut empty: Value = serde_json::from_str(&keys(0)).unwrap();
    empty["keys"] = json!([]);
    write(&runs.join("2004/keys-0.json"), &empty.to_string());
    assert_eq!(export(&rig, json!({})).unwrap()["path"], made["path"]);
    assert!(
        code(json!({"run":"2003", "round":0}))
            .1
            .contains("无法读取")
    );
    assert!(code(json!({"run":"2004"})).1.contains("没有发出按键"));

    let report =
        r#"{"version":1,"events":[{"ms":1,"input":"Button { key: \"A\", pressed: true }"}]}"#;
    write(&rig.dir.join("frlg/failures/frlg-failure-5.json"), report);
    let file = rig
        .gateway
        .request("frlg.exportDiagnostics", json!({}))
        .unwrap();
    let file = rig.dir.join("logs").join(file["file"].as_str().unwrap());
    assert_eq!(fs::read_to_string(file).unwrap(), report);
}

/// 没有按键记录的三种情形各报各的原因：还在进行、保存失败、旧版本。列表与导出的说法一致。
#[test]
fn a_missing_record_names_the_actual_reason() {
    let rig = Rig::new("export-reasons", None);
    let runs = rig.dir.join("frlg").join("native-runs");
    for run in ["3000", "3001"] {
        write(&runs.join(run).join("result.json"), "{}");
        write(&runs.join(run).join("rounds/2/result.json"), "{}");
    }
    CoreGateway::mark_recorded(&runs.join("3001")).unwrap();
    *rig.gateway.frlg.recording.lock().unwrap() = Some((runs.join("3001"), 2));
    let listed = rig.gateway.request("frlg.runs", json!({})).unwrap();
    for (run, name, round, said) in [
        (0, "3000", 1, "旧版本"),
        (0, "3000", 2, "旧版本"),
        (1, "3001", 1, "保存失败"),
        (1, "3001", 2, "还在进行"),
    ] {
        let row = &listed[run]["rounds"][round - 1];
        assert_eq!(
            (&row["round"], &row["recorded"]),
            (&json!(round), &json!(false))
        );
        let reason = row["reason"].as_str().unwrap();
        assert!(reason.contains(said), "{run} {round} {reason}");
        let error = export(&rig, json!({"run":name, "round":round})).unwrap_err();
        assert_eq!(error.message, reason);
    }
}

/// SPEC-LOCK：最后一轮在手柄归中、动作租约释放之后才写盘，慢盘不会推迟松开按键。
/// 完整启动的运行目录带有按键标记，运行结束后不再算进行中。
#[test]
fn the_last_round_is_written_after_the_controller_is_released() {
    let rig = Rig::new("export-order", Some(None));
    for ending in ["完成", "故障", "停止"] {
        *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new({
            let gateway = rig.gateway.clone();
            move |flow| {
                flow.tap(frlg_automation::flow::Key::A, 0)?;
                match ending {
                    "故障" => return Err("未找到菜单".into()),
                    "停止" => gateway.stop_current_run(),
                    _ => {}
                }
                Ok(())
            }
        }));
        let (sent, seen) = std::sync::mpsc::channel();
        *rig.gateway.frlg.record_hook.lock().unwrap() = Some(Box::new(move |gateway| {
            let output = gateway.controller.output();
            let recording = gateway.frlg.recording.lock().unwrap().clone();
            sent.send((output.lease_active, output.report, recording.map(|r| r.1)))
                .unwrap();
        }));
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        rig.start_native(init).unwrap();
        rig.wait_idle();
        assert_eq!(
            seen.try_recv().unwrap(),
            (false, controller_port::SwitchReport::NEUTRAL, Some(0)),
            "{ending}"
        );
        assert!(
            rig.gateway.frlg.recording.lock().unwrap().is_none(),
            "{ending}"
        );
    }
}
