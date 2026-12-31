//! 主动使用 Switch 的放大功能：读出角落的指示框，打开放大、调到最大倍率，并把指定位置移到画面中央。
//!
//! 指示框外框代表整个屏幕，框内的小框代表当前放大的部分，两者的比例就是倍率。
//! 主机记得上次的倍率和位置，因此不能假定起点，每一步都按指示框核对。

use controller_port::{ControllerLease, StickPos, SwitchButton, SwitchReport};
use run_kit::timing::{ActionContext, ActionError, FrameCursor, frame_image};
use video_hub::RawFrame;
use vision_ops::pixel::{Connectivity, GrayImage, Rect, connected_components};

/// 指示框外框宽度占画面宽度的比例，以及宽高比的范围。
const FRAME_WIDTH: std::ops::RangeInclusive<f64> = 0.070..=0.095;
const FRAME_ASPECT: std::ops::RangeInclusive<f64> = 1.65..=2.1;
/// 提示条底色的最高亮度，框线与小框的最低亮度。
const DARK: u8 = 45;
const LINE: u8 = 60;
/// 每次等待新画面的时限，单位毫秒。
const FRAME_MS: u64 = 1_000;
/// 双按 HOME 后等待提示条出现的时限，单位毫秒。
const OPEN_MS: u64 = 3_000;
/// 松键后画面停稳所需的时间，单位毫秒。
const SETTLE_MS: u64 = 350;
const HOME_HOLD_MS: u64 = 100;
const HOME_GAP_MS: u64 = 60;
/// 按住 X 多久，单位毫秒。从最小到最大约需 2.5 秒。
const ZOOM_IN_MS: u64 = 1_500;
const MAX_ZOOM_STEPS: usize = 6;
/// 移动时每个指示框像素对应的推杆时间，单位毫秒，以 1280 像素宽的画面计。
const MOVE_MS: f64 = 28.0;
const MAX_MOVES: usize = 24;

/// 当前放大的部分在整个屏幕中的位置，均为占屏幕宽高的比例。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomView {
    pub center: (f64, f64),
    /// 可见宽度占屏幕宽度的比例，倒数即放大倍率。
    pub scale: f64,
}

impl ZoomView {
    /// 屏幕上的位置换算为它在放大画面中的位置，超出 0 至 1 表示不在画面内。
    pub fn project(self, (x, y): (f64, f64)) -> (f64, f64) {
        let place = |at: f64, center: f64| (at - center) / self.scale + 0.5;
        (place(x, self.center.0), place(y, self.center.1))
    }
}

/// 读取放大指示框。没有放大，或画面中看不清指示框时返回 `None`。
/// 提示条会按放大位置停在顶部或底部，颜色随主机主题变化，因此只依据框线的形状和明暗。
pub fn read_zoom_view(frame: &RawFrame) -> Result<Option<ZoomView>, ActionError> {
    let (w, h) = (frame.width, frame.height);
    if w < 320 || h < 180 {
        return Ok(None);
    }
    let left = w * 17 / 20;
    let strip = h * 7 / 50;
    for top in [0, h - strip] {
        let area = Rect {
            x: left,
            y: top,
            width: w - left,
            height: strip,
        };
        let gray = frame_image(frame)?.crop_gray(area)?;
        let lines = gray.bytes().iter().map(|&v| u8::from(v >= LINE) * 255);
        let mask = GrayImage::new(area.width, area.height, lines.collect())?;
        for part in connected_components(&mask, Connectivity::Eight, 40) {
            if let Some((outer, inner)) = indicator(&gray, part.bounds, w) {
                let ratio =
                    |value: f64, from: u32, size: u32| (value - f64::from(from)) / f64::from(size);
                let middle = |at: u32, size: u32| f64::from(at) + f64::from(size) / 2.0;
                return Ok(Some(ZoomView {
                    center: (
                        ratio(middle(inner.x, inner.width), outer.x, outer.width),
                        ratio(middle(inner.y, inner.height), outer.y, outer.height),
                    ),
                    scale: f64::from(inner.width) / f64::from(outer.width),
                }));
            }
        }
    }
    Ok(None)
}

/// 四边都是完整细线、框内除小框外全黑时，返回外框与小框。
fn indicator(gray: &GrayImage, outer: Rect, frame_width: u32) -> Option<(Rect, Rect)> {
    let Rect {
        x,
        y,
        width,
        height,
    } = outer;
    if !FRAME_WIDTH.contains(&(f64::from(width) / f64::from(frame_width)))
        || !FRAME_ASPECT.contains(&(f64::from(width) / f64::from(height)))
    {
        return None;
    }
    let luma = |x: u32, y: u32| gray.bytes()[(y * gray.width() + x) as usize];
    let row = |y| (x..x + width).filter(|&x| luma(x, y) >= LINE).count() as u32;
    let column = |x| (y..y + height).filter(|&y| luma(x, y) >= LINE).count() as u32;
    // 采集缩放会让细线落在相邻两行之间，外沿一行可能偏暗，因此看两行中较完整的一行。
    let edge = |a: u32, b: u32, length: u32| a.max(b) * 10 >= length * 9;
    let (right, bottom) = (x + width - 1, y + height - 1);
    if !edge(row(y), row(y + 1), width)
        || !edge(row(bottom), row(bottom - 1), width)
        || !edge(column(x), column(x + 1), height)
        || !edge(column(right), column(right - 1), height)
    {
        return None;
    }
    // 框线粗约一至两个像素，向内避开。小框贴边时会少算这几个像素，不影响判断。
    let inset = (frame_width / 640).max(2) + 1;
    let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
    let (mut bright, mut dark) = (0, 0);
    for py in y + inset..=bottom - inset {
        for px in x + inset..=right - inset {
            let value = luma(px, py);
            if value >= LINE {
                (x0, x1) = (x0.min(px), x1.max(px));
                (y0, y1) = (y0.min(py), y1.max(py));
                bright += 1;
            }
            dark += u32::from(value <= DARK);
        }
    }
    if bright == 0 {
        return None;
    }
    let inner = Rect {
        x: x0,
        y: y0,
        width: x1 - x0 + 1,
        height: y1 - y0 + 1,
    };
    let aspect = f64::from(inner.width) / f64::from(inner.height);
    let outside = (width - 2 * inset) * (height - 2 * inset) - inner.width * inner.height;
    // 小框与外框同比例，小框以外几乎全黑。普通游戏画面很难同时满足。
    ((1.3..=2.6).contains(&aspect) && inner.width * 6 >= width && dark * 10 >= outside * 9)
        .then_some((outer, inner))
}

