//! 路线表：每个目标是一行数据，加上从读完档走到触发键之前的一个小函数。
//!
//! 每一批目标一个子模块，写好走法函数和各行数据后，把它的表列进 [`GROUPS`]。
//! 路线按版本区分：各批先写火红的行，再由 [`on_leaf_green`] 给出叶绿的行，只写不同之处。
//! Switch 1 的行由 [`on_switch_1`] 从全部 Switch 2 的行统一得出，新增一批时不用另写。
//! 新的类型、电视用法或队伍位置先给对应枚举加一项，编译器会指出流程里所有需要处理它的地方。
use super::{Flow, Key};
use crate::project::{PlanSummary, RunOptions};
use frlg_rng::{data, pokemon::EncounterType};

mod gift;
mod grass;
mod roaming;
mod rods;
mod safari;
mod starter;
mod stationary;
mod surf;
mod togepi;
pub(super) use rods::NO_BITE;
pub use stationary::Encounter;
pub(super) use stationary::Ending;
use togepi::WILD;

/// 英文火红、Switch 2。
const FIRE_RED: &str = "fr_nx2";
/// 英文叶绿、Switch 2。
const LEAF_GREEN: &str = "lg_nx2";
/// 英文火红、Switch 1。
const FIRE_RED_1: &str = "fr_nx";
/// 英文叶绿、Switch 1。
const LEAF_GREEN_1: &str = "lg_nx";

/// 一条路线。列入表里不代表能运行，见 [`Route::blocked`]。
#[derive(Clone, Copy)]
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
    /// 还不能运行的原因，`None` 表示可以运行。能否运行只看这一项，不从准备项推断。
    /// 资格检查、启动和界面都原样取用，前端按原文换成自己的用语。
    pub blocked: Option<&'static str>,
}

