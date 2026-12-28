# 通用运行件

`run_kit` 收纳各游戏流程和手动工具共用的运行代码。它借用调用方已打开的视频源、手柄租约和 OCR 引擎，不管理连接、运行槽和业务重试，不含任何游戏的规则。

## 时钟与取帧

- `timing::SystemActionClock` 与视频帧共享单调毫秒原点。回放可注入 `ActionClock` 或 `ClockFns`，以及 `CancelCheck`（例如 `|| token.is_cancelled()`）。同一运行的定拍时钟和帧时间须使用同一原点。`ActionContext::wait_until` 返回实际迟到毫秒数，供调用方决定是否仍可按键。
- 读钟会投递画面的回放需实现 `peek_ms`，让期限复核只读取当前毫秒。外部推进的 `VirtualClock` 通过 `Clock::advance_signal` 同时返回当前毫秒和本刻度结束信号。等帧时任一发布、推进或取消都会触发复查，普通按键租期仍按共享时钟计算。
- `timing::FrameCursor` 绑定视频代数，等待采集时刻达标且序号递增的帧。换代后重新创建游标。`tap_report`、`tap_button` 要求调用方提供已归中的独占租约。按键保持时间从按下写入完成后起算，取消时为已写出的按下尝试松开。`tap_report_checked` 由串口线程在写出按下前复核，未通过时按下和松开都不写。
- `clock::VideoClock` 是桌面流程的单调时钟，与视频采集同一原点。`clock::CaptureClock` 把任务的 `Clock` 和取消令牌接成动作时钟，取消、发布或虚拟推进都会打断等待。`clock::AutomationSleeper` 供回放注入等待。

## 脚本适配

- `script_bridge::LeaseGamepadSink` 将脚本按键写入同一租约。WAIT 暂停时发送中立状态并保留租约，恢复时重放保持键。首键被门禁或写出前复核拒绝时，静默释放已中立的租约。`VisionLabelEvaluator` 仅在脚本实际执行视觉求值时读取 `FrameHub`。
- `script_bridge::check_label_executable` 判断标签在指定运行器版本、扩展模式和画面尺寸下能否执行，运行前检查与运行时共用同一结论。

## 脚本循环

`script_loop::drive_script` 是编辑器脚本和自动任务脚本共用的执行循环，固定次序为“轮询前检查、轮询、轮询后检查、等待”，叫停时停止解释器并交还租约。各入口实现 `ScriptHost`，决定每次轮询的语句数、停止条件、控制命令和等待方式，并自行记录叫停原因。运行时不执行脚本的流程不能使用它，由架构门禁检查。

## 验证

```powershell
cargo test --locked --manifest-path crates/Cargo.toml -p run_kit --all-features
cargo test --locked --manifest-path crates/Cargo.toml -p core_scenarios --test script
```
