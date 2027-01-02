# 剑盾旷野乱数纯计算库

本库只做《宝可梦 剑／盾》旷野乱数（Overworld RNG）的确定性计算，无工作区路径依赖，也不含设备、画面或界面概念。设计与验收标准见[接入设计](../../docs/records/SWSH_INTEGRATION_PLAN.md)，观测闭环与自动流程在 [`swsh_automation`](../swsh_automation/README.md)。

```powershell
Set-Location crates
cargo test -p swsh_rng
cargo clippy -p swsh_rng --all-targets --all-features -- -D warnings
```

## 来源与许可

算法移植自 [owoow](https://github.com/LegoFigure11/owoow) 提交 `dad88243af75c28301bea4920e789f399d23f3ce`（GPL-3.0）。owoow 没有“或更高版本”的声明，本库的许可字段因此是 `GPL-3.0-only`。
