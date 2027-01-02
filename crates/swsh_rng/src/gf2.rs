//! GF(2) 线性代数，内部模块。
//!
//! 128 位状态写成一个 `u128`：低 64 位是 `s0`，高 64 位是 `s1`。

use crate::prng::State;

pub(crate) fn to_bits(state: State) -> u128 {
    u128::from(state.s0()) | u128::from(state.s1()) << 64
}

/// 全零不是合法状态，返回 `None`。
pub(crate) fn from_bits(bits: u128) -> Option<State> {
    State::new(bits as u64, (bits >> 64) as u64)
}

/// 128×128 矩阵，按列存：第 i 列是第 i 个单位向量的像。
#[derive(Clone)]
pub(crate) struct Matrix128([u128; 128]);

impl Matrix128 {
    pub(crate) const IDENTITY: Self = {
        let mut columns = [0; 128];
        let mut index = 0;
        while index < 128 {
            columns[index] = 1 << index;
            index += 1;
        }
        Self(columns)
    };

    /// 由线性映射在各单位向量上的取值构造。
    pub(crate) fn from_linear_map(map: impl Fn(u128) -> u128) -> Self {
        Self(std::array::from_fn(|index| map(1 << index)))
    }

    pub(crate) fn apply(&self, mut vector: u128) -> u128 {
        let mut result = 0;
        while vector != 0 {
            result ^= self.0[vector.trailing_zeros() as usize];
            vector &= vector - 1;
        }
        result
    }

    pub(crate) fn squared(&self) -> Self {
        Self(self.0.map(|column| self.apply(column)))
    }
}
