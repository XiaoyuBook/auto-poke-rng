//! 流程测试用的虚拟设备：把 [`World`] 接到流程的 [`Port`] 和首轮检查的 [`Device`]。
//! 取帧、稳定判断和等待分段与网关一致，同一场景在两边得到相同的时刻。
use crate::game::{Case, Scene, Sound, UNREADABLE, World, learned};
use frlg_automation::{
    console::{Console, system_label},
    flow::{
        Battle, Event, Flow, Frame, Header, Job, Key, LABELS, Lag, Listening, Mode, Port, ROUTES,
        Startup, outside,
    },
    grass::Plan,
    initialization::{self, Device, Look, Observation, Screen, vision},
    map_reference::{LearnOutcome, LumaGrid},
    project::PlanSummary,
    sound::{MIN_MATCH_POINTS, MatchScore, SoundOutcome, TARGET_SAMPLE_RATE, WindowEvaluation},
};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    time::Duration,
};

pub use frlg_automation::flow::{Flaw, Place, StatItems, Unread};

pub const STOPPED: &str = "玩家已停止";

/// 途中的故障。玩家停止用 [`World::stop_at`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// 运行被取消，例如关窗。
    Cancelled,
    /// 伊机控断开：不能再发键，归中也写不出去。
    Unplugged,
    /// 采集断流。
    VideoLost,
}

impl Fault {
    fn reason(self) -> &'static str {
        match self {
            Self::Cancelled => STOPPED,
            Self::Unplugged => "伊机控连接已变化",
            Self::VideoLost => "视频已断开或换源",
        }
    }
}

/// 首轮之后画面开始变化的时刻。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// 首轮结果写完。
    Stored,
    /// 已进入第二轮、按 HOME 之前。
    Entered,
}

/// 见 [`Virtual::stat_items`]。
pub type StatScript = Box<dyn Fn(u64, [u16; 6]) -> Option<StatItems>>;

/// 读不出来的一位，分数差一点过门槛。
pub const DIM: Flaw = Flaw::Low {
    place: Place::Ones,
    best: 84,
};

