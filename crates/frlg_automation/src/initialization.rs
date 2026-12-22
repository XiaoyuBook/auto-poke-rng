//! FRLG-01：普通草丛路线的首轮设置检查。所有动作由同一次运行的设备执行。
use crate::project::{PlanSummary, RunOptions};

pub mod vision;

/// 只接管英文火红 Switch 2 普通草丛，叶绿标题及狩猎地带的专用路线沿用 ECS 检查。
pub fn applies(plan: &PlanSummary, options: &RunOptions) -> bool {
    plan.game == "fr_nx2"
        && plan.is_wild()
        && plan.category == "Grass"
        && !frlg_rng::data::location_to_en(&plan.location).contains("Safari Zone")
        && !options.item_rng_mode
        && !options.mystery_gift_enabled
        && !options.japanese_starter
        && options.nx_model != Some(1)
}

/// 已确认的画面。菜单行从零起，设置值是各行标签组中唯一达标项的下标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Unknown,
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
    Map,
    Menu(u8),
    Items,
    Keys,
    Options(u8, [u8; 4]),
}

impl Screen {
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
            Self::Options(row, values) => format!("OPTION 第 {} 行，四项 {values:?}", row + 1),
            Self::Playing => "HOME 正在游玩".into(),
            Self::Close => "关闭确认（选中关闭）".into(),
            Self::Closed => "HOME 游戏已关闭".into(),
            Self::Intro => "开场动画".into(),
            Self::DimTitle => "待机标题".into(),
            Self::Title => "PRESS START".into(),
            Self::Continue => "CONTINUE 高亮".into(),
            Self::Map => "静止地图".into(),
            Self::User => "选择用户".into(),
            Self::Recap => "回忆".into(),
            Self::DimTeachyTv => "待机 TEACHY TV 首项".into(),
            Self::TeachyTv => "TEACHY TV 首项".into(),
            Self::Items => "ITEMS 首行 RARE CANDY".into(),
            Self::Keys => "KEY ITEMS 首行 TEACHY TV 已登记".into(),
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
    /// 当前帧有游戏画幅。只用于区分片头等待与无信号，不能作为按键依据。
    pub game_visible: bool,
    pub screen: Screen,
}

/// 初始化端口。任何设备、识别或写入错误都终止流程，归中保留原租约。
pub trait Device {
    /// 与采集共用原点的单调毫秒。
    fn now_ms(&self) -> u64;
    /// 复核停止、设备代和视频状态，失效返回原因。
    fn check(&self) -> Result<(), String>;
    /// 等待采集毫秒晚于 after 的新帧，deadline 为绝对毫秒期限。歧义报错，转场返回 Unknown。
    fn observe(&mut self, after: u64, deadline: u64) -> Result<Observation, String>;
    /// 用最新可读帧复核动作来源，允许与稳定采样同帧，超出绝对毫秒期限时拒绝。
    fn latest(&mut self, deadline: u64) -> Result<Screen, String>;
    /// 最后取帧时，仅比对决定所依据的关键区域。缺少依据或区域变化时返回 false。
    fn agrees(&mut self, source: Screen) -> Result<bool, String>;
    /// 通过提交复核后按下并可取消地保持指定毫秒，deadline 为绝对毫秒期限。
    fn press(&mut self, source: Screen, key: Key, ms: u64, deadline: u64) -> Result<(), String>;
    /// 在耗时的结束日志前登记首个故障及其依据帧。
    fn fail(&self, reason: &str);
    /// 松键并回中，失败返回设备错误。
    fn neutral(&mut self) -> Result<(), String>;
    /// 记录本步起止及最近一次采样依据。
    fn log(&self, message: &str);
}

