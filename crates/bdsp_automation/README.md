# BDSP 自动工作流

`bdsp_automation` 承接定点、御三家和 TID 的轮次运行，不依赖桌面壳层。三条流程共用 `arbiter` 主槽、单调时钟、设备代数检查及 `RunLedger`。网关通过 `AutomationSink` 接收增量事件。

## 网关接入

1. 读取已提交的配置，解析源像素区域并构造 `EyeTemplate`。`FrozenScript::compile_for_slot` 编译脚本包、检查 `.IL` 与通用动作类型，按入口赋值分别冻结推进量、两个开关和瞬移槽的诊断。仅 `shiny` 校验入口每一处 `_闪帧`，按首处固定整数取等待帧数。`compile` 默认采用撞闪语义。未声明与显式零在计划触发帧中都扣零，末段按 [SPEC-31](../../docs/BEHAVIOR_SPEC.md) 分别等待到点或在余量为正时直接进入最终校验。
2. 通过 `hunt_preflight` 或 `tid_preflight` 读取检查结果，按请求原样回显 `request_id`、`config_revision` 和设备代数。启动时调用 `prepare_hunt` 或 `prepare_tid` 复核并取得 `RunPermit`。仅必需项 `Missing` 阻止签发。`missing_advance_input` 与 `teleport_issue` 按 [SPEC-05/09](../../docs/BEHAVIOR_SPEC.md) 提供相应模式的声明问题，换轮筛选复用冻结的切换能力。自动副本在准备复核前整条替换入口右值，正常结束后核对本次必需的推进量、换队首开关和游走槽位是否实际赋值。漏执行以 `ScriptError` 停止，只有成功切换才能翻转队首。普通 `run_with_parameters` 仍先计算原表达式。
3. 在工作线程创建 `AutomationContext` 并调用 `HuntRunner::run` 或 `TidRunner::run`。实际采集用 `VideoClock` 或具有相同单调原点的实现，`video_generation` 单独读取视频代数。墙钟只用于账本记录时间。回放可用 `VirtualClock` 及 `sleeper` 注入时钟推进和帧发布。
4. 动作持有自己的设备租约，有效取消后在原代数归中。宿主的 `StopPlan` 应只接管仍持有的输入。已经静默移交的中立租约无需再发归中包。对用户主动停止调用 `AutomationRunSlot::request_stop`，并等待工作线程提交终态。

## 运行规则

