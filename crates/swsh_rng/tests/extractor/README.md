# 剑盾对拍向量提取器

调用真实的 owoow.Core，把 `scenarios.json` 里每个场景的结果写成 JSON，供 `swsh_rng` 的测试逐字段比对。只在首次提取、改了场景清单或换上游版本时运行，不进 Cargo 工作区，也不进 CI。设计见[接入设计](../../../../docs/records/SWSH_INTEGRATION_PLAN.md)第 5 节。

## 准备

- Windows x64，.NET 10 SDK（便携版即可，`dotnet --version` 应为 `10.x`），Git，能访问 GitHub 和 NuGet。
- 一个不在系统盘、也不在仓库里的空目录，下文用 `D:\swsh-vectors`。全部中间文件都在里面，用完整个删除。

## 运行

在仓库根目录打开 PowerShell：

```powershell
$repo = (Get-Location).Path
$work = 'D:\swsh-vectors'
New-Item -ItemType Directory $work
$env:DOTNET_CLI_HOME = "$work\dotnet-home"
$env:NUGET_PACKAGES = "$work\nuget"
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'

# 两个目录必须同级：工程按 ..\owoow 引用上游。
git clone https://github.com/LegoFigure11/owoow "$work\owoow"
git -C "$work\owoow" checkout dad88243af75c28301bea4920e789f399d23f3ce
Copy-Item -Recurse "$repo\crates\swsh_rng\tests\extractor" "$work\extractor"

Set-Location "$work\extractor"
dotnet run -c Release -- scenarios.json ..\owoow ..\out
$LASTEXITCODE
Copy-Item ..\out\*.json "$repo\crates\swsh_rng\tests\fixtures\"
Set-Location $repo
```

退出码：

| 退出码 | 含义 | 怎么办 |
| --- | --- | --- |
| 0 | 全部完成，样例帧核对无误 | 把产物拷回仓库 |
| 1 | 中途失败，没有写出完整结果 | 把错误信息反馈回来 |
| 2 | 文件都写出来了，但有场景与预想不符 | 产物照样拷回，连同以“问题：”开头的各行一起反馈。这些行也写在 `owoow-manifest.json` 的 `problems` 里 |

编译失败时 `dotnet run` 也返回 1，控制台会列出编译错误。

## 产物

写到 `crates/swsh_rng/tests/fixtures/`，连同清单一起提交，不手改：

| 文件 | 内容 |
| --- | --- |
| `owoow-prng.json` | `next`、`prev`、`next_int`、前进与后退跳步 |
| `owoow-seed.json` | 128 次观测反解、动作序列、上游重定位 |
| `owoow-approach.json` | 关菜单消耗、关菜单时间线、环境消耗、雨点数 |
| `owoow-encounters.json` | 各版本各类型遭遇表与个体数据的摘要，队首特性、气场、暗雷遇敌率和性格表 |
| `owoow-static.json`、`owoow-symbol.json`、`owoow-hidden.json`、`owoow-fishing.json` | 四类遭遇，不开筛选，每个场景 1000 帧 |
| `owoow-filters.json` | 开筛选的场景，含故意与上游不同的几个（名字以 `deviation-` 开头） |
| `owoow-items.json` | ID 抽奖与机巧合成 |
| `owoow-manifest.json` | 上游提交号、PKHeX 与 .NET 版本、场景清单和各文件的 SHA-256、遇到的问题 |

## 格式

每个文件是一组表。一张表有 `name`、`columns`（列名，用竖线隔开）、`count`（总行数）、`sha256` 和 `rows`。逐帧结果的 `rows` 只存前 32 行，遭遇表与个体数据只存摘要。`sha256` 盖住全部行：每行末尾加一个换行符，整体按 UTF-8 计算。

上游给界面看的字符串已还原成数：推进数去掉千分位，`jump` 去掉加号，闪光写成异或值（0 为方块，1 到 15 为星形），体型只留数值，持有物去掉概率。没有值的列写 `-`；性别列的 `-` 是无性别，`C` 是上游“随迷人之躯”的写法。

## 改场景清单

`scenarios.json` 每行一个场景，字段全部必填，形状见 [`Scenarios.cs`](Scenarios.cs)。`expect` 列出结果里至少要出现一次的取值，用来确认场景真的走到了想覆盖的分支。改完先运行：

```powershell
Set-Location crates
cargo test -p swsh_rng --test scenarios
```

它核对区域、天气、物种都存在，并检查覆盖矩阵没有漏格，不需要 .NET。改了输出格式或取样规则时，把 `Program.cs` 里的 `ExtractorVersion` 加一。
