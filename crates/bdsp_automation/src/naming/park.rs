//! 地面定点每轮的起点：重开游戏、读回目标附近的存档，停在可以测种的一句对话。

use super::*;
use crate::opening::is_bdsp;

/// 黑屏期间两次按 A 跳过片头的间隔，单位毫秒。
const SKIP_MS: u64 = 1_000;
/// 标题画面淡入时按键无效，认出后先等一会儿，单位毫秒。
const TITLE_MS: u64 = 1_500;
/// 桌面、选用户与标题上，按 A 后多久没有反应才补按，单位毫秒。
const AGAIN_MS: u64 = 4_000;
/// 快捷道具圈弹出、收起或对话翻页所需的时间，单位毫秒。
const TURN_MS: u64 = 1_500;
/// 黑屏多久提醒一次玩家，单位毫秒。只提醒，不停机。
const SLOW_MS: u64 = 600_000;
/// 连续几次回到桌面就停机。
const MAX_CRASHES: u32 = 3;
/// 两次按 HOME 的间隔，单位毫秒。
const ZOOM_GAP_MS: u64 = 90;

/// 重开和读档时看到的画面。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum View {
    /// 近乎全黑：启动、片头字幕或读档。
    Dark,
    /// 游戏标题。
    Title,
    /// 快捷道具圈。
    Items,
    /// 其余归类与桌面相同，认不出为 `Screen::Unknown`。
    Other(Screen),
}

/// 能看重开画面的主机。
pub(super) trait Stage: Console {
    fn view(&mut self) -> Result<View, WorkflowFailure>;
    /// 提醒玩家，不影响流程。
    fn warn(&mut self, text: String);
}

/// 归类一帧，区域按 1280×720 标定。黑屏最常见，不做文字识别，因此看得最勤。
pub(super) fn recognize_view(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
) -> Result<View, WorkflowFailure> {
    let grid = story::luma_grid(frame)?;
    // 片头字幕的平均亮度不超过 7，标题淡入淡出时高于 20。
    if grid.iter().map(|&luma| u32::from(luma)).sum::<u32>() < 14 * grid.len() as u32 {
        return Ok(View::Dark);
    }
    if items_shown(frame)? {
        return Ok(View::Items);
    }
    let screen = recognize_screen(frame, ocr)?;
    if screen == Screen::Unknown {
        let title = read(frame, ocr, scaled(frame, [250, 130, 820, 460]))?;
        if ["宝可梦", "明亮", "珍珠", "晶灿", "钻石"]
            .iter()
            .any(|word| title.contains(word))
        {
            return Ok(View::Title);
        }
    }
    Ok(View::Other(screen))
}

