//! FRLG-01：普通草丛路线的首轮设置检查。所有动作由同一次运行的设备执行。
//!
//! 检查本来就要在读档后站定、按 X 开菜单、最后按 B 回到地图，因此顺带学下这个存档的
//! [地图参照](crate::map_reference)，不为此多按一个键。
use crate::{
    console::Console,
    map_reference::{LearnOutcome, LumaGrid, MenuCheck, StabilityTracker, StableCandidate},
};

pub mod vision;

/// 地名牌区域保持不变多久才算没有地名牌。地名牌从弹出到收起约 2.4 秒，其间按 X 可能被吞。
const PLATE_MS: u64 = 2500;
/// 等地图的步骤在截止前留出的毫秒数。到这一刻仍认不出地图就不再比对，改为按 X 试开菜单。
pub(crate) const LEARN_MARGIN_MS: u64 = 1000;

/// 关闭确认和选择用户在 Switch 2 上的等待期限，毫秒。没有样本的主机固定等满同一期限，
/// 这两页在那里实际多久出现没有实机记录。
const CLOSE_MS: u64 = 4000;
const USER_MS: u64 = 15_000;

/// #104：叶绿从选定用户到按 A 离开标题的固定等待，毫秒。没有标题样本，只能等片头自然放完。
///
/// 这是推算值，没有实机记录。依据是启动表：恢复游戏后 29.7 秒到 70.3 秒之间，正式轮都会在标题上按封面键，两种主机相差 0.75 秒。
/// 取这段时间的中间，前后各有约 20 秒余量。
const TITLE_MS: u64 = 50_000;

/// 首轮检查和重开时能认哪些画面，由路线决定，见 [`Route::look`](crate::flow::Route::look)。
/// 缺省是英文火红、Switch 2、已有图鉴的存档，样本齐全。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub console: Console,
    /// 叶绿。HOME 游戏名和标题画面的样本都取自火红，不能用来认叶绿：不核对版本，以存档所选为准。
    pub leaf_green: bool,
    /// 存档还没有图鉴，也没有宝可梦：主菜单没有这两行，BAG 在首行，OPTION 在第 4 行。
    pub no_pokedex: bool,
    /// 狩猎地带。园内主菜单首行是 RETIRE，没有 SAVE，BAG 下移到第 4 行，OPTION 仍在第 6 行。
    /// 首轮检查在园外，用的是平时的菜单，所以两种都认。
    pub safari: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            console: Console::Switch2,
            leaf_green: false,
            no_pokedex: false,
            safari: false,
        }
    }
}

impl Look {
    /// 认不认得标题画面。认不得时也就不能核对游戏版本。
    pub fn knows_title(self) -> bool {
        !self.leaf_green
    }

    /// 认不认得关闭确认和选择用户。
    pub fn knows_dialogs(self) -> bool {
        vision::missing_samples(self.console).next().is_none()
    }

    // 主菜单里 OPTION 所在的行。
    fn option_row(self) -> u8 {
        5 - self.hidden_rows()
    }

    // 还没有出现的菜单行数，用来把实际行换成平时的名称。
    fn hidden_rows(self) -> u8 {
        if self.no_pokedex { 2 } else { 0 }
    }
}

/// 已确认的画面。菜单行从零起，设置值是各行标签组中唯一达标项的下标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Unknown,
    /// H28：仅在回 HOME 时使用，游戏画幅可以授权 HOME，不能授权游戏内操作。
    InGame,
    DimHome,
    Playing,
    Close,
    Closed,
    User,
    Intro,
    DimTitle,
    Title,
    Continue,
    Recap,
    TeachyTv,
    DimTeachyTv,
    /// 与本次学到的地图参照相符。
    Map,
    /// 学不到参照时读档后的游戏画面。只授权按 X 试开菜单和按 HOME，由菜单出现作为确认。
    Field,
    Menu(u8),
    /// 没有图鉴、但已有 POKéMON 一行的主菜单，说明已经领取过御三家。只有首轮检查区分，
    /// 领取之后的流程按普通菜单处理，见 [`in_flow`](Self::in_flow)。
    Claimed(u8),
    Items,
    Keys,
    Options(u8, [u8; 4]),
    /// 按键后等满期限的系统页，没有样本可认。发键前只复核画面不是游戏。
    UnseenPage,
    /// 等满期限的标题，没有样本可认。发键前只复核画面是游戏画幅。
    UnseenTitle,
}

