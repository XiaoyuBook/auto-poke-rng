//! 内置取名：到达触发帧后选定主角，再看画面输入名字、走到卧室并改好设置。
//!
//! 选主角的按键时刻决定 TID，按固定节奏发出。此后号码已定，每一步都由看到的画面决定，
//! 加载快慢只影响等待时长。流程只通过 [`Console`] 看画面、按键和等待，离线回放可替换整台主机。

use std::sync::Arc;

use bdsp_actions::{
    controller_port::{ControllerError, ControllerLease, StickPos, SwitchButton, SwitchReport},
    controller_port::{HatDir, WriteCheck},
    timing::find_bdsp_dialog_box,
    video_hub::RawFrame,
    vision_ops::ocr::{OcrConstraint, OcrEngine, OcrError, OcrPath},
    vision_ops::pixel::{Rect, RgbaImage},
};
use bdsp_config_store::configs::TrainerConfig;
use bdsp_ledger::{Phase, RoundKey, StopCode};
use run_kit::timing::{ActionError, FrameCursor, frame_image};

use crate::{
    opening::{Pacer, SaveOwner, Screen, alike, begins_with, read, recognize_screen, scaled},
    ports::{AutomationContext, AutomationLogLevel, WorkflowFailure},
};

/// 同一步最多等多久，单位毫秒。
const STUCK_MS: u64 = 120_000;
/// 画面毫无反应多久后补按，单位毫秒。
const RETRY_MS: u64 = 4_000;
const MOVE_RETRY_MS: u64 = 1_500;
const MAX_TRIES: u32 = 6;
const POLL_MS: u64 = 150;
const HOLD_MS: u64 = 100;
/// 连按时两下之间的间隔。
const GAP_MS: u64 = 60;
/// 剧情中每看一次画面连按几下 A。
const HURRY: u32 = 4;
/// 按 X 后等菜单多久，以及没等到时隔多久再按，单位毫秒。菜单可能晚出来，按早了会把它关掉。
const FREE_MS: u64 = 1_000;
/// 文字消失多久就第一次试开菜单，单位毫秒。翻页之间也会短暂没有文字，此时按 X 没有作用。
const QUIET_MS: u64 = 250;
/// 设置没有改对时最多重来几次。
const MAX_SETTINGS: u32 = 40;
/// 连按后隔多久再看一次光标。
const SETTLE_MS: u64 = 50;
/// 一个拼音最多翻多少页候选，每页最多 15 个。
const MAX_PAGES: u32 = 40;
/// 移到一个按键最多分几次补足。
const MAX_GLIDES: u32 = 20;
/// 名字最多几个字。
const NAME_MAX: usize = 6;

/// 拼音键盘的四行按键，行列与屏幕一致。标点位不使用。
const KEYS: [&str; 4] = ["1234567890-", "qwertyuiop/", "asdfghjkl:;", "zxcvbnm,.?!"];

/// 一次运行冻结的主角外观与名字。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrainerPlan {
    look: u8,
    name: Vec<char>,
    pinyin: Vec<String>,
}

impl TrainerPlan {
    /// 核对玩家填写的主角。失败返回可直接显示的原因。
    pub fn new(config: &TrainerConfig) -> Result<Self, String> {
        if config.look >= 8 {
            return Err("请选择主角外观".into());
        }
        let name: Vec<char> = config.name.trim().chars().collect();
        if name.is_empty() {
            return Err("尚未填写主角名字".into());
        }
        if name.len() > NAME_MAX {
            return Err(format!("主角名字最多 {NAME_MAX} 个字"));
        }
        if name.iter().any(|c| !('\u{3400}'..='\u{9fff}').contains(c)) {
            return Err("主角名字目前仅支持汉字".into());
        }
        let pinyin: Vec<String> = config
            .pinyin
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        if pinyin
            .iter()
            .any(|part| part.len() > 6 || !part.bytes().all(|b| b.is_ascii_lowercase()))
        {
            return Err("拼音只能填写字母，各字之间以空格隔开，ü 写作 v".into());
        }
        if pinyin.len() != name.len() {
            return Err(format!(
                "名字有 {} 个字，拼音却有 {} 段，请以空格逐字隔开",
                name.len(),
                pinyin.len()
            ));
        }
        Ok(Self {
            look: config.look,
            name,
            pinyin,
        })
    }
}

/// 选主角的摇杆移动次序。光标起于左上角，2 行 4 列首尾相接，任一外观至多三步。
fn moves(look: u8) -> Vec<StickPos> {
    let (left, right, down) = (
        StickPos { x: 0, y: 128 },
        StickPos { x: 255, y: 128 },
        StickPos { x: 128, y: 255 },
    );
    let mut moves = match look % 4 {
        0 => vec![],
        1 => vec![right],
        2 => vec![right, right],
        _ => vec![left],
    };
    if look >= 4 {
        moves.push(down);
    }
    moves
}

/// SPEC-35：选主角阶段的完整报文，时刻为首键写出后的毫秒。
/// 节奏取自一直使用的取名脚本，末次 A 固定在 644 ms，换外观不改变 delay。
fn trainer_reports(look: u8) -> Vec<(u64, SwitchReport)> {
    let mut reports = vec![(144, SwitchReport::NEUTRAL)];
    for (index, left_stick) in moves(look).into_iter().enumerate() {
        let at = 344 + 100 * index as u64;
        reports.push((
            at,
            SwitchReport {
                left_stick,
                ..SwitchReport::NEUTRAL
            },
        ));
        reports.push((at + 50, SwitchReport::NEUTRAL));
    }
    reports.push((644, button(SwitchButton::A)));
    reports.push((694, SwitchReport::NEUTRAL));
    reports
}

fn button(button: SwitchButton) -> SwitchReport {
    SwitchReport {
        buttons: vec![button],
        ..SwitchReport::NEUTRAL
    }
}

/// SPEC-14/35：在触发帧内写出首键并选定主角。`check` 在租约到手后复核时刻，返回写出前的末次复核。
/// 首键写出前失败时零按键，迟到返回 `MissedTrigger`。成功后手柄已归中，租约交给后续取名。
pub(crate) fn choose_trainer(
    ctx: &AutomationContext<'_>,
    plan: &TrainerPlan,
    check: impl FnOnce() -> Result<WriteCheck, WorkflowFailure>,
) -> Result<ControllerLease, WorkflowFailure> {
    ctx.check()?;
    // 取名窗口内接管不额外发送归中包。
    let lease = ctx.controller.acquire_neutral()?;
    if lease.token().connection_generation != ctx.expected_controller_gen {
        let _ = lease.release_neutral();
        return Err(WorkflowFailure::new(StopCode::DeviceLost, "手柄连接已更换"));
    }
    let written = check().and_then(|write_check| {
        lease
            .send_report_checked(button(SwitchButton::A), write_check)
            .map_err(|error| match error {
                ControllerError::Withheld => {
                    WorkflowFailure::new(StopCode::MissedTrigger, "首键写出前已错过触发帧")
                }
                error => error.into(),
            })
    });
    if let Err(error) = written {
        let _ = lease.release_neutral();
        return Err(error);
    }
    let start = ctx.clock.now_ms();
    for (at, report) in trainer_reports(plan.look) {
        ctx.with_action(ctx.action_context().wait_until(start + at))?;
        lease.send_report(report)?;
    }
    Ok(lease)
}

