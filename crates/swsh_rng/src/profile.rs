//! 存档信息里会影响遭遇结果的部分。

use crate::encounter::Version;

/// 玩家手动填写，程序不读取存档。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub version: Version,
    /// 内部的 16 位训练家编号，不是能力页上显示的 6 位 ID。
    pub tid: u16,
    pub sid: u16,
    pub shiny_charm: bool,
    pub mark_charm: bool,
}

impl Profile {
    /// 判定闪光用的训练家值。
    pub fn tsv(&self) -> u16 {
        self.tid ^ self.sid
    }
}
