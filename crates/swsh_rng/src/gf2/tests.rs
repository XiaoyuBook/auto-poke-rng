//! 观测方程的线性代数事实（设计稿第 6.4、6.8 节）。
//!
//! 这些结论决定接受门槛取多少。能穷举的都穷举，不用随机抽样。

use std::collections::HashMap;

use super::*;
use crate::prng::{XOROSHIRO_CONST, Xoroshiro128Plus};

/// 连续 `count` 次观测的方程系数。取值为 0，相当于“全零解”。
fn observation_rows(count: usize) -> Vec<Equation> {
    let mut row = MOTION_ROW;
    (0..count)
        .map(|_| {
            let state = row;
            row = pull_back(row);
            Equation {
                state,
                polarity: true,
                value: false,
            }
        })
        .collect()
}

fn eliminate(equations: &[Equation]) -> Elimination {
    let mut elimination = Elimination::new();
    for equation in equations {
        elimination.push(*equation);
    }
    elimination
}

/// 校验矩阵的各列。一组位置的列异或为零，当且仅当在这些位置同时判反不会产生矛盾，
/// 即这组位置是观测码的码字。
fn check_columns(count: usize) -> Vec<u64> {
    let elimination = eliminate(&observation_rows(count));
    assert_eq!(elimination.rank(), 129);
    (0..count)
        .map(|index| elimination.check_column(index))
        .collect()
}

/// 重量不超过 4 的全部码字。
fn light_codewords(count: usize) -> Vec<Vec<usize>> {
    let columns = check_columns(count);
    let mut words = Vec::new();
    let mut pairs: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
    for first in 0..count {
        if columns[first] == 0 {
            words.push(vec![first]);
        }
        for second in first + 1..count {
            let sum = columns[first] ^ columns[second];
            if sum == 0 {
                words.push(vec![first, second]);
            }
            pairs.entry(sum).or_default().push((first, second));
        }
    }
    for (third, column) in columns.iter().enumerate() {
        for &(first, second) in pairs.get(column).into_iter().flatten() {
            if second < third {
                words.push(vec![first, second, third]);
            }
        }
    }
    for group in pairs.values() {
        for (index, &(first, second)) in group.iter().enumerate() {
            for &(third, fourth) in &group[index + 1..] {
                let mut word = vec![first, second, third, fourth];
                word.sort_unstable();
                word.dedup();
                // 同一个码字按三种配对各出现一次。
                if word.len() == 4 && !words.contains(&word) {
                    words.push(word);
                }
            }
        }
    }
    words.sort();
    words
}

#[test]
fn pull_back_is_the_transpose_of_a_step() {
    let mut row = MOTION_ROW;
    for position in 0..200 {
        for bit in 0..128 {
            let mut rng = Xoroshiro128Plus::new(from_bits(1 << bit).unwrap());
            for _ in 0..position {
                rng.next();
            }
            let state = rng.state();
            assert_eq!(row >> bit & 1, u128::from((state.s0() ^ state.s1()) & 1));
        }
        row = pull_back(row);
    }
}

#[test]
fn observations_determine_the_state_and_the_polarity() {
    let rows = observation_rows(129);
    assert_eq!(eliminate(&rows).rank(), 129);
    let known_polarity = |count: usize| {
        let rows: Vec<_> = rows[..count]
            .iter()
            .map(|row| Equation {
                polarity: false,
                ..*row
            })
            .collect();
        eliminate(&rows).rank()
    };
    assert_eq!(known_polarity(128), 128);
    // 极性已知时第 129 次观测已经是冗余的，所以极性列确实增加了一维。
    assert_eq!(known_polarity(129), 128);
}

/// 全为 1 的序列不是发生器能产生的：前 128 次输出全 1 的状态，第 129 次是 0。
/// 所以“全部取反”不会把一条合法序列变成另一条，极性才解得出来。
#[test]
fn the_state_with_128_special_motions_breaks_the_run_at_129() {
    let state = State::new(0xE3B3_ABB4_B394_95B9, 0xE9D1_475C_E937_EDB8).unwrap();
    let mut rng = Xoroshiro128Plus::new(state);
    for _ in 0..128 {
        assert_eq!((rng.state().s0() ^ rng.state().s1()) & 1, 1);
        rng.next();
    }
    assert_eq!((rng.state().s0() ^ rng.state().s1()) & 1, 0);
}

