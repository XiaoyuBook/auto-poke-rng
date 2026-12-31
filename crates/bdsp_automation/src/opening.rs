//! 内置开局：从 Switch 桌面打开珍钻，推进到可测小卡比兽 Seed 的对话并停住。
//!
//! 启动游戏后连按 A，直到看见博士的对话。之后句子次序固定，每次最多连按剩余的句数，
//! 按键丢失只会少走，不会越过停止句。画面识别与推进流程分开，
//! 流程只通过 [`Console`] 看画面、按键和等待，离线回放可替换整台主机。

use bdsp_actions::{
    controller_port::{ControllerLease, HatDir, SwitchButton, SwitchReport},
    timing::find_bdsp_dialog_box,
    video_hub::RawFrame,
    vision_ops::{
        ocr::{OcrConstraint, OcrEngine, OcrError, OcrPath},
        pixel::Rect,
    },
};
use bdsp_ledger::{Phase, RoundKey};
use run_kit::timing::{ActionError, FrameCursor, frame_image};

use crate::ports::{AutomationContext, AutomationLogLevel, WorkflowFailure};

/// 连续多久没有新的可推进画面就停机，单位毫秒。慢主机读卡加语言页最长约两分钟，留足一倍以上。
const STUCK_MS: u64 = 300_000;
/// 同一画面最多按几次。按满后只等画面变化，由 `STUCK_MS` 收尾。
const MAX_TRIES: u32 = 6;
/// 桌面补按前的最短等待，单位毫秒。
const RETRY_MS: u64 = 4_000;
/// 设备反应时间的学习上限，单位毫秒。读卡时间不代表按键反应，不能拉长后续补按。
const REACTION_CAP_MS: u64 = 5_000;
const POLL_MS: u64 = 250;
const AFTER_PRESS_MS: u64 = 400;
const SETTLE_MS: u64 = 500;
/// 连按时两下之间的间隔，单位毫秒。
const GAP_MS: u64 = 100;
/// 按键后多久才一定显示在画面上，单位毫秒。含最多约 1 秒的采集滞后和换页动画。
const SHOWN_MS: u64 = 1_500;
/// 对话里看一次画面最多连按几下。
const BURST: u32 = 4;
/// 不在对话表里的一句停住多久才按一下，单位毫秒。逐字显示时会先读到半句。
const ODD_MS: u64 = 3_000;
/// 启动游戏后，每看一次画面连按几下 A。
const MASH: u32 = 2;
const HOLD_MS: u64 = 100;
/// 按 A 打开珍钻后，最多等多久读用户名，单位毫秒。期间不连按，免得越过选择用户的画面。
const USER_MS: u64 = 4_000;
/// 桌面最多右移几格寻找珍钻。桌面一行至多 12 个软件，另有“全部软件”。
const MAX_MOVES: u32 = 30;

/// 停止句，去掉标点。
const GOAL: &str = "好了差不多该聊聊你的事了";

/// 停止句之前的对话，按次序各取一段文字。最后一句分两次显示，只算一次，宁可少按。
const TALK: [&str; 9] = [
    "来了啊",
    "欢迎来到",
    "叫山梨",
    "宝可梦博士",
    "这个世界",
    "人类和宝可梦",
    "一起玩耍",
    "有些人",
    "更清楚",
];

/// 桌面上选中的软件是否为珍钻。
pub(crate) fn is_bdsp(title: &str) -> bool {
    ["珍珠", "晶灿", "钻石"]
        .iter()
        .any(|name| title.contains(name))
}

/// 开局进入的用户与软件。能走到博士的对话，说明该用户此前没有存档，之后的存档都是本次运行写下的。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SaveOwner {
    pub(crate) user: String,
    pub(crate) title: String,
}