pub struct Virtual {
    pub world: World,
    /// 流程依次报告的时差结论，`None` 是一场战斗开始。
    pub lags: Vec<Option<Lag>>,
    /// 流程每次报告听到闪光音效时，已经有多少条经过。
    pub heard_at: Vec<usize>,
    /// 方案的版本，取种族值用。
    pub game: &'static str,
    pub mode: Mode,
    /// 能认的画面，由方案的路线决定。
    pub look: Look,
    pub title_checks: usize,
    /// 正在做首轮检查，读档和设置页也要认。
    pub inspecting: bool,
    /// 图库里没有的标签。缺省都有，用来核对补齐之后的走法。
    pub lacks: Option<&'static str>,
    /// 之后的归中是否全部失败。
    pub stuck: bool,
    /// 从该毫秒起归中失败。
    pub stuck_from: Option<u64>,
    /// 从该毫秒起的故障。
    pub fault: Option<(u64, Fault)>,
    /// 该名称的截图或结果文件存不下来。
    pub unsaved: Option<&'static str>,
    /// 依次替换开场版权页的观察结论，用完后按画面判断。
    pub copyright: VecDeque<bool>,
    /// 每轮结果写完时换成的画面。
    pub after_store: Option<Scene>,
    /// 每轮结果写完后能力页改为显示的数值。
    pub stats_after_store: Option<[u16; 6]>,
    /// 按采集毫秒和真实的六项给出能力页逐项读数，不是能力页时返回 `None`。未设置时按画面读出。
    pub stat_items: Option<StatScript>,
    /// 为说明原因而读完六项的时刻。
    pub full_reads: RefCell<Vec<u64>>,
    /// 读完六项的耗时。
    pub full_ms: u64,
    /// 从这一刻起信息页才看清闪光标志。
    pub mark_from: Option<Moment>,
    /// 从这一刻起信息页换成另一只的读数。
    pub header_from: Option<(Moment, Header)>,
    /// 流程每次按 HOME 的时刻和当时的画面。
    pub homes: Vec<(u64, Scene)>,
    /// 从这一刻起画面一直是这一种，按键不起作用。
    pub show_at: Option<(u64, Scene)>,
    /// 重新取当前帧时已经换成的画面。
    pub on_recheck: Option<Scene>,
    /// 停在能力页时再也取不到新画面。
    pub stats_freeze: bool,
    /// 识图时把前一个标签的分数算给后一个，用来模拟同一位置出现另一种标志。
    pub relabel: Option<(&'static str, &'static str)>,
    /// 战斗里的名称和精灵图一直认不出。
    pub unread: bool,
    /// 正式轮在狩猎地带走路时识图卡顿，每帧要这么久。0 表示不卡。
    pub slow_walk: u64,
    /// 一直认不出的标签。
    pub mute: &'static [&'static str],
    /// HOME 页显示的是错误退出标志。
    pub wrong_exit: bool,
    /// 反查开始后第几次核对时按下停止，从 0 起。
    pub stop_in_search: Option<u32>,
    /// 第几次写手柄（按下、松开、推摇杆和归中合计，从 0 起）报错，只错一次。
    pub fail_write: Option<usize>,
    writes: usize,
    /// 第几次认标签报错，从 0 起。
    pub fail_score: Option<usize>,
    scores: Cell<usize>,
    checks_left: Cell<Option<u32>>,
    stored: bool,
    /// 判断一次画面类型的额外耗时。
    pub judge_ms: u64,
    /// 保存一张截图的耗时。
    pub save_ms: u64,
    /// 采集和打分落后的毫秒数：声音过去这么久才有结论。`None` 表示没有选声音来源。
    pub sound_lag: Option<u64>,
    /// 声音设备不再给出任何结论，用来核对等待期间的停止。
    pub sound_stuck: bool,
    /// 战斗画面一直认不出名称。
    pub unreadable: bool,
    /// 正在听的一段。
    pub window: Option<(u64, u64)>,
    /// 原定的出场时刻已经认定这一段一直静音。
    muted: bool,
    // 识图方法只读设备，耗时先记在这里，随后计入时钟。
    pending: Cell<u64>,
    /// 开跑时首轮检查学到的结果。
    pub map: LearnOutcome,
    // 重开时登记的地图参照。
    known: Option<LumaGrid>,
    /// 当前轮次。
    pub round: u64,
    basis: Frame,
}

impl Virtual {
    pub fn new(world: World, mode: Mode) -> Self {
        Self {
            world,
            game: "fr_nx2",
            mode,
            look: Look::default(),
            title_checks: 0,
            inspecting: false,
            lacks: None,
            stuck: false,
            stuck_from: None,
            fault: None,
            unsaved: None,
            copyright: VecDeque::new(),
            after_store: None,
            stats_after_store: None,
            stat_items: None,
            full_reads: RefCell::default(),
            full_ms: 0,
            mark_from: None,
            header_from: None,
            homes: Vec::new(),
            show_at: None,
            on_recheck: None,
            stats_freeze: false,
            relabel: None,
            unread: false,
            slow_walk: 0,
            mute: &[],
            lags: Vec::new(),
            heard_at: Vec::new(),
            wrong_exit: false,
            stop_in_search: None,
            fail_write: None,
            writes: 0,
            fail_score: None,
            scores: Cell::new(0),
            checks_left: Cell::new(None),
            stored: false,
            judge_ms: 0,
            save_ms: 0,
            sound_lag: None,
            sound_stuck: false,
            unreadable: false,
            window: None,
            muted: false,
            pending: Cell::new(0),
            map: learned(),
            known: None,
            round: 0,
            basis: Frame {
                seq: 0,
                captured_ms: 0,
            },
        }
    }

