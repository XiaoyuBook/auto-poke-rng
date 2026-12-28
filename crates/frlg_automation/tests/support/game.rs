//! 虚拟的 Switch 2 与英文火红：按整数毫秒推进，对按键作出反应，按时间表给画面和声音。
//!
//! 流程测试与网关的设备测试共用这一份，两边得到的按键和时刻才能逐条比较。
//! 设备开销是固定值：写一次手柄默认 1 ms，取一帧并识别默认 3 ms，画面每 17 ms 一帧、6 ms 后可读。
//! 这些开销让多识一次图、少归中一次都会改变后面全部时刻。
#![allow(dead_code)]

use frlg_automation::map_reference::{
    GRID_CELLS, GRID_COLS, GRID_ROWS, LearnOutcome, LumaGrid, MenuCheck, StabilityTracker,
};

#[path = "safari.rs"]
mod safari;
pub use safari::{Outing, Safari};
#[path = "trip.rs"]
mod trip;
pub use trip::{Beast, Egg, Trip};

/// 采集间隔。
const FRAME_MS: u64 = 17;
/// 从采集到可读的延迟。
const LAG_MS: u64 = 6;

/// 某一时刻的真实画面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Black,
    Copyright,
    Stars,
    Title,
    Continue,
    Recap,
    Map,
    Tv,
    Menu(u8),
    Party,
    Sub,
    Battle {
        species: u16,
        shiny: bool,
    },
    Ready,
    /// 菜单已出现，但队首 HP 不可见。
    ReadyWithoutHp,
    /// 队首 HP 可见，但菜单不在。
    HpWithoutMenu,
    /// 出场被闪光动画推迟，先看到时差标志。
    LateReady,
    Fainted,
    /// 球用完的广播，抓捕菜单不再出现。
    OutOfBalls,
    Bag,
    Caught,
    Broke,
    Info,
    Stats,
    Home,
    HomeBuffer,
    Close,
    Closed,
    User,
    /// 刚退出能力页的队伍页，还留着个体的选项框。
    PartyBox,
    /// 选项框关闭后的队伍页，再按 B 退回主菜单。
    PartyLeaving,
    /// 背包的一页：第几页（0 为道具）和光标行。
    Pocket(u8, u8),
    UseBox,
    /// 选中 TEACHY TV 后的选项框。
    UseTv,
    UseParty,
    /// 等级提升的提示和能力变化。
    Grew,
    Learned,
    WantsToLearn,
    Evolving,
    /// 进化完成或被取消后的提示。
    EvolutionEnd,
    /// 地图上弹出对话框。
    Dialog,
    /// 抛竿后等鱼上钩。
    Casting,
    /// 有鱼上钩，提示停到按 A 收竿。
    Hooked,
    /// 没有鱼上钩的提示。
    NoBite,
    /// 引梦貘人剧情结束后所在的游戏厅，可以打开菜单。
    GameCorner,
    /// OPTION 页首行，设置已经合格。
    Options,
    /// 对方逃跑的提示。
    Fled,
    /// 喷雾用完的提示。
    RepelOut,
    /// 草丛里走到头看到的地名和换区画面。
    Route2,
    Zone,
    Forest,
    /// 在水面上，可以打开菜单。
    Surfing,
    /// 中毒或进战斗时整屏泛红。
    RedFlash,
    /// 地图淡入淡出，亮度为原来的百分之几。
    Fade(u8),
}

/// 第 `place` 处地图的亮度网格。相邻格有明暗差，不同地点互不相符。
pub fn map_luma(place: u64) -> LumaGrid {
    let mut cells = [0; GRID_CELLS];
    for (index, cell) in cells.iter_mut().enumerate() {
        let mut mixed = (index as u64 + 1 + place * 1000).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        *cell = 60 + ((mixed >> 32) % 160) as u8;
    }
    LumaGrid::from_cells(cells)
}

/// 首轮设置检查在第 0 处地图学到的参照。
pub fn learned() -> LearnOutcome {
    learned_at(0)
}

/// 首轮设置检查在第 `place` 处地图学到的参照。
pub fn learned_at(place: u64) -> LearnOutcome {
    let map = map_luma(place);
    let mut tracker = StabilityTracker::new();
    let candidate = (0..=1000)
        .step_by(100)
        .find_map(|at| tracker.push(at, map).unwrap());
    let after_close = map;
    let outcome = candidate
        .unwrap()
        .confirm_menu_roundtrip(MenuCheck::Closed { after_close });
    assert!(outcome.map_reference().is_some());
    outcome
}

/// 一次遭遇的个体和结局。每次甜甜香气取下一个，用完后重复最后一个。
#[derive(Clone, Copy, Debug)]
pub struct Encounter {
    pub species: u16,
    pub nature: u8,
    pub gender: u8,
    pub level: u8,
    pub stats: [u16; 6],
    pub ending: Ending,
    /// 每喂一颗糖后的样子。
    pub grown: &'static [Grown],
}

/// 能力页一直读不出来。没有哪只宝可梦的能力值为 0，不会与正常读数混淆。
pub const UNREADABLE: [u16; 6] = [0; 6];

/// 喂一颗糖后的等级、能力和升级途中出现的画面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grown {
    pub level: u8,
    pub stats: [u16; 6],
    pub learn: Option<Learn>,
    pub evolves: bool,
    /// 喂糖后信息页读到的性格和性别，用来模拟选错了宝可梦。
    pub other: Option<(u8, u8)>,
    /// 喂糖后信息页才看清闪光标志。
    pub shiny: bool,
}

/// 升级学招式的两种提示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Learn {
    /// 有空位，直接学会。
    Learned,
    /// 四招已满，询问是否替换。
    Wants,
}

