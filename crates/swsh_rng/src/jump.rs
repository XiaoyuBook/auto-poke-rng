//! 在发生器序列上前进或后退任意步。
//!
//! 步进是 GF(2) 上的线性变换。首次使用时由步进函数推出转移矩阵，反复平方得到 2 的各次幂，
//! 不抄上游的跳步多项式表；两者的等价由 `tests/upstream_tables.rs` 核对。

use std::sync::OnceLock;

use crate::{
    gf2::{Matrix128, from_bits, to_bits},
    prng::State,
};

/// 第 i 项是走 2^i 步的矩阵，共 64 项，覆盖全部 `u64` 步数。
type Powers = [Matrix128; 64];

fn powers_of(step: fn(State) -> State) -> Box<Powers> {
    let mut matrix = Matrix128::from_linear_map(|basis| {
        // 单位向量不是全零，步进可逆，所以两次转换都不会失败。
        to_bits(step(from_bits(basis).expect("单位向量非零")))
    });
    let mut powers = Box::new([Matrix128::IDENTITY; 64]);
    for power in powers.iter_mut() {
        let squared = matrix.squared();
        *power = std::mem::replace(&mut matrix, squared);
    }
    powers
}

fn apply(powers: &Powers, state: State, advances: u64) -> State {
    let mut bits = to_bits(state);
    for (index, power) in powers.iter().enumerate() {
        if advances >> index & 1 == 1 {
            bits = power.apply(bits);
        }
    }
    from_bits(bits).expect("可逆变换不会把非零状态变成全零")
}

/// 前进 `advances` 步之后的状态。耗时与步数无关。
pub fn jump(state: State, advances: u64) -> State {
    static FORWARD: OnceLock<Box<Powers>> = OnceLock::new();
    apply(
        FORWARD.get_or_init(|| powers_of(State::stepped)),
        state,
        advances,
    )
}

/// 后退 `advances` 步之后的状态，是 [`jump`] 的逆。
pub fn jump_back(state: State, advances: u64) -> State {
    static BACKWARD: OnceLock<Box<Powers>> = OnceLock::new();
    apply(
        BACKWARD.get_or_init(|| powers_of(State::unstepped)),
        state,
        advances,
    )
}

/// 按有符号步数移动：正数前进，负数后退。
pub(crate) fn offset(state: State, advances: i64) -> State {
    if advances < 0 {
        jump_back(state, advances.unsigned_abs())
    } else {
        jump(state, advances.unsigned_abs())
    }
}

/// 从 `from` 逐步走到 `to` 的步数，两者相同时为 0。走满 `limit` 步仍没遇到时返回 `None`。
pub fn advances_between(from: State, to: State, limit: u64) -> Option<u64> {
    let mut current = from;
    for advances in 0..=limit {
        if current == to {
            return Some(advances);
        }
        current = current.stepped();
    }
    None
}