/// 打开并操作放大功能所需的端口。租约须已归中，释放由调用方负责。
pub struct ZoomControl<'a, 'b> {
    pub ctx: ActionContext<'a>,
    pub cursor: &'b mut FrameCursor<'a>,
    pub lease: &'b ControllerLease,
}

impl ZoomControl<'_, '_> {
    /// 读取当前放大状态。
    pub fn view(&mut self) -> Result<Option<ZoomView>, ActionError> {
        let now = self.ctx.now_ms();
        let frame = self
            .cursor
            .next(self.ctx, now, now.saturating_add(FRAME_MS))?;
        read_zoom_view(&frame)
    }

    /// 双按 HOME 打开放大，返回打开后的状态。主机没有开启放大功能时画面不变，返回 `None`。
    /// 双按同时是退出手势，调用前须确认没有放大。
    pub fn open(&mut self) -> Result<Option<ZoomView>, ActionError> {
        self.ctx
            .tap_button(self.lease, SwitchButton::Home, HOME_HOLD_MS)?;
        self.ctx.wait_ms(HOME_GAP_MS)?;
        self.ctx
            .tap_button(self.lease, SwitchButton::Home, HOME_HOLD_MS)?;
        let deadline = self.ctx.now_ms().saturating_add(OPEN_MS);
        while self.ctx.now_ms() < deadline {
            self.ctx.wait_ms(SETTLE_MS)?;
            if self.view()?.is_some() {
                // 提示条先滑入再停稳，重读一次取停稳后的位置。
                self.ctx.wait_ms(SETTLE_MS)?;
                return self.view();
            }
        }
        Ok(None)
    }

    /// 按住 X 直到倍率不再变大。返回最终状态，中途读不到指示框时返回 `None`。
    pub fn magnify(&mut self) -> Result<Option<ZoomView>, ActionError> {
        let Some(mut view) = self.view()? else {
            return Ok(None);
        };
        for _ in 0..MAX_ZOOM_STEPS {
            self.ctx
                .tap_button(self.lease, SwitchButton::X, ZOOM_IN_MS)?;
            self.ctx.wait_ms(SETTLE_MS)?;
            let Some(next) = self.view()? else {
                return Ok(None);
            };
            let shrunk = view.scale - next.scale;
            view = next;
            if shrunk < 0.02 {
                break;
            }
        }
        Ok(Some(view))
    }

    /// 用左摇杆把屏幕上的 `target` 移到放大画面中央，靠近屏幕边缘时停在能到的最近处。
    /// 返回最终状态，中途读不到指示框时返回 `None`。
    pub fn aim(&mut self, target: (f64, f64)) -> Result<Option<ZoomView>, ActionError> {
        let Some(mut view) = self.view()? else {
            return Ok(None);
        };
        // 指示框宽约 104 像素，误差一像素相当于屏幕的百分之一。
        let near = 0.013;
        for _ in 0..MAX_MOVES {
            let half = view.scale / 2.0;
            let goal = |at: f64| at.clamp(half, 1.0 - half);
            let (dx, dy) = (
                goal(target.0) - view.center.0,
                goal(target.1) - view.center.1,
            );
            // 高度方向的一像素相当于宽度方向的 16/9，精度按同样的像素数计。
            let (across, along) = (dx.abs() > near, dy.abs() > near * 16.0 / 9.0);
            if !across && !along {
                break;
            }
            let (pixels, stick) = if across {
                let x = if dx > 0.0 { 255 } else { 0 };
                (dx.abs() * 104.0, StickPos { x, y: 128 })
            } else {
                let y = if dy > 0.0 { 255 } else { 0 };
                (dy.abs() * 58.5, StickPos { x: 128, y })
            };
            let pressed = SwitchReport {
                left_stick: stick,
                ..SwitchReport::NEUTRAL
            };
            let hold = (pixels * MOVE_MS).clamp(30.0, 700.0) as u64;
            self.ctx.tap_report(self.lease, pressed, hold)?;
            self.ctx.wait_ms(SETTLE_MS)?;
            let Some(next) = self.view()? else {
                return Ok(None);
            };
            view = next;
        }
        Ok(Some(view))
    }
}