impl Ending {
    /// 看清名称后 `since` 毫秒按下出场键的结果。出闪动画只起到吞键或推迟的作用。
    fn at_send_out(self, since: u64) -> Self {
        match self {
            Self::Animated {
                from,
                until,
                swallowed,
                ..
            } if (from..until).contains(&since) => {
                if swallowed {
                    Self::LateShiny
                } else {
                    Self::Delayed
                }
            }
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Caught,
    SpriteShiny,
    LateShiny,
    /// 同 [`Self::LateShiny`]，但时差标志只停留 3.5 秒，随后抓捕菜单照常出现。
    Delayed,
    /// 精灵图没认出的闪光：从看清名称起 `from` 到 `until` 毫秒放出闪动画，只有这期间按下的出场键才撞上它。
    Animated {
        from: u64,
        until: u64,
        /// 撞上之后是被吞掉，同 [`Self::LateShiny`]，还是被推迟，同 [`Self::Delayed`]。
        swallowed: bool,
        /// 能力页是否认得出闪光标志。
        star: bool,
    },
    SummaryShiny,
    Fainted,
    Broke,
    /// 出场后对方逃跑。
    Fled,
}

/// 一次抛竿的结果，毫秒数从按下 Y 算起。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bite {
    Hooked(u64),
    Nothing(u64),
    /// 一直没有提示，例如没有面向水面。
    Never,
}

/// 领取的对话：从地图按第一键开始，按到触发键领到个体，再按完余下的键回到地图。
#[derive(Clone, Debug)]
pub struct Talk {
    pub keys: Vec<String>,
    /// 触发键是第几个键，从 0 起。
    pub trigger: usize,
    /// 领取之前队伍末位的宝可梦。没领到时能力页显示的是它。
    pub last: Encounter,
    /// 代币不足或已经领过：对话照常走完，但没有给宝可梦。
    pub refused: bool,
}

/// 固定位置的目标：站在地图上依次按这些键就会开战。
#[derive(Clone, Copy, Debug)]
pub struct Stationary {
    /// 从第一次按键到进入战斗的全部按键，含触发键。
    pub talk: &'static [&'static str],
    /// 其中第几个是触发键。
    pub trigger: usize,
    /// 每一句话多久之后才能关掉。
    pub talk_ms: &'static [u64],
    /// 最后一键之后多久看清名称。
    pub appear_ms: u64,
    /// 让自己的宝可梦出场的按键。
    pub send_out: &'static str,
    /// 抓获后关掉几句话才来到游戏厅，0 表示直接回到地图。
    pub farewell: usize,
}

/// 引梦貘人的对话，画面都比脚本的固定等待早到 200 ms 左右。
pub const HYPNO: Stationary = Stationary {
    talk: &["A", "B", "B", "B", "B", "B", "A"],
    trigger: 6,
    talk_ms: &[800, 1300, 800, 1300, 1800, 800],
    appear_ms: 6700,
    send_out: "B",
    farewell: 12,
};

/// 设备差异与故障。
#[derive(Clone, Debug)]
pub struct Setup {
    /// 每次抛竿的结果，用完后重复最后一个。非空表示 Y 登记的是钓竿，电视在重要道具页首行。
    pub bites: Vec<Bite>,
    pub encounters: Vec<Encounter>,
    /// 从选人确认起，多久以内按 HOME 算命中 HOME_BUFFER。
    pub buffer_ms: u64,
    /// 采集卡是否来得及送出版权页。
    pub copyright: bool,
    /// 用出甜甜香气后多久看清名称。
    pub scent_ms: u64,
    /// 按 X 后多久看到菜单。
    pub menu_ms: u64,
    /// 每次读档后第一次开菜单时光标所在行。
    pub cursor: u8,
    /// 抓捕后第一次开菜单时光标所在行。游戏通常记住触发前进入的那一行。
    pub summary_cursor: u8,
    /// 按 Y 后多久亮出电视首屏。
    pub tv_ms: u64,
    /// 道具页首行的神奇糖果数量，0 表示首行不是糖。
    pub candies: usize,
    /// 每次读档后背包停在的页和行。
    pub pocket: (u8, u8),
    /// 站在哪一处地图。
    pub place: u64,
    /// 触发点所在的地图，与 `place` 不同表示路上走过去了。
    pub spot: u64,
    /// 走到触发点时的换区黑屏时长。
    pub walk_ms: u64,
    /// 走到触发点后是否弹出地名牌。
    pub plate: bool,
    /// 画面持续浮动（如冲浪），永远站不稳。
    pub afloat: bool,
    /// 浮动时每个明暗档停留的毫秒数，共四档。超过 1 秒时能短暂站稳，学得到参照，但之后不一定相符。
    pub wave_ms: u64,
    /// 退出电视后停留的画面，正常为地图。
    pub after_tv: Scene,
    /// 抓捕结束后停留的画面，正常为地图。
    pub after_catch: Scene,
    /// 站在可以领取宝可梦的人或物前面，此时没有野生遭遇。
    pub talk: Option<Talk>,
    /// 还没有图鉴，领到的是第一只宝可梦：主菜单没有 POKéDEX，POKéMON 在首行，队伍只有一只。
    pub starter: bool,
    /// 存档里已经领取过御三家，还没有图鉴。
    pub claimed: bool,
    /// 被游戏吞掉的按键序号（从 0 起，含 HOME 等全部按键）。
    pub swallowed: Vec<usize>,
    /// 面前站着的固定目标。没有则只能用甜甜香气遇敌。
    pub stationary: Option<Stationary>,
    /// 战斗文字比平常晚出现多少毫秒。
    pub late_ms: u64,
    /// 从狩猎地带入口出发，要走到触发点。
    pub safari: Option<Safari>,
    /// 触发之后要走路的目标。
    pub trip: Option<Trip>,
}

