# BDSP 业务网关

`CoreGateway` 组装视频、伊机控、配置、测种与 OCR、脚本、自动流程、账本、表格及通知，并接入火红叶绿的自动方案与纯代码原生流程，以及剑盾的旷野搜索。宿主管理窗口、权限、全局键盘和更新。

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
- `stoppable_run()` 返回当前自动运行的编号（准备期与运行期相同），`task.stop { runId }` 只停止该次运行，编号不符时忽略。珍钻任务与火红叶绿共用，停止请求立即取消运行令牌，启动提交、交接和首键前都会复核。宿主键盘没有停止运行的入口（`SPEC-LOCK`）。`gamepad_opened(generation)` 与 `gamepad_closed(generation)` 绑定浮窗的录制生命周期。`shutdown_drain()` 在 5 秒真实单调时间内关闭准入、取消任务、核对归中回执、刷新日志并停止采集。失败返回 `DRAIN_FAILED`。用户再次关窗时，宿主可在资源已经释放后调用 `confirm_shutdown_exit()`，期间仅重试可恢复的日志写盘。
- `PreviousDataDir::before_first_start(默认数据目录)` 须在创建该目录之前调用，目录已存在或状态读不出时返回 `None`。`log_previous_data_dir()` 在独立线程查询旧标识符的同级目录，存在就写一条来源为 `app` 的日志，给出两处完整位置。除查询是否存在外不访问旧目录，失败时不提示。

## 兼容行为

- `records.clear` 接收可选 `runId`。同时指定 `runId` 和 `round` 时只删除该已结束轮，事件通过 `round` 指示精确删除。按运行清理时，`throughRound` 为同一次提交删除的最大轮次。
- Delay 样本库仅读写当前数据目录下的 `automation/delay-samples-v1.json`。文件内已有的样本和旧版基线继续用于估算，新样本接续轮号。
- 手动测种、配置试测和校正把开始与结束记录写入 `capture` 日志。结束记录的 `context` 包含阶段、计数和识别参数。主角 40 眨求解失败时，`context.observation` 与 `context.npc` 可直接回放。`logs.export` 在 TSV 末列附带 JSON 格式的 `context`，自动保存沿用用户设置。
- 编辑器和自动化脚本都通过 `log` 流发布 `PRINT` 与 `ALERT`。`entry.context` 提供 `command` 和 `location`，自动化输出还带 `runId` 及 `round`。
- `devices.disconnectEasyCon` 或换口连接先封存旧输入并确认旧端点归中写入。归中失败时返回串口错误。手动 20、40 和 64 眨采集在手柄可用时每满 10 眨且采集未结束发一次 100 ms 的 L。

- `labels.*` 通过脚本仓库编辑可见 `.IL`，用户标签覆盖随包资源。截取和测试按帧号与来源会话取原始像素，帧失效返回 `FRAME_EXPIRED`。标签草稿与 Seed 草稿独立。脚本分数转换与 `labels.test` 共用实现，脚本运行中使用已打包的标签。

## 自动流程接口

- [运行登记](src/runs.rs)统一管理珍钻任务与火红叶绿运行的停止、停机回执和终态。每次运行只发布一次与游戏无关的终态，通知线程只订阅它；珍钻账本的终态由桥接线程换成同一种事件。火红叶绿的停机回执含 `controller` 项，等运行线程交回实际归中结果才完成，期间运行槽保持 `Stopping`，5 秒内未归中记为超时。
- `run.preparing` 按当前 `runId` 只发布一次，重复准备保留已发布的轮次、进度和时间轴。`run.stopping` 只接收当前任务在释放前的首次请求，重连时保留其 `by` 来源。旧任务的停止、重复停止以及释放或结束后到达的停止均不更新快照、推进运行水位或广播。
- 定点配置的 `profile` 保存玩家游戏版本、表 ID 和里 ID。缺少档案时默认 `BD`、TID `12345`、SID `54321`，旧配置里的 `BDSP` 读取时按 `BD` 处理。预检依版本校验独占物种，候选和反查使用启动时冻结的档案。玩家 ID 影响显示 PID。
- 普通定点冻结 `seed`、`advance`、`shiny`、`transition`、`reverse`、`escape` 六个脚本槽。历史 `sync_switch`、`sync_shiny` 路径仍可随配置读取。`autoRecordOnShiny` 默认为 `true`，定点和御三家均使用内建长按 `Capture 5000`。旧 `scripts.record` 安全忽略。
- `capture.state.lastSuccessfulSeed` 和 `capture.lastSuccessfulSeed` 事件都携带 `seed0`、`seed1`、`source`。自动入口的 `source` 为 `hunt`、`starter` 或 `tid`。同 Seed 连续测种成功也逐次广播，快照保留最近一次。
- 自动 TID 的 `naming.result.status` 为 `done`、`skippedLate` 或 `failed`。旧 `ocrEnabled` 和 `displayTid` 区域安全忽略。取名结束后由玩家核对。
- 采集硬故障以 `run.stopped.report.detail` 传递精确原因，配置的 Toast 与 QQ 通知复用该原因。准备阶段停止时 `report.round` 为 0。
- `ocr.calibrateShiny` 返回 `suggestedThresholdSec`，等于实测间隔乘以 `1.2`，单位为秒。QQ 绑定状态含 `status`、`generation`、`remainingSeconds`，监听期间提供 `code`、`expiresAt`。
- OCR 检查入口把调用方取消 token 透传到图像识别，识别期间停止请求不会写入过期结果。

