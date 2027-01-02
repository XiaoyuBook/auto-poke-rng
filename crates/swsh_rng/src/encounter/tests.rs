//! 数据规模与严格解析。规模取自设计稿第 4.4 节，数据换版本时要一起更新。

use super::*;

const VERSIONS: [Version; 2] = [Version::Sword, Version::Shield];
const KINDS: [WildKind; 3] = [WildKind::Symbol, WildKind::Hidden, WildKind::Fishing];

fn tables<T>(areas: &[Area<T>]) -> usize {
    areas.iter().map(|area| area.tables.len()).sum()
}

/// （区域数，原始表数，有效表数，条目数）。条目数按原始表计。
#[test]
fn embedded_data_has_the_documented_size() {
    let statics = VERSIONS.map(|version| {
        let text = match version {
            Version::Sword => include_str!("../../resources/owoow/sw_static.json"),
            Version::Shield => include_str!("../../resources/owoow/sh_static.json"),
        };
        let raw = parse::static_areas(text).unwrap();
        let entries = || {
            raw.iter()
                .flat_map(|area| &area.tables)
                .flat_map(|(_, table)| table)
        };
        assert_eq!(entries().filter(|entry| entry.gender_locked).count(), 21);
        assert_eq!(entries().filter(|entry| entry.shiny_locked).count(), 147);
        assert!(entries().all(|entry| matches!(entry.guaranteed_ivs, 0 | 3)));
        // 没锁性别的无性别或单性别条目，以及锁了性别的两性条目（设计稿第 3.5 节“性别”）。
        let mixed = |entry: &&StaticEncounter| entry.species.gender_ratio == GenderRatio::Mixed;
        assert_eq!(
            entries()
                .filter(|entry| !entry.gender_locked && !mixed(entry))
                .count(),
            494
        );
        assert_eq!(
            entries()
                .filter(|entry| entry.gender_locked && mixed(entry))
                .count(),
            2
        );
        (
            raw.len(),
            tables(&raw),
            tables(static_areas(version)),
            entries().count(),
        )
    });
    assert_eq!(statics, [(57, 363, 343, 2_319), (57, 365, 343, 2_328)]);

    let wild = VERSIONS.map(|version| {
        KINDS.map(|kind| {
            let raw = parse::wild_areas(wild_text(version, kind)).unwrap();
            let entries = raw
                .iter()
                .flat_map(|area| &area.tables)
                .map(|(_, table)| table.slots.len())
                .sum::<usize>();
            (
                raw.len(),
                tables(&raw),
                tables(wild_areas(version, kind)),
                entries,
            )
        })
    });
    assert_eq!(
        wild,
        [
            [
                (122, 914, 746, 4_439),
                (60, 380, 319, 1_805),
                (40, 272, 227, 1_001)
            ],
            [
                (122, 922, 746, 4_519),
                (60, 388, 319, 1_869),
                (40, 272, 227, 1_001)
            ],
        ]
    );
}

#[test]
fn personal_data_has_the_documented_shape() {
    let all = all_species();
    assert_eq!(all.len(), 784);
    let forms: Vec<_> = all.iter().filter(|species| species.is_form()).collect();
    assert_eq!(forms.len(), 120);
    assert!(forms.iter().all(|species| species.dev_id > 900));
    assert_eq!(
        forms
            .iter()
            .filter(|species| species.dev_id >= 1026)
            .count(),
        66
    );
    assert_eq!(
        recommendable_species().map(|species| species.dev_id).max(),
        Some(898)
    );
    for key in ["Ho-Oh", "Porygon-Z", "Jangmo-o"] {
        assert!(!species(key).unwrap().is_form(), "{key}");
    }

    // 两个持有物槽的五种形态，各自决定生成器取不取数、落在哪里。
    let shapes = all.iter().fold([0; 5], |mut counts, species| {
        counts[match species.held_items {
            [None, None] => 0,
            [None, Some(_)] => 1,
            [Some(_), None] => 2,
            [Some(first), Some(second)] if first == second => 3,
            [Some(_), Some(_)] => 4,
        }] += 1;
        counts
    });
    assert_eq!(shapes, [555, 192, 8, 11, 18]);

    let moves = |count: usize| {
        all.iter()
            .filter(move |species| species.egg_moves.len() == count)
    };
    assert_eq!(moves(0).count(), 207);
    let single: Vec<_> = moves(1).map(|species| species.key).collect();
    assert_eq!(single, ["Yamask", "Yamask-1", "Cofagrigus", "Runerigus"]);

    let bulbasaur = species("Bulbasaur").unwrap();
    assert_eq!(bulbasaur.abilities, ["Overgrow", "Overgrow", "Chlorophyll"]);
    assert_eq!(bulbasaur.types, [Type::Grass, Type::Poison]);
    assert_eq!(species("bulbasaur"), None);
}

