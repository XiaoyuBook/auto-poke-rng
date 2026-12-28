//! 跨游戏通用运行件：动作时钟与可取消等待、视频帧游标、手柄与视觉的脚本适配。
//!
//! 只借用调用方已打开的视频源、手柄租约和 OCR 引擎，不管理连接、运行槽与重试。

#![forbid(unsafe_code)]

pub mod clock;
pub mod script_bridge;
pub mod script_loop;
pub mod timing;