impl Screen {
    /// 流程里看到的画面。领取御三家前后的菜单都会出现，只看光标在第几行。
    pub fn in_flow(self) -> Self {
        match self {
            Self::Claimed(row) => Self::Menu(row),
            screen => screen,
        }
    }

    // 日志中的菜单名称按游戏显示，玩家名一行只记录位置。
    fn name(self) -> String {
        match self {
            Self::Menu(0) => "POKéDEX".into(),
            Self::Menu(1) => "POKéMON".into(),
            Self::Menu(2) => "BAG".into(),
            Self::Menu(3) => "玩家名".into(),
            Self::Menu(4) => "SAVE".into(),
            Self::Menu(5) => "OPTION".into(),
            Self::Menu(6) => "EXIT".into(),
            Self::Menu(row) => format!("未知菜单行 {row}"),
            Self::Claimed(row) => format!("领取御三家之后的主菜单第 {} 行", row + 1),
            Self::Options(row, values) => format!("OPTION 第 {} 行，四项 {values:?}", row + 1),
            Self::InGame => "游戏画面".into(),
            Self::DimHome => "待机 HOME".into(),
            Self::Playing => "HOME 正在游玩".into(),
            Self::Close => "关闭确认（选中关闭）".into(),
            Self::Closed => "HOME 游戏已关闭".into(),
            Self::Intro => "开场动画".into(),
            Self::DimTitle => "待机标题".into(),
            Self::Title => "PRESS START".into(),
            Self::Continue => "CONTINUE 高亮".into(),
            Self::Map => "静止地图".into(),
            Self::Field => "未比对的地图".into(),
            Self::User => "选择用户".into(),
            Self::Recap => "回忆".into(),
            Self::DimTeachyTv => "待机 TEACHY TV 首项".into(),
            Self::TeachyTv => "TEACHY TV 首项".into(),
            Self::Items => "ITEMS 首行 RARE CANDY".into(),
            Self::Keys => "KEY ITEMS 首行 TEACHY TV 已登记".into(),
            Self::UnseenPage => "没有样本的系统页".into(),
            Self::UnseenTitle => "没有样本的标题".into(),
            Self::Unknown => "等待画面".into(),
        }
    }
}

/// 每次只按一个键，方向使用左摇杆。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Home,
    LClick,
    X,
    A,
    B,
    Up,
    Down,
    Right,
    Left,
}

/// 同代递增的帧序号、共享单调时钟的采集毫秒和该帧唯一识别结果。
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub seq: u64,
    pub captured_ms: u64,
    pub screen: Screen,
}

/// 初始化端口。任何设备、识别或写入错误都终止流程，归中保留原租约。
pub trait Device {
    /// 本次运行能认的画面。[`observe`](Self::observe) 等识别方法须按同一份判断。
    fn look(&self) -> Look {
        Look::default()
    }
    /// 与采集共用原点的单调毫秒。
    fn now_ms(&self) -> u64;
    /// 复核停止、设备代和视频状态，失效返回原因。
    fn check(&self) -> Result<(), String>;
    /// 等待采集毫秒晚于 after 的新帧，deadline 为绝对毫秒期限。回桌面时只辨认游戏画幅与系统页。
    fn observe(
        &mut self,
        after: u64,
        deadline: u64,
        home_only: bool,
    ) -> Result<Observation, String>;
    /// 在绝对毫秒期限内复核来源，允许同帧。home_only 与原判定使用相同的画幅规则。
    fn latest(&mut self, deadline: u64, home_only: bool) -> Result<Screen, String>;
    /// 最近一次 observe 所判断那一帧的亮度网格。
    fn luma(&self) -> Result<LumaGrid, String>;
    /// 登记地图参照。此后其他页面都不符、但与它相符的画面识别为 `Map`，
    /// 实现方转交 [`vision::with_map`]。
    fn set_map(&mut self, map: LumaGrid);
    /// 最后取帧时，仅比对决定所依据的关键区域。缺少依据或区域变化时返回 false。
    fn agrees(&mut self, source: Screen, deadline: u64) -> Result<bool, String>;
    /// 通过提交复核后按下并可取消地保持指定毫秒，deadline 为绝对毫秒期限。
    fn press(&mut self, source: Screen, key: Key, ms: u64, deadline: u64) -> Result<(), String>;
    /// 在耗时的结束日志前登记首个故障及其依据帧。
    fn fail(&self, reason: &str);
    /// 松键并回中，失败返回设备错误。
    fn neutral(&mut self) -> Result<(), String>;
    /// 记录本步起止及最近一次采样依据。
    fn log(&self, message: &str);
}