/// 按固定次序的对话连按，保证不越过最后的停止句。每按一下至多前进一句，因此按键数不超过
/// 剩余句数就不会过头。刚按过的几下可能还没显示出来，要先从剩余句数里扣掉。
#[derive(Default)]
pub(crate) struct Pacer {
    /// 最近几次按键的时刻，单位毫秒。
    sent: Vec<u64>,
    /// 不认识的一句和它出现的时刻。
    odd: Option<(String, u64)>,
    /// 已经看到第几句。
    pub(crate) reached: Option<usize>,
}

impl Pacer {
    /// 画面在 `seen_at` 显示 `text` 时，此刻可以连按几下。`pages` 是停止句之前的各句。
    pub(crate) fn allowed(&mut self, pages: &[&str], text: &str, seen_at: u64) -> u32 {
        self.sent.retain(|at| at + SHOWN_MS > seen_at);
        let recent = self.sent.len();
        let Some(at) = pages.iter().position(|part| text.contains(part)) else {
            let since = match &self.odd {
                Some((old, since)) if old == text => *since,
                _ => {
                    self.odd = Some((text.into(), seen_at));
                    seen_at
                }
            };
            return u32::from(recent == 0 && seen_at.saturating_sub(since) >= ODD_MS);
        };
        self.odd = None;
        self.reached = self.reached.max(Some(at));
        ((pages.len() - at).saturating_sub(recent) as u32).min(BURST)
    }

    pub(crate) fn sent(&mut self, at: u64) {
        self.sent.push(at);
    }
}

/// 一帧画面的归类。认不出的加载、动画和其他界面都是 `Unknown`，流程只等待，不按键。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// 桌面，光标在软件上且没有软件运行。附当前软件标题。
    Home(String),
    /// 桌面，但已有软件在运行，或正询问是否关闭它。
    Running,
    /// 选择用户，附光标所在的用户名，读不出为空。
    SelectUser(String),
    SelectLanguage,
    /// “用选择的这个语言开始游戏吗？”，且“是／否”已经弹出。
    ConfirmLanguage,
    /// 博士的对话，附已去掉标点的文字。
    Dialog(String),
    Unknown,
}

impl Screen {
    /// 开局先后次序。流程只向前走，上一步残留的画面不再响应。
    fn stage(&self) -> u8 {
        match self {
            Self::Unknown | Self::Running => 0,
            Self::Home(_) => 1,
            Self::SelectUser(_) => 2,
            Self::SelectLanguage => 3,
            Self::ConfirmLanguage => 4,
            Self::Dialog(_) => 5,
        }
    }

    /// 是否停在“好了，差不多该聊聊你的事了！”。任一片段读出即算，漏字时宁可早停。
    fn is_goal(&self) -> bool {
        matches!(self, Self::Dialog(text)
            if ["差不多", "聊聊你", "你的事"].iter().any(|part| text.contains(part)))
    }

    /// 是否只显示出停止句的开头。打字停顿时按键可能正好落在整句显示之后，越过停止句。
    fn may_become_goal(&self) -> bool {
        matches!(self, Self::Dialog(text) if begins_with(GOAL, text))
    }

    fn describe(&self) -> String {
        match self {
            Self::Home(title) if title.is_empty() => "桌面".into(),
            Self::Home(title) => format!("桌面「{title}」"),
            Self::Running => "桌面，已有软件在运行".into(),
            Self::SelectUser(name) => format!("选择用户「{name}」"),
            Self::SelectLanguage => "选择语言".into(),
            Self::ConfirmLanguage => "确认语言".into(),
            Self::Dialog(text) => format!("对话「{text}」"),
            Self::Unknown => "无法识别的画面".into(),
        }
    }
}

/// 两段文字是否只差读错的字：至多一处，长句放宽到四分之一。误判为相同只会多等几秒。
pub(crate) fn alike(a: &str, b: &str) -> bool {
    let longest = a.chars().count().max(b.chars().count());
    edit_distance(a, b) <= (longest / 4).max(1)
}

/// `part` 是否为 `text` 的开头，允许读错字。
pub(crate) fn begins_with(text: &str, part: &str) -> bool {
    let head: String = text.chars().take(part.chars().count()).collect();
    alike(&head, part)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != y))
                .min(above + 1)
                .min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// 归类一帧画面。区域按 1280×720 的实机截图标定，其他尺寸等比换算。
