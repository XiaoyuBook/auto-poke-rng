//! 集成测试共用的伪随机源。种子写死，每次运行的样本相同。
#![allow(dead_code)] // 各测试目标只用到其中一部分。

pub mod setups;
pub mod vectors;

use swsh_rng::{observe::Motion, prng::State};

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

/// 按定义重写的步进，供测试算真值。
pub fn step(state: State) -> State {
    let mixed = state.s0() ^ state.s1();
    State::new(
        state.s0().rotate_left(24) ^ mixed ^ mixed << 16,
        mixed.rotate_left(37),
    )
    .expect("非零状态的后继不会全零")
}

/// 在 `state` 上推进一次的动作，按定义重写。
pub fn motion_of(state: State) -> Motion {
    if state.s0() % 2 == state.s1() % 2 {
        Motion::Physical
    } else {
        Motion::Special
    }
}
