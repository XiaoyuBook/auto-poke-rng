//! 英文 1080p 画面缩到 320×180 后定位页面，设置和快捷仍按原尺寸的包内标签打分。
use super::{Look, Screen};
use crate::{
    console::{Console, system_label},
    map_reference::LumaGrid,
};
use std::fmt::Write;

/// FRLG-01：取消、关闭按钮上沿的矩形，单位为 320×180 缩略图像素。发键前分别复核。
pub const CLOSE_EDGES: [[u32; 4]; 2] = [[74, 116, 72, 1], [164, 116, 72, 1]];

const HOME: [&str; 6] = [
    "主页_NS2",
    "正确退出_NS2",
    "HOME_BUFFER正确退出_NS2",
    "错误退出_NS2",
    "正在关闭",
    "正在关闭_暗",
];
const SHORTCUT: [&str; 3] = ["快捷第一位", "快捷第二位", "快捷第三位"];
const OPTIONS: [&[&str]; 4] = [
    &["TEXT_SPEED_FAST", "TEXT_SPEED_MID", "TEXT_SPEED_SLOW"],
    &["BATTLE_SCENE_OFF", "BATTLE_SCENE_ON"],
    &["SOUND_MONO", "SOUND_STEREO"],
    &["BUTTON_MODE_HELP", "BUTTON_MODE_LA", "BUTTON_MODE_LR"],
];

/// 准入时需要校验的同帧图像标签，缺项或不可执行应拒绝启动。
pub fn labels(console: Console) -> impl Iterator<Item = &'static str> {
    HOME.into_iter()
        .chain(SHORTCUT)
        .chain(OPTIONS.into_iter().flatten().copied())
        .map(move |name| system_label(console, name))
}

/// HOME 上 Nintendo Switch Online 图标的标签。两种主机的位置和大小不同，据此看得出是哪一种。
pub fn home_label(console: Console) -> &'static str {
    system_label(console, HOME[0])
}

/// #46：该主机还缺的系统画面样本，按 [`PATCHES`] 里的名称逐个列出。
///
/// 前七块样本（HOME、关闭确认、选择用户）都录自 Switch 2。两种主机的系统画面布局不同，不能互相代替，
/// 素材包里也没有这些画面。#104：Switch 1 录到之前，HOME 只按图库标签认，见 [`switch_1_home`]；
/// 关闭确认和选择用户不认画面，按键后等满期限。
pub fn missing_samples(console: Console) -> impl Iterator<Item = &'static str> {
    let missing = match console {
        Console::Switch => 7,
        Console::Switch2 => 0,
    };
    PATCHES.into_iter().take(missing).map(|patch| patch.0)
}

// 按下表顺序紧密排列的灰度样本，矩形单位为缩小后的像素。系统页只取标题、提示和操作按钮。
const PATCHES: [(&str, usize, usize, usize, usize); 26] = [
    ("home", 4, 38, 112, 10),
    ("online", 61, 134, 12, 12),
    ("play", 220, 163, 93, 13),
    ("ready", 220, 163, 93, 13),
    ("dialog", 139, 70, 83, 19),
    ("focus", 155, 104, 83, 19),
    ("user", 17, 82, 50, 11),
    ("title", 86, 62, 78, 36),
    ("press", 76, 139, 98, 10),
    ("continue", 54, 13, 59, 15),
    ("badges", 54, 81, 52, 16),
    ("new", 54, 117, 60, 14),
    ("recap", 30, 2, 134, 15),
    ("bag", 229, 42, 24, 15),
    ("option", 229, 90, 40, 16),
    ("items", 39, 11, 77, 15),
    ("candy", 126, 12, 78, 14),
    ("keys", 39, 11, 77, 15),
    ("tv", 126, 12, 71, 14),
    ("sel", 247, 13, 25, 14),
    ("options", 53, 28, 46, 15),
    ("speed", 55, 66, 66, 11),
    ("scene", 55, 80, 82, 11),
    ("sound", 55, 108, 44, 11),
    ("buttons", 55, 122, 79, 11),
    ("cancel", 55, 150, 42, 11),
];

