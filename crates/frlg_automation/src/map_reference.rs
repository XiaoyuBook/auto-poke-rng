//! 火红／叶绿任意地点的地图参照学习与比对（Issue #10 P8）。
//!
//! 职责：
//! 1. 将游戏画面按 `15×10` 格计算平均亮度（`0..=255`），行优先共 150 格。
//! 2. 排除左上角 `8×2` 地名牌区域，对其余 134 格进行逐格比对：单格亮度差不超过 8
//!    算相符，最多允许 6 格不符。
//! 3. 追踪画面稳定时长：相对锚点帧连续稳定至少 1 秒（`1000 ms`）后产生候选，
//!    必须由调用方确认「按 X 能打开菜单、按 B 关闭后画面不变」才采用为 [`MapReference`]。
//!    本模块本身不执行任何按键，也不依赖外部录像或设备接口。
//! 4. 无法学到稳定参照或菜单往返核验失败时，返回明确的 [`LearnOutcome::Fallback`]，
//!    供调用方走固定等待与按 X 验菜单兜底，绝不误报成地图。

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;

/// 亮度网格列数。
pub const GRID_COLS: usize = 15;

/// 亮度网格行数。
pub const GRID_ROWS: usize = 10;

/// 亮度网格总格数（`15 × 10 = 150`）。
pub const GRID_CELLS: usize = GRID_COLS * GRID_ROWS;

/// 左上角地名牌排除区域的列数（`0..8`）。
pub const EXCLUDED_COLS: usize = 8;

/// 左上角地名牌排除区域的行数（`0..2`）。
pub const EXCLUDED_ROWS: usize = 2;

/// 参与比对的有效格数（`150 - 8 × 2 = 134`）。
pub const COMPARED_CELLS: usize = GRID_CELLS - EXCLUDED_COLS * EXCLUDED_ROWS;

/// 单格允许的最大亮度差（含边界 8，差值 `<= 8` 算相符）。
pub const MAX_CELL_DIFF: u8 = 8;

/// 参与比对的 134 格中最多允许的不符格数（含边界 6，`<= 6` 判定为地图）。
pub const MAX_MISMATCH_CELLS: usize = 6;

/// 产生稳定候选所需的最小连续稳定时长（毫秒，1 秒）。
pub const MIN_STABLE_MS: u64 = 1_000;

/// 判断 `(col, row)` 是否位于左上角 `8×2` 地名牌排除区域内。
///
/// 原因：读档或换区后左上角会弹出地名牌，该区域变化不应影响地图判定或稳定追踪。
pub const fn is_excluded_cell(col: usize, row: usize) -> bool {
    col < EXCLUDED_COLS && row < EXCLUDED_ROWS
}

/// 地图参照模块的输入校验错误。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MapReferenceError {
    /// 传入的亮度格数不是 150。
    InvalidCellCount { actual: usize },
    /// 图像尺寸小于 `15×10`，无法划分为 150 个非空格子。
    FrameTooSmall { width: u32, height: u32 },
    /// 像素缓冲区长度与 `width × height × channels` 不一致（或尺寸相乘溢出）。
    BufferLengthMismatch {
        width: u32,
        height: u32,
        channels: usize,
        actual: usize,
    },
    /// 稳定追踪收到的帧时间戳倒退（单位：毫秒）。
    NonMonotonicTimestamp { previous_ms: u64, current_ms: u64 },
}

impl fmt::Display for MapReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCellCount { actual } => {
                write!(f, "亮度网格需要 {GRID_CELLS} 格，实际收到 {actual} 格")
            }
            Self::FrameTooSmall { width, height } => write!(
                f,
                "画面尺寸 {width}x{height} 小于最小网格 {GRID_COLS}x{GRID_ROWS}"
            ),
            Self::BufferLengthMismatch {
                width,
                height,
                channels,
                actual,
            } => write!(
                f,
                "像素缓冲区长度 {actual} 与 {width}x{height}x{channels} 不匹配"
            ),
            Self::NonMonotonicTimestamp {
                previous_ms,
                current_ms,
            } => write!(
                f,
                "帧时间戳倒退：上一帧 {previous_ms} ms，当前帧 {current_ms} ms"
            ),
        }
    }
}

impl std::error::Error for MapReferenceError {}

/// OpenCV 8 位 RGB 转灰度的定点公式，与 `vision_ops::pixel::rgb_to_gray` 保持一致。
#[inline]
const fn rgb_to_gray(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * 9798 + g as u32 * 19235 + b as u32 * 3735 + 16384) >> 15) as u8
}

/// `15×10` 格的平均亮度网格（行优先，共 150 格，单格范围 `0..=255`）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LumaGrid {
    cells: [u8; GRID_CELLS],
}

impl LumaGrid {
    /// 直接从 150 格行优先亮度数组构造网格。
    pub const fn from_cells(cells: [u8; GRID_CELLS]) -> Self {
        Self { cells }
    }

    /// 从亮度切片构造网格；长度不等于 150 时返回 [`MapReferenceError::InvalidCellCount`]。
    pub fn from_slice(cells: &[u8]) -> Result<Self, MapReferenceError> {
        let array: [u8; GRID_CELLS] = cells
            .try_into()
            .map_err(|_| MapReferenceError::InvalidCellCount {
                actual: cells.len(),
            })?;
        Ok(Self { cells: array })
    }