    fn shown(&self) -> Scene {
        if let Some((at, scene)) = self.show_at
            && self.basis.captured_ms >= at
        {
            return scene;
        }
        self.world.game.scene(self.basis.captured_ms)
    }

    fn grid(&self) -> LumaGrid {
        self.world.game.luma(self.shown(), self.basis.captured_ms)
    }

    // 与网关一致：地图不在已知画面里，只有登记过参照才认得。
    fn classify(&self, home_only: bool) -> Screen {
        let screen = self.page(home_only);
        vision::with_map(screen, self.known.as_ref(), || Ok(self.grid())).unwrap()
    }

    fn page(&self, home_only: bool) -> Screen {
        match self.shown() {
            // #104：弹窗没有样本时，认出来的是还露在后面的 HOME。
            Scene::Close if !self.look.knows_dialogs() => Screen::Playing,
            Scene::User if !self.look.knows_dialogs() => Screen::Closed,
            Scene::Home | Scene::HomeBuffer => Screen::Playing,
            Scene::Close => Screen::Close,
            Scene::Closed => Screen::Closed,
            Scene::User => Screen::User,
            Scene::Black => Screen::Unknown,
            _ if home_only => Screen::InGame,
            // #104：与真实识别一致，领取御三家前后的菜单分开返回。
            Scene::Menu(row) if self.world.game.has_starter() => Screen::Claimed(row),
            Scene::Menu(row) => Screen::Menu(row),
            Scene::Tv => Screen::TeachyTv,
            Scene::Stars if self.inspecting => Screen::Intro,
            Scene::Title if self.inspecting && self.look.knows_title() => Screen::Title,
            Scene::Continue if self.inspecting => Screen::Continue,
            Scene::Recap if self.inspecting => Screen::Recap,
            Scene::Options if self.inspecting => Screen::Options(0, [0; 4]),
            Scene::Pocket(0, _) if self.inspecting => Screen::Items,
            Scene::Pocket(..) if self.inspecting => Screen::Keys,
            _ => Screen::Unknown,
        }
    }

    // 是不是游戏画幅。黑屏两边都不算，与网关按亮度判断相同。
    fn in_game(&self) -> bool {
        !matches!(
            self.shown(),
            Scene::Home
                | Scene::HomeBuffer
                | Scene::Close
                | Scene::Closed
                | Scene::User
                | Scene::Black
        )
    }

    // 取出一帧占用识别时间，识图结论来自取出那一刻的最新帧。
    fn read(&mut self) -> Frame {
        let (seq, captured_ms) = self.world.latest();
        let slow = self.slow_walk > 0 && self.world.game.walks_again(self.world.now);
        let cost = if slow {
            self.slow_walk
        } else {
            self.world.read_ms
        };
        self.world.spend(cost);
        Frame { seq, captured_ms }
    }

    // 当前帧的六项读数，`stats` 和 `stat_items` 共用。
    fn items(&self) -> Option<StatItems> {
        let stats = match self.stats_after_store {
            Some(stats) if self.stored => stats,
            _ => self.world.game.mon().stats,
        };
        if self.shown() != Scene::Stats {
            return None;
        }
        match &self.stat_items {
            Some(script) => script(self.basis.captured_ms, stats),
            None if stats == UNREADABLE => Some([Err(DIM); 6]),
            None => Some(stats.map(Ok)),
        }
    }

    fn await_frame(&mut self, deadline: u64) {
        let slice = self.world.now + (deadline - self.world.now).min(16);
        self.world.advance(slice.min(self.world.next_frame()));
    }

    fn remaining(&self, deadline: u64) -> Result<(), String> {
        self.guard()?;
        if self.world.now >= deadline {
            return Err("等待新画面或识别超时，请手动检查".into());
        }
        Ok(())
    }

    fn reached(&self, at: Moment) -> bool {
        self.stored && (at == Moment::Stored || self.round > 1)
    }

