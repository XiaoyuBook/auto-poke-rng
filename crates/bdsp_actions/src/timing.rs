//! 黑屏淡入、对话框与两阶段对话的画面判断。

use run_kit::timing::{ActionContext, ActionError, FrameCursor, frame_image};
use video_hub::RawFrame;
use vision_ops::pixel::{Connectivity, HsvRange, Rect, connected_components};

/// 从指定像素区域测量黑像素占比（`0.0..=1.0`）。亮度不超过 `max_luma` 即计作黑色。
/// `region` 为空表示整帧。布局无效或区域出界时返回错误。
pub fn dark_fraction(
    frame: &RawFrame,
    region: Option<Rect>,
    max_luma: u8,
) -> Result<f64, ActionError> {
    let gray =
        frame_image(frame)?.crop_gray(region.unwrap_or(Rect::full(frame.width, frame.height)))?;
    let dark = gray
        .bytes()
        .iter()
        .filter(|&&value| value <= max_luma)
        .count();
    Ok(dark as f64 / gray.bytes().len() as f64)
}

/// 从黑屏到淡入的两阶段检测器。确认连续两帧变亮后返回首张亮帧的单调毫秒。
/// `max_black` 为 `0..=1` 黑像素占比阈值，必须先看到一张达到阈值的帧。
/// 调用方以 `FrameCursor` 保证传入独立帧。完成后可新建检测器再测下一次。
#[derive(Debug, Clone)]
pub struct FadeInDetector {
    max_black: f64,
    saw_black: bool,
    first_clear_ms: Option<u64>,
}

impl FadeInDetector {
    /// 阈值越界或非有限时返回 `None`。BDSP 起步可用 `0.95`。
    pub fn new(max_black: f64) -> Option<Self> {
        (0.0..=1.0).contains(&max_black).then_some(Self {
            max_black,
            saw_black: false,
            first_clear_ms: None,
        })
    }

    /// 输入当前独立帧的采集时刻与黑像素占比。再次转黑时重新计算连续亮帧。
    pub fn observe(&mut self, captured_at_ms: u64, fraction: f64) -> Option<u64> {
        if fraction >= self.max_black {
            self.saw_black = true;
            self.first_clear_ms = None;
            return None;
        }
        if !self.saw_black {
            return None;
        }
        if let Some(first) = self.first_clear_ms {
            return Some(first);
        }
        self.first_clear_ms = Some(captured_at_ms);
        None
    }
}

/// 从当前时刻采样，等待 `FadeInDetector` 确认黑屏淡入。返回第一张亮帧的单调毫秒。
/// `deadline_ms` 是绝对时刻。视频丢失、停止或到期时返回相应错误。
pub fn wait_for_fade_in(
    ctx: ActionContext<'_>,
    cursor: &mut FrameCursor<'_>,
    region: Option<Rect>,
    max_luma: u8,
    detector: &mut FadeInDetector,
    deadline_ms: u64,
) -> Result<u64, ActionError> {
    let start = ctx.now_ms();
    loop {
        let frame = cursor.next(ctx, start, deadline_ms)?;
        let fraction = dark_fraction(&frame, region, max_luma)?;
        ctx.check()?;
        if let Some(first_clear_ms) = detector.observe(frame.captured_at_ms, fraction) {
            return Ok(first_clear_ms);
        }
    }
}

