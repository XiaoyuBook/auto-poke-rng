//! 搜索结果的筛选条件。只决定一帧留不留，不影响任何一帧的计算。

use std::ops::RangeInclusive;

use crate::{
    encounter::Species,
    generate::{Frame, Shiny},
    mark::Mark,
};

/// 体型的九档，边界同 owoow。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeightBand {
    Xxxs,
    Xxs,
    Xs,
    S,
    M,
    L,
    Xl,
    Xxl,
    Xxxl,
}

impl HeightBand {
    /// 从小到大。
    pub const ALL: [Self; 9] = [
        Self::Xxxs,
        Self::Xxs,
        Self::Xs,
        Self::S,
        Self::M,
        Self::L,
        Self::Xl,
        Self::Xxl,
        Self::Xxxl,
    ];

    pub fn range(self) -> RangeInclusive<u8> {
        match self {
            Self::Xxxs => 0..=0,
            Self::Xxs => 1..=24,
            Self::Xs => 25..=59,
            Self::S => 60..=99,
            Self::M => 100..=155,
            Self::L => 156..=195,
            Self::Xl => 196..=230,
            Self::Xxl => 231..=254,
            Self::Xxxl => 255..=255,
        }
    }
}

/// 一项个体值的条件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IvFilter {
    /// 在两者之间，含两端。
    Within(u8, u8),
    /// 等于两者之一。
    Either(u8, u8),
}

impl IvFilter {
    fn accepts(self, iv: u8) -> bool {
        match self {
            Self::Within(min, max) => (min..=max).contains(&iv),
            Self::Either(one, other) => iv == one || iv == other,
        }
    }
}

/// 各项之间是“并且”，同一项里勾选的几种是“或者”。没有勾选、为 `None` 时不筛这一项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub species: Option<&'static Species>,
    /// 要不要气场。定点和暗雷没有气场，这一项对它们不起作用。
    pub brilliant: Option<bool>,
    /// 性格下标。队首是同步时性格由队首决定，一律通过。
    pub nature: Option<u8>,
    /// 只要加密常数能被 100 整除的。
    pub rare_ec: bool,
    /// 不闪也是一种可以勾选的类型。锁闪的定点同样受这一项约束；owoow 对锁闪的条目不看这一项，
    /// 只勾方块时仍返回全部帧，容易让人误以为能出闪。
    pub shiny: Vec<Shiny>,
    pub heights: Vec<HeightBand>,
    /// `None` 是“没有证章”。
    pub marks: Vec<Option<Mark>>,
    /// 依次为 HP、攻击、防御、特攻、特防、速度。
    pub ivs: [IvFilter; 6],
    /// 草丛暗雷最多走几步，从 1 起。其他类型不起作用。
    pub max_step: Option<u32>,
}

impl Default for Filter {
    /// 什么都不筛。
    fn default() -> Self {
        Self {
            species: None,
            brilliant: None,
            nature: None,
            rare_ec: false,
            shiny: Vec::new(),
            heights: Vec::new(),
            marks: Vec::new(),
            ivs: [IvFilter::Within(0, 31); 6],
            max_step: None,
        }
    }
}

impl Filter {
    pub fn accepts(&self, frame: &Frame) -> bool {
        // 帧里没有这一项的值（如定点的气场），或者没有设条件，都算通过。
        fn same<T: PartialEq>(wanted: Option<T>, actual: Option<T>) -> bool {
            match (wanted, actual) {
                (Some(wanted), Some(actual)) => wanted == actual,
                _ => true,
            }
        }
        fn chosen<T: PartialEq>(choices: &[T], actual: T) -> bool {
            choices.is_empty() || choices.contains(&actual)
        }
        same(self.species.map(|s| s.key), Some(frame.species.key))
            && same(self.brilliant, frame.brilliant)
            && same(self.nature, frame.nature)
            && (!self.rare_ec || frame.ec.is_multiple_of(100))
            && chosen(&self.shiny, frame.shiny)
            && chosen(&self.marks, frame.mark)
            && (self.heights.is_empty()
                || self
                    .heights
                    .iter()
                    .any(|band| band.range().contains(&frame.height)))
            && self
                .ivs
                .iter()
                .zip(frame.ivs)
                .all(|(rule, iv)| rule.accepts(iv))
            && self
                .max_step
                .is_none_or(|max| frame.step.is_none_or(|step| step <= max))
    }
}