struct Sample {
    hit: bool,
    mean: f64,
    deviation: f64,
    error: f64,
}

fn sample(
    image: &[u8],
    reference: &[u8],
    [x, y, w, h]: [usize; 4],
    name: &str,
    log: &mut String,
) -> Sample {
    let (mut sum, mut target, mut square, mut norm, mut product, mut diff) =
        (0., 0., 0., 0., 0., 0.);
    for row in 0..h {
        let start = (y + row) * 320 + x;
        for (&v, &t) in image[start..start + w].iter().zip(&reference[row * w..]) {
            let (v, t) = (f64::from(v), f64::from(t));
            sum += v;
            target += t;
            square += v * v;
            norm += t * t;
            product += v * t;
            diff += (v - t).abs();
        }
    }
    let n = (w * h) as f64;
    let variance = square - sum * sum / n;
    let energy = (variance * (norm - target * target / n)).sqrt();
    let correlation = if energy > 0. {
        (product - sum * target / n) / energy
    } else {
        0.
    };
    write!(log, " {name}={correlation:.3}").unwrap();
    Sample {
        hit: correlation > 0.94,
        mean: sum / n,
        deviation: (variance / n).sqrt(),
        error: diff / n,
    }
}

/// FR-80：HOME 未通过原始门槛时对照两块独立锚点，仅用于启动失败提示。
/// 320×180 下半格对应 1080p 偏移 3 像素。诊断不改变页面、焦点或发键判定。
pub fn home_capture_hint(gray: &[u8]) -> Option<&'static str> {
    if gray.len() != 320 * 180 {
        return None;
    }
    // 只取内部像素，避免引入模板矩形以外的背景。两块都须比原样更接近同一变换。
    let fits = |dx: isize, dy: isize| {
        let mut data = include_bytes!("anchors.bin").as_slice();
        for &(_, x, y, w, h) in &PATCHES[..2] {
            let (reference, rest) = data.split_at(w * h);
            data = rest;
            let mut original = 0u32;
            let mut adjusted = 0u32;
            for row in 1..h - 1 {
                for col in 1..w - 1 {
                    let i = row * w + col;
                    let pixel = gray[(y + row) * 320 + x + col];
                    let expected = if dx == 0 && dy == 0 {
                        (16 + u16::from(reference[i]) * 219 / 255) as u8
                    } else {
                        let neighbor = i.wrapping_add_signed(dy * w as isize + dx);
                        reference[i].midpoint(reference[neighbor])
                    };
                    original += u32::from(pixel.abs_diff(reference[i]));
                    adjusted += u32::from(pixel.abs_diff(expected));
                }
            }
            let pixels = ((w - 2) * (h - 2)) as u32;
            if adjusted > 8 * pixels || adjusted + 3 * pixels >= original {
                return false;
            }
        }
        true
    };
    if fits(0, 0) {
        return Some("HOME 疑似保留了 16–235 色阶，请检查采集卡的视频范围转换");
    }
    [(-1, 0), (1, 0), (0, -1), (0, 1)]
        .into_iter()
        .any(|(x, y)| fits(x, y))
        .then_some("HOME 画面疑似偏移，请检查采集缩放、裁切和居中设置")
}

/// #45：HOME 已亮，但选中的不是英文火红时的说明，仅用于启动失败提示，不改变页面和发键判定。
/// 只在方案是火红、Switch 2 时使用，其他方案本来就不核对游戏名。
/// 只看得出“不是火红”：没有叶绿的游戏名样本，认不出选中的是哪一个游戏。
pub fn other_game_hint(gray: &[u8]) -> Option<&'static str> {
    if gray.len() != 320 * 180 {
        return None;
    }
    let mut data = include_bytes!("anchors.bin").as_slice();
    let [title, online, play, ready] = [0, 1, 2, 3].map(|index| {
        let (name, x, y, w, h) = PATCHES[index];
        let (reference, rest) = data.split_at(w * h);
        data = rest;
        sample(gray, reference, [x, y, w, h], name, &mut String::new())
    });
    // 游戏名一栏必须是亮底且有文字，排除转场和还没显示名称的桌面。
    let named = title.mean > 210. && title.deviation > 8.;
    (named && !title.hit && online.hit && online.deviation > 40. && (play.hit || ready.hit))
        .then_some("HOME 选中的可能不是英文火红，请核对选中的游戏和存档的版本")
}

