//! 火红／叶绿自动流程：由方案生成 2.0 运行工程，并在通用脚本运行时中执行。
//!
//! 正式流程沿用玩家安装的 2.0 ECS 包。[`initialization`] 按新帧确认首轮设置。

#![forbid(unsafe_code)]

/// 摘要的小写十六进制（指纹、清单与预校准共用）。
pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 文字 UTF-8 字节的 SHA-256，小写十六进制。
pub(crate) fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(text.as_bytes()))
}

pub mod initialization;
pub mod json;
pub mod package;
pub mod precalibration;
pub mod project;
pub mod scan;
pub mod shiny_policy;
pub mod supervisor;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