#[test]
fn the_weather_table_matches_the_areas_one_to_one() {
    let mut used: Vec<_> = VERSIONS
        .into_iter()
        .flat_map(|version| {
            let wild = KINDS
                .into_iter()
                .flat_map(move |kind| wild_areas(version, kind));
            wild.map(|area| area.key)
                .chain(static_areas(version).iter().map(|area| area.key))
        })
        .collect();
    used.sort_unstable();
    used.dedup();
    let mut listed: Vec<_> = WEATHER_BY_AREA.iter().map(|(key, _)| *key).collect();
    listed.sort_unstable();
    assert_eq!(used, listed);
    assert!(listed.contains(&"Route 9  (Surfing)"));
}

#[test]
fn looks_up_tables_by_area_and_weather() {
    let route = wild_areas(Version::Sword, WildKind::Symbol)
        .iter()
        .find(|it| it.key == "Route 1")
        .unwrap();
    let table = route.table(Weather::Normal).unwrap();
    assert_eq!((table.min_level, table.max_level), (3, 6));
    for (roll, expected) in [
        (0, "Skwovet"),
        (49, "Skwovet"),
        (50, "Rookidee"),
        (79, "Rookidee"),
        (80, "Wooloo"),
        (99, "Nickit"),
    ] {
        assert_eq!(table.species_at(roll).key, expected, "{roll}");
    }
    // 1 号道路只有普通天气。
    assert_eq!(route.table(Weather::Raining), None);

    let fields = static_areas(Version::Sword)
        .iter()
        .find(|it| it.key == "Axew's Eye")
        .unwrap();
    assert_eq!(
        fields.table(Weather::Normal).unwrap()[0].species.key,
        "Cramorant"
    );
}

#[test]
#[should_panic]
fn a_slot_roll_past_the_table_is_a_caller_error() {
    wild_areas(Version::Sword, WildKind::Symbol)[0].tables[0]
        .1
        .species_at(100);
}

#[test]
fn weather_keys_round_trip() {
    for weather in Weather::ALL {
        assert_eq!(Weather::from_key(weather.key()), Some(weather));
    }
    assert_eq!(Weather::from_key("normal weather"), None);
}

/// 把 `from` 换成 `to` 之后必须解析失败。先确认原文能解析且确实含有 `from`。
fn rejects<T: std::fmt::Debug>(
    parse: fn(&str) -> Result<T, String>,
    good: &str,
    changes: &[(&str, &str, &str)],
) {
    parse(good).unwrap();
    for (from, to, reason) in changes {
        assert!(good.contains(from), "{from}");
        let error = parse(&good.replacen(from, to, 1)).unwrap_err();
        assert!(error.contains(reason), "{from} → {to}：{error}");
    }
}

