use super::*;
use frlg_rng::{
    data,
    stats::{EffortValues, StatObservation, iv_range_from_stats},
};

fn captured(species: u16, nature: u8, stats: &[(u8, [u16; 6])]) -> Observation<'static> {
    let observations = stats
        .iter()
        .map(|&(level, stats)| StatObservation {
            nature: data::NATURES[nature as usize].to_owned(),
            level,
            stats,
        })
        .collect::<Vec<_>>();
    let game = "fr_nx2";
    let personal = data::personal(species, Some(game));
    let (min, max) = iv_range_from_stats(
        &observations,
        personal.stats,
        &EffortValues::Constant([0; 6]),
    )
    .unwrap();
    let area = data::encounter("Cerulean Cave 1F", "Grass", game).unwrap();
    Observation {
        species,
        nature,
        min,
        max,
        gender_ratio: personal.gender_ratio,
        gender: Some(2),
        method: 199,
        pid_limit: 200,
        encounter: Some(Encounter {
            kind: EncounterType::Grass,
            slots: &area.slots,
            level: i32::from(stats[0].0),
        }),
    }
}

fn collect_hits(
    obs: &Observation<'_>,
    rows: &[Seed],
    row: RangeInclusive<usize>,
    advances: RangeInclusive<u32>,
) -> Vec<Candidate> {
    let mut result = Vec::new();
    let mut after = None;
    while let Some(hit) = obs
        .next(rows, row.clone(), advances.clone(), after, || {
            Ok::<_, ()>(())
        })
        .unwrap()
    {
        assert!(after.is_none_or(|last| last < hit.position));
        after = Some(hit.position);
        result.push(hit);
    }
    result
}

// H13：能力数字、地点、性格都取自实机。断开外部脚本目录仍能从六个数独立复算校准差。
#[test]
fn electrode_excludes_the_earlier_frame_with_the_same_pid_in_a_different_slot() {
    let rows = seed_rows("fr_nx2", 0).unwrap();
    assert_eq!(
        rows[2107],
        Seed {
            value: 0x7422,
            ms: 66753
        }
    );
    assert_eq!(
        rows[2111],
        Seed {
            value: 0x9748,
            ms: 66839
        }
    );
    let mut obs = captured(101, 5, &[(58, [138, 57, 102, 100, 113, 181])]);
    let hits = collect_hits(&obs, &rows, 2087..=2127, 24296..=26296);
    assert_eq!(
        hits,
        [Candidate {
            position: Position {
                row: 2111,
                advances: 25932,
                method: 101
            },
            gender: 2,
            pid: 0x5D215306,
            attempts: 8,
            ivs: [2, 3, 13, 4, 27, 24],
        }]
    );
    assert_eq!(hits[0].position.advances - 25296, 636);
    assert_eq!(rows[hits[0].position.row].ms - rows[2107].ms, 86);
    obs.encounter.as_mut().unwrap().level = 59;
    assert!(collect_hits(&obs, &rows, 2111..=2111, 25932..=25932).is_empty());
    obs.encounter = None;
    let hits = collect_hits(&obs, &rows, 2111..=2111, 25878..=25932);
    assert_eq!(hits.first().unwrap().position.advances, 25878);
    assert_eq!(hits.first().unwrap().pid, hits.last().unwrap().pid);
}

// FRLG-01：待机唤醒后同一方案再次捕获温顺顽皮雷弹，输入取自 1080p 能力页。
#[test]
fn electrode_after_wake_uses_actual_stats_for_the_tv_correction() {
    let rows = seed_rows("fr_nx2", 0).unwrap();
    let obs = captured(101, 21, &[(58, [147, 79, 92, 103, 110, 180])]);
    let hits = collect_hits(&obs, &rows, 2087..=2127, 24296..=26296);
    assert_eq!(hits.len(), 1);
    let hit = hits[0];
    assert_eq!(
        hit.position,
        Position {
            row: 2112,
            advances: 25930,
            method: 101
        }
    );
    assert_eq!(rows[2112].value, 0xED95);
    assert_eq!(rows[2112].ms, 66858);
    assert_eq!(hit.ivs, [17, 28, 29, 10, 4, 22]);
    assert_eq!(hit.attempts, 7);
}

// H17：同一只三合一磁怪可由两个起点产生，升到 50 级并不会缩小这两个候选。
#[test]
fn magneton_preserves_two_advances_before_and_after_candy() {
    let rows = seed_rows("fr_nx2", 8).unwrap();
    assert_eq!(
        rows[1966],
        Seed {
            value: 0xB744,
            ms: 64288
        }
    );
    assert_eq!(
        rows[1969],
        Seed {
            value: 0x9304,
            ms: 64338
        }
    );
    let reads = [
        (49, [120, 74, 99, 133, 81, 79]),
        (50, [122, 76, 101, 136, 83, 81]),
    ];
    for n in 1..=2 {
        let obs = captured(82, 24, &reads[..n]);
        let hits = collect_hits(&obs, &rows, 1946..=1986, 11885..=12085);
        assert_eq!(hits.len(), 2);
        for (hit, (advances, attempts)) in hits.iter().zip([(11936, 68), (12010, 31)]) {
            assert_eq!(
                hit.position,
                Position {
                    row: 1969,
                    advances,
                    method: 101
                }
            );
            assert_eq!(hit.pid, 0x733B7A67);
            assert_eq!(hit.attempts, attempts);
            assert_eq!(hit.ivs, [25, 22, 3, 22, 16, 12]);
        }
    }
    let mut obs = captured(82, 24, &reads);
    obs.pid_limit = 30;
    assert!(collect_hits(&obs, &rows, 1969..=1969, 11936..=12010).is_empty());
    obs.pid_limit = 31;
    assert_eq!(
        collect_hits(&obs, &rows, 1969..=1969, 11936..=12010).len(),
        1
    );
}

