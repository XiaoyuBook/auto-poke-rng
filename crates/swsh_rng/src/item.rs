//! 两种用道具结果就能对出位置的玩法：宝可梦中心的 ID 抽奖和机巧合成。
//!
//! 与 [`generate`](crate::generate) 一样，给定状态算这一次的结果。道具用英文键，中文名查
//! [`names`](crate::names) 的道具类。

use crate::{
    encounter::Weather,
    menu_close::MenuClose,
    observe::{Motion, motion_at},
    prng::{State, Xoroshiro128Plus},
};

/// 抽奖奖品，从小到大。末尾连续相同的位数每多一位升一档。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LotoPrize {
    MoomooMilk,
    PpUp,
    PpMax,
    RareCandy,
    MasterBall,
}

impl LotoPrize {
    /// 中文名表里的道具键。
    pub fn key(self) -> &'static str {
        match self {
            Self::MoomooMilk => "Moomoo Milk",
            Self::PpUp => "PP Up",
            Self::PpMax => "PP Max",
            Self::RareCandy => "Rare Candy",
            Self::MasterBall => "Master Ball",
        }
    }

    /// `number` 与 `id` 从个位起连续相同几位。两者都小于 100000。
    fn of(number: u32, id: u32) -> Option<Self> {
        let matched = (1..=5)
            .take_while(|digits| (number % 10_u32.pow(*digits)) == id % 10_u32.pow(*digits))
            .count();
        match matched {
            0 => None,
            1 => Some(Self::MoomooMilk),
            2 => Some(Self::PpUp),
            3 => Some(Self::PpMax),
            4 => Some(Self::RareCandy),
            _ => Some(Self::MasterBall),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LotoFrame {
    /// 计算的起点，即关菜单之前的状态。
    pub state: State,
    /// 关菜单消耗的推进数，不关菜单时为 0。
    pub jump: u32,
    /// 抽出的号码，0 到 99999，显示时补足五位。
    pub number: u32,
    /// 全部 ID 里最好的一档，都没中为 `None`。
    pub prize: Option<LotoPrize>,
}

impl LotoFrame {
    /// 从这个状态再推进一次时看到的动作。
    pub fn motion(&self) -> Motion {
        motion_at(self.state)
    }
}

/// 在 `state` 上关菜单再去抽奖的结果。`menu_close` 为 `None` 时不经过菜单。
///
/// `ids` 是各宝可梦能力页上显示的 ID，与判定闪光的 TID、SID 无关。只比后五位，
/// 传六位的也可以。
pub fn loto(
    state: State,
    weather: Weather,
    menu_close: Option<MenuClose>,
    ids: &[u32],
) -> LotoFrame {
    let mut rng = Xoroshiro128Plus::new(state);
    let jump = menu_close.map_or(0, |close| close.apply(weather, &mut rng));
    // 从高位到低位逐位抽。
    let number = (0..5).fold(0, |number, _| number * 10 + rng.roll::<10>());
    LotoFrame {
        state,
        jump,
        number,
        prize: ids.iter().filter_map(|id| LotoPrize::of(number, *id)).max(),
    }
}

/// 球果的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Apricorn {
    Black,
    Blue,
    Green,
    Pink,
    Red,
    White,
    Yellow,
}

impl Apricorn {
    /// 这种颜色能做出的三种球：球果球，和两种商店球。
    fn balls(self) -> [&'static str; 3] {
        match self {
            Self::Black => ["Heavy Ball", "Luxury Ball", "Dusk Ball"],
            Self::Blue => ["Lure Ball", "Dive Ball", "Net Ball"],
            Self::Green => ["Friend Ball", "Nest Ball", "Ultra Ball"],
            Self::Pink => ["Love Ball", "Heal Ball", "Ultra Ball"],
            Self::Red => ["Level Ball", "Repeat Ball", "Ultra Ball"],
            Self::White => ["Fast Ball", "Timer Ball", "Premier Ball"],
            Self::Yellow => ["Moon Ball", "Quick Ball", "Ultra Ball"],
        }
    }
}

/// 机巧合成的一个投入。owoow 的模型只覆盖球果和做糖饰的材料。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CramInput {
    Apricorn(Apricorn),
    SweetIngredient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CramFrame {
    /// 计算的起点，即关菜单之前的状态。
    pub state: State,
    /// 关菜单消耗的推进数，不关菜单时为 0。
    pub jump: u32,
    /// 做出的道具，中文名表里的道具键。
    pub item: &'static str,
    /// 是否一次做出多个。糖饰恒为否。
    pub bonus: bool,
}

impl CramFrame {
    /// 从这个状态再推进一次时看到的动作。
    pub fn motion(&self) -> Motion {
        motion_at(self.state)
    }
}

/// 在 `state` 上关菜单再去合成的结果。四个投入按放进去的先后排列，只要有一个是糖饰材料，
/// 做出来的就是糖饰。
pub fn cram(
    state: State,
    weather: Weather,
    menu_close: Option<MenuClose>,
    inputs: [CramInput; 4],
) -> CramFrame {
    let mut rng = Xoroshiro128Plus::new(state);
    let jump = menu_close.map_or(0, |close| close.apply(weather, &mut rng));
    let apricorns = inputs.map(|input| match input {
        CramInput::Apricorn(color) => Some(color),
        CramInput::SweetIngredient => None,
    });
    let (item, bonus) = match apricorns {
        [Some(a), Some(b), Some(c), Some(d)] => ball([a, b, c, d], &mut rng),
        // 糖饰也会取一次加倍判定，但不起作用。之后不再取数，不必模拟。
        _ => (sweet(&mut rng), false),
    };
    CramFrame {
        state,
        jump,
        item,
        bonus,
    }
}

fn sweet(rng: &mut Xoroshiro128Plus) -> &'static str {
    match rng.roll::<100>() {
        89.. => "Ribbon Sweet",
        79.. => "Star Sweet",
        _ => "Strawberry Sweet",
    }
}

/// 返回球和是否加倍。
fn ball(apricorns: [Apricorn; 4], rng: &mut Xoroshiro128Plus) -> (&'static str, bool) {
    // 取到 0 选最后一个投入。
    let [special, shop_one, shop_two] = apricorns[3 - rng.roll::<4>() as usize].balls();
    let tier = rng.roll::<100>();
    // 这一次判定优先于档位，所以放在后面取、先看。
    if rng.roll::<1000>() == 0 {
        let same = apricorns.iter().all(|color| *color == apricorns[0]);
        let item = if same { "Safari Ball" } else { "Sport Ball" };
        return (item, rng.roll::<1000>() == 0);
    }
    match tier {
        99.. => (special, rng.roll::<1000>() == 0),
        75.. => (shop_one, rng.roll::<100>() == 0),
        50.. => (shop_two, rng.roll::<100>() == 0),
        25.. => ("Great Ball", rng.roll::<100>() == 0),
        _ => ("Poké Ball", rng.roll::<100>() == 0),
    }
}