/// 键盘上的光标。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Spot {
    /// 行、列，对应 [`KEYS`]。
    Key(u8, u8),
    /// 候选栏。`left` 为选框左缘，单位是 1280 宽画面的像素。
    Candidate {
        left: u32,
        text: String,
    },
    Lost,
}

/// 一帧画面的归类。认不出的加载、动画和其他界面都是 `Other`，流程只等待。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Scene {
    /// 取名键盘，附输入框文字和光标。
    Keyboard {
        text: String,
        spot: Spot,
    },
    /// 对话。`choice` 为“是／否”弹出后光标是否在“是”上，没有弹出为 `None`。
    /// 只有标点的一页识别不出文字，`text` 为空。
    Dialog {
        text: String,
        choice: Option<bool>,
    },
    /// 劲敌取名菜单，附光标所在行，未认出为 `None`。
    Rival(Option<u8>),
    /// 电视节目的画面字幕。
    Caption(String),
    /// X 菜单，附光标是否在“设置”或“宝可梦”上。得到宝可梦之前没有后一项。
    Menu {
        settings: bool,
        pokemon: bool,
    },
    /// 存档确认，附是否已有存档时间。
    Save {
        saved: bool,
    },
    /// 战斗中等待选择，附是否已进入招式列表。
    Battle {
        moves: bool,
    },
    /// 战斗胜利后的经验值画面，没有对话框，按 A 继续。
    Experience,
    /// 宝可梦列表，附“查看能力”菜单是否弹出。
    Party {
        menu: bool,
    },
    /// 宝可梦能力首页，附 ID No.。
    Summary {
        id: Option<u32>,
    },
    /// 宝可梦的训练家笔记，在能力首页的右侧一页。
    Notes,
    /// 设置页，附底部说明、是否弹出“是／否”，以及画面上七行中选中最右一项的各行。
    /// 最高一行为最低位。
    Settings {
        hint: String,
        choice: bool,
        right: u8,
    },
    Other,
}

impl Scene {
    fn describe(&self) -> String {
        match self {
            Self::Keyboard { text, .. } => format!("取名键盘「{text}」"),
            Self::Dialog { text, .. } => format!("对话「{text}」"),
            Self::Rival(_) => "劲敌取名菜单".into(),
            Self::Caption(text) => format!("字幕「{text}」"),
            Self::Menu { .. } => "菜单".into(),
            Self::Save { .. } => "存档确认".into(),
            Self::Battle { .. } => "战斗".into(),
            Self::Experience => "经验值".into(),
            Self::Party { .. } => "宝可梦列表".into(),
            Self::Summary { .. } => "宝可梦能力".into(),
            Self::Notes => "训练家笔记".into(),
            Self::Settings { hint, .. } => format!("设置「{hint}」"),
            Self::Other => "无法识别的画面".into(),
        }
    }
}

fn teal([r, g, b, _]: [u8; 4]) -> bool {
    g > 150 && b > 150 && r < 130 && g - r > 70
}

/// 以 1280×720 的坐标取一块区域，并按同一坐标读像素。
struct Patch {
    image: RgbaImage,
    area: Rect,
    size: (u32, u32),
}

impl Patch {
    fn new(frame: &RawFrame, area: [u32; 4]) -> Result<Self, WorkflowFailure> {
        let area = scaled(frame, area);
        Ok(Self {
            image: frame_image(frame)?
                .crop_rgba(area)
                .map_err(WorkflowFailure::script)?,
            area,
            size: (frame.width, frame.height),
        })
    }

    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let px = (x * self.size.0 / 1280)
            .saturating_sub(self.area.x)
            .min(self.area.width - 1);
        let py = (y * self.size.1 / 720)
            .saturating_sub(self.area.y)
            .min(self.area.height - 1);
        let at = ((py * self.area.width + px) * 4) as usize;
        let bytes = self.image.bytes();
        [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
    }
}

/// 光标是一圈随时间变亮变暗的青色边框，按上边缘判断。
fn keyboard_spot(frame: &RawFrame, ocr: &dyn OcrEngine) -> Result<Spot, WorkflowFailure> {
    let patch = Patch::new(frame, [40, 268, 1140, 330])?;
    // 边框只有几个像素厚，缩放后可能偏移一两行。
    let edge = |x: u32, y: u32| (y - 2..=y + 2).any(|y| teal(patch.at(x, y)));
    for row in 0..4u8 {
        for col in 0..11u8 {
            let (x, y) = (100 + 96 * u32::from(col), 332 + 64 * u32::from(row));
            // 上一行按键的下边框紧贴本行上缘，再看左右两侧才能确定是哪一行。
            let side = |x: u32| (x - 3..=x + 3).any(|x| teal(patch.at(x, y + 32)));
            if [x - 30, x, x + 30].iter().all(|&x| edge(x, y)) && side(x - 48) && side(x + 48) {
                return Ok(Spot::Key(row, col));
            }
        }
    }
    let lit: Vec<u32> = (110..1170).step_by(2).filter(|&x| edge(x, 274)).collect();
    let (Some(&left), Some(&right)) = (lit.first(), lit.last()) else {
        return Ok(Spot::Lost);
    };
    if right - left < 40 {
        return Ok(Spot::Lost);
    }
    // 候选已经定位成单行，直接识别比先检测更稳，单个笔画少的字也不会漏检。
    let text = read_line(frame, ocr, [left + 8, 280, right - left - 14, 42])?;
    Ok(Spot::Candidate { left, text })
}

/// 读固定位置的单行文字，坐标按 1280×720。省去文字检测，每帧要看多处时才不至于拖慢流程。
fn read_line(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
    area: [u32; 4],
) -> Result<String, WorkflowFailure> {
    let image = frame_image(frame)?
        .crop_rgba(scaled(frame, area))
        .map_err(WorkflowFailure::script)?;
    match ocr.recognize_owned(image, OcrPath::RecOnly, OcrConstraint::FreeText, 0.0) {
        Ok(reading) => Ok(reading
            .text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect()),
        Err(OcrError::Unreadable | OcrError::Busy) => Ok(String::new()),
        Err(error) => Err(halt(format!("文字识别失败：{error}"))),
    }
}

/// 候选栏里的一项，`x` 为文字左缘，按 1280×720。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate {
    x: u32,
    text: String,
}