/// 检测 BDSP 画面下部的浅色对话框，命中时返回原帧中的像素区域。
/// 按归档的相对尺寸、低饱和度和暗边约束过滤亮色背景。出界或不合法的帧返回错误。
pub fn find_bdsp_dialog_box(frame: &RawFrame) -> Result<Option<Rect>, ActionError> {
    let (width, height) = (frame.width, frame.height);
    let view = frame_image(frame)?;
    if width < 10 || height < 10 {
        return Ok(None);
    }
    let bottom = (u64::from(height) * 66 / 100) as u32;
    let image = view.crop_rgba(Rect {
        x: 0,
        y: bottom,
        width,
        height: height - bottom,
    })?;
    let white = image.to_hsv().mask(HsvRange {
        low: [0, 0, 211],
        high: [179, 69, 255],
    })?;
    let min_area = (f64::from(width) * f64::from(height) * 0.045).ceil() as usize;
    let margin = ((f64::from(height) * 0.006) as u32).max(2);
    for component in connected_components(&white, Connectivity::Eight, min_area) {
        let mut rect = component.bounds;
        rect.y += bottom;
        let h = f64::from(rect.height) / f64::from(height);
        let center = (f64::from(rect.y) + f64::from(rect.height) / 2.0) / f64::from(height);
        if f64::from(rect.width) < 0.55 * f64::from(width)
            || !(0.055..=0.20).contains(&h)
            || !(0.68..=0.90).contains(&center)
            || rect.y == 0
            || rect.y + rect.height == height
        {
            continue;
        }
        let dark_edge = |y, edge_height| {
            dark_fraction(
                frame,
                Some(Rect {
                    x: rect.x,
                    y,
                    width: rect.width,
                    height: edge_height,
                }),
                89,
            )
        };
        let top = rect.y.saturating_sub(margin);
        let end = rect.y + rect.height;
        if dark_edge(top, rect.y - top)? >= 0.2 || dark_edge(end, margin.min(height - end))? >= 0.2
        {
            return Ok(Some(rect));
        }
    }
    Ok(None)
}

/// 对话的两阶段观察结果，时刻及间隔均为毫秒。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogInterval {
    pub first_ms: u64,
    pub second_ms: u64,
}

impl DialogInterval {
    /// 第二段与第一段的测量间隔，单位毫秒。
    pub fn interval_ms(&self) -> u64 {
        self.second_ms.saturating_sub(self.first_ms)
    }

    /// 兼容手动校准，建议阈值是测量间隔乘以 1.2，再取到毫秒。
    pub fn suggested_threshold_ms(&self) -> u64 {
        (self.interval_ms() as f64 * 1.2).round_ties_even() as u64
    }
}

/// BDSP 两阶段对话的观察目标。第二阶段可以换用另一位置或另一类探测器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogStage {
    First,
    Second,
}

/// 在独立视频观察线程中测量两段对话。`observe` 可按阶段切换 ROI、OCR 或框检测。
/// 每阶段最多等待 `stage_timeout_ms`，用采集时刻记账。OCR 阻塞期间的停止在返回后检查。
pub fn measure_dialog_interval<E: From<ActionError>>(
    ctx: ActionContext<'_>,
    cursor: &mut FrameCursor<'_>,
    stage_timeout_ms: u64,
    mut observe: impl FnMut(DialogStage, &RawFrame) -> Result<bool, E>,
) -> Result<DialogInterval, E> {
    let mut next_stage = |stage| -> Result<u64, E> {
        let start = ctx.now_ms();
        loop {
            let frame = cursor.next(ctx, start, start.saturating_add(stage_timeout_ms))?;
            let observed = observe(stage, &frame);
            ctx.check()?;
            if observed? {
                return Ok(frame.captured_at_ms);
            }
        }
    };
    let first_ms = next_stage(DialogStage::First)?;
    let second_ms = next_stage(DialogStage::Second)?;
    Ok(DialogInterval {
        first_ms,
        second_ms,
    })
}

/// 匹配任一非空关键词。忽略识别产生的空白、干扰标点及 `出現` 的简繁差异。
pub fn contains_dialog_keyword(text: &str, keywords: &[&str]) -> bool {
    fn normalize(text: &str) -> String {
        text.chars()
            .filter_map(|ch| match ch {
                '!' => Some('！'),
                '現' => Some('现'),
                '！' | '_' => Some(ch),
                ch if ch.is_alphanumeric() => Some(ch),
                _ => None,
            })
            .collect()
    }
    let text = normalize(text);
    keywords.iter().any(|word| {
        let word = normalize(word);
        !word.is_empty() && text.contains(&word)
    })
}
