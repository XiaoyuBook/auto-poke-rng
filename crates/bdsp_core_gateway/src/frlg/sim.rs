//! 虚拟时钟上的火红叶绿设备，只供测试使用。真实的网关流程、总线和手柄端口照常运行，
//! 只把本线程的时间、画面来源和识图结论换成 `game.rs` 的虚拟游戏。
use super::{CoreGateway, startup::Signal};
use arbiter::CancelToken;
use ecs_runtime::{AdapterError, GamepadSink, ScriptInput};
use frlg_automation::{
    console::{Console, system_label},
    flow::{Battle, Flaw, Header, LABELS, Place, StatItems, Unread},
    initialization::Screen,
    map_reference::LumaGrid,
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
    time::{Duration, Instant},
};
use video_hub::{FrameHub, PixelFormat, PlaneLayout, RawFrame};

#[path = "../../../frlg_automation/tests/support/game.rs"]
pub(super) mod game;
use game::{Scene, World};

struct Sim {
    world: World,
    base: Instant,
    gateway: CoreGateway,
    generation: u64,
    cancel: CancelToken,
    published: u64,
    bytes: Arc<Vec<u8>>,
    /// 最近取出的一帧实际显示的画面，全部识图结论都来自它。
    shown: Scene,
    shown_at: u64,
    leave_page: bool,
}

thread_local! {
    static MENUS: RefCell<Option<Vec<Screen>>> = const { RefCell::new(None) };
    static SIM: RefCell<Option<Sim>> = const { RefCell::new(None) };
    static LACKS: Cell<Option<&'static str>> = const { Cell::new(None) };
    static WAITS: Cell<Option<(Instant, Duration)>> = const { Cell::new(None) };
}

/// 本线程的时钟只随等待前进，画面仍由用例自己发布并经过真实识图。离开作用域后恢复真实时钟。
///
/// R.4：识图和调度占用的真实时间不计入观察期限，机器繁忙时结论不变；一直等不到画面仍会按期限结束。
pub(super) struct WaitClock;

impl WaitClock {
    pub(super) fn start() -> Self {
        WAITS.set(Some((Instant::now(), Duration::ZERO)));
        Self
    }
}

impl Drop for WaitClock {
    fn drop(&mut self) {
        WAITS.set(None);
    }
}

fn pass_time(duration: Duration) -> bool {
    let Some((base, waited)) = WAITS.get() else {
        return false;
    };
    WAITS.set(Some((base, waited + duration)));
    true
}

fn with<T>(run: impl FnOnce(&mut Sim) -> T) -> Option<T> {
    SIM.with_borrow_mut(|sim| sim.as_mut().map(run))
}

/// 注入网关的毫秒时钟，与虚拟时刻一致。
pub(super) struct SimClock;

impl arbiter::Clock for SimClock {
    fn now_ms(&self) -> u64 {
        with(|sim| sim.world.now).unwrap_or_default()
    }
}

/// 在本线程启用虚拟游戏，返回后 [`finish`] 取回记录。
pub(super) fn start(gateway: &CoreGateway, cancel: &CancelToken, world: World) {
    let sim = Sim {
        world,
        base: Instant::now(),
        gateway: gateway.clone(),
        generation: gateway.frames.generation(),
        cancel: cancel.clone(),
        published: 0,
        bytes: Arc::new(vec![0; 1920 * 1080]),
        shown: Scene::Black,
        shown_at: 0,
        leave_page: false,
    };
    SIM.set(Some(sim));
    with(Sim::settle);
}

pub(super) fn finish() -> World {
    LACKS.set(None);
    SIM.take().expect("虚拟游戏已启用").world
}

impl Sim {
    // 时间推进后补发已可读的最新一帧，并把到点的停止写进真实的取消令牌。
    fn settle(&mut self) {
        let (seq, captured_at_ms) = self.world.latest();
        if seq > self.published {
            self.published = seq;
            self.gateway
                .frames
                .publish(Arc::new(RawFrame {
                    source_id: "虚拟游戏".into(),
                    frame_seq: seq,
                    frame_id: seq,
                    video_generation: self.generation,
                    captured_at_ms,
                    width: 1920,
                    height: 1080,
                    pixel_format: PixelFormat::Gray8,
                    planes: vec![PlaneLayout {
                        offset: 0,
                        stride: 1920,
                    }],
                    bytes: self.bytes.clone(),
                }))
                .unwrap();
        }
        if self.world.stopped() {
            let _ = self.cancel.cancel();
        }
    }
}

