# 复用来源

| 组件 | 固定版本 / 来源 | 使用范围 |
| --- | --- | --- |
| [OpenCV](https://github.com/opencv/opencv/tree/4.12.0) | 4.12.0，Apache-2.0 | 实际采集、像素转换、JPEG/PNG 编码；未自研视频驱动 |
| [cpp-httplib](https://github.com/yhirose/cpp-httplib/tree/v0.20.1) | 0.20.1，MIT | loopback HTTP、MJPEG 流与连接管理；未自研 HTTP 协议栈 |
| [nlohmann/json](https://github.com/nlohmann/json/tree/v3.12.0) | 3.12.0，MIT | JSON 编解码和参数检查 |
| [RapidFuzz C++](https://github.com/rapidfuzz/rapidfuzz-cpp/tree/v3.3.4) | 3.3.4，MIT；官方归档和所有使用的头文件由 `tools/setup-native-rapidfuzz.ps1` 核验 | OCR 名称单位权重 Levenshtein 距离，Unicode 码点输入；header-only，无新增 DLL，Release 附 MIT 许可。排名/剪枝/别名/遇敌限制为冻结项目规则适配 |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime/releases/tag/v1.30.0) | 官方 1.30.0 Windows x64 CPU SDK，MIT，归档/DLL SHA 固定在构建脚本 | C++ OCR 官方推理 API；发布携带 LICENSE 与 ThirdPartyNotices；设备/RNG 角色延迟加载 |
| [RapidOCR](https://pypi.org/project/rapidocr/3.9.2/) | 3.9.2，Apache-2.0；`third_party/rapidocr-reference/manifest.json` 校验 wheel RECORD 中的原始参考文件 | `src/ocr.cpp` 移植生产预处理/后处理兼容语义；旧参考 Python 不进入发布目录 |
| [Clipper / pyclipper](https://github.com/fonttools/pyclipper/tree/f998920369565dca56d346bb30c5741e273f0b9b) | Clipper 6.4.2、pyclipper 1.4.0；核心 Boost-1.0、包装 MIT | 直接编译旧 Python 所用的同版多边形扩展库；原文件和许可保存在 `third_party/clipper` |
| [EasyCon](https://github.com/EasyConNS/EasyCon) | 用户提供的 auto-bdsp-rng/third_party/EasyCon 源码快照 | `SwitchReport.cs`、`NintendoSwitchPriv.cs`、`TTLSerialClient.cs` 对应的串口协议与 30ms 发送语义，GPL-3.0 |
| EasyCon 图像标签 | [auto-bdsp-rng 的 EasyCon 快照](https://github.com/XiaoyuBook/auto-bdsp-rng/tree/76431843eb6ba3c3a021630cfafd7f5931a4bac2/third_party/EasyCon/src/EasyCon.Capture)，GPL-3.0；本项目冻结 `image_labels.py` | `image_labels.cpp` 兼容适配 `CVSearch/MatchFacts` 及 Python 后续规则，直接调用已有 OpenCV；300 项冻结样本精确比较，无新增图像基础设施 |
| EasyCon VPad resources | 用户提供的 auto-bdsp-rng `ui/vpad_assets` 快照，源自 EasyCon `VPad/Resources` | Joy-Con 状态浮窗素材，GPL-3.0；文件保留原样 |
| auto-bdsp-rng controller overlay | `ui/controller_overlay.py` 的绘制坐标、图层顺序及 SwitchHat 枚举 | `JoyConGraphic.tsx` 将 100×100 绘制移植为 SVG，并改进控件描边和缩放。`JoyCon-transparent.png` 按原版去白底，并消除外沿抗锯齿像素的白色杂边；生成脚本为 `tools/prepare-vpad-assets.py`，原素材另行保留；GPL-3.0 |
| auto-bdsp-rng controller background | 用户提供的 auto-bdsp-rng `ui/controller_bg.png` | 图形化按键映射窗口背景，随参考项目 GPL-3.0 条款使用 |
| Auto Poke RNG dark controller background | 由上述 `controller_bg.png` 转换为当前深色主题的派生素材 | 仅调整背景与轮廓颜色，保留原版几何布局；随参考项目 GPL-3.0 条款使用 |
| frlg-auto-rng | `easycon/native` 提交 `4d2b7b50d64e83a3ae35456c29b6bf6f7fd6ee32`；planner 计算快照提交 `5a5383ff226059cbf85f0b531c9de283f7b76c45`；设置菜单行为核对至 `592f9926a91d731889d8155e8a2adb0810891066` | 原有解释器、编译校验、图像标签匹配和 FRLG planner 算法/只读搜索数据按快照内置；设置菜单相关覆盖按最新参考同步；逐文件 SHA-256 见 `python/frlg-runtime-manifest.json` 与 `python/frlg-planner-manifest.json`。运行时不依赖 `frlg-auto-rng` 兄弟目录 |
| auto-bdsp-rng / frlg-auto-rng Capture Broker | 用户提供的现有实现 | 单采集所有者、共享帧、MSMF transforms workaround、DirectShow 设置顺序、首帧/断流超时的行为参考 |
| Windows SDK | 系统依赖 | MF/DirectShow 设备枚举、COM、命名共享内存/互斥量、串口、父进程句柄 |
| [Project_Xs](https://github.com/Lincoln-LM/Project_Xs/tree/5439cec701e96280981a1fa6664cd8d0e885d514) | 固定 5439cec，MIT；原文件 SHA 在 `third_party/Project_Xs/manifest.json` | `blink_recovery.cpp`/`blink_timing.cpp` 移植观测恢复/首项搜索及原时间线规则；RNG 直接复用 PokeFinder、图像直接用 OpenCV；90 项含完整帧事件回放精确验证，Release 附 MIT 许可 |
| [PokeFinder](https://github.com/Admiral-Fish/PokeFinder/tree/2d5c6afed9240f2bdb98634b5b8b1fab352aefa5) | 4.3.2，GPL-3.0-or-later；55 项源文件和资源，逐项 SHA 见 `third_party/PokeFinder/manifest.json` | 直接编译 BDSP 生成器、IVChecker 及 FRLG LCRNG/LCRNGReverse；FRLG 项目层负责旧筛选/枚举/顺序兼容，未修改上游 RNG 原文件 |
| 冻结 FRLG 原生数据 | 本应用基线 `3f2916c806a031de94b1380cac6dbbd9747fb6c1`，继承既有 FRLG/PokeFinder/Ten Lines 来源和 GPL 许可 | `assets/frlg/manifest.json` 固定 JSON 及四份原始 Seed 二进制；`tools/export-frlg-native-data.py` 仅为开发期导入工具，普通构建/原生运行不使用 Python |
| [auto-bdsp-rng](https://github.com/XiaoyuBook/auto-bdsp-rng) 自动流程 | `494793ed467cd1a2ef376d5886d0add5924b620f`，GPL-3.0 | 定点/TID 状态机、delay 策略、OCR 规则、脚本与测试；固定快照、LICENSE 和逐文件 SHA-256 见 `third_party/bdsp-automation-reference/`。业务包迁入 `runtime/python/auto_bdsp_rng/`，Electron/React 接口重新适配，OCR 使用现有 PP-OCRv6 服务，未引入 Qt 界面或第二个硬件所有者 |

FRLG 本地执行覆盖另包含 `tools/frlg-runtime-patches/blackout-r-nx2-early-press.patch`：2026-10-03 经模式 8 实机反馈确认，Switch 2 Blackout R 提前 1000ms，并补回保持时间，保留松开和总 Seed 等待时点。此项是本项目维护的时序调整，不应标成上游原样代码；生成器和补丁指纹记录在 `python/frlg-runtime-manifest.json`，适用范围及后续同步要求见 [执行接入文档](../docs/FRLG_EXECUTION_PARITY.md#switch-2-blackout-r-本地时序修复2026-10-03)。

火叶音频判闪实验的两份 WAV 由用户于 2026-10-03 提供，保存在 `assets/frlg-audio/`；原始版含背景音乐，背景抑制版是处理实验，不是上游项目的纯净音效资源。具体用途、采样窗口和实验边界见 [音频采集文档](../docs/AUDIO_CAPTURE.md#火叶普通野生音频判闪实验2026-10-03)。

运行时新增适配代码及 EasyCon 派生部分按 GPL-3.0 提供，完整文本见 `LICENSE.GPL-3.0.txt`。第三方组件保留各自版权和许可证；发布二进制时需携带对应许可证与源代码信息。原有前端整体许可证由项目另行确定，不通过本文件改写。

源码快照无需旧项目在部署机器上存在。没有把本机另一个开发中的 SDK 当作已发布依赖。OpenCV 和头文件的下载 URL、校验值固定在构建脚本/CMake 中；Python 图像依赖固定在 requirements.txt。
