//! 路线表：每个目标是一行数据，加上从读完档走到触发键之前的一个小函数。
//!
//! 加目标时写好走法函数，在 [`ROUTES`] 里加一行。新的类型、电视用法或队伍位置先给对应枚举加一项，
//! 编译器会指出流程里所有需要处理它的地方。
use super::{
    Flow, Key,
    stationary::{self, Encounter},
};
use crate::project::{PlanSummary, RunOptions};
use frlg_rng::{data, pokemon::EncounterType};

/// 一条能自动运行的路线。
pub struct Route {
    /// 版本、语言和机型。
    pub game: &'static str,
    pub target: Target,
    /// 从地图走到触发键之前。固定等待和识图同时进行，用时计入第 0 轮测出的固定耗时。
    /// 需要走路的路线，站到触发点后先调用 [`Flow::learn_spot`]。
    pub approach: fn(&mut Flow<'_>) -> Result<(), String>,
    /// 决定个体的那一下按键。
    pub trigger: Key,
    pub kind: Kind,
    pub tv: Tv,
    /// 直接加到可用帧数上的固定补偿。
    pub offset: i32,
    pub party: PartySlot,
    /// 开跑前玩家要准备好的事项，不含全部路线共用的系统设置。
    pub needs: &'static [Need],
}

pub enum Target {
    /// 野生遭遇，物种由该地点的遭遇表决定。
    Wild {
        /// 英文地点名，与遭遇表一致。
        location: &'static str,
        category: &'static str,
        encounter: EncounterType,
        /// 反查使用的遭遇组合编号。
        method: u8,
    },
    /// 固定位置的目标，物种和等级都是定值，没有遭遇表。
    Static {
        /// 目标类别，与规划器的定点类别一致。
        category: &'static str,
        species: u16,
        level: u8,
    },
}

/// 触发之后做什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 甜甜香气引出野生战斗，判闪后用大师球抓捕。
    Battle,
    /// 与固定目标开战，触发前后的对话因目标而异。判闪与抓捕同 [`Self::Battle`]。
    Stationary(&'static Encounter),
}

impl Kind {
    pub(super) fn encounter(self) -> &'static Encounter {
        match self {
            Self::Battle => &stationary::SWEET_SCENT,
            Self::Stationary(encounter) => encounter,
        }
    }

    /// 抓获后第一次打开菜单时，光标通常在哪一行。只用于说明，实际行以画面为准。
    pub(super) fn usual_row(self) -> u8 {
        match self {
            // 触发前从 POKéMON 进入招式，游戏会记住这一行。
            Self::Battle => 1,
            // 触发前没有进过菜单的任何一项，读档后停在首行。
            Self::Stationary(_) => 0,
        }
    }
}

/// 目标帧较远时怎样看电视推帧。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tv {
    /// 登记到 Y。`offset` 是使用电视时再加到可用帧数上的补偿。
    Registered { offset: i32 },
}

/// 抓到或领到的个体在队伍哪一格。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartySlot {
    Last,
}

impl PartySlot {
    /// 队伍页光标从首位移到该格的按键。
    pub(super) fn keys(self) -> &'static [Key] {
        match self {
            // 从首位向上先到 CANCEL，再到最后一只，与队伍里有几只无关。
            Self::Last => &[Key::Up, Key::Up],
        }
    }
}

/// 开跑前准备项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// 存档时站在实测站位。
    Standing(&'static str),
    /// 存档时面朝目标，按一次 A 就开始对话或战斗。
    FacingTarget,
    /// 存档时再向上走一步就会触发。
    OneStepUp,
    /// 需要特定存档，读档画面还没有实录。带这一项的路线不能运行，确认后删掉它。
    UnrecordedSave,
    FreePartySlot,
    SweetScentLead,
    MasterBallFirst,
    /// 只在目标帧需要看电视时检查。
    TeachyTvOnY,
    /// 只在反查出多只时用到，没有糖则按多解停机。
    RareCandyFirst,
}

impl Need {
    /// 给玩家看的说明。
    pub fn describe(self) -> String {
        match self {
            Self::Standing(place) => format!("在{place}的实测站位存档"),
            Self::FacingTarget => {
                "紧挨目标、面朝它存档，按一次 A 就能开始对话或战斗，机关和前置剧情须已完成".into()
            }
            Self::OneStepUp => "在触发位置正下方存档，面朝上，向上走一步就会开始战斗".into(),
            Self::UnrecordedSave => {
                "需要能遇到它的特定存档。这类存档通常开启过神秘礼物，读档画面待实机确认".into()
            }
            Self::FreePartySlot => "队伍至少留一个空位".into(),
            Self::SweetScentLead => "队首带甜甜香气".into(),
            Self::MasterBallFirst => "球袋首位放大师球".into(),
            Self::RareCandyFirst => "道具页首行放神奇糖果，反查出多只时用来区分".into(),
            Self::TeachyTvOnY => {
                "需要看电视推帧时，道具页首行放神奇糖果，重要道具页首行放已登记的 TEACHY TV".into()
            }
        }
    }
}