    /// 从 8 位单通道灰度图计算 `15×10` 格平均亮度。
    ///
    /// 参数：`width`、`height` 为像素尺寸（至少 `15×10`），`gray` 为行优先灰度字节。
    /// 失败：尺寸过小或缓冲区长度不匹配时返回 [`MapReferenceError`]。
    pub fn from_gray(gray: &[u8], width: u32, height: u32) -> Result<Self, MapReferenceError> {
        Self::from_pixels(gray, width, height, 1, |p| p[0])
    }

    /// 从 24 位 RGB 图计算 `15×10` 格平均亮度（按 OpenCV 8 位定点公式转灰度）。
    ///
    /// 参数：`width`、`height` 为像素尺寸（至少 `15×10`），`rgb` 为行优先 RGB24 字节。
    /// 失败：尺寸过小或缓冲区长度不匹配时返回 [`MapReferenceError`]。
    pub fn from_rgb(rgb: &[u8], width: u32, height: u32) -> Result<Self, MapReferenceError> {
        Self::from_pixels(rgb, width, height, 3, |p| rgb_to_gray(p[0], p[1], p[2]))
    }

    /// 从 32 位 RGBA 图计算 `15×10` 格平均亮度（忽略 alpha，按 OpenCV 8 位定点公式转灰度）。
    pub fn from_rgba(rgba: &[u8], width: u32, height: u32) -> Result<Self, MapReferenceError> {
        Self::from_pixels(rgba, width, height, 4, |p| rgb_to_gray(p[0], p[1], p[2]))
    }

    /// 从 32 位 BGRA 图计算 `15×10` 格平均亮度（忽略 alpha，按 OpenCV 8 位定点公式转灰度）。
    pub fn from_bgra(bgra: &[u8], width: u32, height: u32) -> Result<Self, MapReferenceError> {
        Self::from_pixels(bgra, width, height, 4, |p| rgb_to_gray(p[2], p[1], p[0]))
    }

    fn from_pixels(
        bytes: &[u8],
        width: u32,
        height: u32,
        channels: usize,
        pixel_luma: fn(&[u8]) -> u8,
    ) -> Result<Self, MapReferenceError> {
        let w = width as usize;
        let h = height as usize;
        if w < GRID_COLS || h < GRID_ROWS {
            return Err(MapReferenceError::FrameTooSmall { width, height });
        }
        let expected = w
            .checked_mul(h)
            .and_then(|pixels| pixels.checked_mul(channels));
        if expected != Some(bytes.len()) {
            return Err(MapReferenceError::BufferLengthMismatch {
                width,
                height,
                channels,
                actual: bytes.len(),
            });
        }

        let row_stride = w * channels;
        let mut cells = [0u8; GRID_CELLS];
        // 按整数等分把整幅画面无遗漏、无重叠地切为 15×10 格，四舍五入求每格均值。
        for row in 0..GRID_ROWS {
            let y0 = row * h / GRID_ROWS;
            let y1 = (row + 1) * h / GRID_ROWS;
            for col in 0..GRID_COLS {
                let x0 = col * w / GRID_COLS;
                let x1 = (col + 1) * w / GRID_COLS;
                let mut sum = 0u64;
                for y in y0..y1 {
                    let line_start = y * row_stride + x0 * channels;
                    let line_end = y * row_stride + x1 * channels;
                    for px in bytes[line_start..line_end].chunks_exact(channels) {
                        sum += u64::from(pixel_luma(px));
                    }
                }
                let count = ((x1 - x0) * (y1 - y0)) as u64;
                cells[row * GRID_COLS + col] = ((sum + count / 2) / count) as u8;
            }
        }
        Ok(Self { cells })
    }

    /// 返回行优先的 150 格亮度数组。
    pub const fn cells(&self) -> &[u8; GRID_CELLS] {
        &self.cells
    }

    /// 按 `(col, row)` 读取单格亮度；越界时返回 `None`。
    pub const fn cell(&self, col: usize, row: usize) -> Option<u8> {
        if col < GRID_COLS && row < GRID_ROWS {
            Some(self.cells[row * GRID_COLS + col])
        } else {
            None
        }
    }

    /// 将当前网格与另一帧网格按 P8 规则比对（唯一比对实现，R.3）。
    ///
    /// 排除左上角 `8×2` 地名牌区域，对其余 134 格统计单格绝对亮度差超过 [`MAX_CELL_DIFF`]
    /// 的不符格数与最大单格差值。
    pub fn compare(&self, other: &LumaGrid) -> CompareResult {
        let mut mismatched_cells = 0usize;
        let mut max_cell_diff = 0u8;
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                if is_excluded_cell(col, row) {
                    continue;
                }
                let idx = row * GRID_COLS + col;
                let diff = self.cells[idx].abs_diff(other.cells[idx]);
                if diff > max_cell_diff {
                    max_cell_diff = diff;
                }
                if diff > MAX_CELL_DIFF {
                    mismatched_cells += 1;
                }
            }
        }
        CompareResult {
            mismatched_cells,
            max_cell_diff,
        }
    }
}

