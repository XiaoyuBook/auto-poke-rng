//! P2 内置识图库 1:1:1 一致性、防造假与全 FRLG 目标覆盖测试。

use frlg_automation::{
    builtin_images::{
        CORE_LABEL_COUNT, SOURCE_LABELS_SHA256, SOURCE_VERSION, TOTAL_LABEL_COUNT,
        UNIQUE_IMAGE_COUNT, builtin_labels, find_label, is_supported_species, species_name_labels,
    },
    console::Console,
    content_digest,
    initialization::vision,
};
use frlg_rng::{data, planner};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    source_version: String,
    source_labels_sha256: String,
    core_label_count: usize,
    total_label_count: usize,
    unique_image_count: usize,
    labels: Vec<ManifestLabel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestLabel {
    name: String,
    method: i32,
    area: [i32; 4],
    image_file: String,
    image_sha256: String,
    transitional: bool,
}

fn sha256_hex(bytes: &[u8]) -> String {
    content_digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 比较清单引用的 PNG 集合与目录实际 PNG 集合，返回 `(缺失集合, 孤立集合)`。
fn diff_image_sets(
    expected: &BTreeSet<String>,
    actual: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let missing = expected.difference(actual).cloned().collect();
    let orphan = actual.difference(expected).cloned().collect();
    (missing, orphan)
}

fn images_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/images")
}

/// 验证目录集合差集检查的反例有效性：缺 1 张引用图与多 1 张孤立图都必须被检出。
#[test]
fn image_set_diff_catches_missing_and_orphan_pngs() {
    let expected: BTreeSet<String> = ["a.png", "b.png", "c.png"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut missing_one = expected.clone();
    missing_one.remove("b.png");
    assert_eq!(
        diff_image_sets(&expected, &missing_one),
        (vec!["b.png".to_owned()], Vec::new())
    );

    let mut extra_orphan = expected.clone();
    extra_orphan.insert("545.png".to_owned());
    assert_eq!(
        diff_image_sets(&expected, &extra_orphan),
        (Vec::new(), vec!["545.png".to_owned()])
    );
}

/// 1:1:1 严格断言：`resources/images/*.png` ↔ `manifest.json` ↔ `BUILTIN_LABELS` 完全一致，
/// 且仓库资源目录零孤立图、零重复图、零 `.IL` / `.ecs` 原文。
#[test]
fn manifest_disk_pngs_and_builtin_table_are_strict_one_to_one() {
    let resources_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
    let mut stack = vec![resources_root];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                assert_ne!(
                    path.file_name().and_then(|s| s.to_str()),
                    Some("embedded"),
                    "禁止存在原始 .IL 资产目录：{}",
                    path.display()
                );
                stack.push(path);
            } else {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                assert!(
                    ext != "il" && ext != "ecs",
                    "禁止将原始脚本/标签文件入库：{}",
                    path.display()
                );
            }
        }
    }

    let dir = images_dir();
    let raw_manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
    let manifest: Manifest = serde_json::from_str(&raw_manifest).unwrap();
    assert_eq!(manifest.source_version, SOURCE_VERSION);
    assert_eq!(manifest.source_labels_sha256, SOURCE_LABELS_SHA256);
    assert_eq!(manifest.core_label_count, CORE_LABEL_COUNT);
    assert_eq!(manifest.total_label_count, TOTAL_LABEL_COUNT);
    assert_eq!(manifest.unique_image_count, UNIQUE_IMAGE_COUNT);
    assert_eq!(manifest.labels.len(), TOTAL_LABEL_COUNT);

    let mut disk_pngs = BTreeSet::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        assert!(path.is_file(), "resources/images 下不应含子目录");
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if name == "manifest.json" {
            continue;
        }
        assert!(
            name.ends_with(".png"),
            "resources/images 仅允许 manifest.json 和 .png，发现：{name}"
        );
        disk_pngs.insert(name);
    }

    let manifest_pngs: BTreeSet<String> = manifest
        .labels
        .iter()
        .map(|item| item.image_file.clone())
        .collect();
    assert_eq!(
        diff_image_sets(&manifest_pngs, &disk_pngs),
        (Vec::new(), Vec::new()),
        "目录 PNG 集合必须与 manifest.json 引用集合严格相等（零缺图、零孤立图）"
    );
    assert_eq!(disk_pngs.len(), UNIQUE_IMAGE_COUNT);

    let builtin = builtin_labels();
    assert_eq!(builtin.len(), manifest.labels.len());

    let mut seen_names = BTreeSet::new();
    let mut sha_to_file = BTreeMap::new();
    let mut core_count = 0usize;
    let mut transitional_names = Vec::new();
    for (entry, static_item) in manifest.labels.iter().zip(builtin.iter()) {
        assert!(
            seen_names.insert(entry.name.as_str()),
            "重复标签：{}",
            entry.name
        );
        assert_eq!(static_item.name, entry.name);
        assert_eq!(static_item.method, entry.method);
        assert_eq!(static_item.area, entry.area);
        assert_eq!(static_item.image_file, entry.image_file);
        assert_eq!(static_item.image_sha256, entry.image_sha256);
        assert_eq!(static_item.transitional, entry.transitional);
        assert_eq!(
            find_label(static_item.name),
            Some(static_item),
            "二分查找必须命中 {}",
            static_item.name
        );

        let disk_bytes = fs::read(dir.join(&entry.image_file)).unwrap();
        assert_eq!(
            static_item.bytes,
            disk_bytes.as_slice(),
            "编译内嵌字节与磁盘 PNG 不一致：{}",
            entry.name
        );
        assert!(
            static_item.bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "图像必须是有效 PNG 文件头：{}",
            entry.name
        );
        assert_eq!(
            sha256_hex(static_item.bytes),
            entry.image_sha256,
            "SHA-256 摘要不匹配：{}",
            entry.name
        );
        if let Some(prev_file) =
            sha_to_file.insert(entry.image_sha256.clone(), entry.image_file.clone())
        {
            assert_eq!(
                prev_file, entry.image_file,
                "相同图像内容必须去重为同一 PNG 文件"
            );
        }
        if entry.transitional {
            transitional_names.push(entry.name.as_str());
        } else {
            core_count += 1;
        }
    }
    assert_eq!(core_count, CORE_LABEL_COUNT);
    assert_eq!(transitional_names, vec!["时差检测"]);
    assert_eq!(sha_to_file.len(), UNIQUE_IMAGE_COUNT);
}

