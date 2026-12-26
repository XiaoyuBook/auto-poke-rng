//! 0.0.3 脚本流程对照数据离线检查（Issue #10 P1）。
//!
//! 不依赖 `FRLG_SCRIPT_PACKAGE`，随常规 `cargo test -p frlg_automation` 运行：
//! - 严格校验 `tests/fixtures/flow/*.json` 的字段格式、版本、来源哈希与无脚本原文；
//! - 核对 `tests/fixtures/flow/manifest.json` 中每份对照文件的 SHA-256，防止任意 +1 ms 误改绕过结构检查；
//! - 校验每份数据的虚拟时钟时刻单调不倒退、按键按下/松开严格成对、摇杆最终回中；
//! - 校验附录 A 全部定点、草丛/冲浪/三种钓竿、狩猎地带四区草丛与钓鱼、读档、调整奇偶（普通与御三家）、
//!   喂糖/游走补喷雾/波克比骑车/狩猎抓捕一份不缺；
//! - 校验第 0 轮与正式轮前缀时刻、同源路线一致性及关键变体差异，并附带负向测试确认篡改时刻（含保持顺序配对合法的 +1 ms 偏移）或删文件会被拦住。

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use frlg_automation::content_digest;
use serde::Deserialize;

const MANIFEST_FILE: &str = "manifest.json";
const EXPECTED_CORPUS_SHA256: &str =
    "b4bef3a3fe178bb37eb6b66adada6bd1113a8f81d4efb8248143b1a62062f2e7";
