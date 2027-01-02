//! 动作位与观测。
//!
//! 在能力页或队伍列表按下摇杆，宝可梦做一次攻击动作，发生器恰好推进一次。
//! 动作是物理还是特殊，由推进之前的状态决定。

use crate::prng::State;

/// 一次攻击动作的种类，即动作位 0、1。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Motion {
    Physical,
    Special,
}

/// 在 `state` 上推进一次会看到的动作。
pub fn motion_at(state: State) -> Motion {
    if (state.s0() ^ state.s1()) & 1 == 0 {
        Motion::Physical
    } else {
        Motion::Special
    }
}

/// 画面上分出的两类动作。哪一类是物理事先不知道，由求解器定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionClass {
    A,
    B,
}

impl MotionClass {
    pub fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

/// 一次确实发生了的推进。`class` 为 `None` 表示看到了动作但分不清是哪一类，
/// 这时位置照常加一，只是不提供信息。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sighting {
    pub class: Option<MotionClass>,
}

impl Sighting {
    pub const UNCLEAR: Self = Self { class: None };

    pub fn of(class: MotionClass) -> Self {
        Self { class: Some(class) }
    }
}
