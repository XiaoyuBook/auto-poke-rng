//! 集成测试共用的伪随机源。种子写死，每次运行的样本相同。
#![allow(dead_code)] // 各测试目标只用到其中一部分。

use swsh_rng::prng::State;

/// SplitMix64。与被测的发生器无关，避免拿被测代码给自己出题。
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ value >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ value >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ value >> 31
    }

    /// `[0, bound)` 的整数。取模偏差对测试样本没有影响。
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    pub fn state(&mut self) -> State {
        State::new(self.next(), self.next()).expect("随机状态不会全零")
    }
}