/// Switch 1 的 HOME 上图标的中间部分，单位为缩小后的像素。图标在识别区域内偏移时也落在图标里。
const SWITCH_1_ICON: [usize; 4] = [67, 134, 7, 6];

/// Switch 1 发键前复核的区域：图标、正在游玩的标志、右下角的按键提示，单位为缩小后的像素。
/// 取自图库标签的识别区域。
pub const SWITCH_1_REGIONS: [[u32; 4]; 3] =
    [[64, 130, 13, 12], [45, 100, 35, 9], [217, 163, 11, 4]];

// BAG 和 OPTION 两行文字是否正好在第 `rows` 行，从 0 起。样本取自平时的七行菜单，行距 16，两行在第 2 行和第 5 行。
fn menu_rows(gray: &[u8], rows: [usize; 2], log: &mut String) -> bool {
    let mut data = include_bytes!("anchors.bin").as_slice();
    let mut found = 0;
    for (name, x, y, w, h) in PATCHES {
        let (reference, rest) = data.split_at(w * h);
        data = rest;
        if matches!(name, "bag" | "option") {
            let (own, shown) = if name == "bag" {
                (2, rows[0])
            } else {
                (5, rows[1])
            };
            let y = y + 16 * shown - 16 * own;
            let row = sample(gray, reference, [x, y, w, h], name, log);
            found += u8::from(row.hit && row.mean > 210.);
        }
    }
    found == 2
}

fn mean(gray: &[u8], x: usize, y: usize, w: usize, h: usize) -> f64 {
    let mut sum = 0u32;
    for row in y..y + h {
        sum += gray[row * 320 + x..row * 320 + x + w]
            .iter()
            .map(|&v| u32::from(v))
            .sum::<u32>();
    }
    f64::from(sum) / (w * h) as f64
}

// H15：星光段中间是窄亮带，四周黑边和上下两块蓝底同时稳定。
// 这里仅认画面形状和相对亮度，兼容采集卡的全范围与视频范围。
fn intro(gray: &[u8]) -> bool {
    let bars = [
        mean(gray, 42, 5, 230, 25),
        mean(gray, 42, 147, 230, 25),
        mean(gray, 4, 40, 20, 94),
        mean(gray, 296, 40, 20, 94),
    ];
    let black = bars.into_iter().fold(0., f64::max);
    if black > 24. {
        return false;
    }
    let blue = mean(gray, 36, 40, 248, 12);
    if !(26.0..=54.0).contains(&(blue - black)) || (blue - mean(gray, 36, 124, 248, 11)).abs() > 3.
    {
        return false;
    }
    let mut stars = 0;
    let mut other = 0;
    for (y, row) in gray.chunks_exact(320).enumerate().skip(38).take(99) {
        for &v in &row[32..288] {
            if v > 140 && (54..120).contains(&y) {
                stars += 1;
            } else if (f64::from(v) - blue).abs() > 8. {
                other += 1;
            }
        }
    }
    (24..=1250).contains(&stars) && other < 950
}

/// H22：从 320×180 灰度图读取队伍详情顶部的前三个页签圆点。
/// 只有选中点达到亮屏白电平、其余点符合该页配色时才允许读取，过渡期返回 None。
pub fn summary_page(gray: &[u8]) -> Option<SummaryPage> {
    if gray.len() != 320 * 180 {
        return None;
    }
    let black = mean(gray, 3, 4, 14, 12);
    let dot = |x| mean(gray, x, 6, 4, 5) - black;
    let (first, second, third) = (dot(145), dot(162), dot(180));
    if third > 100. {
        return None;
    }
    if first >= 205. && second <= 100. && (second - third).abs() <= 24. {
        Some(SummaryPage::Info)
    } else if second >= 205. && second - first >= 36. && first - third >= 60. {
        Some(SummaryPage::Stats)
    } else {
        None
    }
}