fn verify_builtin_checksums(
    manifest_labels: &[ManifestLabel],
    compiled_labels: &[(&str, &str, &[u8])],
) -> Result<(), String> {
    if manifest_labels.len() != compiled_labels.len() {
        return Err(format!(
            "清单条数 {} 与内置编译表 {} 不一致",
            manifest_labels.len(),
            compiled_labels.len()
        ));
    }
    for (entry, &(name, image_sha256, bytes)) in manifest_labels.iter().zip(compiled_labels.iter()) {
        if entry.name != name {
            return Err(format!("标签名不一致：清单 {} vs 内置 {name}", entry.name));
        }
        if entry.image_sha256 != image_sha256 {
            return Err(format!("标签 {name} 的元数据校验码与清单不符"));
        }
        let actual = sha256_hex(bytes);
        if actual != entry.image_sha256 {
            return Err(format!(
                "标签 {name} 的字节校验码不符：实际 {actual}，清单 {}",
                entry.image_sha256
            ));
        }
    }
    Ok(())
}

/// FR-49 / FR-72：内置图片字节与 `manifest.json` 的 SHA-256 校验码逐项一致；
/// 任意单字节篡改或将同名图片替换为另一张有效图片都会被校验拒绝。
#[test]
fn fr49_and_fr72_builtin_images_match_manifest_checksums() {
    let dir = images_dir();
    let manifest: Manifest =
        serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    let compiled: Vec<(&str, &str, &[u8])> = builtin_labels()
        .iter()
        .map(|item| (item.name, item.image_sha256, item.bytes))
        .collect();
    verify_builtin_checksums(&manifest.labels, &compiled).unwrap();

    // FR-49 反例：单字节篡改必须被检验出。
    let mut tampered_bytes = compiled[0].2.to_vec();
    tampered_bytes[0] ^= 0x01;
    let mut tampered = compiled.clone();
    tampered[0].2 = &tampered_bytes;
    let err = verify_builtin_checksums(&manifest.labels, &tampered).unwrap_err();
    assert!(err.contains(compiled[0].0) && err.contains("校验码"), "{err}");

    // FR-72 反例：将一张图替换为同库另一张有效 PNG（保留原标签名）必须被校验码拒绝。
    let other_idx = compiled
        .iter()
        .position(|item| item.1 != compiled[0].1)
        .expect("内置库至少存在两张不同图片");
    let mut swapped = compiled.clone();
    swapped[0].2 = compiled[other_idx].2;
    let err = verify_builtin_checksums(&manifest.labels, &swapped).unwrap_err();
    assert!(err.contains(compiled[0].0) && err.contains("校验码"), "{err}");
}

/// 反造假专项断言：关键流程、系统、性格、数值与闪光精灵图的字节摘要必须与 `001_妙蛙种子` 互不相同。
#[test]
fn critical_labels_have_distinct_non_placeholder_png_digests() {
    let bulbasaur = find_label("001_妙蛙种子").expect("缺少 001_妙蛙种子");
    let probes = [
        "时差检测",
        "野生出现",
        "HOME_BUFFER正确退出_NS2",
        "性格Brave",
        "HP_个位_0",
        "001_妙蛙种子_闪",
        "抓捕名称第08位_母",
        "抓捕名称第08位_公",
        "出闪",
        "公图标",
        "母图标",
    ];
    let mut digests = BTreeSet::from([bulbasaur.image_sha256]);
    for name in probes {
        let label = find_label(name).unwrap_or_else(|| panic!("内置库缺少关键标签：{name}"));
        assert_ne!(
            label.image_sha256, bulbasaur.image_sha256,
            "{name} 不得复用 001_妙蛙种子 占位图"
        );
        assert!(
            digests.insert(label.image_sha256),
            "关键标签 {name} 摘要与其他探测标签重复"
        );
    }
    for console in [Console::Switch2, Console::Switch] {
        for key in vision::labels(console) {
            assert!(find_label(key).is_some(), "内置库缺少初始化标签：{key}");
        }
    }
}

