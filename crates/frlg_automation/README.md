# 火红叶绿 2.0 运行工程

本库将[自动方案](../frlg_rng/README.md)用于草丛实机校准或 2.0 连续运行。前者使用随程序内置的识图库，后者从玩家安装的 frlg-auto-rng 2.0 ECS 脚本包生成工程。网关的使用方式见[网关说明](../bdsp_core_gateway/README.md#火红叶绿)。

```powershell
Set-Location crates
cargo test -p frlg_automation
$env:FRLG_SCRIPT_PACKAGE = '<auto-poke-rng-scripts 检出目录>\bundles\frlg-automation\files'
cargo test -p frlg_automation --test package_reference
```

## 模块

- [`grass`](src/grass.rs) 根据英文火红 Switch 2 华蓝洞窟 1F 草丛实测计算校准计划。目标取对应模式的首个物理行，封面时刻加 33 ms 并扣除实测指令开销。第 0 轮测 F1（60 Hz）与 F2（120 Hz），扣除普通姿态 303 帧。超过 14400 帧时扣除电视转场 5558 和初始 675 帧，余量按每圈 314 帧分配。菜单修正消耗 131 帧。
- 草丛校准从实测性格、等级、性别和六项能力反推 IV 区间，按遭遇组合表复核物种与等级，依次查三种野生方法。以目标为中心，先查 ±20 行和 ±100 帧（电视 ±1000），再查 ±25 行，之后按 25/5000、30/10000、30/30000 扩窗，首个有解窗口保留全部候选。只对唯一普通个体估算下一轮参数。
- [`Calibration`](src/grass/calibration.rs) 从已执行的修正和本轮偏差还原绝对落点。首轮 Seed 最多修正 4 行，次轮取偏差的一半，此后按最近 12 个落点的众数修正，首轮之后每轮最多 2 行。整圈和余帧分开估计，近 6 个落点用于估算抖动。相同等待下相邻圈近 10 轮需 5 票，目标 Seed 的相邻帧近 5 次需 3 票。每次运行重新测量。
- [`initialization`](src/initialization.rs) 在英文火红 Switch 2 普通野生草丛路线用同一手柄完成首轮检查。叶绿、Switch 1、定点、钓鱼、狩猎地带、道具乱数、神秘礼物及其他组合沿用原有资格和 ECS 检查，日版沿用搜索限制。
- 脚本入口运行时，只有写入方案参数前的入口和库指纹符合 0.0.3 才调用 `project::split_initialization`，未知包拒绝启动。无设备预检副本复用包内合法性检测、目标查表、启动时限和快捷目标函数。正式副本跳过唤醒和准备提示，把 `$第0轮游戏设置检查` 置零。正式轮的校准与计时从交接成功后开始。
- `initialization::ROUTE` 给出当前原生校准的游戏版本、地图和遭遇表参数。`initialization::vision` 将同帧 320×180 灰度按 `PATCHES` 的坐标与 `anchors.bin` 逐块比较。样本取自玩家提供的英文火红录像，按行紧密排列。关闭弹窗要求前景完整且右侧上沿明显深于左侧。选人页同时核对提示文字、对比度与底部操作提示。OPTION 按同帧七行的亮度差找唯一高亮。设置与快捷用本机或包内 1080p 图像，同组唯一达到 95 才采用。上一键写出并归中后，目标页至少两张新帧同态且跨度达到 100 ms，确认关闭需三张。开菜单前地图需连续稳定 1 秒，避开地名前短暂露出的地图。新任务从游戏画幅回 HOME 重开，片头星光可跳过一次，读档后按实际菜单行逐格移动。意外页要持续 100 ms 才停机。HOME 超时按标题与在线图标诊断色阶或偏移，原识别阈值和焦点检查独立生效。
- [`scan`](src/scan.rs) 用内置表按物理行、消耗帧和方法顺序枚举，输入为性格、性别、IV 区间和可选的野生槽、初始等级。首个符合锁性格的 PID 决定个体，方法 199 依次尝试 101、102、104。游走三兽保留低八位。每个候选记录完整位置，续查可返回同帧其他方法。扫描与能力值反推均可独立于脚本目录运行。
- [`sound`](src/sound.rs) 内置 `original` 与 `enhanced` 两段 48 kHz 16 位 PCM 参考音效，按 8 kHz 线性重采样、256/80 点对称汉宁窗 STFT（频点 3～128）与分声道 L2 归一化提取频谱特征。窗口判定以未舍入的 `enhanced` 分数 `>= 0.25` 为准，同时计算并返回 `original` 分数；数据缺失、中断、格式变化、衔接偏差、静音或计划窗口提前截止超 0.15 秒且未听到时均返回带原因的“没听清”。
- `shiny_policy`：归档版 auto-poke-rng `8bf1096` 的 `add_summary_shiny_actions` 与 `configure_shiny_policy`。能力页首次确认出闪时记录证据并套用闪光策略；野生路线另改写 17、18、20 号库，让精灵图、时差检测与能力页三处证据共用 20 号库的同一份判断：非目标闪光在关闭“非目标闪光时停止”时继续抓捕并用大师球位，否则按原开关停机或继续；时差判闪也录像，选球只算一次（0.0.3 原样会先 DOWN 再 UP 回到大师球）。改写后的库为 LF、无 BOM，与归档版逐字节相同；`plan.json` 的 `runtime_overrides.non_target_shiny` 记录策略名、适用路线（`wild` 或 `static_capture`）和改写文件的 SHA-256。需要捕捉准备的定点目标（超梦等）同样经 18 号库投球，`configure_capture` 把 18、20 号库换成与野生相同的抓捕补丁，时差判闪也录像、选球只算一次（归档版只改野生路线，这是本应用补上的）；其余定点与孵蛋只加能力页处理，库保持原样。
- `project`：`user_values`、`advanced_values` 与原版 `plan_to_user_values`、进阶参数同序同文；`configure_template` 只改写入口顶部的用户参数、几项进阶参数和 HOME_BUFFER 稳定低分自适应开关，并按脚本自己的“目标帧 − N”下界拒绝无法执行的方案；`configured_main` 给出与原版生成器逐字节相同的入口；`project_texts` 在其后加上目标出闪证据（开启预校准时）、能力页出闪处理与闪光策略，只在内存里给出入口与改写过的库（网关据此在包检与运行资格里编译补丁后的工程）；`write_project` 用同一结果写出 `main.ecs`、复制 `lib/` 与 `ImgLabel/`，并写入 `plan.json`。`RunOptions` 的缺省值与原版 `EasyCon118Options` 相同，`RunOptions::validate` 是与方案无关的范围检查，生成与保存设置共用。`run_support` 按目标给出能否运行与有效选项，`RunOptions::applicable` 清掉无效项。
- `package`：`inspect_package` 检查入口、库和标签是否齐全（只数真正的文件，目录读取失败如实报告）；`script_corpus` 按原版 `inspect_script_corpus` 计算主脚本与库的指纹，边读边算，单个文件超过 16 MiB 即拒绝；`runtime_package_files` 统一列出入口、跳过 `lib/seed_backup` 的库文件与 `ImgLabel` 直接子级 `.IL` 并限制单文件 16 MiB，供包检、资格与 `snapshot_package` 快照共用，忽略无关备份；`load_bundle` 按伊机控 1.6.4a 的规则组装脚本包，`lib/*.ecs` 按不区分大小写的文件名顺序全部加载，`IMPORT` 已载入的不重复追加，编码检测与主脚本相同（UTF-8 或 GB18030）。检查、指纹、生成时复制与加载都不跟随链接：入口、`lib/`、`ImgLabel/` 中出现符号链接或目录联接点即拒绝（与 `ecs_assets` 的资产防护同一判断），包外文件不能绕过 33 文件与指纹校验被复制或执行。
- `precalibration`：命中后更新的预校准。记录文件为原版 `c99cba4` 的 schema 2：Seed 值按上下文共享，帧值按版本、方法、类别、地点、电视路径、道具模式、奇偶与神秘礼物隔离。普通命中和目标出闪均扣除脚本实际首轮固定推进，只保存净修正。缺少路线的旧帧值仅保留供互读。schema 1 文件可读，其中作用域未知的帧值不再沿用；首次写入时先逐字节备份为 `*.schema1-*.bak` 再升级。`write_project_with` 在开启时把已存值和带作用域的 V=2 命中标记写进入口。野生与定点、非道具模式时，确认配置目标出闪后提前结束也输出原版 `c99cba4` 格式的证据（`EVIDENCE=TARGET_SHINY`、`TARGET_DEX`、`ROUND`、`SHINY_STAGE`、`SHINY_END=1`）：战斗判闪停止处沿用 `c99cba4` 的锚点，能力页改在 `处理能力页出闪` 末尾（`c99cba4` 的能力页锚点在 0.0.3 中不存在）；0.0.3 没有 `读取获取结果识图失败`，这项检查省略。保存时证据的目标与帧开关须与生成时冻结的一致。读写共用 `json::reject_duplicate_keys`：重复字段拒绝且原件不变；更新只改本上下文的记录，其他记录与扩展字段保留（原版 Python 取最后一个重复项、写回时丢弃扩展字段）。孵蛋与日版御三家临时模式 10 尚未接入，开启日版御三家会直接报错。
- `supervisor`：解析 `FRLG_STAGE|…|!` 标记。开启时，阶段超出预算未结束或推进、或脚本报告失败，返回停止原因，与原版“标签故障保护”一致；每条输出先按输出时刻结算当前阶段的期限再处理标记，迟到的标记不能清除已超时的阶段；同一行里登记 `FAIL` 后其余标记不再处理，`BEGIN` 沿用已超出预算的同组起点时当即登记超时，换组时未结束的旧组起点被丢弃；原版的故障截图与采集停帧检测不在本库内。

## 对拍

- [草丛校准回归](src/grass.rs) 用 `cargo test -p frlg_automation --lib grass::tests` 验证实机能力和误差、延迟、菜单奇偶、跨轮校正和停止条件。在 `crates` 下设置 `FRLG_SCRIPT_PACKAGE` 后，`cargo test -p bdsp_core_gateway --lib frlg::native::` 还能复核外部画面。可选 `FRLG_BATTLE_FIXTURES` 指向包含 `transition.png`、`parasect.jpg`、`info.png`、`stats.jpg`、`fade.png`、`tv.png`、`tv-dim.jpg` 的原始 1080p 反例目录，`FRLG_NATIVE_RUN` 指向两只 49 级三合一磁怪同次首轮和复测的调试目录。`FRLG_CONTINUOUS_RUN` 指向[原生连续校准实机出闪](../../docs/HARDWARE_VALIDATION.md#原生连续校准实机出闪)的首轮目录，包含 `rounds/2` 至 `rounds/4`。[`recorded_continuous_run_reaches_the_shiny_golbat`](../bdsp_core_gateway/src/frlg/native/reader.rs) 复算前三轮等待并核对第四轮闪光战斗帧。缺少相应素材时跳过该组图像回放。
- [实机能力反算与逐步对照](src/scan/tests.rs) 直接运行 `cargo test -p frlg_automation --lib scan::tests`。配置真实包后用 `cargo test -p bdsp_core_gateway --lib frlg::compute::tests` 复核两套入口的最终投票和肩键时序。
- [初始化模拟](tests/initialization.rs) 覆盖退包黑屏、转场、丢键、发键前换页、停止、跳行和设置组合。将 `FRLG_INIT_FIXTURES` 指向含 `pkg/main.ecs`、配套库和标签、`gray320.raw`、`frames/s0` 至 `s3`、`fail/all_*.jpg` 和 `fail/tail_*.jpg` 的录像目录，在 `crates` 下运行 `cargo test -p bdsp_core_gateway --lib frlg::init::recorded_package_and_frames -- --exact` 复核查表、逐帧命中与灰度偏移。
- 合成脚本包（`testkit` 特性，`write_synthetic_package`）：本仓库自写的两个入口、31 个库与两个标签，只含生成器与本应用补丁需要的参数行和锚点，不含原版脚本文本。未设置 `FRLG_SCRIPT_PACKAGE` 时，本库与网关用它跑参数写入、全部补丁、补丁后编译、标签检查、包检的逐项破坏、准备期停止或换源与下界拒绝；对拍原版行为的用例（下面几项与网关的标签对拍、判闪回放、`目标SeedMS` 输出）仍需真实脚本包。
- `tests/project_reference.rs`：65 组方案的用户参数与原版 `5a5383f` 逐项相同。
- `tests/package_reference.rs`：设置 `FRLG_SCRIPT_PACKAGE` 后，三组方案生成的 `main.ecs` 与原版生成器的 SHA-256 相同；两个入口分别开关 HOME_BUFFER 稳定低分自适应，四份结果与原版相同；脚本指纹与原版 `inspect_script_corpus` 相同。另有五组开启预校准（野生、Switch 2 时间轴、启动方案 1 的正式版定点、没有记录、帧奇偶方案 0）与原版 `5a5383f` 读同一份记录后的输出相同，对拍时还原 FR-73 的净帧表达式，命中标记使用 `c99cba4` 的 V=2 标记头。原版 `5a5383f` 物化后的脚本包（0.0.3）已含原版补丁，所以只改写参数即可与原版生成结果逐字节一致。
- `tests/package_reference.rs` 另有五组完整工程（野生正式版、野生时间轴、定点时间轴、定点超梦、狩猎区道具模式）的入口与 17、18、20 号库，与归档版 `8bf1096` 在原版输出上套用两段补丁的结果逐文件相同；定点超梦的 18、20 号库与野生补丁相同，入口与 17 号库与归档版相同。按键级回放见网关的 `tests/frlg_shiny_replay.rs`：真实 `甜甜香气`、`扔球抓捕` 与能力页分支，按目标与否、两个开关和录像组合断言最终按键与返回值，并留下 0.0.3 原样的反例；定点超梦单独回放时差判闪的录像与选球。
- `tests/flow_reference.rs` 与 `tests/fixtures/flow/`：由网关 [`record_flow_reference_fixtures`](../bdsp_core_gateway/tests/frlg_shiny_replay.rs#L2813) 在虚拟时钟上真实执行 0.0.3 脚本录制的 160 份按键/摇杆毫秒对照数据及 `manifest.json` 哈希清单，覆盖全部定点（含迷你龙火红/叶绿、飞天螳螂火红、凯罗斯叶绿）、草丛、冲浪、三种钓竿、狩猎地带四区草丛与钓鱼（含四类最优抓捕序列与逃跑）、读档、开关菜单调整奇偶（普通目标与御三家）、喂糖五种分支、游走补喷雾与逃跑续寻、波克比骑车。目标等待固定 3000 ms、电视等待固定 1000 ms（背包电视第 0 轮亦为 1000 ms，Y 键电视第 0 轮为 0 ms）。`tests/flow_reference.rs` 不依赖 `FRLG_SCRIPT_PACKAGE`，随常规测试逐文件核对 `manifest.json` SHA-256（拦住单事件 +1 ms 等合法顺序篡改）、格式、来源哈希、时刻单调、按键按下/松开成对、摇杆回中与路线完整性；需重录时在 `crates` 下设置 `FRLG_SCRIPT_PACKAGE` 指向 0.0.3 的 `files` 目录并运行 `cargo test --release -p bdsp_core_gateway --test frlg_shiny_replay record_flow_reference_fixtures -- --ignored --exact --nocapture`（未设置环境变量时直接报错）。
- 脚本入口的精灵图同分：嘎啦嘎啦普通与闪光模板对彼此的帧都得 100 分（原版 Python 约 99.02 / 100.00，取整后同分）。两套参考都用严格大于判闪，这里保持不变，不改为大于等于；同分判为普通，精灵图漏判的闪光由时差检测与能力页“出闪”标签复核。网关的 `installed_shiny_check_records_and_stops_on_a_non_target_shiny` 保留这一样本。
- `tests/precalibration_interop.rs`：读原版 `c99cba4` 写出的 schema 2 文件，各上下文与作用域读出的值与原版相同；写回后原版也能读出同样的值（本地用原版模块核对过）。

## 来源与许可

参数规则移植自 [frlg-auto-rng](https://github.com/axechaso/frlg-auto-rng) 的 `automation/easycon118.py` 与监督补丁 `tools/patches/easycon164a-label-supervision*.patch`，复用依据见[接入计划](../../docs/records/FRLG_INTEGRATION_PLAN.md)。目标出闪证据的格式与条件来自同一仓库 `c99cba4` 的 `_apply_regular_precalibration_runtime_text`。野生闪光策略与能力页出闪处理移植自本应用归档版 [auto-poke-rng-archive](https://github.com/XiaoyuBook/auto-poke-rng-archive) `8bf1096` 的 `runtime/python/frlg_shiny_policy.py` 与 `frlg_execution.py`（应用自写，清单标为 `application_authored`）。本库只含参数规则和这几处按已审计锚点插入的判断，不含原版脚本文本。