/// FRLG-01：初始化与测量轮重开共用提交复核。帧变更但关键区域一致时可直接提交，
/// 区域变化则丢弃旧依据，限时重新识别。禁止依靠帧号不变等待 60fps 视频静止。
pub fn confirm(device: &mut dyn Device, source: Screen, deadline: u64) -> Result<(), String> {
    loop {
        device.check()?;
        if device.now_ms() >= deadline {
            return Err("发键前复核超时".into());
        }
        if device.agrees(source, deadline)? {
            if device.now_ms() >= deadline {
                return Err("发键前复核超时".into());
            }
            return Ok(());
        }
        let current = device.latest(deadline, source == Screen::InGame)?;
        // 没有参照时设备只能报告未知画面，是否可发键仍由下一次 agrees 决定。
        if current != source && (source, current) != (Screen::Field, Screen::Unknown) {
            return Err(format!(
                "发键前预期 {}，实际 {}，请手动检查",
                source.name(),
                current.name()
            ));
        }
    }
}

struct Run<'a> {
    device: &'a mut dyn Device,
    seq: u64,
    screen: Screen,
    loading: Loading,
    candidate: Option<StableCandidate>,
}

/// 读档或走进新区域后等地图站定，首轮检查与触发点学习共用（R.3）。地名牌不参与比对，单独计时。
#[derive(Default)]
pub(crate) struct Loading {
    pub(crate) tracker: StabilityTracker,
    /// 地名牌区域当前样子的首帧采集毫秒和亮度。
    plate: Option<(u64, LumaGrid)>,
}

impl Loading {
    // H11 / FRLG-01：读档先露出约 800 ms 的完整地图，随后才滑入地名牌，此时游戏会吞 X。
    // 地图参照不看地名牌，所以要另等该区域保持 PLATE_MS 不变。`last` 表示等待即将用完：
    // 左上角一直有动画时不再等它，其余画面站定即可。
    pub(crate) fn push(
        &mut self,
        at: u64,
        luma: LumaGrid,
        last: bool,
    ) -> Result<Option<StableCandidate>, String> {
        let since = match &self.plate {
            Some((since, old)) if !old.nameplate_differs(&luma) => *since,
            _ => {
                self.plate = Some((at, luma));
                at
            }
        };
        let stable = self.tracker.push(at, luma).map_err(|e| e.to_string())?;
        Ok(stable.filter(|map| (last || at - since >= PLATE_MS) && !map.is_solid()))
    }
}

impl<'a> Run<'a> {
    fn new(device: &'a mut dyn Device, screen: Screen) -> Self {
        Self {
            device,
            seq: 0,
            screen,
            loading: Loading::default(),
            candidate: None,
        }
    }

    // SPEC-FRLG：未知画面在等地图的步骤里意味着什么。返回画面，以及是否已经不必再等 100 ms 稳定。
    // 读档时要先站定满 1 秒，学不到就在截止前改按 X；关菜单后没有参照可比，菜单消失即可。
    fn sight(&mut self, at: u64, last: bool) -> Result<(Screen, bool), String> {
        if matches!(self.screen, Screen::Continue | Screen::Recap) {
            let luma = self.device.luma()?;
            if let Some(map) = self.loading.push(at, luma, last)? {
                self.device.set_map(*map.grid());
                self.candidate = Some(map);
                return Ok((Screen::Map, true));
            }
        } else if self.candidate.is_none() {
            return Ok((Screen::Field, false));
        }
        Ok(if last {
            (Screen::Field, true)
        } else {
            (Screen::Unknown, false)
        })
    }