/// 抓捕与查看能力的固定按键。次序不对时画面停在黑屏，流程会超时。
const BALL: [&str; 7] = ["RIGHT", "UP", "A", "RIGHT", "RIGHT", "A", "A"];
const VIEW: [&str; 4] = ["UP", "UP", "A", "A"];
/// 队伍里只有一只，光标已在它上面。
const VIEW_FIRST: [&str; 2] = ["A", "A"];
/// 看或喂第 5 格的那只。
const VIEW_FIFTH: [&str; 5] = ["UP", "UP", "UP", "A", "A"];
const FEED_FIFTH: [&str; 4] = ["UP", "UP", "UP", "A"];
const SCENT: [&str; 3] = ["A", "DOWN", "A"];
/// 喂糖的固定按键。
const FEED: [&str; 3] = ["UP", "UP", "A"];
const GREW: [&str; 4] = ["B", "B", "B", "B"];
const KEEP_MOVES: [&str; 5] = ["B", "B", "B", "A", "B"];

pub struct Game {
    setup: Setup,
    /// 画面时间表，按时刻递增。查询取不晚于该时刻的最后一项。
    timeline: Vec<(u64, Scene)>,
    pressed: usize,
    step: usize,
    cursor: u8,
    caught: bool,
    closing: u8,
    booted: Option<u64>,
    seen: usize,
    /// 本次读档时已经结束的遭遇数。
    before: usize,
    /// 闪光已经出现而按下 HOME 的次数。重开会丢掉它，任何流程都不允许。
    pub lost: usize,
    /// 本次读档后喂过的糖数和背包位置。不存档，重开后复原。
    pub fed: usize,
    pocket: (u8, u8),
    /// 走到触发点、画面亮起的时刻。
    walked: Option<u64>,
    /// 抛过几次竿，含第 0 轮。
    casts: usize,
    /// 与固定目标或领取对象的对话进行到第几键。固定目标抓获后重新计数。
    talked: usize,
    outing: Outing,
    /// 狩猎地带里做过的动作，重开后不清空。
    log: String,
    /// 入园的次数。
    trips: usize,
    trip: trip::Progress,
}

impl Game {
    pub fn new(setup: Setup) -> Self {
        Self {
            cursor: setup.cursor,
            pocket: setup.pocket,
            setup,
            timeline: vec![(0, Scene::Map)],
            pressed: 0,
            step: 0,
            caught: false,
            closing: 0,
            booted: None,
            seen: 0,
            before: 0,
            lost: 0,
            fed: 0,
            walked: None,
            casts: 0,
            talked: 0,
            outing: Outing::default(),
            log: String::new(),
            trips: 0,
            trip: Default::default(),
        }
    }

    pub fn scene(&self, at: u64) -> Scene {
        let next = self.timeline.partition_point(|(time, _)| *time <= at);
        self.timeline[next.saturating_sub(1)].1
    }

    /// 当前战斗的名称已经看清多少毫秒。
    fn named_for(&self, now: u64) -> u64 {
        let shown = self.timeline.iter().rev();
        let named = shown
            .skip_while(|row| row.0 > now)
            .take_while(|row| matches!(row.1, Scene::Battle { .. }))
            .last();
        named.map_or(0, |row| now - row.0)
    }

    /// 直接按时间表排画面，替换该时刻之后的安排。
    pub fn show(&mut self, at: u64, scene: Scene) {
        self.timeline.retain(|(time, _)| *time < at);
        self.timeline.push((at, scene));
    }

    fn turn(&mut self, now: u64, scenes: &[(u64, Scene)]) {
        self.timeline.retain(|(time, _)| *time <= now);
        for &(after, scene) in scenes {
            self.timeline.push((now + after, scene));
        }
        self.step = 0;
    }

    // 站在领取处但本次读档后还没有领到。
    fn empty_handed(&self) -> Option<Encounter> {
        let talk = self.setup.talk.as_ref()?;
        (talk.refused || self.talked <= talk.trigger).then_some(talk.last)
    }

    /// 当前或刚结束的遭遇，等级和能力是喂糖后的。
    pub fn mon(&self) -> Encounter {
        if let Some(last) = self.empty_handed() {
            return last;
        }
        let mon = self.current();
        match self.grown() {
            Some(grown) => {
                let (nature, gender) = grown.other.unwrap_or((mon.nature, mon.gender));
                Encounter {
                    level: grown.level,
                    stats: grown.stats,
                    nature,
                    gender,
                    ending: if grown.shiny {
                        Ending::SummaryShiny
                    } else {
                        mon.ending
                    },
                    ..mon
                }
            }
            None => mon,
        }
    }

    // 喂糖之前的个体。
    fn current(&self) -> Encounter {
        let last = self.setup.encounters.len() - 1;
        self.hatchling()
            .unwrap_or(self.setup.encounters[self.seen.saturating_sub(1).min(last)])
    }

    // 最近一颗糖的结果。
    fn grown(&self) -> Option<Grown> {
        let mon = self.current();
        Some(mon.grown[self.fed.checked_sub(1)?])
    }

    fn candy_first(&self) -> bool {
        self.fed < self.setup.candies
    }

    // 升级提示看完后：先学招式，再进化，最后回到背包。
    fn after_growth(&mut self, now: u64, learned: bool) {
        let grown = self.grown().unwrap();
        match grown.learn {
            Some(Learn::Learned) if !learned => self.turn(now, &[(300, Scene::Learned)]),
            Some(Learn::Wants) if !learned => self.turn(now, &[(300, Scene::WantsToLearn)]),
            _ if grown.evolves => self.turn(now, &[(100, Scene::Black), (1200, Scene::Evolving)]),
            _ => self.open_pocket(now, 1000),
        }
    }

    fn open_pocket(&mut self, now: u64, after: u64) {
        let (page, row) = self.pocket;
        self.turn(
            now,
            &[(100, Scene::Black), (after, Scene::Pocket(page, row))],
        );
    }

    // 走进新区域 300 ms 后弹出地名牌，2400 ms 后收起。
    fn plate(&self, at: u64) -> bool {
        self.setup.plate
            && self
                .walked
                .is_some_and(|since| (since + 300..since + 2700).contains(&at))
    }