// FRLG-01：左肩键模式的 46 级雌性大嘴蝠。识别出的性别、等级和能力缺一项都可能选错偏差。
#[test]
fn golbat_from_left_shoulder_calibrates_both_axes() {
    let rows = seed_rows("fr_nx2", 9).unwrap();
    let mut obs = captured(42, 13, &[(46, [128, 87, 74, 60, 86, 100])]);
    obs.gender = Some(1);
    let hits = collect_hits(&obs, &rows, 1946..=1986, 11885..=12085);
    assert_eq!(hits.len(), 1);
    let hit = hits[0];
    assert_eq!(
        hit.position,
        Position {
            row: 1972,
            advances: 12006,
            method: 101
        }
    );
    assert_eq!(rows[1972].value, 0x7F1B);
    assert_eq!(rows[1972].ms - rows[1966].ms, 102);
    assert_eq!(hit.ivs, [7, 20, 12, 6, 28, 7]);
    assert_eq!(hit.attempts, 6);
    obs.gender = Some(0);
    assert!(collect_hits(&obs, &rows, 1972..=1972, 12006..=12006).is_empty());
}

// 每种机型和启动模式都保留物理表索引，不能因模式缺项把后续索引向前移动。
#[test]
fn platform_and_shoulder_change_only_the_expected_seed_columns() {
    for (game, len) in [("fr_nx", 2311), ("lg_nx", 2438)] {
        for (mode, base) in [0, 1, 2, 3, 0, 0, 1, 1, 2, 2].into_iter().enumerate() {
            let rows = seed_rows(game, base).unwrap();
            let nx2 = seed_rows(&format!("{game}2"), mode as u8).unwrap();
            assert_eq!(rows.len(), if base == 3 { 0 } else { len });
            assert_eq!(rows.len(), nx2.len());
            for (r, other) in rows.iter().zip(nx2) {
                assert_eq!(other.ms, r.ms - 750);
                assert_eq!(
                    other.value,
                    r.value.wrapping_sub(if mode < 4 { 0 } else { 36 })
                );
            }
        }
    }
    assert!(seed_rows("other", 0).is_none());
    assert!(seed_rows("fr_nx", 10).is_none());
}

// 朴素对照只单步前进，每种方法独立生成并校验。包括首尾帧、同帧三法、多行、性别和游走截断。
#[test]
fn native_order_and_values_match_single_steps() {
    for method in [1, 2, 4, 101, 102, 104, 199] {
        for species in [47, 243, 244, 245, 246] {
            let seeds = [0, 0xBD96, 0xffff].map(|value| Seed { value, ms: 0 });
            for nature in [0, 1, 4, 23, 24] {
                let mut obs = Observation {
                    species,
                    nature,
                    method,
                    gender: None,
                    gender_ratio: 127,
                    pid_limit: 200,
                    min: [0; 6],
                    max: [31; 6],
                    encounter: None,
                };
                if nature == 4 {
                    obs.gender = Some(1);
                }
                if nature == 23 {
                    obs.max[0] = 15;
                }
                let mut expected = Vec::new();
                for (row, seed) in seeds.iter().enumerate() {
                    let mut state = u32::from(seed.value);
                    for advances in 0..=95 {
                        let methods = if method == 199 {
                            vec![101, 102, 104]
                        } else {
                            vec![method]
                        };
                        for id in methods {
                            let mut rng = state;
                            let mut draw = || {
                                rng = lcrng::next(rng);
                                rng >> 16
                            };
                            let wild = id >= 101;
                            if wild {
                                draw();
                                draw();
                                if draw() % 25 != u32::from(nature) {
                                    continue;
                                }
                            }
                            for attempt in 1..=if wild { 200 } else { 1 } {
                                let low = draw();
                                let pid = low + draw() * 65536;
                                if pid % 25 != u32::from(nature) {
                                    continue;
                                }
                                let gender = u8::from(low % 256 < 127);
                                if obs.gender.is_some_and(|g| g != gender) {
                                    break;
                                }
                                if id % 100 == 2 {
                                    draw();
                                }
                                let mut a = draw();
                                if id % 100 == 4 {
                                    draw();
                                }
                                let mut b = draw();
                                if (243..=245).contains(&species) {
                                    a %= 256;
                                    b = 0;
                                }
                                let ivs = [a, a / 32, a / 1024, b / 32, b / 1024, b]
                                    .map(|v| (v % 32) as u8);
                                if ivs[0] <= obs.max[0] {
                                    expected.push(Candidate {
                                        position: Position {
                                            row,
                                            advances,
                                            method: id,
                                        },
                                        pid,
                                        gender,
                                        ivs,
                                        attempts: if wild { attempt } else { 0 },
                                    });
                                }
                                break;
                            }
                        }
                        state = lcrng::next(state);
                    }
                }
                assert_eq!(collect_hits(&obs, &seeds, 0..=2, 0..=95), expected);
            }
        }
    }
}