#[derive(Clone, Copy)]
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
    /// 抛竿后等咬钩，收竿进入战斗。没咬钩的一轮作废。判闪与抓捕同 [`Self::Battle`]。
    Fishing,
    /// 与固定目标开战，触发前后的对话因目标而异。判闪与抓捕同 [`Self::Battle`]。
    Stationary(&'static Encounter),
    /// 狩猎地带：先入园走到触发点，再用甜甜香气或钓竿（`rod`）遇敌。不能用大师球，
    /// 按顺序投球、丢诱饵和石头。判闪之后没抓到或逃跑的一轮作废。
    Safari { rod: bool },
    /// 领取，没有战斗，只靠能力页判闪。`after` 是领取提示放完后回到地图的按键和等待毫秒。
    Gift { after: &'static [(Key, u64)] },
    /// 游走：触发后飞到草丛边走边找，遇到后判闪抓捕，对方逃跑就继续找。
    Roaming,
    /// 御三家：同样是领取，但没有糖可喂，一轮分不清时用最近几轮的候选一起定位。
    Starter,
    /// 领蛋：先抓一只野生核对 Seed，对上才骑车孵化，读孵出来的个体。
    Egg,
}

impl Kind {
    /// 目标本身是否在战斗画面上判过闪，也就是精灵图正面认出是普通的。
    ///
    /// 领取和孵蛋只有信息页的出闪标志可看，没认到标志可能是普通，也可能是标志认不出。
    pub(super) fn judged_in_battle(self) -> bool {
        match self {
            Self::Battle
            | Self::Fishing
            | Self::Stationary(_)
            | Self::Safari { .. }
            | Self::Roaming => true,
            Self::Gift { .. } | Self::Starter | Self::Egg => false,
        }
    }

    /// 触发之后的战斗，领取类没有。
    pub(super) fn encounter(self) -> Option<&'static Encounter> {
        match self {
            Self::Battle => Some(&stationary::SWEET_SCENT),
            Self::Fishing => Some(&rods::HOOKED),
            Self::Stationary(encounter) => Some(encounter),
            Self::Safari { rod: false } => Some(&stationary::SWEET_SCENT),
            Self::Safari { rod: true } => Some(&rods::HOOKED),
            Self::Roaming => Some(&roaming::MET),
            // 核对 Seed 用的那只野生。
            Self::Egg => Some(&stationary::SWEET_SCENT),
            Self::Gift { .. } | Self::Starter => None,
        }
    }

    /// 走法函数结束后，到目标等待开始之前还要固定等的毫秒数，计入固定耗时。
    pub(super) fn lead_ms(self) -> u64 {
        match self {
            Self::Battle
            | Self::Stationary(_)
            | Self::Gift { .. }
            | Self::Starter
            | Self::Safari { rod: false }
            | Self::Roaming
            | Self::Egg => 0,
            Self::Fishing | Self::Safari { rod: true } => rods::REEL_MS,
        }
    }

    /// 触发之前要抛竿等咬钩。
    pub(super) fn casts(self) -> bool {
        matches!(self, Self::Fishing | Self::Safari { rod: true })
    }

    /// 在狩猎地带里触发：要入园走路，主菜单首行多出 RETIRE。
    pub(super) fn in_safari(self) -> bool {
        matches!(self, Self::Safari { .. })
    }

    /// 抓获或领到后第一次打开菜单时，光标通常在哪一行。只用于说明，实际行以画面为准。
    /// `tv` 表示本次看了电视。
    pub(super) fn usual_row(self, tv: bool) -> u8 {
        match self {
            // 触发前从 POKéMON 进入招式，游戏会记住这一行。
            Self::Battle => 1,
            // 电视从背包打开，光标留在 BAG。
            Self::Fishing if tv => 2,
            // 狩猎地带各行顺延一行。用过甜甜香气停在 POKéMON，从背包看过电视再钓鱼停在 BAG。
            Self::Safari { rod: false } => 2,
            Self::Safari { rod: true } if tv => 3,
            Self::Safari { rod: true } => 0,
            // 触发前没有进过菜单的任何一项，读档后停在首行。
            Self::Fishing | Self::Stationary(_) | Self::Gift { .. } | Self::Starter => 0,
            // 最后一次用菜单是进背包补喷雾。
            Self::Roaming => 2,
            // 看电视时自行车从背包拿出，光标留在 BAG。
            Self::Egg if tv => 2,
            // 读核对用的野生时进过 POKéMON。不看电视时自行车登记在 Y，不再动菜单。
            Self::Egg => 1,
        }
    }

    /// 主菜单里 POKéMON 在第几行，从 0 起。
    pub(super) fn party_row(self) -> u8 {
        match self {
            // 领图鉴在御三家之后，此时主菜单没有 POKéDEX，POKéMON 是首行。
            Self::Starter => 0,
            // 首行多出 RETIRE，其余各行顺延。
            Self::Safari { .. } => 2,
            Self::Battle
            | Self::Fishing
            | Self::Stationary(_)
            | Self::Gift { .. }
            | Self::Roaming
            | Self::Egg => 1,
        }
    }
}

/// 目标帧较远时怎样看电视推帧。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tv {
    /// 不看电视，目标帧再远也直接等。
    Never,
    /// 登记到 Y。`offset` 是使用电视时再加到可用帧数上的补偿。
    Registered { offset: i32 },
    /// 快捷键留给钓竿，从背包的重要道具页首行打开。`offset` 同上。
    Bag { offset: i32 },
    /// 从背包打开，推帧不按固定补偿折算，改用 `baseline` 加走路用时，见 [`crate::grass::Plan`]。
    /// 只有狩猎地带草丛使用（#10 附录 A.6）。
    Baseline { baseline: i32 },
}

impl Tv {
    /// 使用电视时再加到可用帧数上的补偿。按基线折算的不另加。
    pub(crate) fn offset(self) -> i32 {
        match self {
            Self::Baseline { .. } => 0,
            Self::Registered { offset } | Self::Bag { offset } => offset,
            Self::Never => 0,
        }
    }
}

