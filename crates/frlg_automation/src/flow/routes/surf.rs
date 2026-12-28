//! 英文火红和叶绿 Switch 2 的冲浪，每个版本 45 个地点。
//!
//! 按键、触发键和补偿与普通草丛完全相同，对照数据见 `tests/fixtures/flow/wild_surf.*`。
//! 存档时要已经在水面上，流程不会自己上水。狩猎地带冲浪不做，不在这里。
//!
//! 站位和朝向在对照脚本里没有记录，只能实机确认。只写地点的行未经实机验证；确认后在地点后面补上站位说明：
//! `surf!("Route 19", "19号水路 …")`，并把实机结果写进 `docs/HARDWARE_VALIDATION.md`。
use super::{
    FIRE_RED, Kind, Need, PartySlot, Route, Target, Tv, grass::sweet_scent, wild_on_leaf_green,
};
use crate::{
    flow::Key,
    map_reference::{FallbackReason, LearnOutcome},
};
use frlg_rng::pokemon::EncounterType;

macro_rules! surf {
    ($location:literal) => {
        surf!(@row $location, true,)
    };
    ($location:literal, $standing:literal) => {
        surf!(@row $location, false, Need::Standing($standing),)
    };
    (@row $location:literal, $unverified:expr, $($standing:expr,)?) => {
        Route {
            game: FIRE_RED,
            target: Target::Wild {
                location: $location,
                category: "Surfing",
                encounter: EncounterType::Surfing,
                // H26：与草丛相同，方法 1、2、4 都可能遇到。
                method: 199,
            },
            approach: sweet_scent,
            trigger: Key::A,
            kind: Kind::Battle,
            tv: Tv::Registered { offset: -5558 },
            offset: -303,
            party: PartySlot::Last,
            needs: &[
                $($standing,)?
                Need::OnWater,
                Need::FreePartySlot,
                Need::SweetScentLead,
                Need::MasterBallFirst,
                Need::TeachyTvOnY,
                Need::RareCandyFirst,
            ],
            blocked: None,
            unverified: $unverified,
        }
    };
}

pub(super) const ROUTES: &[Route] = &[
    surf!("Celadon City"),
    surf!("Cerulean Cave 1F"),
    surf!("Cerulean Cave B1F"),
    surf!("Cerulean City"),
    surf!("Cinnabar Island"),
    surf!("Five Island"),
    surf!("Five Island Meadow"),
    surf!("Five Island Memorial Pillar"),
    surf!("Five Island Resort Gorgeous"),
    surf!("Five Island Water Labyrinth"),
    surf!("Four Island"),
    surf!("Four Island Icefall Cave Back"),
    surf!("Four Island Icefall Cave Entrance"),
    surf!("Fuchsia City"),
    surf!("One Island"),
    surf!("One Island Kindle Road"),
    surf!("One Island Treasure Beach"),
    surf!("Pallet Town"),
    surf!("Route 4"),
    surf!("Route 6"),
    surf!("Route 10"),
    surf!("Route 11"),
    surf!("Route 12"),
    surf!("Route 13"),
    surf!("Route 19"),
    surf!("Route 20"),
    surf!("Route 21"),
    surf!("Route 22"),
    surf!("Route 23"),
    surf!("Route 24"),
    surf!("Route 25"),
    surf!("S.S Anne Exterior"),
    surf!("Seafoam Islands B3F"),
    surf!("Seafoam Islands B4F"),
    surf!("Seven Island Tanoby Ruins"),
    surf!("Seven Island Trainer Tower"),
    surf!("Six Island Green Path"),
    surf!("Six Island Outcast Island"),
    surf!("Six Island Ruin Valley"),
    surf!("Six Island Water Path"),
    surf!("Three Island Berry Forest"),
    surf!("Three Island Bond Bridge"),
    surf!("Two Island Cape Brink"),
    surf!("Vermilion City"),
    surf!("Viridian City"),
];

/// 叶绿的同一批地点，按键和补偿与火红相同。
pub(super) const LEAF_GREEN_ROUTES: &[Route] =
    &wild_on_leaf_green::<{ ROUTES.len() }>(ROUTES, surf!("Cerulean Cave 1F"));

impl Route {
    /// 首轮检查学到的地图参照能否用于这条路线，不能用时换成固定等待。
    ///
    /// SPEC-FRLG / Issue #38：站稳满 1 秒就算学到，而水面起伏一次可能更久，学到的只是其中一刻。
    /// 之后重开、退出电视、抓完返回时画面可能正好在另一刻：发 HOME 前的复核会停机，
    /// 等画面重新相符又会推迟触发键。所以水面路线一律固定等待，再以按 X 打开菜单确认，
    /// 按键与对照脚本相同，时刻不随画面变化。
    pub(in crate::flow) fn usable_map(&self, learned: LearnOutcome) -> LearnOutcome {
        match self.target {
            Target::Wild {
                encounter: EncounterType::Surfing,
                ..
            } if learned.map_reference().is_some() => {
                LearnOutcome::Fallback(FallbackReason::Afloat)
            }
            _ => learned,
        }
    }
}