impl Serialize for LumaGrid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.cells.as_slice().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for LumaGrid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let vec = Vec::<u8>::deserialize(deserializer)?;
        Self::from_slice(&vec).map_err(|err| de::Error::custom(err.to_string()))
    }
}

/// 两帧 `15×10` 亮度网格的比对结果（仅计入除左上角 `8×2` 外的 134 格）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompareResult {
    /// 不符格数（单格绝对亮度差严格大于 [`MAX_CELL_DIFF`] 的格数，范围 `0..=134`）。
    pub mismatched_cells: usize,
    /// 参与比对的 134 格中的最大单格绝对亮度差（`0..=255`）。
    pub max_cell_diff: u8,
}

impl CompareResult {
    /// 相符格数（`134 - mismatched_cells`，随用随算，R.1）。
    pub const fn matched_cells(&self) -> usize {
        COMPARED_CELLS - self.mismatched_cells
    }

    /// 是否判定为地图（不符格数不超过 [`MAX_MISMATCH_CELLS`]，随用随算，R.1）。
    pub const fn is_map(&self) -> bool {
        self.mismatched_cells <= MAX_MISMATCH_CELLS
    }
}

/// 已经通过“稳定至少 1 秒”且“按 X 开菜单、按 B 关闭后画面不变”验证的地图参照。
///
/// 只能通过 [`StableCandidate::confirm_menu_roundtrip`] 构造，避免未经核验的画面被当成地图参照。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MapReference {
    grid: LumaGrid,
}

impl MapReference {
    /// 返回采用的参照亮度网格。
    pub const fn grid(&self) -> &LumaGrid {
        &self.grid
    }

    /// 将当前帧与已采用的地图参照比对。
    pub fn compare(&self, frame: &LumaGrid) -> CompareResult {
        self.grid.compare(frame)
    }

    /// 判断当前帧是否属于已学习的地图画面。
    pub fn is_map(&self, frame: &LumaGrid) -> bool {
        self.compare(frame).is_map()
    }
}

/// 调用方执行「按 X 尝试打开菜单 → 若打开则按 B 关闭」后交回的核验结果。
///
/// 本模块不执行任何按键，由调用方完成实际按键与菜单识别后传入。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuCheck {
    /// 按 X 未能打开菜单（例如当前位于对话框、战斗、黑屏或非地图画面）。
    MenuDidNotOpen,
    /// 按 X 成功打开菜单，按 B 关闭菜单后重新采集到的画面亮度网格。
    Closed { after_close: LumaGrid },
}

/// 未能学到可用地图参照时的明确退化原因，由调用方据此走固定等待 + 按 X 兜底。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FallbackReason {
    /// 学习窗口内没有收到任何画面帧。
    NoFrames,
    /// 画面未能连续稳定满 [`MIN_STABLE_MS`]（例如冲浪水波浮动或持续淡入淡出）。
    Unstable {
        /// 整个观察期间出现过的最长连续稳定时长（毫秒）。
        longest_stable_ms: u64,
        /// 观察期间收到的总帧数。
        frames_observed: usize,
    },
    /// 画面虽已稳定，但调用方确认按 X 未能打开菜单。
    MenuDidNotOpen,
    /// 画面虽已稳定且按 X 打开了菜单，但按 B 关闭后画面与候选参照不一致。
    ChangedAfterMenuClose {
        /// 关闭菜单后画面与候选参照的比对结果。
        compare: CompareResult,
    },
}

/// 学习地图参照的最终结果。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LearnOutcome {
    /// 已通过稳定时长与菜单往返核验，可用于后续地图识别。
    Adopted(MapReference),
    /// 未学到可靠参照，调用方应退回固定等待 + 按 X 验菜单的兜底流程。
    Fallback(FallbackReason),
}

impl LearnOutcome {
    /// 已采用参照时返回其引用；处于兜底态时返回 `None`。
    pub const fn map_reference(&self) -> Option<&MapReference> {
        match self {
            Self::Adopted(reference) => Some(reference),
            Self::Fallback(_) => None,
        }
    }

    /// 兜底态下始终返回 `false`，保证学不到参照时绝不误报成地图。
    pub fn is_map(&self, frame: &LumaGrid) -> bool {
        match self {
            Self::Adopted(reference) => reference.is_map(frame),
            Self::Fallback(_) => false,
        }
    }
}

/// 画面连续稳定满 [`MIN_STABLE_MS`] 后生成的待核验候选参照。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StableCandidate {
    grid: LumaGrid,
    since_ms: u64,
    stable_until_ms: u64,
    frame_count: usize,
}

impl StableCandidate {
    /// 候选参照的锚点亮度网格。
    pub const fn grid(&self) -> &LumaGrid {
        &self.grid
    }

    /// 本段稳定窗口的起始时间戳（毫秒）。
    pub const fn since_ms(&self) -> u64 {
        self.since_ms
    }

    /// 本段稳定窗口已确认到达的最新时间戳（毫秒）。
    pub const fn stable_until_ms(&self) -> u64 {
        self.stable_until_ms
    }

