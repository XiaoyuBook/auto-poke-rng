//! 四类旷野遭遇和筛选，逐帧对照 owoow 实跑的结果。

mod support;

use serde_json::Value;
use support::{
    setups::{filter_of, rows_of},
    vectors::{Table, check_all, load, scenarios},
};
use swsh_rng::{
    encounter::Type,
    filter::Filter,
    generate::{BrilliantOdds, LeadAbility, NATURES, Shiny},
};

fn cases() -> Vec<Value> {
    scenarios()["overworld"].as_array().unwrap().clone()
}

fn name(case: &Value) -> &str {
    case["name"].as_str().unwrap()
}

/// 不带筛选的场景，按类型各成一个文件。
fn check_kind(kind: &str) {
    let cases = cases();
    let unfiltered = cases
        .iter()
        .filter(|case| case["kind"] == kind && case["filter"].is_null());
    let actual = unfiltered.map(|case| (name(case).to_owned(), rows_of(case, &Filter::default())));
    check_all(&load(kind), actual);
}

#[test]
fn static_encounters_match_upstream() {
    check_kind("static");
}

#[test]
fn symbol_encounters_match_upstream() {
    check_kind("symbol");
}

#[test]
fn hidden_encounters_match_upstream() {
    check_kind("hidden");
}

#[test]
fn fishing_encounters_match_upstream() {
    check_kind("fishing");
}

#[test]
fn filters_match_upstream() {
    let cases = cases();
    let filtered = cases.iter().filter(|case| !case["filter"].is_null());
    let actual = filtered.map(|case| {
        let filter = filter_of(case);
        let rows = rows_of(case, &filter);
        if !name(case).starts_with("deviation-") || filter.shiny.contains(&Shiny::None) {
            return (name(case).to_owned(), rows);
        }
        // 设计稿第 3.7 节：锁闪的定点只勾方块或星形时，上游不看这一项、返回全部帧，本项目返回空集。
        // 空集在这里断言；交给比对的是不筛选的结果，证明上游给出的确实是全部帧。
        assert_eq!(rows, Vec::<String>::new(), "{}", name(case));
        let unfiltered = rows_of(case, &Filter::default());
        assert_eq!(unfiltered.len(), 500);
        (name(case).to_owned(), unfiltered)
    });
    check_all(&load("filters"), actual);
    let deviations = cases
        .iter()
        .filter(|case| name(case).starts_with("deviation-"));
    assert_eq!(deviations.count(), 5);
}

/// 接入设计第 5.5 节的样例帧，写成字面量。它们由评审实跑和独立脚本各算过一遍，不经过提取器。
#[test]
fn cross_checked_samples() {
    let cases = cases();
    let rows = |wanted: &str| {
        let case = cases.iter().find(|case| name(case) == wanted).unwrap();
        rows_of(case, &Filter::default())
    };
    let cells = |row: &str, range: std::ops::Range<usize>| {
        row.split('|').collect::<Vec<_>>()[range].join("|")
    };
    let fixed = rows("sample-static");
    let expected = [
        (
            0,
            "8",
            "Bronzong|46|-|-|Modest|Heatproof (2)|-|306D6B74|B16599E7|10/16/31/5/23/16|86|-",
        ),
        (
            3,
            "7",
            "Bronzong|46|-|-|Modest|Levitate (1)|-|34084E93|D9EABD09|7/12/9/26/30/3|118|-",
        ),
    ];
    for (advances, jump, individual) in expected {
        assert_eq!(cells(&fixed[advances], 1..2), jump);
        assert_eq!(cells(&fixed[advances], 4..5), "S");
        assert_eq!(cells(&fixed[advances], 6..18), individual);
    }

    let symbol = rows("sample-symbol");
    for (row, (jump, level)) in symbol
        .iter()
        .zip([(61, 7), (60, 7), (59, 7), (63, 8), (62, 8)])
    {
        assert_eq!(cells(row, 1..2), jump.to_string());
        assert_eq!(cells(row, 6..8), format!("Wingull|{level}"));
    }
    assert_eq!(
        cells(&symbol[0], 8..19),
        "-|F|Lax|Hydration (2)|Pretty Feather|C6751332|E91CF13C|19/15/12/18/21/23|64|-|N"
    );
    // 取数会在中途重新对齐，所以这两帧只有等级与第 0 帧不同。
    for later in [3, 4] {
        assert_eq!(cells(&symbol[later], 8..20), cells(&symbol[0], 8..20));
    }

    let hidden = rows("sample-hidden");
    let jumps = hidden[..5].iter().map(|row| cells(row, 1..2));
    assert_eq!(jumps.collect::<Vec<_>>(), ["44", "43", "42", "43", "45"]);
    let expected = [
        (
            0,
            "2|Joltik|8|-|F|Hasty|Compound Eyes (1)|-|FC1F0BB9|C26FF9C4|24/23/4/21/19/8",
            "Uncommon",
        ),
        (
            3,
            "1|Joltik|7|-|F|Modest|Compound Eyes (1)|-|D9405C09|F620CAA7|30/28/17/4/29/26",
            "-",
        ),
    ];
    for (advances, individual, mark) in expected {
        assert_eq!(cells(&hidden[advances], 5..16), individual);
        assert_eq!(cells(&hidden[advances], 17..18), mark);
    }

    // 气场出了、蛋招式恰好一个：照上游不给招式，等级取表的上限。
    let aura = rows("sample-aura");
    let first = aura
        .iter()
        .find(|row| cells(row, 6..7) == "Yamask-1" && cells(row, 18..19) == "Y")
        .unwrap();
    assert_eq!(cells(first, 0..1), "326");
    assert_eq!(cells(first, 7..8), "33");
    assert_eq!(cells(first, 19..20), "-");
}

/// 队首特性分类、气场概率、暗雷遭遇率和性格顺序。
#[test]
fn constants_match_upstream() {
    let tables = load("encounters");
    let check = |name: &str, rows: Vec<String>| {
        let table: &Table = tables.iter().find(|table| table.name == name).unwrap();
        table.check(&rows);
    };
    let effect = |lead: LeadAbility| match lead {
        LeadAbility::TypePulling(pulled) => ("TypePulling".to_owned(), Some(pulled)),
        other => (format!("{other:?}"), None::<Type>),
    };
    let mut abilities: Vec<_> = LeadAbility::ABILITIES
        .iter()
        .map(|(ability, lead)| {
            let (effect, pulled) = effect(*lead);
            let pulled = pulled.map_or_else(String::new, |pulled| format!("{pulled:?}"));
            format!("{ability}|{effect}|{pulled}")
        })
        .collect();
    abilities.sort();
    check("lead_abilities", abilities);
    let kos = [
        0, 1, 19, 20, 49, 50, 99, 100, 199, 200, 299, 300, 499, 500, 999,
    ];
    let odds = kos.map(|kos| {
        let odds = BrilliantOdds::of(kos);
        format!("{kos}|{}|{}", odds.per_mille, odds.extra_shiny_rolls)
    });
    check("brilliant", odds.to_vec());
    let rates = [
        LeadAbility::NoEffect,
        LeadAbility::IncreaseEncounterRate,
        LeadAbility::DecreaseEncounterRate,
    ]
    .into_iter()
    .flat_map(|lead| {
        (0..8)
            .map(move |failed| format!("{lead:?}|{failed}|{}", lead.hidden_encounter_rate(failed)))
    });
    check("hidden_rate", rates.collect());
    check("natures", NATURES.map(str::to_owned).to_vec());
}
