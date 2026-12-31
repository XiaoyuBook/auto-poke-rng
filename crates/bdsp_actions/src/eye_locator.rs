//! 在开场画面中自动定位小卡比兽的眼睛，并从当前画面截取临时模板。
//!
//! 游戏里小卡比兽的位置和眼睛固定，画面间的差别来自采集分辨率、黑边与清晰度。
//! 因此以现有模板为样本，在它的固定位置附近换几种比例查找，再按当前像素截取。

use run_kit::timing::{ActionContext, ActionError, FrameCursor, frame_image};
use video_hub::RawFrame;
use vision_ops::pixel::{GrayImage, Rect};

use crate::blink::{BlinkActionError, EyeTemplate};

/// 官方模板标定时的画面高度，单位像素。
const REFERENCE_HEIGHT: f64 = 720.0;
/// 查找范围占画面的比例：左、上、右、下。覆盖小卡比兽头部，并留出采集黑边的偏移。
const SEARCH: [f64; 4] = [0.28, 0.5, 0.52, 0.82];
/// 相对标定比例的微调，容纳采集裁边或加黑边造成的轻微缩放。
const STRETCH: [f64; 7] = [1.0, 0.97, 1.03, 0.94, 1.06, 0.91, 1.09];
/// 睁眼的最低相似度。实机睁眼在换算比例后约 0.98，闭眼和半闭眼低于 0.6。
const MIN_SCORE: f64 = 0.8;
/// 查找时限与确认眨眼的时限，单位毫秒。小卡比兽每 3.33 至 12.33 秒眨一次，确认时限容纳两次。
const FIND_MS: u64 = 10_000;
const CONFIRM_MS: u64 = 30_000;
/// 找到后继续取样的时长，单位毫秒，用来挑出眼睛完全睁开的一帧。
const SETTLE_MS: u64 = 800;

/// 当前画面上定位到的眼睛。模板与识别区均为该画面的原始像素。
#[derive(Debug, Clone)]
pub struct LocatedEye {
    pub template: EyeTemplate,
    pub region: Rect,
    /// 与样本模板的相似度。
    pub score: f64,
}

/// SPEC-34：把按 1280×720 标定的模板与识别区换算到 `height` 行的画面，供自带模板直接使用。
/// 已是 720 行、换算后过小或超出 16:9 画面时返回 `None`，原模板不变。
pub fn scale_to_frame(
    template: &EyeTemplate,
    region: Rect,
    (width, height): (u32, u32),
) -> Result<Option<(EyeTemplate, Rect)>, BlinkActionError> {
    let scale = f64::from(height) / REFERENCE_HEIGHT;
    let size = |value: u32| (f64::from(value) * scale).round() as u32;
    let region = Rect {
        x: size(region.x),
        y: size(region.y),
        width: size(region.width),
        height: size(region.height),
    };
    let (w, h) = (size(template.width()), size(template.height()));
    if scale == 1.0 || w < 4 || h < 4 || !region.fits(width, height) {
        return Ok(None);
    }
    let template = EyeTemplate::new(resize_bilinear(template.image(), w, h)?)?;
    Ok(Some((template, region)))
}

/// 双线性缩放灰度图。盒式滤波放大时会成块，与采集卡的平滑画面相似度偏低。
fn resize_bilinear(image: &GrayImage, width: u32, height: u32) -> Result<GrayImage, ActionError> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let axis = |at: u32, to: u32, from: usize| {
        let place = ((f64::from(at) + 0.5) * from as f64 / f64::from(to) - 0.5)
            .clamp(0.0, (from - 1) as f64);
        let low = place as usize;
        (low, (low + 1).min(from - 1), place - low as f64)
    };
    let mut bytes = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        let (top, bottom, dy) = axis(y, height, h);
        for x in 0..width {
            let (left, right, dx) = axis(x, width, w);
            let at = |x: usize, y: usize| f64::from(image.bytes()[y * w + x]);
            let upper = at(left, top) * (1.0 - dx) + at(right, top) * dx;
            let lower = at(left, bottom) * (1.0 - dx) + at(right, bottom) * dx;
            bytes.push((upper * (1.0 - dy) + lower * dy).round() as u8);
        }
    }
    Ok(GrayImage::new(width, height, bytes)?)
}