    // 关闭菜单后的那一帧才是采用的参照。
    fn learned(self) -> Result<LearnOutcome, String> {
        let after_close = self.device.luma()?;
        Ok(match self.candidate {
            Some(map) => map.confirm_menu_roundtrip(MenuCheck::Closed { after_close }),
            None => self.loading.tracker.into_fallback(),
        })
    }

    // AUT.3：按键回执之后采集的不同帧才计稳定次数。识别耗时占用等待预算。
    fn wait(
        &mut self,
        after: u64,
        deadline: u64,
        accepts: impl Fn(Screen) -> bool,
    ) -> Result<(), String> {
        let mut previous = Screen::Unknown;
        let mut count = 0;
        let mut since = 0;
        let home_only = matches!(self.screen, Screen::Unknown | Screen::InGame);
        loop {
            self.device.check()?;
            if self.device.now_ms() >= deadline {
                return Err("等待超时，请手动检查画面".into());
            }
            let frame = self.device.observe(after, deadline, home_only)?;
            self.device.check()?;
            if self.device.now_ms() >= deadline {
                return Err("识别完成时已超时".into());
            }
            if frame.seq <= self.seq {
                continue;
            }
            self.seq = frame.seq;
            if frame.captured_ms <= after {
                continue;
            }
            let mut screen = frame.screen;
            if accepts(Screen::Field) {
                if screen == Screen::Unknown {
                    let last = frame.captured_ms + LEARN_MARGIN_MS >= deadline;
                    let (seen, settled) = self.sight(frame.captured_ms, last)?;
                    if settled {
                        self.screen = seen;
                        return Ok(());
                    }
                    screen = seen;
                } else if matches!(self.screen, Screen::Continue | Screen::Recap) {
                    // 只在读档途中重计。关菜单后还可能采到旧菜单，那时要保留学不到的原因。
                    self.loading = Loading::default();
                }
            }
            // H28：首键只认画幅，回桌面途中忽略仍在播放的游戏。重开后的淡入需等全亮。
            if matches!(
                screen,
                Screen::Unknown | Screen::DimTitle | Screen::DimTeachyTv
            ) || screen == self.screen
                || (screen == Screen::DimHome && self.screen != Screen::Unknown)
            {
                count = 0;
                continue;
            }
            if count == 0 || screen != previous {
                since = frame.captured_ms;
                previous = screen;
                count = 0;
            }
            count += 1;
            // #104：弹窗没有样本时，背后的 HOME 仍会被认出来，不能算意外画面。
            if self.screen == Screen::UnseenPage
                && !accepts(screen)
                && matches!(screen, Screen::Playing | Screen::Closed)
            {
                count = 0;
                continue;
            }
            // FR-78：转场会短暂误判，意外页也须在不同新帧持续 100 ms；等待沿用原截止时间。
            if !accepts(screen) {
                if frame.captured_ms.saturating_sub(since) >= 100 {
                    // R.5 / #104：多出 POKéMON 一行后，原来 OPTION 的位置是 SAVE，不能接着按。
                    if matches!(screen, Screen::Claimed(_)) {
                        return Err("这个存档已经领取过御三家，请换成还没有领取的存档".into());
                    }
                    return Err(format!("意外画面或跳行 {}，请手动检查", screen.name()));
                }
                continue;
            }
            // HOME 关闭动画可能暂时遮住游玩标志，必须同时满足前景判据并连续三帧。
            // FRLG-01：采集和串口各有延迟。目标页连续稳定至少 100 ms 才能提交下一键。
            if frame.captured_ms.saturating_sub(since) >= 100
                && count >= if screen == Screen::Closed { 3 } else { 2 }
            {
                self.screen = screen;
                return Ok(());
            }
        }
    }

    fn step(
        &mut self,
        key: Option<Key>,
        expected: &str,
        budget_ms: u64,
        accepts: impl Fn(Screen) -> bool,
    ) -> Result<(), String> {
        self.act(key, expected, budget_ms, |run, after| {
            run.wait(after, after + budget_ms, accepts)
        })
    }

