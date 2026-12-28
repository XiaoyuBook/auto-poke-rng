//! 火红／叶绿纯代码自动流程：草丛校准、首轮识图初始化、内置识图库、能力反查与声音判闪。
//!
//! [`flow`] 按路线表执行整个流程，只通过设备接口按键、看画面和取时间。
//! [`grass`] 按实测耗时校正启动和推帧。[`initialization`] 按新帧确认首轮设置。

#![forbid(unsafe_code)]

/// 摘要的小写十六进制编码。
#[cfg(test)]
pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 计算字节切片的 SHA-256 摘要，供内置识图库与声音判闪夹具校验共用。
pub fn content_digest(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

pub mod builtin_images;
pub mod candy;
pub mod console;
pub mod flow;
pub mod grass;
pub mod initialization;
pub mod json;
pub mod locate;
pub mod map_reference;
pub mod project;
pub mod scan;
pub mod sound;
