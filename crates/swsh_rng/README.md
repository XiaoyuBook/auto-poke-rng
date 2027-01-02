# 剑盾旷野乱数纯计算库

本库只做《宝可梦 剑／盾》旷野乱数（Overworld RNG）的确定性计算，无工作区路径依赖，也不含设备、画面或界面概念。设计与验收标准见[接入设计](../../docs/records/SWSH_INTEGRATION_PLAN.md)，观测闭环与自动流程在 [`swsh_automation`](../swsh_automation/README.md)。

```powershell
Set-Location crates
cargo test -p swsh_rng
cargo clippy -p swsh_rng --all-targets --all-features -- -D warnings
```

## 模块与调用约定

- `prng`：`Xoroshiro128Plus` 与 128 位状态 `State`。全零不是合法状态，`State::new(0, 0)` 返回 `None`。`next_int` 是掩码拒绝采样，同时返回本次消耗的推进数。
- `jump`：前进或后退任意步，耗时与步数无关；`advances_between` 逐步数两个状态之间的距离。
- `observe`：动作位与观测的类型。识别端只报动作类别 A 或 B，哪一类是物理动作由求解器一并求出；看不清报 `Sighting::UNCLEAR`，它不产生方程，但照常占一次推进。
- `seed_solver`：不知道任何状态时，从连续观测求出状态。无矛盾时冗余达到 32 才确认，剔除一次误判之后要达到 44；在那之前被怀疑的观测一直留在窗口里。
- `relocate`：已知基准状态时，用几十次观测在 `Window` 范围内找回位置。`Window::new` 校验端点和长度；`widen` 只接受包含原范围的新范围，否则 panic。

求解器能发现动作类别看错，**发现不了**落在最后几次的漏记或多记，得到的位置会整体偏移。调用方要用后续观测复核，范围见接入设计第 6.6 节。

## 来源与许可

算法移植自 [owoow](https://github.com/LegoFigure11/owoow) 提交 `dad88243af75c28301bea4920e789f399d23f3ce`（GPL-3.0）。owoow 没有“或更高版本”的声明，本库的许可字段因此是 `GPL-3.0-only`。

发生器的语义取自 PKHeX 的 `Xoroshiro128Plus`（GPL-3.0），owoow 经它取数。跳步不抄上游的多项式表，矩阵由步进函数现算。

## 与上游对照

`tests/fixtures/owoow-tables.json` 是 owoow 源码里的三张常量表：两张跳步表和 128 次观测的反解表。测试用它们核对现算的结果，生产代码不读。在仓库根目录重新提取：

```powershell
python -I -X utf8 crates/swsh_rng/tools/extract_tables.py <owoow 检出目录> crates/swsh_rng/tests/fixtures/owoow-tables.json
```
