//! BDSP 单步业务动作与实时探针。

#![forbid(unsafe_code)]

pub mod blink;
pub mod blink_locator;
pub mod eye_locator;
pub mod ocr_panels;
pub mod timing;
pub mod zoom;
pub mod zoom_control;

pub use controller_port;
pub use video_hub;
pub use vision_ops;
