//! SPEC-39：全自动设置独立保存，残缺或损坏时不改写原件，也不受另外两页的设置影响。

use bdsp_config_store::configs::{
    ConfigStore, FullAutoMode, HuntDelay, HuntDelayUpdate, LoopMode, StartPoint,
};
use serde_json::{Value, json};
use std::fs;

fn store() -> (tempfile::TempDir, ConfigStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path());
    (dir, store)
}

fn draft(store: &ConfigStore) -> Value {
    serde_json::to_value(store.full_auto().unwrap()).unwrap()
}

#[test]
fn spec39_defaults_run_both_until_found_without_creating_a_file() {
    let (dir, store) = store();
    let config = store.full_auto().unwrap();
    assert_eq!(config.mode, FullAutoMode::Both);
    assert_eq!(config.start, StartPoint::Script);
    assert_eq!(config.tid_loop, LoopMode::Infinite);
    assert_eq!((config.tid_range, config.starter_delay), (300, 66));
    assert!(!dir.path().join("automation").exists());
}

#[test]
fn spec39_every_field_is_required_and_a_rejected_draft_keeps_the_file() {
    let (dir, store) = store();
    let mut good = draft(&store);
    good["targets"] = json!(["000123", 123, 7]);
    good["later"] = json!({"kept": true});
    let saved = store
        .prepare_full_auto(good.clone())
        .unwrap()
        .commit()
        .unwrap();
    assert_eq!(saved.targets, [123, 7]);
    let path = dir.path().join("automation/full-auto.json");
    let before = fs::read(&path).unwrap();

    let known: Vec<String> = good
        .as_object()
        .unwrap()
        .keys()
        .filter(|key| !matches!(key.as_str(), "later" | "park"))
        .cloned()
        .collect();
    assert_eq!(known.len(), 11);
    for field in &known {
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove(field);
        let mut null = good.clone();
        null[field] = Value::Null;
        for bad in [missing, null] {
            assert!(store.prepare_full_auto(bad).is_err(), "{field}");
        }
    }
    for (pointer, value) in [
        ("/mode", json!({"both": null})),
        ("/start", json!("correction")),
        ("/targets", json!([1_000_000])),
        ("/trainer", json!([0, "小雨", "xiao yu"])),
        ("/trainer", json!({"look": 0, "name": "小雨"})),
        ("/trainer/look", json!(8)),
        ("/tidLoop", json!({"kind": "count", "count": 0})),
        ("/starterLoop", json!(["infinite"])),
        ("/starter/species", json!(25)),
        ("/starter/groups", json!([])),
        ("/starter/groups/0", json!({"natures": ["不存在"]})),
        ("/starterDelay", json!(-1)),
        ("/park", Value::Null),
        ("/park", json!([249])),
        ("/park", json!({"target": {"species": 249, "groups": [{}]}})),
        ("/park/target/species", json!(387)),
        ("/park/target/groups", json!([])),
        ("/park/delays", json!({"387": 60})),
        ("/park/delays", json!({"249": -1})),
        ("/park/loop", json!({"kind": "count", "count": 0})),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        assert!(store.prepare_full_auto(bad).is_err(), "{pointer}");
    }
    assert!(store.prepare_full_auto(json!([])).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);

    // 旧客户端不认识的字段照原样留下。
    good.as_object_mut().unwrap().remove("later");
    let kept = store.prepare_full_auto(good).unwrap().commit().unwrap();
    assert_eq!(kept.extra["later"], json!({"kept": true}));
}

