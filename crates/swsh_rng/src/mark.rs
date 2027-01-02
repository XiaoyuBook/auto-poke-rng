//! 证章及其判定。

use crate::{encounter::Weather, prng::Xoroshiro128Plus};

/// 一种证章。时间证章和天气证章与 owoow 一样各算一种，不细分。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mark(u8);

const KEYS: [&str; 33] = [
    "Rare",
    "Uncommon",
    "Weather",
    "Time",
    "Fishing",
    // 以下 28 个是性格证章，顺序就是 `next_int(28)` 的取值。
    "Rowdy",
    "AbsentMinded",
    "Jittery",
    "Excited",
    "Charismatic",
    "Calmness",
    "Intense",
    "ZonedOut",
    "Joyful",
    "Angry",
    "Smiley",
    "Teary",
    "Upbeat",
    "Peeved",
    "Intellectual",
    "Ferocious",
    "Crafty",
    "Scowling",
    "Kindly",
    "Flustered",
    "PumpedUp",
    "ZeroEnergy",
    "Prideful",
    "Unsure",
    "Humble",
    "Thorny",
    "Vigor",
    "Slump",
];

impl Mark {
    pub const RARE: Self = Self(0);
    pub const UNCOMMON: Self = Self(1);
    pub const WEATHER: Self = Self(2);
    pub const TIME: Self = Self(3);
    pub const FISHING: Self = Self(4);

    /// 全部 33 种，性格证章在最后。
    pub fn all() -> impl Iterator<Item = Self> {
        (0..KEYS.len() as u8).map(Self)
    }

    /// 中文名表里的键。
    pub fn key(self) -> &'static str {
        KEYS[usize::from(self.0)]
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::all().find(|mark| mark.key() == key)
    }

    fn personality(roll: u32) -> Self {
        Self(Self::FISHING.0 + 1 + roll as u8)
    }
}

/// 证章判定的条件，同一次搜索里不变。
#[derive(Clone, Copy, Debug)]
pub(crate) struct MarkRoller {
    rounds: u32,
    /// 天气证章只在普通天气以外出现。
    weather: bool,
    fishing: bool,
}

impl MarkRoller {
    pub fn new(mark_charm: bool, weather: Weather, fishing: bool) -> Self {
        Self {
            rounds: if mark_charm { 3 } else { 1 },
            weather: weather != Weather::Normal,
            fishing,
        }
    }

    /// 命中即停，所以消耗的推进数取决于结果：后面的轮次不再取数，性格证章多取一次。
    pub fn roll(&self, rng: &mut Xoroshiro128Plus) -> Option<Mark> {
        (0..self.rounds).find_map(|_| {
            // 每轮先把六个数都取完再判断。不会出现的天气、钓鱼两项也照取。
            let rare = rng.roll::<1000>() == 0;
            let personality = rng.roll::<100>() == 0;
            let uncommon = rng.roll::<50>() == 0;
            let weather = rng.roll::<50>() == 0;
            let time = rng.roll::<50>() == 0;
            let fishing = rng.roll::<25>() == 0;
            if rare {
                Some(Mark::RARE)
            } else if personality {
                Some(Mark::personality(rng.roll::<28>()))
            } else if uncommon {
                Some(Mark::UNCOMMON)
            } else if weather && self.weather {
                Some(Mark::WEATHER)
            } else if time {
                Some(Mark::TIME)
            } else if fishing && self.fishing {
                Some(Mark::FISHING)
            } else {
                None
            }
        })
    }
}