pub(super) fn now() -> Option<Instant> {
    with(|sim| sim.base + Duration::from_millis(sim.world.now))
        .or_else(|| WAITS.get().map(|(base, waited)| base + waited))
}

pub(super) fn uptime() -> Option<Duration> {
    with(|sim| Duration::from_millis(sim.world.now))
        .or_else(|| WAITS.get().map(|(_, waited)| waited))
}

/// 推进虚拟时间，未启用时返回 false。
pub(super) fn wait(duration: Duration) -> bool {
    with(|sim| {
        let to = sim.world.now + duration.as_millis() as u64;
        sim.world.advance(to);
        sim.settle();
    })
    .is_some()
        || pass_time(duration)
}

pub(super) fn wait_frame(budget: Duration) -> bool {
    with(|sim| {
        let to = sim.world.now + budget.as_millis() as u64;
        sim.world.advance(to.min(sim.world.next_frame()));
        sim.settle();
    })
    .is_some()
        || pass_time(budget)
}

/// 追加一条记录，未启用时返回 false。
pub(super) fn note(text: impl FnOnce() -> String) -> bool {
    with(|sim| {
        let text = text();
        if sim.leave_page && text.starts_with("结果 ") {
            sim.world.game.show(sim.world.now, Scene::Map);
        }
        sim.world.note(text);
    })
    .is_some()
}

/// 之后每轮结果写完时，画面随即离开能力页。
pub(super) fn leave_page_after_result() {
    with(|sim| sim.leave_page = true);
}

/// 取出一帧：占用识别时间，并以采集时刻的画面作为后续识图结论的来源。
pub(super) fn read(frame: &RawFrame) {
    with(|sim| {
        sim.world.spend(sim.world.read_ms);
        sim.settle();
        sim.shown = sim.world.game.scene(frame.captured_at_ms);
        sim.shown_at = frame.captured_at_ms;
    });
}

pub(super) fn same(basis: &RawFrame, current: &RawFrame) -> Option<bool> {
    with(|sim| {
        let game = &sim.world.game;
        game.scene(basis.captured_at_ms) == game.scene(current.captured_at_ms)
    })
}

pub(super) fn screen(home_only: bool) -> Option<Screen> {
    let screen = with(|sim| screen_of(sim.shown, home_only, sim.world.game.has_starter()))?;
    if matches!(screen, Screen::Menu(_) | Screen::Claimed(_)) {
        MENUS.with_borrow_mut(|menus| menus.iter_mut().for_each(|menus| menus.push(screen)));
    }
    Some(screen)
}

/// 从现在起记下识别到的每一个主菜单。
pub(super) fn record_menus() {
    MENUS.set(Some(Vec::new()));
}

/// 取出 [`record_menus`] 以来识别到的主菜单，并停止记录。
pub(super) fn menus() -> Vec<Screen> {
    MENUS.take().unwrap_or_default()
}

// `claimed` 表示没有图鉴但已经有宝可梦，主菜单是 6 行。
fn screen_of(scene: Scene, home_only: bool, claimed: bool) -> Screen {
    match scene {
        Scene::Home | Scene::HomeBuffer => Screen::Playing,
        Scene::Close => Screen::Close,
        Scene::Closed => Screen::Closed,
        Scene::User => Screen::User,
        Scene::Black => Screen::Unknown,
        _ if home_only => Screen::InGame,
        // #104：与真实识别和 `tests/support/device.rs` 一致，领取御三家前后的菜单分开返回。
        Scene::Menu(row) if claimed => Screen::Claimed(row),
        Scene::Menu(row) => Screen::Menu(row),
        Scene::Tv => Screen::TeachyTv,
        Scene::Title => Screen::Title,
        Scene::Continue => Screen::Continue,
        Scene::Recap => Screen::Recap,
        Scene::Stars => Screen::Intro,
        _ => Screen::Unknown,
    }
}