/// 主机界面与游戏须为简体中文。引擎忙或没读出文字按没有文字处理，引擎故障返回错误。
pub fn recognize_screen(frame: &RawFrame, ocr: &dyn OcrEngine) -> Result<Screen, WorkflowFailure> {
    if let Some(area) = find_bdsp_dialog_box(frame)? {
        let text = read(frame, ocr, area)?;
        if text.contains("哪种语言") {
            return Ok(Screen::SelectLanguage);
        }
        if text.contains("选择的这个语言") {
            // 问句先出现，“是／否”随后弹出，弹出前按 A 无效。背景也近白，因此读框里的字而不看颜色。
            let choice = read(frame, ocr, scaled(frame, [905, 455, 165, 100]))?;
            return Ok(if choice.contains('是') || choice.contains('否') {
                Screen::ConfirmLanguage
            } else {
                Screen::Unknown
            });
        }
        if text.chars().count() >= 2 {
            return Ok(Screen::Dialog(text));
        }
        return Ok(Screen::Unknown);
    }
    let foot = read(frame, ocr, scaled(frame, [640, 655, 600, 60]))?;
    if foot.contains("关闭软件") || foot.contains("继续") {
        return Ok(Screen::Running);
    }
    if foot.contains("开始") {
        return Ok(Screen::Home(read(
            frame,
            ocr,
            scaled(frame, [90, 135, 1100, 52]),
        )?));
    }
    if foot.contains("确定")
        && read(frame, ocr, scaled(frame, [50, 335, 500, 45]))?.contains("由谁来")
    {
        return Ok(Screen::SelectUser(selected_user(frame, ocr)?));
    }
    Ok(Screen::Unknown)
}

/// 光标所在用户的名字。各用户一格，光标是一圈青色边框，名字在格子下部。
fn selected_user(frame: &RawFrame, ocr: &dyn OcrEngine) -> Result<String, WorkflowFailure> {
    let area = scaled(frame, [0, 412, 1280, 10]);
    let image = frame_image(frame)?
        .crop_rgba(area)
        .map_err(WorkflowFailure::script)?;
    let width = area.width as usize;
    let lit = |x: usize| {
        image
            .bytes()
            .chunks_exact(4)
            .skip(x)
            .step_by(width)
            .any(|p| p[1] > 150 && p[2] > 150 && p[0] < 130 && p[1] - p[0] > 70)
    };
    // 只看头像上方的一条，头像本身可能整片青色。够长的一段才是上边框。
    let (mut best, mut start) = ((0, 0), None);
    for x in 0..width {
        if lit(x) {
            let from = *start.get_or_insert(x);
            if x - from > best.1 - best.0 {
                best = (from, x);
            }
        } else {
            start = None;
        }
    }
    let base = |x: usize| (x * 1280 / width) as u32;
    let (left, right) = (base(best.0), base(best.1));
    if right - left < 120 {
        return Ok(String::new());
    }
    read(
        frame,
        ocr,
        scaled(frame, [left + 6, 570, right - left - 12, 40]),
    )
}

pub(crate) fn scaled(frame: &RawFrame, [x, y, width, height]: [u32; 4]) -> Rect {
    let fit = |value: u32, size: u32, base: u32| {
        (u64::from(value) * u64::from(size) / u64::from(base)) as u32
    };
    let (left, top) = (fit(x, frame.width, 1280), fit(y, frame.height, 720));
    Rect {
        x: left,
        y: top,
        width: (fit(x + width, frame.width, 1280) - left).max(1),
        height: (fit(y + height, frame.height, 720) - top).max(1),
    }
}

