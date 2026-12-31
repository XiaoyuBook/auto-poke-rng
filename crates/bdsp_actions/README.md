# BDSP 动作层接线

`bdsp_actions` 借用已打开的视频源、可选控制器租约及 OCR 引擎。连接代数、运行停止、租约最终释放和业务重试次数由调用方控制。上层通过本 crate 重导出的 `controller_port`、`video_hub`、`vision_ops` 获取端口和数据类型。动作时钟、帧游标和脚本适配见 [`run_kit`](../run_kit/README.md)。

## 入口

- 判闪环按帧序保持 FIFO，区域错误按序交付并保留早先有效帧。期限内已接纳的帧不会因识别回调耗时被撤销，保活按键发送前仍复核期限和视频状态。进入采样后的每次观测退出都发出诊断计数；构造阶段的区域错误发生在任何采样之前，按现有契约不发任何事件（X93k）。
- `blink::EyeTemplate` 接受裁好的灰度模板，`BlinkCapture` 冻结 ROI、阈值、入口、截止预算和可选的保活租约。`capture_seed_40` 返回观测与推进锚，`capture_seed_munchlax_64` 还返回独立推进计数器，`reidentify_seed` 根据模式采集 7/20 眨并委托求解器做提示窗口和边界回退。`probe_template_match` 仅读本代最新原帧，报告 NCC 分数和原图命中矩形。
- `capture_player_blinks` 在末眨起始超过 0.7 秒后交付完整观测。若调用方需要保留求解失败的输入，可把这份观测与 NPC 数传给 `player_seed_anchor`。成功时推进为零，锚点时间取末眨开始的单调秒数，失败返回求解原因。
- 序号递增但眼部像素相同的帧跳过重复匹配。睁眼时沿用上次分数更新 0.7 秒冷却，不重复发送叠加事件。闭眼时不重复计眨，也不升级为双眨。小卡比兽第 64 次闭眼立即交付。
- `eye_locator` 为自动 TID 适配眼睛模板（[SPEC-34](../../docs/BEHAVIOR_SPEC.md)）：`scale_to_frame` 按画面大小换算，`locate_munchlax_eye` 查找眼睛并等它眨过一次，返回临时模板与识别区。两者都不写配置。
- `blink_locator::BlinkLocator` 逐帧寻找会眨的眼睛（[SPEC-38](../../docs/BEHAVIOR_SPEC.md)），看到两次眨眼后返回临时模板、识别区与阈值。画面移动或切换后须重新创建。
- 首眨落在开始后 1,000 ms 内时，手动和配置试测保留，自动路径跳过。保活在每十次有效眨眼且尚未到总数时发送 `L` 100 ms。手动捕获可省略租约，手动保活写入失败以警告事件报告。

## 画面

- `timing::measure_dialog_interval` 通过阶段回调切换 OCR 区域、关键词或对话框检测，记录被识别帧的采集时刻。`find_bdsp_dialog_box` 提供白底对话框像素区域，`wait_for_fade_in` 等待先黑屏后连续两帧变亮。独立观察线程可以复用同一上下文，避免 OCR 延迟影响主线程定拍。
- `ocr_panels::PanelOcr` 接受 `OcrEngine`。使用 `read_pokemon_summary_with_lease` 可通过 `FrameCursor` 和手柄租约自动右翻页，等待画面稳定后采集能力页并按需重拍。`read_pokemon_summary` 还接受自定义取帧和翻页回调。面板读取只用于判闪与能力反查，自动 TID 取名后由玩家核对。
- `read_dialog_text_cached` 在入口和识别前检查取消，并按代数、来源、阶段、区域和像素去重未命中结果。
- `zoom::recover_zoom_overlay` 间隔至少 100 ms 确认两帧，发送两组 HOME 按下和松开后再次检查。可用 `detect_zoom_overlay` 的黑边与指示框检测，或注入 OCR 补充缩放提示词。
- `zoom_control::read_zoom_view` 从提示条右侧的指示框读出放大的位置与倍率。`ZoomControl` 据此打开放大、调到最大并移到指定位置，读不到指示框时返回 `None`。

## 验证

```powershell
cargo test --manifest-path crates/Cargo.toml -p bdsp_actions --all-features
cargo clippy --manifest-path crates/Cargo.toml -p bdsp_actions --all-features --all-targets -- -D warnings
powershell -ExecutionPolicy Bypass -File scripts/check-rust-architecture.ps1
```

Windows 上从仓库根目录运行虚拟时钟判眼、真实节拍合成采集和对话框 OCR 基准。`bench_dialog_ocr` 默认在 `%APPDATA%\org.xiaoyubook.auto-poke-rng\ocr` 查找 `det.onnx`、`rec.onnx`、`dict.txt`，运行库默认取同目录的 `onnxruntime.dll`。使用 [NSIS 安装包或便携版](../../tauri-shell/README.md#ocr-资源加载)的随包资源时，在 PowerShell 中指定目录和运行库。

```powershell
$packageDir = Read-Host '输入包含 tauri-shell.exe 的安装或解压目录'
$env:VISION_TEST_MODEL_DIR = Join-Path $packageDir 'ocr'
$env:VISION_TEST_ORT_LIB = Join-Path $env:VISION_TEST_MODEL_DIR 'onnxruntime.dll'
cargo test --release --manifest-path crates/Cargo.toml --locked -p bdsp_actions --all-features -- --ignored --nocapture --test-threads=1 bench
```

离线回放覆盖采集、报文、重定位边界、面板重读及取消。真机仍需确认采集卡对实际缩放边框和对话框的呈现、模型读数与 EasyCon 写入时序。