/// 在一帧中查找睁开的眼睛。`reference` 可以是官方模板，也可以是玩家在其他分辨率下截取的模板。
/// 画面过小、眼睛闭着或相似度不足时返回 `None`。
pub fn find_munchlax_eye(
    frame: &RawFrame,
    reference: &EyeTemplate,
) -> Result<Option<LocatedEye>, BlinkActionError> {
    let (width, height) = (f64::from(frame.width), f64::from(frame.height));
    let [left, top, right, bottom] = SEARCH;
    let area = Rect {
        x: (width * left) as u32,
        y: (height * top) as u32,
        width: (width * (right - left)) as u32,
        height: (height * (bottom - top)) as u32,
    };
    if area.width == 0 || area.height == 0 {
        return Ok(None);
    }
    let view = frame_image(frame)?;
    let image = view.crop_rgba(area).map_err(ActionError::from)?;
    let mut best: Option<(f64, f64, u32, u32)> = None;
    // 官方模板按 720 行标定，玩家模板通常与当前画面同比例，两种基准都试。
    for base in [height / REFERENCE_HEIGHT, 1.0] {
        for stretch in STRETCH {
            let scale = base * stretch;
            let size = |value: u32| (f64::from(value) / scale).round() as u32;
            let (w, h) = (size(area.width), size(area.height));
            if w < reference.width() || h < reference.height() {
                continue;
            }
            // 缩放画面而不缩放模板，样本的细节保持不变。
            let hit =
                reference.search(&image.resize_box(w, h).map_err(ActionError::from)?.to_gray())?;
            if best.is_none_or(|(score, ..)| hit.score > score) {
                best = Some((hit.score, scale, hit.x, hit.y));
            }
        }
    }
    let Some((score, scale, x, y)) = best.filter(|(score, ..)| *score >= MIN_SCORE) else {
        return Ok(None);
    };
    let size = |value: u32| (f64::from(value) * scale).round() as u32;
    let eye = Rect {
        x: area.x + size(x),
        y: area.y + size(y),
        width: size(reference.width()),
        height: size(reference.height()),
    };
    if !eye.fits(frame.width, frame.height) {
        return Ok(None);
    }
    // 四周各留约五分之一，与官方识别区相当：容得下轻微晃动，又不会匹配到另一只眼睛。
    let (pad_x, pad_y) = (eye.width / 5 + 1, eye.height / 5 + 1);
    let (x, y) = (eye.x.saturating_sub(pad_x), eye.y.saturating_sub(pad_y));
    let region = Rect {
        x,
        y,
        width: (eye.x + eye.width + pad_x).min(frame.width) - x,
        height: (eye.y + eye.height + pad_y).min(frame.height) - y,
    };
    Ok(Some(LocatedEye {
        template: EyeTemplate::new(view.crop_gray(eye).map_err(ActionError::from)?)?,
        region,
        score,
    }))
}

/// 眼睛在当前识别区内的相似度。识别区或模板放不进画面时返回错误。
pub fn eye_score(
    frame: &RawFrame,
    template: &EyeTemplate,
    region: Rect,
) -> Result<f64, BlinkActionError> {
    template.validate_region(region, (frame.width, frame.height))?;
    let roi = frame_image(frame)?
        .crop_gray(region)
        .map_err(ActionError::from)?;
    Ok(template.search(&roi)?.score)
}

/// SPEC-34：查找眼睛、截取临时模板，再等它真的眨过一次（分数降到 `threshold` 以下又恢复）。
/// 最长约 40 秒。没找到或没有等到眨眼返回 `None`，视频断开、换代或停止返回错误。
pub fn locate_munchlax_eye(
    ctx: ActionContext<'_>,
    cursor: &mut FrameCursor<'_>,
    reference: &EyeTemplate,
    threshold: f64,
) -> Result<Option<LocatedEye>, BlinkActionError> {
    let start = ctx.now_ms();
    let mut best: Option<LocatedEye> = None;
    let mut deadline = start + FIND_MS;
    while let Some(frame) = next_frame(ctx, cursor, start, deadline)? {
        let Some(eye) = find_munchlax_eye(&frame, reference)? else {
            continue;
        };
        if best.is_none() {
            deadline = ctx.now_ms() + SETTLE_MS;
        }
        if best.as_ref().is_none_or(|old| eye.score > old.score) {
            best = Some(eye);
        }
    }
    let Some(eye) = best else {
        return Ok(None);
    };
    // 外形相似的静止图案也能通过匹配。只有会眨的才是眼睛，否则后面会空等到采集超时。
    let start = ctx.now_ms();
    let mut closed = false;
    while let Some(frame) = next_frame(ctx, cursor, start, start + CONFIRM_MS)? {
        let open = eye_score(&frame, &eye.template, eye.region)? >= threshold;
        if open && closed {
            return Ok(Some(eye));
        }
        closed |= !open;
    }
    Ok(None)
}

fn next_frame(
    ctx: ActionContext<'_>,
    cursor: &mut FrameCursor<'_>,
    not_before_ms: u64,
    deadline_ms: u64,
) -> Result<Option<std::sync::Arc<RawFrame>>, BlinkActionError> {
    match cursor.next(ctx, not_before_ms, deadline_ms) {
        Ok(frame) => Ok(Some(frame)),
        Err(ActionError::TimedOut) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