    fn guard(&self) -> Result<(), String> {
        if self.world.stopped() || self.checks_left.get() == Some(0) {
            return Err(STOPPED.into());
        }
        if let Some(fault) = self.failed() {
            return Err(fault.reason().into());
        }
        self.checks_left
            .set(self.checks_left.get().map(|left| left - 1));
        Ok(())
    }

    // 已经发生的故障。
    fn failed(&self) -> Option<Fault> {
        let (at, fault) = self.fault?;
        (self.world.now >= at).then_some(fault)
    }

    // 写出后才报错：这一键可能已经生效。
    fn written(&mut self) -> Result<(), String> {
        self.writes += 1;
        if self.fail_write == Some(self.writes - 1) {
            return Err("写入失败：串口超时".into());
        }
        Ok(())
    }

    // `from` 到 `until` 是否一直静音。
    fn silent(&self, from: u64, until: u64) -> bool {
        let mut parts = self.world.sounds.iter();
        parts.any(|&(start, end, what)| what == Sound::Silent && start <= from && end >= until)
    }

    fn release(&mut self) -> Result<(), String> {
        self.world.neutral();
        self.written()?;
        if self.stuck
            || self.stuck_from.is_some_and(|at| self.world.now >= at)
            || self.failed() == Some(Fault::Unplugged)
        {
            return Err("归中失败：串口已断开".into());
        }
        Ok(())
    }
}

fn millis(at: Duration) -> u64 {
    at.as_millis() as u64
}

impl Port for Virtual {
    fn now(&self) -> Duration {
        Duration::from_millis(self.world.now + self.pending.get())
    }

    fn check(&self) -> Result<(), String> {
        self.guard()
    }

    fn down(&mut self, key: Key) -> Result<(), String> {
        if key == Key::Home {
            let now = self.world.now;
            self.homes.push((now, self.world.game.scene(now)));
        }
        self.world.down(&key.to_string());
        self.written()
    }

    fn up(&mut self, key: Key) -> Result<(), String> {
        self.world.up(&key.to_string());
        self.written()
    }

    fn tilt(&mut self, y: u8) -> Result<(), String> {
        self.world.tilt(y);
        self.written()
    }

    fn neutral(&mut self) -> Result<(), String> {
        self.release()
    }

    fn wait_until(&mut self, at: Duration) -> Result<(), String> {
        self.guard()?;
        // 故障与停止一样当场打断等待。
        let until = self.fault.map_or(u64::MAX, |(at, _)| at);
        self.world.advance(millis(at).min(until));
        self.guard()
    }

    fn floor(&self) -> Result<Frame, String> {
        let (seq, captured) = self.world.latest();
        Ok(Frame {
            seq,
            captured_ms: captured.max(self.world.now),
        })
    }

    fn next_frame(&mut self, after: Frame, until: Duration) -> Result<Option<Frame>, String> {
        let until = millis(until);
        loop {
            self.guard()?;
            if self.world.now >= until {
                return Ok(None);
            }
            let (seq, captured) = self.world.latest();
            if seq <= after.seq || captured <= after.captured_ms {
                self.await_frame(until);
                continue;
            }
            self.basis = self.read();
            self.guard()?;
            if self.world.now >= until {
                return Ok(None);
            }
            return Ok(Some(self.basis));
        }
    }

    fn current_frame(&mut self, until: Duration) -> Result<Option<Frame>, String> {
        if let Some(scene) = self.on_recheck {
            self.world.game.show(self.world.latest().1, scene);
        }
        // 与网关一致：等满期限仍没有可解码的新画面，保留上一帧。
        if self.stats_freeze && self.shown() == Scene::Stats {
            self.world.advance(millis(until));
            self.guard()?;
            return Ok(None);
        }
        self.basis = self.read();
        self.guard()?;
        Ok((self.world.now < millis(until)).then_some(self.basis))
    }

