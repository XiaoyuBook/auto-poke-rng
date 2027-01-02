//! 与 owoow 源码里的三张常量表对照。夹具由 `tools/extract_tables.py` 取自上游源码文本，
//! 生产代码不含这些常数。

mod support;

use serde_json::Value;
use support::Random;
use swsh_rng::{
    jump::{jump, jump_back},
    prng::{State, Xoroshiro128Plus},
};

fn table(name: &str) -> Vec<(u64, u64)> {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/owoow-tables.json")).unwrap();
    let rows: Vec<_> = fixture[name]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let word =
                |index: usize| u64::from_str_radix(row[index].as_str().unwrap(), 16).unwrap();
            (word(0), word(1))
        })
        .collect();
    assert_eq!(rows.len(), 128);
    rows
}

/// 上游的跳法：沿序列走 128 步，把多项式置位处的状态异或起来。
fn polynomial_jump(start: State, polynomial: (u64, u64), step: fn(&mut Xoroshiro128Plus)) -> State {
    let polynomial = u128::from(polynomial.0) << 64 | u128::from(polynomial.1);
    let mut rng = Xoroshiro128Plus::new(start);
    let (mut s0, mut s1) = (0, 0);
    for index in 0..128 {
        if polynomial >> index & 1 == 1 {
            s0 ^= rng.state().s0();
            s1 ^= rng.state().s1();
        }
        step(&mut rng);
    }
    State::new(s0, s1).unwrap()
}

#[test]
fn jumps_agree_with_the_upstream_polynomial_tables() {
    let (forward, backward) = (table("jump"), table("jump_back"));
    let mut random = Random(10);
    // 第 i 项是走 2^i 步，本项目的步数是 u64，用得到前 64 项。
    for index in 0..64 {
        for _ in 0..4 {
            let start = random.state();
            assert_eq!(
                jump(start, 1 << index),
                polynomial_jump(start, forward[index], |rng| {
                    rng.next();
                }),
                "前进 2^{index}"
            );
            assert_eq!(
                jump_back(start, 1 << index),
                polynomial_jump(start, backward[index], |rng| {
                    rng.prev();
                }),
                "后退 2^{index}"
            );
        }
    }
}

/// 反解表第 i 行是“只有第 i 次观测为 1”时第 128 次观测之后的状态：退回 128 步再逐次看动作位即可验证。
#[test]
fn upstream_observation_rows_are_states_after_the_last_observation() {
    for (index, (s0, s1)) in table("observations_to_state").into_iter().enumerate() {
        let after = State::new(s0, s1).unwrap();
        let mut rng = Xoroshiro128Plus::new(jump_back(after, 128));
        for position in 0..128 {
            let state = rng.state();
            assert_eq!((state.s0() ^ state.s1()) & 1, u64::from(position == index));
            rng.next();
        }
        assert_eq!(rng.state(), after);
    }
}