- 定点的物种、配方、脚本、模板和设备代数在准备时冻结。每轮另行锁定该轮目标与 Delay。使用 `StoreRoundConfigProvider` 时，后续轮读取最新配置和实测样本。连续五次测种失败或连续三轮以同一 Seed 搜不到可达候选会停机。搜索时可达、锁定后在末段错过的轮次不计入连续空轮。
- SPEC-07/09/21 的候选视图按发布前的单调时钟计算。只在同轮、同锚点、同队首的首键前错过时续用该视图。换队首、校正和重测后重新筛选原始键。同来源、同 PID/EC 的首个可达行失效后，下一条可达行接替。表内最多展示 20 万行，全范围参与锁定。
- SPEC-07 的撞闪首键复核两次：运行线程取得手柄后一次，串口线程写出前再一次，两次用同一单调时钟。任一次已越过触发帧都不写报文，顺延到同一窗口的下一候选。做首键复核的撞闪脚本（未声明 `_闪帧`）首键没有写出而判闪已得出未知时，以未知停机保护为准，不顺延；明确未闪仍按错过顺延。
- 未闪但反查唯一命中闪光时，先记录该轮实测 Delay，再保留现场并结束。保护分支不会发出逃跑或重开输入。
- 测种与校正前由 `hunt::eye` 核对眼睛模板，对不上时打开放大、调到最大并按眨眼寻找，石台前直接对准眼睛的已知位置（[SPEC-38](../../docs/BEHAVIOR_SPEC.md)）。`HuntSeedTemplate::template` 为 `None` 表示玩家还没有截取模板。找到的眼睛由 `HuntGuard` 保存在本次运行内，不写配置。
- 石台宝可梦没有选撞闪脚本时由 `hunt::park` 撞帧，按键节奏与 `玫瑰公园.txt` 相同，等触发帧时先退出放大并确认，凭白屏认出已进战斗才停（[SPEC-40](../../docs/BEHAVIOR_SPEC.md)）。开启 `reverse_auto` 且没有选反查脚本时，由 `naming::catch` 用大师球捕捉并打开训练家笔记，再交给原有的反查（SPEC-42）。
- 地面定点没有选测种脚本时由 `naming::park` 重开读档，停在使用钓竿后的提示（SPEC-41）。
- 御三家将原始目标 Adv 向前 200 帧作为 Timeline 锚点，并在 `target_adv - delay` 选球。此计算沿用黄金语料中 `401 / 40 → 201 / 361` 的归档时序。Delay 需小于 78 帧。两段归零超过 150 毫秒，光标定位未赶上选球帧，或首个确认键写出前已越过选球帧，都使当前轮结束为 `StarterMissed`。读档重开和战后打开训练家笔记由 `naming::reload` 完成，不接受脚本，只识别简体中文（[SPEC-37](../../docs/BEHAVIOR_SPEC.md)）。
- TID 在申请脚本租约前和首条物理输入前，用同一单调时钟复核触发帧，串口线程写出首键前再复核一次。租约接管本身会发送归中包。首键被拒绝后，脚本适配器静默释放该租约。自动 TID 按 8192 行分块搜索，含零帧在内不超过 200 万行时保留全表，更大范围只保留首块和首个可达目标行。稀疏表按升序查到首个可达目标所在分块即停止，未命中时仍查至最后一帧。发布前和远目标的分段时刻估算期间都检查取消和设备状态。
- 自动 TID 使用取名脚本时，取名后停机供玩家手动核对，未选脚本时由 `naming` 取名、走到湖口存档并读出 ID（[SPEC-35、SPEC-36](../../docs/BEHAVIOR_SPEC.md)）。`run_for_hit` 另行返回与目标一致的 TID 和 SID，供网关接着启动御三家。号码不符时由 `naming::wipe` 删除本轮存档后重新开局，只用于 `opening` 读到了用户名的一轮。测种脚本可不配置，从脚本起步时每轮改由 `opening` 从桌面推进，测种失败等在取名之前结束的一轮由 `naming::close_running_game` 关闭游戏后重开（[SPEC-33](../../docs/BEHAVIOR_SPEC.md)）。直接捕获且没有测种脚本时只执行一轮。后台预检和运行器都允许 0 至 10 亿帧的搜索范围。

## 验证

```powershell
cargo test --manifest-path crates/Cargo.toml -p bdsp_automation --all-features
cargo clippy --manifest-path crates/Cargo.toml -p bdsp_automation --all-features --all-targets -- -D warnings
powershell -ExecutionPolicy Bypass -File scripts/check-rust-architecture.ps1
```

内置开局与内置取名的截图识别用例需要真实 OCR 模型，以 `VISION_TEST_MODEL_DIR` 指向含模型、字典和 `onnxruntime.dll` 的目录后运行：

```powershell
cargo test --manifest-path crates/Cargo.toml -p bdsp_automation --test opening_screens -- --ignored
cargo test --manifest-path crates/Cargo.toml -p bdsp_automation --lib real_screens -- --ignored
```

离线用例使用 `crates/test_corpus/scenarios/tid_and_hunt_golden.json`。实际采集卡画面、OCR 模型表现及真机串口调度精度仍需实机确认。

取名脚本在首键门控内等待已经开始的串口写入结算，从已中立状态无报文接管，并使用同一次单调时钟读数记录触发推进和等待毫秒。御三家对话需两张不同序号的帧，2 秒有效期从采集时刻计量。

自定义定点的冻结 `advance` 脚本接收本轮 `_目标帧数`。地面定点没有选脚本时由 `naming::flip_dex` 翻图鉴（SPEC-43），校正后按实测推进量修正下一段。普通过帧量超过 `correction.maxAdv`（默认 900,000 帧）时重测，过场后超过该阈值按轮次策略重开。过场前逼近预留的处理见 [SPEC-02 与 SPEC-05](../../docs/BEHAVIOR_SPEC.md)。