    /// 该画面的亮度网格，`at` 为采集毫秒。菜单、对话框和泛红都叠在当前地图上。
    pub fn luma(&self, shown: Scene, at: u64) -> LumaGrid {
        let place = if let Some(place) = self.safari_place() {
            place
        } else if self.walked.is_some() {
            self.setup.spot
        } else {
            self.setup.place
        };
        let mut cells = *map_luma(place).cells();
        if self.setup.afloat {
            let wave = (at / self.setup.wave_ms % 4) as u8 * 12;
            cells.iter_mut().for_each(|cell| *cell += wave);
        }
        let mut fill = |cols: std::ops::Range<usize>, rows: std::ops::Range<usize>| {
            for row in rows {
                for col in cols.clone() {
                    cells[row * GRID_COLS + col] = 248;
                }
            }
        };
        match shown {
            Scene::Map if self.plate(at) => fill(0..8, 0..2),
            Scene::Map => {}
            Scene::Menu(_) => fill(10..GRID_COLS, 0..8),
            Scene::Dialog => fill(0..GRID_COLS, 7..GRID_ROWS),
            Scene::RedFlash => cells.iter_mut().for_each(|cell| *cell = *cell / 4 + 76),
            Scene::Fade(percent) => cells
                .iter_mut()
                .for_each(|cell| *cell = (u16::from(*cell) * u16::from(percent) / 100) as u8),
            Scene::Black => cells.fill(0),
            // 其余都是与地图无关的整页画面，用不同的编号代表。
            Scene::Battle { .. } => cells = *map_luma(900).cells(),
            Scene::Tv => cells = *map_luma(901).cells(),
            Scene::Caught => cells = *map_luma(902).cells(),
            _ => cells = *map_luma(903).cells(),
        }
        LumaGrid::from_cells(cells)
    }

    /// 识图标签在该画面上的分数。普通 HOME 上正常退出标志仍有中等相关度。
    pub fn score(&self, shown: Scene, label: &str) -> i32 {
        let hit = match label {
            "HOME_BUFFER正确退出_NS2" => shown == Scene::HomeBuffer,
            "抓捕就绪" => matches!(shown, Scene::Ready | Scene::ReadyWithoutHp),
            "我方HP" => matches!(shown, Scene::Ready | Scene::HpWithoutMenu),
            // 标签是 appeared!，遇到野生的那句话还在时就能看到。
            "时差检测" => {
                shown == Scene::LateReady
                    || self.setup.safari.is_some() && matches!(shown, Scene::Battle { .. })
            }
            "某一方死了" => shown == Scene::Fainted,
            "抓获成功" => shown == Scene::Caught,
            "晃2下" => shown == Scene::Broke,
            "神奇糖果" => shown == Scene::Pocket(0, 0) && self.candy_first(),
            "学习招式" => shown == Scene::Learned,
            "想要学习招式" => shown == Scene::WantsToLearn,
            "正在进化" => shown == Scene::Evolving,
            "钓鱼咬钩" => shown == Scene::Hooked,
            "钓鱼没咬钩" => shown == Scene::NoBite,
            "引梦游戏厅" => shown == Scene::GameCorner,
            "野生出现" => matches!(shown, Scene::Battle { .. }),
            "野生逃跑" => shown == Scene::Fled,
            "喷雾用完" => shown == Scene::RepelOut,
            "2号道路" => shown == Scene::Route2,
            "换区" => shown == Scene::Zone,
            "森林" => shown == Scene::Forest,
            "冲浪" => shown == Scene::Surfing,
            "出闪" => {
                let star = matches!(
                    self.mon().ending,
                    Ending::SummaryShiny | Ending::Animated { star: true, .. }
                );
                shown == Scene::Info && star
            }
            _ => false,
        };
        if hit { 100 } else { 40 }
    }

    fn meet(&mut self, now: u64, named_ms: u64) {
        self.seen += 1;
        let mon = self.mon();
        let battle = Scene::Battle {
            species: mon.species,
            shiny: mon.ending == Ending::SpriteShiny,
        };
        let named_ms = named_ms + self.setup.late_ms;
        self.turn(now, &[(200, Scene::Black), (named_ms, battle)]);
    }

    // 固定按键链走对一步才前进，走完返回 true。
    fn follow(&mut self, now: u64, key: &str, chain: &[&str]) -> bool {
        if chain[self.step] != key {
            self.turn(now, &[(0, Scene::Black)]);
            return false;
        }
        self.step += 1;
        self.step == chain.len()
    }

    /// 主菜单是领取御三家之后、领到图鉴之前的六行。
    pub fn has_starter(&self) -> bool {
        self.menu_rows() == 6
    }

    fn menu_rows(&self) -> u8 {
        match (self.setup.starter, self.caught || self.setup.claimed) {
            (false, _) => 7,
            (true, true) => 6,
            // 没有图鉴也没有宝可梦。
            (true, false) => 5,
        }
    }

    // 队伍页接下来是看能力还是用甜甜香气。领取路线不用甜甜香气。
    fn views_summary(&self) -> bool {
        self.caught || self.setup.talk.is_some()
    }

    // 领取对话的一键。只有地图上的第一键能开始对话，按错就离开，之后的画面都对不上。
    // 返回 false 表示这一键与对话无关。
    fn talk(&mut self, now: u64, key: &str) -> bool {
        let Some(talk) = &self.setup.talk else {
            return false;
        };
        let (total, trigger) = (talk.keys.len(), talk.trigger);
        let right = talk.keys.get(self.talked).is_some_and(|next| next == key);
        match self.scene(now) {
            Scene::Map if self.talked == 0 && right => {}
            Scene::Dialog => {}
            _ => return false,
        }
        if !right {
            self.turn(now, &[(0, Scene::Black)]);
            return true;
        }
        self.talked += 1;
        if self.talked == trigger + 1 {
            self.seen += 1;
        }
        // 每句话要放一会儿，期间按键无效，等待比对照数据短就会漏键。
        // 御三家领到之后每一段都比别的目标长，对应对照数据的 5000、3000、4000。
        let starter = self.setup.starter;
        let (after, next) = if self.talked == total {
            self.caught = true;
            (if starter { 3900 } else { 400 }, Scene::Map)
        } else if self.talked == trigger + 1 {
            (if starter { 4900 } else { 2900 }, Scene::Dialog)
        } else if starter && self.talked > trigger {
            (2900, Scene::Dialog)
        } else {
            (400, Scene::Dialog)
        };
        self.turn(now, &[(0, Scene::Dialog), (after, next)]);
        true
    }

