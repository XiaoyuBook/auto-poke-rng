//! 遭遇之前由环境消耗的推进数：雨点、飞入区域，以及它们与关菜单的先后次序。

use crate::{encounter::Weather, menu_close::MenuClose, prng::Xoroshiro128Plus};

/// `ticks` 个雨点，每个取两次数。返回消耗的推进数，下同。
pub fn rain(rng: &mut Xoroshiro128Plus, ticks: u32) -> u32 {
    rng.skip_rolls::<20_001>(2 * ticks)
}

/// 飞入区域时的一次地图记忆判定。
pub fn map_memory(rng: &mut Xoroshiro128Plus) -> u32 {
    rng.skip_rolls::<100>(1)
}

/// 区域加载时的 `count` 次判定。
pub fn area_load(rng: &mut Xoroshiro128Plus, count: u32) -> u32 {
    rng.skip_rolls::<100>(count)
}

/// 区域加载时 `npcs` 个 NPC 各一次判定。
pub fn area_npcs(rng: &mut Xoroshiro128Plus, npcs: u32) -> u32 {
    rng.skip_rolls::<91>(npcs)
}

/// 各段固定时长里落下的雨点数。不下雨的天气都是 0。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RainTicks {
    /// 从队伍列表退回主菜单。飞行时连同打开地图一起算。
    pub summary: u32,
    /// 从主菜单回到旷野。
    pub after_close_menu: u32,
    /// 草丛暗雷的一步没有遇敌。
    pub hidden_step_fail: u32,
}

impl RainTicks {
    pub fn of(weather: Weather, flying: bool) -> Self {
        let (summary, after_close_menu) = if flying { (6, 3) } else { (3, 2) };
        // 雷雨的雨点恰好是下雨的两倍。
        let scale = match weather {
            Weather::Raining => 1,
            Weather::Thunderstorm => 2,
            _ => 0,
        };
        Self {
            summary: summary * scale,
            after_close_menu: after_close_menu * scale,
            hidden_step_fail: 3 * scale,
        }
    }
}

/// 计入雨点的影响。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rain {
    /// 时长不固定的那一段里的雨点数，由玩家标定。飞入区域时是区域加载期间，
    /// 不飞时是关菜单到触发遭遇之间。两段不会同时出现，所以只有一个数。
    pub ticks: u16,
}

/// 飞入区域。两个数都由玩家标定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fly {
    /// 区域加载的判定次数。
    pub area_load: u16,
    pub npcs: u8,
}

/// 从确定状态到遭遇判定之间要经过什么。各项互相独立，为 `None` 时整步跳过。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Approach {
    pub menu_close: Option<MenuClose>,
    pub rain: Option<Rain>,
    pub fly: Option<Fly>,
}

impl Approach {
    /// 按游戏里的次序推进 `rng`，返回消耗的推进数。
    pub fn apply(&self, weather: Weather, rng: &mut Xoroshiro128Plus) -> u32 {
        let fixed = RainTicks::of(weather, self.fly.is_some());
        let mut consumed = 0;
        if self.rain.is_some() {
            consumed += rain(rng, fixed.summary);
        }
        if self.fly.is_some() {
            consumed += map_memory(rng);
        }
        if self.rain.is_some() {
            consumed += rain(rng, fixed.after_close_menu);
        }
        if let Some(fly) = self.fly {
            consumed += area_load(rng, fly.area_load.into());
            consumed += area_npcs(rng, fly.npcs.into());
        }
        let calibrated = self.rain.map_or(0, |rain| rain.ticks.into());
        if self.fly.is_some() {
            consumed += rain(rng, calibrated);
        }
        if let Some(menu_close) = self.menu_close {
            consumed += menu_close.apply(weather, rng);
        }
        if self.fly.is_none() {
            consumed += rain(rng, calibrated);
        }
        consumed
    }
}
