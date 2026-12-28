//! 脚本执行循环。所有入口共用同一套“停止检查、轮询、等待、清理”的先后次序。

use arbiter::Clock;
use ecs_runtime::{RuntimeClock, ScriptError, ScriptProgress, ScriptRuntime};

/// 把任务共用的单调时钟接给解释器，单位为毫秒。
pub struct ScriptClock<'a>(pub &'a dyn Clock);

impl RuntimeClock for ScriptClock<'_> {
    fn now_ms(&self) -> u64 {
        self.0.now_ms()
    }
}

/// 由 [`drive_script`] 驱动的解释器。
pub type HostedRuntime<'r, 'c> = ScriptRuntime<'r, ScriptClock<'c>>;

/// 执行循环中由各入口决定的部分。返回 `bool` 的方法以 `false` 要求停止脚本，
/// 停止的原因由实现自行记录，循环负责停止解释器并交还租约。
pub trait ScriptHost {
    /// 每次轮询最多执行的语句数。轮询之间才会检查停止，数值越大，停止和状态发布的间隔越长。
    const POLL_STEPS: usize;

    /// 每次轮询前检查停止与设备状态，也可在此处理暂停、恢复等控制命令。
    fn before_poll(&mut self, runtime: &mut HostedRuntime<'_, '_>) -> bool;

    /// 轮询刚返回时调用，早于对结果的处理。此时返回 `false` 会覆盖已完成或出错的结果。
    fn after_poll(
        &mut self,
        _runtime: &HostedRuntime<'_, '_>,
        _progress: &Result<ScriptProgress, ScriptError>,
    ) -> bool {
        true
    }

    /// 等待脚本的下一个动作。`remaining_ms` 为剩余毫秒，脚本已暂停时为 `None`。允许提前返回。
    fn wait(&mut self, remaining_ms: Option<u32>) -> bool;
}

/// 循环的结束方式。三种情况下解释器都已完成清理，租约已交还。
#[derive(Debug)]
pub enum ScriptEnd {
    /// 脚本执行完毕。
    Finished,
    /// 由 [`ScriptHost`] 叫停，附带归中与释放租约的结果。
    Stopped(Result<(), ScriptError>),
    /// 解释或写出失败。
    Failed(ScriptError),
}

/// 驱动脚本直到结束、出错或被叫停。`runtime` 由调用方保留，便于读取终态。
pub fn drive_script<H: ScriptHost>(runtime: &mut HostedRuntime<'_, '_>, host: &mut H) -> ScriptEnd {
    loop {
        if !host.before_poll(runtime) {
            return ScriptEnd::Stopped(runtime.stop());
        }
        let progress = runtime.poll(H::POLL_STEPS);
        // SPEC-LOCK：轮询中可能正等待串口，期间收到的停止要先于本次结果处理。
        if !host.after_poll(runtime, &progress) {
            return ScriptEnd::Stopped(runtime.stop());
        }
        let remaining = match progress {
            Ok(ScriptProgress::Runnable) => continue,
            Ok(ScriptProgress::Waiting(millis)) => Some(millis),
            Ok(ScriptProgress::Paused) => None,
            Ok(ScriptProgress::Finished) => return ScriptEnd::Finished,
            Err(error) => return ScriptEnd::Failed(error),
        };
        if !host.wait(remaining) {
            return ScriptEnd::Stopped(runtime.stop());
        }
    }
}