#[test]
fn spec39_a_file_damaged_after_the_check_is_not_overwritten() {
    let (dir, store) = store();
    let good = draft(&store);
    store
        .prepare_full_auto(good.clone())
        .unwrap()
        .commit()
        .unwrap();
    let path = dir.path().join("automation/full-auto.json");
    let text = fs::read_to_string(&path).unwrap();
    let pending = store.prepare_full_auto(good.clone()).unwrap();
    for damaged in [
        "{".to_owned(),
        text.replacen('{', "{\"tidDelay\": 1,", 1),
        text.replacen("\"tidDelay\"", "\"unknown\"", 1),
    ] {
        fs::write(&path, &damaged).unwrap();
        let error = store.full_auto().unwrap_err().to_string();
        assert!(error.contains("备份"), "{error}");
        assert!(store.prepare_full_auto(good.clone()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
    }
    assert!(pending.commit().is_err());
}

/// 定点页改物种、改 delay，TID 页选脚本，都不能改变全自动的结果；反过来也不写它们的文件。
#[test]
fn spec39_the_other_pages_only_share_the_device_threshold() {
    let (dir, mut store) = store();
    let mut full = draft(&store);
    full["starter"]["species"] = json!(393);
    full["starterDelay"] = json!(24);
    full["starterLoop"] = json!({"kind": "count", "count": 5});
    full["trainer"] = json!({"look": 2, "name": "小雨", "pinyin": "xiao yu"});
    let config = store.prepare_full_auto(full).unwrap().commit().unwrap();
    assert!(!dir.path().join("automation/hunt.json").exists());
    assert!(!dir.path().join("automation/tid.json").exists());

    let mut hunt = store.hunt().unwrap();
    hunt.target.species = 387;
    hunt.loop_mode = LoopMode::Once;
    hunt.starter_shiny_threshold_sec = 6.5;
    let policy = HuntDelay {
        base: 90,
        ..HuntDelay::default()
    };
    store.save_hunt(hunt, &Default::default()).unwrap();
    store
        .update_hunt_delay(HuntDelayUpdate {
            species: 393,
            starter: true,
            delay: policy,
        })
        .unwrap();
    let mut tid = store.tid().unwrap();
    tid.scripts.insert("naming".into(), Some("我的.ecs".into()));
    tid.delay = 9;
    store.save_tid(tid).unwrap();

    let starter = store.full_auto_starter().unwrap();
    assert_eq!(starter.target.species, 393);
    assert_eq!(starter.starter_delays_by_species[&393].base, 24);
    assert_eq!(starter.loop_mode, LoopMode::Count { count: 5 });
    assert_eq!(starter.start, StartPoint::Script);
    assert_eq!(starter.starter_shiny_threshold_sec, 6.5);
    assert!(starter.starter_auto);
    let tid = config.tid();
    assert!(tid.scripts.values().all(Option::is_none));
    assert!(!tid.starter_after);
    assert_eq!((tid.delay, tid.trainer.look), (0, 2));
}

/// 加入玫瑰公园之前保存的文件照常打开；旧客户端没有提交这一项时沿用已保存的设置。
#[test]
fn spec39_files_without_the_park_still_open_and_old_drafts_keep_it() {
    let (dir, store) = store();
    let mut old = draft(&store);
    old["starterDelay"] = json!(24);
    old.as_object_mut().unwrap().remove("park");
    fs::create_dir_all(dir.path().join("automation")).unwrap();
    let path = dir.path().join("automation/full-auto.json");
    fs::write(&path, old.to_string()).unwrap();
    let config = store.full_auto().unwrap();
    assert_eq!(config.starter_delay, 24);
    assert_eq!(config.park.target.species, 249);
    assert_eq!(config.park.loop_mode, LoopMode::Infinite);

    let mut new = draft(&store);
    new["mode"] = json!("park");
    new["park"]["target"]["species"] = json!(382);
    new["park"]["delays"] = json!({"382": 61});
    store.prepare_full_auto(new).unwrap().commit().unwrap();
    let kept = store.prepare_full_auto(old).unwrap().commit().unwrap();
    assert_eq!(kept.park.target.species, 382);
    assert_eq!(kept.park.delays[&382], 61);
}

/// 玫瑰公园只用自己的设置，全部槽位留空由程序完成；反查只改这一只的 delay。
#[test]
fn spec39_the_park_uses_no_scripts_and_keeps_one_delay_per_species() {
    let (dir, mut store) = store();
    let mut hunt = store.hunt().unwrap();
    hunt.target.species = 249;
    hunt.scripts
        .insert("shiny".into(), Some("玫瑰公园.txt".into()));
    hunt.max_wait = 9;
    hunt.shiny_threshold_sec = 3.5;
    store.save_hunt(hunt, &Default::default()).unwrap();
    let page = fs::read(dir.path().join("automation/hunt.json")).unwrap();
    let mut full = draft(&store);
    full["mode"] = json!("park");
    full["park"]["range"] = json!(7000);
    full["park"]["delays"] = json!({"382": 61});
    store.prepare_full_auto(full).unwrap().commit().unwrap();

    let park = store.full_auto_park().unwrap();
    assert!(park.scripts.values().all(Option::is_none));
    assert!(park.reverse_auto && !park.starter_auto);
    assert_eq!(park.start, StartPoint::Script);
    assert_eq!((park.range, park.max_wait), (7000, 500));
    assert_eq!(park.shiny_threshold_sec, 3.5);
    assert_eq!(park.delays_by_species[&249].base, 100);

    store.save_park_delay(249, 72).unwrap();
    let park = store.full_auto_park().unwrap();
    assert_eq!(park.delays_by_species[&249].base, 72);
    assert_eq!(store.full_auto().unwrap().park.delays[&382], 61);
    assert_eq!(
        fs::read(dir.path().join("automation/hunt.json")).unwrap(),
        page
    );
}