/// FRLG-01：初始化与正式首键共用提交复核。帧变更但关键区域一致时可直接提交，
/// 区域变化则丢弃旧依据，限时重新识别。禁止依靠帧号不变等待 60fps 视频静止。
pub fn confirm(device: &mut dyn Device, source: Screen, deadline: u64) -> Result<(), String> {
    loop {
        device.check()?;
        if device.now_ms() >= deadline {
            return Err("发键前复核超时".into());
        }
        if device.agrees(source)? {
            if device.now_ms() >= deadline {
                return Err("发键前复核超时".into());
            }
            return Ok(());
        }
        let current = device.latest(deadline)?;
        if current != source {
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
}

impl Run<'_> {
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
        let mut saw_game = false;
        loop {
            self.device.check()?;
            if self.device.now_ms() >= deadline {
                return Err("等待超时，请手动检查画面".into());
            }
            let frame = self.device.observe(after, deadline)?;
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
            let screen = frame.screen;
            // H10：片头会跨越无信号的 4 秒期限。有游戏画幅时继续等标题，
            // 画幅本身不授权按键。错源和纯黑无须等满整段启动预算。
            saw_game |= frame.game_visible || screen != Screen::Unknown;
            if self.screen == Screen::Unknown && !saw_game && frame.captured_ms - after >= 4000 {
                return Err("等待超时，4 秒内没有识别到游戏或 HOME，请检查视频源".into());
            }
            // H18 / H21：标题淡入和电视淡出都会经过待机的低亮轮廓。只在起点允许
            // 唤醒，已发键后继续等完整的目标页，避免把过渡帧当成新的起点。
            if screen == Screen::Unknown
                || screen == self.screen
                || (matches!(screen, Screen::DimTitle | Screen::DimTeachyTv)
                    && self.screen != Screen::Unknown)
            {
                count = 0;
                continue;
            }
            if !accepts(screen) {
                return Err(format!("意外画面或跳行 {}，请手动检查", screen.name()));
            }
            if count == 0 || screen != previous {
                since = frame.captured_ms;
                previous = screen;
                count = 0;
            }
            count += 1;
            // HOME 关闭动画可能暂时遮住游玩标志，必须同时满足前景判据并连续三帧。
            // FRLG-01：采集和串口各有延迟。目标页连续稳定至少 100 ms 才能提交下一键。
            // H11 / FRLG-01：读档先露出约 800 ms 的完整地图，随后才滑入地名。此时游戏会吞 X。
            // 要求开菜单前的地图连续覆盖该空档，遮挡即重计；退出菜单交接沿用常规跨度。
            let stable_ms = if screen == Screen::Map
                && matches!(
                    self.screen,
                    Screen::Unknown | Screen::Continue | Screen::Recap
                ) {
                1000
            } else {
                100
            };
            if frame.captured_ms.saturating_sub(since) >= stable_ms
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
        let start = self.device.now_ms();
        let action = key.map_or_else(String::new, |key| format!(" 按 {key:?}"));
        let step = format!("{}{action} → {expected}", self.screen.name());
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
            self.wait(after, after + budget_ms, accepts)
        })();
        let result = result.map_err(|reason| format!("{step}，{reason}"));
        if let Err(reason) = &result {
            self.device.fail(reason);
        }
        let elapsed = self.device.now_ms() - start;
        self.device.log(&format!(
            "初始化结束 {step}，{}，{elapsed} ms，{result:?}",
            self.screen.name()
        ));
        result
    }

    fn to(&mut self, key: Key, target: Screen, budget: u64) -> Result<(), String> {
        self.step(Some(key), &target.name(), budget, |s| s == target)
    }

    fn close_game(&mut self) -> Result<(), String> {
        self.to(Key::X, Screen::Close, 4000)?;
        self.to(Key::A, Screen::Closed, 60000)
    }

    fn start(&mut self) -> Result<(), String> {
        use Screen::*;
        // FRLG-01：从当前画面接续。已错过可跳过的星光片头时等游戏自行进入标题。
        self.step(
            None,
            "识别启动画面、静止地图或菜单",
            60000,
            |s| {
                matches!(
                    s,
                    Map | Menu(0..=6)
                        | Playing
                        | Closed
                        | Intro
                        | DimTitle
                        | Title
                        | Continue
                        | Recap
                        | TeachyTv
                        | DimTeachyTv
                        | Items
                        | Keys
                        | Options(..)
                )
            },
        )?;
        if self.screen == Playing {
            self.close_game()?;
        }
        // FRLG-01：标题和读档入口已经处在本次游戏的启动流程中。自检按可见画面前进，
        // 目标 Seed 的定时留给正式轮，避免重复重开和在封面等待整段 Seed 时间。
        if self.screen == Closed {
            self.step(
                Some(Key::A),
                "选择用户、开场动画或 PRESS START",
                60000,
                |s| matches!(s, User | Intro | Title),
            )?;
        }
        if self.screen == User {
            self.step(Some(Key::A), "开场动画或 PRESS START", 60000, |s| {
                matches!(s, Intro | Title)
            })?;
        }
        if self.screen == Intro {
            // H15：只在星光动画连续确认后跳过一次。按键未生效时仍等自然播放到标题。
            self.to(Key::A, Title, 60000)?;
        }
        if self.screen == DimTitle {
            // H18：待机标题可能只消费第一键来恢复亮度。LCLICK 与原版唤醒键一致，
            // 不确认游戏选项。仍需全亮标题和 PRESS START 同时稳定才发 A。
            self.to(Key::LClick, Title, 6000)?;
        }
        if self.screen == Title {
            self.to(Key::A, Continue, 6000)?;
        }
        if self.screen == Continue {
            self.step(Some(Key::A), "回忆或静止地图", 15000, |s| {
                matches!(s, Recap | Map)
            })?;
        }
        if self.screen == DimTeachyTv {
            self.to(Key::LClick, TeachyTv, 6000)?;
        }
        // H20：电视首屏只允许取消。未退回地图时不能发送 X 或方向键。
        if matches!(self.screen, Recap | TeachyTv) {
            self.to(Key::B, Map, 15000)?;
        }
        if self.screen == Map {
            self.step(Some(Key::X), "主菜单", 4000, |s| {
                matches!(s, Menu(0..=6))
            })?;
        }
        Ok(())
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
        // 只有主菜单第六行 OPTION 可确认设置入口。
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
        // H10：从打开的设置页回到对应菜单行，按实际背包页核对糖果和快捷。
        if matches!(self.screen, Options(..)) {
            self.to(Key::B, Menu(5), 4000)?;
        }
        if shortcut {
            if !matches!(self.screen, Items | Keys) {
                self.select_menu(2)?;
                self.step(Some(Key::A), "ITEMS 或 KEY ITEMS", 4000, |s| {
                    matches!(s, Items | Keys)
                })?;
            }
            if self.screen == Keys {
                self.to(Key::Left, Items, 3000)?;
            }
            self.step(
                Some(Key::Right),
                "KEY ITEMS 首行 TEACHY TV 唯一 SEL，否则请手动登记",
                3000,
                |s| s == Keys,
            )?;
        }
        if matches!(self.screen, Items | Keys) {
            // FRLG-01：退包黑屏中第二次 B 可能无效。等 BAG 返回，直接逐格走到 OPTION。
            self.to(Key::B, Menu(2), 4000)?;
        }
        self.select_menu(5)?;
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
        self.to(Key::B, Menu(5), 4000)?;
        if changed {
            self.to(Key::A, Options(0, target), 4000)?;
            return Err("设置已校正并复核，保存及覆盖提示画面待验证，请手动存档后重启".into());
        }
        self.to(Key::B, Map, 4000)
    }
}