    /// 本段已连续稳定的时长（毫秒，随用随算，R.1）。
    pub const fn stable_ms(&self) -> u64 {
        self.stable_until_ms - self.since_ms
    }

    /// 本段稳定窗口内落入相符范围的帧数（含锚点帧）。
    pub const fn frame_count(&self) -> usize {
        self.frame_count
    }

    /// 结合调用方的「按 X 开菜单 → 按 B 关菜单」核验结果，决定采用参照还是退回兜底。
    pub fn confirm_menu_roundtrip(self, check: MenuCheck) -> LearnOutcome {
        match check {
            MenuCheck::MenuDidNotOpen => LearnOutcome::Fallback(FallbackReason::MenuDidNotOpen),
            MenuCheck::Closed { after_close } => {
                let compare = self.grid.compare(&after_close);
                if compare.is_map() {
                    LearnOutcome::Adopted(MapReference { grid: self.grid })
                } else {
                    LearnOutcome::Fallback(FallbackReason::ChangedAfterMenuClose { compare })
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct StableRun {
    grid: LumaGrid,
    since_ms: u64,
    frame_count: usize,
}

/// 逐帧追踪画面是否相对固定锚点连续稳定至少 [`MIN_STABLE_MS`]（1 秒）。
///
/// 原因：相对段首固定锚点而非上一帧比对，可避免缓慢淡入淡出每帧只漂移 1～2 亮度单位却
/// 误判为“连续稳定 1 秒”。
#[derive(Clone, Debug, Default)]
pub struct StabilityTracker {
    anchor: Option<StableRun>,
    longest_stable_ms: u64,
    frames_observed: usize,
    last_ms: Option<u64>,
}

impl StabilityTracker {
    /// 创建空的稳定追踪器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 推入一帧带单调毫秒时间戳的亮度网格。
    ///
    /// 参数：`at_ms` 为调用方单调时钟毫秒数；`grid` 为该帧的 `15×10` 平均亮度。
    /// 状态变化：若与当前锚点相符则延长稳定段并刷新最长稳定时长；若不相符则以当前帧重置锚点。
    /// 返回：当前段连续稳定时长达到 `>= 1000 ms` 时返回 `Ok(Some(StableCandidate))`，否则 `Ok(None)`。
    /// 失败：时间戳小于上一帧时返回 [`MapReferenceError::NonMonotonicTimestamp`]。
    pub fn push(
        &mut self,
        at_ms: u64,
        grid: LumaGrid,
    ) -> Result<Option<StableCandidate>, MapReferenceError> {
        if let Some(previous_ms) = self.last_ms
            && at_ms < previous_ms
        {
            return Err(MapReferenceError::NonMonotonicTimestamp {
                previous_ms,
                current_ms: at_ms,
            });
        }
        self.last_ms = Some(at_ms);
        self.frames_observed += 1;

        match &mut self.anchor {
            Some(run) if run.grid.compare(&grid).is_map() => {
                run.frame_count += 1;
                let stable_ms = at_ms - run.since_ms;
                if stable_ms > self.longest_stable_ms {
                    self.longest_stable_ms = stable_ms;
                }
                if stable_ms >= MIN_STABLE_MS {
                    Ok(Some(StableCandidate {
                        grid: run.grid,
                        since_ms: run.since_ms,
                        stable_until_ms: at_ms,
                        frame_count: run.frame_count,
                    }))
                } else {
                    Ok(None)
                }
            }
            _ => {
                self.anchor = Some(StableRun {
                    grid,
                    since_ms: at_ms,
                    frame_count: 1,
                });
                Ok(None)
            }
        }
    }

    /// 已观察到的总帧数。
    pub const fn frames_observed(&self) -> usize {
        self.frames_observed
    }

    /// 观察期间出现过的最长连续稳定时长（毫秒）。
    pub const fn longest_stable_ms(&self) -> u64 {
        self.longest_stable_ms
    }

    /// 观察窗口超时或结束仍未产生稳定候选时，转为明确的兜底结果。
    pub fn into_fallback(self) -> LearnOutcome {
        if self.frames_observed == 0 {
            LearnOutcome::Fallback(FallbackReason::NoFrames)
        } else {
            LearnOutcome::Fallback(FallbackReason::Unstable {
                longest_stable_ms: self.longest_stable_ms,
                frames_observed: self.frames_observed,
            })
        }
    }
}

/// 单帧导出的亮度样本（供维护者本机从录像导出离线测试数据，不保存原视频）。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExportedFrame {
    /// 帧时间戳（毫秒，从导出片段起点算起）。
    pub at_ms: u64,
    /// `15×10` 格平均亮度（行优先，150 格）。
    pub luma: LumaGrid,
}

/// 一段录像导出的亮度序列（每帧仅存时间戳和 150 个亮度值）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportedSequence {
    /// 来源说明（仅写文件名或场景名，不写本机私有绝对路径）。
    pub source: String,
    /// 导出时使用的采样帧率（FPS）。
    pub fps: f64,
    /// 参与网格计算的帧宽度（像素）。
    pub width: u32,
    /// 参与网格计算的帧高度（像素）。
    pub height: u32,
    /// 按时间递增排列的导出帧列表。
    pub frames: Vec<ExportedFrame>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 确定性线性同余发生器，用于属性测试生成可复现的合成亮度网格。
    struct Lcg(u64);

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next_u32(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
            (self.0 >> 32) as u32
        }

        fn next_u8(&mut self) -> u8 {
            (self.next_u32() & 0xff) as u8
        }
    }

    /// 构造一张带有地形纹理的合成地图亮度网格（非实机录像；实机数据待维护者本机导出后补充）。
    fn synthetic_map_grid() -> LumaGrid {
        let mut cells = [0u8; GRID_CELLS];
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                // 合成地图：带墙体/地面/角色亮度层次，避开纯单色。
                let base = if row == 0 || row == GRID_ROWS - 1 || col == 0 || col == GRID_COLS - 1 {
                    52u8
                } else if (row + col) % 3 == 0 {
                    148u8
                } else if row == 5 && col == 7 {
                    186u8
                } else {
                    108u8
                };
                cells[row * GRID_COLS + col] = base;
            }
        }
        LumaGrid::from_cells(cells)
    }