/// 抓到或领到的个体在队伍哪一格。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartySlot {
    /// 第 1 格，领取前队伍是空的。
    First,
    Last,
    /// 第 5 格，第 6 格另有一只。
    Fifth,
}

impl PartySlot {
    /// 队伍页光标从首位移到该格的按键。
    pub(super) fn keys(self) -> &'static [Key] {
        match self {
            Self::First => &[],
            // 从首位向上先到 CANCEL，再到最后一只，与队伍里有几只无关。
            Self::Last => &[Key::Up, Key::Up],
            // 再向上一只，要求队伍正好六只。
            Self::Fifth => &[Key::Up, Key::Up, Key::Up],
        }
    }
}

/// 开跑前准备项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// 存档时站在实测站位。
    Standing(&'static str),
    /// 存档时已经在水面上，流程不会自己上水。
    OnWater,
    /// 存档时面朝目标，按一次 A 就开始对话或战斗。
    FacingTarget,
    /// 存档时再向上走一步就会触发。
    OneStepUp,
    /// 存档时面向的人或物。站位还没有实测。
    Facing(&'static str),
    /// 剧情进度、道具、钱或代币。
    Ready(&'static str),
    FreePartySlot,
    SweetScentLead,
    MasterBallFirst,
    /// 只在目标帧需要看电视时检查。
    TeachyTvOnY,
    /// 只在目标帧需要看电视时检查。快捷键不归电视用。
    TeachyTvInBag,
    /// 要用的钓竿，登记到 Y。
    RodOnY(&'static str),
    /// 只在反查出多只时用到，没有糖时分不清是哪一只，见 SPEC-FRLG。
    RareCandyFirst,
}

impl Need {
    /// 给玩家看的说明。
    pub fn describe(self) -> String {
        match self {
            Self::Standing(place) => format!("在{place}的实测站位存档"),
            Self::OnWater => "先冲浪到水面上再存档".into(),
            Self::FacingTarget => {
                "紧挨目标、面朝它存档，按一次 A 就能开始对话或战斗，机关和前置剧情须已完成".into()
            }
            Self::OneStepUp => "在触发位置正下方存档，面朝上，向上走一步就会开始战斗".into(),
            Self::Facing(what) => format!("面向{what}存档，具体站位待实机确认"),
            Self::Ready(what) => what.into(),
            Self::FreePartySlot => "队伍至少留一个空位".into(),
            Self::SweetScentLead => "队首带甜甜香气".into(),
            Self::MasterBallFirst => "球袋首位放大师球".into(),
            Self::RareCandyFirst => "道具页首行放神奇糖果，反查出多只时用来区分".into(),
            Self::RodOnY(rod) => format!("重要道具页第三行放{rod}，并登记到 Y"),
            Self::TeachyTvInBag => {
                "需要看电视推帧时，重要道具页首行放 TEACHY TV，不要登记到 Y".into()
            }
            Self::TeachyTvOnY => {
                "需要看电视推帧时，道具页首行放神奇糖果，重要道具页首行放已登记的 TEACHY TV".into()
            }
        }
    }
}

/// 各批目标在 Switch 2 上的路线，每个子模块两张表，火红在前。
const GROUPS: &[&[Route]] = &[
    grass::ROUTES,
    stationary::ROUTES,
    gift::ROUTES,
    surf::ROUTES,
    rods::ROUTES,
    roaming::ROUTES,
    safari::ROUTES,
    starter::ROUTES,
    grass::LEAF_GREEN_ROUTES,
    stationary::LEAF_GREEN_ROUTES,
    gift::LEAF_GREEN_ROUTES,
    surf::LEAF_GREEN_ROUTES,
    rods::LEAF_GREEN_ROUTES,
    roaming::LEAF_GREEN_ROUTES,
    safari::LEAF_GREEN_ROUTES,
    starter::LEAF_GREEN_ROUTES,
];

static SWITCH_2: [Route; count(GROUPS)] = join(GROUPS);

/// 路线表：先是 Switch 2 的各批目标，再按同样次序接 Switch 1 的。
pub static ROUTES: &[Route] = &join::<{ 2 * count(GROUPS) }>(&[&SWITCH_2, &on_switch_1(SWITCH_2)]);

const fn count(groups: &[&[Route]]) -> usize {
    let (mut total, mut group) = (0, 0);
    while group < groups.len() {
        total += groups[group].len();
        group += 1;
    }
    total
}

const fn join<const N: usize>(groups: &[&[Route]]) -> [Route; N] {
    let mut all = [groups[0][0]; N];
    let (mut at, mut group) = (0, 0);
    while group < groups.len() {
        let mut row = 0;
        while row < groups[group].len() {
            all[at] = groups[group][row];
            at += 1;
            row += 1;
        }
        group += 1;
    }
    all
}

/// 路线表里没有该方案时的说明。界面按开头几个字换成自己的用语，改动须与前端对照表同步。
const UNSUPPORTED: &str = "原生校准使用英文火红 Switch 2 华蓝洞窟 1F 草丛、战斗类或领取类定点";

/// 站位还没有实机确认的路线填在 [`Route::blocked`] 里的原因，与前端对照表同步。
const UNCONFIRMED: &str = "待实机确认站位";

/// 游走三兽不能运行的原因，与前端对照表同步。
const NO_REPEL_IMAGE: &str = "缺少喷雾用完提示的识图图片，走路路线待实机确认";

/// 波克比不能运行的原因，与前端对照表同步。
const UNCONFIRMED_RIDE: &str = "待实机确认领蛋站位与骑车路线";
/// 狩猎地带不能运行的原因，与前端对照表同步。那里的主菜单首行是 RETIRE，BAG 和 OPTION 的相对位置
/// 与平常不同，现有样本认不出，见 `initialization/vision/tests.rs`。
const NO_SAFARI_MENU: &str = "缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线";

/// 御三家不能运行的原因，与前端对照表同步。
///
/// R.5 / #42：领到图鉴之前主菜单没有 POKéDEX 一行，其余各行都往上移，领取前连 POKéMON 也没有。
/// 首轮检查按七行菜单认 BAG 和 OPTION 的位置，认不出这两种菜单。录到之前不能运行。
const NO_POKEDEX_MENU: &str = "缺少没有图鉴时的主菜单图片";

// R.5 / #45：首轮检查靠 HOME 上的游戏名和标题画面的标志认游戏，内置的两块样本都取自英文火红
// （`initialization/vision.rs` 的 `home` 和 `title`）。叶绿的样本录到之前，叶绿的行一律写明原因，
// 不能用火红的样本代替：那样会在选了叶绿时把火红跑起来。以下原因都与前端对照表同步。
/// 只缺识别游戏用的图片。
const NO_TITLE: &str = "缺少叶绿的 HOME 标题和标题画面图片";
/// 火红的站位也没有确认，或只在火红确认过。
const NO_TITLE_UNCONFIRMED: &str = "缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位";

/// 游走三兽，火红还差的也没有补上。
const NO_TITLE_REPEL: &str =
    "缺少叶绿的 HOME 标题和标题画面图片，缺少喷雾用完提示的识图图片，走路路线待实机确认";
/// 波克比，火红的站位和路线也没有确认。
const NO_TITLE_RIDE: &str = "缺少叶绿的 HOME 标题和标题画面图片，待实机确认领蛋站位与骑车路线";
/// 狩猎地带，火红还差的也没有补上。
const NO_TITLE_SAFARI: &str =
    "缺少叶绿的 HOME 标题和标题画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线";

/// 御三家，没有图鉴时的主菜单同样没有录到。
const NO_TITLE_POKEDEX: &str = "缺少叶绿的 HOME 标题和标题画面图片，缺少没有图鉴时的主菜单图片";

/// 火红的一行换成叶绿。目标、按键和补偿照旧，有差异的由调用方另写。`reason` 是还不能运行的原因。
const fn on_leaf_green(route: Route, reason: &'static str) -> Route {
    Route {
        game: LEAF_GREEN,
        blocked: Some(reason),
        ..route
    }
}

/// 野生地点整批换成叶绿，物种和等级由叶绿的遭遇表决定。站位只在火红实测过，
/// 所以各行除地点外都取自没有站位的 `unconfirmed`。
const fn wild_on_leaf_green<const N: usize>(rows: &[Route], unconfirmed: Route) -> [Route; N] {
    let mut all = [on_leaf_green(unconfirmed, NO_TITLE_UNCONFIRMED); N];
    let mut at = 0;
    while at < N {
        all[at].target = rows[at].target;
        at += 1;
    }
    all
}

// R.5 / #46：Switch 1 的行都缺系统画面样本（见 `vision::missing_samples`），原因写在最前，
// 后面接上 Switch 2 的同一行还差什么。文字与前端对照表同步。
macro_rules! switch_1_reason {
    ($rest:literal) => {
        (
            $rest,
            concat!("缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，", $rest),
        )
    };
}

/// 只缺 Switch 1 的系统画面。
const NO_PAGES: &str = "缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片";
/// Switch 2 的原因与 Switch 1 的原因逐条对应。
const SWITCH_1_REASONS: &[(&str, &str)] = &[
    switch_1_reason!("待实机确认站位"),
    switch_1_reason!("待实机确认存档画面"),
    switch_1_reason!("缺少叶绿的 HOME 标题和标题画面图片"),
    switch_1_reason!("缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位"),
    switch_1_reason!("缺少叶绿的 HOME 标题和标题画面图片，待实机确认存档画面"),
    switch_1_reason!("缺少叶绿的 HOME 标题和标题画面图片、防御形态的精灵图，待实机确认存档画面"),
    switch_1_reason!("缺少喷雾用完提示的识图图片，走路路线待实机确认"),
    switch_1_reason!("待实机确认领蛋站位与骑车路线"),
    switch_1_reason!("缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线"),
    switch_1_reason!(
        "缺少叶绿的 HOME 标题和标题画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线"
    ),
    switch_1_reason!(
        "缺少叶绿的 HOME 标题和标题画面图片，缺少喷雾用完提示的识图图片，走路路线待实机确认"
    ),
    switch_1_reason!("缺少叶绿的 HOME 标题和标题画面图片，待实机确认领蛋站位与骑车路线"),
    switch_1_reason!("缺少没有图鉴时的主菜单图片"),
    switch_1_reason!("缺少叶绿的 HOME 标题和标题画面图片，缺少没有图鉴时的主菜单图片"),
    // 凤王的缺图先于路线检查，原因须相同。
    (stationary::NO_HO_OH, stationary::NO_HO_OH),
];

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut at = 0;
    while at < a.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// Switch 2 的各行换成 Switch 1。目标、按键、补偿和准备项照旧：同一版本的游戏里，站位与主机无关。
/// 启动时刻和系统标签由 [`Console`](crate::console::Console) 决定，不写在行里。
/// 原因不在 [`SWITCH_1_REASONS`] 里时编译失败，避免新增的行漏写。
const fn on_switch_1<const N: usize>(mut rows: [Route; N]) -> [Route; N] {
    let mut at = 0;
    while at < N {
        rows[at].game = if same(rows[at].game, FIRE_RED) {
            FIRE_RED_1
        } else {
            assert!(same(rows[at].game, LEAF_GREEN));
            LEAF_GREEN_1
        };
        rows[at].blocked = Some(match rows[at].blocked {
            None => NO_PAGES,
            Some(reason) => {
                let mut found = 0;
                while !same(SWITCH_1_REASONS[found].0, reason) {
                    found += 1;
                }
                SWITCH_1_REASONS[found].1
            }
        });
        at += 1;
    }
    rows
}

/// 目标只在另一个版本里有时，说明选错了版本。
fn wrong_version(plan: &PlanSummary) -> Option<String> {
    let (own, only, other) = match plan.game.as_str() {
        FIRE_RED => ("火红", "叶绿", LEAF_GREEN),
        LEAF_GREEN => ("叶绿", "火红", FIRE_RED),
        FIRE_RED_1 => ("火红", "叶绿", LEAF_GREEN_1),
        LEAF_GREEN_1 => ("叶绿", "火红", FIRE_RED_1),
        _ => return None,
    };
    ROUTES
        .iter()
        .any(|route| route.game == other && route.target.matches(plan))
        .then(|| format!("{own}没有这个目标，只有{only}能遇到，请核对存档的版本"))
}

impl Route {
    /// 找出方案对应的路线。R.5：资格检查和启动准备都经过这里，不支持的方案在第一次按键之前拒绝。
    pub fn find(plan: &PlanSummary, options: &RunOptions) -> Result<&'static Self, String> {
        let route = ROUTES
            .iter()
            .find(|route| route.game == plan.game && route.target.matches(plan))
            .ok_or_else(|| wrong_version(plan).unwrap_or_else(|| UNSUPPORTED.into()))?;
        // R.5：写了原因的路线一律不放行，离线数据再全也不能代替缺少的站位、画面或图片。
        // 改别的设置也不能让它运行，所以先于其他条件说明。
        if let Some(reason) = route.blocked {
            return Err(reason.into());
        }
        // 开启过神秘礼物的存档，继续菜单会多一行，尚未实录。
        if options.mystery_gift_enabled {
            return Err(UNSUPPORTED.into());
        }
        Ok(route)
    }

    /// 触发后可能在战斗里遇到的物种。领取类没有战斗，为空，不需要精灵图和名称标签。
    pub fn battle_species(&self) -> Vec<u16> {
        match self.kind {
            Kind::Battle | Kind::Fishing | Kind::Stationary(_) | Kind::Safari { .. } => {
                self.target.species(self.game)
            }
            // 草丛里原有的宝可梦也会遇到，认得出才能说明遇到的不是目标，它出闪时也才停得下来。
            Kind::Roaming => {
                let mut all = roaming::GRASS.species(self.game);
                all.extend(self.target.species(self.game));
                all
            }
            Kind::Egg => WILD.species(self.game),
            Kind::Gift { .. } | Kind::Starter => Vec::new(),
        }
    }

    /// 战斗时是否听声音判闪。领取类没有战斗。附录 B.6 没有写核对 Seed 的野生从哪里听起，
    /// 所以领蛋也不听，照常由画面和能力页判断。
    pub fn listens(&self) -> bool {
        match self.kind {
            Kind::Battle | Kind::Fishing | Kind::Stationary(_) | Kind::Roaming => true,
            // 触发之后与普通草丛、钓鱼一样进入战斗，同样从按下触发键听起。
            Kind::Safari { .. } => true,
            // #42：御三家也是领取，没有战斗，只靠能力页判闪。
            Kind::Gift { .. } | Kind::Starter | Kind::Egg => false,
        }
    }

    /// 只有这条路线用到的识图标签，[`labels`](super::labels) 会一并给出。
    /// R.5：缺一张就不能启动，图库里没有的也要列出。
    pub fn labels(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Roaming => roaming::LABELS,
            Kind::Egg => togepi::LABELS,
            Kind::Battle
            | Kind::Fishing
            | Kind::Stationary(_)
            | Kind::Gift { .. }
            | Kind::Starter => &[],
            Kind::Safari { .. } => safari::LABELS,
        }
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
