//! 号码不符时的重开准备：关闭游戏，在主机设置里删除本轮刚建的存档，回到桌面。
//!
//! 珍钻有存档时没有“新游戏”选项，标题画面的组合键也只能读回备份，因此只能由主机删除。
//! 删除不可恢复。每次按 A 之前都先读出光标所在的一项，核对版本和用户名，认不准就停机。

use super::*;
use crate::opening::SaveOwner;

/// 一个方向上连续几下光标都没动，就认为到了尽头。须大于可能连续丢键的次数。
const END_TRIES: u32 = 8;
/// 光标至少停住多久才算到了尽头，单位毫秒。刚进“数据管理”时主机在统计容量，几秒内会漏掉多数按键。
const END_MS: u64 = 8_000;
/// 一列最多移动几次，两个方向合计。软件很多时列表会很长。
const MAX_STEPS: u32 = 300;
/// 移动光标后多久画面才稳定，单位毫秒。
const MOVED_MS: u64 = 250;

const DATA: &str = "数据管理";
const DELETE: &str = "删除保存数据";
const ALL: &str = "删除此软件的所有保存数据";

/// 主机自身的画面。游戏画面、桌面软件一栏和切换动画都是 `Other`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum System {
    /// 桌面，光标在下排圆形按钮上，附按钮名称。
    Button(String),
    /// 设置里的一列。`page` 为画面标题，`item` 为光标所在的一项，`rows` 为左侧整列文字。
    List {
        page: String,
        item: String,
        rows: String,
    },
    /// “删除后将无法复原。真的要删除吗？”，附光标所在的按钮。
    Confirm(String),
    /// “已删除保存数据。”
    Deleted,
    Other,
}

impl System {
    fn describe(&self) -> String {
        match self {
            Self::Button(name) => format!("桌面按钮「{name}」"),
            Self::List { page, item, .. } => format!("「{page}」的「{item}」"),
            Self::Confirm(item) => format!("删除确认「{item}」"),
            Self::Deleted => "已删除保存数据".into(),
            Self::Other => "无法识别的画面".into(),
        }
    }

    fn item(&self) -> Option<&str> {
        match self {
            Self::List { item, .. } | Self::Confirm(item) | Self::Button(item) => Some(item),
            _ => None,
        }
    }
}

/// 能看主机设置画面的主机。
pub(super) trait Shell: Console {
    fn system(&mut self) -> Result<System, WorkflowFailure>;
}

/// 归类主机画面，区域按 1280×720 标定。主机须为简体中文。
pub(super) fn recognize_system(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
) -> Result<System, WorkflowFailure> {
    let prompt = read(frame, ocr, scaled(frame, [380, 285, 520, 90]))?;
    if prompt.contains("已删除") {
        return Ok(System::Deleted);
    }
    let focus = focus_box(frame)?;
    let item = |[left, top, width, height]: [u32; 4]| {
        // 软件一栏较高，左侧是封面，封面上的字不能算进来。右侧是大小和头像。
        let inset = if height > 100 { 115 } else { 12 };
        let middle = top + height / 2;
        let end = (left + width - 12).min(left + 560);
        read_line(
            frame,
            ocr,
            [left + inset, middle - 22, end - left - inset, 44],
        )
    };
    if prompt.contains("真的要删除") {
        return Ok(match focus {
            Some(area) => System::Confirm(item(area)?),
            None => System::Other,
        });
    }
    let page = read_line(frame, ocr, [130, 24, 700, 56])?;
    if let Some(area) = focus {
        // “删除保存数据”页的标题更靠左，头两个字会被裁掉，因此只核对其余部分。
        if page.contains("设置") || page.contains("保存数据") || edition(&page).is_some() {
            return Ok(System::List {
                item: item(area)?,
                rows: if edition(&page).is_some() {
                    read(frame, ocr, scaled(frame, [92, 110, 560, 530]))?
                } else {
                    String::new()
                },
                page,
            });
        }
        return Ok(System::Other);
    }
    let name = read_line(frame, ocr, [100, 590, 1080, 38])?;
    Ok(if name.is_empty() {
        System::Other
    } else {
        System::Button(name)
    })
}