/// 从一帧画面读出整页候选。各项间隔约 36 像素，字内和词内的空隙都不到一半，据此切开后逐项识别。
fn candidates(frame: &RawFrame, ocr: &dyn OcrEngine) -> Result<Vec<Candidate>, WorkflowFailure> {
    let patch = Patch::new(frame, [120, 280, 1030, 42])?;
    // 文字为深灰，选框为青色，底色接近白色。
    let ink = |x: u32| (283..318).any(|y| patch.at(x, y).iter().take(3).all(|&v| v < 150));
    let mut spans: Vec<(u32, u32)> = vec![];
    for x in (124..1146).filter(|&x| ink(x)) {
        match spans.last_mut() {
            Some((_, end)) if x - *end < 18 => *end = x,
            _ => spans.push((x, x)),
        }
    }
    spans
        .into_iter()
        .map(|(x, end)| {
            let text = read_line(frame, ocr, [x - 9, 280, end - x + 18, 42])?;
            Ok(Candidate { x, text })
        })
        .collect()
}

/// 归类一帧画面。区域按 1280×720 的实机截图标定，其他尺寸等比换算。主机与游戏须为简体中文。
fn recognize(frame: &RawFrame, ocr: &dyn OcrEngine) -> Result<Scene, WorkflowFailure> {
    let text = |area| read(frame, ocr, scaled(frame, area));
    let asks = |text: String| text.contains('是') || text.contains('否');
    // 键盘和设置页的底色都是浅灰，先用固定标题区分，避免误当成对话框。
    let line = |area| read_line(frame, ocr, area);
    let title = line([50, 2, 110, 40])?;
    if title.contains("设置") {
        // 选中的一项为红色，其余为灰色。
        let rows = Patch::new(frame, [810, 95, 140, 410])?;
        let red = |x, y| matches!(rows.at(x, y), [r, g, b, _] if r > 180 && r > g.saturating_add(50) && r > b.saturating_add(50));
        let right = (0..7u8)
            .filter(|&row| {
                let top = 102 + 62 * u32::from(row);
                (top..top + 24)
                    .step_by(2)
                    .any(|y| (815..945).any(|x| red(x, y)))
            })
            .fold(0, |rows, row| rows | 1 << row);
        return Ok(Scene::Settings {
            right,
            hint: text([250, 565, 760, 105])?,
            choice: asks(text([890, 435, 165, 105])?),
        });
    }
    if title.contains("宝可梦") {
        return Ok(Scene::Party {
            menu: line([520, 100, 130, 40])?.contains("能力"),
        });
    }
    let page = line([1080, 4, 196, 40])?;
    if page.contains("笔记") {
        return Ok(Scene::Notes);
    }
    if page.contains("信息") {
        let digits = line([284, 284, 200, 34])?;
        return Ok(Scene::Summary {
            id: (digits.len() == 6).then(|| digits.parse().ok()).flatten(),
        });
    }
    if line([122, 48, 190, 40])?.contains("什么名字") {
        return Ok(Scene::Keyboard {
            text: text([390, 150, 500, 60])?,
            spot: keyboard_spot(frame, ocr)?,
        });
    }
    if line([1180, 542, 66, 36])?.contains("记录") {
        // 各项按红、黄、紫区分，选中时整块变亮。得到宝可梦后“设置”由第二格移到第三格。
        let cards = Patch::new(frame, [230, 180, 470, 20])?;
        let settings =
            |x| matches!(cards.at(x, 190), [r, g, b, _] if r > 145 && g < 215 && b >= 235);
        return Ok(Scene::Menu {
            settings: settings(470) || settings(680),
            pokemon: matches!(cards.at(250, 190), [r, g, b, _] if r >= 230 && g > 115 && b > 115 && g < 200),
        });
    }
    if let Some(area) = find_bdsp_dialog_box(frame)? {
        let words = read(frame, ocr, area)?;
        if words.contains("冒险记录") {
            let last = line([404, 440, 220, 30])?;
            return Ok(Scene::Save {
                saved: last.chars().filter(char::is_ascii_digit).count() >= 8,
            });
        }
        let choice = asks(text([905, 455, 165, 100])?);
        let arrow = Patch::new(frame, [915, 485, 30, 14])?;
        return Ok(Scene::Dialog {
            text: words,
            choice: choice
                .then(|| (920..936).any(|x| arrow.at(x, 492).iter().take(3).all(|&v| v < 110))),
        });
    }
    if line([1036, 426, 90, 36])?.contains("战斗") {
        return Ok(Scene::Battle { moves: false });
    }
    if line([1160, 340, 92, 28])?.contains("招式") {
        return Ok(Scene::Battle { moves: true });
    }
    // 队伍栏第一格左边是等级，右边是增加的经验值。
    if line([160, 60, 80, 28])?.to_lowercase().starts_with("lv")
        && !line([376, 60, 70, 28])?.is_empty()
    {
        return Ok(Scene::Experience);
    }
    if line([208, 186, 136, 38])?.contains("决定") {
        let arrows = Patch::new(frame, [180, 185, 30, 215])?;
        let row = (0..5u8).find(|&row| {
            let y = 205 + 42 * u32::from(row);
            (186..200).any(|x| arrows.at(x, y).iter().take(3).all(|&v| v < 110))
        });
        return Ok(Scene::Rival(row));
    }
    let caption = text([300, 180, 680, 330])?;
    // 镇上房门的花纹会读成零星字母数字，字幕则几乎都是汉字。误认会让流程一直等剧情结束。
    let letters = caption.chars().count();
    let han = caption
        .chars()
        .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
        .count();
    Ok(if letters >= 6 && han * 4 >= letters * 3 {
        Scene::Caption(caption)
    } else {
        Scene::Other
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    A,
    B,
    X,
    R,
    Home,
    Plus,
    Up,
    Down,
    Left,
    Right,
}

/// 取名流程所见的主机。时刻均为同一单调时钟的毫秒。
trait Console {
    fn now_ms(&self) -> u64;
    /// 等到一张未看过的新画面并归类。按键后只接受按键之后采集的画面。
    fn look(&mut self) -> Result<Scene, WorkflowFailure>;
    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure>;
    /// 看主机桌面。游戏里的画面归为 `Unknown`。
    fn desktop(&mut self) -> Result<Screen, WorkflowFailure>;
    /// 短按一下方向键并判断有没有走动。`None` 时只看不按。
    fn stride(&mut self, leg: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure>;
    /// 读出取名键盘当前一页的全部候选。
    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure>;
    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure>;
    fn say(&mut self, text: String);
}

fn halt(message: impl Into<String>) -> WorkflowFailure {
    WorkflowFailure::script(format!("自动流程：{}", message.into()))
}

/// 只等待，直到 `done` 连续两次成立。
fn wait_for(
    console: &mut impl Console,
    what: &str,
    done: impl Fn(&Scene) -> bool,
) -> Result<Scene, WorkflowFailure> {
    let start = console.now_ms();
    let mut held = false;
    loop {
        let scene = console.look()?;
        let ok = done(&scene);
        if ok && held {
            return Ok(scene);
        }
        held = ok;
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt(format!("等不到{what}，停在：{}", scene.describe())));
        }
        console.wait_ms(POLL_MS)?;
    }
}

/// 按键并等到 `done`。`still` 仍成立且超过 `retry` 毫秒没有反应才补按，画面已经在变时只等待。
fn press_until(
    console: &mut impl Console,
    (key, retry): (Key, u64),
    what: &str,
    still: impl Fn(&Scene) -> bool,
    done: impl Fn(&Scene) -> bool,
) -> Result<Scene, WorkflowFailure> {
    let start = console.now_ms();
    let (mut tries, mut pressed_at) = (0, start);
    loop {
        let scene = console.look()?;
        if done(&scene) {
            return Ok(scene);
        }
        let now = console.now_ms();
        if now.saturating_sub(start) > STUCK_MS {
            return Err(halt(format!("{what}没有完成，停在：{}", scene.describe())));
        }
        if tries < MAX_TRIES
            && still(&scene)
            && (tries == 0 || now.saturating_sub(pressed_at) >= retry)
        {
            console.press(key)?;
            tries += 1;
            pressed_at = console.now_ms();
        }
        console.wait_ms(POLL_MS)?;
    }
}

fn spot(scene: &Scene) -> Option<&Spot> {
    match scene {
        Scene::Keyboard { spot, .. } => Some(spot),
        _ => None,
    }
}

fn typed(scene: &Scene) -> Option<&str> {
    match scene {
        Scene::Keyboard { text, .. } => Some(text),
        _ => None,
    }
}

/// 输入框的文字，去掉可能由闪烁光标读出的 `l`。
fn shown(scene: &Scene) -> Option<String> {
    typed(scene).map(|text| {
        let text = text.to_lowercase();
        text.strip_suffix('l').map_or(text.clone(), str::to_owned)
    })
}

/// 输入框的文字是否为 `expected`。输入框里闪烁的光标偶尔被读成 `l`，`x` 也可能读成大写。
fn reads(scene: &Scene, expected: &str) -> bool {
    typed(scene).is_some_and(|text| {
        let text = text.to_lowercase();
        text == expected || text.strip_suffix('l') == Some(expected)
    })
}

/// 连按一串方向键后等光标停下。键位固定，步数正好时不会越过目标，看到 `arrived` 就能继续。
/// 没有到位时须等画面不再变化，确认按键都已生效，才由调用方按新位置补按。
fn glide(
    console: &mut impl Console,
    (key, count): (Key, usize),
    arrived: impl Fn(&Scene) -> bool,
) -> Result<Scene, WorkflowFailure> {
    for index in 0..count {
        if index > 0 {
            console.wait_ms(GAP_MS)?;
        }
        console.press(key)?;
    }
    let start = console.now_ms();
    let (mut last, mut since) = (None, start);
    loop {
        let scene = console.look()?;
        let now = console.now_ms();
        if arrived(&scene) {
            return Ok(scene);
        }
        let here = spot(&scene).filter(|spot| **spot != Spot::Lost).cloned();
        if here != last {
            (last, since) = (here, now);
        } else if last.is_some() && now.saturating_sub(since) >= MOVE_RETRY_MS {
            return Ok(scene);
        }
        if now.saturating_sub(start) > STUCK_MS {
            return Err(halt(format!("光标不见了，停在：{}", scene.describe())));
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 移到键盘上的 `target`。先走完一个方向再走另一个，丢键时按停住的位置补足。
fn go_to_key(console: &mut impl Console, target: (u8, u8)) -> Result<(), WorkflowFailure> {
    let mut scene = wait_for_spot(console)?;
    for _ in 0..MAX_GLIDES {
        let (key, count) = match spot(&scene) {
            Some(&Spot::Key(row, col)) if (row, col) == target => return Ok(()),
            Some(&Spot::Key(row, _)) if row != target.0 => (
                if row < target.0 { Key::Down } else { Key::Up },
                row.abs_diff(target.0),
            ),
            Some(&Spot::Key(_, col)) => (
                if col < target.1 {
                    Key::Right
                } else {
                    Key::Left
                },
                col.abs_diff(target.1),
            ),
            // 从候选栏往下回到键盘，选字后弹出的联想词也随之收起。
            _ => (Key::Down, 1),
        };
        let row = matches!(spot(&scene), Some(Spot::Key(row, _)) if *row != target.0);
        scene = glide(console, (key, count.into()), |scene| match spot(scene) {
            Some(&Spot::Key(now, col)) => now == target.0 && (row || col == target.1),
            _ => false,
        })?;
    }
    Err(halt("光标移不到需要的按键上"))
}

fn wait_for_spot(console: &mut impl Console) -> Result<Scene, WorkflowFailure> {
    let start = console.now_ms();
    loop {
        let scene = console.look()?;
        if spot(&scene).is_some_and(|spot| *spot != Spot::Lost) {
            return Ok(scene);
        }
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt(format!("找不到键盘光标，停在：{}", scene.describe())));
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 候选是否为末页最后一项的拼音原文。个别生僻字会被读成单个字母，因此多字母时才允许读错一处。
fn is_raw_pinyin(text: &str, pinyin: &str) -> bool {
    text.eq_ignore_ascii_case(pinyin)
        || (pinyin.len() > 1
            && text.len() > 1
            && text.is_ascii()
            && alike(&text.to_ascii_lowercase(), pinyin))
}

/// SPEC-35：打一个字的拼音，从第一个候选起顺着找。返回 `false` 表示输入框与预期不符，应删掉重输。
fn type_one(
    console: &mut impl Console,
    before: &str,
    (character, pinyin): (char, &str),
    quick: bool,
) -> Result<bool, WorkflowFailure> {
    let mut spelled = before.to_owned();
    let mut at = match spot(&wait_for_spot(console)?) {
        Some(&Spot::Key(row, col)) if quick => Some((row, col)),
        _ => None,
    };
    for letter in pinyin.chars() {
        let target = KEYS
            .iter()
            .enumerate()
            .find_map(|(row, keys)| keys.find(letter).map(|col| (row as u8, col as u8)))
            .ok_or_else(|| halt(format!("键盘上没有 {letter}")))?;
        spelled.push(letter);
        // 键位固定，从已知位置整串连打，打完再核对。
        if let Some((row, col)) = at.replace(target).filter(|_| quick) {
            let down = if row < target.0 { Key::Down } else { Key::Up };
            let right = if col < target.1 {
                Key::Right
            } else {
                Key::Left
            };
            let moves = std::iter::repeat_n(down, row.abs_diff(target.0).into())
                .chain(std::iter::repeat_n(right, col.abs_diff(target.1).into()));
            for key in moves.chain([Key::A]) {
                console.press(key)?;
                console.wait_ms(GAP_MS)?;
            }
            continue;
        }
        go_to_key(console, target)?;
        press_until(
            console,
            (Key::A, RETRY_MS),
            "输入拼音",
            |scene| typed(scene).is_some() && !reads(scene, &spelled),
            |scene| reads(scene, &spelled),
        )?;
    }
    let start = console.now_ms();
    let scene = loop {
        let scene = console.look()?;
        if reads(&scene, &spelled) {
            break scene;
        }
        if console.now_ms().saturating_sub(start) >= RETRY_MS {
            return Ok(false);
        }
        console.wait_ms(SETTLE_MS)?;
    };

    let mut scene = scene;
    let mut old: Option<Vec<Candidate>> = None;
    let mut pages = 0;
    for _ in 0..MAX_PAGES * 3 {
        let left = match spot(&scene) {
            Some(Spot::Candidate { text, .. }) if text.chars().eq([character]) => {
                return pick(console, &scene, format!("{before}{character}"));
            }
            Some(&Spot::Candidate { left, .. }) => left,
            // 键盘最上一行再往上就是候选栏，落在正上方的候选上。
            Some(&Spot::Key(row, _)) => {
                if pages > MAX_TRIES {
                    return Err(halt(format!("拼音 {pinyin} 没有候选字")));
                }
                pages += 1;
                scene = glide(console, (Key::Up, usize::from(row) + 1), |scene| {
                    matches!(spot(scene), Some(Spot::Candidate { .. }))
                })?;
                continue;
            }
            _ => {
                scene = wait_for_spot(console)?;
                continue;
            }
        };
        // 一张截图认完整页候选，再一次连按过去。
        let bar = console.candidates()?;
        // 选框比文字靠左，第一个在选框左缘右侧的就是当前候选。
        let Some(at) = bar.iter().position(|item| item.x > left) else {
            scene = wait_for_spot(console)?;
            continue;
        };
        if let Some(to) = bar
            .iter()
            .position(|item| item.text.chars().eq([character]))
        {
            let key = if to < at { Key::Left } else { Key::Right };
            // 光标所在的字单独读错时再看一次，不必移动。
            scene = glide(
                console,
                (key, to.abs_diff(at)),
                |scene| matches!(spot(scene), Some(Spot::Candidate { text, .. }) if text.chars().eq([character])),
            )?;
            continue;
        }
        if bar
            .last()
            .is_some_and(|item| is_raw_pinyin(&item.text, pinyin))
        {
            // SPEC-35：翻到最后一页仍未找到，按约定停下，不选相近的字。
            return Err(halt(format!(
                "拼音 {pinyin} 的候选已翻到最后，没有找到“{character}”"
            )));
        }
        if old.as_ref() != Some(&bar) {
            pages += 1;
            if pages > MAX_PAGES {
                break;
            }
        }
        // 从最右一个再往右就翻到下一页的第一个。
        let first = bar[0].x;
        scene = glide(console, (Key::Right, bar.len() - at), |scene| {
            at > 0 && matches!(spot(scene), Some(Spot::Candidate { left, .. }) if *left < first)
        })?;
        old = Some(bar);
    }
    Err(halt(format!(
        "拼音 {pinyin} 的候选太多，没有找到“{character}”"
    )))
}

/// 选定光标所在的候选，再收起联想词。返回输入框是否与预期相同。
fn pick(
    console: &mut impl Console,
    scene: &Scene,
    expected: String,
) -> Result<bool, WorkflowFailure> {
    let old = shown(scene);
    let scene = press_until(
        console,
        (Key::A, RETRY_MS),
        "选字",
        |scene| shown(scene) == old,
        |scene| typed(scene).is_some() && shown(scene) != old,
    )?;
    // 选字后光标留在联想词上，此时再按 A 会多打字，先回到键盘收起联想词。
    let mut scene = scene;
    for _ in 0..MAX_TRIES {
        if !matches!(spot(&scene), Some(Spot::Candidate { .. })) {
            break;
        }
        scene = glide(console, (Key::Down, 1), |scene| {
            matches!(spot(scene), Some(Spot::Key(..)))
        })?;
    }
    let scene = wait_for(console, "取名键盘", |scene| typed(scene).is_some())?;
    Ok(reads(&scene, &expected))
}

/// 用 B 逐个删空输入框。
fn clear(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    for _ in 0..40 {
        let scene = wait_for(console, "取名键盘", |scene| typed(scene).is_some())?;
        if typed(&scene) == Some("") {
            return Ok(());
        }
        let old = shown(&scene);
        press_until(
            console,
            (Key::B, RETRY_MS),
            "删除",
            |scene| typed(scene) != Some("") && shown(scene) == old,
            |scene| typed(scene) == Some("") || typed(scene).is_some() && shown(scene) != old,
        )?;
    }
    Err(halt("输入框删不空"))
}

fn type_name(console: &mut impl Console, plan: &TrainerPlan) -> Result<(), WorkflowFailure> {
    'attempt: for attempt in 0..3 {
        if attempt > 0 {
            // 有按键丢失，改为每打一个字母都核对。
            console.say("输入框与名字不符，删掉重输".into());
            clear(console)?;
        }
        let mut done = String::new();
        for (&character, pinyin) in plan.name.iter().zip(&plan.pinyin) {
            if !type_one(console, &done, (character, pinyin), attempt == 0)? {
                continue 'attempt;
            }
            done.push(character);
            console.say(format!("已输入：{done}"));
        }
        return Ok(());
    }
    Err(halt("重输后名字仍不符"))
}

/// 推进对话、字幕和战斗，直到 `done`。同一画面确认两次才按，长时间没有反应才补按。
fn talk(
    console: &mut impl Console,
    what: &str,
    mut done: impl FnMut(&Scene, u64) -> bool,
) -> Result<Scene, WorkflowFailure> {
    let words = |scene: &Scene| match scene {
        // 光标停在“否”上时按 A 会拒绝，交给调用方处理。
        Scene::Dialog {
            choice: Some(false),
            ..
        } => None,
        Scene::Dialog { text, .. } | Scene::Caption(text) => Some(text.clone()),
        // 只有一个选项，招式用第一个。
        Scene::Battle { moves } => Some(if *moves { "招式" } else { "战斗" }.into()),
        Scene::Experience => Some("等级".into()),
        _ => None,
    };
    let start = console.now_ms();
    let mut last = None;
    let mut page: Option<String> = None;
    let (mut seen_at, mut pressed_at, mut progressed_at) = (start, start, start);
    loop {
        let scene = console.look()?;
        let now = console.now_ms();
        if done(&scene, now) {
            return Ok(scene);
        }
        if now.saturating_sub(progressed_at) > STUCK_MS {
            return Err(halt(format!("等不到{what}，停在：{}", scene.describe())));
        }
        if last.as_ref() != Some(&scene) {
            seen_at = now;
        } else if let Some(text) = words(&scene) {
            // 只有标点或一个字的页面分不出是不是还在逐字显示，停留一会儿再按。
            let blank = text.chars().count() < 2;
            // 逐字显示停顿时先读到半句，整句出现后仍是同一页。
            let fresh = !blank
                && page
                    .as_ref()
                    .is_none_or(|page| !begins_with(&text, page) && !alike(page, &text));
            let idle = now.saturating_sub(seen_at.max(pressed_at));
            if fresh || idle >= if blank { MOVE_RETRY_MS } else { 2 * RETRY_MS } {
                console.press(Key::A)?;
                if fresh {
                    progressed_at = now;
                }
                if !blank {
                    page = Some(text);
                }
                pressed_at = console.now_ms();
                last = None;
                console.wait_ms(POLL_MS)?;
                continue;
            }
        }
        last = Some(scene);
        console.wait_ms(POLL_MS)?;
    }
}

/// 从名字确认推进到劲敌取名菜单。中间依次有四句话，确认框按一下到第一句。
fn talk_to_rival(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    const TALK: [&str; 4] = ["你叫", "好名字", "朋友", "告诉我"];
    let start = console.now_ms();
    let mut pacer = Pacer::default();
    let mut asked = false;
    loop {
        let seen_at = console.now_ms();
        let scene = console.look()?;
        let now = console.now_ms();
        let left = match &scene {
            Scene::Rival(Some(_)) => return Ok(()),
            Scene::Dialog {
                choice: Some(true), ..
            } => {
                // 确认框残留时不能再按一轮，按键丢失才补一下。
                let first = !std::mem::replace(&mut asked, true);
                if first {
                    TALK.len() as u32
                } else {
                    pacer.allowed(&TALK, "", seen_at)
                }
            }
            Scene::Dialog { text, .. } => pacer.allowed(&TALK, text, seen_at),
            _ => 0,
        };
        if now.saturating_sub(start) > STUCK_MS {
            return Err(halt(format!(
                "等不到劲敌取名菜单，停在：{}",
                scene.describe()
            )));
        }
        // 离菜单还有几句就最多按几下，刚按过还没显示出来的先扣掉。
        for _ in 0..left {
            console.press(Key::A)?;
            pacer.sent(console.now_ms());
            console.wait_ms(GAP_MS)?;
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 连按 A 推进对话、字幕和战斗，每几下看一次画面，直到 `done`。
/// 没有文字时不按，因此只在加载。光标停在“否”上时也不按，交给调用方处理。
/// `idle` 给出按键后，没有文字的画面停留一会儿就按它。按 X 能打开菜单，就说明已经可以走动。
fn hurry(
    console: &mut impl Console,
    what: &str,
    mut idle: impl FnMut(&Scene) -> Option<Key>,
    done: impl Fn(&Scene) -> bool,
) -> Result<Scene, WorkflowFailure> {
    let mut progressed_at = console.now_ms();
    let (mut last, mut quiet, mut try_key) = (None, None, None);
    loop {
        let scene = console.look()?;
        let now = console.now_ms();
        if done(&scene) {
            return Ok(scene);
        }
        try_key = try_key.or_else(|| idle(&scene));
        if scene != Scene::Other && last.as_ref() != Some(&scene) {
            progressed_at = now;
        }
        if now.saturating_sub(progressed_at) > STUCK_MS {
            return Err(halt(format!("等不到{what}，停在：{}", scene.describe())));
        }
        match &scene {
            Scene::Other => {
                // 文字刚消失时很快就试，之后隔久一点，免得关掉晚出来的菜单。
                let (since, wait) = *quiet.get_or_insert((now, QUIET_MS));
                if let Some(key) = try_key
                    && now - since >= wait
                {
                    console.press(key)?;
                    // 期间只看画面不按 A，否则会选中菜单里的项目。
                    quiet = Some((console.now_ms(), 2 * FREE_MS));
                }
            }
            Scene::Dialog {
                choice: Some(false),
                ..
            } => quiet = None,
            Scene::Dialog { .. } | Scene::Caption(_) | Scene::Battle { .. } | Scene::Experience => {
                quiet = None;
                for _ in 0..HURRY {
                    console.press(Key::A)?;
                    console.wait_ms(GAP_MS)?;
                }
            }
            _ => quiet = None,
        }
        last = Some(scene);
        console.wait_ms(SETTLE_MS)?;
    }
}

/// SPEC-35：从选定主角推进到卧室。名字核对两次，劲敌用默认名“久司”，最后改好设置。
fn finish(console: &mut impl Console, plan: &TrainerPlan) -> Result<(), WorkflowFailure> {
    let name: String = plan.name.iter().collect();
    wait_for(console, "取名键盘", |scene| spot(scene).is_some())?;
    type_name(console, plan)?;
    press_until(
        console,
        (Key::Plus, RETRY_MS),
        "确认名字",
        |scene| reads(scene, &name),
        |scene| !matches!(scene, Scene::Keyboard { .. } | Scene::Other),
    )?;
    let asked = wait_for(console, "名字确认", |scene| {
        matches!(
            scene,
            Scene::Dialog {
                choice: Some(_),
                ..
            }
        )
    })?;
    if !matches!(&asked, Scene::Dialog { text, .. } if text.contains(&name)) {
        return Err(halt(format!("游戏显示的名字与“{name}”不符，未选择“是”")));
    }
    console.say(format!("名字已确认：{name}"));
    // 劲敌菜单默认停在自行取名上，多按 A 会误进键盘。按到菜单还有几句，就最多连按几下。
    talk_to_rival(console)?;
    press_until(
        console,
        (Key::Down, MOVE_RETRY_MS),
        "选择劲敌名字",
        |scene| *scene == Scene::Rival(Some(0)),
        |scene| *scene == Scene::Rival(Some(1)),
    )?;
    press_until(
        console,
        (Key::A, RETRY_MS),
        "确认劲敌名字",
        |scene| *scene == Scene::Rival(Some(1)),
        |scene| matches!(scene, Scene::Dialog { .. }),
    )?;
    // 之后到卧室都没有需要选择的画面。多按的 A 在卧室里至多翻开一段说明，也会一并按掉。
    hurry(
        console,
        "卧室",
        |_| Some(Key::X),
        |scene| matches!(scene, Scene::Menu { .. }),
    )?;
    change_settings(console)
}

/// SPEC-35：在 X 菜单的设置里把语速调到快、不看对战动画、关闭自动记录，保存后回到卧室。
/// 全程不按 R，不会存档。各项位置固定，一次连按改完，保存前再核对，多改或漏改都放弃重来。
fn change_settings(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let menu = |scene: &Scene| matches!(scene, Scene::Menu { .. });
    let page = |scene: &Scene| matches!(scene, Scene::Settings { choice: false, .. });
    let asked = |scene: &Scene| matches!(scene, Scene::Settings { choice: true, .. });
    press_until(
        console,
        (Key::X, RETRY_MS),
        "打开菜单",
        |scene| matches!(scene, Scene::Other),
        menu,
    )?;
    let mut saved = false;
    for _ in 0..MAX_SETTINGS {
        press_until(
            console,
            (Key::Right, RETRY_MS),
            "选择设置",
            |scene| {
                matches!(
                    scene,
                    Scene::Menu {
                        settings: false,
                        ..
                    }
                )
            },
            |scene| matches!(scene, Scene::Menu { settings: true, .. }),
        )?;
        press_until(
            console,
            (Key::A, RETRY_MS),
            "打开设置",
            |scene| matches!(scene, Scene::Menu { settings: true, .. }),
            page,
        )?;
        // 页面淡入时按键无效，第一行的说明完整显示后才能连按。
        wait_for(
            console,
            "设置页",
            |scene| matches!(scene, Scene::Settings { hint, choice: false, .. } if hint.contains("速度")),
        )?;
        // 语速在第一行，移到自动记录时会滚出画面，先单独核对。
        let good = shows(console, &[Key::Right], |scene| {
            matches!(scene, Scene::Settings { right: 0b1, .. })
        })? && {
            use Key::{Down, Right};
            // 第 3 行对战动画，第 8 行自动记录。此时画面从第 2 行开始显示。
            shows(
                console,
                &[Down, Down, Right, Down, Down, Down, Down, Down, Right],
                |scene| matches!(scene, Scene::Settings { hint, right: 0b100_0010, .. } if hint.contains("自动记录")),
            )?
        };
        // 没有任何改动时按 B 会直接退出，不出现确认。
        let next = press_until(console, (Key::B, RETRY_MS), "退出设置", page, |scene| {
            menu(scene) || asked(scene)
        })?;
        if menu(&next) {
            continue;
        }
        if !good {
            // 此处按 B 等于选“否”，改动全部作废。
            press_until(console, (Key::B, RETRY_MS), "放弃设置", asked, menu)?;
            continue;
        }
        let changed = |scene: &Scene| matches!(scene, Scene::Settings { hint, choice: false, .. } if hint.contains("已更改"));
        press_until(console, (Key::A, RETRY_MS), "保存设置", asked, changed)?;
        // 提示还在逐字显示时，第一下只会让它显示完。
        press_until(console, (Key::A, MOVE_RETRY_MS), "返回菜单", changed, menu)?;
        saved = true;
        break;
    }
    if !saved {
        return Err(halt("语速、对战动画或自动记录没有改成，请手动检查"));
    }
    console.say("已把语速调到快，不看对战动画，并关闭自动记录".into());
    press_until(console, (Key::B, RETRY_MS), "关闭菜单", menu, |scene| {
        *scene == Scene::Other
    })?;
    Ok(())
}

/// 连按一串键，等画面符合 `expected`。按键都已生效仍不符时返回 `false`。
fn shows(
    console: &mut impl Console,
    keys: &[Key],
    expected: impl Fn(&Scene) -> bool,
) -> Result<bool, WorkflowFailure> {
    for &key in keys {
        console.press(key)?;
        console.wait_ms(GAP_MS)?;
    }
    let pressed_at = console.now_ms();
    loop {
        if expected(&console.look()?) {
            return Ok(true);
        }
        if console.now_ms().saturating_sub(pressed_at) >= RETRY_MS {
            return Ok(false);
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

struct LiveConsole<'a, 'b> {
    phase: Phase,
    ctx: &'a AutomationContext<'b>,
    key: &'a RoundKey,
    lease: &'a ControllerLease,
    ocr: &'a dyn OcrEngine,
    cursor: FrameCursor<'a>,
    not_before: u64,
}

impl LiveConsole<'_, '_> {
    /// 按住 `ms` 毫秒后松开，途中停止时也会松开。
    fn hold(&mut self, key: Key, ms: u64) -> Result<(), WorkflowFailure> {
        let hat = |hat| SwitchReport {
            hat,
            ..SwitchReport::NEUTRAL
        };
        let report = match key {
            Key::A => button(SwitchButton::A),
            Key::B => button(SwitchButton::B),
            Key::X => button(SwitchButton::X),
            Key::Home => button(SwitchButton::Home),
            Key::R => button(SwitchButton::R),
            Key::Plus => button(SwitchButton::Plus),
            Key::Up => hat(HatDir::Up),
            Key::Down => hat(HatDir::Down),
            Key::Left => hat(HatDir::Left),
            Key::Right => hat(HatDir::Right),
        };
        self.ctx.check()?;
        let sent = self.ctx.action_context().tap_report(self.lease, report, ms);
        self.ctx.with_action(sent)?;
        self.not_before = self.now_ms();
        Ok(())
    }

    /// 等到下一张按键之后采集的画面。
    fn frame(&mut self) -> Result<Arc<RawFrame>, WorkflowFailure> {
        self.ctx.check()?;
        let deadline = self.now_ms().saturating_add(STUCK_MS);
        match self
            .cursor
            .next(self.ctx.action_context(), self.not_before, deadline)
        {
            Err(ActionError::TimedOut) => Err(halt("采集画面长时间没有更新")),
            result => self.ctx.with_action(result),
        }
    }
}

impl Console for LiveConsole<'_, '_> {
    fn now_ms(&self) -> u64 {
        self.ctx.clock.now_ms()
    }

    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        let frame = self.frame()?;
        let scene = recognize(&frame, self.ocr)?;
        // 识别期间可能停止或换了设备，结果不能再用来按键。
        self.ctx.check()?;
        Ok(scene)
    }

    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        self.hold(key, HOLD_MS)
    }

    fn stride(&mut self, leg: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        let before = story::luma_grid(self.frame()?.as_ref())?;
        if let Some((key, cells)) = leg {
            self.hold(key, story::hold_ms(cells))?;
        }
        story::judge(&before, self.now_ms(), || {
            let frame = self.frame()?;
            Ok((
                frame.captured_at_ms,
                story::luma_grid(&frame)?,
                find_bdsp_dialog_box(&frame)?.is_some(),
            ))
        })
    }

    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        let frame = self.frame()?;
        let screen = recognize_screen(&frame, self.ocr)?;
        self.ctx.check()?;
        Ok(screen)
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        let frame = self.frame()?;
        let bar = candidates(&frame, self.ocr)?;
        self.ctx.check()?;
        Ok(bar)
    }

    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.ctx.wait_ms(ms)
    }

    fn say(&mut self, text: String) {
        self.ctx.sink.on_log(
            self.phase,
            "naming",
            Some(self.key),
            AutomationLogLevel::Info,
            text,
        );
    }
}

impl wipe::Shell for LiveConsole<'_, '_> {
    fn system(&mut self) -> Result<wipe::System, WorkflowFailure> {
        let frame = self.frame()?;
        let seen = wipe::recognize_system(&frame, self.ocr)?;
        // 识别期间可能停止或换了设备，结果不能再用来按键。
        self.ctx.check()?;
        Ok(seen)
    }
}

impl park::Stage for LiveConsole<'_, '_> {
    fn view(&mut self) -> Result<park::View, WorkflowFailure> {
        let frame = self.frame()?;
        let seen = park::recognize_view(&frame, self.ocr)?;
        // 识别期间可能停止或换了设备，结果不能再用来按键。
        self.ctx.check()?;
        Ok(seen)
    }

    fn warn(&mut self, text: String) {
        self.ctx.sink.on_log(
            self.phase,
            "naming",
            Some(self.key),
            AutomationLogLevel::Warn,
            text,
        );
    }
}

impl catch::Arena for LiveConsole<'_, '_> {
    fn sight(&mut self) -> Result<catch::Sight, WorkflowFailure> {
        let frame = self.frame()?;
        let seen = catch::recognize_sight(&frame, self.ocr)?;
        // 识别期间可能停止或换了设备，结果不能再用来按键。
        self.ctx.check()?;
        Ok(seen)
    }

    fn caution(&mut self, text: String) {
        park::Stage::warn(self, text);
    }
}

impl dex::Reader for LiveConsole<'_, '_> {
    fn page(&mut self) -> Result<dex::Page, WorkflowFailure> {
        let frame = self.frame()?;
        let seen = dex::recognize_page(&frame, self.ocr)?;
        // 识别期间可能停止或换了设备，结果不能再用来按键。
        self.ctx.check()?;
        Ok(seen)
    }

    fn bar(&mut self) -> Result<Option<dex::Bar>, WorkflowFailure> {
        dex::recognize_bar(self.frame()?.as_ref())
    }

    fn lean(&mut self, lean: dex::Lean) -> Result<(), WorkflowFailure> {
        self.ctx.check()?;
        let right = SwitchReport {
            left_stick: StickPos { x: 255, y: 128 },
            right_stick: StickPos { x: 255, y: 128 },
            ..SwitchReport::NEUTRAL
        };
        match lean {
            dex::Lean::Off => self.lease.send_report(SwitchReport::NEUTRAL)?,
            dex::Lean::Right => self.lease.send_report(right)?,
            dex::Lean::Wrap => {
                self.lease.send_report(SwitchReport {
                    hat: HatDir::Down,
                    ..right.clone()
                })?;
                self.ctx.wait_ms(50)?;
                self.lease.send_report(right)?;
            }
        }
        self.not_before = self.now_ms();
        Ok(())
    }
}

/// 在实机上执行一段流程，返回前归中交还租约。失败时停在当前画面并保留现场，不再按键。
fn on_live<T>(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    phase: Phase,
    lease: ControllerLease,
    run: impl FnOnce(&mut LiveConsole<'_, '_>) -> Result<T, WorkflowFailure>,
) -> Result<T, WorkflowFailure> {
    let result = ctx
        .ocr
        .ok_or_else(|| halt("需要文字识别，OCR 引擎尚未就绪"))
        .and_then(|ocr| {
            run(&mut LiveConsole {
                phase,
                ctx,
                key,
                lease: &lease,
                ocr: ocr.as_ref(),
                cursor: FrameCursor::new(ctx.frame_hub.as_ref(), ctx.expected_video_gen),
                not_before: ctx.clock.now_ms(),
            })
        });
    let released = lease.release_neutral().map_err(WorkflowFailure::from);
    if result.is_err() {
        // 现场画面只供玩家排查，保存失败不能掩盖停机原因。
        let _ = ctx.preserve_frame(key);
    }
    let value = result?;
    released?;
    Ok(value)
}

/// SPEC-35/36：号码确定后取名、改设置，再推进到第一场战斗之后，返回游戏里显示的 ID。
/// 沿用选主角的租约。号码在选定主角时已定，因此停机时提醒玩家可以手动做完，不必重来。
pub(crate) fn finish_naming(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    plan: &TrainerPlan,
    lease: ControllerLease,
) -> Result<u32, WorkflowFailure> {
    on_live(ctx, key, Phase::Naming, lease, |console| {
        finish(console, plan)?;
        story::run(console)
    })
    .map_err(|mut error| {
        if error.code == StopCode::ScriptError {
            error.message += "。号码在选定主角时已确定，可在当前画面手动继续";
        }
        error
    })
}

/// SPEC-37：御三家每轮读回湖口存档，推进到可以测种的对话并放大画面。
pub(crate) fn reload_starter(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
) -> Result<(), WorkflowFailure> {
    on_live(ctx, key, Phase::SeedScript, ctx.lease()?, |console| {
        reload::reload(console)
    })
}

/// 钓竿在快捷道具里的方向，只能是上、下、左、右。
fn rod_key(rod: HatDir) -> Result<Key, WorkflowFailure> {
    Ok(match rod {
        HatDir::Up => Key::Up,
        HatDir::Right => Key::Right,
        HatDir::Down => Key::Down,
        HatDir::Left => Key::Left,
        _ => return Err(halt("钓竿方向只能是上、下、左、右")),
    })
}

/// SPEC-43：推进 `frames` 帧够不够翻一页图鉴。不够时应原地等待。
pub(crate) use dex::worthwhile as dex_worthwhile;

/// SPEC-43：翻图鉴推进约 `frames` 帧，停在使用钓竿后的对话。调用前须已退出放大，
/// `zoom` 为真时最后重新放大。`scale` 为实测推进量与脚本估计值之比。
/// 返回按估计值合计的帧数，未乘比例。
pub(crate) fn flip_dex(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    rod: HatDir,
    frames: u64,
    scale: f64,
    zoom: bool,
) -> Result<u64, WorkflowFailure> {
    let rod = rod_key(rod)?;
    on_live(ctx, key, Phase::Advance, ctx.lease()?, |console| {
        let flipped = dex::flip(console, rod, frames, scale);
        if flipped.is_err() {
            // 失败时摇杆可能还推着，须先归中才能交还。
            let _ = console.lease.send_report(SwitchReport::NEUTRAL);
        }
        let flipped = flipped?;
        if zoom {
            park::zoom(console)?;
        }
        Ok(flipped)
    })
}

/// SPEC-41：地面定点每轮读回目标附近的存档，停在使用钓竿后的对话并放大画面。
/// `rod` 为钓竿在快捷道具里的方向，只能是上、下、左、右。
pub(crate) fn reload_park(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    rod: HatDir,
) -> Result<(), WorkflowFailure> {
    let rod = rod_key(rod)?;
    on_live(ctx, key, Phase::SeedScript, ctx.lease()?, |console| {
        park::reload(console, rod)
    })
}

/// SPEC-42：石台宝可梦未出闪时用大师球捉住，打开它的训练家笔记供反查。
/// 返回 `false` 表示没有捉进队伍，本轮不能反查，原因已写入日志。
pub(crate) fn catch_for_notes(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    species: u16,
) -> Result<bool, WorkflowFailure> {
    let name =
        bdsp_rng::species::species_name(species).ok_or_else(|| halt("没有这只宝可梦的名字"))?;
    on_live(ctx, key, Phase::Reverse, ctx.lease()?, |console| {
        catch::run(console, name)
    })
}

/// SPEC-37：御三家未出闪时打完战斗，打开训练家笔记供反查。
pub(crate) fn open_starter_notes(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
) -> Result<(), WorkflowFailure> {
    on_live(ctx, key, Phase::Reverse, ctx.lease()?, |console| {
        reload::open_notes(console)
    })
}

/// SPEC-36：号码不符时关闭游戏，删除 `owner` 本轮新建的存档，停在桌面等待重新开局。
pub(crate) fn wipe_save(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    owner: &SaveOwner,
) -> Result<(), WorkflowFailure> {
    on_live(ctx, key, Phase::SeedScript, ctx.lease()?, |console| {
        wipe::wipe(console, owner)
    })
}

/// SPEC-33：上一轮在取名之前结束时没有存档，关闭游戏后停在桌面等待重新开局。
pub(crate) fn close_running_game(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
) -> Result<(), WorkflowFailure> {
    on_live(ctx, key, Phase::SeedScript, ctx.lease()?, |console| {
        reload::close_game(console)
    })
}

mod catch;
mod dex;
mod park;
mod reload;
mod story;
mod wipe;
use story::Stride;

#[cfg(test)]
mod tests;
