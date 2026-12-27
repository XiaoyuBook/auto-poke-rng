//! 路线表：每个目标是一行数据，加上从读完档走到触发键之前的一个小函数。
//!
//! 加目标时写好走法函数，在 [`ROUTES`] 里加一行。新的类型、电视用法或队伍位置先给对应枚举加一项，
//! 编译器会指出流程里所有需要处理它的地方。
use super::{Flow, Key, gift};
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
    /// 领取的定点，没有战斗。
    Gift {
        category: &'static str,
        /// 全国图鉴编号。
        species: u16,
        /// 领到时的等级，每个版本固定。
        level: u8,
    },
}

/// 触发之后做什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 进入战斗，判闪后用大师球抓捕。
    Battle,
    /// 领取，没有战斗，只靠能力页判闪。`after` 是领取提示放完后回到地图的按键和等待毫秒。
    Gift { after: &'static [(Key, u64)] },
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
    /// 存档时面向的人或物。站位还没有实测。
    Facing(&'static str),
    /// 剧情进度、道具、钱或代币。
    Ready(&'static str),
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
            Self::Facing(what) => format!("面向{what}存档，具体站位待实机确认"),
            Self::Ready(what) => what.into(),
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

pub static ROUTES: &[Route] = &[
    Route {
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
    },
    gift::OMANYTE,
    gift::KABUTO,
    gift::AERODACTYL,
    gift::HITMONLEE,
    gift::HITMONCHAN,
    gift::MAGIKARP,
    gift::LAPRAS,
    gift::EEVEE,
    gift::ABRA,
    gift::CLEFAIRY,
    gift::DRATINI,
    gift::SCYTHER,
    gift::PORYGON,
];

/// 路线表里没有该方案时的说明。界面按开头几个字换成自己的用语，改动须与前端对照表同步。
const UNSUPPORTED: &str = "原生校准使用英文火红 Switch 2 华蓝洞窟 1F 草丛和领取类定点";

impl Route {
    /// 找出方案对应的路线。R.5：资格检查和启动准备都经过这里，不支持的方案在第一次按键之前拒绝。
    pub fn find(plan: &PlanSummary, options: &RunOptions) -> Result<&'static Self, String> {
        // 开启过神秘礼物的存档，继续菜单会多一行，尚未实录。
        if options.mystery_gift_enabled {
            return Err(UNSUPPORTED.into());
        }
        ROUTES
            .iter()
            .find(|route| route.game == plan.game && route.target.matches(plan))
            .ok_or_else(|| UNSUPPORTED.into())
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
            Self::Gift {
                category, species, ..
            } => !plan.is_wild() && plan.category == *category && plan.species_id == *species,
        }
    }

    /// 触发后可能在战斗里遇到的物种。没有战斗时为空，不需要精灵图和名称标签。
    pub fn battle_species(&self, game: &str) -> Vec<u16> {
        match self {
            Self::Wild {
                location, category, ..
            } => data::encounter_species(location, category, game),
            Self::Gift { .. } => Vec::new(),
        }
    }

    /// 刚得到、没有喂过糖的个体能否是这个物种和等级。
    /// 队伍已满或没有领到时，末位是别的宝可梦，等级不符就不会拿它反查。
    pub fn allows(&self, game: &str, id: u16, lv: u8) -> bool {
        match self {
            Self::Wild {
                location, category, ..
            } => data::encounter(location, category, game).is_some_and(|area| {
                area.slots.iter().any(|slot| {
                    slot.species == id && (slot.min_level..=slot.max_level).contains(&lv)
                })
            }),
            Self::Gift { species, level, .. } => (id, lv) == (*species, *level),
        }
    }

    /// 诊断记录用的地点和类别，领取的定点没有地点名。
    pub fn place(&self) -> (Option<&'static str>, &'static str) {
        match self {
            Self::Wild {
                location, category, ..
            } => (Some(location), category),
            Self::Gift { category, .. } => (None, category),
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
