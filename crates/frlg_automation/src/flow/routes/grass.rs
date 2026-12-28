//! 英文火红和叶绿 Switch 2 的普通草丛和洞穴地面，每个版本 75 个地点。
//!
//! 按键、触发键和补偿都相同，只有地点与站位不同，对照数据见 `tests/fixtures/flow/wild_grass.*`。
//! 狩猎地带要走路并另行投球，未知图腾不支持搜索，都不在这里。
//!
//! 站位和朝向在对照脚本里没有记录，只能实机确认。只写地点的行未经实机验证；确认后在地点后面补上站位说明：
//! `grass!("Route 1", "1号道路 …")`，并把实机结果写进 `docs/HARDWARE_VALIDATION.md`。
use super::{FIRE_RED, Kind, Need, PartySlot, Route, Target, Tv, wild_on_leaf_green};
use crate::flow::{Flow, Key};
use frlg_rng::pokemon::EncounterType;

macro_rules! grass {
    ($location:literal) => {
        grass!(@row $location, true,)
    };
    ($location:literal, $standing:literal) => {
        grass!(@row $location, false, Need::Standing($standing),)
    };
    (@row $location:literal, $unverified:expr, $($standing:expr,)?) => {
        Route {
            game: FIRE_RED,
            target: Target::Wild {
                location: $location,
                category: "Grass",
                encounter: EncounterType::Grass,
                // H26：方法 1、2、4 的普通野生都可能遇到，组合 199 依次核对 101、102、104。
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
    grass!("Cerulean Cave 1F", "华蓝洞窟 1F 草丛"),
    grass!("Cerulean Cave 2F"),
    grass!("Cerulean Cave B1F"),
    grass!("Digletts Cave B1F"),
    grass!("Five Island Lost Cave"),
    grass!("Five Island Lost Cave Item Room"),
    grass!("Five Island Meadow"),
    grass!("Five Island Memorial Pillar"),
    grass!("Four Island Icefall Cave 1F/B1F"),
    grass!("Four Island Icefall Cave Back"),
    grass!("Four Island Icefall Cave Entrance"),
    grass!("Mt Ember Exterior"),
    grass!("Mt Ember Ruby Path 1F"),
    grass!("Mt Ember Ruby Path B1F"),
    grass!("Mt Ember Ruby Path B1F Stairs"),
    grass!("Mt Ember Ruby Path B2F"),
    grass!("Mt Ember Ruby Path B2F Stairs"),
    grass!("Mt Ember Ruby Path B3F"),
    grass!("Mt Ember Summit Path 1F/3F"),
    grass!("Mt Ember Summit Path 2F"),
    grass!("Mt Moon 1F"),
    grass!("Mt Moon B1F"),
    grass!("Mt Moon B2F"),
    grass!("One Island Kindle Road"),
    grass!("One Island Treasure Beach"),
    grass!("Pokemon Mansion 1F-3F"),
    grass!("Pokemon Mansion B1F"),
    grass!("Pokemon Tower 3F"),
    grass!("Pokemon Tower 4F-5F"),
    grass!("Pokemon Tower 6F"),
    grass!("Pokemon Tower 7F"),
    grass!("Power Plant"),
    grass!("Rock Tunnel 1F"),
    grass!("Rock Tunnel B1F"),
    grass!("Route 1"),
    grass!("Route 2"),
    grass!("Route 3"),
    grass!("Route 4"),
    grass!("Route 5"),
    grass!("Route 6"),
    grass!("Route 7"),
    grass!("Route 8"),
    grass!("Route 9"),
    grass!("Route 10"),
    grass!("Route 11"),
    grass!("Route 12"),
    grass!("Route 13"),
    grass!("Route 14"),
    grass!("Route 15"),
    grass!("Route 16"),
    grass!("Route 17"),
    grass!("Route 18"),
    grass!("Route 21"),
    grass!("Route 22"),
    grass!("Route 23"),
    grass!("Route 24"),
    grass!("Route 25"),
    grass!("Seafoam Islands 1F"),
    grass!("Seafoam Islands B1F"),
    grass!("Seafoam Islands B2F"),
    grass!("Seafoam Islands B3F"),
    grass!("Seafoam Islands B4F"),
    grass!("Seven Island Sevault Canyon"),
    grass!("Seven Island Sevault Canyon Entrance"),
    grass!("Six Island Altering Cave"),
    grass!("Six Island Pattern Bush"),
    grass!("Six Island Ruin Valley"),
    grass!("Six Island Water Path"),
    grass!("Three Island Berry Forest"),
    grass!("Three Island Bond Bridge"),
    grass!("Three Island Port"),
    grass!("Two Island Cape Brink"),
    grass!("Victory Road 1F/3F"),
    grass!("Victory Road 2F"),
    grass!("Viridian Forest"),
];

/// 叶绿的同一批地点，按键和补偿与火红相同。
pub(super) const LEAF_GREEN_ROUTES: &[Route] =
    &wild_on_leaf_green::<{ ROUTES.len() }>(ROUTES, grass!("Cerulean Cave 1F"));

// 菜单选 POKéMON，打开队首的招式菜单，停在甜甜香气的确认上。
pub(super) fn sweet_scent(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.select_menu(0, 1)?;
    flow.tap(Key::A, 1500)?;
    flow.tap(Key::A, 1000)?;
    flow.tap(Key::Down, 500)
}