    // 与固定目标有关的按键，不属于这里的返回 false。次序不对时停在黑屏，流程会超时。
    fn stationary_key(&mut self, now: u64, key: &str) -> bool {
        let Some(target) = self.setup.stationary else {
            return false;
        };
        match (self.scene(now), key) {
            (Scene::Battle { .. }, key) if key != target.send_out => {
                self.turn(now, &[(0, Scene::Black)]);
            }
            (Scene::Battle { .. }, _) => return false,
            (Scene::Dialog, _) if self.caught => {
                self.talked += 1;
                if self.talked == target.farewell {
                    self.turn(now, &[(100, Scene::Black), (1100, Scene::GameCorner)]);
                }
            }
            (Scene::GameCorner, "X") => {
                self.turn(now, &[(self.setup.menu_ms, Scene::Menu(self.cursor))]);
            }
            (Scene::Map, "A" | "UP") if self.caught => {}
            (Scene::Map, key) if self.talked == 0 && key != target.talk[0] => return false,
            (Scene::Map | Scene::Dialog, key) => {
                if target.talk.get(self.talked) != Some(&key) {
                    self.turn(now, &[(0, Scene::Black)]);
                    return true;
                }
                if self.talked == target.trigger {
                    self.seen += 1;
                }
                self.talked += 1;
                if self.talked < target.talk.len() {
                    let ready = target.talk_ms[self.talked - 1];
                    self.turn(now, &[(100, Scene::Black), (ready, Scene::Dialog)]);
                } else {
                    let mon = self.mon();
                    let battle = Scene::Battle {
                        species: mon.species,
                        shiny: mon.ending == Ending::SpriteShiny,
                    };
                    self.turn(now, &[(200, Scene::Black), (target.appear_ms, battle)]);
                }
            }
            _ => return false,
        }
        true
    }

