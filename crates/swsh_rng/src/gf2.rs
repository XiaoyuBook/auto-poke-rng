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

/// 动作位 `lsb(s0 ^ s1)` 这个线性函数，写成对状态的系数向量。
pub(crate) const MOTION_ROW: u128 = 1 | 1 << 64;

/// 系数向量 `row` 作用在“推进一次之后的状态”上，等于返回值作用在推进之前的状态上。
/// 即右乘步进的转移矩阵。`MOTION_ROW` 反复经过它，就得到第 0、1、2… 次观测的方程系数。
pub(crate) fn pull_back(row: u128) -> u128 {
    let (a, b) = (row as u64, (row >> 64) as u64);
    // 步进是 s0' = rotl(s0, 24) ^ m ^ (m << 16)、s1' = rotl(m, 37)，其中 m = s0 ^ s1。
    let mixed = a ^ a >> 16 ^ b.rotate_right(37);
    u128::from(a.rotate_right(24) ^ mixed) | u128::from(mixed) << 64
}

/// 求逆：返回的矩阵把“各行函数的取值”（第 i 位是第 i 行的值）变回原向量。行线性相关时返回 `None`。
pub(crate) fn invert_rows(rows: &[u128; 128]) -> Option<Matrix128> {
    let mut rows = *rows;
    // 每一行另记它是哪些原始行的和。
    let mut sources: [u128; 128] = std::array::from_fn(|index| 1 << index);
    for column in 0..128 {
        let pivot = (column..128).find(|&index| rows[index] >> column & 1 == 1)?;
        rows.swap(column, pivot);
        sources.swap(column, pivot);
        for index in 0..128 {
            if index != column && rows[index] >> column & 1 == 1 {
                rows[index] ^= rows[column];
                sources[index] ^= sources[column];
            }
        }
    }
    // 此时第 i 行恰好取出原向量的第 i 位，它由 sources[i] 中的取值异或得到。转成按列存。
    Some(Matrix128(std::array::from_fn(|source| {
        (0..128).fold(0, |column, bit| {
            column | (sources[bit] >> source & 1) << bit
        })
    })))
}

/// 测种方程的未知数个数：128 位状态加 1 位极性。
pub(crate) const UNKNOWNS: usize = 129;

/// 一条方程：`state · S ⊕ polarity · λ = value`。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Equation {
    pub state: u128,
    pub polarity: bool,
    pub value: bool,
}

/// 不定长的位集，第 i 位代表第 i 条方程。
#[derive(Clone, Default)]
struct Members(Vec<u64>);

impl Members {
    fn single(index: usize) -> Self {
        let mut words = vec![0; index / 64 + 1];
        words[index / 64] = 1 << (index % 64);
        Self(words)
    }

    fn contains(&self, index: usize) -> bool {
        self.word(index / 64) >> (index % 64) & 1 == 1
    }

    fn word(&self, index: usize) -> u64 {
        self.0.get(index).copied().unwrap_or(0)
    }

    fn add(&mut self, other: &Self) {
        if self.0.len() < other.0.len() {
            self.0.resize(other.0.len(), 0);
        }
        for (word, added) in self.0.iter_mut().zip(&other.0) {
            *word ^= added;
        }
    }
}

/// 消元中的一行，连同它是哪些输入方程之和。
#[derive(Clone)]
struct Reduced {
    equation: Equation,
    members: Members,
}

impl Reduced {
    /// 最低的非零系数位，第 128 位是极性。系数全零时返回 `None`。
    fn pivot(&self) -> Option<usize> {
        if self.equation.state != 0 {
            Some(self.equation.state.trailing_zeros() as usize)
        } else {
            self.equation.polarity.then_some(UNKNOWNS - 1)
        }
    }

    fn add(&mut self, other: &Self) {
        self.equation.state ^= other.equation.state;
        self.equation.polarity ^= other.equation.polarity;
        self.equation.value ^= other.equation.value;
        self.members.add(&other.members);
    }
}

/// 去掉哪一条方程能让方程组无矛盾。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Culprit {
    /// 恰有一条，是第几条加入的（从 0 数）。
    Unique(usize),
    Ambiguous,
    /// 去掉任何一条都不够。
    Impossible,
}