    // 按键并归中，再由 `settle` 从归中的时刻起等结果。记录本步起止，失败时登记原因。
    fn act(
        &mut self,
        key: Option<Key>,
        expected: &str,
        budget_ms: u64,
        settle: impl FnOnce(&mut Self, u64) -> Result<(), String>,
    ) -> Result<(), String> {
        let start = self.device.now_ms();
        let action = key.map_or_else(String::new, |key| format!(" 按 {key:?}"));
        let step = format!("{}{action} → {expected}", self.name(self.screen));
        self.device.log(&format!("初始化开始 {step}"));
        let result = (|| {
            self.device.check()?;
            if let Some(key) = key {
                let held = self.device.press(
                    self.screen,
                    key,
                    match key {
                        Key::Home => 100,
                        Key::LClick => 120,
                        _ => 50,
                    },
                    start + budget_ms,
                );
                // SPEC-LOCK：停止或断流可能发生在按住期间，先归中再交给统一收尾。
                self.device.neutral()?;
                held?;
            }
            let after = self.device.now_ms();
            settle(self, after)
        })();
        let result = result.map_err(|reason| {
            // FR-77：系统页模板使用简体中文和浅色背景，识别超时给出可操作的检查项。
            if reason.contains("超时") {
                format!("{step}，{reason}。请确认系统语言为简体中文、主题为浅色")
            } else {
                format!("{step}，{reason}")
            }
        });
        if let Err(reason) = &result {
            self.device.fail(reason);
        }
        let elapsed = self.device.now_ms() - start;
        self.device.log(&format!(
            "初始化结束 {step}，{}，{elapsed} ms，{result:?}",
            self.name(self.screen)
        ));
        result
    }

    fn to(&mut self, key: Key, target: Screen, budget: u64) -> Result<(), String> {
        self.step(Some(key), &self.name(target), budget, |s| s == target)
    }

    // 日志里的画面名。没有图鉴时菜单少两行，按实际显示的文字称呼。
    fn name(&self, screen: Screen) -> String {
        match screen {
            Screen::Menu(row) => Screen::Menu(row + self.device.look().hidden_rows()).name(),
            other => other.name(),
        }
    }

    // #104：按键之后的页面没有样本，等满 `budget_ms` 再按到位处理。按键与有样本的主机相同，
    // 等待取同一步的期限，不另加按键。`game` 表示等完应是游戏画面，否则应是系统页。
    // AUT.3：等待末尾仍持续看新帧，断流立即停机，画面属于另一类时也停机，不按下一键。
    fn unseen(
        &mut self,
        key: Key,
        expected: &str,
        budget_ms: u64,
        target: Screen,
    ) -> Result<(), String> {
        let game = target == Screen::UnseenTitle;
        self.act(Some(key), expected, budget_ms, |run, after| {
            let due = after + budget_ms;
            let mut since: Option<u64> = None;
            loop {
                run.device.check()?;
                // 多出的一段只用来等到期后的第一张新帧，画面停住时在这里结束。
                if run.device.now_ms() >= due + LEARN_MARGIN_MS {
                    return Err("等待超时，请手动检查画面".into());
                }
                let frame = run.device.observe(after, due + LEARN_MARGIN_MS, true)?;
                if frame.seq <= run.seq || frame.captured_ms <= after {
                    continue;
                }
                run.seq = frame.seq;
                let fits = (frame.screen == Screen::InGame) == game;
                since = fits.then(|| since.unwrap_or(frame.captured_ms));
                if frame.captured_ms < due {
                    continue;
                }
                if since.is_some_and(|since| frame.captured_ms - since >= 100) {
                    run.screen = target;
                    return Ok(());
                }
                return Err(if game {
                    "等待已满，画面不是游戏，请手动检查".into()
                } else {
                    "等待已满，画面仍是游戏，请手动检查".into()
                });
            }
        })
    }

    // 按 B 回到地图。SPEC-FRLG：学不到参照时停在 Field，由下一次开菜单确认。
    fn return_to_map(&mut self, budget: u64) -> Result<(), String> {
        self.step(Some(Key::B), &Screen::Map.name(), budget, |s| {
            matches!(s, Screen::Map | Screen::Field)
        })
    }

    fn close_game(&mut self) -> Result<(), String> {
        if self.device.look().knows_dialogs() {
            self.to(Key::X, Screen::Close, CLOSE_MS)?;
        } else {
            self.unseen(Key::X, "关闭确认", CLOSE_MS, Screen::UnseenPage)?;
        }
        self.to(Key::A, Screen::Closed, 60000)
    }

