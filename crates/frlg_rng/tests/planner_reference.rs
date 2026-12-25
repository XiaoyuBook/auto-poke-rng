//! 自动方案与原版逐项对拍。
//!
//! `fixtures/planner-reference.json` 由 frlg-auto-rng 提交 `c99cba4e3e8b` 的
//! `automation/planner.py` 生成，用例与 auto-poke-rng-archive `tools/freeze-frlg-planner.py`
//! 相同（103 项）。与归档版的差别只有两处：野生普通路线的支持说明文字，以及
//! 七岛遗迹按房间区分的地点名；本仓库以原版为准。

use frlg_rng::planner::{PlanRequest, search_best_plan};
use serde_json::{Value, json};

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn request(input: &Value) -> PlanRequest {
    let ints = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap())
            .collect()
    };
    PlanRequest {
        game: text(&input["game"]),
        tid: input["tid"].as_i64().unwrap(),
        sid: input["sid"].as_i64().unwrap(),
        method: text(&input["method"]),
        category: text(&input["category"]),
        location: text(&input["location"]),
        pokemon: text(&input["pokemon"]),
        max_advances: input["max_advances"].as_i64().unwrap(),
        min_advances: input["min_advances"].as_i64().unwrap(),
        iv_min: ints(&input["iv_min"]),
        iv_max: ints(&input["iv_max"]),
        shiny: text(&input["shiny"]),
        nature: text(&input["nature"]),
        gender: text(&input["gender"]),
        ability: text(&input["ability"]),
        hidden_type: text(&input["hidden_type"]),
        initial_seed_result_count: input["initial_seed_result_count"].as_i64().unwrap(),
        max_iv_combinations: input["max_iv_combinations"].as_i64().unwrap(),
        seed_mode: input["seed_mode"].as_i64(),
        direct_mode: input["direct_mode"].as_bool().unwrap(),
        direct_seed: input["direct_seed"].as_str().map(str::to_owned),
        direct_advances: input["direct_advances"].as_i64(),
        dunsparce_three_segment: input["dunsparce_three_segment"].as_bool().unwrap_or(false),
    }
}

#[test]
fn plans_match_original_planner() {
    let path = format!(
        "{}/tests/fixtures/planner-reference.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(cases.len(), 103);
    let mut failures = Vec::new();
    for case in &cases {
        let id = case["id"].as_str().unwrap();
        let input = &case["input"];
        let mut expected = case.get("result").map_or_else(
            || json!({ "error": case["error"] }),
            |r| json!({ "result": r }),
        );
        // Rust 的布尔字段无法装下非布尔值，原版对此报的错误由类型系统在编译期排除。
        if !input["dunsparce_three_segment"].is_boolean() {
            assert_eq!(case["error"]["message"], "土龙弟弟三节形态筛选必须是布尔值");
            continue;
        }
        // FR-69/70：只对已登记的上游差异使用独立期望，其余字段仍逐一核对。
        if input["pokemon"] == "Unown" {
            expected = json!({"error":{"type":"ValueError","message":"未知图腾需要按字母生成 PID，暂不支持搜索或运行"}});
        } else if id.starts_with("roamer/") {
            let first = cases.iter().find(|c| c["id"] == "roamer/Static 1").unwrap();
            expected["result"] = first["result"].clone();
            expected["result"]["request"]["method"] = input["method"].clone();
            expected["result"]["target"]["method"] = input["method"].clone();
            expected["result"]["target"]["pid"] = json!("C6375007");
            expected["result"]["target"]["nature"] = json!("Timid");
        }
        let req = request(input);
        let outcome = if case["method"] == "frlg.validate" {
            req.validate().map(|()| json!({ "valid": true }))
        } else {
            search_best_plan(&req, &|| false).and_then(|plan| plan.to_json())
        };
        let actual = match outcome {
            Ok(value) => json!({ "result": value }),
            Err(error) => {
                json!({ "error": { "type": error.python_type(), "message": error.to_string() } })
            }
        };
        if actual != expected {
            failures.push(format!("{id}\n  期望 {expected}\n  实际 {actual}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} 项不一致：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// 由能力值反推个体值：`fixtures/iv-from-stats-reference.json` 为原版 `iv_calculator`
/// 对 400 组随机观察（含错误读数、小写性格名、逐次努力值）的输出。
#[test]
fn iv_ranges_match_original_calculator() {
    use frlg_rng::stats::{EffortValues, StatObservation, iv_range_from_stats};
    let path = format!(
        "{}/tests/fixtures/iv-from-stats-reference.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let six = |v: &Value| -> [u16; 6] { std::array::from_fn(|i| v[i].as_u64().unwrap() as u16) };
    for (index, case) in cases.iter().enumerate() {
        let observations: Vec<StatObservation> = case["observations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| StatObservation {
                nature: text(&o["nature"]),
                level: o["level"].as_u64().unwrap() as u8,
                stats: six(&o["stats"]),
            })
            .collect();
        let effort = match case["per_observation_effort"].as_array() {
            Some(list) => EffortValues::PerObservation(list.iter().map(six).collect()),
            None => EffortValues::Constant(six(&case["effort"])),
        };
        let base = six(&case["base_stats"]).map(|v| v as u8);
        let actual = match iv_range_from_stats(&observations, base, &effort) {
            Ok((lo, hi)) => json!({ "min": lo, "max": hi }),
            Err(message) => json!({ "error": message }),
        };
        assert_eq!(actual, case["result"], "第 {index} 项");
    }
}

#[test]
fn fr70_unown_is_rejected_before_search_and_direct_planning() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/planner-reference.json")).unwrap();
    for case in cases.iter().filter(|c| c["input"]["pokemon"] == "Unown") {
        for direct in [false, true] {
            let mut query = request(&case["input"]);
            query.direct_mode = direct;
            query.direct_seed = Some("7422".into());
            query.direct_advances = Some(25296);
            assert!(
                search_best_plan(&query, &|| false)
                    .is_err_and(|e| e.to_string().contains("未知图腾"))
            );
        }
    }
}

#[test]
fn fr83_minimum_is_applied_before_limiting_routes() {
    // 同一目标的最短路线只有 33 帧，后续仍有可行路线。限制取一条不应丢掉目标。
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/planner-reference.json")).unwrap();
    let en = cases.iter().find(|c| c["id"] == "roamer/Static 1").unwrap();
    for min in [34, 3000, 10000] {
        let mut req = request(&en["input"]);
        req.min_advances = min;
        let first = search_best_plan(&req, &|| false).unwrap();
        assert_eq!(first.feasible_routes, first.matching_outcomes);
        req.initial_seed_result_count = 10;
        let more = search_best_plan(&req, &|| false).unwrap();
        assert_eq!(first.initial_seed.advances, more.initial_seed.advances);
        assert_eq!(first.initial_seed, more.initial_seed);
        assert!(first.seed_mode().is_some());
    }
}