    /// 列出所有参与比对的 134 格索引（排除左上角 8×2 地名牌区域）。
    fn compared_indices() -> Vec<usize> {
        let mut indices = Vec::with_capacity(COMPARED_CELLS);
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                if !is_excluded_cell(col, row) {
                    indices.push(row * GRID_COLS + col);
                }
            }
        }
        indices
    }

    /// 辅助：通过合法的「稳定 1 秒 + 按 X 开菜单 + 按 B 关闭画面不变」流程学得地图参照。
    fn learn_reference(grid: LumaGrid) -> MapReference {
        let mut tracker = StabilityTracker::new();
        assert_eq!(tracker.push(0, grid).unwrap(), None);
        let candidate = tracker
            .push(MIN_STABLE_MS, grid)
            .unwrap()
            .expect("连续稳定满 1000 ms 应产生候选");
        match candidate.confirm_menu_roundtrip(MenuCheck::Closed { after_close: grid }) {
            LearnOutcome::Adopted(reference) => reference,
            LearnOutcome::Fallback(reason) => panic!("预期采用参照，实际退化: {reason:?}"),
        }
    }

    /// 对指定单格施加恰好 `delta` 的亮度偏移（向 0 或 255 侧不会饱和截断）。
    fn shift_cell(value: u8, delta: u8) -> u8 {
        if value <= 255 - delta {
            value + delta
        } else {
            value - delta
        }
    }

    #[test]
    fn grid_counts_match_p8_spec() {
        assert_eq!(GRID_CELLS, 150);
        assert_eq!(COMPARED_CELLS, 134);
        assert_eq!(compared_indices().len(), 134);
    }

    #[test]
    fn brightness_diff_boundary_8_matches_and_9_mismatches() {
        // 合成数据：验证单格亮度差 8（含）与 9（超限）的精确边界。
        let reference = learn_reference(synthetic_map_grid());

        // 全部 134 格均差 8：每格仍算相符，不符格数为 0，应判定为地图。
        let mut diff8 = *reference.grid().cells();
        for idx in compared_indices() {
            diff8[idx] = shift_cell(diff8[idx], MAX_CELL_DIFF);
        }
        let res8 = reference.compare(&LumaGrid::from_cells(diff8));
        assert_eq!(res8.mismatched_cells, 0);
        assert_eq!(res8.matched_cells(), COMPARED_CELLS);
        assert_eq!(res8.max_cell_diff, 8);
        assert!(res8.is_map());

        // 将 7 个参与比对的格子改为差 9：超过最多 6 格不符上限，不应判定为地图。
        let mut diff9 = *reference.grid().cells();
        for &idx in compared_indices().iter().take(MAX_MISMATCH_CELLS + 1) {
            diff9[idx] = shift_cell(diff9[idx], MAX_CELL_DIFF + 1);
        }
        let res9 = reference.compare(&LumaGrid::from_cells(diff9));
        assert_eq!(res9.mismatched_cells, 7);
        assert_eq!(res9.matched_cells(), COMPARED_CELLS - 7);
        assert_eq!(res9.max_cell_diff, 9);
        assert!(!res9.is_map());
    }

    #[test]
    fn mismatch_count_boundary_6_matches_and_7_rejects() {
        // 合成数据：验证最多允许 6 格不符、7 格不符拒绝的边界。
        let reference = learn_reference(synthetic_map_grid());
        let indices = compared_indices();

        let mut six = *reference.grid().cells();
        for &idx in indices.iter().take(6) {
            six[idx] = shift_cell(six[idx], MAX_CELL_DIFF + 1);
        }
        let res6 = reference.compare(&LumaGrid::from_cells(six));
        assert_eq!(res6.mismatched_cells, 6);
        assert_eq!(res6.matched_cells(), 128);
        assert!(res6.is_map());
        assert!(reference.is_map(&LumaGrid::from_cells(six)));

        let mut seven = *reference.grid().cells();
        for &idx in indices.iter().take(7) {
            seven[idx] = shift_cell(seven[idx], MAX_CELL_DIFF + 1);
        }
        let res7 = reference.compare(&LumaGrid::from_cells(seven));
        assert_eq!(res7.mismatched_cells, 7);
        assert_eq!(res7.matched_cells(), 127);
        assert!(!res7.is_map());
        assert!(!reference.is_map(&LumaGrid::from_cells(seven)));
    }

    #[test]
    fn nameplate_region_changes_do_not_affect_compare_or_stability() {
        // 合成数据：左上角 8×2 地名牌区域剧烈变化不影响比对，也不打断 1 秒稳定追踪。
        let base = synthetic_map_grid();
        let mut with_nameplate = *base.cells();
        for row in 0..EXCLUDED_ROWS {
            for col in 0..EXCLUDED_COLS {
                with_nameplate[row * GRID_COLS + col] = 255;
            }
        }
        let with_nameplate = LumaGrid::from_cells(with_nameplate);

        let cmp = base.compare(&with_nameplate);
        assert_eq!(cmp.mismatched_cells, 0);
        assert_eq!(cmp.max_cell_diff, 0);
        assert!(cmp.is_map());

        // 紧邻 8×2 排除区外侧的 4 个边界格必须参与比对。
        for (col, row) in [(8, 0), (8, 1), (0, 2), (7, 2)] {
            assert!(!is_excluded_cell(col, row));
            let mut cells = *base.cells();
            let idx = row * GRID_COLS + col;
            cells[idx] = shift_cell(cells[idx], MAX_CELL_DIFF + 1);
            let border_cmp = base.compare(&LumaGrid::from_cells(cells));
            assert_eq!(
                border_cmp.mismatched_cells, 1,
                "边界外格 ({col}, {row}) 变化应计为不符"
            );
        }

        // 稳定追踪期间地名牌先亮后灭，仍应在第 1000 ms 产出稳定候选。
        let mut tracker = StabilityTracker::new();
        assert_eq!(tracker.push(100, with_nameplate).unwrap(), None);
        assert_eq!(tracker.push(600, base).unwrap(), None);
        let candidate = tracker
            .push(1_100, base)
            .unwrap()
            .expect("仅地名牌变化不应重置稳定计时");
        assert_eq!(candidate.stable_ms(), 1_000);
    }

    #[test]
    fn stability_duration_boundary_999ms_vs_1000ms_and_reset() {
        let map = synthetic_map_grid();
        let black = LumaGrid::from_cells([0u8; GRID_CELLS]);

        let mut tracker = StabilityTracker::new();
        assert_eq!(tracker.push(5_000, map).unwrap(), None);
        assert_eq!(tracker.push(5_999, map).unwrap(), None);
        assert_eq!(tracker.longest_stable_ms(), 999);

        let candidate = tracker
            .push(6_000, map)
            .unwrap()
            .expect("满 1000 ms 应产出稳定候选");
        assert_eq!(candidate.since_ms(), 5_000);
        assert_eq!(candidate.stable_until_ms(), 6_000);
        assert_eq!(candidate.stable_ms(), 1_000);
        assert_eq!(candidate.frame_count(), 3);

        // 中途画面突变会重置稳定起点，不能沿用之前的计时。
        let mut reset_tracker = StabilityTracker::new();
        assert_eq!(reset_tracker.push(0, map).unwrap(), None);
        assert_eq!(reset_tracker.push(900, map).unwrap(), None);
        assert_eq!(reset_tracker.push(1_000, black).unwrap(), None);
        assert_eq!(reset_tracker.push(1_999, black).unwrap(), None);
        let candidate_black = reset_tracker
            .push(2_000, black)
            .unwrap()
            .expect("新锚点满 1000 ms 后才产出候选");
        assert_eq!(candidate_black.since_ms(), 1_000);
        assert_eq!(candidate_black.grid(), &black);

        // 时间戳倒退必须报错。
        let err = reset_tracker.push(1_500, black).unwrap_err();
        assert_eq!(
            err,
            MapReferenceError::NonMonotonicTimestamp {
                previous_ms: 2_000,
                current_ms: 1_500,
            }
        );
    }

    #[test]
    fn menu_roundtrip_and_unstable_fallback_never_report_as_map() {
        let map = synthetic_map_grid();
        let other_scene = LumaGrid::from_cells([240u8; GRID_CELLS]);

        // 1. 稳定满 1 秒但按 X 未能打开菜单 -> 明确退化，绝不误报成地图。
        let mut tracker = StabilityTracker::new();
        tracker.push(0, map).unwrap();
        let candidate = tracker.push(1_000, map).unwrap().unwrap();
        let failed_open = candidate.confirm_menu_roundtrip(MenuCheck::MenuDidNotOpen);
        assert_eq!(
            failed_open,
            LearnOutcome::Fallback(FallbackReason::MenuDidNotOpen)
        );
        assert_eq!(failed_open.map_reference(), None);
        assert!(!failed_open.is_map(&map));

        // 2. 按 X 打开菜单，但按 B 关闭后画面已变化 -> 明确退化，绝不误报成地图。
        let changed_after_close = candidate.confirm_menu_roundtrip(MenuCheck::Closed {
            after_close: other_scene,
        });
        assert!(matches!(
            changed_after_close,
            LearnOutcome::Fallback(FallbackReason::ChangedAfterMenuClose { compare })
                if !compare.is_map()
        ));
        assert!(!changed_after_close.is_map(&map));
        assert!(!changed_after_close.is_map(&other_scene));

        // 3. 持续晃动（例如冲浪水面每 300 ms 变化）学不到稳定参照 -> 明确退化。
        let mut unstable = StabilityTracker::new();
        for step in 0..10u64 {
            let frame = if step % 2 == 0 { map } else { other_scene };
            assert_eq!(unstable.push(step * 300, frame).unwrap(), None);
        }
        let outcome = unstable.into_fallback();
        assert_eq!(
            outcome,
            LearnOutcome::Fallback(FallbackReason::Unstable {
                longest_stable_ms: 0,
                frames_observed: 10,
            })
        );
        assert!(!outcome.is_map(&map));

        // 4. 空输入 -> NoFrames 兜底。
        let empty = StabilityTracker::new().into_fallback();
        assert_eq!(empty, LearnOutcome::Fallback(FallbackReason::NoFrames));
        assert!(!empty.is_map(&map));
    }

    #[test]
    fn synthetic_non_map_scenes_are_not_recognized_as_map() {
        // 合成数据（非实机录像；实机录像对拍待实机数据导出后补充）：
        // 覆盖对话框、菜单、战斗、黑屏、红闪、淡入淡出六类非地图画面。
        let map = synthetic_map_grid();
        let reference = learn_reference(map);

        // 1. 对话框：底部 3 行被高亮白底文本框覆盖（45 格变化）。
        let mut dialog = *map.cells();
        for row in 7..GRID_ROWS {
            for col in 0..GRID_COLS {
                dialog[row * GRID_COLS + col] = 244;
            }
        }
        assert!(!reference.is_map(&LumaGrid::from_cells(dialog)));

        // 2. X 菜单：右侧 5 列（前 8 行）被高亮菜单面板覆盖。
        let mut menu = *map.cells();
        for row in 0..8 {
            for col in 10..GRID_COLS {
                menu[row * GRID_COLS + col] = 246;
            }
        }
        assert!(!reference.is_map(&LumaGrid::from_cells(menu)));

        // 3. 战斗画面：上方高亮战斗背景 + 下方深蓝/白操作栏。
        let mut battle = [0u8; GRID_CELLS];
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                battle[row * GRID_COLS + col] = if row < 7 { 228 } else { 42 };
            }
        }
        assert!(!reference.is_map(&LumaGrid::from_cells(battle)));

        // 4. 黑屏：全帧亮度接近 0。
        let black = LumaGrid::from_cells([0u8; GRID_CELLS]);
        assert!(!reference.is_map(&black));

        // 5. 红闪：纯红 RGB(255, 0, 0) 转灰度后全帧统一约 76。
        let red_rgb = [255u8, 0, 0].repeat(GRID_COLS * GRID_ROWS);
        let red_flash = LumaGrid::from_rgb(&red_rgb, GRID_COLS as u32, GRID_ROWS as u32).unwrap();
        assert!(!reference.is_map(&red_flash));

        // 6. 淡入淡出中间帧（向黑 20%/50%/80%，向白 20%/50%/80%）。
        for pct in [20u16, 50, 80] {
            let mut to_black = [0u8; GRID_CELLS];
            let mut to_white = [0u8; GRID_CELLS];
            for i in 0..GRID_CELLS {
                let v = u16::from(map.cells()[i]);
                to_black[i] = ((v * (100 - pct)) / 100) as u8;
                to_white[i] = (v + ((255 - v) * pct) / 100) as u8;
            }
            assert!(
                !reference.is_map(&LumaGrid::from_cells(to_black)),
                "向黑淡出 {pct}% 不应判为地图"
            );
            assert!(
                !reference.is_map(&LumaGrid::from_cells(to_white)),
                "向白淡入 {pct}% 不应判为地图"
            );
        }

        // 缓慢淡入过程（每 100 ms 全局亮度上升 4）不应被稳定追踪误判为稳定 1 秒。
        let mut fade_tracker = StabilityTracker::new();
        for step in 0..=20u64 {
            let v = (step * 4) as u8;
            let frame = LumaGrid::from_cells([v; GRID_CELLS]);
            assert_eq!(
                fade_tracker.push(step * 100, frame).unwrap(),
                None,
                "连续淡入第 {step} 步不应稳定成候选"
            );
        }
    }

    #[test]
    fn pixel_grid_extraction_and_serde_roundtrip() {
        // 30×20 灰度图：每格 2×2 像素，验证分格均值与四舍五入。
        let (w, h) = (30usize, 20usize);
        let mut gray = vec![0u8; w * h];
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                let expected = ((row * GRID_COLS + col) % 250) as u8;
                for dy in 0..2 {
                    for dx in 0..2 {
                        gray[(row * 2 + dy) * w + (col * 2 + dx)] = expected;
                    }
                }
            }
        }
        let grid_gray = LumaGrid::from_gray(&gray, w as u32, h as u32).unwrap();
        for row in 0..GRID_ROWS {
            for col in 0..GRID_COLS {
                assert_eq!(
                    grid_gray.cell(col, row),
                    Some(((row * GRID_COLS + col) % 250) as u8)
                );
            }
        }
        assert_eq!(grid_gray.cell(GRID_COLS, 0), None);

        // RGB / RGBA / BGRA 在同色像素上应得到完全一致的亮度网格。
        let mut rgb = Vec::with_capacity(w * h * 3);
        let mut rgba = Vec::with_capacity(w * h * 4);
        let mut bgra = Vec::with_capacity(w * h * 4);
        for &g in &gray {
            rgb.extend_from_slice(&[g, g.saturating_add(10), g.saturating_sub(10)]);
            rgba.extend_from_slice(&[g, g.saturating_add(10), g.saturating_sub(10), 0]);
            bgra.extend_from_slice(&[g.saturating_sub(10), g.saturating_add(10), g, 255]);
        }
        let g_rgb = LumaGrid::from_rgb(&rgb, w as u32, h as u32).unwrap();
        let g_rgba = LumaGrid::from_rgba(&rgba, w as u32, h as u32).unwrap();
        let g_bgra = LumaGrid::from_bgra(&bgra, w as u32, h as u32).unwrap();
        assert_eq!(g_rgb, g_rgba);
        assert_eq!(g_rgb, g_bgra);

        // 非整除尺寸（如 320×180）也应正常完整覆盖且不 panic。
        let non_divisible = vec![123u8; 320 * 180];
        let grid_320 = LumaGrid::from_gray(&non_divisible, 320, 180).unwrap();
        assert_eq!(grid_320.cells(), &[123u8; GRID_CELLS]);

        // 错误边界：尺寸过小、缓冲区长度不符、JSON 长度不是 150 均显式拒绝（R.2）。
        assert_eq!(
            LumaGrid::from_gray(&[0u8; 14 * 10], 14, 10),
            Err(MapReferenceError::FrameTooSmall {
                width: 14,
                height: 10
            })
        );
        assert_eq!(
            LumaGrid::from_gray(&[0u8; 149], 15, 10),
            Err(MapReferenceError::BufferLengthMismatch {
                width: 15,
                height: 10,
                channels: 1,
                actual: 149,
            })
        );
        assert!(serde_json::from_str::<LumaGrid>("[0, 1, 2]").is_err());

        let seq = ExportedSequence {
            source: "synthetic_test".to_string(),
            fps: 10.0,
            width: 30,
            height: 20,
            frames: vec![ExportedFrame {
                at_ms: 0,
                luma: grid_gray,
            }],
        };
        let encoded = serde_json::to_string(&seq).unwrap();
        let decoded: ExportedSequence = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, seq);
    }

    #[test]
    fn property_compare_symmetry_nameplate_invariance_and_exact_thresholds() {
        // 属性测试：对 64 组随机合成网格检验对称性、地名牌区域无关性与 8/9、6/7 阈值。
        let mut rng = Lcg::new(0x5038_4d41_5052_4546);
        let indices = compared_indices();

        for _ in 0..64 {
            let mut a = [0u8; GRID_CELLS];
            let mut b = [0u8; GRID_CELLS];
            for i in 0..GRID_CELLS {
                a[i] = rng.next_u8();
                b[i] = rng.next_u8();
            }
            let ga = LumaGrid::from_cells(a);
            let gb = LumaGrid::from_cells(b);

            // 自反性与对称性。
            assert_eq!(ga.compare(&ga).mismatched_cells, 0);
            assert_eq!(ga.compare(&gb), gb.compare(&ga));

            // 任意改写左上角 8×2 区域不改变比对结果。
            let mut b_nameplate = b;
            for row in 0..EXCLUDED_ROWS {
                for col in 0..EXCLUDED_COLS {
                    b_nameplate[row * GRID_COLS + col] = rng.next_u8();
                }
            }
            assert_eq!(ga.compare(&gb), ga.compare(&LumaGrid::from_cells(b_nameplate)));

            // 在有效 134 格中随机挑选 0..=12 个格分别偏移 8（全相符）或 9（精确计数）。
            let k = (rng.next_u32() as usize) % 13;
            let mut perturbed_8 = a;
            let mut perturbed_9 = a;
            let start = (rng.next_u32() as usize) % (COMPARED_CELLS - k + 1);
            for &idx in &indices[start..start + k] {
                perturbed_8[idx] = shift_cell(perturbed_8[idx], MAX_CELL_DIFF);
                perturbed_9[idx] = shift_cell(perturbed_9[idx], MAX_CELL_DIFF + 1);
            }
            let r8 = ga.compare(&LumaGrid::from_cells(perturbed_8));
            assert_eq!(r8.mismatched_cells, 0);
            assert!(r8.is_map());

            let r9 = ga.compare(&LumaGrid::from_cells(perturbed_9));
            assert_eq!(r9.mismatched_cells, k);
            assert_eq!(r9.matched_cells(), COMPARED_CELLS - k);
            assert_eq!(r9.is_map(), k <= MAX_MISMATCH_CELLS);
        }
    }
}
