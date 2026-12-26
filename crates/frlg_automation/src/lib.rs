//! 火红／叶绿自动流程：按方案执行本机草丛校准或生成 2.0 连续运行工程。
//!
//! [`grass`] 按实测耗时校正启动和推帧。[`initialization`] 按新帧确认首轮设置。

#![forbid(unsafe_code)]

/// 摘要的小写十六进制（指纹、清单与预校准共用）。
pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 文字 UTF-8 字节的 SHA-256，小写十六进制。
pub(crate) fn sha256_hex(text: &str) -> String {
    hex(&content_digest(text.as_bytes()))
}

/// 对本地模板索引和原图字节生成一致性摘要，供导入写盘与重新加载共用。
pub fn content_digest(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

pub mod builtin_images;
pub mod grass;
pub mod initialization;
pub mod json;
pub mod package;
pub mod precalibration;
pub mod project;
pub mod scan;
pub mod shiny_policy;
pub mod sound;
pub mod supervisor;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
