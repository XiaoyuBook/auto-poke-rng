//! 对照表的覆盖、格式、不重名和全角折算（设计稿第 4.4 节的四条验收）。

use std::collections::{BTreeSet, HashMap};

use super::*;
use crate::encounter::{
    Species, Version, Weather, WildKind, recommendable_species, static_areas, wild_areas,
};

const VERSIONS: [Version; 2] = [Version::Sword, Version::Shield];

fn wild_species(kinds: &[WildKind]) -> impl Iterator<Item = &'static Species> {
    VERSIONS
        .into_iter()
        .flat_map(move |version| {
            kinds
                .iter()
                .flat_map(move |&kind| wild_areas(version, kind))
        })
        .flat_map(|area| &area.tables)
        .flat_map(|(_, table)| table.slots.iter().map(|slot| slot.species))
}

fn static_species() -> impl Iterator<Item = &'static Species> {
    VERSIONS
        .into_iter()
        .flat_map(static_areas)
        .flat_map(|area| &area.tables)
        .flat_map(|(_, table)| table.iter().map(|entry| entry.species))
}

const ALL_WILD: [WildKind; 3] = [WildKind::Symbol, WildKind::Hidden, WildKind::Fishing];
/// 有气场的两类，只有它们会附带蛋招式。
const WITH_AURA: [WildKind; 2] = [WildKind::Symbol, WildKind::Fishing];

/// 程序用到的全部键，由入库的数据推出，不另写清单。
fn used_keys() -> Vec<(Category, BTreeSet<&'static str>)> {
    let encountered: Vec<_> = wild_species(&ALL_WILD).chain(static_species()).collect();
    let areas = VERSIONS
        .into_iter()
        .flat_map(|version| {
            let wild = ALL_WILD
                .into_iter()
                .flat_map(move |kind| wild_areas(version, kind));
            wild.map(|area| area.key)
                .chain(static_areas(version).iter().map(|area| area.key))
        })
        .collect();
    let species = encountered
        .iter()
        .copied()
        .chain(recommendable_species())
        .map(|it| it.key);
    let items =
        wild_species(&ALL_WILD).flat_map(|species| species.held_items.into_iter().flatten());
    let moves = wild_species(&WITH_AURA)
        .filter(|species| species.egg_moves.len() > 1)
        .flat_map(|species| species.egg_moves.iter().copied());
    vec![
        (Category::Species, species.collect()),
        (Category::Area, areas),
        (Category::Weather, Weather::ALL.map(Weather::key).into()),
        (
            Category::Ability,
            encountered
                .iter()
                .flat_map(|species| species.abilities)
                .collect(),
        ),
        (Category::Item, items.collect()),
        (Category::Move, moves.collect()),
        (Category::Nature, NATURES.into()),
        (Category::Mark, MARKS.into()),
    ]
}

const NATURES: [&str; 25] = [
    "Hardy", "Lonely", "Brave", "Adamant", "Naughty", "Bold", "Docile", "Relaxed", "Impish", "Lax",
    "Timid", "Hasty", "Serious", "Jolly", "Naive", "Modest", "Mild", "Quiet", "Bashful", "Rash",
    "Calm", "Gentle", "Sassy", "Careful", "Quirky",
];

/// 稀有、不常见、钓鱼、28 个性格证章，以及上游合并上报的时间、天气两类。
const MARKS: [&str; 33] = [
    "Rare",
    "Uncommon",
    "Fishing",
    "Time",
    "Weather",
    "Rowdy",
    "AbsentMinded",
    "Jittery",
    "Excited",
    "Charismatic",
    "Calmness",
    "Intense",
    "ZonedOut",
    "Joyful",
    "Angry",
    "Smiley",
    "Teary",
    "Upbeat",
    "Peeved",
    "Intellectual",
    "Ferocious",
    "Crafty",
    "Scowling",
    "Kindly",
    "Flustered",
    "PumpedUp",
    "ZeroEnergy",
    "Prideful",
    "Unsure",
    "Humble",
    "Thorny",
    "Vigor",
    "Slump",
];

#[test]
fn every_key_the_program_uses_has_a_name() {
    let mut counts = Vec::new();
    for (category, keys) in used_keys() {
        for key in &keys {
            assert!(zh(category, key).is_some(), "{category:?} 缺 {key:?}");
        }
        counts.push(keys.len());
    }
    // 数字变了说明数据或推导规则变了，要同步设计稿。
    assert_eq!(counts, [697, 128, 9, 200, 66, 217, 25, 33]);
    let encountered: BTreeSet<_> = wild_species(&ALL_WILD)
        .chain(static_species())
        .map(|species| species.key)
        .collect();
    assert_eq!(encountered.len(), 526);
    assert_eq!(
        encountered
            .iter()
            .filter(|key| crate::encounter::species(key).unwrap().is_form())
            .count(),
        33
    );
}