/// 四格道具各有一圈边框，框内四角是同一种浅灰：有道具为近白，空格稍暗。
fn items_shown(frame: &RawFrame) -> Result<bool, WorkflowFailure> {
    let patch = Patch::new(frame, [380, 40, 520, 520])?;
    let plain = |x, y| {
        let [r, g, b, _] = patch.at(x, y);
        let (low, high) = (r.min(g).min(b), r.max(g).max(b));
        low >= 195 && high - low <= 12
    };
    let edge = |x, y| {
        let [r, g, b, _] = patch.at(x, y);
        r < 160 && g < 160 && b < 215
    };
    Ok([(640, 120), (460, 300), (820, 300), (640, 480)]
        .iter()
        .all(|&(x, y)| {
            [(-60i32, -60i32), (60, -60), (-60, 60), (60, 60)]
                .iter()
                .all(|&(dx, dy)| plain((x + dx) as u32, (y + dy) as u32))
                && edge(x as u32, (y - 74) as u32)
                && edge(x as u32, (y + 74) as u32)
        }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// 桌面与选用户。
    Desk,
    /// 启动与片头，黑屏时按 A 跳过。
    Intro,
    /// 见过亮的画面，此后只有标题上可以按 A。
    Entered,
}

/// SPEC-41：关闭游戏后重开，读回目标附近的存档，用钓竿让主角转身正对镜头，再放大画面。
/// `rod` 是钓竿在快捷道具里的方向。桌面光标须停在珍钻上。
pub(super) fn reload(console: &mut impl Stage, rod: Key) -> Result<(), WorkflowFailure> {
    reload::close_game(console)?;
    console.say("重新打开游戏".into());
    face_camera(console, rod, Step::Desk)?;
    zoom(console)
}

/// 打开放大。双按 HOME 也是关闭手势，只能在没有放大时调用。
pub(super) fn zoom(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    // 主机的放大功能记得上次的位置，与测种模板一致。
    console.press(Key::Home)?;
    console.wait_ms(ZOOM_GAP_MS)?;
    console.press(Key::Home)
}

/// 从 `step` 走到“这种东西是要看场合来用的啊！”，停在这一句。
/// 从 `Entered` 开始时须能走动，菜单和对话都已关闭。
pub(super) fn face_camera(
    console: &mut impl Stage,
    rod: Key,
    mut step: Step,
) -> Result<(), WorkflowFailure> {
    let mut crashes = 0;
    // 上次按键、上次看到黑屏或新进展、标题出现的时刻。
    let (mut pressed_at, mut moved_at) = (None::<u64>, console.now_ms());
    let mut title_at = None;
    let mut dark_at = None;
    let mut last = None;
    loop {
        let seen_at = console.now_ms();
        let view = console.view()?;
        let quiet = pressed_at.map_or(u64::MAX, |at| seen_at.saturating_sub(at));
        if view != View::Title {
            title_at = None;
        }
        if view == View::Dark {
            // 加载快慢因主机而异，几分钟打不开也属正常，黑屏期间不判断卡住。
            moved_at = console.now_ms();
            let since = *dark_at.get_or_insert(seen_at);
            if seen_at.saturating_sub(since) >= SLOW_MS {
                console.warn("画面已黑屏 10 分钟，仍在等待游戏加载，请留意主机".into());
                dark_at = Some(seen_at);
            }
            if step == Step::Desk {
                step = Step::Intro;
            }
        } else {
            dark_at = None;
        }
        let key = match &view {
            View::Dark if step == Step::Intro && quiet >= SKIP_MS => Some(Key::A),
            View::Dark => None,
            View::Title => {
                step = Step::Entered;
                let since = *title_at.get_or_insert(seen_at);
                let ready = seen_at.saturating_sub(since) >= TITLE_MS;
                if ready {
                    // 没按到时隔 `AGAIN_MS` 再补按。
                    title_at = Some(seen_at + AGAIN_MS - TITLE_MS);
                }
                ready.then_some(Key::A)
            }
            View::Other(Screen::Home(title)) if is_bdsp(title) => {
                // 打开后又回到桌面，说明游戏自己退出了。
                if step != Step::Desk {
                    step = Step::Desk;
                    crashes += 1;
                    if crashes >= MAX_CRASHES {
                        return Err(halt(format!("游戏连续 {MAX_CRASHES} 次自行退出")));
                    }
                    console.warn("游戏自行退出，重新打开".into());
                }
                (quiet >= AGAIN_MS).then_some(Key::A)
            }
            View::Other(Screen::SelectUser(_)) if step == Step::Desk => {
                (quiet >= TURN_MS).then_some(Key::A)
            }
            View::Items if step == Step::Entered && quiet >= TURN_MS => Some(rod),
            View::Other(Screen::Dialog(text)) => {
                if text.contains("场合") {
                    console.say("主角已正对镜头，停在测种的位置".into());
                    return Ok(());
                }
                // 第一句显示完整才翻页。第二句开头也有“这种东西”，不能当成第一句，再按就关掉了。
                (text.contains("博士") && text.contains("东西") && quiet >= TURN_MS)
                    .then_some(Key::A)
            }
            // SPEC-41：读档后绝不按 A，否则会放上石板或触发战斗。看见道具圈才按方向，否则主角会走动。
            View::Other(Screen::Unknown) if step == Step::Entered && quiet >= TURN_MS * 2 => {
                Some(Key::Plus)
            }
            _ => None,
        };
        if step == Step::Intro && !matches!(view, View::Dark) {
            // 片头全是黑底，亮起来的只可能是标题或读完档的画面。
            step = Step::Entered;
        }
        let kind = std::mem::discriminant(&view);
        // 道具圈反复开合不算进展，否则钓竿方向填错时永远不会停机。
        let idle = matches!(view, View::Items | View::Other(Screen::Unknown));
        if last.replace(kind) != Some(kind) && !idle {
            moved_at = console.now_ms();
        }
        if let Some(key) = key {
            console.press(key)?;
            pressed_at = Some(console.now_ms());
        }
        if console.now_ms().saturating_sub(moved_at) > STUCK_MS {
            return Err(halt(match step {
                Step::Entered => {
                    "没有等到使用钓竿的提示。请核对存档处能使用钓竿，且玩家存档里的钓竿方向与快捷道具一致"
                }
                _ => "打不开游戏。请核对桌面光标停在珍钻上",
            }));
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

#[cfg(test)]
#[path = "park_tests.rs"]
mod tests;
