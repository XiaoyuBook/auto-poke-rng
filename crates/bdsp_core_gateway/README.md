# BDSP 业务网关

`CoreGateway` 组装视频、伊机控、配置、测种与 OCR、脚本、自动流程、账本、表格及通知，并接入火红叶绿的方案与 2.0 脚本运行。宿主管理窗口、权限、全局键盘和更新。

## 宿主接入

- 使用 `GatewayOptions::new(config_dir, scripts_dir)` 指定目录，可提供 `legacy_root`、`host`、`clock` 和 `ocr`。无头端口提供内存剪贴板、内存加密及保存对话框取消语义。
- 宿主校验窗口权限后从工作线程调用 `request(command, payload)`，并透传 `GatewayError`。`app.activity` 返回核心阻塞项，宿主合并关窗与更新状态。
- 请求顶层为对象，直连旧调用可用 `null` 表示无参数。`records.clear` 仅支持空对象、指定运行或指定运行中的一轮。Delay 更新、坐标、标签和定点条件按字段名解码，位置数组无效。错误草稿与损坏的磁盘原件分别提示。
- 先调用 `subscribe_events()`，再读取 `snapshot_bundle()`。按顺序回放 `events`，再用 `sessionEpoch`、`sliceSeq` 或 `cursor` 去重。收到 `gap: true` 的 `log.reset` 时替换日志窗口和游标。`core_snapshot()` 保留既有 Specta 契约。
- 观察线程复用中立手柄、无阻塞活动和设备空闲时的事件正文。每个设备请求统一作废设备缓存，视频连接、手柄连接或占用时实时构造设备状态。所有事件仍经事件中心在锁内判重并推进水位。
- `frame_hub()`、`pinned_frames()` 和 `video_capture()` 共享视频连接代数。`preview_frame(key)` 依次查询最新帧、定格池、各窗编辑清单和兼容公告，未命中返回 `FRAME_EXPIRED`。业务取得原图引用后可独立完成处理。`template_drafts().png(id)` 返回草稿 PNG。已保存的 Seed 与搜图标签模板通过业务响应返回的原尺寸 PNG data URL 读取。
- `GatewayOptions.live_preview` 默认关闭，直连事件消费者可读最近四张公告原图。Tauri 开启此选项，帧键与公告时刻负责去重和 125 ms 节流，通知只带元数据。实时监看和独窗交付 JPEG 时无需登记原图。
- 宿主调用 `begin_frame_edit` 和 `end_frame_edit` 管理各窗会话。`confirm_frame_edit` 在等待编码前按请求号确认保留清单，`retain_live_frame` 在交付前复核会话及请求号。每窗稳态最多三张，按钮在途期间可另持旧帧。超过六张时保护本次送出帧并淘汰其余最小帧号。换代、硬故障扫描、窗口销毁或排空清理相应引用。眼睛单槽由 `devices.captureSnapshot`、`devices.releaseSnapshot` 管理，详见[视频和坐标](../../frontend/BACKEND_CONTRACT.md#4-视频和坐标框选精度依赖此约定)。
- `controller_port()` 提供共享手柄。宿主和页面使用 `next_manual_edge()` 分配同一手动输入序号。`GatewayHostPorts::takeover()` 将宿主键盘切至待机，网关结束录制。
- `emergency_stop()` 请求停止当前自动化和此刻登记的火红叶绿运行，`gamepad_opened(generation)` 与 `gamepad_closed(generation)` 绑定浮窗的录制生命周期。`shutdown_drain()` 在 5 秒真实单调时间内关闭准入、取消任务、核对归中回执、刷新日志并停止采集。失败返回 `DRAIN_FAILED`。用户再次关窗时，宿主可在资源已经释放后调用 `confirm_shutdown_exit()`，期间仅重试可恢复的日志写盘。

## 兼容行为

- `records.clear` 接收可选 `runId`。同时指定 `runId` 和 `round` 时只删除该已结束轮，事件通过 `round` 指示精确删除。按运行清理时，`throughRound` 为同一次提交删除的最大轮次。
- Delay 样本库仅读写当前数据目录下的 `automation/delay-samples-v1.json`。文件内已有的样本和旧版基线继续用于估算，新样本接续轮号。
- 手动测种、配置试测和校正把开始与结束记录写入 `capture` 日志。结束记录的 `context` 包含阶段、计数和识别参数。主角 40 眨求解失败时，`context.observation` 与 `context.npc` 可直接回放。`logs.export` 在 TSV 末列附带 JSON 格式的 `context`，自动保存沿用用户设置。
- 编辑器和自动化脚本都通过 `log` 流发布 `PRINT` 与 `ALERT`。`entry.context` 提供 `command` 和 `location`，自动化输出还带 `runId` 及 `round`。
- `devices.disconnectEasyCon` 或换口连接先封存旧输入并确认旧端点归中写入。归中失败时返回串口错误。手动 20、40 和 64 眨采集在手柄可用时每满 10 眨且采集未结束发一次 100 ms 的 L。

- `labels.*` 通过脚本仓库编辑可见 `.IL`，用户标签覆盖随包资源。截取和测试按帧号与来源会话取原始像素，帧失效返回 `FRAME_EXPIRED`。标签草稿与 Seed 草稿独立。脚本分数转换与 `labels.test` 共用实现，脚本运行中使用已打包的标签。

## 自动流程接口

- `run.preparing` 按当前 `runId` 只发布一次，重复准备保留已发布的轮次、进度和时间轴。`run.stopping` 只接收当前任务在释放前的首次请求，重连时保留其 `by` 来源。旧任务的停止、重复停止以及释放或结束后到达的停止均不更新快照、推进运行水位或广播。
- 定点配置的 `profile` 保存玩家游戏版本、表 ID 和里 ID。旧配置默认双版本通用 `BDSP`、TID `12345`、SID `54321`。预检依版本校验独占物种，候选和反查使用启动时冻结的档案。玩家 ID 影响显示 PID。
- 普通定点冻结 `seed`、`advance`、`shiny`、`transition`、`reverse`、`escape` 六个脚本槽。历史 `sync_switch`、`sync_shiny` 路径仍可随配置读取。`autoRecordOnShiny` 默认为 `true`，定点和御三家均使用内建长按 `Capture 5000`。旧 `scripts.record` 安全忽略。
- `capture.state.lastSuccessfulSeed` 和 `capture.lastSuccessfulSeed` 事件都携带 `seed0`、`seed1`、`source`。自动入口的 `source` 为 `hunt`、`starter` 或 `tid`。同 Seed 连续测种成功也逐次广播，快照保留最近一次。
- 自动 TID 的 `naming.result.status` 为 `done`、`skippedLate` 或 `failed`。旧 `ocrEnabled` 和 `displayTid` 区域安全忽略。取名结束后由玩家核对。
- 采集硬故障以 `run.stopped.report.detail` 传递精确原因，配置的 Toast 与 QQ 通知复用该原因。准备阶段停止时 `report.round` 为 0。
- `ocr.calibrateShiny` 返回 `suggestedThresholdSec`，等于实测间隔乘以 `1.2`，单位为秒。QQ 绑定状态含 `status`、`generation`、`remainingSeconds`，监听期间提供 `code`、`expiresAt`。
- OCR 检查入口把调用方取消 token 透传到图像识别，识别期间停止请求不会写入过期结果。

## 火红叶绿

- [首轮初始化](../frlg_automation/src/initialization.rs)在新任务开始时统一从 HOME 重开。游戏画幅稳定 100 ms 后只授权 HOME，起步时已在目标桌面则按游玩状态关闭或直接启动。待机桌面同时确认标题、在线图标与底部操作提示后只按一次 LCLICK，等亮屏再判。已识别的关闭弹窗或选人页先取消。HOME 发出后忽略残留游戏帧，确认目标游玩标志再按 X，确认关闭焦点再按 A。无信号、识别超时或设备换代均停止。
- 「原生校准」在英文火红 Switch 2 华蓝洞窟 1F 普通草丛的已验证站位运行。[`native`](src/frlg/native.rs) 直接在工作线程中完成设置检查、测量、正式试捕、读数和[累计校正](../frlg_automation/src/grass/calibration.rs)。与脚本入口共用交互槽、停止凭据、控制器租约、采集代和故障归中。发键前检查路线、目标、启动表、肩键预算和全部必需图像。第 0 轮实测后再核对设备预算，超限在下一次 HOME 前停止。
- 原生校准的资格检查、启动与运行直接使用随程序内置的图库（`Images::embedded()`，无需导入外部图片）。[导入器](src/frlg/images.rs)暂保留 `frlg.importImages` 兼容入口（P5 移除），从 `ImgLabel` 或其上级取得直接子级 `.IL`，按文件名保留图像键、保留区域、方法和原始图像字节并按内容去重，逐项限 16 MiB、整库限 128 MiB；模板解码、有效区域、透明遮罩与必需名称均通过后原子替换 `frlg/images.frlg`（版本头、32 字节 SHA-256、单行索引和图像数据），与脚本、OCR 引擎、设备连接互相独立。
- [读数](src/frlg/native/reader.rs) 要求战斗文字、唯一精灵图与全部名称字母来自同一帧。时差与能力页也会判闪。捕获后确认信息页签、性格、性别和槽表等级，确认能力页签后整页读取六项，按种族值和无努力值范围复核。稳定读数要求两张不同采集帧至少间隔 100 ms，排除步骤开始前采集的迟到帧。遇闪停在现场，可按录像选项长按 CAPTURE。
- 原生默认单轮。「复测一次」在首轮等待参数改变时重开一次。「连续」在本次测量基准上保留历史，可用相同时序继续采样。普通唯一解按表里 ID 复核并检查下轮预算，无解按 [SPEC-FRLG](../../docs/BEHAVIOR_SPEC.md) 处理。Seed 和消耗帧对齐、疑似闪光、多解或异常都保留现场。控件缺省与请求字段见[接口契约](../../frontend/BACKEND_CONTRACT.md#5e-火红叶绿一键乱数frlg)。
- `frlg/native-runs/<编号>/` 保留最近 3 次运行，含 `plan.json`、首轮 `result.json` 与可选的 `verification.json`。连续校准从第 2 轮起在 `rounds/<轮次>/` 单独保存 `result.json` 和截图，含当前轮保留最近 3 轮。`round` 从 1 起算，`appliedRows` 和 `appliedFrames` 是本轮已执行的累计修正（行、帧，扣除电视初始补偿），候选偏差相对原目标。`estimateError` 记录停机原因，`searchWindows` 为实际搜索行、帧闭区间，`hitWindow` 为首个命中层级（从 1 起，无解为空），`consecutiveMisses` 为连续无解数。`measurementShoulder` 和 `shoulder` 分别记录测量和正式轮肩键、是否观察成功及相对开场 A 松开的边沿毫秒数。 `encounterNameMs` 记录甜甜香气确认松开到名称与精灵同时稳定的首帧间隔，`previousOrdinaryMs` 为本次任务上一轮普通遭遇的间隔。两者只用于对比。单次复测图带 `verify-` 前缀，故障保留 `initialization.png` 或当前轮的 `failure.png`。
- [原生失败诊断](src/frlg/diagnostics.rs) 在归中后独立写入 `frlg/failures/`，总量 64 MiB。归档含路线参数、可用的故障 PNG、最近 3 轮结果和 2048 个事件，识图时每秒至多抽一张 160×90 灰度图，最多 120 张。PNG 和灰度原始字节均用 Base64。帧采集、状态、识图分数、按键提交与同步写完回执共用单调毫秒时钟，写入失败的 `writtenMs` 为空。主动停止跳过归档。导出取最新一份复制到日志目录。
- 脚本入口的[首轮原生初始化](../frlg_automation/README.md#模块) 与 `frlg.eligibility` 共用脚本指纹和入口检查。启动前在隔离解释器中执行合法性检测，15 秒内须返回快捷目标，期间遇设备操作即拒绝。先登记停止凭据再订阅首帧。工作线程沿用同次租约，分块匹配时检查取消与期限。初始化和正式 ECS 首键在提交前比较最新帧的关键区域，变化时限时重判。识别失败独立于 `supervision`，日志记录完成步骤和耗时，完整调试或失败时附采集帧与分数，首个故障的原帧写入运行目录 `initialization.png`。
- 入口和库指纹匹配 0.0.3 时，[运行副本](src/frlg/compute.rs)调用原生反查，在每次扩窗和升级后从头扫描，把命中行号、帧、方法和 IV 显式交给原投票函数。普通草丛原生路径中同 IV 多解保留全部候选，跳过升级。仅已核对的入口开放 `frlg.反查下一帧`、`frlg.等待开场`，其他包仅开放 OCR。
- [画面校时](src/frlg/startup.rs) 与原生初始化共用适用范围和视频代。第 0 轮可在稳定标题缩短等待，同步扣除测量基准。正式轮按目标 Seed 定时。模式 4–9 在版权文字稳定 100 ms 后的暗转按肩键。确认文字时给淡出一次 2700 ms 观察期，未见信号用原计划。Switch 2 的 R 计划为 3700 ms，其他为 4700 ms，保持段补偿到原松开时刻。电视首屏与原等待并行，实际等待在测量轮从 F2 固定段扣除，退场确认静止地图。
- `frlg.options` 返回版本、性格、闪光筛选（`shinyFilters`：不限、星形、方形、星形或方形）、各物种特性与中文名、需要捕捉准备的定点目标、定点目标、野生地点与中文名称。
- `frlg.settings` 和 `frlg.saveSettings` 读写配置目录下的 `frlg/settings.json`，上限 64 KB。`packageDir`、`request`、`options`、`entry`、`supervision`、`saves` 按字段解析；`saves`（火红叶绿存档列表）提交时整体替换，校验条目数 1–20、编号与名称、`SUPPORTED_GAMES` 中的游戏键和当前存档，条目须按字段名写成对象，原件条目中的其他字段读取时忽略并原样保留；保存只改请求里出现的字段，`request`、`options` 再按子字段并入原值后整体校验，未提交的子字段保持原值。`entry` 只收文字，嵌套对象（如 `reverseExpansion`）只按字段名写；范围检查与规划、生成共用（`PlanRequest::validate_basic`、`RunOptions::validate`，例如 SID 0–65535、个体值各 6 项，版本、方法与各项筛选只收原版文字，已填写的指定 Seed 与帧数也检查，队伍空位不论是否开启道具乱数都须在 1–5，反查扩窗容差/半宽与 `togepiSeedReverseFrameHalfWidth` 统一按 ECS 32 位整数 0–2147483647 校验并在错误中附带字段路径），日版御三家开关不能开启。界面提交的未知字段（含 `reverseExpansion` 等嵌套对象里的）一律拒绝；原件中的其他字段，包括新版本写在 `request`、`options` 及其嵌套对象里的字段，读取时不参与校验并原样保留。还没有搜索条件时局部保存以界面缺省的最小帧 3000 为底。`frlg.plan`、`frlg.eligibility`、`frlg.run` 同样拒绝未知键、`{"timeline": null}` 式枚举和按位置写的对象（`INVALID_PAYLOAD`）；规划另外检查特性名属于该物种，直接指定的野生方案须是该地点该方式真实出现的物种。写进脚本的整数须在 ±2147483647 以内、文字不能含换行等控制字符，`frlg.saveSettings`、`frlg.eligibility` 与 `frlg.run` 结论一致。原件损坏、有重复字段或已知字段无效时，读取和保存都返回 `CONFIG_INVALID`；请求无效返回 `INVALID_PAYLOAD`；两种情况原件都不变。写入串行进行，写独立临时文件后原子替换。
- `frlg.plan` 接收 `request`（字段同原版 `AutoSearchRequest`，驼峰命名），返回原版 `to_dict()` 结构，另附 `seedMode`、方案编号 `planId` 和 `runSupport`（路线能否运行及原因、麻痹与点到为止是否有效、道具乱数是否有效）。新的搜索开始时取消旧的，`frlg.cancelPlan` 取消正在进行的搜索。自动搜索在取前 N 条路线前先检查最小帧数与 Seed 模式能否映射。其他错误码为 `INVALID_REQUEST`、`NO_MATCHING_TARGET`、`NO_REACHABLE_PLAN`、`WORK_LIMIT` 或 `CANCELLED`。
- 脚本入口的 `frlg.package` 与 `frlg.run` 共用一套脚本包检查与运行文件清单（`runtime_package_files`：两个入口、`lib/` 下跳过 `seed_backup` 的全部文件、`ImgLabel/` 下仅直接子级 `.IL`，单文件统一 16 MiB 上限并忽略无关备份）：入口与库齐全、主脚本与库共 33 个文件、入口参数各出现一次、入口引用的标签都存在、模板可读且不大于范围、方法 14 的模板带透明通道；两个入口分别以野生与定点可抓捕的样例方案、开启预校准，走一遍本应用的全部补丁（预校准、目标出闪证据、能力页出闪处理、闪光策略），锚点缺失即不可用，补丁后的野生工程须能编译（标签检查也基于它）。标签按运行时的同一判定（`check_label_executable`）检查：方法在伊机控 1.6.4a 编号与兼容模式下须有算子（方法 6–9、13 没有），实际读取的区域在 1920×1080 内（方法 107 按目标矩形，且不大于搜索范围）；运行时遇到同样的组合报 `LABEL_INVALID`。结果附脚本指纹和已核对的版本，脚本或标签摘要与 0.0.3 不符时拒绝。
- 脚本入口的 `frlg.eligibility` 接收与 `frlg.run` 相同的参数（不含 `supervision`），返回 `canRun`、`reason` 与失败时的 `code`：脚本包、入口、路线和所选脚本包对该方案的运行资格：开启预校准时读取 `frlg/precalibration.json`（损坏为 `PRECALIBRATION_INVALID`），再按启动完全相同的步骤在内存里生成工程（脚本自己的搜索下界、全部补丁锚点）并编译补丁后的工程，失败为 `PROJECT_FAILED`。与启动的首键前检查是同一判定，不写盘。页面把它与路线支持分开显示。
- `frlg.run` 与 `frlg.eligibility` 传回 `planId` 时沿用该方案，请求与搜索时不同返回 `PLAN_STALE`，编号失效返回 `PLAN_EXPIRED`；不带 `planId` 时只接受直接指定 Seed 与帧数（`directMode`），否则返回 `INVALID_REQUEST`，不在这里跑不可取消的完整搜索。脚本入口在首键前检查脚本包、方案能否运行（日版只开放搜索，`ROUTE_UNSUPPORTED`）、脚本自己的搜索下界（目标帧低于下界时 `PROJECT_FAILED`）和视频（当前代有 1920×1080 画面，否则 `VIDEO_UNAVAILABLE`）。对目标无效的选项在生成前清掉。
- 准备阶段：受理即流程开始。伊机控未连接时直接拒绝；已连接时在首次读包前登记本次运行的单调编号、取消标志、视频代和控制器连接代，占住交互工具槽，随即交出手动输入并按当前连接代预留控制器，读包、快照、补丁与编译期间手柄都由本次运行独占，直到交给工作线程为止；任何失败都随凭据撤销预留。交接前复核视频当前代有 1920×1080 画面。准备期与运行期共用同一运行编号（`stoppable_frlg_run` / `stop_frlg_run`），宿主键盘钩子将收到的 Esc 绑定到本次运行并写入无锁原子槽，跨越从预留取得动作租约时的输入封存仍有效，并在交接和首键前复核；上轮迟到的 Esc 不误杀新一轮。`scripts.stop`、宿主紧停、断开或重连伊机控、关窗排空都会取消本次运行；交接时在停止命令共用的锁内先复核同一次请求，复核通过才从预留取得动作租约：已停止返回 `STOPPED`，伊机控换代返回 `CONTROLLER_LOST`，视频断开或换代返回 `VIDEO_UNAVAILABLE`，都不写串口。已有脚本在运行或准备时返回 `SCRIPT_BUSY`。工程目录在 `frlg/runs/` 下独占创建，未启动即删除，成功启动后才清理到最近 3 个，正在运行的这一个始终保留（系统时间回拨时它的名字可能最小）。
- 运行在脚本槽里，运行态、停止和 `PRINT` 输出与编辑器脚本相同，但不能暂停（`canPause` 为假，`scripts.pause` 返回 `NOT_PAUSABLE`）。`emergency_stop()` 也会取消此刻登记的火红叶绿运行（准备中或运行中），之后的新运行不受影响。标签按伊机控 1.6.4a 的编号求值，方法 14 为透明遮罩的归一化平方差。每次调度最多执行 512 条字节码，连续计算的位置更新按 50 ms 合并，等候与收尾状态即时发布。等待剩余 16 ms 以内改用高精度线程休眠。每次发键前、每轮调度和认定正常结束前都复核取消、控制器、阶段故障与视频（请求时那一代仍有 1920×1080 画面）；`OCR` 与识图标签前后也过同一关卡：已停止时立即中断同一批后续指令并按停止收尾，读帧失败、同一视频代改成别的分辨率时登记视频问题。视频断开、换源或分辨率改变时停止，只留归中，并写一条 `frlg` 警告。阶段故障与视频问题的收尾状态为 `error` 并带原因，结束前不先发布无错的空闲态；松键与摇杆回中不受这道检查拦截，故障收尾不会多出“释放失败”；玩家停止或断开伊机控时不再按收尾时刻补判阶段超时。
- 运行时提供 `OCR(x, y, w, h, 模型)` 内建函数，按源像素裁剪最新帧并用应用 OCR 识别；没有 OCR 引擎时返回 `OCR NOT SUPPORT`，参数无效返回 `OCR ARGS ERR!`。`supervision` 为真时开启原版的标签故障保护：每条输出先按输出时刻结算当前阶段的期限（等于预算即超时，与原版相同），再处理其中的标记，迟到的 `END`、`PROGRESS` 或新的 `BEGIN` 不能清除已经超时的阶段；登记任何故障（超时或脚本报告失败）后在这条输出处中断，同批后续指令不再执行。故障只在收尾时报告一次。
- 生成的工程由 `frlg_automation::project::write_frozen_project` 写出，含归档版的能力页出闪处理与野生闪光策略，见[本库说明](../frlg_automation/README.md#模块)。
- `options.updatePrecalibration` 为真时，生成前读取 `frlg/precalibration.json`：Seed 值按上下文，帧值按[路线作用域](../frlg_automation/README.md#模块)复用。脚本自然跑完、没有阶段故障或视频问题、且输出了完整命中标记才保存，结果写一条 `frlg` 日志。只采纳能完整解析的标记，前面带同样前缀的调试或截断行不会占位；同一次运行输出多条不一致的完整标记时不保存并警告。V=2 标记的帧开关须与本次上下文一致。野生和定点（非道具模式）确认配置目标出闪后提前结束也会输出带 `EVIDENCE=TARGET_SHINY` 的证据，目标与帧开关须与本次生成冻结的一致才保存。记录文件有重复字段时读取和更新都拒绝，原件不变；更新只改本上下文的记录，其他记录和扩展字段原样保留。

## 无硬件验证

启用 `SyntheticOptions.enabled` 后，`devices.list` 提供 `测试彩条 · 实时眨眼模拟 (Synthetic)` 和 `VIRTUAL-EASYCON`。合成视频为 1920×1080 BGRA8。在 `(904, 488, 16, 16)` 可选取睁眼模板。用相同大小的 ROI、阈值 `0.85` 和 `npc=0` 测普通主角 Seed。`blink64` 或 `tid_punctual` 选择小卡比兽时序。虚拟串口的八字节手柄报告进入 `easycon` 调试日志。

实时眨眼模拟接入 `VirtualClock` 时，同一毫秒只生成一帧。回放需等目标帧的发布钩子执行完，再按需等识别、保活和[主角末眨封存](../bdsp_actions/README.md#入口与时钟)。可参考 [synthetic_gateway](tests/synthetic_gateway.rs)。`latest` 在钩子执行前已可见。

回放清单示例为 `{"fps":30,"looping":true,"frames":[{"path":"frames/0001.png","atMs":0}]}`。路径相对于清单，显式毫秒时间戳严格递增。裸帧可使用 `raw` 对象指定 `width`、`height`、`pixelFormat` 和 `planes`。每个平面的 `offset` 与 `stride` 单位为字节。

默认时钟与视频总线共享原点。注入时钟时，合成彩条按该时钟登记帧时间。网关依次尝试从配置目录、宿主资源目录和可执行文件同级的 `ocr/` 加载 `det.onnx`、`rec.onnx`、`dict.txt` 和 ONNX Runtime 动态库。Windows 发布包自带这组资源。实际采集画面的识别、物理设备、全局键盘与 QQ 联网需实机确认。QQ 支持测试与已绑定接收人推送，开放平台实时绑定待后续联网验证。

## 验证

```powershell
cargo test --manifest-path crates/Cargo.toml -p bdsp_core_gateway --all-features
cargo clippy --manifest-path crates/Cargo.toml -p bdsp_core_gateway --all-features --all-targets -- -D warnings
cargo run --locked --manifest-path crates/Cargo.toml -p bdsp_core_gateway --features specta --bin export-core-contract
powershell -ExecutionPolicy Bypass -File scripts/check-rust-architecture.ps1
```

Windows 下在仓库根目录运行 `cargo test --release --locked --manifest-path crates/Cargo.toml -p bdsp_core_gateway --all-features -- --ignored --nocapture --test-threads=1 bench`，测量观察线程空闲唤醒和进程 CPU 时间，并在独立进程的每次网关启动中单列 OCR 加载耗时和工作集增量。启动基准从 `BDSP_BENCH_RESOURCE_DIR` 下的 `ocr/` 读取[发行资源](../../tauri-shell/README.md#ocr-资源加载)。变量缺省时使用应用的默认漫游数据目录，配置和脚本使用测试临时目录。

同一命令还配对测量复用前后空闲扫描的分段耗时和状态事件构造次数，统计完整日志查询的响应字节数，以及 1080p BGRA 原帧按像素缓冲区去重后的占用。`bench_frame_retention` 计入兼容公告、双窗编辑、显式定格、当前帧、预览缓存和模拟的驱动待取单槽。`bench_frame_retention_scenarios` 分六种场景单列实时预览与编辑持有量，检查退出与断开后的回收。