    /// 在 now 写完一次按下。转场途中的按键无效，HOME 除外。
    pub fn key(&mut self, now: u64, key: &str) {
        use Scene::*;
        let index = self.pressed;
        self.pressed += 1;
        if self.setup.swallowed.contains(&index) || key == "CAPTURE" {
            return;
        }
        if key == "HOME" {
            let shiny = !matches!(
                self.mon().ending,
                Ending::Caught | Ending::Fainted | Ending::Broke | Ending::Fled
            );
            self.lost += usize::from(shiny && self.seen > self.before);
            let hit = self
                .booted
                .take()
                .is_some_and(|at| now - at <= self.setup.buffer_ms);
            self.turn(now, &[(400, if hit { HomeBuffer } else { Home })]);
            return;
        }
        if self.timeline.last().unwrap().0 > now {
            return;
        }
        if self.trip_key(now, key) || self.safari_key(now, key) {
            return;
        }
        if self.talk(now, key) || self.stationary_key(now, key) {
            return;
        }
        match (self.scene(now), key) {
            (Home, "X") => self.turn(now, &[(150, Close)]),
            (Close, "A") => self.turn(now, &[(80, Black), (1400, Closed)]),
            (Closed, "A") => self.turn(now, &[(800, User)]),
            (User, "A") => {
                self.booted = Some(now);
                // 没有按 HOME 时片头自然放完，停在标题。首轮检查从这里读档。
                self.turn(now, &[(100, Black), (9000, Stars), (30_000, Title)]);
            }
            (HomeBuffer, "A") => {
                self.before = self.seen;
                self.cursor = self.setup.cursor;
                self.caught = false;
                self.fed = 0;
                self.pocket = self.setup.pocket;
                self.walked = None;
                self.talked = 0;
                self.outing = Outing::default();
                self.trip = Default::default();
                self.closing = 0;
                let text = if self.setup.copyright {
                    Copyright
                } else {
                    Black
                };
                self.turn(
                    now,
                    &[
                        (150, Black),
                        (1250, text),
                        (3400, Black),
                        (5000, Stars),
                        (9000, Title),
                    ],
                );
            }
            (Title, "A" | "X") => self.turn(now, &[(1200, Black), (2600, Continue)]),
            (Continue, "A") => self.turn(now, &[(100, Black), (700, Recap)]),
            (Recap, "B") => self.turn(now, &[(100, Black), (900, Map)]),
            // 地名牌弹出到收起期间，X 会被吞掉。
            (Map, "X") if self.plate(now) => {}
            (Map, "X") => self.turn(now, &[(self.setup.menu_ms, Menu(self.cursor))]),
            (Map, "RIGHT") => {
                let arrive = self.setup.walk_ms;
                self.walked = Some(now + arrive);
                self.turn(now, &[(0, Black), (arrive, Map)]);
            }
            (Map, "Y") if !self.setup.bites.is_empty() => {
                let last = self.setup.bites.len() - 1;
                let (after, shown) = match self.setup.bites[self.casts.min(last)] {
                    Bite::Hooked(after) => (after, Hooked),
                    Bite::Nothing(after) => (after, NoBite),
                    Bite::Never => (100, Casting),
                };
                self.casts += 1;
                // 提示出现之前按键无效，只记到抛竿画面。
                self.turn(now, &[(100, Casting), (after, shown)]);
            }
            (Hooked, "A") => self.meet(now, 4300),
            (NoBite, "A" | "B") => self.turn(now, &[(300, Map)]),
            (Map, "Y") => self.turn(now, &[(100, Black), (self.setup.tv_ms, Tv)]),
            (Pocket(1, 0), "A") if self.bag_tv() => {
                self.turn(now, &[(100, UseTv)]);
            }
            (UseTv, "A") => self.turn(now, &[(100, Black), (self.setup.tv_ms, Tv)]),
            (Tv, "B") if self.bag_tv() => {
                self.turn(now, &[(100, Black), (850, Pocket(1, 0))]);
            }
            (Tv, "B") => self.turn(now, &[(100, Black), (850, self.setup.after_tv)]),
            (Menu(_), "B") => self.turn(now, &[(90, Map)]),
            (Menu(row), "DOWN" | "UP") => {
                let rows = self.menu_rows();
                self.cursor = if key == "UP" {
                    (row + rows - 1) % rows
                } else {
                    (row + 1) % rows
                };
                self.turn(now, &[(40, Menu(self.cursor))]);
            }
            (Menu(row), "A") if row + 2 == self.menu_rows() => {
                self.turn(now, &[(100, Black), (700, Options)]);
            }
            (Options, "B") => self.turn(now, &[(100, Black), (700, Menu(self.cursor))]),
            // 首行是 POKéMON，但领到之前没有这一行。
            (Menu(0), "A") if self.setup.starter && self.caught => {
                self.turn(now, &[(100, Black), (900, Party)]);
            }
            (Menu(_), "A") if self.setup.starter => self.turn(now, &[(0, Black)]),
            (Menu(row), "A") if row == self.party_row() => {
                self.turn(now, &[(100, Black), (900, Party)])
            }
            (Menu(row), "A") if row == self.party_row() + 1 => self.open_pocket(now, 900),
            // 在其他行确认会进错页面，之后的步骤都对不上。
            (Menu(_), "A") => self.turn(now, &[(0, Black)]),
            (PartyLeaving, "B") => {
                self.turn(now, &[(100, Black), (900, Menu(self.cursor))]);
            }
            (Party, _) => {
                let chain: &[&str] = match (self.views_summary(), self.hatchling()) {
                    _ if self.setup.starter => &VIEW_FIRST,
                    (true, Some(_)) => &VIEW_FIFTH,
                    (true, None) => &VIEW,
                    (false, _) => &SCENT,
                };
                if self.follow(now, key, chain) {
                    if self.views_summary() {
                        self.turn(now, &[(100, Black), (1300, Info)]);
                    } else {
                        self.meet(now, self.setup.scent_ms);
                    }
                }
            }
            (Battle { .. }, _) if self.setup.stationary.is_some() || key == "A" => {
                let ending = self.mon().ending.at_send_out(self.named_for(now));
                let next = match ending {
                    Ending::LateShiny | Ending::Delayed => LateReady,
                    Ending::Fainted => Fainted,
                    _ => Ready,
                };
                // 定点的出场等待最短 3000 ms，画面要更早就绪才看得出流程有没有等满。
                let ready = if self.setup.stationary.is_some() || self.setup.trip.is_some() {
                    2800
                } else {
                    3600
                };
                self.turn(now, &[(100, Black), (ready, next)]);
                if ending == Ending::Delayed {
                    self.timeline.push((now + ready + 3500, Ready));
                }
            }
            (Ready, _) => {
                if self.follow(now, key, &BALL) {
                    let broke = self.mon().ending == Ending::Broke;
                    self.turn(
                        now,
                        &[(100, Bag), (5200, if broke { Broke } else { Caught })],
                    );
                }
            }
            (Caught, "B") => {
                self.closing += 1;
                if self.closing == self.closes() {
                    self.caught = true;
                    self.talked = 0;
                    self.cursor = self.setup.summary_cursor;
                    let gone = self.text_linger();
                    self.turn(now, &[(gone, Black), (1700, self.setup.after_catch)]);
                }
            }
            (Stats, "LEFT") => self.turn(now, &[(250, Info)]),
            (Info, "RIGHT") => self.turn(now, &[(250, Stats)]),
            (Stats, "B") => self.turn(now, &[(100, Black), (1100, PartyBox)]),
            (PartyBox, "B") => self.turn(now, &[(100, PartyLeaving)]),
            (Pocket(page, row), "LEFT" | "RIGHT" | "UP" | "DOWN") => {
                self.pocket = match key {
                    "LEFT" => (page.saturating_sub(1), 0),
                    "RIGHT" => ((page + 1).min(2), 0),
                    "UP" => (page, row.saturating_sub(1)),
                    _ => (page, row + 1),
                };
                let (page, row) = self.pocket;
                self.turn(now, &[(200, Pocket(page, row))]);
            }
            (Pocket(0, 0), "A") if self.candy_first() => self.turn(now, &[(100, UseBox)]),
            (Pocket(..), "A") => panic!("对着别的道具按了 A"),
            (Pocket(..), "B") => self.turn(now, &[(100, Black), (900, Menu(self.cursor))]),
            (UseBox, "A") => self.turn(now, &[(100, Black), (1000, UseParty)]),
            (UseParty, _) => {
                let chain: &[&str] = if self.hatchling().is_some() {
                    &FEED_FIFTH
                } else {
                    &FEED
                };
                if self.follow(now, key, chain) {
                    self.fed += 1;
                    self.turn(now, &[(400, Grew)]);
                }
            }
            (Grew, _) => {
                if self.follow(now, key, &GREW) {
                    self.after_growth(now, false);
                }
            }
            (Learned, "B") => self.after_growth(now, true),
            (WantsToLearn, _) => {
                if self.follow(now, key, &KEEP_MOVES) {
                    self.after_growth(now, true);
                }
            }
            (Evolving, "B") => self.turn(now, &[(100, Black), (2000, EvolutionEnd)]),
            (EvolutionEnd, "B") => self.open_pocket(now, 1200),
            _ => {}
        }
    }
}

/// 虚拟时钟、采集节奏与逐条记录。时刻均为整数毫秒。
pub struct World {
    pub now: u64,
    pub game: Game,
    /// 发生的时刻和内容：按键、归中、日志、截图与每轮结果。
    pub trace: Vec<(u64, String)>,
    /// 到达该时刻即视为玩家按下停止。
    pub stop_at: Option<u64>,
    /// 写出一次手柄报告的耗时。
    pub write_ms: u64,
    /// 取出并识别一帧的耗时。
    pub read_ms: u64,
    /// 声音时间表：起、止毫秒和内容，未列出的时段是正常的安静背景。
    pub sounds: Vec<(u64, u64, Sound)>,
}

