//! 英文 1080p 画面缩到 320×180 后定位页面，设置和快捷仍按原尺寸的包内标签打分。
use super::Screen;
use std::fmt::Write;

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
pub fn labels() -> impl Iterator<Item = &'static str> {
    HOME.into_iter()
        .chain(SHORTCUT)
        .chain(OPTIONS.into_iter().flatten().copied())
}

// 按下表顺序紧密排列的灰度样本，矩形单位为缩小后的像素。系统页只取标题、提示和操作按钮。
const PATCHES: [(&str, usize, usize, usize, usize); 29] = [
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
    ("trainer", 148, 71, 23, 26),
    ("top", 32, 3, 68, 14),
    ("bottom", 32, 145, 66, 20),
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

/// 传入 320×180 灰度及同一帧的原尺寸标签求值器。转场和低分等待新帧，多命中立即失败。
/// `log` 记录该帧候选分数，供失败截图核对。
pub fn recognize(
    gray: &[u8],
    mut score: impl FnMut(&str) -> Result<i32, String>,
    log: &mut String,
) -> Result<Screen, String> {
    use Screen::*;
    if gray.len() != 320 * 180 {
        return Err("初始化缩略图尺寸错误".into());
    }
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
        trainer,
        top,
        bottom,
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
    let mut group = |names: &[&str]| -> Result<Vec<i32>, String> {
        names
            .iter()
            .map(|name| {
                let value = score(name)?;
                write!(log, " {name}={value}").unwrap();
                Ok(value)
            })
            .collect()
    };
    // 系统弹窗和启动过渡也能命中主页标签。标题、前景亮度和操作提示必须同时吻合。
    if dialog.hit && focus.hit && focus.error < 8. {
        return Ok(Close);
    }
    if user.hit && user.error < 8. && ready.hit {
        return Ok(User);
    }
    if home.hit && home.mean > 210. && online.hit && online.deviation > 40. {
        let scores = group(&HOME)?;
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
    if title.hit && press.hit && mean(gray, 67, 8, 115, 82) < 126. {
        return Ok(Title);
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
    if bag.hit && option.hit && bag.mean > 210. {
        let arrows = (0u8..7).filter(|&i| mean(gray, 222, 12 + 16 * usize::from(i), 8, 9) < 210.);
        return Ok(unique(arrows, "菜单光标")?.map_or(Unknown, Menu));
    }
    // 已验证洞窟的静止朝向及上下景物，排除地名、对话、菜单和回忆层。
    // FRLG-01：录制预览比直采对比度更高。用均值下方半个标准差衡量暗部，
    // 给直采约 3 级灰度余量，同时排除淡入帧和待机暗屏。
    if trainer.hit
        && trainer.mean - 0.5 * trainer.deviation > 115.
        && top.hit
        && top.mean > 140.
        && bottom.hit
        && !bag.hit
        && !recap.hit
    {
        return Ok(Map);
    }
    if items.hit && candy.hit && candy.mean > 195. {
        return Ok(Items);
    }
    if keys.hit && tv.hit && tv.mean > 195. {
        let scores = group(&SHORTCUT)?;
        return match winner(&scores, "快捷登记")? {
            Some(0) if sel.hit => Ok(Keys),
            Some(1 | 2) => Err("请手动将首行 TEACHY TV 登记为快捷道具".into()),
            _ => Ok(Unknown),
        };
    }
    if options.error < 6. && speed.hit && scene.hit && sound.hit && buttons.hit && cancel.hit {
        let rows = (0u8..7).filter(|&i| mean(gray, 140, 68 + 14 * usize::from(i), 20, 6) > 240.);
        let cursor = unique(rows, "OPTION 高亮")?;
        let scores = OPTIONS.map(&mut group);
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

// 仅拼出识别所需的灰度块，用于亮度、像素格式及交接前换页反例。
#[cfg(any(test, feature = "testkit"))]
pub fn map_fixture() -> Vec<u8> {
    let mut image = vec![0; 320 * 180];
    let mut data = include_bytes!("anchors.bin").as_slice();
    for (name, x, y, w, h) in PATCHES {
        let (reference, rest) = data.split_at(w * h);
        data = rest;
        if matches!(name, "trainer" | "top" | "bottom") {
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
    for shift in [0, -1, 1, -2, 2, -3, 3, -20, -50] {
        let gray = map_fixture()
            .into_iter()
            .map(|v| v.saturating_add_signed(shift))
            .collect::<Vec<_>>();
        let got = recognize(&gray, |_| panic!(), &mut String::new()).unwrap();
        assert_eq!(got == Screen::Map, shift >= -3, "亮度偏移 {shift}");
    }
}