pub(crate) fn read(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
    area: Rect,
) -> Result<String, WorkflowFailure> {
    let image = frame_image(frame)?
        .crop_rgba(area)
        .map_err(WorkflowFailure::script)?;
    match ocr.recognize_owned(image, OcrPath::DetRec, OcrConstraint::FreeText, 0.0) {
        Ok(reading) => Ok(reading
            .text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect()),
        Err(OcrError::Unreadable | OcrError::Busy) => Ok(String::new()),
        Err(error) => Err(WorkflowFailure::script(format!(
            "游戏画面识别失败：{error}"
        ))),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    A,
    Right,
}

/// 推进流程所见的主机。时刻均为同一单调时钟的毫秒。
trait Console {
    fn now_ms(&self) -> u64;
    /// 等到一张未看过的新画面并归类，返回采集时刻。按键后只接受按键之后采集的画面。
    fn look(&mut self) -> Result<(u64, Screen), WorkflowFailure>;
    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure>;
    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure>;
    fn say(&mut self, text: String);
}

/// SPEC-33：推进到停止句，返回进入的用户和软件，没读到用户名时为 `None`。
/// 任何失败返回后都不再按键。
fn advance(console: &mut impl Console) -> Result<Option<SaveOwner>, WorkflowFailure> {
    let mut stage = 0;
    let mut last = None;
    let mut pacer = Pacer::default();
    // 最近按过的画面、按键时刻和该画面已按次数。
    let mut pressed: Option<(Screen, u64)> = None;
    let (mut tries, mut moves) = (0, 0);
    let mut opened: Option<(String, u64)> = None;
    let (mut name, mut owner) = (String::new(), None);
    let mut reaction = 1_000;
    let mut progressed_at = console.now_ms();
    loop {
        let (seen_at, screen) = console.look()?;
        if screen.is_goal() {
            // SPEC-33：停止句再看两次，确认画面确实停住，才交给测种。
            for _ in 0..2 {
                console.wait_ms(SETTLE_MS)?;
                let (_, again) = console.look()?;
                if !again.is_goal() {
                    return Err(halt(format!(
                        "已读到停止对话，但画面随即变为：{}",
                        again.describe()
                    )));
                }
            }
            console.say("已到达小卡比兽画面，开始测种".into());
            return Ok(owner);
        }
        if console.now_ms().saturating_sub(progressed_at) > STUCK_MS {
            return Err(halt(format!(
                "连续 {} 秒没有进展，停在：{}",
                STUCK_MS / 1000,
                screen.describe()
            )));
        }
        // SPEC-33：运行中的软件可能有未保存的进度，由玩家自行关闭。
        if screen == Screen::Running && stage == 0 {
            return Err(halt("已有软件在运行，请先将其关闭，再从桌面启动"));
        }
        // SPEC-33：语言的询问只显示出开头时会当成对话。没有读到过博士的话就看到语言画面，
        // 说明还没有开始对话，继续按 A。
        if stage == 5
            && pacer.reached.is_none()
            && matches!(screen, Screen::SelectLanguage | Screen::ConfirmLanguage)
        {
            stage = screen.stage() - 1;
        }
        // SPEC-36：重开时要删除本轮存档，须在选择用户的画面停一下，两次读到相同的名字。
        if stage == 1
            && owner.is_none()
            && let Some((title, at)) = &opened
            && seen_at.saturating_sub(*at) < USER_MS
        {
            if let Screen::SelectUser(user) = &screen
                && !user.is_empty()
            {
                if *user == name {
                    owner = Some(SaveOwner {
                        user: name.clone(),
                        title: title.clone(),
                    });
                    continue;
                }
                name.clone_from(user);
            }
            console.wait_ms(GAP_MS)?;
            continue;
        }
        // 没读到名字时，仍在桌面说明按键可能丢失，重新按一次再等。
        if stage == 1
            && owner.is_none()
            && tries < MAX_TRIES
            && matches!(&screen, Screen::Home(title) if is_bdsp(title))
        {
            console.press(Key::A)?;
            tries += 1;
            opened = opened.map(|(title, _)| (title, console.now_ms()));
            continue;
        }
        // SPEC-33：启动游戏之后到第一句对话之前都只需要按 A，不必认清每个画面。
        if (1..5).contains(&stage) && !matches!(screen, Screen::Dialog(_)) {
            if screen.stage() > stage {
                stage = screen.stage();
                progressed_at = console.now_ms();
                console.say(screen.describe());
            }
            for _ in 0..MASH {
                console.press(Key::A)?;
                console.wait_ms(GAP_MS)?;
            }
            last = None;
            continue;
        }
        if let Screen::Dialog(text) = &screen {
            stage = screen.stage();
            // SPEC-33：停止句可能刚显示出开头，此时按键会正好落在整句之后。
            let reached = pacer.reached;
            let count = if screen.may_become_goal() {
                0
            } else {
                pacer.allowed(&TALK, text, seen_at)
            };
            if pacer.reached > reached {
                progressed_at = console.now_ms();
                console.say(screen.describe());
            }
            for _ in 0..count {
                console.press(Key::A)?;
                pacer.sent(console.now_ms());
                console.wait_ms(GAP_MS)?;
            }
            if count == 0 {
                console.wait_ms(POLL_MS)?;
            }
            continue;
        }
        // 画面还在变、认不出，或是上一步的残留画面，都只等待。
        if last.as_ref() != Some(&screen) || screen.stage() < stage.max(1) {
            last = Some(screen);
            console.wait_ms(POLL_MS)?;
            continue;
        }
        match &pressed {
            Some((page, at)) if *page == screen => {
                // SPEC-33：同一画面仍在，可能是按键丢失，也可能是主机还没反应过来。
                if tries >= MAX_TRIES || seen_at.saturating_sub(*at) < RETRY_MS.max(3 * reaction) {
                    console.wait_ms(POLL_MS)?;
                    continue;
                }
            }
            previous => {
                if let Some((_, at)) = previous {
                    reaction = reaction.max(seen_at.saturating_sub(*at).min(REACTION_CAP_MS));
                }
                tries = 0;
                progressed_at = console.now_ms();
            }
        }
        let key = match &screen {
            Screen::Home(title) if !is_bdsp(title) => {
                if moves >= MAX_MOVES {
                    return Err(halt("桌面上没有找到《明亮珍珠》或《晶灿钻石》"));
                }
                moves += 1;
                Key::Right
            }
            _ => Key::A,
        };
        tries += 1;
        if key == Key::A {
            stage = screen.stage();
        }
        console.press(key)?;
        if let (Key::A, Screen::Home(title)) = (key, &screen) {
            opened = Some((title.clone(), console.now_ms()));
        }
        console.say(format!(
            "{}：{}{}",
            screen.describe(),
            if key == Key::Right { "右移" } else { "按 A" },
            if tries > 1 {
                format!("（第 {tries} 次）")
            } else {
                String::new()
            }
        ));
        pressed = Some((screen, console.now_ms()));
        last = None;
        console.wait_ms(AFTER_PRESS_MS)?;
    }
}

fn halt(message: impl Into<String>) -> WorkflowFailure {
    WorkflowFailure::script(format!("自动开局：{}", message.into()))
}

struct LiveConsole<'a, 'b> {
    ctx: &'a AutomationContext<'b>,
    key: &'a RoundKey,
    lease: &'a ControllerLease,
    ocr: &'a dyn OcrEngine,
    cursor: FrameCursor<'a>,
    not_before: u64,
}

impl Console for LiveConsole<'_, '_> {
    fn now_ms(&self) -> u64 {
        self.ctx.clock.now_ms()
    }

    fn look(&mut self) -> Result<(u64, Screen), WorkflowFailure> {
        self.ctx.check()?;
        let deadline = self.now_ms().saturating_add(STUCK_MS);
        let frame = match self
            .cursor
            .next(self.ctx.action_context(), self.not_before, deadline)
        {
            Err(ActionError::TimedOut) => return Err(halt("采集画面长时间没有更新")),
            result => self.ctx.with_action(result)?,
        };
        let screen = recognize_screen(&frame, self.ocr)?;
        // 识别期间可能停止或换了设备，结果不能再用来按键。
        self.ctx.check()?;
        Ok((frame.captured_at_ms, screen))
    }

    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        let report = match key {
            Key::A => SwitchReport {
                buttons: vec![SwitchButton::A],
                ..SwitchReport::NEUTRAL
            },
            Key::Right => SwitchReport {
                hat: HatDir::Right,
                ..SwitchReport::NEUTRAL
            },
        };
        self.ctx.check()?;
        let sent = self
            .ctx
            .action_context()
            .tap_report(self.lease, report, HOLD_MS);
        self.ctx.with_action(sent)?;
        self.not_before = self.now_ms();
        Ok(())
    }

    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.ctx.wait_ms(ms)
    }

    fn say(&mut self, text: String) {
        self.ctx.sink.on_log(
            Phase::SeedScript,
            "opening",
            Some(self.key),
            AutomationLogLevel::Info,
            text,
        );
    }
}

