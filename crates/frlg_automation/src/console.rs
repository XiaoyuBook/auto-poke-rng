//! 两种主机的差别：开场肩键的时刻，以及系统画面的识图标签。
//!
//! 启动表的差别在 [`Console`] 里：Switch 2 比 Switch 1 早 750 毫秒，
//! [`seed_rows`](crate::scan::seed_rows) 给出的时刻已经包含。其余按键两种主机相同。
pub use frlg_rng::seed_mode::Console;

/// 开场肩键的时刻，单位毫秒，从恢复游戏的 A 松开起算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shoulder {
    /// 没有认出版权页暗转时按下 R 的时刻。
    pub r_down_ms: u64,
    /// 没有认出版权页暗转时按下 L 的时刻。
    pub l_down_ms: u64,
    /// 松开的时刻，也是使用肩键时封面键的最早时刻。
    pub release_ms: i32,
}

// #10 附录 C.1 / H12：0.0.3 脚本的 L、R 都在 4700 ms 按下，再保持 25820 ms 加平台偏移，
// 所以 Switch 1 在 30520 松开，Switch 2 在 29770 松开。
// R 提前到 3700 只在 Switch 2 上有实机依据，Switch 1 保持脚本的时刻，不能跟着提前。
const SWITCH_1: Shoulder = Shoulder {
    r_down_ms: 4700,
    l_down_ms: 4700,
    release_ms: 30520,
};
const SWITCH_2: Shoulder = Shoulder {
    r_down_ms: 3700,
    l_down_ms: 4700,
    release_ms: 29770,
};

/// 该主机的肩键时刻。
pub const fn shoulder(console: Console) -> Shoulder {
    match console {
        Console::Switch => SWITCH_1,
        Console::Switch2 => SWITCH_2,
    }
}

/// 流程里写的是 Switch 2 的标签名，换成该主机自己的。没有 `_NS2` 后缀的标签两种主机共用。
///
/// 素材包给 Switch 1 的标签与 Switch 2 同名，只少 `_NS2` 后缀，图片和识别区域各不相同。
pub fn system_label(console: Console, name: &'static str) -> &'static str {
    match console {
        Console::Switch => name.strip_suffix("_NS2").unwrap_or(name),
        Console::Switch2 => name,
    }
}