const CERULEAN_CAVE_GRASS: Route = Route {
    game: "fr_nx2",
    target: Target::Wild {
        location: "Cerulean Cave 1F",
        category: "Grass",
        encounter: EncounterType::Grass,
        // H26：三种普通野生方法在 2.0 的此地点共用组合 199，依次核对 101、102、104。
        method: 199,
    },
    approach: sweet_scent,
    trigger: Key::A,
    kind: Kind::Battle,
    tv: Tv::Registered { offset: -5558 },
    offset: -303,
    party: PartySlot::Last,
    needs: &[
        Need::Standing("华蓝洞窟 1F 草丛"),
        Need::FreePartySlot,
        Need::SweetScentLead,
        Need::MasterBallFirst,
        Need::TeachyTvOnY,
        Need::RareCandyFirst,
    ],
};

pub static ROUTES: &[Route] = &[
    CERULEAN_CAVE_GRASS,
    stationary::HYPNO,
    stationary::ELECTRODE,
    stationary::SNORLAX,
    stationary::ARTICUNO,
    stationary::ZAPDOS,
    stationary::MOLTRES,
    stationary::MEWTWO,
    stationary::LUGIA,
    stationary::HO_OH,
    stationary::DEOXYS,
];

/// 路线表里没有该方案时的说明。界面按开头几个字换成自己的用语，改动须与前端对照表同步。
const UNSUPPORTED: &str = "原生校准使用英文火红 Switch 2 华蓝洞窟 1F 草丛或战斗类定点";

/// 路线已写好、但所需存档的画面还没有实录时的说明。前端按原文对照。
const UNRECORDED: &str = "待实机确认存档画面";

impl Route {
    /// 找出方案对应的路线。R.5：资格检查和启动准备都经过这里，不支持的方案在第一次按键之前拒绝。
    pub fn find(plan: &PlanSummary, options: &RunOptions) -> Result<&'static Self, String> {
        let route = ROUTES
            .iter()
            .find(|route| route.game == plan.game && route.target.matches(plan));
        // SPEC-FRLG：没见过的读档画面不能靠离线数据放行。改别的设置也不能让它运行，所以先说明。
        if route.is_some_and(|route| route.needs.contains(&Need::UnrecordedSave)) {
            return Err(UNRECORDED.into());
        }
        // 开启过神秘礼物的存档，继续菜单会多一行，尚未实录。
        if options.mystery_gift_enabled {
            return Err(UNSUPPORTED.into());
        }
        route.ok_or_else(|| UNSUPPORTED.into())
    }
}

impl Target {
    fn matches(&self, plan: &PlanSummary) -> bool {
        match self {
            Self::Wild {
                location, category, ..
            } => {
                plan.is_wild()
                    && plan.category == *category
                    && data::location_to_en(&plan.location) == *location
            }
            Self::Static {
                category, species, ..
            } => !plan.is_wild() && plan.category == *category && plan.species_id == *species,
        }
    }

    /// 可能遇到的全部物种。
    pub fn species(&self, game: &str) -> Vec<u16> {
        match self {
            Self::Wild {
                location, category, ..
            } => data::encounter_species(location, category, game),
            Self::Static { species, .. } => vec![*species],
        }
    }

    /// 刚捕获时该物种能否是这个等级。
    pub fn allows(&self, game: &str, id: u16, level: u8) -> bool {
        match self {
            Self::Wild {
                location, category, ..
            } => data::encounter(location, category, game).is_some_and(|area| {
                area.slots.iter().any(|slot| {
                    slot.species == id && (slot.min_level..=slot.max_level).contains(&level)
                })
            }),
            Self::Static {
                species,
                level: fixed,
                ..
            } => *species == id && *fixed == level,
        }
    }

    /// 类别，以及野生目标的英文地点名。
    pub fn place(&self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Wild {
                location, category, ..
            } => (category, Some(location)),
            Self::Static { category, .. } => (category, None),
        }
    }
}

// 草丛：菜单选 POKéMON，打开队首的招式菜单，停在甜甜香气的确认上。
fn sweet_scent(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.select_menu(0, 1)?;
    flow.tap(Key::A, 1500)?;
    flow.tap(Key::A, 1000)?;
    flow.tap(Key::Down, 500)
}