/// 尼多兰(29)/尼多朗(32) 性别符号映射与凤王(250) 不支持前置拒绝，
/// 并枚举全部 FRLG 301 目标（野生 271 + 定点 30）校验所需标签零缺失。
#[test]
fn species_name_mapping_and_all_frlg_targets_are_covered() {
    let nidoran_f = species_name_labels(29).unwrap();
    assert_eq!(nidoran_f.len(), 8);
    assert_eq!(nidoran_f[7], "抓捕名称第08位_母");
    for label in &nidoran_f {
        assert!(find_label(label).is_some(), "缺少尼多兰标签：{label}");
    }

    let nidoran_m = species_name_labels(32).unwrap();
    assert_eq!(nidoran_m.len(), 8);
    assert_eq!(nidoran_m[7], "抓捕名称第08位_公");
    for label in &nidoran_m {
        assert!(find_label(label).is_some(), "缺少尼多朗标签：{label}");
    }

    let ho_oh_err = species_name_labels(250).unwrap_err();
    assert!(
        ho_oh_err.contains("Ho-Oh") && ho_oh_err.contains("250") && ho_oh_err.contains("'-'"),
        "凤王错误原因不明确：{ho_oh_err}"
    );
    assert!(is_supported_species(250).is_err());
    assert!(is_supported_species(0).is_err());

    let mut battle_species = BTreeSet::new();
    let mut all_target_species = BTreeSet::new();

    for game in ["fr_nx", "lg_nx"] {
        let mut wild_target_count = 0usize;
        for (location, category) in data::encounter_keys(game) {
            if category == "RockSmash" || location.starts_with("Seven Island Tanoby Ruins") {
                continue;
            }
            wild_target_count += 1;
            if location.starts_with("Safari Zone") && category == "Surfing" {
                continue;
            }
            for id in data::encounter_species(&location, &category, game) {
                assert_ne!(id, 201, "未知图腾不在支持目标内");
                battle_species.insert(id);
                all_target_species.insert(id);
            }
        }
        assert_eq!(wild_target_count, 271, "{game} 野生目标数应为 271");

        let mut static_target_count = 0usize;
        for &category in planner::static_categories() {
            for &pokemon in planner::static_targets(game, category) {
                static_target_count += 1;
                let id = u16::try_from(data::species_id(pokemon).unwrap()).unwrap();
                all_target_species.insert(id);
                if matches!(category, "Stationary" | "Legend" | "Event" | "Roaming") {
                    battle_species.insert(id);
                }
            }
        }
        assert_eq!(static_target_count, 30, "{game} 定点目标数应为 30");
    }

    // 全部目标物种（除 250 凤王外）：名称逐位标签 100% 齐全；
    // 除仅领取且无战斗精灵图的 137 多边兽与 175 波克比及 250 凤王外，普通与闪光精灵图 100% 唯一齐全。
    let all_names: Vec<&str> = builtin_labels().iter().map(|l| l.name).collect();
    for id in all_target_species {
        if id == 250 {
            assert!(is_supported_species(id).is_err());
            continue;
        }
        assert!(is_supported_species(id).is_ok(), "物种 {id} 应受支持");
        for label in species_name_labels(id).unwrap() {
            assert!(
                find_label(&label).is_some(),
                "物种 {id} ({}) 缺少名称标签 {label}",
                data::species_name(id)
            );
        }
        let expect_sprite = battle_species.contains(&id) || !matches!(id, 137 | 175);
        if expect_sprite {
            let prefix = format!("{id:03}_");
            let normals: Vec<&&str> = all_names
                .iter()
                .filter(|n| n.starts_with(&prefix) && !n.ends_with("_闪"))
                .collect();
            assert_eq!(normals.len(), 1, "物种 {id} 应有唯一普通精灵图");
            let shiny = format!("{}_闪", normals[0]);
            assert!(
                find_label(&shiny).is_some(),
                "物种 {id} 缺少闪光精灵图 {shiny}"
            );
        }
    }

    // 能力页与性格公共标签齐备（覆盖领取类及全部战斗后能力页读数）。
    for nature in data::NATURES {
        assert!(find_label(&format!("性格{nature}")).is_some());
    }
    assert!(find_label("LV_个位_空").is_some());
    for label in [
        "出闪",
        "公图标",
        "母图标",
        "野生出现",
        "抓捕就绪",
        "时差检测",
    ] {
        assert!(find_label(label).is_some(), "缺少公共标签：{label}");
    }
}