/// 光标是一圈随时间变亮变暗的青色方框。返回左、上、宽、高，按 1280×720。桌面的圆形光标不算。
fn focus_box(frame: &RawFrame) -> Result<Option<[u32; 4]>, WorkflowFailure> {
    let patch = Patch::new(frame, [40, 88, 1200, 556])?;
    let mut edges: Vec<(u32, u32, u32)> = vec![];
    for y in 90..642 {
        let (mut best, mut run) = ((0, 0), None);
        for x in (44..1236).step_by(4) {
            if teal(patch.at(x, y)) {
                let start = *run.get_or_insert(x);
                if x - start > best.1 - best.0 {
                    best = (start, x);
                }
            } else {
                run = None;
            }
        }
        if best.1 - best.0 >= 200 {
            edges.push((y, best.0, best.1));
        }
    }
    let (Some(&(top, left, right)), Some(&(bottom, ..))) = (edges.first(), edges.last()) else {
        return Ok(None);
    };
    Ok((bottom - top >= 40).then_some([left, top, right - left, bottom - top]))
}

/// 珍钻的哪个版本。两个版本可能同时有存档，不能混淆。
fn edition(title: &str) -> Option<bool> {
    match (
        title.contains("珍珠"),
        title.contains("晶灿") || title.contains("钻石"),
    ) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// 移动光标直到 `want`。先按 `there`，到尽头后折返一次。返回时连续两次读到该项。
fn seek(
    console: &mut impl Shell,
    (there, back): (Key, Key),
    what: &str,
    on: impl Fn(&System) -> bool,
    want: impl Fn(&str) -> bool,
) -> Result<System, WorkflowFailure> {
    let start = console.now_ms();
    let (mut key, mut turned, mut still, mut steps) = (there, false, 0, 0);
    let mut last: Option<System> = None;
    let mut moved_at = start;
    loop {
        let seen = console.system()?;
        if console.now_ms().saturating_sub(start) > STUCK_MS * 2 {
            return Err(halt(format!("找不到{what}，停在：{}", seen.describe())));
        }
        let Some(item) = seen.item().filter(|_| on(&seen)) else {
            // 画面还在切换，不按键。
            last = None;
            console.wait_ms(POLL_MS)?;
            continue;
        };
        let same = last.as_ref() == Some(&seen);
        if want(item) {
            if same {
                return Ok(seen);
            }
            last = Some(seen);
            console.wait_ms(SETTLE_MS)?;
            continue;
        }
        if same {
            still += 1;
        } else {
            (still, moved_at) = (0, console.now_ms());
        }
        if still >= END_TRIES && console.now_ms().saturating_sub(moved_at) >= END_MS {
            if turned {
                return Err(halt(format!("找不到{what}，停在：{}", seen.describe())));
            }
            (key, turned, still, moved_at) = (back, true, 0, console.now_ms());
        }
        steps += 1;
        if steps > MAX_STEPS {
            return Err(halt(format!("找不到{what}，停在：{}", seen.describe())));
        }
        last = Some(seen);
        console.press(key)?;
        console.wait_ms(MOVED_MS)?;
    }
}

/// 按 A 进入下一画面。只有画面仍与核对过的 `from` 完全相同才补按。
fn enter(
    console: &mut impl Shell,
    from: &System,
    what: &str,
    done: impl Fn(&System) -> bool,
) -> Result<(), WorkflowFailure> {
    let start = console.now_ms();
    console.press(Key::A)?;
    let (mut tries, mut pressed_at) = (1, console.now_ms());
    loop {
        console.wait_ms(POLL_MS)?;
        let seen = console.system()?;
        if done(&seen) {
            return Ok(());
        }
        let now = console.now_ms();
        if now.saturating_sub(start) > STUCK_MS {
            return Err(halt(format!("{what}没有打开，停在：{}", seen.describe())));
        }
        if seen == *from && tries < MAX_TRIES && now.saturating_sub(pressed_at) >= RETRY_MS {
            console.press(Key::A)?;
            tries += 1;
            pressed_at = console.now_ms();
        }
    }
}

/// SPEC-36：删除 `owner` 在本轮新建的存档，返回时停在桌面的珍钻上，没有软件运行。
/// 其他用户、另一版本的存档以及“删除所有保存数据”都不会被选中。
pub(super) fn wipe(console: &mut impl Shell, owner: &SaveOwner) -> Result<(), WorkflowFailure> {
    let game = edition(&owner.title).ok_or_else(|| halt("不能确定是哪个版本的存档，未删除"))?;
    if owner.user.is_empty() {
        return Err(halt("不能确定是哪个用户的存档，未删除"));
    }
    reload::close_game(console)?;
    console.say(format!("删除用户“{}”本轮的存档", owner.user));
    // 桌面软件一栏往下就是圆形按钮。
    let start = console.now_ms();
    while !matches!(console.system()?, System::Button(_)) {
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt("桌面光标移不到下排按钮"));
        }
        console.press(Key::Down)?;
        console.wait_ms(MOVED_MS)?;
    }
    let gear = seek(
        console,
        (Key::Right, Key::Left),
        "桌面的“设置”",
        |seen| matches!(seen, System::Button(_)),
        |name| name == "设置",
    )?;
    let settings =
        |seen: &System| matches!(seen, System::List { page, .. } if page.contains("设置"));
    enter(console, &gear, "设置", settings)?;
    seek(console, (Key::Down, Key::Up), DATA, settings, |item| {
        item == DATA
    })?;
    // 往右进入右侧一列，光标落在第一项。
    let start = console.now_ms();
    while matches!(&console.system()?, seen if !settings(seen) || seen.item() == Some(DATA)) {
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt("进不了“数据管理”"));
        }
        console.press(Key::Right)?;
        console.wait_ms(MOVED_MS)?;
    }
    let entry = seek(console, (Key::Down, Key::Up), DELETE, settings, |item| {
        item == DELETE
    })?;
    let titles =
        |seen: &System| matches!(seen, System::List { page, .. } if page.contains("保存数据"));
    enter(console, &entry, "删除保存数据", titles)?;
    let title = seek(
        console,
        (Key::Down, Key::Up),
        "珍钻的存档",
        titles,
        |item| edition(item) == Some(game),
    )?;
    let saves =
        |seen: &System| matches!(seen, System::List { page, .. } if edition(page) == Some(game));
    enter(console, &title, "珍钻的存档", saves)?;
    let target = format!("删除{}的保存数据", owner.user);
    let mine = seek(console, (Key::Down, Key::Up), &target, saves, |item| {
        item == target
    })?;
    // 名字里的符号读不出来，两个用户可能读成同名。整列都在画面上且只有一项相符才删。
    if !matches!(&mine, System::List { rows, .. } if rows.matches(&target).count() == 1 && rows.contains(ALL))
    {
        return Err(halt(format!(
            "不能确定哪一份是用户“{}”的存档，未删除",
            owner.user
        )));
    }
    let asked = |seen: &System| matches!(seen, System::Confirm(_));
    enter(console, &mine, "删除确认", asked)?;
    // 光标默认停在“退出”，红色按钮约 2 秒后才能选。
    let confirm = seek(console, (Key::Up, Key::Up), "删除按钮", asked, |item| {
        item == DELETE
    })?;
    enter(console, &confirm, "删除结果", |seen| {
        *seen == System::Deleted
    })?;
    console.say("本轮存档已删除".into());
    reload::close_game(console)
}

#[cfg(test)]
#[path = "wipe_tests.rs"]
mod tests;
