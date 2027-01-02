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

- `encounter`：遭遇表、定点表与个体数据。区域、物种、天气都用上游的英文键，配置和界面保存的也是这些键。区域与天气的组合无效时 `Area::table` 返回 `None`。物种键末尾的 `-数字` 是形态编号（如 `Raichu-1`）；`Ho-Oh` 这样的名字不是形态。
- `names`：英文键到中文名。`zh` 查不到返回 `None`，`display` 查不到时显示英文键。全角数字和字母已折成半角。
- `menu_close`：关 X 菜单消耗的推进数、连续开关的时间线，以及由观测到的消耗反推 NPC 数。同样的 NPC 数在不同状态下消耗不同；不推方向时反推结果可能不止一个。
- `environment`：雨点、飞入区域的消耗。`Approach` 把它们和关菜单按游戏里的次序合起来，四类生成器共用。
- `profile`：版本、TID、SID 和两种护符。TSV 现算，不保存。
- `generate`：`Setup` 说明前提，`Generator::new` 查表并校验，区域、天气、物种的组合无效时返回 `SetupError`；`Generator::generate` 算出一个状态对应的个体。四类遭遇都走这一个入口。
- `mark`：33 种证章的键与判定。时间证章和天气证章各算一种，不细分。
- `filter`：筛选条件。各项之间是“并且”，同一项里勾选的几种是“或者”，没有勾选就不筛。
- `search`：在一段推进数里找符合条件的帧，按 8192 帧一块并行，结果按推进数升序，与线程数无关。取消在一块之内生效，已给出的是完整结果的开头一段。符合条件的帧多于上限时 `truncated` 为真。
- `item`：ID 抽奖和机巧合成的结果。抽奖传能力页上显示的 ID，只比后五位，与判定闪光的 TID、SID 无关；机巧合成的投入只分球果颜色和糖饰材料。

求解器能发现动作类别看错，**发现不了**落在最后几次的漏记或多记，得到的位置会整体偏移。调用方要用后续观测复核，范围见接入设计第 6.6 节。

## 来源与许可

算法移植自 [owoow](https://github.com/LegoFigure11/owoow) 提交 `dad88243af75c28301bea4920e789f399d23f3ce`（GPL-3.0）。owoow 没有“或更高版本”的声明，本库的许可字段因此是 `GPL-3.0-only`。

发生器的语义取自 PKHeX 的 `Xoroshiro128Plus`（GPL-3.0），owoow 经它取数。跳步不抄上游的多项式表，矩阵由步进函数现算。

内置数据在 `resources/`，编译进程序，首次使用时严格解析，格式不符即 panic：

- `resources/owoow/`：上游的九个 JSON，原样入库，提交号与哈希见[来源说明](resources/owoow/SOURCE.md)。各区域可出现的天气改编自 owoow 源码里的表（owoow 注明取自 pkNX），写在 [`weather_by_area.rs`](src/encounter/weather_by_area.rs)。
- `resources/names_zh.json`：中文名对照表。`status` 为 `pkhex` 的条目逐字取自 PKHeX `26.05.05` 的简体中文文本（GPL-3.0），`source` 是文件名与行号，不手改；`composed` 是拼合的名字，`uncertain` 是草稿，译名直接在这份文件里改。

## 核对中文名表

改过名表或换了上游版本后，用 `tools/names/` 的两个脚本核对，只需要 Python 标准库。`extract.py` 从源文件提取应有的键，`verify.py` 调用它，并逐条比对来源、形态编号和重名。

```powershell
# 两个上游检出放在仓库之外。
git clone https://github.com/LegoFigure11/owoow <owoow 检出目录>
git -C <owoow 检出目录> checkout dad88243af75c28301bea4920e789f399d23f3ce
git clone --depth 1 --branch 26.05.05 https://github.com/kwsch/PKHeX <PKHeX 检出目录>
# 脚本要求 PKHeX 的文件平放在同一个目录。
New-Item -ItemType Directory <PKHeX 文件目录>
Get-ChildItem <PKHeX 检出目录>\PKHeX.Core -Recurse -Include 'text_*_en.txt', 'text_*_zh-Hans.txt', 'RibbonIndex.cs' | Copy-Item -Destination <PKHeX 文件目录>
python -B -I -X utf8 crates/swsh_rng/tools/names/verify.py <owoow 检出目录> <PKHeX 文件目录> crates/swsh_rng/resources
```

末行为 `结果: 通过`、退出码 0 即核对无误。

## 与上游对照

`tests/fixtures/owoow-tables.json` 是 owoow 源码里的三张常量表：两张跳步表和 128 次观测的反解表。测试用它们核对现算的结果，生产代码不读。在仓库根目录重新提取：

```powershell
python -I -X utf8 crates/swsh_rng/tools/extract_tables.py <owoow 检出目录> crates/swsh_rng/tests/fixtures/owoow-tables.json
```

上游程序的逐帧输出由[向量提取器](tests/extractor/README.md)导出，需要 .NET 10 SDK。`tests/scenarios.rs` 先校验它的场景清单，`tests/vector_fixtures.rs` 核对产物与清单的哈希。产物不手改：要改就改场景或提取器，重跑后整批替换。

`tests/vectors_*.rs` 逐行对照这些产物。每组先逐字段比对入库的行（逐帧结果是前 32 行），再用行数和 SHA-256 盖住整组，并要求每一组都有人比对。与上游故意不同的地方限于接入设计第 3.7 节所列，在测试里单独断言。

搜索吞吐量用 release 单独测：

```powershell
cargo test --release --manifest-path crates/Cargo.toml -p swsh_rng --test bench_search -- --ignored --nocapture
```
