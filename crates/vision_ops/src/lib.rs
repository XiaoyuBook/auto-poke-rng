//! 像素处理、模板匹配与文字识别算子。
//!
//! 文字识别引擎由默认开启的 `ocr` feature 提供。关闭后不导出 `ocr` 模块，
//! 用到它的调用方在编译期报错，不会留到运行时才发现没有引擎。

#![forbid(unsafe_code)]

pub mod image_label;
#[cfg(feature = "ocr")]
pub mod ocr;
pub mod pixel;
pub mod template;

/// 标签匹配得分，兼容范围 `0..=100`。单位是评分点，不是原始 NCC 系数。
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LabelScore(u8);

impl LabelScore {
    /// 超过 100 时返回 `None`，不静默截断。
    pub fn new(points: u8) -> Option<Self> {
        (points <= 100).then_some(Self(points))
    }

    /// 返回 `0..=100` 范围内的整数评分点。
    pub fn points(self) -> u8 {
        self.0
    }
}