/// FRLG-01：从已确认的地图或已发 HOME 的测量轮进入选人页。每次重开均核对
/// 关闭焦点和用户提示，确认当前用户并归中后返回。失败直接中断，交给工作线程归中。
pub fn launch_for_measurement(device: &mut dyn Device, from_map: bool) -> Result<(), String> {
    use Screen::*;
    let mut run = Run {
        device,
        seq: 0,
        screen: if from_map { Map } else { Unknown },
    };
    run.step(
        from_map.then_some(Key::Home),
        "HOME 正在游玩",
        6000,
        |s| s == Playing,
    )?;
    run.close_game()?;
    run.to(Key::A, User, 15000)?;
    let due = run.device.now_ms() + 4000;
    let pressed = run.device.press(User, Key::A, 50, due);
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

/// 用冻结的 ECS 快捷目标与 Seed 模式初始化。仅合格且回到地图才允许正式运行。
pub fn initialize(device: &mut dyn Device, shortcut: u8, seed_mode: u8) -> Result<(), String> {
    let settings =
        frlg_rng::seed_mode::seed_mode_settings(seed_mode).ok_or("不支持的 Seed 模式")?;
    let tv = needs_tv(shortcut)?;
    let mut run = Run {
        device,
        seq: 0,
        screen: Screen::Unknown,
    };
    run.start()?;
    run.inspect(tv, settings.sound == "stereo")?;
    run.device.check()
}
