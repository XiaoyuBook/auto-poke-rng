//! 玫瑰公园石台的内置撞帧：放石板、进入神秘空间、走到宝可梦面前触发战斗。
//!
//! 节奏照搬 `玫瑰公园.txt`，只有结尾不同：脚本按固定次数停按，这里一直推上、连按 A，
//! 看见进入战斗的白屏才停。等待触发帧由流程在放石板之前完成，宝可梦面前不等待也不校正。

use crate::ports::{AutomationContext, WorkflowFailure};
use bdsp_actions::{
    controller_port::{ControllerError, StickPos, SwitchButton, SwitchReport, WriteCheck},
    video_hub::RawFrame,
    vision_ops::pixel::Rect,
};
use bdsp_config_store::configs::{HuntConfig, PARK};
use bdsp_ledger::StopCode;
use run_kit::timing::frame_image;

/// 不能在存档处用钓竿测种的定点：御三家还没有钓竿，艾姆利多和克雷色利亚会游走，
/// 达克莱伊和谢米在地下测种。
const NO_ROD: [u32; 7] = [387, 390, 393, 481, 488, 491, 492];
/// 画面没有进展多久就停机，单位毫秒。只在石台房间和神秘空间里计时，白屏加载不计。
const STUCK_MS: u64 = 60_000;
/// 白屏持续多久才算在加载战斗，单位毫秒。触发瞬间的一次闪白比这短。
const LOADING_MS: u64 = 500;
const POLL_MS: u64 = 50;

const NONE: u8 = 0;
const UP: u8 = 1;
const A: u8 = 2;
const B: u8 = 4;
const HOME: u8 = 8;

/// `玫瑰公园.txt` 自双按 HOME 起的手柄状态与保持毫秒数，到它松开摇杆之前。
/// 首尾相接即脚本的实际输出，`spec40_beats_match_the_script` 逐项核对。
#[rustfmt::skip]
pub(super) const BEATS: [(u8, u64); 144] = [
    (HOME, 96), (NONE, 36), (HOME, 126), (NONE, 101), (UP, 128), (UP | A, 105), (UP, 49),
    (UP | A, 87), (UP, 47), (UP | A, 83), (UP, 60), (UP | A, 88), (UP, 36), (UP | A, 98),
    (UP, 27), (UP | A, 92), (UP, 30), (UP | A, 90), (UP, 31), (UP | A, 99), (UP, 18),
    (UP | A, 86), (UP, 39), (UP | A, 91), (UP, 31), (UP | A, 81), (UP, 50), (UP | A, 86),
    (UP, 31), (UP | A, 86), (UP, 42), (UP | A, 84), (UP, 37), (UP | A, 98), (UP, 36),
    (UP | A, 237), (UP, 39), (UP | A, 121), (UP, 39), (UP | A, 237), (UP, 49), (UP | A, 106),
    (UP, 38), (UP | A, 109), (UP, 45), (UP | A, 99), (UP, 50), (UP | A, 260), (UP | A | B, 90),
    (UP | A, 49), (UP | A | B, 111), (UP | A, 34), (UP | A | B, 118), (UP | A, 9), (UP, 26),
    (UP | B, 424), (UP | A | B, 94), (UP | B, 61), (UP | A | B, 99), (UP | B, 57),
    (UP | A | B, 98), (UP | B, 52), (UP | A | B, 83), (UP | B, 69), (UP | A | B, 93),
    (UP | B, 59), (UP | A | B, 107), (UP | B, 87), (UP | A | B, 62), (UP | B, 66),
    (UP | A | B, 102), (UP | B, 77), (UP | A | B, 95), (UP | B, 71), (UP | A | B, 156),
    (UP | B, 1), (UP | A | B, 97), (UP | B, 71), (UP | A | B, 105), (UP | B, 78),
    (UP | A | B, 105), (UP | B, 72), (UP | A | B, 76), (UP | B, 150), (UP | A | B, 118),
    (UP | B, 78), (UP | A | B, 121), (UP | B, 92), (UP | A | B, 106), (UP | B, 57),
    (UP | A | B, 135), (UP | B, 107), (UP | A | B, 106), (UP | B, 49), (UP | A | B, 134),
    (UP | B, 98), (UP | A | B, 103), (UP | B, 66), (UP | A | B, 113), (UP | B, 90),
    (UP | A | B, 86), (UP | B, 62), (UP | A | B, 116), (UP | B, 97), (UP | A | B, 83),
    (UP | B, 78), (UP | A | B, 113), (UP | B, 103), (UP | A | B, 78), (UP | B, 69),
    (UP | A | B, 109), (UP | B, 92), (UP | A | B, 109), (UP | B, 75), (UP | A | B, 115),
    (UP | B, 78), (UP | A | B, 105), (UP | B, 80), (UP | A | B, 100), (UP | B, 75),
    (UP | A | B, 109), (UP | B, 70), (UP | A | B, 104), (UP | B, 75), (UP | A | B, 106),
    (UP | B, 95), (UP | A | B, 99), (UP | B, 85), (UP | A | B, 86), (UP | B, 83),
    (UP | A | B, 121), (UP | B, 97), (UP | A | B, 117), (UP | B, 56), (UP | A | B, 119),
    (UP | B, 73), (UP | A | B, 131), (UP | B, 69), (UP | A | B, 129), (UP | B, 82),
    (UP | A | B, 111), (UP | B, 64), (UP | A | B, 108), (UP | B, 194),
];
/// 脚本按完之后继续连按的一拍，取脚本结尾的平均节奏。
const MASH: [(u8, u64); 2] = [(UP | A | B, 105), (UP | B, 80)];