pub(super) fn luma() -> Option<LumaGrid> {
    with(|sim| sim.world.game.luma(sim.shown, sim.shown_at))
}

pub(super) fn tv() -> Option<bool> {
    with(|sim| sim.shown == Scene::Tv)
}

pub(super) fn startup(signal: Signal) -> Option<bool> {
    with(|sim| {
        sim.shown
            == match signal {
                Signal::Copyright => Scene::Copyright,
                Signal::Fade => Scene::Black,
                Signal::Title => Scene::Title,
            }
    })
}

pub(super) fn score(label: &str) -> Option<i32> {
    // 虚拟画面按 Switch 2 的名称登记，Switch 1 的系统标签先换算过来。
    let shared = LABELS
        .into_iter()
        .find(|name| system_label(Console::Switch, name) == label);
    with(|sim| sim.world.game.score(sim.shown, shared.unwrap_or(label)))
}

/// 本线程下一次虚拟游戏的图库里没有这张标签，到 [`finish`] 为止。
pub(super) fn lack(label: &'static str) {
    LACKS.set(Some(label));
}

/// 虚拟游戏里图库有没有这张标签，缺省都有。
pub(super) fn knows(label: &str) -> Option<bool> {
    with(|_| LACKS.get() != Some(label))
}

pub(super) fn battle() -> Option<Option<Battle>> {
    with(|sim| match sim.shown {
        Scene::Battle { species, shiny } => Some(if shiny {
            Battle::Shiny(species)
        } else {
            Battle::Ordinary(species)
        }),
        _ => None,
    })
}

pub(super) fn header() -> Option<Option<Header>> {
    with(|sim| {
        let mon = sim.world.game.mon();
        (sim.shown == Scene::Info).then_some(Header {
            nature: mon.nature,
            level: mon.level,
            gender: mon.gender,
        })
    })
}

pub(super) fn stats() -> Option<Result<[u16; 6], Unread>> {
    let items = stat_items()?;
    Some(items.ok_or(Unread::OtherPage).and_then(|items| {
        let mut stats = [0; 6];
        for (item, read) in items.into_iter().enumerate() {
            stats[item] = read.map_err(|flaw| Unread::Item(item, flaw))?;
        }
        Ok(stats)
    }))
}

pub(super) fn stat_items() -> Option<Option<StatItems>> {
    with(|sim| {
        let stats = sim.world.game.mon().stats;
        let dim = Flaw::Low {
            place: Place::Ones,
            best: 84,
        };
        (sim.shown == Scene::Stats).then(|| match stats {
            game::UNREADABLE => [Err(dim); 6],
            _ => stats.map(Ok),
        })
    })
}

/// 直接写入虚拟游戏的手柄。
#[derive(Default)]
pub(super) struct Pad {
    /// 接下来失败的归中次数。
    pub(super) failing: u32,
    /// 从该毫秒起伊机控已断开，归中写不出去。
    pub(super) gone: Option<u64>,
}

impl GamepadSink for Pad {
    fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
        with(|sim| {
            match input {
                ScriptInput::Button { key, pressed: true } => sim.world.down(key),
                ScriptInput::Button { key, .. } => sim.world.up(key),
                ScriptInput::Stick { x: 128, y, .. } => sim.world.tilt(*y),
                other => panic!("流程不横向推摇杆，不应出现 {other:?}"),
            }
            sim.settle();
        });
        Ok(())
    }

    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        with(|sim| {
            sim.world.neutral();
            sim.settle();
        });
        let now = with(|sim| sim.world.now).unwrap_or_default();
        let gone = self.gone.is_some_and(|at| now >= at);
        if gone || self.failing > 0 {
            self.failing = self.failing.saturating_sub(1);
            return Err(AdapterError {
                code: "SERIAL".into(),
                message: "串口已断开".into(),
            });
        }
        Ok(())
    }
}