    fn start(&mut self) -> Result<(), String> {
        use Screen::*;
        // H28 / FRLG-01：每次新任务从存档重开。战斗、菜单、待机和动画都只需游戏画幅。
        // 已在 HOME 时再按 HOME 会返回游戏。遗留的系统弹窗先取消，再核对目标游戏。
        self.step(None, "第 0 轮确认游戏画面或 HOME", 4000, |s| {
            matches!(s, InGame | DimHome | Playing | Closed | Close | User)
        })?;
        // H30：系统待机时第一个输入可能只唤亮。只按一次左摇杆，等全亮后重新判断游玩状态。
        if self.screen == DimHome {
            self.step(Some(Key::LClick), "亮屏 HOME", 4000, |s| {
                matches!(s, Playing | Closed)
            })?;
        }
        match self.screen {
            InGame => self.to(Key::Home, Playing, 6000)?,
            Close => self.to(Key::B, Playing, 4000)?,
            User => self.to(Key::B, Closed, 4000)?,
            _ => {}
        }
        if self.screen == Playing {
            self.close_game()?;
        }
        let look = self.device.look();
        if look.knows_dialogs() {
            self.step(
                Some(Key::A),
                "选择用户、开场动画或 PRESS START",
                60000,
                |s| matches!(s, User | Intro | Title),
            )?;
            // FR-79：测量轮以用户选择页为 HOME_BUFFER 起点，缺页时在第零轮即停。
            if self.screen != User {
                let reason = "未看到选人页，请关闭系统的「跳过选择用户」后重试";
                self.device.fail(reason);
                return Err(reason.into());
            }
        } else {
            self.open_user()?;
        }
        if look.knows_title() {
            self.step(Some(Key::A), "开场动画或 PRESS START", 60000, |s| {
                matches!(s, Intro | Title)
            })?;
        } else {
            self.unseen(Key::A, "标题", TITLE_MS, UnseenTitle)?;
        }
        if self.screen == Intro {
            // H15：只在星光动画连续确认后跳过一次。按键未生效时仍等自然播放到标题。
            self.to(Key::A, Title, 60000)?;
        }
        if matches!(self.screen, Title | UnseenTitle) {
            self.to(Key::A, Continue, 6000)?;
        }
        if self.screen == Continue {
            self.step(Some(Key::A), "回忆或静止地图", 15000, |s| {
                matches!(s, Recap | Map | Field)
            })?;
        }
        if self.screen == Recap {
            self.return_to_map(15000)?;
        }
        if matches!(self.screen, Map | Field) {
            self.step(Some(Key::X), "主菜单", 4000, |s| {
                matches!(s, Menu(0..=6))
            })?;
        }
        Ok(())
    }

    // 启动游戏，停在选择用户。FR-79 / #104：没有选人页样本时等满期限，已经进了游戏说明跳过了选人。
    fn open_user(&mut self) -> Result<(), String> {
        if self.device.look().knows_dialogs() {
            return self.to(Key::A, Screen::User, USER_MS);
        }
        self.unseen(Key::A, "选择用户", USER_MS, Screen::UnseenPage)
            .map_err(|reason| {
                if reason.contains("画面仍是游戏") {
                    format!("{reason}，并关闭系统的「跳过选择用户」后重试")
                } else {
                    reason
                }
            })
    }

    // FRLG-01：游戏会记住上次菜单光标。逐行核对，经过 SAVE 只许移动。
    fn select_menu(&mut self, target: u8) -> Result<(), String> {
        let Screen::Menu(row) = self.screen else {
            return Err("等待主菜单光标".into());
        };
        for next in (target..row).rev() {
            self.to(Key::Up, Screen::Menu(next), 1000)?;
        }
        for next in row + 1..=target {
            self.to(Key::Down, Screen::Menu(next), 1000)?;
        }
        Ok(())
    }

    fn settings(&mut self) -> Result<[u8; 4], String> {
        // 只有主菜单的 OPTION 一行可确认设置入口。
        self.step(
            Some(Key::A),
            "OPTION 首行和四项唯一标签",
            4000,
            |s| matches!(s, Screen::Options(0, _)),
        )?;
        let Screen::Options(_, values) = self.screen else {
            unreachable!()
        };
        Ok(values)
    }

