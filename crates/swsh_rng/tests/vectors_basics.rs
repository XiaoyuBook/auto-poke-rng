//! 发生器、跳步、测种、重定位和内置数据，逐行对照 owoow 实跑的结果。

mod support;

use serde_json::Value;
use std::num::NonZeroU32;
use support::vectors::{Table, check_all, digest, load, scenarios, state, state_of, words};
use swsh_rng::{
    encounter::{self, GenderRatio, SlotTable, Species, StaticTable, Version, WildKind},
    jump::{jump, jump_back},
    observe::{Motion, MotionClass, Sighting, motion_at},
    prng::{State, Xoroshiro128Plus},
    relocate::{RelocateStatus, Relocator, Window},
    seed_solver::state_after_128,
};

/// 用上游一行里的输入列重算整行。
fn recompute(table: &Table, row: impl Fn(&[&str]) -> String) -> (String, Vec<String>) {
    let rows = table.rows.iter();
    let rows = rows.map(|text| row(&text.split('|').collect::<Vec<_>>()));
    (table.name.clone(), rows.collect())
}

#[test]
fn generator_and_jumps_match_upstream() {
    let tables = load("prng");
    let actual = tables.iter().map(|table| {
        recompute(table, |cells| match table.name.as_str() {
            name @ ("next" | "prev") => {
                let mut rng = Xoroshiro128Plus::new(state(cells[0], cells[1]));
                let value = if name == "next" {
                    rng.next()
                } else {
                    rng.prev()
                };
                format!(
                    "{}|{}|{value:016X}|{}",
                    cells[0],
                    cells[1],
                    words(rng.state())
                )
            }
            "next_int" => {
                let mut rng = Xoroshiro128Plus::new(state(cells[1], cells[2]));
                let bound: NonZeroU32 = cells[0].parse().unwrap();
                let (value, consumed) = rng.next_int(bound);
                format!(
                    "{bound}|{}|{}|{value}|{consumed}|{}",
                    cells[1],
                    cells[2],
                    words(rng.state())
                )
            }
            "jump" => {
                let steps = cells[0].parse().unwrap();
                let from = state(cells[1], cells[2]);
                format!(
                    "{steps}|{}|{}|{}",
                    words(from),
                    words(jump(from, steps)),
                    words(jump_back(from, steps))
                )
            }
            other => panic!("不认识的组 {other}"),
        })
    });
    check_all(&tables, actual.collect::<Vec<_>>());
}

fn motions(from: State, count: usize) -> Vec<Motion> {
    (0..count as u64)
        .map(|steps| motion_at(jump(from, steps)))
        .collect()
}

fn digits(motions: &[Motion]) -> String {
    motions
        .iter()
        .map(|motion| if *motion == Motion::Special { '1' } else { '0' })
        .collect()
}

#[test]
fn motions_and_the_128_observation_solution_match_upstream() {
    let tables = load("seed");
    let table = tables
        .iter()
        .find(|table| table.name == "retail_seed")
        .unwrap();
    let (_, rows) = recompute(table, |cells| {
        let from = state(cells[0], cells[1]);
        let seen: [Motion; 128] = motions(from, 128).try_into().unwrap();
        let solved = state_after_128(&seen).unwrap();
        format!("{}|{}|{}", words(from), digits(&seen), words(solved))
    });
    table.check(&rows);
}

/// 重定位。片段唯一、不重叠时与上游一致；上游漏掉最后一个位置、把重叠的两处算成一处的
/// 两种情形按设计稿第 3.7 节故意不同，断言本项目给出的才是对的。
#[test]
fn relocation_matches_upstream_where_upstream_is_well_defined() {
    let tables = load("seed");
    let table = tables
        .iter()
        .find(|table| table.name == "reidentify")
        .unwrap();
    let scenarios = scenarios();
    let cases = scenarios["reidentify"].as_array().unwrap();
    assert_eq!(table.count, cases.len());
    let mut names = Vec::new();
    for (case, row) in cases.iter().zip(&table.rows) {
        let cells: Vec<_> = row.split('|').collect();
        let number = |value: &Value| value.as_u64().unwrap() as usize;
        let (length, offset) = (number(&case["length"]), number(&case["offset"]));
        let count = number(&case["pattern_length"]);
        let base = state_of(case);
        let pattern = &motions(base, length)[offset..offset + count];
        assert_eq!(cells[5], digits(pattern), "动作序列");

        // 片段太短的情形只在附近 256 步里找，否则观测还不够开始扫描。
        let last = length - count;
        let window = if count >= 16 {
            0..=last
        } else {
            offset.saturating_sub(100)..=last.min(offset + 155)
        };
        let window = Window::new(*window.start() as i64, *window.end() as i64).unwrap();
        let mut relocator = Relocator::new(base, window, MotionClass::A, 0);
        let status = pattern.iter().fold(None, |_, motion| {
            Some(relocator.push(Sighting::of(match motion {
                Motion::Physical => MotionClass::A,
                Motion::Special => MotionClass::B,
            })))
        });
        let (name, hits) = (cells[0], cells[6]);
        names.push(name);
        let found = RelocateStatus::Found {
            offset_at_start: offset as i64,
            offset_now: (offset + count) as i64,
            current: jump(base, (offset + count) as u64),
        };
        match name {
            // 上游少比了最后一个对齐位置，报告没有命中。本项目找得到。
            "differs-last-position" => {
                assert_eq!((hits, offset), ("0", last));
                assert_eq!(status, Some(found));
            }
            // 两处命中互相重叠，上游跳过后一处，报成唯一。本项目两处都算，不下结论。
            "differs-overlapping" => {
                assert_eq!(hits, "1");
                let two = matches!(
                    status,
                    Some(RelocateStatus::Collecting {
                        candidates: Some(2),
                        ..
                    })
                );
                assert!(two, "{status:?}");
            }
            _ => {
                assert!(name.starts_with("agrees-") && cells[10] == "1" && hits == "1");
                assert_eq!(status, Some(found), "{name}");
                assert_eq!(cells[7], (offset + count).to_string());
                assert_eq!(
                    format!("{}|{}", cells[8], cells[9]),
                    words(jump(base, (offset + count) as u64))
                );
            }
        }
    }
    names.retain(|name| !name.starts_with("agrees-"));
    assert_eq!(names, ["differs-last-position", "differs-overlapping"]);
}

