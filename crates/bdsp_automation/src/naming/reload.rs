//! 御三家每轮的起点与反查：读回湖口存档、推进到可以测种的对话，战斗后打开训练家笔记。

use super::*;
use crate::opening::is_bdsp;

/// 从湖口走进湖里到测种那句之前的对话，各取一段文字。漏列只会少按。
const LAKE: [&str; 12] = [
    "到湖边了",
    "怎么了",
    "博士那边",
    "是我多心了",
    "总觉得有些地方",
    "光是看到这湖",
    "我们回去吧",
    "博士您4年",
    "还是觉得",
    "适合做研究",
    "请让一下路",
    "让我们过一下",
];
/// 停在这一句测种。劲敌正对镜头，测的是劲敌的眨眼，主角侧身只露出一点眼睛。
const START: &str = "怎么回事刚才那两人";
/// 按 HOME 或关闭软件后多久仍没有变化才重按，单位毫秒。
const HOME_MS: u64 = 4_000;
/// 关闭软件的确认框弹出、软件关闭各需多久，单位毫秒。
const PROMPT_MS: u64 = 800;
/// 启动游戏后至少多久才可能读完存档，单位毫秒。此前只按 A，不试开菜单。
const LOAD_MS: u64 = 15_000;
/// 两次按 HOME 的间隔，单位毫秒。
const ZOOM_GAP_MS: u64 = 90;

/// SPEC-37：关闭游戏后重开，读回湖口存档，走进湖里，停在测种的一句，再放大画面。
/// 桌面光标须停在珍钻上，刚关闭的软件即在光标处。
pub(super) fn reload(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    close_game(console)?;
    console.say("重新打开游戏".into());
    console.press(Key::A)?;
    enter_save(console)?;
    console.say("进入湖畔".into());
    story::enter_lake(console)?;
    to_start(console)?;
    // 主机的放大功能记得上次的位置，与测种模板一致。
    console.press(Key::Home)?;
    console.wait_ms(ZOOM_GAP_MS)?;
    console.press(Key::Home)
}

/// 回到桌面并关闭运行中的游戏，返回时光标停在珍钻上。
pub(super) fn close_game(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let start = console.now_ms();
    let mut home_at = None;
    loop {
        let screen = console.desktop()?;
        let now = console.now_ms();
        match screen {
            Screen::Home(title) if is_bdsp(&title) => return Ok(()),
            // 标题偶尔读不全，多看几次再停机。
            Screen::Home(title) if now - start > STUCK_MS / 4 => {
                return Err(halt(format!("桌面光标在“{title}”上，不是珍钻")));
            }
            Screen::Home(_) => {}
            // 没按到 X 时，A 会回到游戏，下一次循环重新按 HOME。
            Screen::Running => {
                console.press(Key::X)?;
                console.wait_ms(PROMPT_MS)?;
                console.press(Key::A)?;
                console.wait_ms(PROMPT_MS)?;
                home_at = None;
            }
            _ if home_at.is_none_or(|at| now.saturating_sub(at) >= HOME_MS) => {
                console.press(Key::Home)?;
                home_at = Some(console.now_ms());
            }
            _ => {}
        }
        if now.saturating_sub(start) > STUCK_MS {
            return Err(halt("回不到桌面"));
        }
        console.wait_ms(POLL_MS)?;
    }
}

/// 选用户、标题画面和读档都只需要按 A。能打开菜单就说明已经读回存档。
fn enter_save(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let start = console.now_ms();
    loop {
        for _ in 0..HURRY {
            console.press(Key::A)?;
            console.wait_ms(GAP_MS)?;
        }
        let spent = console.now_ms().saturating_sub(start);
        if spent > STUCK_MS * 2 {
            return Err(halt("读不回湖口的存档"));
        }
        if spent < LOAD_MS || console.look()? != Scene::Other {
            continue;
        }
        console.press(Key::X)?;
        // 菜单出来之前不能再按 A，否则会选中菜单里的项目。
        console.wait_ms(FREE_MS)?;
        if story::menu(&console.look()?) {
            return story::close_menu(console);
        }
    }
}

/// 推进到测种的一句并停住。剩几句最多按几下，因此不会越过。
fn to_start(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let mut pacer = Pacer::default();
    let mut progressed_at = console.now_ms();
    loop {
        let seen_at = console.now_ms();
        let scene = console.look()?;
        if let Scene::Dialog { text, .. } = &scene {
            if text.contains("怎么回事") && text.contains("那两人") {
                console.say("已到测种的对话".into());
                return Ok(());
            }
            let reached = pacer.reached;
            // 停止句可能刚显示出开头，此时按键会正好落在整句之后。“怎么了”与它的开头只差一字，
            // 因此先认已知的各句。
            let known = LAKE.iter().any(|page| text.contains(page));
            let count = if !known && text.chars().count() >= 2 && begins_with(START, text) {
                0
            } else {
                pacer.allowed(&LAKE, text, seen_at)
            };
            if pacer.reached > reached {
                progressed_at = seen_at;
            }
            for _ in 0..count {
                console.press(Key::A)?;
                pacer.sent(console.now_ms());
                console.wait_ms(GAP_MS)?;
            }
        }
        if console.now_ms().saturating_sub(progressed_at) > STUCK_MS {
            return Err(halt(format!(
                "等不到测种的对话，停在：{}",
                scene.describe()
            )));
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// SPEC-37：未出闪时打完战斗，打开刚得到的宝可梦的训练家笔记，供反查。
pub(super) fn open_notes(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    story::battle(console)?;
    story::view_id(console)?;
    press_until(
        console,
        (Key::Right, MOVE_RETRY_MS),
        "翻到训练家笔记",
        |scene| matches!(scene, Scene::Summary { .. }),
        |scene| *scene == Scene::Notes,
    )
    .map(|_| ())
}

#[cfg(test)]
#[path = "reload_tests.rs"]
mod tests;