/// 队伍详情中允许读取的两页，分别显示性格、六项能力。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummaryPage {
    Info,
    Stats,
}

/// H20：320×180 的 TEACHY TV 首屏。上下亮边和暗色说明框限定页面，
/// 六行白字和行距排除进场淡入、退出雪花和节目片头。用局部对比度适应采集卡色阶。
pub fn tv_screen(gray: &[u8]) -> Screen {
    if gray.len() != 320 * 180 {
        return Screen::Unknown;
    }
    let border = mean(gray, 62, 125, 210, 2);
    let bottom = mean(gray, 62, 136, 188, 22);
    let side = mean(gray, 32, 20, 9, 20);
    let page = if border - bottom >= 128. && side - bottom >= 90. && bottom <= 100. {
        Screen::TeachyTv
    } else if (30.0..=55.0).contains(&(border - bottom)) && side - bottom >= 21. && border < 93. {
        Screen::DimTeachyTv
    } else {
        return Screen::Unknown;
    };
    let white = bottom + (border - bottom) * 0.78;
    let bright = |row: usize, lines: usize| {
        gray.chunks_exact(320)
            .skip(row)
            .take(lines)
            .map(|r| r[64..234].iter().filter(|&&v| f64::from(v) > white).count())
            .sum::<usize>()
    };
    if [18, 33, 49, 65, 80, 96]
        .into_iter()
        .all(|row| (110..=540).contains(&bright(row, 11)) && bright(row - 3, 3) < 45)
    {
        page
    } else {
        Screen::Unknown
    }
}

/// H12：在 320×180 灰度图上检查四行版权和行间全黑带。尺寸异常或任一行不匹配均返回 false。
/// 按相对时间观测，不把 Switch 的左上角或右下角标识计入文字。
pub fn copyright(gray: &[u8]) -> bool {
    if gray.len() != 320 * 180 || mean(gray, 125, 53, 22, 10) > 30. {
        return false;
    }
    for y in [53, 70, 87, 105] {
        let mut white = 0;
        for row in gray.chunks_exact(320).skip(y).take(11) {
            white += row[88..232].iter().filter(|&&v| v > 112).count();
        }
        if !(200..=700).contains(&white)
            || mean(gray, 88, y - 5, 144, 3) > 30.
            || mean(gray, 91, y, 26, 10) < 45.
            || mean(gray, 153, y, 48, 10) < 45.
        {
            return false;
        }
    }
    true
}

fn unique(mut hits: impl Iterator<Item = u8>, name: &str) -> Result<Option<u8>, String> {
    let first = hits.next();
    if hits.next().is_some() {
        return Err(format!("{name} 存在多项命中，请手动确认"));
    }
    Ok(first)
}

fn winner(scores: &[i32], name: &str) -> Result<Option<u8>, String> {
    unique(
        (0..scores.len() as u8).filter(|&i| scores[i as usize] >= 95),
        name,
    )
}

/// 同 [`recognize_as`]，按英文火红、Switch 2、已有图鉴的存档认。
pub fn recognize(
    gray: &[u8],
    score: impl FnMut(&str) -> Result<i32, String>,
    log: &mut String,
) -> Result<Screen, String> {
    recognize_as(Look::default(), gray, score, log)
}