/// SPEC-40：石台宝可梦且没有选撞闪脚本时由程序撞帧。选了脚本但读不到时仍按缺脚本处理。
pub(crate) fn builtin(config: &HuntConfig) -> bool {
    parked(config) && unselected(config, "shiny")
}

/// SPEC-41：地面定点没有选测种脚本时由程序重开读档。选了脚本但读不到时仍按缺脚本处理。
pub fn builtin_seed(config: &HuntConfig) -> bool {
    grounded(config) && unselected(config, "seed")
}

/// SPEC-43：地面定点没有选过帧脚本，也没有启用过场时，由程序翻图鉴过帧。规则同 [`builtin_seed`]。
pub fn builtin_advance(config: &HuntConfig) -> bool {
    grounded(config)
        && unselected(config, "advance")
        && (config.transition_reserve == 0 || unselected(config, "transition"))
}

/// SPEC-42：石台宝可梦没有选反查脚本，且玩家开启了由程序反查。
pub fn builtin_reverse(config: &HuntConfig) -> bool {
    config.reverse_auto && parked(config) && unselected(config, "reverse")
}

pub(super) fn parked(config: &HuntConfig) -> bool {
    !config.starter_auto && PARK.contains(&config.target.species)
}

/// 能在存档处使用钓竿、让主角正对镜头的定点。
fn grounded(config: &HuntConfig) -> bool {
    !config.starter_auto && !NO_ROD.contains(&config.target.species)
}

