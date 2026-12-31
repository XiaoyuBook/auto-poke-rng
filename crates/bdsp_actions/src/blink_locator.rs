//! 按“会不会眨”在画面中自动寻找眼睛，并截取临时模板、划定识别区。
//!
//! 角色的肤色、瞳色、朝向各不相同，不能靠外形辨认。眼睛只在眨眼的一瞬改变，随即恢复原样，
//! 水面、草丛和呼吸动作都不具备这一特征。

use std::collections::VecDeque;

use run_kit::timing::{ActionError, frame_image};
use video_hub::RawFrame;
use vision_ops::pixel::{Connectivity, GrayImage, Rect, connected_components};

use crate::{
    blink::{BlinkActionError, EyeTemplate},
    eye_locator::eye_score,
};

/// 分析用小图的高度，单位像素。放大四倍时一只眼睛约高二十余像素。
const SMALL_HEIGHT: u32 = 270;
/// 两次取样的最短间隔，单位毫秒。单次眨眼约 0.2 至 0.7 秒，至少取到两帧。
const SAMPLE_MS: u64 = 50;
/// 从睁眼到再次睁眼的最长间隔，单位毫秒，容纳连眨两下。
const BLINK_MS: u64 = 1_100;
/// 眨眼时像素的灰度变化须超过前者，恢复后与眨眼前的差须低于后者。
const CHANGED: u8 = 24;
const RESTORED: u8 = 14;
/// 眼睛在小图中的边长范围，单位像素。
const EYE_SIDE: std::ops::RangeInclusive<u32> = 6..=64;
/// 同时变化的像素超过画面的这一比例时，是镜头移动或闪光，不是眨眼。
const MAX_CHANGED: f64 = 0.04;
/// 睁眼时与临时模板的最低相似度。
const OPEN: f64 = 0.85;
/// 眨眼时在识别区内的最高相似度须低于此值。随呼吸晃动的头发、衣角只是移位，在附近仍能找到相似的一块。
const CLOSED: f64 = 0.6;
/// 候选的上限，防止闪烁的背景占满内存。
const MAX_CANDIDATES: usize = 24;
/// 候选至少观察多少帧才判断它是否经常对不上。
const TRIAL: u32 = 12;
/// 确认前至少观察多久，单位毫秒。呼吸约 2.8 秒一次，帽檐和头发每次有近一秒对不上，
/// 只看几秒会凑够两次“变了又恢复”。看满两次呼吸后，它对得上的时间就明显不够。
const WATCHED_MS: u64 = 6_000;
/// 眼睑、瞳孔和高光常分成几块变化，相距不超过此数的并为一只眼睛，单位为小图像素。
const JOIN: u32 = 2;
/// 模板向眼周多取的比例，由小到大依次尝试。测种只认 0.01 以上的闭眼得分，
/// 模板只有瞳孔时闭眼得分常为负，带上眼周后才稳定为正。
const MARGINS: [f64; 6] = [0.15, 0.3, 0.45, 0.6, 0.8, 1.0];
const CLOSED_FLOOR: f64 = 0.15;
/// 阈值在闭眼与睁眼得分之间的位置。采集帧率低时可能只拍到半闭的一瞬，得分比睁眼低一成多，
/// 阈值须靠近睁眼一侧才不会漏记。
const THRESHOLD_AT: f64 = 0.8;

/// 找到的眼睛。模板与识别区均为该画面的原始像素。
#[derive(Debug, Clone)]
pub struct BlinkingEye {
    pub template: EyeTemplate,
    pub region: Rect,
    /// 介于睁眼与闭眼得分之间的匹配阈值。
    pub threshold: f64,
}

struct Candidate {
    /// 小图中的范围。
    small: Rect,
    template: EyeTemplate,
    region: Rect,
    /// 开始观察和最近一次观察的时刻。
    since: u64,
    latest: u64,
    seen: u32,
    open: u32,
    /// 当前这次闭眼的起点与最低得分。
    closing: Option<(u64, f64)>,
    blinks: u32,
    /// 历次眨眼中最高的闭眼得分，与睁眼时最低的得分。
    closed_score: f64,
    open_score: f64,
}

/// 逐帧寻找眼睛的状态。画面移动或切换后须重新创建。
pub struct BlinkLocator {
    /// 目标眼睛的大致位置，以画面宽高的比例表示。
    expected: (f64, f64),
    /// 允许偏离 `expected` 的最远距离，以画面高度的比例表示。
    reach: f64,
    recent: VecDeque<(u64, GrayImage)>,
    candidates: Vec<Candidate>,
}

impl BlinkLocator {
    pub fn new(expected: (f64, f64), reach: f64) -> Self {
        Self {
            expected,
            reach,
            recent: VecDeque::new(),
            candidates: Vec::new(),
        }
    }