const EXPECTED_TARGET_WAIT_MS: u32 = 3000;
const EXPECTED_TV_WAIT_MS: u32 = 1000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StickSideName {
    Left,
    Right,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum InputEvent {
    Button {
        at_ms: u64,
        key: String,
        pressed: bool,
    },
    Stick {
        at_ms: u64,
        side: StickSideName,
        x: u8,
        y: u8,
    },
}

impl InputEvent {
    fn at_ms(&self) -> u64 {
        match self {
            Self::Button { at_ms, .. } | Self::Stick { at_ms, .. } => *at_ms,
        }
    }

    fn shifted(&self, delta_ms: u64) -> Self {
        match self {
            Self::Button {
                at_ms,
                key,
                pressed,
            } => Self::Button {
                at_ms: at_ms + delta_ms,
                key: key.clone(),
                pressed: *pressed,
            },
            Self::Stick { at_ms, side, x, y } => Self::Stick {
                at_ms: at_ms + delta_ms,
                side: *side,
                x: *x,
                y: *y,
            },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitSpec {
    target_ms: Option<u32>,
    tv_ms: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceFileHash {
    path: String,
    sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlowReferenceFixture {
    schema_version: u32,
    route: String,
    version: String,
    round: String,
    use_tv: bool,
    wait_ms: WaitSpec,
    script_version: String,
    corpus_sha256: String,
    source_files: Vec<SourceFileHash>,
    simulated_inputs: Vec<String>,
    events: Vec<InputEvent>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlowReferenceManifest {
    schema_version: u32,
    script_version: String,
    corpus_sha256: String,
    files: BTreeMap<String, String>,
}

/// 附录 A 要求覆盖的全部对照文件清单（文件名为 `{route}.{version}.{round}.{tv}.json`）。
fn expected_fixture_files() -> BTreeSet<String> {
    let mut files = BTreeSet::new();
    let mut add_route = |route: &str, version: &str, supports_tv: bool| {
        let tv_variants: &[&str] = if supports_tv {
            &["no_tv", "tv"]
        } else {
            &["no_tv"]
        };
        for tv in tv_variants {
            for round in ["round0", "formal"] {
                files.insert(format!("{route}.{version}.{round}.{tv}.json"));
            }
        }
    };

    // A.3 领取类定点（御三家不用电视；迷你龙分火红/叶绿；飞天螳螂仅火红，凯罗斯仅叶绿）
    add_route("starter", "fr", false);
    for route in [
        "fossil",
        "fighting_dojo",
        "magikarp",
        "lapras",
        "eevee",
        "togepi",
        "game_corner_abra",
        "game_corner_clefairy",
        "game_corner_dratini",
        "game_corner_scyther",
        "game_corner_porygon",
    ] {
        add_route(route, "fr", true);
    }
    add_route("game_corner_dratini", "lg", true);
    add_route("game_corner_pinsir", "lg", true);

    // A.4 战斗类定点
    for route in [
        "hypno",
        "electrode",
        "snorlax",
        "legendary_birds",
        "mewtwo",
        "lugia",
        "ho_oh",
        "deoxys",
    ] {
        add_route(route, "fr", true);
    }

    // A.7 游走三兽
    add_route("roaming_beasts", "fr", true);

    // A.5 草丛、冲浪、三种钓竿
    for route in [
        "wild_grass",
        "wild_surf",
        "wild_old_rod",
        "wild_good_rod",
        "wild_super_rod",
    ] {
        add_route(route, "fr", true);
    }

    // A.6 狩猎地带四区草丛与钓鱼
    for route in [
        "safari_center_grass",
        "safari_east_grass",
        "safari_north_grass",
        "safari_west_grass",
        "safari_center_fishing",
        "safari_east_fishing",
        "safari_north_fishing",
        "safari_west_fishing",
    ] {
        add_route(route, "fr", true);
    }

    // A.2 读档/调整奇偶，以及喂糖、游走补喷雾与逃跑续寻、波克比骑车、狩猎地带四类抓捕序列与逃跑
    for file in [
        "load_save.fr.subflow.no_tv.json",
        "parity_menu_wild_grass.fr.formal.no_tv.json",
        "parity_menu_starter.fr.formal.no_tv.json",
        "rare_candy_normal.fr.subflow.no_tv.json",
        "rare_candy_learn_move.fr.subflow.no_tv.json",
        "rare_candy_replace_move.fr.subflow.no_tv.json",
        "rare_candy_evolution.fr.subflow.no_tv.json",
        "rare_candy_slot5.fr.subflow.no_tv.json",
        "roaming_repel_step.fr.subflow.no_tv.json",
        "roaming_step_search_repel.fr.subflow.no_tv.json",
        "roaming_flee_and_repel.fr.subflow.no_tv.json",
        "togepi_cycle.fr.subflow.no_tv.json",
        "togepi_cycle.fr.subflow.tv.json",
        "safari_capture_rare.fr.subflow.no_tv.json",
        "safari_capture_dratini.fr.subflow.no_tv.json",
        "safari_capture_uncommon.fr.subflow.no_tv.json",
        "safari_capture_default.fr.subflow.no_tv.json",
        "safari_capture_escape.fr.subflow.no_tv.json",
    ] {
        files.insert(file.to_owned());
    }

    files
}

fn is_bag_tv_route(route: &str) -> bool {
    matches!(
        route,
        "wild_old_rod"
            | "wild_good_rod"
            | "wild_super_rod"
            | "safari_center_grass"
            | "safari_east_grass"
            | "safari_north_grass"
            | "safari_west_grass"
            | "safari_center_fishing"
            | "safari_east_fishing"
            | "safari_north_fishing"
            | "safari_west_fishing"
    )
}

/// 第 0 轮不用电视时在触发键前无需任何按键的路线集合（伊布、顽皮雷弹、三神鸟、超梦、洛奇亚、凤王、代欧奇希斯）。
fn allows_empty_events(fixture: &FlowReferenceFixture) -> bool {
    fixture.round == "round0"
        && !fixture.use_tv
        && matches!(
            fixture.route.as_str(),
            "eevee" | "electrode" | "legendary_birds" | "mewtwo" | "lugia" | "ho_oh" | "deoxys"
        )
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    content_digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn validate_fixture(file_name: &str, raw: &str) -> Result<FlowReferenceFixture, String> {
    // 禁止包含脚本源码关键字，确保对照数据不含 0.0.3 脚本原文。
    for forbidden in ["FUNC ", "ENDFUNC", "ELIF ", "PRINT "] {
        if raw.contains(forbidden) {
            return Err(format!("{file_name} 疑似包含脚本原文片段：{forbidden}"));
        }
    }

    let fixture: FlowReferenceFixture =
        serde_json::from_str(raw).map_err(|err| format!("{file_name} JSON 解析失败：{err}"))?;

    if fixture.schema_version != 1 {
        return Err(format!(
            "{file_name} schema_version 异常：{}",
            fixture.schema_version
        ));
    }
    if fixture.script_version != "0.0.3" {
        return Err(format!(
            "{file_name} script_version 异常：{}",
            fixture.script_version
        ));
    }
    if fixture.corpus_sha256 != EXPECTED_CORPUS_SHA256 {
        return Err(format!(
            "{file_name} corpus_sha256 不符：{}",
            fixture.corpus_sha256
        ));
    }
    if !matches!(fixture.version.as_str(), "fr" | "lg") {
        return Err(format!("{file_name} version 无效：{}", fixture.version));
    }
    if !matches!(fixture.round.as_str(), "round0" | "formal" | "subflow") {
        return Err(format!("{file_name} round 无效：{}", fixture.round));
    }

    let tv_tag = if fixture.use_tv { "tv" } else { "no_tv" };
    let expected_name = format!(
        "{}.{}.{}.{}.json",
        fixture.route, fixture.version, fixture.round, tv_tag
    );
    if file_name != expected_name {
        return Err(format!(
            "文件名与内部字段不符：实际 {file_name}，期望 {expected_name}"
        ));
    }

    // 校验等待值与轮次、看电视方式一致（含背包电视第 0 轮 1000 ms 保护）。
    let expected_target = (fixture.round == "formal").then_some(EXPECTED_TARGET_WAIT_MS);
    if fixture.wait_ms.target_ms != expected_target {
        return Err(format!(
            "{file_name} target_ms 异常：实际 {:?}，期望 {:?}",
            fixture.wait_ms.target_ms, expected_target
        ));
    }
    let expected_tv = match (fixture.use_tv, fixture.round.as_str()) {
        (false, _) | (true, "subflow") => None,
        (true, "round0") if is_bag_tv_route(&fixture.route) => Some(EXPECTED_TV_WAIT_MS),
        (true, "round0") => Some(0),
        (true, "formal") => Some(EXPECTED_TV_WAIT_MS),
        _ => unreachable!(),
    };
    if fixture.wait_ms.tv_ms != expected_tv {
        return Err(format!(
            "{file_name} tv_ms 异常：实际 {:?}，期望 {:?}",
            fixture.wait_ms.tv_ms, expected_tv
        ));
    }

    // 校验来源文件哈希：非空、已排序、无重复、无本机路径。
    if fixture.source_files.is_empty() {
        return Err(format!("{file_name} source_files 不能为空"));
    }
    for pair in fixture.source_files.windows(2) {
        if pair[0].path >= pair[1].path {
            return Err(format!("{file_name} source_files 未严格按路径升序排列"));
        }
    }
    for src in &fixture.source_files {
        if src.path.contains('\\') || src.path.contains(':') || src.path.contains("..") {
            return Err(format!("{file_name} 来源路径包含非法本机片段：{}", src.path));
        }
        if !is_hex64(&src.sha256) {
            return Err(format!("{file_name} 来源哈希格式无效：{}", src.sha256));
        }
    }

    if fixture.events.is_empty() && !allows_empty_events(&fixture) {
        return Err(format!("{file_name} 事件列表为空"));
    }

    // 校验事件时刻单调不倒退、按键按下/松开严格成对、摇杆最终回中。
    let mut prev_ms = 0u64;
    let mut held_buttons: BTreeMap<String, u64> = BTreeMap::new();
    let mut sticks = [(128u8, 128u8); 2];
    for (idx, event) in fixture.events.iter().enumerate() {
        let at_ms = event.at_ms();
        if idx > 0 && at_ms < prev_ms {
            return Err(format!(
                "{file_name} 第 {idx} 条事件时刻倒退：{at_ms} < {prev_ms}"
            ));
        }
        prev_ms = at_ms;
        match event {
            InputEvent::Button { key, pressed, .. } => {
                if key.is_empty() {
                    return Err(format!("{file_name} 第 {idx} 条事件按键名为空"));
                }
                if *pressed {
                    if held_buttons.insert(key.clone(), at_ms).is_some() {
                        return Err(format!(
                            "{file_name} 第 {idx} 条事件重复按下未松开的键：{key}"
                        ));
                    }
                } else {
                    let Some(pressed_at) = held_buttons.remove(key) else {
                        return Err(format!(
                            "{file_name} 第 {idx} 条事件松开了未按下的键：{key}"
                        ));
                    };
                    if at_ms < pressed_at {
                        return Err(format!(
                            "{file_name} 第 {idx} 条事件松开时刻早于按下时刻：{key}"
                        ));
                    }
                }
            }
            InputEvent::Stick { side, x, y, .. } => {
                let slot = match side {
                    StickSideName::Left => 0,
                    StickSideName::Right => 1,
                };
                if sticks[slot] == (*x, *y) {
                    return Err(format!(
                        "{file_name} 第 {idx} 条摇杆事件坐标未变化：({x}, {y})"
                    ));
                }
                sticks[slot] = (*x, *y);
            }
        }
    }
    if !held_buttons.is_empty() {
        return Err(format!(
            "{file_name} 结束时仍有未松开的按键：{:?}",
            held_buttons.keys().collect::<Vec<_>>()
        ));
    }
    if sticks != [(128, 128); 2] {
        return Err(format!("{file_name} 结束时摇杆未回中：{sticks:?}"));
    }

    Ok(fixture)
}

fn load_and_validate_manifest(
    dir: &Path,
    expected: &BTreeSet<String>,
) -> Result<FlowReferenceManifest, String> {
    let manifest_path = dir.join(MANIFEST_FILE);
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|err| format!("读取 {MANIFEST_FILE} 失败：{err}"))?;
    let manifest: FlowReferenceManifest = serde_json::from_str(&raw)
        .map_err(|err| format!("{MANIFEST_FILE} JSON 解析失败：{err}"))?;
    if manifest.schema_version != 1 {
        return Err(format!(
            "{MANIFEST_FILE} schema_version 异常：{}",
            manifest.schema_version
        ));
    }
    if manifest.script_version != "0.0.3" {
        return Err(format!(
            "{MANIFEST_FILE} script_version 异常：{}",
            manifest.script_version
        ));
    }
    if manifest.corpus_sha256 != EXPECTED_CORPUS_SHA256 {
        return Err(format!(
            "{MANIFEST_FILE} corpus_sha256 不符：{}",
            manifest.corpus_sha256
        ));
    }
    let manifest_keys: BTreeSet<String> = manifest.files.keys().cloned().collect();
    let missing_in_manifest: Vec<_> = expected.difference(&manifest_keys).cloned().collect();
    if !missing_in_manifest.is_empty() {
        return Err(format!(
            "{MANIFEST_FILE} 缺少 {} 条文件摘要（首批：{:?}）",
            missing_in_manifest.len(),
            &missing_in_manifest[..missing_in_manifest.len().min(5)]
        ));
    }
    let extra_in_manifest: Vec<_> = manifest_keys.difference(expected).cloned().collect();
    if !extra_in_manifest.is_empty() {
        return Err(format!(
            "{MANIFEST_FILE} 包含 {} 条未登记的多余摘要：{:?}",
            extra_in_manifest.len(),
            extra_in_manifest
        ));
    }
    for (name, digest) in &manifest.files {
        if !is_hex64(digest) {
            return Err(format!("{MANIFEST_FILE} 中 {name} 的 SHA-256 格式无效：{digest}"));
        }
    }
    Ok(manifest)
}

fn load_and_validate_dir(dir: &Path) -> Result<BTreeMap<String, FlowReferenceFixture>, String> {
    let expected = expected_fixture_files();
    let manifest = load_and_validate_manifest(dir, &expected)?;
    let mut actual_files = BTreeSet::new();
    let mut parsed = BTreeMap::new();

    for entry in fs::read_dir(dir).map_err(|err| format!("读取目录 {} 失败：{err}", dir.display()))? {
        let entry = entry.map_err(|err| format!("遍历目录项失败：{err}"))?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("无效文件名：{}", path.display()))?
            .to_owned();
        if name == MANIFEST_FILE {
            continue;
        }
        let bytes =
            fs::read(&path).map_err(|err| format!("读取 {} 失败：{err}", path.display()))?;
        let raw = std::str::from_utf8(&bytes)
            .map_err(|err| format!("{} 不是合法 UTF-8：{err}", path.display()))?;
        let fixture = validate_fixture(&name, raw)?;
        let expected_digest = manifest
            .files
            .get(&name)
            .ok_or_else(|| format!("{MANIFEST_FILE} 未登记文件：{name}"))?;
        let actual_digest = sha256_bytes_hex(&bytes);
        if &actual_digest != expected_digest {
            return Err(format!(
                "{name} SHA-256 与 {MANIFEST_FILE} 不符：实际 {actual_digest}，期望 {expected_digest}"
            ));
        }
        actual_files.insert(name.clone());
        parsed.insert(name, fixture);
    }

    let missing: Vec<_> = expected.difference(&actual_files).cloned().collect();
    if !missing.is_empty() {
        return Err(format!(
            "缺少 {} 份对照数据（首批：{:?}）",
            missing.len(),
            &missing[..missing.len().min(5)]
        ));
    }
    let unexpected: Vec<_> = actual_files.difference(&expected).cloned().collect();
    if !unexpected.is_empty() {
        return Err(format!(
            "存在 {} 份未登记的多余对照数据：{:?}",
            unexpected.len(),
            unexpected
        ));
    }

    Ok(parsed)
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flow")
}

/// 离线校验全部 0.0.3 对照数据：格式、清单 SHA-256、时刻、配对、路线完整性以及跨文件结构一致性。
#[test]
fn flow_reference_fixtures_are_complete_and_valid() {
    let fixtures =
        load_and_validate_dir(&fixtures_dir()).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(fixtures.len(), 160);

    // 1. 第 0 轮事件必须与正式轮前缀逐毫秒一致（Y 键看电视时第 0 轮等待 0 ms、正式轮等待 1000 ms，
    //    故 Y 释放之后事件整体平移 +1000 ms；背包电视与无电视则零平移）。
    for (name, r0) in &fixtures {
        if r0.round != "round0" {
            continue;
        }
        let formal_name = name.replace(".round0.", ".formal.");
        let formal = fixtures
            .get(&formal_name)
            .unwrap_or_else(|| panic!("缺少正式轮对照文件：{formal_name}"));
        assert!(
            formal.events.len() > r0.events.len(),
            "{formal_name} 正式轮事件数应大于第 0 轮"
        );
        if r0.use_tv && !is_bag_tv_route(&r0.route) {
            // Y 键看电视：前两条为 Y 按下(0)/松开(50)，之后 B 及后续在正式轮整体延后 1000 ms。
            assert_eq!(r0.events[..2], formal.events[..2], "{name} Y 键起始不符");
            let shifted: Vec<_> = r0.events[2..]
                .iter()
                .map(|e| e.shifted(u64::from(EXPECTED_TV_WAIT_MS)))
                .collect();
            assert_eq!(
                shifted,
                formal.events[2..r0.events.len()],
                "{name} 与 {formal_name} 电视等待后的前缀时刻不符"
            );
        } else {
            assert_eq!(
                r0.events.as_slice(),
                &formal.events[..r0.events.len()],
                "{name} 与 {formal_name} 前缀时刻不符"
            );
        }
    }

    // 2. 草丛与冲浪按键时刻完全一致。
    for round in ["round0", "formal"] {
        for tv in ["no_tv", "tv"] {
            let grass = &fixtures[&format!("wild_grass.fr.{round}.{tv}.json")];
            let surf = &fixtures[&format!("wild_surf.fr.{round}.{tv}.json")];
            assert_eq!(grass.events, surf.events, "草丛与冲浪 ({round}/{tv}) 应一致");
        }
    }

    // 3. 三种钓竿按键时刻完全一致。
    for round in ["round0", "formal"] {
        for tv in ["no_tv", "tv"] {
            let old = &fixtures[&format!("wild_old_rod.fr.{round}.{tv}.json")];
            let good = &fixtures[&format!("wild_good_rod.fr.{round}.{tv}.json")];
            let super_rod = &fixtures[&format!("wild_super_rod.fr.{round}.{tv}.json")];
            assert_eq!(old.events, good.events, "破旧/好钓竿 ({round}/{tv}) 应一致");
            assert_eq!(
                old.events, super_rod.events,
                "破旧/厉害钓竿 ({round}/{tv}) 应一致"
            );
        }
    }

    // 4. 狩猎地带四个区的钓鱼按键时刻完全一致。
    for round in ["round0", "formal"] {
        for tv in ["no_tv", "tv"] {
            let center = &fixtures[&format!("safari_center_fishing.fr.{round}.{tv}.json")];
            for zone in ["east", "north", "west"] {
                let other = &fixtures[&format!("safari_{zone}_fishing.fr.{round}.{tv}.json")];
                assert_eq!(
                    center.events, other.events,
                    "狩猎地带 {zone} 区与中央区钓鱼 ({round}/{tv}) 应一致"
                );
            }
        }
    }

    // 5. 迷你龙火红比叶绿少一次 DOWN；凤王触发键为 UP，洛奇亚为 A。
    let dratini_fr = &fixtures["game_corner_dratini.fr.round0.no_tv.json"];
    let dratini_lg = &fixtures["game_corner_dratini.lg.round0.no_tv.json"];
    assert_eq!(dratini_fr.events.len() + 2, dratini_lg.events.len());
    let lugia = &fixtures["lugia.fr.formal.no_tv.json"];
    let ho_oh = &fixtures["ho_oh.fr.formal.no_tv.json"];
    assert!(matches!(
        &lugia.events[0],
        InputEvent::Button {
            at_ms: 3000,
            key,
            pressed: true
        } if key == "A"
    ));
    assert!(matches!(
        &ho_oh.events[0],
        InputEvent::Button {
            at_ms: 3000,
            key,
            pressed: true
        } if key == "UP"
    ));

    // 6. 附录 A.2 读档（A 长按 1000 ms、等 500 ms、B 点按 50 ms）与调整奇偶（X,500 B,500 共 1100 ms）：
    //    普通目标草丛整体延后 1100 ms；御三家从 3000 ms 中扣除 1100 ms，触发键及后续时刻与不开菜单一致。
    let load_save = &fixtures["load_save.fr.subflow.no_tv.json"];
    assert_eq!(
        load_save.events,
        vec![
            InputEvent::Button {
                at_ms: 0,
                key: "A".into(),
                pressed: true,
            },
            InputEvent::Button {
                at_ms: 1000,
                key: "A".into(),
                pressed: false,
            },
            InputEvent::Button {
                at_ms: 1500,
                key: "B".into(),
                pressed: true,
            },
            InputEvent::Button {
                at_ms: 1550,
                key: "B".into(),
                pressed: false,
            },
        ]
    );

    let parity_prefix = vec![
        InputEvent::Button {
            at_ms: 0,
            key: "X".into(),
            pressed: true,
        },
        InputEvent::Button {
            at_ms: 50,
            key: "X".into(),
            pressed: false,
        },
        InputEvent::Button {
            at_ms: 550,
            key: "B".into(),
            pressed: true,
        },
        InputEvent::Button {
            at_ms: 600,
            key: "B".into(),
            pressed: false,
        },
    ];

    let wild_grass = &fixtures["wild_grass.fr.formal.no_tv.json"];
    let parity_grass = &fixtures["parity_menu_wild_grass.fr.formal.no_tv.json"];
    assert_eq!(parity_grass.events[..4], parity_prefix);
    let shifted_grass: Vec<_> = wild_grass.events.iter().map(|e| e.shifted(1100)).collect();
    assert_eq!(parity_grass.events[4..], shifted_grass);

    let starter_r0 = &fixtures["starter.fr.round0.no_tv.json"];
    let starter = &fixtures["starter.fr.formal.no_tv.json"];
    let parity_starter = &fixtures["parity_menu_starter.fr.formal.no_tv.json"];
    assert_eq!(parity_starter.events[..4], parity_prefix);
    let pre_len = starter_r0.events.len();
    let shifted_pre: Vec<_> = starter.events[..pre_len]
        .iter()
        .map(|e| e.shifted(1100))
        .collect();
    assert_eq!(parity_starter.events[4..4 + pre_len], shifted_pre);
    // 御三家触发键 ★A（7150 ms）及后续全部按键时刻与不开菜单完全相同。
    assert_eq!(parity_starter.events[4 + pre_len..], starter.events[pre_len..]);
}

/// 属性与反例检查：篡改单个事件时刻（含倒退与保持顺序配对合法的 +1 ms 偏移）、破坏按键配对、
/// 摇杆未回中或删掉任意文件时，校验必须失败。
#[test]
fn validator_rejects_backwards_timestamp_plus_one_ms_shift_unpaired_events_and_missing_file() {
    let dir = fixtures_dir();
    let sample_name = "starter.fr.formal.no_tv.json";
    let sample_raw = fs::read_to_string(dir.join(sample_name)).unwrap();

    // 反例 1：故意把一个时刻改小导致倒退。
    let mut val: serde_json::Value = serde_json::from_str(&sample_raw).unwrap();
    val["events"][2]["at_ms"] = serde_json::json!(10);
    let err = validate_fixture(sample_name, &val.to_string()).unwrap_err();
    assert!(err.contains("时刻倒退"), "{err}");

    // 反例 2：删掉末尾释放事件，导致按下未配对。
    let mut val: serde_json::Value = serde_json::from_str(&sample_raw).unwrap();
    val["events"].as_array_mut().unwrap().pop();
    let err = validate_fixture(sample_name, &val.to_string()).unwrap_err();
    assert!(err.contains("未松开"), "{err}");

    // 反例 3：插入孤立松开事件，导致松开未配对。
    let mut val: serde_json::Value = serde_json::from_str(&sample_raw).unwrap();
    val["events"].as_array_mut().unwrap().push(serde_json::json!({
        "kind": "button",
        "at_ms": 99999,
        "key": "B",
        "pressed": false
    }));
    let err = validate_fixture(sample_name, &val.to_string()).unwrap_err();
    assert!(err.contains("未按下的键"), "{err}");

    // 反例 4：摇杆推偏后未回中。
    let mut val: serde_json::Value = serde_json::from_str(&sample_raw).unwrap();
    val["events"].as_array_mut().unwrap().push(serde_json::json!({
        "kind": "stick",
        "at_ms": 99999,
        "side": "left",
        "x": 128,
        "y": 0
    }));
    let err = validate_fixture(sample_name, &val.to_string()).unwrap_err();
    assert!(err.contains("摇杆未回中"), "{err}");

    // 复制全部文件（含 manifest.json）到临时目录，测试清单级反例。
    let copy_all = |tag: &str| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp = std::env::temp_dir().join(format!(
            "frlg-flow-ref-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&temp).unwrap();
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                fs::copy(&path, temp.join(path.file_name().unwrap())).unwrap();
            }
        }
        temp
    };

    // 反例 5（P2-1）：把单个事件往后改 1 ms（1550 -> 1551），顺序与配对均仍合法，
    // 仅结构检查会放行，但 manifest.json SHA-256 校验必须拦住。
    let temp_shift = copy_all("plus1ms");
    let shifted_raw = sample_raw.replacen("\"at_ms\": 1550", "\"at_ms\": 1551", 1);
    assert_ne!(shifted_raw, sample_raw, "反例样本应包含 at_ms: 1550");
    assert!(
        validate_fixture(sample_name, &shifted_raw).is_ok(),
        "+1 ms 偏移保持顺序与配对合法，单文件结构检查本身会通过"
    );
    fs::write(temp_shift.join(sample_name), shifted_raw.as_bytes()).unwrap();
    let err = load_and_validate_dir(&temp_shift).unwrap_err();
    let _ = fs::remove_dir_all(&temp_shift);
    assert!(err.contains("SHA-256"), "{err}");

    // 反例 6：删除其中一份对照文件，确认完整性校验失败。
    let temp_missing = copy_all("missing");
    fs::remove_file(temp_missing.join(sample_name)).unwrap();
    let err = load_and_validate_dir(&temp_missing).unwrap_err();
    let _ = fs::remove_dir_all(&temp_missing);
    assert!(err.contains("缺少 1 份"), "{err}");
}