/// 声音时间表的一段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// 出闪音效。
    Shiny,
    /// 采集中断，这段时间没有可用数据。
    Lost,
    /// 录音没有断，但都是静音。盖住整段监听时听完是没听清。
    Silent,
}

impl World {
    /// 流程从静止地图开始，first 为起始时刻。
    pub fn new(setup: Setup, first: u64) -> Self {
        Self {
            now: first,
            game: Game::new(setup),
            trace: Vec::new(),
            stop_at: None,
            write_ms: 1,
            read_ms: 3,
            sounds: Vec::new(),
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop_at.is_some_and(|at| self.now >= at)
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.trace.push((self.now, text.into()));
    }

    /// 等到 to。途中遇到停止就停在那一刻。
    pub fn advance(&mut self, to: u64) {
        let to = match self.stop_at {
            Some(at) if self.now < at => to.min(at),
            Some(_) => return,
            None => to,
        };
        self.now = self.now.max(to);
    }

    /// 占用时间的设备动作，不会被停止打断。
    pub fn spend(&mut self, ms: u64) {
        self.now += ms;
    }

    pub fn down(&mut self, key: &str) {
        self.note(format!("按下 {key}"));
        self.spend(self.write_ms);
        self.game.key(self.now, key);
    }

    /// 只松开一个键。
    pub fn up(&mut self, key: &str) {
        self.note(format!("松开 {key}"));
        self.spend(self.write_ms);
        self.game.release(self.now, key);
        self.game.safari_release(self.now, key);
    }

    /// 左摇杆的竖直坐标，128 为回中。
    pub fn tilt(&mut self, y: u8) {
        self.note(format!("摇杆 {y}"));
        self.spend(self.write_ms);
        self.game.tilt(self.now, y);
        self.game.safari_tilt(self.now, y);
    }

    pub fn neutral(&mut self) {
        self.note("归中");
        self.spend(self.write_ms);
        for key in ["UP", "DOWN", "LEFT", "RIGHT"] {
            self.game.release(self.now, key);
        }
        self.game.tilt(self.now, 128);
        for key in ["UP", "DOWN", "LEFT", "RIGHT", "B"] {
            self.game.safari_release(self.now, key);
        }
        self.game.safari_tilt(self.now, 128);
    }

    /// 此刻可读的最新帧：序号和采集毫秒。
    pub fn latest(&self) -> (u64, u64) {
        let seq = self.now.saturating_sub(LAG_MS) / FRAME_MS;
        (seq, seq * FRAME_MS)
    }

    /// 下一帧可读的时刻。
    pub fn next_frame(&self) -> u64 {
        (self.latest().0 + 1) * FRAME_MS + LAG_MS
    }
}

/// 一条对照场景。方案由使用方按这些字段构造。
pub struct Case {
    pub name: &'static str,
    pub seed: &'static str,
    pub seed_mode: u8,
    pub advances: u64,
    /// 单轮、复测一次或连续校准。
    pub mode: &'static str,
    pub tsv: u16,
    pub record: bool,
    pub debug: bool,
    pub setup: Setup,
}

/// 搬迁前后共用的对照场景：是否看电视、三种重开策略、三处判闪、各种停机与设备差异。
pub fn cases() -> Vec<Case> {
    // 实机读到的派拉斯特、三合一磁怪与顽皮雷弹，见 grass 的回归。
    let mon = |species, nature, gender, level, stats| Encounter {
        species,
        nature,
        gender,
        level,
        stats,
        ending: Ending::Caught,
        grown: &[],
    };
    let first = mon(47, 7, 1, 49, [121, 105, 100, 74, 95, 36]);
    let second = mon(47, 15, 0, 49, [128, 97, 90, 70, 84, 43]);
    let magneton = mon(82, 8, 2, 49, [116, 63, 110, 113, 82, 82]);
    // 速度多读 1 点：个体值合法，但全部窗口都没有候选。
    let nowhere = mon(82, 8, 2, 49, [116, 63, 110, 113, 82, 83]);
    let electrode = mon(101, 21, 2, 58, [147, 79, 92, 103, 110, 180]);
    let end = |ending| Encounter { ending, ..first };
    let case = |name, encounters: &[Encounter]| Case {
        name,
        seed: "B744",
        seed_mode: 8,
        advances: 11985,
        mode: "单轮",
        tsv: 38448,
        record: false,
        debug: false,
        setup: Setup {
            bites: Vec::new(),
            encounters: encounters.to_vec(),
            buffer_ms: 1210,
            copyright: true,
            scent_ms: 7400,
            menu_ms: 90,
            cursor: 0,
            summary_cursor: 1,
            tv_ms: 1150,
            candies: 0,
            pocket: (1, 1),
            place: 0,
            spot: 0,
            walk_ms: 400,
            plate: false,
            afloat: false,
            wave_ms: 100,
            after_tv: Scene::Map,
            after_catch: Scene::Map,
            talk: None,
            starter: false,
            claimed: false,
            swallowed: Vec::new(),
            stationary: None,
            late_ms: 0,
            safari: None,
            trip: None,
        },
    };
    let tv = |mut case: Case| {
        (case.seed, case.seed_mode, case.advances) = ("7422", 0, 25296);
        case
    };
    let with = |mut case: Case, edit: fn(&mut Case)| {
        edit(&mut case);
        case
    };
    vec![
        with(case("single", &[first]), |c| c.debug = true),
        with(tv(case("single_tv", &[magneton])), |c| c.debug = true),
        with(case("verify", &[first, second]), |c| c.mode = "复测一次"),
        with(
            case(
                "continuous",
                &[first, nowhere, second, end(Ending::SpriteShiny)],
            ),
            |c| c.mode = "连续校准",
        ),
        with(
            tv(case(
                "continuous_tv",
                &[
                    magneton,
                    electrode,
                    Encounter {
                        ending: Ending::LateShiny,
                        ..magneton
                    },
                ],
            )),
            |c| c.mode = "连续校准",
        ),
        with(case("three_misses", &[nowhere]), |c| c.mode = "连续校准"),
        with(case("shiny_sprite", &[end(Ending::SpriteShiny)]), |c| {
            c.record = true
        }),
        case("shiny_late", &[end(Ending::LateShiny)]),
        with(case("shiny_summary", &[end(Ending::SummaryShiny)]), |c| {
            c.record = true
        }),
        case("fainted", &[end(Ending::Fainted)]),
        case("broke_free", &[end(Ending::Broke)]),
        case("no_match", &[nowhere]),
        // L 肩键的固定时刻比 R 晚 1 秒。版权页采不到时才会用到它。
        with(case("single_l", &[first]), |c| {
            (c.seed, c.seed_mode, c.debug) = ("D2F1", 5, true);
        }),
        with(case("late_l", &[first]), |c| {
            (c.seed, c.seed_mode) = ("D2F1", 5);
            c.setup.copyright = false;
        }),
        // 帧数的奇偶需要开关一次菜单，同时又要看电视。
        with(tv(case("tv_menu", &[magneton])), |c| c.advances = 25297),
        // 菜单出现得比固定等待还晚，后续按键顺延。
        with(case("slow_menu", &[first]), |c| c.setup.menu_ms = 620),
        // 窗口较窄的主机要逐次提前 HOME，且版权页来不及采到时按固定时刻按肩键。
        with(case("late_buffer", &[first]), |c| {
            c.setup.buffer_ms = 1060;
            c.setup.copyright = false;
        }),
        with(case("no_buffer", &[first]), |c| c.setup.buffer_ms = 0),
        // 前 11 个键是两次进档与 HOME，其后为 A、R、X、A、B，再开菜单 X、DOWN。
        with(case("menu_swallowed", &[first]), |c| {
            c.setup.swallowed = vec![16]
        }),
        with(case("down_swallowed", &[first]), |c| {
            c.setup.swallowed = vec![17]
        }),
        // 不按肩键的模式少一个键，Y 之后是退出电视的 B。
        with(tv(case("tv_swallowed", &[magneton])), |c| {
            c.setup.swallowed = vec![15]
        }),
        with(tv(case("tv_exit_swallowed", &[magneton])), |c| {
            c.setup.swallowed = vec![16]
        }),
    ]
}

/// 需要喂一颗糖的场景：两只大嘴蝠在 46 级能力相同，47 级的防御差 1 点。
/// 不在 [`cases`] 里，因为搬迁前的流程没有这一步，没有对照数据。
pub fn candy_case() -> Case {
    let mut case = cases().remove(0);
    case.name = "candy";
    case.setup.candies = 1;
    case.setup.encounters = vec![Encounter {
        species: 42,
        nature: 1,
        gender: 0,
        level: 46,
        stats: [132, 100, 69, 71, 81, 94],
        ending: Ending::Caught,
        grown: &[Grown {
            level: 47,
            stats: [135, 102, 71, 72, 83, 96],
            learn: None,
            evolves: false,
            other: None,
            shiny: false,
        }],
    }];
    case
}

/// 引梦貘人：触发前要对话，抓获后被剧情带到游戏厅。个体在目标后 3 行、12 帧处。
pub fn hypno_case() -> Case {
    let mut case = cases().remove(0);
    case.name = "hypno";
    case.setup.stationary = Some(HYPNO);
    case.setup.summary_cursor = 0;
    case.setup.after_catch = Scene::Dialog;
    case.setup.encounters = vec![Encounter {
        species: 97,
        nature: 18,
        gender: 1,
        level: 30,
        stats: [92, 49, 50, 54, 77, 53],
        ending: Ending::Caught,
        grown: &[],
    }];
    case
}

/// 波克比：核对用的野生不用喂糖就能对上目标 Seed，骑车 203 个来回后孵化。
pub fn egg_case() -> Case {
    let mon = |species, nature, gender, level, stats| Encounter {
        species,
        nature,
        gender,
        level,
        stats,
        ending: Ending::Caught,
        grown: &[],
    };
    let mut case = cases().remove(0);
    case.name = "egg";
    case.debug = false;
    case.setup.encounters = vec![mon(187, 3, 1, 10, [30, 13, 15, 11, 17, 17])];
    case.setup.trip = Some(Trip::Egg(Egg {
        surf: 1,
        hatch: mon(175, 10, 0, 5, [19, 6, 12, 10, 12, 8]),
        laps: 406,
    }));
    case
}

/// 小火龙连续校准：三轮的落点都在目标后 2 行、10 帧附近，单看哪一轮都分不清，合起来才定得出来。
/// 第四轮看到出闪标志而停机。
pub fn starter_case() -> Case {
    let mon = |nature, stats, ending| Encounter {
        species: 4,
        nature,
        gender: 0,
        level: 5,
        stats,
        ending,
        grown: &[],
    };
    let mut case = cases().remove(0);
    case.name = "starter";
    (case.mode, case.debug) = ("连续校准", false);
    case.setup.starter = true;
    case.setup.summary_cursor = 0;
    let first = mon(6, [19, 10, 9, 11, 11, 12], Ending::Caught);
    case.setup.encounters = vec![
        first,
        mon(16, [19, 10, 8, 13, 10, 11], Ending::Caught),
        mon(9, [20, 11, 9, 11, 9, 12], Ending::Caught),
        mon(9, [20, 11, 9, 11, 9, 12], Ending::SummaryShiny),
    ];
    case.setup.talk = Some(Talk {
        keys: ["A", "A", "A", "A", "B", "A"].map(str::to_owned).into(),
        trigger: 3,
        last: Encounter { level: 6, ..first },
        refused: false,
    });
    case
}