/// SPEC-33：在实机上执行内置开局。需要 OCR，期间独占一份手柄租约，返回前归中交还。
/// 返回进入的用户和软件，供号码不符时删除本轮存档。
/// 认不出、卡住或已有软件运行时返回 `ScriptError` 并保留现场画面，不再按键。
pub(crate) fn run_opening(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
) -> Result<Option<SaveOwner>, WorkflowFailure> {
    let ocr = ctx
        .ocr
        .ok_or_else(|| halt("需要文字识别，OCR 引擎尚未就绪"))?;
    let lease = ctx.lease()?;
    let result = advance(&mut LiveConsole {
        ctx,
        key,
        lease: &lease,
        ocr: ocr.as_ref(),
        cursor: FrameCursor::new(ctx.frame_hub.as_ref(), ctx.expected_video_gen),
        not_before: ctx.clock.now_ms(),
    });
    let released = lease.release_neutral().map_err(WorkflowFailure::from);
    if result.is_err() {
        // 现场画面只供玩家排查，保存失败不能掩盖停机原因。
        let _ = ctx.preserve_frame(key);
    }
    let owner = result?;
    released?;
    Ok(owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一次推进后的画面：动画期间依次出现的画面、基准耗时（毫秒）和稳定画面。
    struct Step(Vec<Screen>, f64, Screen);

    fn dialog(text: &str) -> Screen {
        Screen::Dialog(text.into())
    }

    /// 与 2026-12 实机录下的画面次序和耗时一致，最后一项表示按过了停止句。
    fn steps() -> Vec<Step> {
        let step = |during, ms, still| Step(during, ms, still);
        let mut steps = vec![
            step(vec![], 0.0, Screen::Home("宝可梦明亮珍珠".into())),
            step(vec![], 500.0, Screen::SelectUser("abc".into())),
            step(vec![Screen::Unknown], 21_000.0, Screen::SelectLanguage),
            // 询问也逐字显示，实机读到过只有开头两个字的一帧。
            step(
                vec![Screen::Unknown, dialog("用选")],
                1_200.0,
                Screen::ConfirmLanguage,
            ),
            step(vec![Screen::Unknown], 4_000.0, dialog("唔嗯你来了啊")),
        ];
        for (index, text) in [
            "欢迎来到宝可梦的世界",
            "我的名字叫山梨",
            "大家都叫我宝可梦博士",
            "在这个世界上到处都生活着许多叫做宝可梦的神奇生物",
            "我们人类和宝可梦友好相处共同生活",
            "不仅一起玩耍还齐心协力一起努力工作",
            "有些人还会指挥宝可梦进行对战加深与它们的牵绊",
            "至于我则为了更清楚地了解宝可梦而进行着各种研究",
        ]
        .into_iter()
        .enumerate()
        {
            let (during, ms) = if index == 3 {
                (vec![Screen::Unknown], 7_000.0)
            } else {
                // 逐字显示期间，读到的是半句。
                let half = text
                    .chars()
                    .take(text.chars().count() / 2)
                    .collect::<String>();
                (vec![dialog(&half)], 800.0)
            };
            steps.push(step(during, ms, dialog(text)));
        }
        steps.push(step(vec![dialog("好了")], 800.0, dialog(GOAL)));
        steps.push(step(vec![], 500.0, Screen::Unknown));
        steps
    }

    struct Host {
        steps: Vec<Step>,
        at: usize,
        ready: u64,
        now: u64,
        shown: Vec<(u64, Screen)>,
        random: u64,
        slow: f64,
        /// 丢键概率、画面延迟（毫秒）和读错字概率。
        drop: f64,
        lag: u64,
        misread: f64,
        /// 桌面上珍钻左侧的软件数。
        left: u32,
        keys: Vec<Key>,
    }

    impl Host {
        fn new(steps: Vec<Step>, seed: u64) -> Self {
            let mut host = Self {
                steps,
                at: 0,
                ready: 0,
                now: 10_000,
                shown: vec![],
                random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
                slow: 1.0,
                drop: 0.0,
                lag: 100,
                misread: 0.0,
                left: 0,
                keys: vec![],
            };
            host.show(0);
            host
        }

        fn chance(&mut self) -> f64 {
            self.random ^= self.random << 13;
            self.random ^= self.random >> 7;
            self.random ^= self.random << 17;
            (self.random >> 11) as f64 / (1u64 << 53) as f64
        }

        fn show(&mut self, at: usize) {
            let spread = 0.7 + 0.8 * self.chance();
            let Step(during, base, still) = &self.steps[at];
            let ms = (base * self.slow * spread) as u64;
            for (index, screen) in during.iter().enumerate() {
                let start = self.now + ms * index as u64 / during.len() as u64;
                self.shown.push((start, screen.clone()));
            }
            self.ready = self.now + ms;
            self.shown.push((self.ready, still.clone()));
            self.at = at;
        }

        /// 停止句是倒数第二项，越过它就是按过头。
        fn stopped_at_goal(&self) -> bool {
            self.at == self.steps.len() - 2
        }
    }

    impl Console for Host {
        fn now_ms(&self) -> u64 {
            self.now
        }

        fn look(&mut self) -> Result<(u64, Screen), WorkflowFailure> {
            let captured = self.now;
            let cost = (50.0 + 250.0 * self.chance()) * (1.0 + self.slow / 3.0);
            self.now += cost as u64;
            let seen = captured.saturating_sub(self.lag);
            let mut screen = self
                .shown
                .iter()
                .rev()
                .find(|(at, _)| *at <= seen)
                .map_or(self.steps[0].2.clone(), |(_, screen)| screen.clone());
            if self.left > 0 && matches!(screen, Screen::Home(_)) {
                screen = Screen::Home(format!("其他游戏{}", self.left));
            }
            if self.misread > 0.0
                && self.chance() < self.misread
                && let Screen::Dialog(text) = &mut screen
            {
                text.push('V');
            }
            Ok((captured, screen))
        }

        fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
            self.now += HOLD_MS;
            self.keys.push(key);
            // 丢键，或加载途中主机不接受按键。
            if self.chance() < self.drop || self.now < self.ready {
                return Ok(());
            }
            match key {
                Key::Right => self.left = self.left.saturating_sub(1),
                Key::A => {
                    assert!(self.left == 0, "打开了别的游戏");
                    // 最后一项即“越过停止句”，留给用例判定。
                    self.show((self.at + 1).min(self.steps.len() - 1));
                }
            }
            Ok(())
        }

        fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
            self.now += ms;
            Ok(())
        }

        fn say(&mut self, _: String) {}
    }

    #[test]
    fn spec33_reaches_the_goal_on_any_device_speed_without_pressing_past_it() {
        // SPEC-33：设备快慢、画面延迟、丢键和读错字都不能让流程越过停止句。
        let mut failures = vec![];
        for (name, slow, drop, lag, misread) in [
            ("正常", 1.0, 0.0, 100, 0.0),
            ("快一倍", 0.5, 0.0, 50, 0.0),
            ("慢六倍", 6.0, 0.0, 300, 0.0),
            ("丢键", 1.0, 0.1, 100, 0.0),
            ("画面延迟", 1.0, 0.0, 1_000, 0.0),
            ("读错字", 1.0, 0.0, 100, 0.3),
            ("全部叠加", 3.0, 0.1, 800, 0.2),
        ] {
            for seed in 1..=500 {
                let mut host = Host::new(steps(), seed);
                (host.slow, host.drop, host.lag, host.misread) = (slow, drop, lag, misread);
                let result = advance(&mut host);
                // 没读到用户名只影响能否自动重开，读到就必须是对的。
                let known = |owner: &Option<SaveOwner>| {
                    owner
                        .as_ref()
                        .is_none_or(|owner| owner.user == "abc" && owner.title == "宝可梦明亮珍珠")
                };
                if name == "正常" && !matches!(result, Ok(Some(_))) {
                    failures.push(format!("{name} {seed}：没有读到用户名"));
                }
                if !(result.as_ref().is_ok_and(known) && host.stopped_at_goal()) {
                    failures.push(format!("{name} {seed}：第 {} 步，{result:?}", host.at));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} 次：{:#?}",
            failures.len(),
            failures
        );
    }

    #[test]
    fn spec33_counts_the_pages_left_and_never_presses_on_the_goal() {
        let mut pacer = Pacer::default();
        assert_eq!(pacer.allowed(&TALK, "有些人还会指挥宝可梦", 5_000), 2);
        pacer.sent(5_100);
        // 刚按的一下还没显示出来，只剩一下可按。
        assert_eq!(pacer.allowed(&TALK, "有些人还会指挥宝可梦", 5_400), 1);
        assert_eq!(pacer.allowed(&TALK, "至于我则为了更清楚地", 5_400), 0);
        assert_eq!(pacer.allowed(&TALK, "至于我则为了更清楚地", 6_600), 1);
        assert_eq!(pacer.allowed(&TALK, "认不出的一句", 7_000), 0);
        assert_eq!(pacer.allowed(&TALK, "认不出的一句", 10_000), 1);
        let mut host = Host::new(steps(), 7);
        host.slow = 0.2;
        advance(&mut host).unwrap();
        assert!(host.now < 40_000, "{}", host.now);
        // 已停在停止句时不按任何键。
        let mut host = Host::new(
            vec![
                Step(vec![], 0.0, dialog(GOAL)),
                Step(vec![], 0.0, Screen::Unknown),
            ],
            7,
        );
        assert_eq!(advance(&mut host), Ok(None));
        assert!(host.keys.is_empty());
    }

    #[test]
    fn spec33_moves_right_until_the_game_is_selected() {
        let mut host = Host::new(steps(), 3);
        host.left = 4;
        assert!(advance(&mut host).is_ok());
        assert_eq!(
            host.keys[..5],
            [Key::Right, Key::Right, Key::Right, Key::Right, Key::A]
        );
        let mut host = Host::new(steps(), 3);
        host.left = u32::MAX;
        assert!(advance(&mut host).unwrap_err().message.contains("没有找到"));
        assert!(!host.keys.contains(&Key::A));
    }

    #[test]
    fn spec33_never_presses_on_a_running_or_unknown_screen() {
        for (screen, why) in [
            (Screen::Running, "已有软件在运行"),
            (Screen::Unknown, "没有进展"),
        ] {
            let mut host = Host::new(vec![Step(vec![], 0.0, screen)], 1);
            assert!(advance(&mut host).unwrap_err().message.contains(why));
            assert!(host.keys.is_empty());
        }
    }

    #[test]
    fn spec33_stops_when_nothing_moves() {
        let mut host = Host::new(steps(), 1);
        host.drop = 1.0;
        // 一直没有进展时停机，不会按别的键。
        assert!(advance(&mut host).unwrap_err().message.contains("没有进展"));
        assert!(host.keys.iter().all(|key| *key == Key::A));
    }
}
