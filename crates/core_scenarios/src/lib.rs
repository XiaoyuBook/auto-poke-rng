//! 跨生产模块的无头回放测试入口。

#![forbid(unsafe_code)]

/// 在本应用前台按 Esc：宿主键盘把它绑定到此刻的运行编号，再按编号停止。没有运行时不做任何事。
pub fn press_esc(core: &bdsp_core_gateway::CoreGateway) {
    if let Some(run) = core.stoppable_run() {
        core.stop_run(run);
    }
}