    /// 送入一帧。某处眨过两次、其余时间保持不变时返回该处的眼睛，多处同时满足时取离预期位置最近的一处。
    pub fn push(&mut self, frame: &RawFrame) -> Result<Option<BlinkingEye>, BlinkActionError> {
        let now = frame.captured_at_ms;
        if self
            .recent
            .back()
            .is_some_and(|(at, _)| now.saturating_sub(*at) < SAMPLE_MS)
        {
            return Ok(None);
        }
        let width = (u64::from(frame.width) * u64::from(SMALL_HEIGHT) / u64::from(frame.height))
            .max(1) as u32;
        let small = frame_image(frame)?
            .crop_rgba(Rect::full(frame.width, frame.height))
            .map_err(ActionError::from)?
            .resize_box(width, SMALL_HEIGHT)
            .map_err(ActionError::from)?
            .to_gray();
        for eye in &mut self.candidates {
            eye.track(now, eye_score(frame, &eye.template, eye.region)?);
        }
        // 连眨两下时可能截到闭着的眼睛，它大部分时间都对不上，及早让出位置。
        self.candidates
            .retain(|eye| eye.seen < TRIAL || eye.open * 2 >= eye.seen);
        // 看满时间仍常常对不上的是呼吸起伏，留着会挡住旁边真正的眼睛。
        self.candidates.retain(|eye| !eye.watched() || eye.steady());
        if let Some((shape, closed)) = self.blink_shape(&small)? {
            for part in connected_components(&shape, Connectivity::Eight, 12) {
                // 合并时每边多出的几个像素不属于眼睛。
                let Rect {
                    x,
                    y,
                    width,
                    height,
                } = part.bounds;
                let (left, top) = (u32::from(x > 0) * JOIN, u32::from(y > 0) * JOIN);
                let eye = Rect {
                    x: x + left,
                    y: y + top,
                    width: width.saturating_sub(2 * JOIN),
                    height: height.saturating_sub(2 * JOIN),
                };
                self.add(frame, &small, &closed, eye)?;
            }
        }
        self.recent.push_back((now, small));
        while self
            .recent
            .front()
            .is_some_and(|(at, _)| now.saturating_sub(*at) > BLINK_MS)
        {
            self.recent.pop_front();
        }
        Ok(self
            .candidates
            .iter()
            .filter(|eye| eye.confirmed())
            .min_by(|a, b| self.distance(a.small).total_cmp(&self.distance(b.small)))
            .map(BlinkingEye::from))
    }

    /// 刚刚结束的一次眨眼改变过的像素，以及闭眼时的画面。没有眨眼、镜头在动时返回 `None`。
    fn blink_shape(
        &self,
        after: &GrayImage,
    ) -> Result<Option<(GrayImage, GrayImage)>, BlinkActionError> {
        let Some((_, before)) = self.recent.front() else {
            return Ok(None);
        };
        if self.recent.len() < 4 || before.width() != after.width() {
            return Ok(None);
        }
        let stable: Vec<bool> = before
            .bytes()
            .iter()
            .zip(after.bytes())
            .map(|(a, b)| a.abs_diff(*b) < RESTORED)
            .collect();
        let mut best = (0, Vec::new(), None);
        for (_, middle) in self.recent.iter().skip(1) {
            let mut count = 0;
            let shape: Vec<u8> = middle
                .bytes()
                .iter()
                .zip(before.bytes())
                .zip(&stable)
                .map(|((m, b), stable)| {
                    let hit = *stable && m.abs_diff(*b) > CHANGED;
                    count += usize::from(hit);
                    if hit { 255 } else { 0 }
                })
                .collect();
            if count > best.0 {
                best = (count, shape, Some(middle));
            }
        }
        let (count, shape, Some(closed)) = best else {
            return Ok(None);
        };
        if count < 12 || count as f64 > shape.len() as f64 * MAX_CHANGED {
            return Ok(None);
        }
        let (width, height) = (after.width() as usize, after.height() as usize);
        let mut joined = vec![0; shape.len()];
        for at in (0..shape.len()).filter(|&at| shape[at] > 0) {
            let (x, y, join) = (at % width, at / width, JOIN as usize);
            for row in y.saturating_sub(join)..(y + join + 1).min(height) {
                joined
                    [row * width + x.saturating_sub(join)..row * width + (x + join + 1).min(width)]
                    .fill(255);
            }
        }
        let image = GrayImage::new(after.width(), after.height(), joined);
        Ok(Some((image.map_err(ActionError::from)?, closed.clone())))
    }

    /// 与预期位置的距离，以画面高度的比例表示。
    fn distance(&self, small: Rect) -> f64 {
        let height = f64::from(SMALL_HEIGHT);
        let width = self
            .recent
            .back()
            .map_or(1.0, |(_, image)| f64::from(image.width()));
        let x = f64::from(small.x) + f64::from(small.width) / 2.0 - self.expected.0 * width;
        let y = f64::from(small.y) + f64::from(small.height) / 2.0 - self.expected.1 * height;
        x.hypot(y) / height
    }

