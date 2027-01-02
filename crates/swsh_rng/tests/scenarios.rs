//! 校验向量提取器的场景清单 `tests/extractor/scenarios.json`。
//!
//! 提取要在另一台装了 .NET 的机器上跑，清单写错或漏了场景就得重跑一趟。这里先用入库的遭遇表
//! 查清单有没有写错，再查设计稿第 5.3 节覆盖矩阵里的每一格都有场景。某个分支在结果里确实出现过，
//! 由提取器按清单里的 `expect` 检查。

use std::collections::HashSet;

use serde_json::Value;
use swsh_rng::encounter::{
    self, GenderRatio, SlotTable, Species, StaticEncounter, Type, Version, Weather, WildKind,
};

fn scenarios() -> Value {
    serde_json::from_str(include_str!("extractor/scenarios.json")).unwrap()
}

fn list(value: &Value) -> &Vec<Value> {
    value.as_array().unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn enabled(value: &Value) -> bool {
    value.as_bool().unwrap()
}

/// 一个旷野场景用到的表。
enum Table {
    Static(&'static StaticEncounter),
    Wild(WildKind, &'static SlotTable),
}

/// 找出场景对应的表。区域、天气、物种有一样不存在就失败。
fn table(case: &Value) -> Table {
    let name = &case["name"];
    let version = match text(&case["game"]) {
        "Sword" => Version::Sword,
        "Shield" => Version::Shield,
        other => panic!("{name}：不认识的版本 {other}"),
    };
    let weather = Weather::from_key(text(&case["weather"])).unwrap();
    let area = text(&case["area"]);
    let kind = match text(&case["kind"]) {
        "symbol" => WildKind::Symbol,
        "hidden" => WildKind::Hidden,
        "fishing" => WildKind::Fishing,
        "static" => {
            let areas = encounter::static_areas(version);
            let found = areas.iter().find(|entry| entry.key == area);
            let found = found.and_then(|area| area.table(weather));
            let found = found.unwrap_or_else(|| panic!("{name}：没有这张定点表"));
            let species = text(&case["species"]);
            let entry = found.iter().find(|entry| entry.species.key == species);
            return Table::Static(entry.unwrap_or_else(|| panic!("{name}：表里没有 {species}")));
        }
        other => panic!("{name}：不认识的类型 {other}"),
    };
    assert!(case["species"].is_null(), "{name}：只有定点要写目标物种");
    let areas = encounter::wild_areas(version, kind);
    let found = areas.iter().find(|entry| entry.key == area);
    let found = found.and_then(|area| area.table(weather));
    Table::Wild(kind, found.unwrap_or_else(|| panic!("{name}：没有这张表")))
}

fn wild_species(table: &SlotTable) -> impl Iterator<Item = &'static Species> {
    table.slots.iter().map(|slot| slot.species)
}

/// 属性吸引类特性对应的属性。
fn pulled_type(lead: &str) -> Option<Type> {
    Some(match lead {
        "Magnet Pull" => Type::Steel,
        "Lightning Rod" | "Static" => Type::Electric,
        "Flash Fire" => Type::Fire,
        "Storm Drain" => Type::Water,
        "Harvest" => Type::Grass,
        _ => return None,
    })
}

#[test]
fn every_scenario_can_run_upstream() {
    let scenarios = scenarios();
    let mut names = HashSet::new();
    for group in ["overworld", "loto", "cramomatic"] {
        for case in list(&scenarios[group]) {
            let name = text(&case["name"]);
            assert!(names.insert(name.to_owned()), "{name} 重名");
            let state = list(&case["state"]);
            assert_eq!(state.len(), 2, "{name}");
            let words = state.iter().map(|word| {
                assert_eq!(text(word).len(), 16, "{name}");
                u64::from_str_radix(text(word), 16).unwrap()
            });
            assert!(words.fold(0, |all, word| all | word) != 0, "{name}：全零");
            assert!(
                Weather::from_key(text(&case["weather"])).is_some(),
                "{name}"
            );
        }
    }
    for case in list(&scenarios["overworld"]) {
        let name = &case["name"];
        let table = table(case);
        let filter = &case["filter"];
        // 上游满 1000 行就停而且不提示。开了筛选的场景由提取器检查行数。
        if filter.is_null() {
            assert_eq!(case["last"], 999, "{name}：要取满 1000 帧");
        } else if let Some(species) = filter["species"].as_str() {
            let Table::Wild(_, table) = table else {
                panic!("{name}：定点的物种由目标决定，不另外筛选");
            };
            assert!(
                wild_species(table).any(|entry| entry.key == species),
                "{name}"
            );
        }
        for slot in list(&case["dex_rec"]) {
            assert!(
                slot.is_null() || encounter::species(text(slot)).is_some(),
                "{name}"
            );
        }
        // 两段雨点互斥，与上游界面一致：飞入区域时只有加载那段，不飞时只有遭遇前那段。
        if !case["rain"].is_null() {
            let unused = if case["fly"].is_null() {
                "area_load"
            } else {
                "encounter"
            };
            assert_eq!(case["rain"][unused], 0, "{name}");
        }
    }
    for case in list(&scenarios["loto"]) {
        for id in list(&case["ids"]) {
            let id = text(id);
            assert!(
                id.len() == 6 && id.bytes().all(|byte| byte.is_ascii_digit()),
                "{id}"
            );
        }
    }
}

/// 一个场景盖住了覆盖矩阵里的哪些格子。
fn covered(case: &Value) -> Vec<String> {
    let lead = text(&case["lead"]);
    let (kind, table) = match table(case) {
        Table::Static(entry) => return covered_static(case, entry, lead),
        Table::Wild(kind, table) => (text(&case["kind"]), (kind, table).1),
    };
    let mut tags = vec![kind.to_owned(), format!("{kind} {}", text(&case["game"]))];
    let mut tag = |what: String| tags.push(format!("{kind} {what}"));
    common(case, &mut tag);

    if let Some(pulled) = pulled_type(lead) {
        let size = wild_species(table)
            .filter(|entry| entry.types.contains(&pulled))
            .count();
        tag(format!("吸引 {}", size.min(2)));
        tag(format!("队首 {lead}"));
    }
    let boosted = matches!(lead, "Super Luck" | "Compound Eyes");
    for species in wild_species(table) {
        let form = match species.held_items {
            [None, None] => "不带",
            [Some(a), Some(b)] if a == b => "相同",
            [Some(_), Some(_)] => "不同",
            [None, Some(_)] => "空先",
            [Some(_), None] => "空后",
        };
        tag(format!("持有物 {form} {boosted}"));
        if case["kos"] != 0 {
            tag(format!("蛋招式 {}", species.egg_moves.len().min(2)));
        }
    }
    let recommended: Vec<_> = list(&case["dex_rec"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if recommended.is_empty() {
        tag("推荐 空".to_owned());
    }
    for species in recommended {
        let present = wild_species(table).any(|entry| entry.key == species);
        tag(format!("推荐 {present}"));
    }
    tag(format!("击败数 {}", case["kos"]));
    tag(format!("等级固定 {}", table.min_level == table.max_level));
    let rate = match lead {
        "Illuminate" | "Arena Trap" | "No Guard" => "提高",
        "Stench" | "Quick Feet" | "White Smoke" | "Infiltrator" => "降低",
        _ => "不变",
    };
    tag(format!("遇敌率 {rate}"));
    tags
}

fn covered_static(case: &Value, entry: &StaticEncounter, lead: &str) -> Vec<String> {
    let mut tags = vec![
        "static".to_owned(),
        format!("static {}", text(&case["game"])),
    ];
    let mut tag = |what: String| tags.push(format!("static {what}"));
    common(case, &mut tag);
    tag(format!(
        "锁定 特性{} 闪光{} 性别{}",
        entry.locked_ability.is_some(),
        entry.shiny_locked,
        entry.gender_locked
    ));
    if let Some(index) = entry.locked_ability {
        tag(format!("锁定特性 {index}"));
    }
    tag(format!("保底 {}", entry.guaranteed_ivs));
    if lead == "Cute Charm" {
        let ratio = match entry.species.gender_ratio {
            GenderRatio::Genderless => "无性别",
            GenderRatio::MaleOnly => "纯雄",
            GenderRatio::FemaleOnly => "纯雌",
            GenderRatio::Mixed => "两种",
        };
        tag(format!("迷人之躯 {ratio}"));
        tag(format!("迷人之躯 锁性别{}", entry.gender_locked));
    }
    tags
}

/// 四类遭遇都有的开关。
fn common(case: &Value, tag: &mut impl FnMut(String)) {
    let lead = text(&case["lead"]);
    if matches!(lead, "" | "Synchronize" | "Cute Charm") {
        tag(format!("队首 {lead}"));
    }
    for charm in ["shiny_charm", "mark_charm"] {
        tag(format!("{charm} {}", enabled(&case[charm])));
    }
    tag(format!("天气证章 {}", case["weather"] != "Normal Weather"));
    for switch in ["menu_close", "rain", "fly"] {
        tag(format!("{switch} {}", !case[switch].is_null()));
    }
    if case["menu_close"]["holding"] == true {
        tag("按住方向".to_owned());
    }
    if !case["rain"].is_null() {
        tag(format!("雨天 {}", text(&case["weather"])));
    }
    if case["origin"] != 0 {
        tag("起点不为零".to_owned());
    }
}

#[test]
fn unfiltered_scenarios_fill_the_coverage_matrix() {
    let scenarios = scenarios();
    let covered: HashSet<String> = list(&scenarios["overworld"])
        .iter()
        .filter(|case| case["filter"].is_null())
        .flat_map(covered)
        .collect();

    let mut wanted = Vec::new();
    for kind in ["static", "symbol", "hidden", "fishing"] {
        for what in [
            "Sword",
            "Shield",
            "队首 ",
            "队首 Synchronize",
            "队首 Cute Charm",
            "shiny_charm true",
            "shiny_charm false",
            "mark_charm true",
            "mark_charm false",
            "天气证章 true",
            "天气证章 false",
            "menu_close true",
            "menu_close false",
            "rain true",
            "fly true",
            "雨天 Thunderstorm",
        ] {
            wanted.push(format!("{kind} {what}"));
        }
    }
    for kind in ["symbol", "hidden", "fishing"] {
        for what in [
            "吸引 0",
            "吸引 1",
            "吸引 2",
            "推荐 空",
            "推荐 true",
            "推荐 false",
        ] {
            wanted.push(format!("{kind} {what}"));
        }
    }
    wanted.extend(
        [
            // 数据里出现的五种锁定组合，加上什么都不锁。
            "static 锁定 特性false 闪光false 性别false",
            "static 锁定 特性true 闪光false 性别false",
            "static 锁定 特性true 闪光true 性别false",
            "static 锁定 特性false 闪光true 性别false",
            "static 锁定 特性false 闪光false 性别true",
            "static 锁定 特性true 闪光false 性别true",
            "static 锁定特性 0",
            "static 锁定特性 1",
            "static 锁定特性 2",
            "static 保底 0",
            "static 保底 3",
            "static 迷人之躯 无性别",
            "static 迷人之躯 纯雄",
            "static 迷人之躯 纯雌",
            "static 迷人之躯 两种",
            "static 迷人之躯 锁性别true",
            "static 迷人之躯 锁性别false",
            "static 按住方向",
            "static 雨天 Raining",
            "static 起点不为零",
            "symbol 按住方向",
            "symbol 雨天 Raining",
            "symbol 起点不为零",
            "symbol 队首 Magnet Pull",
            "symbol 队首 Lightning Rod",
            "symbol 队首 Static",
            "symbol 队首 Flash Fire",
            "symbol 队首 Storm Drain",
            "symbol 队首 Harvest",
            "symbol 等级固定 true",
            "symbol 等级固定 false",
            "symbol 蛋招式 0",
            "symbol 蛋招式 1",
            "symbol 蛋招式 2",
            "hidden 雨天 Raining",
            "hidden 遇敌率 提高",
            "hidden 遇敌率 降低",
            "hidden 遇敌率 不变",
            "fishing 击败数 500",
            "fishing 蛋招式 2",
        ]
        .map(str::to_owned),
    );
    for kos in [0, 1, 20, 50, 100, 200, 300, 500] {
        wanted.push(format!("symbol 击败数 {kos}"));
    }
    for form in ["不带", "相同", "不同", "空先", "空后"] {
        for boosted in [false, true] {
            wanted.push(format!("symbol 持有物 {form} {boosted}"));
        }
    }
    let missing: Vec<_> = wanted
        .iter()
        .filter(|tag| !covered.contains(*tag))
        .collect();
    assert!(missing.is_empty(), "没有场景覆盖：{missing:#?}");
}

#[test]
fn every_filter_has_a_scenario() {
    let scenarios = scenarios();
    let mut covered = HashSet::new();
    for case in list(&scenarios["overworld"]) {
        let filter = &case["filter"];
        // 锁闪的定点配闪光筛选是故意与上游不同的地方，另有一条测试。
        if filter.is_null() || text(&case["name"]).starts_with("deviation-") {
            continue;
        }
        for field in ["aura", "shiny", "scale", "mark", "iv_mode"] {
            for value in list(&filter[field]) {
                covered.insert(format!("{field} {}", text(value)));
            }
        }
        if let Some(nature) = filter["nature"].as_str() {
            covered.insert(format!("nature 同步{}", case["lead"] == "Synchronize"));
            covered.insert(format!("nature {nature}"));
        }
        if !filter["species"].is_null() {
            covered.insert(format!("species {}", text(&case["kind"])));
        }
        if enabled(&filter["rare_ec"]) {
            covered.insert("rare_ec".to_owned());
        }
        if filter["max_step"] != 0 {
            assert_eq!(case["kind"], "hidden", "{}", case["name"]);
            covered.insert(format!("max_step {}", filter["max_step"]));
        }
    }
    let wanted = [
        "scale XXXS",
        "scale XXS",
        "scale XS",
        "scale S",
        "scale M",
        "scale L",
        "scale XL",
        "scale XXL",
        "scale XXXL",
        "scale MinOrMax",
        "shiny Star",
        "shiny Square",
        "shiny None",
        "iv_mode Range",
        "iv_mode Or",
        "species symbol",
        "species hidden",
        "species fishing",
        "aura Brilliant",
        "aura None",
        "mark Rare",
        "mark Uncommon",
        "mark Time",
        "mark Weather",
        "mark Fishing",
        "mark Rowdy",
        "mark Slump",
        "mark -",
        // 性格表的第一个和最后一个。
        "nature Hardy",
        "nature Quirky",
        "nature 同步true",
        "nature 同步false",
        "rare_ec",
        "max_step 1",
        "max_step 2",
    ];
    let missing: Vec<_> = wanted
        .iter()
        .filter(|tag| !covered.contains(**tag))
        .collect();
    assert!(missing.is_empty(), "没有场景覆盖：{missing:?}");
}

/// 上游对锁闪的定点不看闪光筛选，本项目会筛掉。这一类单独命名，免得混进普通对拍。
#[test]
fn shiny_locked_targets_with_a_shiny_filter_are_marked_as_deviations() {
    let scenarios = scenarios();
    let mut deviations = HashSet::new();
    for case in list(&scenarios["overworld"]) {
        let locked = matches!(table(case), Table::Static(entry) if entry.shiny_locked);
        let filtered = case["filter"]["shiny"]
            .as_array()
            .is_some_and(|kinds| !kinds.is_empty());
        let marked = text(&case["name"]).starts_with("deviation-");
        assert_eq!(marked, locked && filtered, "{}", case["name"]);
        if marked {
            let kinds = list(&case["filter"]["shiny"]);
            deviations.insert(kinds.contains(&Value::from("None")));
        }
    }
    assert_eq!(deviations.len(), 2, "勾了“不闪”和没勾的都要有");
}

#[test]
fn item_scenarios_cover_both_machines() {
    let scenarios = scenarios();
    let loto = list(&scenarios["loto"]);
    let ids = |case: &Value| list(&case["ids"]).len();
    assert!(loto.iter().any(|case| ids(case) == 0));
    assert!(loto.iter().any(|case| ids(case) > 1));
    assert!(
        loto.iter()
            .flat_map(|case| list(&case["ids"]))
            .any(|id| text(id).starts_with('0')),
        "要有不足 6 位、左边补零的 ID"
    );
    // (有糖饰, 四个相同)
    let inputs: HashSet<_> = list(&scenarios["cramomatic"])
        .iter()
        .map(|case| {
            let inputs = list(&case["inputs"]);
            assert_eq!(inputs.len(), 4, "{}", case["name"]);
            let sweet = inputs.contains(&Value::from("SweetIngredient"));
            (sweet, inputs.iter().all(|input| *input == inputs[0]))
        })
        .collect();
    assert_eq!(inputs.len(), 4, "糖饰与球果、相同与不同要交叉齐全");
}

#[test]
fn basic_groups_cover_what_the_kernel_uses() {
    let scenarios = scenarios();
    let bounds: HashSet<_> = list(&scenarios["prng"]["bounds"])
        .iter()
        .map(|bound| bound.as_u64().unwrap())
        .collect();
    for bound in [
        1,
        2,
        4,
        6,
        10,
        20,
        25,
        28,
        32,
        50,
        61,
        91,
        100,
        128,
        129,
        361,
        1000,
        20001,
        0xFFFF_FFFF,
    ] {
        assert!(bounds.contains(&bound), "缺上界 {bound}");
    }
    let steps: HashSet<u64> = list(&scenarios["jump"]["steps"])
        .iter()
        .map(|steps| text(steps).parse().unwrap())
        .collect();
    for wanted in [0, 1, 127, 128, 129, 1 << 20, 1 << 40, (1 << 63) + 5] {
        assert!(steps.contains(&wanted), "缺步数 {wanted}");
    }
    assert_eq!(scenarios["menu_close"]["max_npcs"], 30);
    let agrees: HashSet<_> = list(&scenarios["reidentify"])
        .iter()
        .map(|case| enabled(&case["agrees"]))
        .collect();
    assert_eq!(agrees.len(), 2, "与上游一致的和触发上游瑕疵的都要有");
}
