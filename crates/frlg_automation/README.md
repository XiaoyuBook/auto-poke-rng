# 火红叶绿纯代码自动流程

本库将[自动方案](../frlg_rng/README.md)用于火红／叶绿纯代码原生流程，使用编译内置的去重 PNG 识图库，不依赖 `ecs_assets`、`FRLG_SCRIPT_PACKAGE` 或外部 2.0 脚本包。网关的使用方式见[网关说明](../bdsp_core_gateway/README.md#火红叶绿)，禁脚本架构决策见[决策记录](../../docs/decisions/2026-12-26-frlg-no-runtime-scripts.md)。

```powershell
Set-Location crates
cargo test -p frlg_automation
```

## 模块

- [`builtin_images`](src/builtin_images.rs) 编译内置 780 条去重 PNG 识图资源与 138 物种逐字符名称映射；由 [`builtin_images_manifest.rs`](tests/builtin_images_manifest.rs) 校验全部图片与清单的 SHA-256 摘要一致（含 FR-49 / FR-72 回归）。
- [`candy`](src/candy.rs) 实现喂神奇糖果后缩小反查候选的纯计算会话（Issue #10 附录 C.4）：按每颗糖读数各自的种族值复用 `frlg_rng::stats::iv_range_from_stats`（努力值 0）逐级取个体值交集并筛选 `scan::Candidate`，严格要求每步等级正好加 1，候选列表不完整时永不判为唯一。[`CandyBranches`](src/candy/branches.rs) 在看到进化画面后同时保留进化完成与被取消两种物种，由读数淘汰不成立的一种，剩余候选取并集。
- [`flow`](src/flow.rs) 执行整条自动流程，见[流程与路线表](#流程与路线表)。
- [`grass`](src/grass.rs) 根据英文火红 Switch 2 华蓝洞窟 1F 草丛实测计算校准计划，定点目标共用，固定补偿取自路线表。定点没有遭遇表，只按方法 1 反查，搜索方法须为 `Static 1`。目标取对应模式的首个物理行，封面时刻加 33 ms 并扣除实测指令开销。第 0 轮测 F1（60 Hz）与 F2（120 Hz），扣除普通姿态 303 帧。超过 14400 帧时扣除电视转场 5558 和初始 675 帧，余量按每圈 314 帧分配。菜单修正消耗 131 帧。
- 草丛校准从实测性格、等级、性别和六项能力反推 IV 区间，按遭遇组合表复核物种与等级，依次查三种野生方法。以目标为中心，先查 ±20 行和 ±100 帧（电视 ±1000），再查 ±25 行，之后按 25/5000、30/10000、30/30000 扩窗，首个有解窗口保留全部候选。只对唯一普通个体估算下一轮参数。
- [`Calibration`](src/grass/calibration.rs) 从已执行的修正和本轮偏差还原绝对落点。首轮 Seed 最多修正 4 行，次轮取偏差的一半，此后按最近 12 个落点的众数修正，首轮之后每轮最多 2 行。整圈和余帧分开估计，近 6 个落点用于估算抖动。相同等待下相邻圈近 10 轮需 5 票，目标 Seed 的相邻帧近 5 次需 3 票。每次运行重新测量。
- [`initialization`](src/initialization.rs) 在英文火红 Switch 2 普通野生草丛路线用同一手柄完成首轮检查。`initialization::vision` 将同帧 320×180 灰度按 `PATCHES` 的坐标与 `anchors.bin` 逐块比较。样本取自玩家提供的英文火红录像，按行紧密排列。关闭弹窗要求前景完整且右侧上沿明显深于左侧。选人页同时核对提示文字、对比度与底部操作提示。OPTION 按同帧七行的亮度差找唯一高亮。设置与快捷用内置 1080p 图像，同组唯一达到 95 才采用。上一键写出并归中后，目标页至少两张新帧同态且跨度达到 100 ms，确认关闭需三张。读档后画面站定满 1 秒、左上角地名牌区域 2.5 秒不变才按 X，避开地名牌弹出前短暂露出的地图；检查结束按 B 回到地图时，顺带学下这个存档的[地图参照](#地图参照)，不多按键。新任务从游戏画幅回 HOME 重开，片头星光可跳过一次，读档后按实际菜单行逐格移动。意外页要持续 100 ms 才停机。HOME 超时按标题与在线图标诊断色阶或偏移，原识别阈值和焦点检查独立生效。
- [`project`](src/project.rs) 提供原生流程所需的 `PlanSummary`、`RunOptions`（`debugLogOutput`、`mysteryGiftEnabled`、`recordShinyVideo`）与 `run_support` 路线支持判定，`RunOptions::validate` 与设置保存和运行准入共用。
- [`scan`](src/scan.rs) 用内置表按物理行、消耗帧和方法顺序枚举，输入为性格、性别、IV 区间和可选的野生槽、初始等级。首个符合锁性格的 PID 决定个体，方法 199 依次尝试 101、102、104。游走三兽保留低八位。每个候选记录完整位置，续查可返回同帧其他方法。
- [`sound`](src/sound.rs) 内置 `original` 与 `enhanced` 两段 48 kHz 16 位 PCM 参考音效，按 8 kHz 线性重采样、256/80 点对称汉宁窗 STFT（频点 3～128）与分声道 L2 归一化提取频谱特征。窗口判定以未舍入的 `enhanced` 分数 `>= 0.25` 为准，同时计算并返回 `original` 分数；数据缺失、中断、格式变化、衔接偏差、静音或计划窗口提前截止超 0.15 秒且未听到时均返回带原因的“没听清”。
- [`json`](src/json.rs) 在解析前检查 JSON 顶层及嵌套对象的重复字段。
- [`map_reference`](src/map_reference.rs) 提供任意地点的 `15×10` 亮度网格地图参照学习与比对（按 [`GameViewport::for_capture`](src/map_reference.rs) 裁去 16:9 左右黑边，排除左上角 `8×2` 地名牌区域，单格亮度差 ≤ 8、最多 6 格不符、相邻帧间隔 ≤ 300 ms 连续稳定满 1 秒、经调用方确认开关菜单画面不变且可与黑屏及纯色画面区分后采用关闭菜单后的站定帧，否则明确退回兜底）；配套 [`examples/export_map_luma.rs`](examples/export_map_luma.rs) 可用本机 `ffmpeg` 默认按同口径裁剪并将录像帧导出为每帧 150 个亮度值的 JSON。

## 流程与路线表

- [`Flow`](src/flow.rs) 从静止地图开始：第 0 轮测固定耗时，此后每轮进档、走到触发点、判闪抓捕、读能力、反查，再按重开策略决定是否继续。[共用步骤](src/flow/steps.rs)包括按键与观察、进档与封面、看电视、菜单、抓捕和能力页。
- [`Port`](src/flow/port.rs) 是流程使用设备的唯一途径：按键、归中、看画面、听声音、取时间，以及保存产物和写日志。取时精度细于毫秒，写手柄与识图的真实耗时都计入。`listen` 只有接口，现有流程不调用，网关实现固定返回“没听清”。
- [`ROUTES`](src/flow/routes.rs) 每行一个目标：版本与地点、走到触发键之前的函数、触发键、类型、电视用法、固定补偿、队伍位置和准备项。每批目标一个子模块，各自的表依次相接。现有[普通草丛](src/flow/routes/grass.rs) 75 个地点，均为英文火红 Switch 2，只有地点与站位不同，不含狩猎地带和未知图腾；另有 10 个[战斗类定点](#战斗类定点)。能否运行只看每行的 `blocked`：写了原因就不能运行，资格检查、启动和界面都取这一项。目前可运行的是华蓝洞窟 1F 和 7 个定点。`Route::find` 供资格检查和启动共用，在第一次按键之前返回中文原因：站位未确认的为“待实机确认站位”，存档画面未实录的为“待实机确认存档画面”，表里没有的说明适用范围。准备项说明目前只在代码里，界面尚未展示。
- 打开菜单后先认光标所在行，再逐行移到目标，每行确认到位才按下一键，途中只按方向键。触发键之前，识图与固定等待同时进行，正常识图不增加用时。光标不在通常的行时会多按几次方向键，这段用时按实测计入固定耗时。
- 反查出多只时由 [`narrow`](src/flow.rs) 逐颗喂糖，再用最后一次读数作为重开前的复核依据。[`feed_candy`](src/flow/steps.rs) 从能力页退到主菜单，进背包认到带光标的神奇糖果才按 A，之后处理学招式（四招已满时放弃新招式）和进化，回到 POKéMON 行。首个窗口的候选全部被排除时，用收紧后的个体值范围重新逐层扩窗，仍无解按反查无解计数。个体值完全相同、没有糖或到 100 级时停止喂糖，仍有多只按多解停机。候选可能是闪光时不喂糖。没有喂糖时结果里没有 `candies`。
- 需要走路的路线，走法函数在站到触发点后调用 `Flow::learn_spot`，第 0 轮重新学一张参照，学习用时不计入固定耗时，正式轮不执行。现有路线原地触发，不用它。
- 触发之后的抓捕步骤由 [`Encounter`](src/flow/routes/stationary.rs) 描述：关掉哪些对话、多久后出场、按哪个键出场、抓获后怎样确认。草丛与定点共用同一段抓捕代码。
- 流程直接使用的识图标签列在 `flow::LABELS`，网关据此在启动前载入并检查。

## 战斗类定点

数据在 [`stationary`](src/flow/routes/stationary.rs)，按键和等待取自 0.0.3 对照数据，尚无实机记录。

- 引梦貘人和卡比兽在触发键之前有对话，用时计入第 0 轮的固定耗时。三神鸟和超梦在触发之后还要关掉一句话。凤王按 UP 触发，其余按 A。
- 认清名称并排除闪光之后才让自己的宝可梦出场，认名字的期限是固定等待再加 10 秒。
- 目标被抓走后地图与参照不再相符，所以抓获后固定连按 22 次 B，由随后打开的菜单确认，不比对地图参照。
- 引梦貘人抓获后会被剧情带到引梦游戏厅。固定按完对话后每次按 B 等 1500 ms，认到「引梦游戏厅」才打开菜单，最多 20 次，仍认不到就停机。
- 凤王缺普通、闪光精灵图和名称里的连字符，洛奇亚、代欧奇希斯需要特定存档，读档画面没有实录。三者都在 `blocked` 写明原因，由 `Route::find` 拒绝，补齐后改为 `None` 即可运行。

## 地图参照

认地图不用图片，换地点不需要加素材。首轮设置检查在读档后学一张参照，之后退出电视、抓完返回时都用它比对，规则见 [`map_reference`](src/map_reference.rs)。

- 画面站定满 1 秒、按 X 看到菜单、按 B 后画面仍相符，才采用关闭菜单后的那一帧。读档黑屏等近似纯色的画面不算站定。
- 学不到时写一条带原因的日志，改用固定等待：退出电视等 1500 ms，抓获后按 22 次 B（间隔与 0.0.3 脚本相同），都以随后按 X 看到菜单作为确认，看不到就超时停机。触发键之前的用时与有参照时相同。
- 网关把一帧缩到 320×180 再切格，学习与比对用同一算法。

## 对拍

- [流程测试](tests/flow.rs)在虚拟时钟上运行整条流程。[虚拟游戏](tests/support/game.rs)按时间表给画面和声音、对按键作出反应，可在任意毫秒停止，写手柄和识图的耗时可调。网关的 `flow_matches_the_recorded_baseline` 用同一虚拟游戏驱动真实的总线、手柄和文件写入。两边都与[搬迁前录下的基线](tests/fixtures/native_baseline/README.md)逐条、逐毫秒比较。
- 10 个定点在设备零耗时下与 0.0.3 脚本数据对照，看不看电视各一次：读档到出场、投球、抓获后到选中宝可梦，三段内部逐毫秒相同，段间等画面，只要求次序相同。见 [`every_target_matches_the_script_reference`](tests/flow/stationary.rs)。
- 草丛流程在设备零耗时下与 0.0.3 脚本数据逐键对照触发前、触发后第一次确认和投球三段。[草丛地点测试](tests/flow/grass.rs)对 75 个地点逐一做这项对照，用正推生成的个体核对反查与喂糖，并列出每个地点需要的识图标签。喂糖从退出能力页到重新打开概览页，与 `rare_candy_*` 的普通、学会招式、放弃招式和进化四份逐键逐毫秒相同（第 5 格一份供波克比使用，尚无路线）。其余部分以本流程为准：脚本投球后固定连按 22 次 B，本流程看到地图就停，没有参照时与脚本相同。电视首屏晚于固定的 1000 ms 时，本流程顺延后续按键。
- [草丛校准回归](src/grass.rs) 用 `cargo test -p frlg_automation --lib grass::tests` 验证实机能力和误差、延迟、菜单奇偶、跨轮校正和停止条件。可选外部录像回放环境变量 `FRLG_BATTLE_FIXTURES`、`FRLG_NATIVE_RUN`、`FRLG_CONTINUOUS_RUN` 均直接使用内置识图库，不依赖脚本包；[`recorded_continuous_run_reaches_the_shiny_golbat`](../bdsp_core_gateway/src/frlg/native/reader.rs) 复算前三轮等待并核对第四轮闪光战斗帧。
- [实机能力反算与逐步对照](src/scan/tests.rs) 直接运行 `cargo test -p frlg_automation --lib scan::tests`。
- [初始化模拟](tests/initialization.rs) 覆盖退包黑屏、转场、丢键、发键前换页、停止、跳行和设置组合。将 `FRLG_INIT_FIXTURES` 指向含 `gray320.raw`、`frames/s0` 至 `s3`、`fail/all_*.jpg` 和 `fail/tail_*.jpg` 的录像目录，运行 `cargo test -p bdsp_core_gateway --lib frlg::init::recorded_package_and_frames -- --exact` 复核逐帧命中与灰度偏移。
- [`tests/flow_reference.rs`](tests/flow_reference.rs) 与 `tests/fixtures/flow/`：保留 160 份按键／摇杆毫秒对照数据及 `manifest.json` 哈希清单，覆盖全部定点（含迷你龙火红／叶绿、飞天螳螂火红、凯罗斯叶绿）、草丛、冲浪、三种钓竿、狩猎地带四区草丛与钓鱼（含四类最优抓捕序列与逃跑）、读档、开关菜单调整奇偶（普通目标与御三家）、喂糖五种分支、游走补喷雾与逃跑续寻、波克比骑车。目标等待固定 3000 ms、电视等待固定 1000 ms（背包电视第 0 轮亦为 1000 ms，Y 键电视第 0 轮为 0 ms）。`tests/flow_reference.rs` 不依赖 `FRLG_SCRIPT_PACKAGE`，随常规测试逐文件核对 `manifest.json` SHA-256、格式、来源哈希、时刻单调、按键按下／松开成对、摇杆回中与路线完整性。原始录制工具 `crates/bdsp_core_gateway/tests/frlg_shiny_replay.rs` 已随 P5 移除，如需重录可从提交 `72d75e26` 取回。
- [`tests/sound_reference.rs`](tests/sound_reference.rs)：离线校验内置参考音效与声音判闪边界。

## 来源与许可

参数与路线规则对齐 [frlg-auto-rng](https://github.com/axechaso/frlg-auto-rng)，接入历史见[接入计划](../../docs/records/FRLG_INTEGRATION_PLAN.md)。本库全部由 Rust 原生实现，不含原版 `.ecs` 脚本文本。
