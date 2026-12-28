//! 标识符改变后的数据目录：旧目录只提示、不改动，程序照常以空配置启动。

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use bdsp_core_gateway::{CoreGateway, GatewayOptions, PreviousDataDir};
use serde_json::{Value, json};

const CURRENT: &str = "org.xiaoyubook.auto-poke-rng";
const PREVIOUS: &str = "org.xiaoyubook.auto-bdsp-rng";

fn request(core: &CoreGateway, name: &str, payload: Value) -> Value {
    core.request(name, payload)
        .unwrap_or_else(|error| panic!("{name}: {error:?}"))
}

/// 目录下每个条目的相对路径和内容，目录记为 `None`。
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let key = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                found.insert(key, None);
                pending.push(path);
            } else {
                found.insert(key, Some(fs::read(&path).unwrap()));
            }
        }
    }
    found
}

/// 按宿主的顺序启动：先判断是否首次启动，再创建数据目录和网关，最后提示。
/// 返回来源为 `app` 且提到旧目录的日志。
fn start(roaming: &Path) -> (CoreGateway, Vec<String>) {
    let current = roaming.join(CURRENT);
    let dirs = PreviousDataDir::before_first_start(&current);
    let core = CoreGateway::new(GatewayOptions::new(&current, roaming.join("script"))).unwrap();
    if let Some(dirs) = dirs {
        core.log_previous_data_dir(dirs).unwrap().join().unwrap();
    }
    let logs = request(
        &core,
        "logs.query",
        json!({"sources": ["app"], "limit": 100}),
    );
    let texts = logs
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["text"].as_str().unwrap().to_owned())
        .filter(|text| text.contains(PREVIOUS))
        .collect();
    (core, texts)
}

#[test]
fn shipped_identifier_and_product_name_match_the_current_data_dir() {
    let conf: Value =
        serde_json::from_str(include_str!("../../../tauri-shell/tauri.conf.json")).unwrap();
    assert_eq!(conf["identifier"], CURRENT);
    assert_eq!(conf["productName"], "Auto Poke RNG");
    assert_eq!(conf["app"]["windows"][0]["title"], "Auto Poke RNG · Tauri");
}

#[test]
fn previous_data_dir_is_logged_once_and_left_byte_for_byte_unchanged() {
    let roaming = tempfile::tempdir().unwrap();
    let previous = roaming.path().join(PREVIOUS);
    // 旧存档若被读到，saves.get 会返回它；损坏的配置若被改动，内容对比会失败。
    for (name, content) in [
        (
            "automation/trainer-saves.json",
            r#"{"active":"9","saves":[{"id":"9","name":"旧存档","version":"SP","tid":1,"sid":2}]}"#,
        ),
        ("automation/hunt.json", "{ 残缺"),
        ("logs/bdsp-session-v1-1.jsonl", "{\"id\":1}\n"),
        (".bdsp-host.lock", ""),
    ] {
        let path = previous.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    fs::create_dir(previous.join("空目录")).unwrap();
    let before = tree(&previous);

    let (core, texts) = start(roaming.path());
    assert_eq!(texts.len(), 1, "{texts:?}");
    let current = roaming.path().join(CURRENT);
    for part in [
        current.to_str().unwrap(),
        previous.to_str().unwrap(),
        "如需沿用请手动复制",
    ] {
        assert!(texts[0].contains(part), "{part}: {}", texts[0]);
    }
    // 新目录按首次建档处理，不带入旧存档。
    let saves = request(&core, "saves.get", json!({}));
    assert_eq!(saves["saves"].as_array().unwrap().len(), 1);
    assert_eq!(saves["saves"][0]["name"], "存档 1");
    core.shutdown_drain().unwrap();
    assert_eq!(tree(&previous), before);
    drop(core);

    // 第一次启动已创建新目录，之后两个目录并存，不再提示。
    let (core, texts) = start(roaming.path());
    assert!(texts.is_empty(), "{texts:?}");
    core.shutdown_drain().unwrap();
    assert_eq!(tree(&previous), before);
}

#[test]
fn nothing_is_logged_when_both_or_neither_data_dir_exists() {
    for both in [true, false] {
        let roaming = tempfile::tempdir().unwrap();
        if both {
            fs::create_dir(roaming.path().join(PREVIOUS)).unwrap();
            fs::create_dir(roaming.path().join(CURRENT)).unwrap();
        }
        let (core, texts) = start(roaming.path());
        assert!(texts.is_empty(), "两个目录都存在={both}：{texts:?}");
        core.shutdown_drain().unwrap();
        assert_eq!(roaming.path().join(PREVIOUS).exists(), both);
    }
}