// #104：Switch 1 的 HOME 只有图库里的四张标签可用，各项门槛与 Switch 2 相同。`home` 是图标的分数。
// 没有游戏名样本，看不出选中的是哪个游戏；没有按键提示样本，关闭之后只能以“正在游玩”和“正在关闭”
// 都消失为准，等待方仍要求连续三张新帧。
fn switch_1_home(gray: &[u8], home: i32, scores: &[i32], log: &mut String) -> Option<Screen> {
    if home < 95 {
        return None;
    }
    // 相关度不随亮度变化，待机变暗要另看图标的亮度。图标原图这一块的均值约 143。
    let [x, y, w, h] = SWITCH_1_ICON;
    let lit = mean(gray, x, y, w, h);
    write!(log, " 图标亮度={lit:.1}").unwrap();
    if lit < 72. {
        return Some(Screen::DimHome);
    }
    let &[normal, buffered, wrong, ref closing @ ..] = scores else {
        return Some(Screen::Unknown);
    };
    if wrong >= 90 || closing.iter().any(|&v| v >= 95) {
        return Some(Screen::Unknown);
    }
    let playing = normal.max(buffered);
    Some(if playing >= 95 {
        Screen::Playing
    } else if playing < 90 {
        Screen::Closed
    } else {
        Screen::Unknown
    })
}

