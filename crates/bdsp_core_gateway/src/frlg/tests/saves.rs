use super::settings::{SAVE_LIMIT, SAVE_NAME_MAX};
use super::*;

/// 存档列表整体替换并去除首尾空白；无效列表整次拒绝、原件不变；其他设置字段不受影响。
#[test]
fn frlg_saves_replace_whole_list_and_reject_invalid_without_writing() {
    let rig = Rig::new("frlg-saves", None);
    let save = |settings: Value| {
        rig.gateway
            .request("frlg.saveSettings", json!({"settings": settings}))
    };
    let entry = |id: &str, name: &str, game: &str| json!({"id": id, "name": name, "game": game, "tid": 12345, "sid": 54321});
    save(json!({"options": {"recordShinyVideo": true}})).unwrap();
    save(json!({"saves": {"active": " b ", "saves": [entry("a", " 火红 ", "fr_nx"), entry(" b", "叶绿日版", "lg_jpn_nx2")]}})).unwrap();
    let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    assert_eq!(saved["saves"]["active"], "b");
    assert_eq!(saved["saves"]["saves"][0]["name"], "火红");
    assert_eq!(saved["saves"]["saves"][1]["id"], "b");
    assert_eq!(saved["saves"]["saves"][1]["game"], "lg_jpn_nx2");
    // 整体替换：只剩一个存档。
    save(json!({"saves": {"active": "a", "saves": [entry("a", "火红", "fr_nx")]}})).unwrap();
    let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
    assert_eq!(saved["saves"]["saves"].as_array().unwrap().len(), 1);

    let long = "长".repeat(SAVE_NAME_MAX + 1);
    let invalid = [
        json!({"active": "a", "saves": []}),
        json!({"active": "a", "saves": (0..=SAVE_LIMIT).map(|i| entry(&i.to_string(), "x", "fr_nx")).collect::<Vec<_>>()}),
        json!({"active": "x", "saves": [entry("a", "火红", "fr_nx")]}),
        json!({"active": "a", "saves": [entry("a", "火红", "emerald")]}),
        json!({"active": "a", "saves": [entry("a", "  ", "fr_nx")]}),
        json!({"active": "a", "saves": [entry("a", &long, "fr_nx")]}),
        json!({"active": "a", "saves": [entry("a", "1", "fr_nx"), entry(" a ", "2", "lg_nx")]}),
        json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 65536, "sid": 0}]}),
        json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 1.5, "sid": 0}]}),
        json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 1}]}),
        json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 1, "sid": 2, "extra": 1}]}),
        json!({"active": "a", "saves": [["a", "火红", "fr_nx", 1, 2]]}),
        json!({"active": "a", "saves": [entry("a", "火红", "fr_nx")], "extra": 1}),
        json!({"saves": [entry("a", "火红", "fr_nx")]}),
        json!([1]),
        Value::Null,
    ];
    for bad in invalid {
        let error = save(json!({"saves": bad.clone(), "options": {"recordShinyVideo": false}}))
            .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("INVALID_PAYLOAD"), "{bad}");
        let after = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(
            after["saves"]["saves"].as_array().unwrap().len(),
            1,
            "{bad}"
        );
        assert_eq!(after["options"]["recordShinyVideo"], true, "{bad}");
    }
}

/// 磁盘原件中存档条目的未知字段（更新版本写入）不妨碍读取，也不会因保存其他字段而丢失（CFG.4）。
#[test]
fn frlg_saves_on_disk_tolerate_unknown_entry_fields() {
    let rig = Rig::new("frlg-saves-disk", None);
    let path = rig.dir.join("frlg").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({"saves": {"active": "a", "future": 1, "saves": [
            {"id": "a", "name": "火红", "game": "fr_nx", "tid": 1, "sid": 2, "color": "red"}
        ]}})
        .to_string(),
    )
    .unwrap();
    rig.gateway
        .request(
            "frlg.saveSettings",
            json!({"settings": {"options": {"recordShinyVideo": true}}}),
        )
        .unwrap();
    let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
    assert_eq!(saved["saves"]["saves"][0]["color"], "red");
    assert_eq!(saved["saves"]["future"], 1);
    assert_eq!(saved["options"]["recordShinyVideo"], true);
}

/// FR-52：更新 options 中保留字段时保留原件里的未知扩展与历史脚本字段；相邻字段互不覆盖。
#[test]
fn fr52_nested_options_merge_preserves_unknown_fields_and_honors_explicit_null() {
    let rig = Rig::new("fr52", None);
    let path = rig.dir.join("frlg").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({
            "options": {
                "recordShinyVideo": false,
                "debugLogOutput": 1,
                "future": {"keep": 1},
                "reverseExpansion": {
                    "layers": 1,
                    "seedTolerances": [1, 2, 3],
                    "frameHalfWidths": [4, 5, 6],
                    "future": true
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    // 更新保留选项 -> 未知扩展与历史字段原样保留。
    rig.gateway
        .request(
            "frlg.saveSettings",
            json!({"settings": {"options": {"recordShinyVideo": true}}}),
        )
        .unwrap();
    let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    assert_eq!(saved["options"]["debugLogOutput"], 1);
    assert_eq!(saved["options"]["reverseExpansion"]["layers"], 1);
    assert_eq!(saved["options"]["reverseExpansion"]["future"], true);
    assert_eq!(saved["options"]["future"], json!({"keep": 1}));
    // 更新相邻选项 -> 其余字段与扩展都不受影响。
    rig.gateway
        .request(
            "frlg.saveSettings",
            json!({"settings": {"options": {"mysteryGiftEnabled": true}}}),
        )
        .unwrap();
    let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    assert_eq!(saved["options"]["mysteryGiftEnabled"], true);
    assert_eq!(saved["options"]["future"], json!({"keep": 1}));
}

/// FR-60：磁盘旧设置残留 `japaneseStarter: true` 等历史脚本字段时，保存保留选项不被合并值锁死；
/// 玩家显式提交已移除字段仍会被拒绝，未知扩展字段保留。
#[test]
fn fr60_legacy_japanese_starter_does_not_block_unrelated_saves() {
    let rig = Rig::new("fr60", None);
    let path = rig.dir.join("frlg").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({
            "options": {
                "nxModel": 2,
                "japaneseStarter": true,
                "falseSwipe": false,
                "recordShinyVideo": false,
                "future": {"keep": 1}
            }
        })
        .to_string(),
    )
    .unwrap();
    rig.gateway
        .request(
            "frlg.saveSettings",
            json!({"settings": {"options": {"recordShinyVideo": true}}}),
        )
        .unwrap();
    let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
    assert_eq!(saved["options"]["recordShinyVideo"], true);
    assert_eq!(saved["options"]["future"], json!({"keep": 1}));
    // 客户端主动提交已移除字段仍被拒绝。
    let err = rig
        .gateway
        .request(
            "frlg.saveSettings",
            json!({"settings": {"options": {"japaneseStarter": true}}}),
        )
        .unwrap_err();
    assert_eq!(
        serde_json::to_value(&err).unwrap()["code"],
        "INVALID_PAYLOAD"
    );
}