    fn screen(&self) -> Result<Screen, String> {
        self.pending.set(self.pending.get() + self.judge_ms);
        Ok(self.page(false))
    }

    fn luma(&self) -> Result<LumaGrid, String> {
        self.pending.set(self.pending.get() + self.judge_ms);
        Ok(self.grid())
    }

    fn teachy_tv(&self) -> Result<bool, String> {
        Ok(self.shown() == Scene::Tv)
    }

    fn score(&self, label: &str) -> Result<i32, String> {
        // R.5：网关按该主机的清单载入模板，流程用到清单外的标签会在实机上中途失败。
        // 虚拟画面按 Switch 2 的名称登记。#46：流程要的必须是这台主机自己的标签。
        let console = Console::for_game(self.game);
        let common = LABELS
            .into_iter()
            .find(|name| system_label(console, name) == label);
        assert!(
            common.is_some()
                || ROUTES
                    .iter()
                    .any(|route| route.game == self.game && route.labels().contains(&label)),
            "{label} 未列入 {console:?} 的清单"
        );
        assert!(self.knows(label), "图库里没有 {label}，流程不应使用");
        if self.mute.contains(&label) {
            return Ok(0);
        }
        self.scores.set(self.scores.get() + 1);
        if self.fail_score == Some(self.scores.get() - 1) {
            return Err("识图失败：画面无法解码".into());
        }
        let label = common.unwrap_or(label);
        if label == "错误退出_NS2" && self.wrong_exit {
            let home = matches!(self.shown(), Scene::Home | Scene::HomeBuffer);
            return Ok(if home { 100 } else { 40 });
        }
        if label == "出闪"
            && self.mark_from.is_some_and(|at| self.reached(at))
            && self.shown() == Scene::Info
        {
            return Ok(100);
        }
        let label = match self.relabel {
            Some((from, to)) if label == to => from,
            Some((from, _)) if label == from => return Ok(0),
            _ => label,
        };
        Ok(self.world.game.score(self.shown(), label))
    }

    fn knows(&self, label: &str) -> bool {
        self.lacks != Some(label)
    }

    fn battle(&self) -> Result<Option<Battle>, String> {
        if self.unreadable {
            return Ok(None);
        }
        Ok(match self.shown() {
            _ if self.unread => None,
            // 物种 0 代表名称一直认不出来。
            Scene::Battle { species: 0, .. } => None,
            Scene::Battle { species, shiny } => Some(if shiny {
                Battle::Shiny(species)
            } else {
                Battle::Ordinary(species)
            }),
            _ => None,
        })
    }

    fn header(&self, _: u16) -> Result<Option<Header>, String> {
        let mon = self.world.game.mon();
        // 性格 255 代表信息页一直认不出来。
        let readable = self.shown() == Scene::Info && mon.nature != 255;
        if let Some((at, header)) = self.header_from
            && self.reached(at)
        {
            return Ok(readable.then_some(header));
        }
        Ok(readable.then_some(Header {
            nature: mon.nature,
            level: mon.level,
            gender: mon.gender,
        }))
    }

    // 与网关相同，六项都要落在该物种的取值范围内才算读出，停在第一项没读出来的地方。
    fn stats(&self, species: u16, header: Header) -> Result<Result<[u16; 6], Unread>, String> {
        let Some(items) = self.items() else {
            return Ok(Err(Unread::OtherPage));
        };
        let mut stats = [0; 6];
        for (item, read) in items.into_iter().enumerate() {
            let flaw = match read {
                Ok(value) => {
                    stats[item] = value;
                    outside(self.game, species, header, item, value)
                }
                Err(flaw) => Some(flaw),
            };
            if let Some(flaw) = flaw {
                return Ok(Err(Unread::Item(item, flaw)));
            }
        }
        Ok(Ok(stats))
    }

