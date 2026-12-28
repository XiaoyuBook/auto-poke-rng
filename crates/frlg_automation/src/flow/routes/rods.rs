//! 英文火红和叶绿 Switch 2 的三种钓竿，每个版本各 45 个地点，不含狩猎地带。
//!
//! 三种钓竿的按键、触发键和补偿都相同，只有遭遇表与登记的道具不同，
//! 对照数据见 `tests/fixtures/flow/wild_{old,good,super}_rod.*`。
//! 钓竿占了 Y，所以看电视改从背包打开。
//!
//! 对照脚本没有记录站在哪一格、朝哪边的水面，只能实机确认，目前全部不能运行。
//! 确认后把该地点改为放行，并把实机结果写进 `docs/HARDWARE_VALIDATION.md`。
use super::{
    Encounter, FIRE_RED, Kind, NO_TITLE_UNCONFIRMED, Need, PartySlot, Route, Target, Tv,
    UNCONFIRMED, on_leaf_green, stationary,
};
use crate::flow::{Flow, Key, steps::ms};
use frlg_rng::pokemon::EncounterType;
use std::time::Duration;

/// 松开 Y 后先等这么久再开始看咬钩提示，更早的画面还是抛竿动画。
const CAST_MS: u64 = 5400;

/// 从 [`CAST_MS`] 结束到目标等待开始的毫秒数，合计即附录 A.5 的 6400 + 100。
///
/// 收竿时刻与鱼什么时候咬钩无关，所以看提示与这段固定等待同时进行。
/// 等满 6400 才开始看，目标等待很短时会来不及确认，同一时序的每一轮都会作废。
pub(in crate::flow) const REEL_MS: u64 = 1100;

/// 从开始看到放弃的毫秒数：提前看的 1000，加上脚本每 10 ms 看一次、共 1000 次的 10 秒。
pub(super) const BITE_MS: u64 = 11_000;

/// 收竿之后的一场野生遭遇，只有等名字的时间比甜甜香气短。
pub(super) static HOOKED: Encounter = Encounter {
    named_ms: 5500,
    ..stationary::SWEET_SCENT
};

/// 放弃的原因，接在“第 N 轮作废”之后。
pub(in crate::flow) const NO_BITE: &str = "鱼没有咬钩";
const LATE: &str = "到目标帧仍未咬钩";
const UNSEEN: &str = "没有认出咬钩提示";

/// 对照数据里有鱼可钓的地点，三种钓竿相同。
const PLACES: [&str; 45] = [
    "Celadon City",
    "Cerulean Cave 1F",
    "Cerulean Cave B1F",
    "Cerulean City",
    "Cinnabar Island",
    "Five Island",
    "Five Island Meadow",
    "Five Island Memorial Pillar",
    "Five Island Resort Gorgeous",
    "Five Island Water Labyrinth",
    "Four Island",
    "Four Island Icefall Cave Back",
    "Four Island Icefall Cave Entrance",
    "Fuchsia City",
    "One Island",
    "One Island Kindle Road",
    "One Island Treasure Beach",
    "Pallet Town",
    "Route 4",
    "Route 6",
    "Route 10",
    "Route 11",
    "Route 12",
    "Route 13",
    "Route 19",
    "Route 20",
    "Route 21",
    "Route 22",
    "Route 23",
    "Route 24",
    "Route 25",
    "S.S Anne Exterior",
    "Seafoam Islands B3F",
    "Seafoam Islands B4F",
    "Seven Island Tanoby Ruins",
    "Seven Island Trainer Tower",
    "Six Island Green Path",
    "Six Island Outcast Island",
    "Six Island Ruin Valley",
    "Six Island Water Path",
    "Three Island Berry Forest",
    "Three Island Bond Bridge",
    "Two Island Cape Brink",
    "Vermilion City",
    "Viridian City",
];

/// 破旧钓竿、好钓竿、厉害钓竿依次相接，每种 45 行。
pub(super) const ROUTES: &[Route] = &{
    let mut rows = [row(PLACES[0], &OLD); 3 * PLACES.len()];
    let mut at = 0;
    while at < rows.len() {
        let rod = match at / PLACES.len() {
            0 => &OLD,
            1 => &GOOD,
            _ => &SUPER,
        };
        rows[at] = row(PLACES[at % PLACES.len()], rod);
        at += 1;
    }
    rows
};