    /// 眼周带多少合适由闭眼得分决定。各种取法的闭眼得分都偏高时只是移位，不是眨眼。
    fn add(
        &mut self,
        frame: &RawFrame,
        open: &GrayImage,
        closed: &GrayImage,
        eye: Rect,
    ) -> Result<(), BlinkActionError> {
        let overlaps = |old: &Rect| {
            eye.x < old.x + old.width
                && old.x < eye.x + eye.width
                && eye.y < old.y + old.height
                && old.y < eye.y + eye.height
        };
        if !EYE_SIDE.contains(&eye.width)
            || !EYE_SIDE.contains(&eye.height)
            || self.candidates.len() >= MAX_CANDIDATES
            || self.distance(eye) > self.reach
            || self.candidates.iter().any(|old| overlaps(&old.small))
        {
            return Ok(());
        }
        let scale = f64::from(frame.height) / f64::from(SMALL_HEIGHT);
        for margin in MARGINS {
            let cut = grow(eye, margin, open);
            // 识别区再放宽，容纳呼吸时的轻微晃动。
            let around = grow(cut, 0.2, open);
            // 没有纹理的一块不可能是眼睛。
            let Ok(sample) = EyeTemplate::new(cut_gray(open, cut)?) else {
                return Ok(());
            };
            let score = sample.search(&cut_gray(closed, around)?)?.score;
            if score >= CLOSED {
                return Ok(());
            }
            if score < CLOSED_FLOOR {
                continue;
            }
            let full = |rect: Rect| {
                let size = |value: u32| (f64::from(value) * scale).round() as u32;
                let (x, y) = (size(rect.x), size(rect.y));
                Rect {
                    x,
                    y,
                    width: size(rect.width).min(frame.width - x),
                    height: size(rect.height).min(frame.height - y),
                }
            };
            let image = frame_image(frame)?
                .crop_gray(full(cut))
                .map_err(ActionError::from)?;
            self.candidates.push(Candidate {
                small: eye,
                template: EyeTemplate::new(image)?,
                region: full(around),
                since: frame.captured_at_ms,
                latest: frame.captured_at_ms,
                seen: 0,
                open: 0,
                closing: None,
                blinks: 0,
                closed_score: -1.0,
                open_score: 1.0,
            });
            return Ok(());
        }
        Ok(())
    }
}

/// 四周各放宽 `ratio` 倍边长，至少一个像素，不超出画面。
fn grow(rect: Rect, ratio: f64, image: &GrayImage) -> Rect {
    let pad = |side: u32| (f64::from(side) * ratio).round().max(1.0) as u32;
    let (x, y) = (pad(rect.width), pad(rect.height));
    let (left, top) = (rect.x.saturating_sub(x), rect.y.saturating_sub(y));
    Rect {
        x: left,
        y: top,
        width: (rect.x + rect.width + x).min(image.width()) - left,
        height: (rect.y + rect.height + y).min(image.height()) - top,
    }
}

fn cut_gray(image: &GrayImage, rect: Rect) -> Result<GrayImage, ActionError> {
    let row = image.width() as usize;
    let bytes = (rect.y..rect.y + rect.height)
        .flat_map(|y| {
            let from = y as usize * row + rect.x as usize;
            &image.bytes()[from..from + rect.width as usize]
        })
        .copied()
        .collect();
    Ok(GrayImage::new(rect.width, rect.height, bytes)?)
}

impl Candidate {
    fn track(&mut self, now: u64, score: f64) {
        self.seen += 1;
        self.latest = now;
        if score >= OPEN {
            self.open += 1;
            if let Some((_, low)) = self
                .closing
                .take()
                .filter(|(at, low)| now - at <= BLINK_MS && *low < CLOSED)
            {
                self.blinks += 1;
                self.closed_score = self.closed_score.max(low);
            }
            self.open_score = self.open_score.min(score);
        } else {
            let (_, low) = self.closing.get_or_insert((now, score));
            *low = low.min(score);
        }
    }

    fn watched(&self) -> bool {
        self.latest.saturating_sub(self.since) >= WATCHED_MS
    }

    /// 绝大部分时间都是睁眼的样子。
    fn steady(&self) -> bool {
        self.open * 5 >= self.seen * 4
    }

    fn confirmed(&self) -> bool {
        self.closing.is_none() && self.blinks >= 1 && self.watched() && self.steady()
    }
}

impl From<&Candidate> for BlinkingEye {
    fn from(eye: &Candidate) -> Self {
        let closed = eye.closed_score.max(0.3);
        let threshold = closed + (eye.open_score - closed) * THRESHOLD_AT;
        Self {
            template: eye.template.clone(),
            region: eye.region,
            threshold: threshold.clamp(0.6, 0.9),
        }
    }
}