    fn stat_items(&self) -> Result<Option<StatItems>, String> {
        self.full_reads.borrow_mut().push(self.world.now);
        self.pending.set(self.pending.get() + self.full_ms);
        Ok(self.items())
    }

    // 与网关的开场观察相同：40 ms 采样一次，版权页稳定 100 ms 后等暗转，期间最多顺延 2700 ms。
    fn startup(&mut self, signal: Startup, within: Duration) -> Result<bool, String> {
        let mut deadline = self.world.now + millis(within);
        // 只记录请求；是否具备标题样本由流程判断。
        self.title_checks += usize::from(signal == Startup::Title);
        if signal == Startup::Copyright
            && let Some(seen) = self.copyright.pop_front()
        {
            self.world.advance(deadline);
            self.guard()?;
            return Ok(seen);
        }
        let mut last = Port::floor(self)?;
        let mut since = None;
        let mut fading = false;
        loop {
            self.guard()?;
            let now = self.world.now;
            if now >= deadline {
                return Ok(false);
            }
            let (seq, captured) = self.world.latest();
            if seq <= last.seq || captured.saturating_sub(last.captured_ms) < 40 {
                self.await_frame(deadline);
                continue;
            }
            self.basis = self.read();
            self.guard()?;
            if self.world.now >= deadline {
                return Ok(false);
            }
            last = self.basis;
            let expected = match signal {
                _ if fading => Scene::Black,
                Startup::Copyright => Scene::Copyright,
                Startup::Title => Scene::Title,
            };
            if self.shown() != expected {
                since = None;
                continue;
            }
            if fading {
                return Ok(true);
            }
            if last.captured_ms - *since.get_or_insert(last.captured_ms) < 100 {
                continue;
            }
            if signal == Startup::Title {
                return Ok(true);
            }
            fading = true;
            deadline = deadline.max(now + 2700);
        }
    }

    fn listen(&mut self, from: Duration, until: Duration) -> bool {
        if self.sound_lag.is_none() {
            return false;
        }
        self.window = Some((millis(from), millis(until)));
        self.muted = false;
        true
    }

    // 与网关一致：完整听到的音效随到随报，其余听完整段才下结论。丢过数据就不能断定没有出闪，
    // 但已经听到的仍然算数。声音不占用时钟，只比实际晚 `sound_lag` 得到结论。
    fn heard(&mut self) -> Listening {
        let (from, until) = self.window.expect("先开始监听");
        let lag = self.sound_lag.expect("没有选声音来源时不应查看结论");
        if self.sound_stuck {
            return Listening::Pending;
        }
        let sounds = &self.world.sounds;
        let lost = |from, until| {
            let mut parts = sounds.iter().filter(|part| part.2 == Sound::Lost);
            parts.any(|&(start, end, _)| start < until && end > from)
        };
        let shiny = sounds
            .iter()
            .filter(|&&(start, end, what)| {
                what == Sound::Shiny && start >= from && end <= until && !lost(start, end)
            })
            .map(|part| part.1)
            .min();
        // 断过的一段不用打分就知道没听清，只有听到才要等打分。
        let lag = if shiny.is_none() && lost(from, until) {
            0
        } else {
            lag
        };
        if self.world.now < until + lag {
            return match shiny {
                Some(end) if end + lag <= self.world.now => Listening::Shiny,
                // 断没断是采集线程当时就记下的，与打分快慢无关。
                _ if self.muted || lost(from, until.min(self.world.now)) => Listening::Lost,
                _ => Listening::Pending,
            };
        }
        let scored = |outcome, enhanced| {
            let score = |score| {
                Some(MatchScore {
                    score,
                    offset_seconds: 9.82,
                })
            };
            WindowEvaluation {
                outcome,
                seconds: Some((until - from) as f64 / 1000.0),
                peak: Some(0.5),
                original: score(0.63),
                enhanced: score(enhanced),
            }
        };
        Listening::Done(if shiny.is_some() {
            scored(SoundOutcome::Heard, 0.36)
        } else if lost(from, until) {
            WindowEvaluation::unclear("采集中断")
        } else if self.muted || self.silent(from, until) {
            WindowEvaluation::unclear("音频静音或音量过低")
        } else {
            scored(SoundOutcome::NotHeard, 0.11)
        })
    }