#[test]
fn the_table_has_the_expected_size() {
    let sizes = table().each_ref().map(HashMap::len);
    assert_eq!(sizes, [784, 128, 9, 242, 100, 225, 25, 51]);
    // 物种键就是个体数据的全集。
    assert!(
        crate::encounter::all_species()
            .iter()
            .all(|it| zh(Category::Species, it.key).is_some())
    );
}

/// 同一类里两个键不能同名，否则界面上分不开。证章的四对是同一个证章的两种拼法。
#[test]
fn names_are_unique_within_a_category() {
    let aliases = [
        ["Absent-Minded", "AbsentMinded"],
        ["Zoned-Out", "ZonedOut"],
        ["Pumped-Up", "PumpedUp"],
        ["Zero Energy", "ZeroEnergy"],
    ];
    for [left, right] in aliases {
        assert_eq!(
            zh(Category::Mark, left).unwrap(),
            zh(Category::Mark, right).unwrap()
        );
    }
    for names in table() {
        let mut seen = HashMap::new();
        for (key, name) in names {
            if aliases.iter().any(|pair| pair[0] == key) {
                continue;
            }
            if let Some(other) = seen.insert(name, key) {
                panic!("{key:?} 与 {other:?} 都叫 {name}");
            }
        }
    }
}

#[test]
fn fullwidth_digits_and_letters_are_folded() {
    let all = || table().iter().flat_map(HashMap::values);
    assert!(all().all(|name| {
        !name.contains(|char| matches!(char, '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ'))
    }));
    // 24 个名字需要折算：入库的文件保持 PKHeX 原文。
    let original = include_str!("../../resources/names_zh.json");
    let fullwidth = original
        .lines()
        .filter(|line| line.trim_start().starts_with("\"name\""))
        .filter(|line| halfwidth(line) != *line);
    assert_eq!(fullwidth.count(), 24);
    assert_eq!(zh(Category::Area, "Route 1"), Some("1号道路"));
    assert_eq!(zh(Category::Species, "Porygon2"), Some("多边兽2型"));
    // 全角括号和百分号不折。
    assert_eq!(halfwidth("水上（ＡＲ）·５０％"), "水上（AR）·50％");
    assert!(all().any(|name| name.contains('（')));
    assert!(all().all(|name| !name.contains(['(', ')'])));
}

#[test]
fn a_missing_name_falls_back_to_the_key() {
    assert_eq!(zh(Category::Species, "MissingNo."), None);
    assert_eq!(display(Category::Species, "MissingNo."), "MissingNo.");
    assert_eq!(display(Category::Species, "Ho-Oh"), "凤王");
    // 各类互不相通。
    assert_eq!(zh(Category::Area, "Ho-Oh"), None);
}

/// 只有一个物种条目的对照表，其余各类为空。
fn sample(species: &str) -> String {
    format!(
        r#"{{"species":{{{species}}},"areas":{{}},"weather":{{}},"abilities":{{}},"items":{{}},"moves":{{}},"natures":{{}},"marks":{{}}}}"#
    )
}

#[test]
fn malformed_tables_are_rejected() {
    let good = r#""Abra":{"name":"凯西","source":"a.txt:64","status":"pkhex"}"#;
    assert!(parse(&sample(good)).is_ok());
    for bad in [
        r#""Abra":{"name":"凯西","source":"a.txt:64","status":"pkhex","extra":1}"#,
        r#""Abra":{"name":"凯西","source":"a.txt:64","status":"done"}"#,
        r#""Abra":{"name":"凯西","source":"a.txt:64"}"#,
        r#""Abra":{"name":"凯西","status":"pkhex"}"#,
        r#""Abra":{"source":"a.txt:64","status":"pkhex"}"#,
        r#""Abra":{"name":"凯西","source":"none","status":"pkhex"}"#,
        r#""Abra":{"name":"","source":"a.txt:64","status":"pkhex"}"#,
        r#""Abra":{"name":"凯西 ","source":"a.txt:64","status":"pkhex"}"#,
        &format!("{good},{good}"),
    ] {
        assert!(parse(&sample(bad)).is_err(), "{bad}");
    }
    let good = sample(good);
    assert!(parse(&good.replace(r#""marks":{}"#, r#""marks":{},"balls":{}"#)).is_err());
    assert!(parse(&good.replace(r#","marks":{}"#, "")).is_err());
}
