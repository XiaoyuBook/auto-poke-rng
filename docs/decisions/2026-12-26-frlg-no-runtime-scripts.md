# 决策：火红叶绿运行时不执行脚本

状态：已实施

## 背景

火红叶绿一键乱数最初同时维护了两套执行路径：一套由本应用打包并补丁外部 frlg-auto-rng 2.0（0.0.3）`.ecs` 脚本包再交给 `ecs_runtime` 解释执行，另一套是由 Rust 直接驱动手柄、画面识别、能力反查与累计校正的原生流程。两套路径共存带来了持续的高额维护成本：

- 网关和 `frlg_automation` 被迫同时维护脚本包指纹、工程生成、脚本补丁锚点、阶段监督、预校准文件、外建函数注入与合成脚本夹具（`testkit`），并把 `frlg_automation` 绑定到 `ecs_assets`。
- 脚本依赖上游 0.0.3 固定文本和私有 `.IL` 资产，CI 无法在没有外部脚本包的情况下跑真实行为对拍；一处黑屏吞键、时差或帧率偏差都要同时修改补丁锚点和原生代码。
- 实机调试已经证明原生 Rust 流程能直接控制按键边沿、采集帧时钟、失败诊断归档和内置去重 PNG 识图库，不依赖脚本解释器或外部图片包。

## 决定

- 在 issue #10 工作包 P5 中直接移除火红叶绿的 2.0 脚本入口（正式版／时间轴版）、脚本包检查与导入命令（`frlg.package`、`frlg.importImages`）、工程生成、脚本补丁、阶段监督、预校准与仅脚本具备的选项（出闪后继续抓捕、麻痹、点到为止、道具乱数、遇到别的闪光不停）。
- 火红叶绿运行时只保留纯代码原生流程，使用编译内置的去重 PNG 识图库，不再依赖 `ecs_assets`、`FRLG_SCRIPT_PACKAGE` 或外部脚本包。
- 旧设置与旧方案文件保持可读、用户目录中的历史文件不删除；对明确指定脚本入口的运行或资格请求直接返回 `ROUTE_UNSUPPORTED` 中文错误，禁止静默回落到原生流程。
- 珍钻复刻的脚本编辑器与自动脚本体系（`ecs_runtime`、`ecs_assets` 及打包的 `../script`）完整保留，不受影响。
- 在 [check-rust-architecture.ps1](../../scripts/check-rust-architecture.ps1) 中新增门禁：除为将来 P11「导出复现脚本」写明位置的导出模块外，火红叶绿源码与测试中禁止出现脚本编译与执行入口。

## 放弃的方案

- **保留 2.0 脚本入口作为后备路径，等所有原生路线补齐后再删**：
  - 放弃理由：两套路径共用 `frlg.rs`、`script.rs`、`RunOptions`、`FrlgRunHooks` 与测试夹具，保留脚本入口会让后续 P6–P12 每次扩展路线、调整状态机和收敛设置结构时都要反复兼顾脚本补丁和锚点测试，显著增加返工与回归风险。原生路线已经能用 160 份录制对照数据（[flow_reference.rs](../../crates/frlg_automation/tests/flow_reference.rs)）锁定原版按键与摇杆时序，不再需要靠运行时继续执行脚本来保底。
  - 重新考虑的条件：仅当未来出现无法用本应用原生流程覆盖、且社区维护者明确需要运行任意第三方自定义火红叶绿 `.ecs` 脚本的场景时，才考虑通过独立显式入口重新评估，且不得重新耦合原生校准与路线实现。

## 验证

- `scripts/check-rust-architecture.ps1` 已校验 `frlg_automation` 仅依赖 `frlg_rng`，并对火红叶绿源码与测试执行禁脚本门禁（通过临时注入违规调用确认门禁拦截后恢复）。
- `crates/bdsp_core_gateway/tests/frlg.rs` 中的 `legacy_settings_and_saved_script_plans_remain_readable_and_never_fallback_to_native` 覆盖真实旧设置／旧方案样本读取、旧文件保护与脚本入口拒绝。
- 无 `FRLG_SCRIPT_PACKAGE` 环境下全量测试（`scripts/test-affected.ps1 -Full`）与文档门禁（`node scripts/verify-docs.mjs`）全部通过。