    // 与网关一致：到这一刻一直静音，并且录到的不比参考音效短，就认定得不出“没听到”。
    fn sound_lost(&mut self) -> bool {
        let progress = self.heard();
        let (from, now) = (self.window.unwrap().0, self.world.now);
        let enough = from + MIN_MATCH_POINTS as u64 * 1000 / u64::from(TARGET_SAMPLE_RATE);
        if progress == Listening::Pending && now >= enough && self.silent(from, now) {
            self.muted = true;
            return true;
        }
        progress.lost()
    }

    fn launch(&mut self, from_map: Option<&LearnOutcome>) -> Result<(), String> {
        self.basis = Frame {
            seq: 0,
            captured_ms: 0,
        };
        self.known = None;
        initialization::launch_for_measurement(self, from_map)
    }

    fn enter_round(&mut self, round: u64) -> Result<(), String> {
        self.round = round;
        Ok(())
    }

    fn save_frame(&mut self, name: &str) -> Result<(), String> {
        if self.unsaved == Some(name) {
            return Err("磁盘已满".into());
        }
        self.world.note(format!("截图 {name}"));
        self.world.spend(self.save_ms);
        Ok(())
    }

    fn store_round(&mut self, result: &Value) -> Result<&'static str, String> {
        let file = if self.mode == Mode::Verify && self.round > 1 {
            "verification.json"
        } else {
            "result.json"
        };
        if self.unsaved == Some(file) {
            return Err("磁盘已满".into());
        }
        self.world.note(format!("结果 {file} {result}"));
        self.stored = true;
        if let Some(scene) = self.after_store {
            self.world.game.show(self.world.now, scene);
        }
        Ok(file)
    }

    fn log(&mut self, event: Event<'_>) {
        self.world.spend(self.pending.take());
        match event {
            Event::State(text) | Event::Shiny(text) => self.world.note(format!("日志 {text}")),
            Event::Warning(text) => self.world.note(format!("警告 {text}")),
            Event::Search(_) => self.checks_left.set(self.stop_in_search),
            Event::Sound(result) => self.world.note(format!("日志 {}", result.describe())),
            Event::Lag(lag) => self.lags.push(lag),
            // 记下排在哪一条经过之后，用来核对它先于遇闪的结论。
            Event::Heard => self.heard_at.push(self.world.trace.len()),
            Event::Seen { .. } | Event::Timing(_) => {}
        }
    }
}

impl Device for Virtual {
    fn look(&self) -> Look {
        self.look
    }

    fn now_ms(&self) -> u64 {
        self.world.now
    }

    fn check(&self) -> Result<(), String> {
        self.guard()
    }

    fn observe(
        &mut self,
        after: u64,
        deadline: u64,
        home_only: bool,
    ) -> Result<Observation, String> {
        loop {
            self.remaining(deadline)?;
            let (seq, captured) = self.world.latest();
            if captured <= after || seq <= self.basis.seq {
                self.await_frame(deadline);
                continue;
            }
            self.basis = self.read();
            self.remaining(deadline)?;
            return Ok(Observation {
                seq: self.basis.seq,
                captured_ms: self.basis.captured_ms,
                screen: self.classify(home_only),
            });
        }
    }

    fn latest(&mut self, deadline: u64, home_only: bool) -> Result<Screen, String> {
        self.remaining(deadline)?;
        self.basis = self.read();
        self.remaining(deadline)?;
        Ok(self.classify(home_only))
    }

    fn luma(&self) -> Result<LumaGrid, String> {
        Ok(self.grid())
    }