/// 上游从 JSON 读出并滤掉不可能天气之后的遭遇表，与本项目解析的结果逐表相同。
#[test]
fn encounter_tables_match_upstream() {
    let tables = load("encounters");
    let check = |name: String, rows: Vec<String>| {
        tables
            .iter()
            .find(|table| table.name == name)
            .unwrap()
            .check(&rows);
    };
    for (version, game) in [(Version::Sword, "sword"), (Version::Shield, "shield")] {
        let areas = encounter::static_areas(version).iter();
        let rows = areas.flat_map(|area| {
            area.tables.iter().map(|(weather, table)| {
                format!("{}|{}|{}", area.key, weather.key(), static_row(table))
            })
        });
        check(format!("{game}-static"), rows.collect());
        for (kind, name) in [
            (WildKind::Symbol, "symbol"),
            (WildKind::Hidden, "hidden"),
            (WildKind::Fishing, "fishing"),
        ] {
            let areas = encounter::wild_areas(version, kind).iter();
            let rows = areas.flat_map(|area| {
                area.tables.iter().map(|(weather, table)| {
                    format!("{}|{}|{}", area.key, weather.key(), wild_row(table))
                })
            });
            check(format!("{game}-{name}"), rows.collect());
        }
    }
}

fn static_row(table: &StaticTable) -> String {
    let entries = table.iter().map(|entry| {
        format!(
            "{}:{}:{}:{}:{}:{}:{}",
            entry.species.key,
            entry.level,
            u8::from(entry.locked_ability.is_some()),
            // 没有锁定时上游的下标一律写 0。
            entry.locked_ability.unwrap_or(0),
            u8::from(entry.shiny_locked),
            entry.guaranteed_ivs,
            u8::from(entry.gender_locked)
        )
    });
    entries.collect::<Vec<_>>().join(",")
}

fn wild_row(table: &SlotTable) -> String {
    let species: Vec<_> = (0..100).map(|roll| table.species_at(roll).key).collect();
    format!(
        "{}|{}|{}",
        table.min_level,
        table.max_level,
        species.join(",")
    )
}

/// 个体数据。性别比的具体数值、持有物的第三槽（恒为空）和占位写法不进本项目的类型，
/// 从入库的原文件补上之后再算摘要。
#[test]
fn personal_data_matches_upstream() {
    let tables = load("encounters");
    let table = tables
        .iter()
        .find(|table| table.name == "personal")
        .unwrap();
    let raw: Value =
        serde_json::from_str(include_str!("../resources/owoow/personal.json")).unwrap();
    let join = |values: Vec<String>| values.join(",");
    let rows: Vec<_> = encounter::all_species()
        .iter()
        .map(|species: &Species| {
            let gender = raw[species.key]["Gender"].as_u64().unwrap();
            let ratio = match gender {
                0 => GenderRatio::MaleOnly,
                254 => GenderRatio::FemaleOnly,
                255 => GenderRatio::Genderless,
                _ => GenderRatio::Mixed,
            };
            assert_eq!(species.gender_ratio, ratio, "{}", species.key);
            let abilities = species.abilities.iter().zip(["1", "2", "H"]);
            let abilities = abilities.map(|(name, slot)| format!("{name} ({slot})"));
            let raw_items = raw[species.key]["Items"].as_array().unwrap();
            let mut items: Vec<_> = raw_items
                .iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect();
            for (written, item) in items.iter_mut().zip(species.held_items) {
                *written = item.unwrap_or("None").to_owned();
            }
            format!(
                "{}|{}|{gender}|{}|{}|{}|{}",
                species.key,
                species.dev_id,
                join(
                    species
                        .types
                        .iter()
                        .map(|kind| format!("{kind:?}"))
                        .collect()
                ),
                join(abilities.collect()),
                join(items),
                species.egg_moves.join(",")
            )
        })
        .collect();
    assert_eq!(digest(&rows), table.sha256);
    assert_eq!(rows.len(), table.count);
}