    fn inspect(&mut self, shortcut: bool, stereo: bool) -> Result<(), String> {
        use Screen::*;
        if shortcut {
            self.select_menu(2)?;
            self.step(Some(Key::A), "ITEMS 或 KEY ITEMS", 4000, |s| {
                matches!(s, Items | Keys)
            })?;
            if self.screen == Keys {
                self.to(Key::Left, Items, 3000)?;
            }
            self.step(
                Some(Key::Right),
                "KEY ITEMS 首行 TEACHY TV 唯一 SEL，否则请手动登记",
                3000,
                |s| s == Keys,
            )?;
            // FRLG-01：退包黑屏中第二次 B 可能无效。等 BAG 返回，直接逐格走到 OPTION。
            self.to(Key::B, Menu(2), 4000)?;
        }
        let option = self.device.look().option_row();
        self.select_menu(option)?;
        let mut values = self.settings()?;
        let target = [0, 0, u8::from(stereo), 0];
        let changed = values != target;
        let mut cursor = 0;
        for (index, row) in [0, 1, 3, 4].into_iter().enumerate() {
            if values[index] == target[index] {
                continue;
            }
            while cursor < row {
                cursor += 1;
                self.to(Key::Down, Options(cursor, values), 2000)?;
            }
            // SLOW 和 LR 向左，其余不符项向右。每次读回整页，跳行或误改其他项立即停止。
            let key = match (index, values[index]) {
                (0 | 3, 2) => Key::Left,
                _ => Key::Right,
            };
            values[index] = target[index];
            self.to(key, Options(row, values), 2000)?;
        }
        self.to(Key::B, Menu(option), 4000)?;
        if changed {
            self.to(Key::A, Options(0, target), 4000)?;
            return Err("设置已校正并复核，保存及覆盖提示画面待验证，请手动存档后重启".into());
        }
        self.return_to_map(4000)
    }
}

/// FRLG-01：从已确认的地图或已发 HOME 的测量轮进入选人页。每次重开均核对
/// 关闭焦点和用户提示，确认当前用户并归中后返回。失败直接中断，交给工作线程归中。
///
/// `from_map` 是 [`initialize`] 学到的结果，表示仍停在地图上，由这里按 HOME。`None` 表示已发 HOME。
pub fn launch_for_measurement(
    device: &mut dyn Device,
    from_map: Option<&LearnOutcome>,
) -> Result<(), String> {
    use Screen::*;
    let source = match from_map.map(LearnOutcome::map_reference) {
        Some(Some(map)) => {
            device.set_map(*map.grid());
            Map
        }
        Some(None) => Field,
        // H29 / AUT.3：正式轮已发 HOME，采集卡仍可能送来游戏帧。视作来源页，
        // 直到新帧确认 HOME 正在游玩才发 X，避免把残留画面当成新的启动请求。
        None => InGame,
    };
    let mut run = Run::new(device, source);
    run.step(
        from_map.map(|_| Key::Home),
        "HOME 正在游玩",
        6000,
        |s| s == Playing,
    )?;
    run.close_game()?;
    run.open_user()?;
    let due = run.device.now_ms() + 4000;
    let pressed = run.device.press(run.screen, Key::A, 50, due);
    run.device.neutral()?;
    pressed
}

/// 包内函数返回的重要道具位置，0 表示免检，1 表示 TV，其余位置缺少实录。
pub fn needs_tv(shortcut: u8) -> Result<bool, String> {
    match shortcut {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(format!(
            "重要道具第 {shortcut} 项画面尚待验证，请手动检查登记"
        )),
    }
}

/// 用快捷目标与 Seed 模式从 HOME 重开并检查存档。仅合格且回到地图才允许正式运行。
/// 返回途中学到的地图参照，学不到时带原因，流程据此退回固定等待。
pub fn initialize(
    device: &mut dyn Device,
    shortcut: u8,
    seed_mode: u8,
) -> Result<LearnOutcome, String> {
    let settings =
        frlg_rng::seed_mode::seed_mode_settings(seed_mode).ok_or("不支持的 Seed 模式")?;
    let tv = needs_tv(shortcut)?;
    let mut run = Run::new(device, Screen::Unknown);
    run.start()?;
    run.inspect(tv, settings.sound == "stereo")?;
    run.device.check()?;
    run.learned()
}