    fn set_map(&mut self, map: LumaGrid) {
        self.known = Some(map);
    }

    fn agrees(&mut self, source: Screen, deadline: u64) -> Result<bool, String> {
        // 每次重开都从没有依据帧开始，先取一帧作依据再复核。
        if self.basis.seq == 0 {
            return Ok(false);
        }
        let before = self.shown();
        let basis = self.basis;
        let current = self.read();
        self.remaining(deadline)?;
        self.guard()?;
        self.basis = current;
        let same = match source {
            Screen::UnseenPage => !self.in_game(),
            Screen::InGame | Screen::Field | Screen::UnseenTitle => self.in_game(),
            _ => self.shown() == before,
        };
        self.basis = basis;
        Ok(same)
    }

    fn press(
        &mut self,
        source: Screen,
        key: initialization::Key,
        ms: u64,
        deadline: u64,
    ) -> Result<(), String> {
        use initialization::Key::*;
        initialization::confirm(self, source, deadline)?;
        self.world.down(match key {
            Home => "HOME",
            A => "A",
            B => "B",
            X => "X",
            Up if self.inspecting => "UP",
            Down if self.inspecting => "DOWN",
            Left if self.inspecting => "LEFT",
            Right if self.inspecting => "RIGHT",
            other => panic!("重开游戏不应按 {other:?}"),
        });
        self.guard()?;
        self.world.advance(self.world.now + ms);
        self.guard()
    }

    fn fail(&self, _: &str) {}

    fn neutral(&mut self) -> Result<(), String> {
        self.release()
    }

    fn log(&self, _: &str) {}
}

pub fn summary(case: &Case) -> PlanSummary {
    PlanSummary {
        game: "fr_nx2".into(),
        method: "All Wild Methods".into(),
        category: "Grass".into(),
        location: "Cerulean Cave 1F".into(),
        species_id: 42,
        seed: case.seed.into(),
        advances: case.advances,
        seed_mode: case.seed_mode,
        can_start: true,
        route_summary: String::new(),
    }
}

pub fn job(case: &Case) -> Job {
    Job {
        plan: Plan::new(&summary(case), &Default::default()).unwrap(),
        tsv: case.tsv,
        mode: [Mode::Single, Mode::Verify, Mode::Continuous]
            .into_iter()
            .find(|mode| mode.name() == case.mode)
            .unwrap(),
        record: case.record,
        debug: case.debug,
    }
}

/// 在虚拟设备上跑完一个场景。`edit` 可在开跑前改设备开销、停止时刻或时间表。
pub fn run(case: Case, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
    let job = job(&case);
    run_job(case, &job, edit)
}

/// 同 [`run`]，但由调用方给出方案，用来跑路线表以外的走法。
pub fn run_job(
    case: Case,
    job: &Job,
    edit: impl FnOnce(&mut Virtual),
) -> (Result<(), String>, Virtual) {
    let mut device = Virtual::new(World::new(case.setup, 5000), job.mode);
    device.game = job.plan.route().game;
    device.look = job.plan.route().look();
    edit(&mut device);
    let map = device.map;
    let result = Flow::new(&mut device, job, map).run();
    (result, device)
}

/// 从正在游戏的画面起，先做首轮检查再跑完整个流程，与正式启动相同。
pub fn run_from_home(
    case: Case,
    job: &Job,
    edit: impl FnOnce(&mut Virtual),
) -> (Result<(), String>, Virtual) {
    let mut device = Virtual::new(World::new(case.setup, 5000), job.mode);
    device.game = job.plan.route().game;
    device.look = job.plan.route().look();
    device.inspecting = true;
    edit(&mut device);
    let map = initialization::initialize(&mut device, job.plan.shortcut(), job.plan.mode);
    device.inspecting = false;
    let result = map.and_then(|map| Flow::new(&mut device, job, map).run());
    (result, device)
}
