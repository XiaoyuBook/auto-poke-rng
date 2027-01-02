//! 剑盾用的 `Xoroshiro128+`。
//!
//! 步进、回退与取范围值的语义同 PKHeX 的 `Xoroshiro128Plus`（owoow 依赖它）。
//! 取 32 位数一律用输出的低 32 位，珍钻取的是高 32 位，两者不能混用。

use std::num::NonZeroU32;

/// 用固定种子构造发生器时的第二个状态字。
pub const XOROSHIRO_CONST: u64 = 0x82A2_B175_229D_6A5B;

/// 发生器的 128 位状态。全零不是合法状态：步进是线性的，从全零出发永远停在全零，
/// 所以字段私有，只能经 [`State::new`] 构造。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct State {
    s0: u64,
    s1: u64,
}

impl State {
    /// 两个字都是 0 时返回 `None`。
    pub fn new(s0: u64, s1: u64) -> Option<Self> {
        (s0 != 0 || s1 != 0).then_some(Self { s0, s1 })
    }

    pub fn s0(self) -> u64 {
        self.s0
    }

    pub fn s1(self) -> u64 {
        self.s1
    }

    /// 推进一次之后的状态。步进可逆，非零状态不会走到全零。
    pub(crate) fn stepped(self) -> Self {
        let mixed = self.s0 ^ self.s1;
        Self {
            s0: self.s0.rotate_left(24) ^ mixed ^ (mixed << 16),
            s1: mixed.rotate_left(37),
        }
    }

    /// 回退一次之后的状态，是 [`State::stepped`] 的逆。
    pub(crate) fn unstepped(self) -> Self {
        let mixed = self.s1.rotate_left(27);
        let s0 = (self.s0 ^ mixed ^ (mixed << 16)).rotate_left(40);
        Self { s0, s1: mixed ^ s0 }
    }

    /// 本状态对应的输出：两个字之和（回绕）。
    fn output(self) -> u64 {
        self.s0.wrapping_add(self.s1)
    }
}

/// 剑盾旷野使用的发生器。复制即得到同一位置的独立副本。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xoroshiro128Plus(State);

impl Xoroshiro128Plus {
    pub fn new(state: State) -> Self {
        Self(state)
    }

    /// 个体内层发生器的构造方式：第一个字取 32 位种子，第二个字固定。第二个字非零，状态恒合法。
    pub fn from_fixed_seed(seed: u32) -> Self {
        Self(State {
            s0: u64::from(seed),
            s1: XOROSHIRO_CONST,
        })
    }

    pub fn state(&self) -> State {
        self.0
    }

    /// 返回当前状态的输出并推进一次。
    #[allow(clippy::should_implement_trait)] // 发生器没有终点，不适合实现 Iterator。
    pub fn next(&mut self) -> u64 {
        let output = self.0.output();
        self.0 = self.0.stepped();
        output
    }

    /// 回退一次，返回回退之后那个状态的输出，即上一次 `next` 的返回值。
    pub fn prev(&mut self) -> u64 {
        self.0 = self.0.unstepped();
        self.0.output()
    }

    /// 取 `[0, bound)` 的值：把输出与“不小于 `bound - 1` 的全 1 掩码”相与，不小于 `bound` 就重抽。
    /// 返回（值，本次消耗的推进数）。推进数至少为 1，取决于状态，不能当成固定值。
    ///
    /// 掩码按 64 位算：`bound` 为 1 时前导零是 64，掩码为 0；`bound` 为 `0xFFFF_FFFF` 时掩码是
    /// 低 32 位全 1，低 32 位恰好全 1 的输出会被重抽。用 32 位类型算这两处都会出错。
    pub fn next_int(&mut self, bound: NonZeroU32) -> (u32, u32) {
        let bound = u64::from(bound.get());
        let mask = (1_u64 << (64 - (bound - 1).leading_zeros())) - 1;
        let mut advances = 0;
        loop {
            let value = self.next() & mask;
            advances += 1;
            if value < bound {
                // 掩码不超过 32 位，截断不丢信息。
                return (value as u32, advances);
            }
        }
    }

    /// 上界在编译期已知的 [`next_int`](Self::next_int)，只要值。
    pub(crate) fn roll<const BOUND: u32>(&mut self) -> u32 {
        self.next_int(const { NonZeroU32::new(BOUND).unwrap() }).0
    }

    /// 连续取 `times` 次、不看值，返回一共消耗的推进数。
    pub(crate) fn skip_rolls<const BOUND: u32>(&mut self, times: u32) -> u32 {
        let bound = const { NonZeroU32::new(BOUND).unwrap() };
        (0..times).map(|_| self.next_int(bound).1).sum()
    }
}
