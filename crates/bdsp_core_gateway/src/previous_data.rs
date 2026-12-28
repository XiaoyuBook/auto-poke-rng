//! 应用标识符决定默认数据目录的名字。旧标识符留下的目录只提示，不搬迁。

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::{self, JoinHandle},
};

use table_and_logs::{LogLevel, LogMessage};

use crate::{CoreGateway, wall_ms};

/// 旧应用标识符。只用来推算旧数据目录的位置，不得用于读写。
const PREVIOUS_IDENTIFIER: &str = "org.xiaoyubook.auto-bdsp-rng";

/// 首次在默认数据目录启动时，新旧两个目录的完整位置。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviousDataDir {
    current: PathBuf,
    previous: PathBuf,
}

impl PreviousDataDir {
    /// 在创建默认数据目录 `current` 之前调用，旧目录是它的同级目录。
    /// `current` 已存在或状态读不出来时返回 `None`。这里不访问旧目录，也不产生任何写入。
    pub fn before_first_start(current: &Path) -> Option<Self> {
        // 取得目录独占权时就会创建 `current`，之后无法再区分首次启动，所以必须在那之前判断。
        if !matches!(current.try_exists(), Ok(false)) {
            return None;
        }
        Some(Self {
            current: current.to_path_buf(),
            previous: current.with_file_name(PREVIOUS_IDENTIFIER),
        })
    }
}

impl CoreGateway {
    /// 旧数据目录存在时写一条日志，给出两个目录的完整位置。除查询目录是否存在外，不读、不写、不删旧目录。
    /// 查询在独立线程进行，漫游目录位于慢速网络盘时也不推迟主窗口。线程建不起来或目录查不到都不提示、不报错。
    /// 返回的句柄只供测试等待，丢弃它不影响提示。线程只持有日志，不会拖住退出时的排空。
    pub fn log_previous_data_dir(&self, dirs: PreviousDataDir) -> Option<JoinHandle<()>> {
        let logs = Arc::clone(&self.logs);
        thread::Builder::new()
            .name("previous-data-dir".into())
            .spawn(move || {
                if dirs.previous.is_dir() {
                    logs.publish(LogMessage::new(
                        wall_ms(),
                        LogLevel::Info,
                        "app",
                        format!(
                            "数据目录已改用新位置：{}。发现旧数据目录：{}。程序不会读取或改动旧目录，如需沿用请手动复制。",
                            dirs.current.display(),
                            dirs.previous.display()
                        ),
                    ));
                }
            })
            .ok()
    }
}