/// 传入 320×180 灰度及同一帧的原尺寸标签求值器。转场和低分等待新帧，多命中立即失败。
/// 地图因地点而异，这里一律返回 `Unknown`，由 [`with_map`] 对照本次学到的参照。
/// `log` 记录该帧候选分数，供失败截图核对。
///
/// `look` 是本次要认的版本、主机和存档。没有样本的画面返回 `Unknown`，不拿别的样本代替。
pub fn recognize_as(
    look: Look,
    gray: &[u8],
    mut score: impl FnMut(&str) -> Result<i32, String>,
    log: &mut String,
) -> Result<Screen, String> {
    use Screen::*;
    if gray.len() != 320 * 180 {
        return Err("初始化缩略图尺寸错误".into());
    }
    let switch_2 = look.console == Console::Switch2;
    let mut data = include_bytes!("anchors.bin").as_slice();
    let [
        home,
        online,
        play,
        ready,
        dialog,
        focus,
        user,
        title,
        press,
        resume,
        badges,
        new_game,
        recap,
        bag,
        option,
        items,
        candy,
        keys,
        tv,
        sel,
        options,
        speed,
        scene,
        sound,
        buttons,
        cancel,
    ] = PATCHES.map(|(name, x, y, w, h)| {
        let (reference, rest) = data.split_at(w * h);
        data = rest;
        sample(gray, reference, [x, y, w, h], name, log)
    });
    let mut group = |names: &[&str], log: &mut String| -> Result<Vec<i32>, String> {
        names
            .iter()
            .map(|name| {
                let value = score(name)?;
                write!(log, " {name}={value}").unwrap();
                Ok(value)
            })
            .collect()
    };
    if !switch_2 {
        let names = HOME.map(|name| system_label(look.console, name));
        let icon = group(&names[..1], log)?[0];
        let scores = if icon < 95 {
            Vec::new()
        } else {
            group(&names[1..], log)?
        };
        if let Some(page) = switch_1_home(gray, icon, &scores, log) {
            return Ok(page);
        }
    }
    // 以下到 HOME 为止的样本都录自 Switch 2，其他主机不用。
    // FRLG-01：直采白底可达 255，录像约 242。焦点渐变会改变整块相关度，
    // 只在弹窗前景完整、取消侧仍是浅色分隔线、关闭侧上沿明显更深时确认。
    if switch_2 && dialog.hit {
        let [left, right] = CLOSE_EDGES
            .map(|[x, y, w, h]| mean(gray, x as usize, y as usize, w as usize, h as usize));
        write!(
            log,
            " 弹窗={:.1} 取消上沿={left:.1} 关闭上沿={right:.1}",
            dialog.mean
        )
        .unwrap();
        if dialog.mean > 222. && focus.mean > 232. && left > 220. && left - right > 35. {
            return Ok(Close);
        }
    }
    // FRLG-01：选人提示淡入时背景已亮，文字对比度仍不足。完整文字和底部操作提示须同帧出现。
    if switch_2 && user.hit {
        write!(
            log,
            " 选人亮度={:.1} 对比度={:.1}",
            user.mean, user.deviation
        )
        .unwrap();
        if user.mean > 210. && user.deviation > 32. && ready.hit && ready.mean > 210. {
            return Ok(User);
        }
    }
    // H30：待机桌面标题均值约 50，相关度仍达 0.99。三处标志仅用于唤醒，
    // 关闭与启动必须等全亮桌面，再按同帧标签判断正在游玩与焦点。
    // #104：游戏名样本取自火红，叶绿不比对它，只要求这一栏有文字，因此看不出选中的是不是叶绿。
    let named = if look.leaf_green {
        home.mean < 100. || home.deviation > 8.
    } else {
        home.hit
    };
    let named = switch_2 && named;
    if named && home.mean < 100. && online.hit && (play.hit != ready.hit) {
        return Ok(DimHome);
    }
    if named && home.mean > 210. && online.hit && online.deviation > 40. {
        let scores = group(&HOME, log)?;
        if scores[0] < 95 || scores[3] >= 90 || scores[4..].iter().any(|&v| v >= 95) {
            return Ok(Unknown);
        }
        let playing = scores[1].max(scores[2]);
        return Ok(match (play.hit, ready.hit) {
            (true, false) if playing >= 95 => Playing,
            (false, true) if playing < 90 => Closed,
            _ => Unknown,
        });
    }
    let tv_page = tv_screen(gray);
    if tv_page != Unknown {
        return Ok(tv_page);
    }
    if intro(gray) {
        return Ok(Intro);
    }
    if look.knows_title() && title.hit && press.hit && mean(gray, 67, 8, 115, 82) < 126. {
        // H18：待机和标题淡入时，标志相关度也能达到 0.99，但直采对比度约为
        // 正常值的四分之一。按标志区域的亮度标准差区分，兼容黑电平整体偏移。
        write!(log, " 标题对比度={:.1}", title.deviation).unwrap();
        return Ok(if title.deviation < 40. {
            DimTitle
        } else {
            Title
        });
    }
    if resume.hit
        && badges.hit
        && new_game.hit
        && resume.deviation > 44.
        && resume.mean > new_game.mean
    {
        return Ok(Continue);
    }
    if recap.hit && recap.error < 9. {
        return Ok(Recap);
    }
    // 主菜单窗口的上沿固定，少几行就整体上移几行。#104：没有图鉴时，领取御三家之前少两行，之后少一行。
    // 两种菜单的 OPTION 不在同一行，分开返回，首轮检查只接受领取之前的。
    let menu = if look.no_pokedex {
        [2, 1].into_iter().find(|&hidden| {
            menu_rows(
                gray,
                [2 - usize::from(hidden), 5 - usize::from(hidden)],
                log,
            )
        })
    } else if look.safari && menu_rows(gray, [3, 5], log) {
        // #104：园内首行多出 RETIRE、少了 SAVE，仍是七行，只有 BAG 的位置不同。
        Some(0)
    } else {
        (bag.hit && option.hit && bag.mean > 210.).then_some(0)
    };
    if let Some(hidden) = menu {
        let arrows =
            (0u8..7 - hidden).filter(|&i| mean(gray, 222, 12 + 16 * usize::from(i), 8, 9) < 210.);
        let shown = if hidden == 1 { Claimed } else { Menu };
        return Ok(unique(arrows, "菜单光标")?.map_or(Unknown, shown));
    }
    if items.hit && candy.hit && candy.mean > 195. {
        return Ok(Items);
    }
    if keys.hit && tv.hit && tv.mean > 195. {
        let scores = group(&SHORTCUT, log)?;
        return match winner(&scores, "快捷登记")? {
            Some(0) if sel.hit => Ok(Keys),
            Some(1 | 2) => Err("请手动将首行 TEACHY TV 登记为快捷道具".into()),
            _ => Ok(Unknown),
        };
    }
    if options.hit
        && options.mean > 214.
        && speed.hit
        && scene.hit
        && sound.hit
        && buttons.hit
        && cancel.hit
    {
        // FRLG-01：视频色阶拉伸可把普通行从 226 提到 245，高亮从 254 提到 255。
        // 保留亮度下限，同时要求相对本页底色有可辨的唯一高亮，避免把转场当作光标。
        let levels = [0, 1, 2, 3, 4, 5, 6].map(|row| mean(gray, 140, 68 + 14 * row, 20, 6));
        write!(log, " 行亮度={levels:.1?}").unwrap();
        let background = levels.iter().copied().fold(255., f64::min);
        let rows = (0u8..7).filter(|&i| {
            let level = levels[usize::from(i)];
            level > 240. && level - background >= 6.
        });
        let cursor = unique(rows, "OPTION 高亮")?;
        let scores = OPTIONS.map(|names| group(names, log));
        let mut values = [None; 4];
        for (index, candidates) in scores.into_iter().enumerate() {
            values[index] = winner(&candidates?, OPTIONS[index][0])?;
        }
        if let (Some(row), [Some(text), Some(scene), Some(sound), Some(button)]) = (cursor, values)
        {
            return Ok(Options(row, [text, scene, sound, button]));
        }
    }
    Ok(Unknown)
}