/// 叶绿的同一批地点，按键和补偿与火红相同，能钓到的物种由叶绿的遭遇表决定。
pub(super) const LEAF_GREEN_ROUTES: &[Route] = &{
    let mut rows = [ROUTES[0]; ROUTES.len()];
    let mut at = 0;
    while at < rows.len() {
        rows[at] = on_leaf_green(ROUTES[at], NO_TITLE_UNCONFIRMED);
        at += 1;
    }
    rows
};

struct Rod {
    category: &'static str,
    encounter: EncounterType,
    needs: &'static [Need],
}

macro_rules! rod {
    ($encounter:ident, $category:literal, $name:literal) => {
        Rod {
            category: $category,
            encounter: EncounterType::$encounter,
            needs: &[
                Need::FreePartySlot,
                Need::MasterBallFirst,
                Need::RodOnY($name),
                Need::TeachyTvInBag,
                Need::RareCandyFirst,
            ],
        }
    };
}

const OLD: Rod = rod!(OldRod, "OldRod", "破旧钓竿");
const GOOD: Rod = rod!(GoodRod, "GoodRod", "好钓竿");
const SUPER: Rod = rod!(SuperRod, "SuperRod", "厉害钓竿");

const fn row(location: &'static str, rod: &Rod) -> Route {
    Route {
        game: FIRE_RED,
        target: Target::Wild {
            location,
            category: rod.category,
            encounter: rod.encounter,
            // H26：与草丛相同，方法 1、2、4 都可能遇到。
            method: 199,
        },
        approach: cast,
        trigger: Key::A,
        kind: Kind::Fishing,
        tv: Tv::Bag { offset: -5558 },
        offset: 152,
        party: PartySlot::Last,
        needs: rod.needs,
        blocked: Some(UNCONFIRMED),
    }
}

// 抛竿。余下的固定等待见 REEL_MS，由触发一步和看提示同时进行。
pub(super) fn cast(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.tap(Key::Y, CAST_MS)
}

impl Flow<'_> {
    /// 等咬钩提示，最晚看到 `target`。认到咬钩返回 `None`，否则返回本轮作废的原因。
    ///
    /// 咬钩后的提示一直停到按 A，因此认到之后可以放心等到目标时刻。
    pub(in crate::flow) fn await_bite(
        &mut self,
        target: Duration,
    ) -> Result<Option<&'static str>, String> {
        let now = self.port.now();
        let give_up = now + ms(BITE_MS);
        // AUT.1：错过目标时刻就不能再收竿，否则落点偏离时序，会把错误的偏差记进校正历史。
        let budget = target.min(give_up).saturating_sub(now).as_millis() as u64;
        // 步骤名留空，不存调试截图：编码和写盘在期限核对之后，提示出现得晚时会把收竿拖过目标时刻。
        Ok(match self.see_bite(budget)? {
            Some(true) => None,
            Some(false) => Some(NO_BITE),
            None if target <= give_up => Some(LATE),
            None => Some(UNSEEN),
        })
    }

    /// 看两种提示，咬钩为 `true`，没咬钩为 `false`，`budget_ms` 内都没认出为 `None`。
    pub(super) fn see_bite(&mut self, budget_ms: u64) -> Result<Option<bool>, String> {
        self.see("", budget_ms, |port| {
            if port.score("钓鱼咬钩")? > 95 {
                return Ok(Some(true));
            }
            Ok((port.score("钓鱼没咬钩")? > 95).then_some(false))
        })
    }

    /// 从地图打开背包，进重要道具页使用首行的 TEACHY TV。按键与等待见附录 A.2、A.6。
    ///
    /// 菜单先认光标所在行，再逐行移到 BAG，光标在首行时与脚本的 `下,1000` `下,500` 相同，
    /// 狩猎地带多一次 `下,1000`。
    pub(in crate::flow) fn open_tv_from_bag(&mut self) -> Result<(), String> {
        let bag = self.bag_row();
        let mut row = self.menu_key(Key::X, 3000, 0, |_| true)?;
        while row != bag {
            let (key, next) = if row < bag {
                (Key::Down, row + 1)
            } else {
                (Key::Up, row - 1)
            };
            let after = if next == bag { 500 } else { 1000 };
            row = self.menu_key(key, after, next, |seen| seen == next)?;
        }
        self.tap(Key::A, 0)?;
        if self.job.plan.route().kind.in_safari() {
            // 喂糖时打开背包只等 1500 ms，多出的部分可以用来扣回识图的耗时。
            self.repay(3500, 1500)?;
        } else {
            self.wait(3500)?;
        }
        for (key, after) in [(Key::Right, 2500), (Key::A, 500), (Key::A, 0)] {
            self.tap(key, after)?;
        }
        Ok(())
    }
}