/// 逐条加入方程的消元器。
///
/// 每条化成 0 的方程都对应一个“校验组”：组内输入方程的系数之和为零，取值之和应当也为零。
/// 取值之和不为零的就是矛盾。从线性码的角度看，校验组就是校验矩阵的行。
#[derive(Clone)]
pub(crate) struct Elimination {
    /// 下标是主元位置。
    rows: Vec<Option<Reduced>>,
    checks: Vec<Reduced>,
    equations: usize,
    conflicts: usize,
}

impl Elimination {
    pub(crate) fn new() -> Self {
        Self {
            rows: vec![None; UNKNOWNS],
            checks: Vec::new(),
            equations: 0,
            conflicts: 0,
        }
    }

    /// 加入一条方程，返回加入后方程组是否仍无矛盾。
    pub(crate) fn push(&mut self, equation: Equation) -> bool {
        let mut row = Reduced {
            equation,
            members: Members::single(self.equations),
        };
        self.equations += 1;
        // 已有各行的主元都是自己的最低位，消去一位不会重新引入更低的位。
        while let Some(pivot) = row.pivot() {
            let Some(existing) = &self.rows[pivot] else {
                self.rows[pivot] = Some(row);
                return self.conflicts == 0;
            };
            row.add(existing);
        }
        self.conflicts += usize::from(row.equation.value);
        self.checks.push(row);
        self.conflicts == 0
    }

    pub(crate) fn equations(&self) -> usize {
        self.equations
    }

    pub(crate) fn rank(&self) -> usize {
        self.equations - self.checks.len()
    }

    pub(crate) fn is_consistent(&self) -> bool {
        self.conflicts == 0
    }

    /// 方程组有矛盾时，找出单独去掉后就没有矛盾的方程。
    ///
    /// 去掉第 i 条之后，剩下的校验关系是所有不含 i 的校验组之和。它们的取值之和全为零，
    /// 当且仅当每个校验组“是否含 i”与“是否矛盾”一致。所以把各组按矛盾与否取交或取补交即可。
    pub(crate) fn culprit(&self) -> Culprit {
        debug_assert!(!self.is_consistent());
        let mut found = None;
        for word in 0..self.equations.div_ceil(64) {
            let mut candidates = self.checks.iter().fold(u64::MAX, |kept, check| {
                let members = check.members.word(word);
                kept & if check.equation.value {
                    members
                } else {
                    !members
                }
            });
            // 至少有一个矛盾组参与求交，超出方程条数的位不会留下来。
            while candidates != 0 {
                if found.is_some() {
                    return Culprit::Ambiguous;
                }
                found = Some(word * 64 + candidates.trailing_zeros() as usize);
                candidates &= candidates - 1;
            }
        }
        found.map_or(Culprit::Impossible, Culprit::Unique)
    }

    /// 秩满时的唯一解（状态位，极性）。`flipped` 是按取反处理的方程：
    /// 去掉一条唯一的矛盾方程，与把它的取值取反，得到的解相同。秩不满时返回 `None`。
    pub(crate) fn solve(&self, flipped: Option<usize>) -> Option<(u128, bool)> {
        let (mut state, mut polarity) = (0_u128, false);
        // 主元是各行的最低位，从最高的主元往回代入。
        for (pivot, row) in self.rows.iter().enumerate().rev() {
            let row = row.as_ref()?;
            let mut value = row.equation.value;
            value ^= flipped.is_some_and(|index| row.members.contains(index));
            if pivot == UNKNOWNS - 1 {
                polarity = value;
            } else {
                // 主元自己的那一位此时还是 0，不影响求和。
                value ^= (row.equation.state & state).count_ones() & 1 == 1;
                value ^= row.equation.polarity && polarity;
                state |= u128::from(value) << pivot;
            }
        }
        Some((state, polarity))
    }

    /// 第 `index` 条方程出现在哪些校验组里，第 k 位代表第 k 组。即校验矩阵的第 `index` 列。
    #[cfg(test)]
    pub(crate) fn check_column(&self, index: usize) -> u64 {
        assert!(self.checks.len() <= 64);
        self.checks
            .iter()
            .enumerate()
            .fold(0, |column, (bit, check)| {
                column | u64::from(check.members.contains(index)) << bit
            })
    }
}

#[cfg(test)]
mod tests;