## 火红叶绿

- 火红叶绿运行时只执行纯代码原生流程，不编译或执行任何 2.0 `.ecs` 脚本，没有外部脚本包、图片导入、预校准与阶段监督（见[禁脚本决策](../../docs/decisions/2026-12-26-frlg-no-runtime-scripts.md)）。
- [首轮初始化](../frlg_automation/src/initialization.rs)在新任务开始时统一从 HOME 重开。游戏画幅稳定 100 ms 后只授权 HOME，起步时已在目标桌面则按游玩状态关闭或直接启动。待机桌面同时确认标题、在线图标与底部操作提示后只按一次 LCLICK，等亮屏再判。已识别的关闭弹窗或选人页先取消。HOME 发出后忽略残留游戏帧，确认目标游玩标志再按 X，确认关闭焦点再按 A。无信号、识别超时或设备换代均停止。
- 「原生校准」运行[路线表](../frlg_automation/README.md#流程与路线表)里英文火红、叶绿在 Switch 与 Switch 2 上的目标。[未经实机验证的](../frlg_automation/README.md#未经实机验证的路线)照常放行，`frlg.eligibility` 和 `frlg.run` 的回执带 `unverified: true`，启动后写一条日志。[还缺图片的](../frlg_automation/README.md#还缺图片的行)和[狩猎地带要上水的草丛](../frlg_automation/README.md#狩猎地带)以 `PROJECT_FAILED` 拒绝并写明原因。设置检查、测量、正式试捕、读数和累计校正由 [`frlg_automation::flow`](../frlg_automation/README.md#流程与路线表) 执行，[`native`](src/frlg/native.rs) 在工作线程中给它接上手柄、画面和时钟，并保存产物、日志与诊断。初始化、测量和正式轮共用同一个运行令牌、控制器租约、采集代和故障归中。发键前检查路线、目标、启动表、肩键预算和全部必需图像。第 0 轮实测后再核对设备预算，超限在下一次 HOME 前停止。
- 原生流程的资格检查、启动与运行直接使用随程序内置的去重 PNG 识图库（[images.rs](src/frlg/images.rs) 的 `Images::embedded()`），运行期不读取磁盘或外部脚本包，无需手工导入图片；按需解码并经与 `check_label_bytes` 一致的 1920×1080 区域、方法与方法 14 非空透明遮罩校验。
- [读数](src/frlg/native/reader.rs) 要求战斗文字、唯一精灵图与全部名称字母来自同一帧。声音、时差与能力页也会判闪。捕获后确认信息页签、性格、性别和槽表等级（定点为固定等级），确认能力页签后整页读取六项，按种族值和无努力值范围复核，遇到第一项没读出来就停下并给出原因。个位数等级要求首位格有数字、第二格与空白标签相符，小于 10 的能力值只占个位。喂糖后的等级不再受槽表限制。稳定读数要求两张不同采集帧至少间隔 100 ms，排除步骤开始前采集的迟到帧。遇闪停在现场，领取类定点和御三家不再按键，其余目标可按录像选项长按 CAPTURE。
- [声音判闪](src/frlg/sound.rs)：`options.soundDevice` 选定的录音设备在运行开始时打开，由 `audio_hub` 采集并自动重连，运行归中之后才关闭。录音驱动卡住不返回时不影响归中、终态和下一次运行，但这次的运行线程和采集线程会留到驱动返回，退出程序时要等满期限。打分在后台线程进行，每 100 ms 看一次新到的声音，听到闪光立即可知，其余结论等听完整段。监听结束时没有连着设备，或 1 秒后仍收不到最后一块声音，就按没听清处理。录音是否已经断过或丢过数据，由流程查看进展时当场核对，不等打分；是否一直静音只在原定的出场时刻核对一次。流程怎样使用结论见[流程说明](../frlg_automation/README.md#声音判闪)。`frlg.soundDevices` 列出录音设备，不支持录音或枚举失败返回 `AUDIO_UNAVAILABLE`。
- [音量读数](src/frlg/level.rs)：`frlg.soundLevel` 供选声音来源时看音量，自己另开一路采集，不碰运行中的判闪。界面 3 秒没有再读就关闭设备。打开和关闭都在单独的线程里，驱动卡住时不占用请求，也不拖住退出。
- [目标清单](src/frlg/targets.rs)：`frlg.targets` 给出每个目标的准备事项、未经实机验证的标记和不能运行的原因，依次调用资格检查用的同几个判定，不另写条件。
- 原生默认单轮。「复测一次」在首轮等待参数改变时重开一次。「连续」在本次测量基准上保留历史，可用相同时序继续采样。反查出多只时逐颗喂神奇糖果区分（见[流程说明](../frlg_automation/README.md#流程与路线表)）。普通唯一解按表里 ID 复核并检查下轮预算，没有得到唯一个体时按 [SPEC-FRLG](../../docs/BEHAVIOR_SPEC.md) 处理。Seed 和消耗帧对齐、疑似闪光或异常都保留现场。控件缺省与请求字段见[接口契约](../../frontend/BACKEND_CONTRACT.md#5e-火红叶绿一键乱数frlg)。
- `frlg/native-runs/<编号>/` 保留最近 3 次运行，含 `plan.json`、首轮 `result.json` 与可选的 `verification.json`。连续校准从第 2 轮起在 `rounds/<轮次>/` 单独保存 `result.json` 和截图，含当前轮保留最近 3 轮。`round` 从 1 起算，`appliedRows` 和 `appliedFrames` 是本轮已执行的累计修正（行、帧，扣除电视初始补偿），候选偏差相对原目标。`estimateError` 记录停机原因，`searchWindows` 为实际搜索行、帧闭区间，`hitWindow` 为首个命中层级（从 1 起，无解为空），`consecutiveMisses` 为连续没有得到唯一个体的轮数。连续校准中分不清或能力没读出来的一轮另有 `inconclusive` 写明原因，捕获后首次就没读出来时 `stats` 为空，喂糖后才没读出来时仍是捕获时的读数。能力没读出来的一轮还有 `unreadReason`，写明是哪一项、哪一位、最高多少分或读成了多少，与日志同文。御三家由最近几轮一起定出的一轮另有 `located`：`candidate` 是它在 `candidates` 里的序号（从 0 起），`rounds` 是参与定位的轮数，`agreed` 是对上的轮数。没读出来时的画面存为 `stats-unread.png`（喂糖后为 `stats-unread-candy<n>.png`）。糖用完后重开前再读一次的能力页存为 `stats-restart.png`。喂过糖时 `candies` 逐颗列出 `candy`（第几颗）、`species`、`level`、`stats` 和 `evolving`，`candidates` 是喂糖后剩下的候选，每颗糖后的能力页存为 `stats-candy<n>.png`，`level` 与 `stats` 仍是捕获时的读数。`measurementShoulder` 和 `shoulder` 分别记录测量和正式轮肩键、是否观察成功及相对开场 A 松开的边沿毫秒数。`encounterNameMs` 没有战斗时为空，否则记录触发键松开到名称与精灵同时稳定的首帧间隔，`previousOrdinaryMs` 为本次任务上一轮普通遭遇的间隔。单次复测图带 `verify-` 前缀，故障保留 `initialization.png` 或当前轮的 `failure.png`。
- [轮次记录](src/frlg/rounds.rs)：旁听流程的事件和结果，每轮结束时用账本的 `record_round` 写一条，字段见[接口契约](../../frontend/BACKEND_CONTRACT.md#5e-火红叶绿一键乱数frlg)。重开的一轮在下一轮第一次按键之前写，最后一轮在手柄归中之后、发布终态之前写。写不进去只留一条警告。
- [原生失败诊断](src/frlg/diagnostics.rs) 在归中后独立写入 `frlg/failures/`，总量 64 MiB。归档含路线参数、可用的故障 PNG、最近 3 轮结果和 2048 个事件，识图时每秒至多抽一张 160×90 灰度图，最多 120 张。PNG 和灰度原始字节均用 Base64。帧采集、状态、识图分数、按键提交与同步写完回执共用单调毫秒时钟，写入失败的 `writtenMs` 为空。主动停止跳过归档。导出取最新一份复制到日志目录。
- 已判出闪光的运行由 [`finish_frlg`](src/frlg/run.rs) 固定按正常结束发布终态，`detail` 以“原生校准在……检测到闪光，保留现场”开头，本轮按键记录的 `ended` 与它相同。归中失败或线程异常接在后面，另发警告并照常归档诊断，停机回执照实写归中的结果。
- [按键记录与复现脚本](src/frlg/export_script.rs)：每轮的按键存为 `keys-<轮次>.json`，与该轮结果同目录，随运行历史清理。第 0 轮是初始化和测量。正常结束、遇闪、失败和手动停止都保存，在手柄归中之后写盘，写盘失败只告警。没有发出按键的一轮不保存，两轮之间停下时结束原因记到刚跑完的一轮。启动时写入的 `keys.json` 标明本次运行会保存按键，据此区分旧版本和保存失败。`keys` 逐条记录提交时刻 `ms`、写入完成时刻 `writtenMs`，以及 `key` 与 `pressed` 或 `stick` 与 `x`、`y`，归中展开成仍按着的各键松开。`frlg.exportScript` 按写入完成时刻把一轮转成脚本存进脚本库，`frlg.runs` 列出运行历史的轮次和不能导出的原因。脚本只供脚本页打开，火叶流程不读取。诊断归档的 `replay` 是最后一轮的同一份脚本，事件里的 `input` 与 `keys` 同一写法，归中写作 `归中`（归档 `version` 为 2，版本 1 是按键的调试文本且没有 `replay`）。
- [画面校时](src/frlg/startup.rs) 与原生初始化共用适用范围和视频代。第 0 轮可在稳定标题缩短等待，同步扣除测量基准。正式轮按目标 Seed 定时。模式 4–9 在版权文字稳定 100 ms 后的暗转按肩键，确认文字时给淡出一次 2700 ms 观察期，未见信号用原计划。
- `frlg.options` 返回版本、搜索方法、性格、性别、觉醒力量属性、闪光筛选（`shinyFilters`：不限、星形、方形、星形或方形）与闪光分类（`shininess`）、各物种特性与中文名、定点目标、野生地点与中文名称。
- `frlg.settings` 和 `frlg.saveSettings` 读写配置目录下的 `frlg/settings.json`，上限 64 KB。当前接受 `request`、`options`（`debugLogOutput`、`mysteryGiftEnabled`、`recordShinyVideo`、`soundDevice`）与 `saves`；`saves` 提交时整体替换，校验条目数 1–20、编号与名称、`SUPPORTED_GAMES` 中的游戏键和当前存档；保存只改请求里出现的字段，`request`、`options` 按子字段并入原值后整体校验。界面提交的未知或已删除脚本字段一律拒绝（`INVALID_PAYLOAD`）；磁盘原件中的历史脚本字段（`packageDir`、`entry`、`supervision` 及已删除的 `options.*`）和未来版本扩展字段均照常读取且原样保留，用户目录中的历史文件（`precalibration.json`、`images.frlg`、`runs/`）不删除。还没有搜索条件时局部保存以界面缺省的最小帧 3000 为底。原件损坏、有重复字段或已知字段无效时，读取和保存都返回 `CONFIG_INVALID` 且原件不变。写入串行进行，写独立临时文件后原子替换。
- `frlg.plan` 接收 `request`（字段同原版 `AutoSearchRequest`，驼峰命名），返回原版 `to_dict()` 结构，另附 `seedMode`、方案编号 `planId` 和 `runSupport`（`{ canRun, reason }`）。新的搜索开始时取消旧的，`frlg.cancelPlan` 取消正在进行的搜索。自动搜索在取前 N 条路线前先检查最小帧数与 Seed 模式能否映射。错误码为 `INVALID_PAYLOAD`、`INVALID_REQUEST`、`SEED_MODE_UNSUPPORTED`、`NO_MATCHING_TARGET`、`NO_REACHABLE_PLAN`、`WORK_LIMIT` 或 `CANCELLED`。
- `frlg.eligibility` 与 `frlg.run` 接收 `{ request, planId?, options?, verifyCalibration?, continuousCalibration? }`，共用原生方案准备与内置识图库校验（R.3）。明确指定已删除脚本入口（`entry: "formal" | "timeline"`、`nativeCalibration: false`、`supervision: true` 或非空 `packageDir`）时直接返回 `ROUTE_UNSUPPORTED` 中文错误，不得静默改跑原生流程；提交已删除的仅脚本选项返回 `INVALID_PAYLOAD`。传回 `planId` 时沿用该方案（请求不同 `PLAN_STALE`，编号失效 `PLAN_EXPIRED`）；不带 `planId` 时只接受 `directMode`。
- 准备与运行阶段：受理即流程开始，由[运行入口](src/frlg/run.rs)取得自动运行槽的 `RunPermit`。伊机控未连接时直接拒绝；已连接时登记本次运行、记下视频代和控制器连接代，随即交出手动输入并按当前连接代预留控制器。核对方案、载入图库和订阅画面都在 `Preparing` 内完成，最后一次复核通过才推进到 `Running` 并交给工作线程；任何失败都撤销预留并空出运行槽。`scripts.stop`、`task.stop`、断开或重连伊机控、关窗排空都经运行令牌取消。运行不能暂停（`canPause` 为假，`scripts.pause` 返回 `NOT_PAUSABLE`）。每次发键、识图前后复核取消、控制器与视频（请求时那一代仍有 1920×1080 画面），视频断开、换源或改分辨率时停止归中并写一条 `frlg` 警告。

## 剑盾

只有旷野搜索，不连接设备，不占用自动运行槽和手柄。玩家可见的规则见 [SPEC-SWSH](../../docs/BEHAVIOR_SPEC.md)，请求与返回的字段见[接口契约](../../frontend/BACKEND_CONTRACT.md#5f-剑盾旷野搜索swsh)，算法、遭遇表和中文名在 [`swsh_rng`](../swsh_rng/README.md)。

- [选项目录](src/swsh/options.rs)只列真实存在的区域、天气与宝可梦组合，首次请求时生成一次。
- [搜索作业](src/swsh/search.rs)登记为后台作业 `swsh.search`，活动阻塞项报 `swshSearch`。同时只有一个：新的搜索取消旧的，旧作业以 `cancelled` 结束，不提交结果。前提或筛选不合法时在登记之前以 `INVALID_SEARCH` 拒绝并说明是哪一项，包括内核会默默放行、不起作用的筛选（如定点按气场筛选）。
- 结果最多 10 万条，直接存内核给出的帧，翻页、复制和导出时再转成文字。取消后保留已经查到的开头一段，中间不缺。结果被新搜索替换后，`swsh.page`、`swsh.copy`、`swsh.export` 返回 `SEARCH_EXPIRED`，不给空表。
- [设置](src/swsh/settings.rs)存在配置目录下的 `swsh/settings.json`，上限 1 MiB，含 `saves`、`search`、`anchor`。每次保存先在锁内重读原件，原件损坏时拒绝且不改动（`CONFIG_INVALID`），不认识的字段原样保留。存档条目按编号对应；`anchor` 的 Seed 变了就整项替换，附在旧 Seed 上的字段不带过来。
- 结构体都要写出全部字段：解析后用规范写法反过来核对原文的形状，据此拒绝位置数组、缺失字段和界面提交的未知字段。

## 无硬件验证

启用 `SyntheticOptions.enabled` 后，`devices.list` 提供 `测试彩条 · 实时眨眼模拟 (Synthetic)` 和 `VIRTUAL-EASYCON`。合成视频为 1920×1080 BGRA8。在 `(904, 488, 16, 16)` 可选取睁眼模板。用相同大小的 ROI、阈值 `0.85` 和 `npc=0` 测普通主角 Seed。`blink64` 或 `tid_punctual` 选择小卡比兽时序。虚拟串口的八字节手柄报告进入 `easycon` 调试日志。

实时眨眼模拟接入 `VirtualClock` 时，同一毫秒只生成一帧。回放需等目标帧的发布钩子执行完，再按需等识别、保活和[主角末眨封存](../bdsp_actions/README.md#入口)。可参考 [synthetic_gateway](tests/synthetic_gateway.rs)。`latest` 在钩子执行前已可见。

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