#[test]
fn threshold_and_ties() {
    for score in 0..=100 {
        assert_eq!(
            winner(&[94, score, 0], "文字速度").unwrap(),
            (score >= 95).then_some(1)
        );
        assert_eq!(winner(&[95, score, 0], "文字速度").is_err(), score >= 95);
    }
}

/// 其他页面都不符时，与地图参照相符的画面就是地图。`luma` 只在需要比对时求值。
pub fn with_map(
    screen: Screen,
    map: Option<&LumaGrid>,
    luma: impl FnOnce() -> Result<LumaGrid, String>,
) -> Result<Screen, String> {
    match map {
        Some(map) if screen == Screen::Unknown && map.compare(&luma()?).is_map() => Ok(Screen::Map),
        _ => Ok(screen),
    }
}

/// 合成一处地图的 320×180 灰度图，用于亮度、像素格式及交接前换页反例。
pub fn map_fixture() -> Vec<u8> {
    let mut image = vec![0; 320 * 180];
    for (y, row) in image.chunks_exact_mut(320).enumerate() {
        for (x, v) in row[25..295].iter_mut().enumerate() {
            *v = 90 + ((x / 18 * 7 + y / 18 * 5) % 12 * 10) as u8;
        }
    }
    image
}

/// 合成给定名称的灰度锚点，供设备端回放缩放和色阶反例。
pub fn fixture(names: &[&str]) -> Vec<u8> {
    let mut image = vec![0; 320 * 180];
    let mut data = include_bytes!("anchors.bin").as_slice();
    for (name, x, y, w, h) in PATCHES {
        let (reference, rest) = data.split_at(w * h);
        data = rest;
        if names.contains(&name) {
            for row in 0..h {
                let start = (y + row) * 320 + x;
                image[start..start + w].copy_from_slice(&reference[row * w..(row + 1) * w]);
            }
        }
    }
    image
}

#[test]
fn map_accepts_small_luma_offsets_but_rejects_fades() {
    let grid = |gray: &[u8]| LumaGrid::from_gray(gray, 320, 180).map_err(|e| e.to_string());
    let map = grid(&map_fixture()).unwrap();
    for shift in [0, -1, 1, -2, 2, -3, 3, -20, -50] {
        let gray = map_fixture()
            .into_iter()
            .map(|v| v.saturating_add_signed(shift))
            .collect::<Vec<_>>();
        let page = recognize(&gray, |_| panic!(), &mut String::new()).unwrap();
        assert_eq!(page, Screen::Unknown, "没有参照就不能认地图");
        let got = with_map(page, Some(&map), || grid(&gray)).unwrap();
        assert_eq!(got == Screen::Map, shift >= -3, "亮度偏移 {shift}");
    }
}

#[cfg(test)]
mod tests;