/// 头 129 次里任意一次判反，最迟在第 12 个冗余观测出现矛盾，最坏的位置是第 12、127 次（从 0 数）。
/// 极性已知时是第 13 个。接受门槛必须明显大于它。
#[test]
fn a_single_misread_surfaces_by_the_twelfth_redundant_observation() {
    let exposure = |polarity: bool, unknowns: usize| -> Vec<usize> {
        let mut elimination = Elimination::new();
        let mut exposed = vec![usize::MAX; 129];
        for (index, row) in observation_rows(170).into_iter().enumerate() {
            elimination.push(Equation { polarity, ..row });
            for (position, exposed) in exposed.iter_mut().enumerate().take(index + 1) {
                if *exposed == usize::MAX && elimination.check_column(position) != 0 {
                    *exposed = index + 1 - unknowns;
                }
            }
        }
        exposed
    };
    let worst = |exposed: &[usize]| {
        let max = *exposed.iter().max().unwrap();
        (
            max,
            (0..exposed.len())
                .filter(|&index| exposed[index] == max)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(worst(&exposure(true, 129)), (12, vec![12, 127]));
    assert_eq!(worst(&exposure(false, 128)[..128]).0, 13);
}

/// 单次判反在冗余 8、16、24、32 时能否被发现、能否唯一定位。按位置穷举，
/// 结果与设计稿里 300 组随机抽样的比例相符（284、300、300、300 与 140、258、299、300）。
#[test]
fn single_misreads_are_located_once_the_redundancy_reaches_32() {
    let counted = [8, 16, 24, 32].map(|redundancy| {
        let columns = check_columns(129 + redundancy);
        let detected = columns.iter().filter(|column| **column != 0).count();
        let located = columns
            .iter()
            .filter(|column| {
                **column != 0 && columns.iter().filter(|other| other == column).count() == 1
            })
            .count();
        (columns.len(), detected, located)
    });
    println!("{counted:?}");
    assert_eq!(counted[3], (161, 161, 161));
}

#[test]
fn the_observation_code_has_exactly_three_codewords_of_weight_four() {
    assert_eq!(
        light_codewords(161),
        [
            [10, 138, 151, 155],
            [11, 139, 152, 156],
            [12, 140, 153, 157]
        ]
    );
    let counts = [162, 163, 164].map(|length| light_codewords(length).len());
    assert_eq!(counts, [2, 1, 0]);
}

/// 长度 174（修复后的门槛 44 再加上被剔除的那条）没有重量不超过 5 的码字：
/// 规则 2 要给出错误结果，至少得判反 5 次。
#[test]
fn the_repair_window_has_no_codeword_up_to_weight_five() {
    let columns = check_columns(174);
    assert!(light_codewords(174).is_empty());
    let pairs: std::collections::HashSet<u64> = (0..174)
        .flat_map(|first| (first + 1..174).map(move |second| (first, second)))
        .map(|(first, second)| columns[first] ^ columns[second])
        .collect();
    for first in 0..174 {
        for second in first + 1..174 {
            for third in second + 1..174 {
                // 三列之和等于另外两列之和即为重量 5 的码字。两组有公共位置时会退化成更轻的码字，
                // 上面已经排除，所以这里命中就一定是重量 5。
                assert!(!pairs.contains(&(columns[first] ^ columns[second] ^ columns[third])));
            }
        }
    }
}

/// 不做刚开机快捷法的依据：第二个状态字已知时，64 位种子加极性共 65 个未知数，
/// 配 65 次连续观测的秩可以掉到 62。
#[test]
fn a_fresh_boot_shortcut_would_not_have_a_unique_solution() {
    let rows = observation_rows(265);
    let ranks: Vec<usize> = (0..=200)
        .map(|start| {
            let equations: Vec<_> = rows[start..start + 65]
                .iter()
                .map(|row| Equation {
                    state: row.state & u128::from(u64::MAX),
                    ..*row
                })
                .collect();
            eliminate(&equations).rank()
        })
        .collect();
    let min = *ranks.iter().min().unwrap();
    assert_eq!(min, 62);
    let worst: Vec<usize> = (0..ranks.len())
        .filter(|&start| ranks[start] == min)
        .collect();
    assert_eq!(worst, [59, 63]);
    // 已知的常数字只影响方程的取值，不影响秩。
    assert_ne!(XOROSHIRO_CONST, 0);
}

#[test]
fn inverting_rows_recovers_the_vector_and_rejects_dependent_rows() {
    let rows: Vec<u128> = observation_rows(128).iter().map(|row| row.state).collect();
    let rows: [u128; 128] = rows.try_into().unwrap();
    let inverse = invert_rows(&rows).unwrap();
    for bit in 0..128 {
        let vector = 1_u128 << bit | 1 << (bit * 7 % 128);
        let values = (0..128).fold(0, |values, index| {
            values | u128::from((rows[index] & vector).count_ones() & 1) << index
        });
        assert_eq!(inverse.apply(values), vector);
    }
    let mut dependent = rows;
    dependent[5] = dependent[6] ^ dependent[7];
    assert!(invert_rows(&dependent).is_none());
}