fn unselected(config: &HuntConfig, slot: &str) -> bool {
    config
        .scripts
        .get(slot)
        .and_then(Option::as_ref)
        .is_none_or(|path| path.trim().is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene {
    /// 石台房间。
    Room,
    /// 放好石板后的白屏加载。
    Summoning,
    /// 神秘空间，宝可梦已在场。
    Space,
    /// 已触发战斗，不能再按键。
    Battle,
}

/// 只凭白屏先后认出走到哪一步。玩家和宝可梦的位置、朝向都不影响结论。
pub(super) struct Watch {
    scene: Scene,
    since: u64,
    white_since: Option<u64>,
}

impl Watch {
    pub(super) fn new(now: u64) -> Self {
        Self {
            scene: Scene::Room,
            since: now,
            white_since: None,
        }
    }

    /// 送入中间区域最暗一点的亮度和画面时刻（毫秒）。返回战斗画面是否已经加载出来。
    pub(super) fn see(&mut self, darkest: u8, at: u64) -> bool {
        // 渐变途中既不算白屏也不算画面出现，避免在临界亮度上来回跳。
        let (white, shown) = (darkest >= 225, darkest < 180);
        let next = match self.scene {
            Scene::Room if white => Scene::Summoning,
            Scene::Summoning if shown => Scene::Space,
            Scene::Space if white => Scene::Battle,
            same => same,
        };
        if next != self.scene {
            (self.scene, self.since) = (next, at);
        }
        if white {
            self.white_since.get_or_insert(at);
        }
        if !shown {
            return false;
        }
        let white = self.white_since.take();
        self.scene == Scene::Battle
            && white.is_some_and(|from| at.saturating_sub(from) >= LOADING_MS)
    }

    pub(super) fn triggered(&self) -> bool {
        self.scene == Scene::Battle
    }

    /// 卡住时的说明。加载快慢因主机而异，白屏期间不限时。
    fn stuck(&self, now: u64) -> Option<&'static str> {
        if self.white_since.is_some() || now.saturating_sub(self.since) < STUCK_MS {
            return None;
        }
        match self.scene {
            Scene::Room => Some("一分钟内没有放好石板，请确认人物正对石台且持有对应的石板"),
            Scene::Space => Some("进入神秘空间一分钟仍未触发战斗，请核对当前画面"),
            Scene::Summoning | Scene::Battle => None,
        }
    }
}

fn report(state: u8) -> SwitchReport {
    let mut report = SwitchReport::NEUTRAL;
    for (bit, button) in [
        (A, SwitchButton::A),
        (B, SwitchButton::B),
        (HOME, SwitchButton::Home),
    ] {
        if state & bit != 0 {
            report.buttons.push(button);
        }
    }
    if state & UP != 0 {
        report.left_stick = StickPos { x: 128, y: 0 };
    }
    report
}

/// 画面中间区域取 5×5 个点，返回其中最暗的通道值。
pub(super) fn darkest(frame: &RawFrame) -> Result<u8, WorkflowFailure> {
    let image = frame_image(frame)?;
    let mut lowest = u8::MAX;
    for row in 1..=5 {
        for column in 1..=5 {
            // 取偶数坐标的 2×2 小块，YUY2 与 NV12 的色度才能对齐。
            let point = Rect {
                x: (frame.width * (column + 1) / 8) & !1,
                y: (frame.height * (row + 1) / 8) & !1,
                width: 2,
                height: 2,
            };
            let pixels = image.crop_rgba(point).map_err(WorkflowFailure::script)?;
            for pixel in pixels.bytes().chunks_exact(4) {
                lowest = pixel[..3].iter().copied().fold(lowest, u8::min);
            }
        }
    }
    Ok(lowest)
}

/// SPEC-40：从双按 HOME 起按到触发战斗，战斗画面加载出来后返回。
/// `zoomed` 为画面可能仍放大，此时才双按 HOME，否则同样长的时间不按键。
/// `before` 在取得手柄前后各复核一次触发帧，`first` 由串口线程在写出首键前执行，
/// 任一未通过都不落键并返回 `MissedTrigger`。返回时手柄已归中。
pub(super) fn run(
    ctx: &AutomationContext<'_>,
    zoomed: bool,
    before: &mut dyn FnMut() -> Result<(), WorkflowFailure>,
    first: Option<WriteCheck>,
    stop_hit: &arbiter::CancelToken,
) -> Result<(), WorkflowFailure> {
    before()?;
    let lease = ctx.lease()?;
    let result = (|| {
        before()?;
        let mut first = first;
        let mut watch = Watch::new(ctx.clock.now_ms());
        let mut loaded = false;
        let mut beats = BEATS
            .iter()
            .chain(MASH.iter().cycle())
            .scan(0, |due, &(state, hold)| {
                *due += hold;
                // 已经退出放大时这段空着等，推上和按 A 的时刻不变，delay 才与脚本通用。
                let state = if zoomed { state } else { state & !HOME };
                Some((state, *due))
            });
        let started = ctx.clock.now_ms();
        while !watch.triggered() && !stop_hit.is_cancelled() {
            let (state, due) = beats.next().expect("连按没有尽头");
            ctx.check()?;
            let sent = match first.take() {
                Some(check) => lease.send_report_checked(report(state), check),
                None => lease.send_report(report(state)),
            };
            match sent {
                Err(ControllerError::Withheld) => {
                    return Err(WorkflowFailure::new(
                        StopCode::MissedTrigger,
                        "撞帧首键写出前已错过触发帧",
                    ));
                }
                sent => sent?,
            }
            // 每拍对齐起点计时，写串口的耗时不会逐拍累积。
            loop {
                loaded = look(ctx, &mut watch)?;
                let left = (started + due).saturating_sub(ctx.clock.now_ms());
                if left == 0 || watch.triggered() || stop_hit.is_cancelled() {
                    break;
                }
                ctx.wait_ms(left.min(POLL_MS))?;
            }
        }
        // SPEC-11/40：对话间隔用来判闪，触发后立即松手，多按会跳过对话。
        lease.send_report(SwitchReport::NEUTRAL)?;
        // 战斗加载慢的主机不能提前开始计首段对话的期限，等画面出来再返回。
        while !loaded && !stop_hit.is_cancelled() {
            if watch.white_since.is_none()
                && ctx.clock.now_ms().saturating_sub(watch.since) >= STUCK_MS
            {
                break;
            }
            ctx.wait_ms(POLL_MS)?;
            loaded = look(ctx, &mut watch)?;
        }
        Ok(())
    })();
    // 失败时摇杆可能还推着，须先归中才能交还。错过触发帧时没有落键，保持零报文。
    if result
        .as_ref()
        .is_err_and(|error| error.code != StopCode::MissedTrigger)
    {
        let _ = lease.send_report(SwitchReport::NEUTRAL);
    }
    let released = lease.release_neutral();
    ctx.check()?;
    result?;
    released?;
    Ok(())
}

fn look(ctx: &AutomationContext<'_>, watch: &mut Watch) -> Result<bool, WorkflowFailure> {
    let frame = ctx.frame_hub.latest(ctx.expected_video_gen)?;
    let loaded = watch.see(darkest(&frame)?, frame.captured_at_ms);
    match watch.stuck(ctx.clock.now_ms()) {
        Some(reason) => Err(WorkflowFailure::script(reason)),
        None => Ok(loaded),
    }
}