#[test]
fn malformed_personal_data_is_rejected() {
    let good = r#"{"Abra":{"EggMoveCount":1,"EggMoves":["Barrier"],"Abilities":["Synchronize (1)","Inner Focus (2)","Magic Guard (H)"],"Gender":63,"DevId":63,"Types":["Psychic"],"HasItems":true,"Items":["None","Twisted Spoon","None"]}}"#;
    rejects(
        parse::species,
        good,
        &[
            (r#""Gender":63"#, r#""Gender":64"#, "性别比"),
            (r#""Gender":63,"#, "", "Gender"),
            (r#""Gender":63"#, r#""Gender":63,"Color":1"#, "Color"),
            ("Synchronize (1)", "Synchronize", "特性"),
            ("Synchronize (1)", "Synchronize (2)", "特性"),
            ("Synchronize (1)", " (1)", "特性"),
            (r#"["Psychic"]"#, r#"["Cosmic"]"#, "Cosmic"),
            (r#"["Psychic"]"#, "[]", "属性"),
            (r#""EggMoveCount":1"#, r#""EggMoveCount":2"#, "蛋招式"),
            (r#""HasItems":true"#, r#""HasItems":false"#, "持有物"),
            (
                r#""Twisted Spoon","None"]"#,
                r#""Twisted Spoon","Rare Bone"]"#,
                "持有物",
            ),
            ("Twisted Spoon", "None", "持有物"),
        ],
    );
    let inner = &good[1..good.len() - 1];
    let error = parse::species(&format!("{{{inner},{inner}}}")).unwrap_err();
    assert!(error.contains("重名键"), "{error}");
    let renamed = inner.replacen("Abra", "Kadabra", 1);
    let error = parse::species(&format!("{{{inner},{renamed}}}")).unwrap_err();
    assert!(error.contains("DevId"), "{error}");
}

#[test]
fn malformed_slot_tables_are_rejected() {
    let good = r#"{"Route 1":{"Normal Weather":{"MinLevel":3,"MaxLevel":6,"Encounters":{"0":{"Species":"Skwovet","SlotMin":0,"SlotMax":49},"1":{"Species":"Rookidee","SlotMin":50,"SlotMax":99}}}}}"#;
    rejects(
        parse::wild_areas,
        good,
        &[
            (r#""SlotMax":99"#, r#""SlotMax":98"#, "槽位"),
            (r#""SlotMax":99"#, r#""SlotMax":100"#, "槽位"),
            (r#""SlotMin":50"#, r#""SlotMin":51"#, "槽位"),
            (r#""SlotMin":50"#, r#""SlotMin":49"#, "槽位"),
            (r#""SlotMin":0"#, r#""SlotMin":1"#, "槽位"),
            ("Rookidee", "Rookidoo", "个体数据"),
            (r#""MinLevel":3"#, r#""MinLevel":7"#, "等级"),
            (r#""MinLevel":3"#, r#""MinLevel":0"#, "等级"),
            (r#""MinLevel":3,"#, "", "MinLevel"),
            (r#""MinLevel":3"#, r#""MinLevel":3,"Rate":1"#, "Rate"),
            ("Normal Weather", "Normal", "天气"),
            ("Route 1", "Route 11", "天气资料"),
            (r#""1":{"#, r#""0":{"#, "重名键"),
        ],
    );
}

#[test]
fn malformed_static_tables_are_rejected() {
    let entry = |species: &str| {
        format!(
            r#"{{"Species":"{species}","Level":55,"IsAbilityLocked":false,"Ability":0,"IsShinyLocked":false,"GuaranteedIVs":0}}"#
        )
    };
    let good = format!(
        r#"{{"Route 10":{{"Snowstorm":{{"Encounters":{{"0":{},"7":{}}}}}}}}}"#,
        entry("Abomasnow"),
        entry("Beartic")
    );
    rejects(
        parse::static_areas,
        &good,
        &[
            ("Beartic", "Abomasnow", "两次"),
            ("Beartic", "Bearctic", "个体数据"),
            (r#""Ability":0"#, r#""Ability":1"#, "特性"),
            (
                r#""IsAbilityLocked":false,"Ability":0"#,
                r#""IsAbilityLocked":true,"Ability":3"#,
                "特性",
            ),
            (r#""IsShinyLocked":false,"#, "", "IsShinyLocked"),
            (r#""GuaranteedIVs":0"#, r#""GuaranteedIVs":7"#, "保底"),
            (r#""Level":55"#, r#""Level":0"#, "等级"),
            (r#""Level":55"#, r#""Level":55,"MinLevel":1"#, "MinLevel"),
        ],
    );
    // 唯一允许缺省的字段：不写就是不锁性别。
    let locked = good.replacen(
        r#""GuaranteedIVs":0"#,
        r#""GuaranteedIVs":0,"IsGenderLocked":true"#,
        1,
    );
    let parsed = parse::static_areas(&locked).unwrap();
    let flags: Vec<_> = parsed[0].tables[0]
        .1
        .iter()
        .map(|entry| entry.gender_locked)
        .collect();
    assert_eq!(flags, [true, false]);
}
