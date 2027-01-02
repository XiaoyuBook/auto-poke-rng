//! 对拍数据冻结在仓库里，不手改。这里核对它与提取时的清单一致，且出自同一份场景清单。

mod support;

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use support::vectors::{SHOWN_ROWS, Table, digest, read_json, sha256, test_path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    extractor_version: u32,
    owoow_commit: String,
    pkhex_core: String,
    dotnet_sdk: String,
    dotnet_runtime: String,
    scenarios_sha256: String,
    files: BTreeMap<String, String>,
    problems: Vec<String>,
}

#[test]
fn fixtures_match_the_manifest() {
    let manifest: Manifest = read_json("fixtures/owoow-manifest.json");
    let scenarios = std::fs::read(test_path("extractor/scenarios.json")).unwrap();
    assert_eq!(
        sha256(&scenarios),
        manifest.scenarios_sha256,
        "场景清单改过之后没有重跑提取器"
    );
    assert_eq!(manifest.extractor_version, 1);
    assert!(manifest.problems.is_empty(), "{:?}", manifest.problems);
    for version in [
        &manifest.pkhex_core,
        &manifest.dotnet_sdk,
        &manifest.dotnet_runtime,
    ] {
        assert!(!version.is_empty() && version != "未知");
    }
    // 遭遇表和对拍数据必须出自同一个上游提交。
    let source = include_str!("../resources/owoow/SOURCE.md");
    assert!(source.contains(&manifest.owoow_commit));

    // `owoow-tables.json` 取自上游源码文本，由 `upstream_tables` 测试使用，不归提取器管。
    let present: BTreeSet<_> = std::fs::read_dir(test_path("fixtures"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !["owoow-manifest.json", "owoow-tables.json"].contains(&name.as_str()))
        .collect();
    assert_eq!(present, manifest.files.keys().cloned().collect());
    for (name, expected) in &manifest.files {
        let bytes = std::fs::read(test_path("fixtures").join(name)).unwrap();
        assert_eq!(&sha256(&bytes), expected, "{name} 被改过");
    }
}

/// 存了全部行的组，摘要可以在这里重算。它同时证明本项目的摘要规则与提取器相同，
/// 否则只存前 32 行的那些组对不上时分不清是谁的错。
#[test]
fn digest_rule_matches_the_extractor() {
    let manifest: Manifest = read_json("fixtures/owoow-manifest.json");
    let mut recomputed = 0;
    for name in manifest.files.keys() {
        for table in read_json::<Vec<Table>>(&format!("fixtures/{name}")) {
            if table.rows.len() == table.count {
                assert_eq!(digest(&table.rows), table.sha256, "{name} {}", table.name);
                recomputed += 1;
            } else {
                assert!(
                    [0, SHOWN_ROWS].contains(&table.rows.len()),
                    "{}",
                    table.name
                );
            }
        }
    }
    assert!(recomputed > 10, "{recomputed}");
}
