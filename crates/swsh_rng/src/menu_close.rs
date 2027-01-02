//! 关闭 X 菜单回到旷野时消耗的推进数。
//!
//! 场上每个 NPC 各取一次随机数，没按住方向时主角自己再取一到两次。取范围值会重抽，同样的
//! NPC 数在不同状态下消耗不同，所以消耗只能在具体状态上算出来。

use crate::{
    encounter::Weather,
    prng::{State, Xoroshiro128Plus},
};

/// 怎样关菜单。天气不在这里：它是遭遇表或调用方已有的条件，计算时传入。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuClose {
    /// 关菜单时参与取数的 NPC 数，由玩家标定。
    pub npcs: u8,
    /// 关菜单的同时推住摇杆。
    pub holding_direction: bool,
}

/// 时间线上的一次关菜单。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuCloseStep {
    /// 关菜单之前，相对起点的推进数。
    pub advances: u64,
    /// 关菜单之前的状态。
    pub state: State,
    /// 这一次消耗的推进数。
    pub consumed: u32,
}

impl MenuClose {
    /// 关一次菜单：推进 `rng`，返回消耗的推进数。
    pub fn apply(self, weather: Weather, rng: &mut Xoroshiro128Plus) -> u32 {
        let mut consumed = rng.skip_rolls::<91>(self.npcs.into());
        if !self.holding_direction {
            if matches!(
                weather,
                Weather::Normal | Weather::Overcast | Weather::HeavyFog
            ) {
                // owoow 注明游戏里是 `rand(2)`。两种写法只在低 32 位全为 1 时消耗不同，照 owoow 写。
                consumed += rng.skip_rolls::<0xFFFF_FFFF>(1);
            }
            consumed += rng.skip_rolls::<61>(1);
        }
        consumed
    }

    /// 从 `state` 起反复开关菜单 `closes` 次，每次关之前的位置和消耗。
    ///
    /// 推住方向且没有 NPC 时一次也不消耗，状态停在原地。这时推进数与 owoow 一样每行加一，
    /// 只起行号的作用，不代表状态真的前进了。
    pub fn timeline(self, weather: Weather, state: State, closes: u32) -> Vec<MenuCloseStep> {
        let mut rng = Xoroshiro128Plus::new(state);
        let mut advances = 0;
        (0..closes)
            .map(|_| {
                let state = rng.state();
                let consumed = self.apply(weather, &mut rng);
                let step = MenuCloseStep {
                    advances,
                    state,
                    consumed,
                };
                advances += u64::from(consumed.max(1));
                step
            })
            .collect()
    }
}

/// 在状态 `before` 上关菜单，观测到消耗了 `observed` 次推进，返回 0 到 `max_npcs` 里与之相符的
/// NPC 数，升序。不推方向时可能有多个，要换个状态再观测一次来区分；一个都没有说明前提有误。
pub fn npc_candidates(
    before: State,
    observed: u32,
    weather: Weather,
    holding_direction: bool,
    max_npcs: u8,
) -> Vec<u8> {
    (0..=max_npcs)
        .filter(|&npcs| {
            let close = MenuClose {
                npcs,
                holding_direction,
            };
            close.apply(weather, &mut Xoroshiro128Plus::new(before)) == observed
        })
        .collect()
}
