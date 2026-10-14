# Windows x64 分发与迁移验收

2026-10-14：FRLG/BDSP计算、OCR/图像/眨眼、EasyCon兼容脚本/全部EXTERN、自动流程和生成器的生产入口均已切换C++。完整目标尚未全部验收：实机、真实录制识别率和长期时序仍未验证。各阶段冻结基线、比较规则与提交见 [进度](CPP_MIGRATION_PROGRESS.md) 和 [测试矩阵/模块复用表](CPP_MIGRATION_CONTRACT.md)。

main整合说明：随后按用户要求整合`f664079`之前的两项御三家修复，保留50ms点击及800ms/100ms松开等待、内置反查0.0.5，并同步C++确认脚本。下文`baf28b4`的ZIP及测量均是整合前的历史交付，不包含这些更新；验证main请使用当前源码，或重新执行`npm run package:win`。整合回归与黄金来源见进度中的“整合 main 的既有御三家修复”；实机验收仍暂停并交由用户完成。

## 构建与交付

Windows x64、Node22.12+、VS2022 C++/Windows SDK/CMake3.24+：

```powershell
npm ci
npm run package:win
npm run audit:release
```

`package:win`先构建原生Release和React，再使用官方Packager20.3.0与锁定Electron44.4.3生成新目录；从不覆盖旧发布或用户artifacts。`release/latest.json`记录本次应用目录、ZIP、源提交、SHA256及实际字节数。解压应用ZIP后双击`Auto Poke RNG.exe`。无需部署Node/Python、开发`.deps`或兄弟项目；默认仅显示真实硬件。便携ZIP尚未签名，不是安装器。

应用资源白名单：`electron`、前端`dist`、脚本仓库目录/内置御三家ECS、BDSP/延迟JSON、运行Node模块`ws`与`fflate`。原生EXE、OpenCV、ORT及provider、三个模型、FRLG数据和两WAV位于`resources/runtime`。没有测试EXE、Python脚本/包/解释器或开发SDK。历史`python_*.json`名称和生成脚本注释属于既有工程格式，保留读取/快照兼容，不执行Python。

保持物理文件布局（`asar:false`），C++可读取内置ECS的实际路径。VC143 CRT从Visual Studio正式`VC/Redist/MSVC/<version>/x64/Microsoft.VC143.CRT`复制到Electron及native EXE旁，`build.json`记录版本，清单固定每文件SHA。不从System32借用VC库；Windows API set、UCRT、`msvcp_win.dll`等系统组件仍由Windows提供。

`resources/licenses`包括OpenCV及其SDK依赖许可、PokeFinder、原生GPL、nlohmann/json、cpp-httplib及前端/Node依赖；原native目录继续包含ORT notices、RapidOCR/Clipper/Boost/RapidFuzz/Project_Xs许可，Electron带官方LICENSE/Chromium notices。官方版本/URL/构建校验见`runtime/THIRD_PARTY.md`及构建脚本。干净提交构建同时输出对应源码ZIP，包含项目源文件、固定上游快照、资源/模型清单及构建脚本；开发参考Python只存在于源码包，不存在于可执行应用ZIP。`dirty:true`审查构建不提供冒充同版本的源码ZIP，应提交后重建。

使用成熟组件的决定：Packager提供Electron布局/下载与Windows资源处理，fflate提供ZIP，Acorn解析实际require闭包，VS dumpbin解析PE依赖，Playwright提供Electron/页面测试；本项目只编写资源清单、审计规则和业务测试，未另造打包器、PE解析器或CDP客户端。

## 可重复成品验证

```powershell
# 正式0.0.2包SHA：ac6bc78c30e5f302121ce0619d87294007be21cc9f4cf9576b65879b2ffb65f8
# 默认读取 ../auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip；可显式指定：
$env:FRLG_SCRIPT_PACKAGE='D:/path/to/frlg-automation/0.0.2.zip'
npm run test:production
npm run test:release
# 也可检查历史产物：
node tools/audit-release.cjs 'D:/path/to/Auto Poke RNG-win32-x64'
node tests/release-electron.cjs 'D:/path/to/Auto Poke RNG-win32-x64'
```

测试驱动需要开发Node/Playwright及冻结样本；成品不需要它们。测试先校验复制品每个SHA，再将实际分发EXE放到系统临时中文/空格路径，隔离APPDATA/LOCALAPPDATA/userData/CWD、清除运行库覆盖变量、PATH仅留System32、Python指向不存在位置。通过实际main、React、preload和IPC执行主要功能；测试观察器通过Playwright注入，只记录真实子进程/协议及持有真实客户端用于检查租约，不替换业务或硬件服务。采集卡/音频/串口仅通过已有测试开关使用synthetic/mock；不会触碰用户正常配置和Python安装。

- 已冻结的完整FRLG formal/timeline搜索响应、BDSP PokeFinder已知Seed；全部formal/timeline生成文件按原字节或既定JSON路径归一化比较。
- 旧日文图片的实际ORT文字/置信度和图像标签坐标/分数；ECS旧语料的32位回绕、负除/模、Unicode/按键，完整结束与按住B取消后无X、neutral报告和重新获得租约。
- 真正的video/audio/controller/rng/ocr/image/script/blink/automation/keyboard角色；共享帧预览、眨眼取消、BDSP TID/定点捕获及停止；原生键盘仅映射F24，不注入真实按键。
- 实际React FRLG搜索→生成→运行→停止，完整1154标签的原用户脚本包；保存配置/脚本并重启校验。
- 每次spawn必须是包内EXE；stdout逐行均为JSON；已加载非系统DLL来自包内，VC/ORT/OpenCV不得来自开发目录。短命进程退出则记录退出证据，不能伪称读取了其模块。
- 在自己的复制品中暂时移走模型/EXE，验证失败且不回退到开发机Python或源码；测试结束恢复自己的文件。

结果、截图、进程/模块审计位于该发布目录旁`verification-*`，失败保留隔离目录便于检查，成功只清理本次临时目录。不要与其他采集测试同时运行；synthetic也使用实际跨进程采集互斥量。`test:release`是可重复受控环境验证，不等同于在干净虚拟机或真实Switch上完成全流程。

## 实测与结果

首个review分发：706文件、31个x64 EXE/DLL；目录514,638,304 bytes、ZIP226,481,651 bytes。后续已提交分发及最终测试结果记录在本节续项与`release/latest.json`，不能把review数字自动当作最终包。

| review包构成 | 字节 |
| --- | ---: |
| Electron及根目录CRT | 387,180,414 |
| React/应用JS/两个Node运行模块 | 6,363,113 |
| C++ EXE/DLL/CRT/数据/原生许可 | 88,829,207 |
| OCR模型与清单 | 31,751,677 |
| 其他第三方许可 | 513,893 |

同机同输入已有性能证据（i7-11800H / Windows11；含义/原始三轮见各专文）：FRLG慢搜索热请求Python约7.05–7.07s/C++约74.6–75.5ms；OCR收益主要在启动，热推理接近；完整BDSP固定帧/虚拟时钟会话中位数减少74.0%/74.4%；孵蛋反查401×401扫描约减少82%。这些是计算/宿主墙钟，不代表游戏实际等待或设备时序提速。

必须同时报告退化：完整FRLG工程热生成Python约341–422ms/C++约1511–1595ms，慢约3.7–4.5倍；保持旧生成语义，本轮不做无关性能重构。尚无旧版完整Electron分发实测，不声称完整包缩小了多少。最终阶段复测如下，保留阶段原数据。

2026-10-14 18:39–18:41 最终实现复测（同一i7-11800H/Windows 11、串行运行、结果先精确校对）。每行前三次为“新进程首请求 / 热请求1 / 热请求2”，单位ms；生成器首请求包含启动、搜索及prepare，热请求仅prepare。未清理OS文件缓存，不把单次冷进程测量视为冷磁盘性能：

| 输入 | Python ms | C++ ms |
| --- | --- | --- |
| FRLG 大嘴蝠黄金搜索 | 590.700 / 13.047 / 13.480 | 112.316 / 0.725 / 0.748 |
| FRLG 大嘴蝠慢搜索 | 8354.324 / 7538.172 / 7806.794 | 175.710 / 82.879 / 83.134 |
| FRLG 御三家黄金搜索 | 512.642 / 6.315 / 4.674 | 99.413 / 0.861 / 0.585 |
| FRLG 正式工程生成 | 1267.571 / 460.952 / 446.855 | 1970.143 / 1768.103 / 1920.139 |
| FRLG 时间轴工程生成 | 1217.957 / 450.757 / 490.811 | 1931.173 / 1806.759 / 1839.985 |
| 中文OCR | 3119.552 / 177.066 / 173.816 | 592.146 / 168.788 / 173.874 |
| 日文小字OCR | 1776.330 / 74.194 / 68.101 | 473.022 / 65.969 / 59.669 |
| 能力值OCR | 1616.756 / 216.247 / 248.376 | 596.267 / 212.401 / 211.962 |

FRLG慢搜索两次热请求均值约加速92.4倍；生成器正式/时间轴热请求均值耗时分别为旧版4.06/3.87倍。后续可单独剖析生成器文本转换/文件操作，本次不改变模板、快照或既有错误语义来追求速度。

BDSP完整定点会话使用同源回放EXE，19,019帧、外部OCR/搜索/脚本响应与时钟固定，交替启动每语言三次。普通未闪Python总耗时3006.149/2575.507/2536.800ms，C++886.556/608.060/680.305ms，中位数2575.507→680.305ms（减少73.6%）；反查扩张Python2661.767/2514.774/2477.325ms，C++629.157/632.523/567.042ms，中位数减少75.0%。分别2,991/3,007事件全精确。回放EXE不分发，数据不代表实机游戏时间。

命令为`benchmark:frlg:cpp`、`benchmark:frlg:generator:cpp`、`benchmark:ocr:cpp`、`benchmark:bdsp:static:cpp`；原始JSON在`node_modules/.tmp/cpp-migration/*performance.json`，最终交付另保存到发布目录`benchmarks/`。更早阶段测量保留在review目录`previous-benchmarks/`，未覆写为更好看的值。

最终回归修复`e130b89`保留脚本视频映射失败的旧WinError诊断：冻结旧宿主新增1项先失败后通过，原黄金不变。修复后611项Node、9项CTest、8项开发Python参考全部通过；分发拒绝回归3/3、脚本仓库42 Node+27 Vitest、原467计算黄金所在的两个旧入口均通过。最终包验收结果见下节，不能将这些结果等同于所有实机验收通过。

## 最终本地交付（2026-10-14 18:48）

成品来自干净提交`baf28b4ee4334d0b5483f93cd49e0c3d224dda09`（`dirty:false`）；后续报告提交只记录验收，不改变该包对应的源码。产物根目录：`release/0.1.0-win-x64-NjDFmD/`。

- 应用：`Auto Poke RNG-win32-x64/Auto Poke RNG.exe`。
- 应用ZIP：`auto-poke-rng-0.1.0-win-x64.zip`，**226,482,469 bytes**（216.0 MiB），SHA256 `67418f74b9a640630a9e39de76538e465ac7b5dc27ef79a03de20f3c87664ab8`。
- 对应源码ZIP：`auto-poke-rng-0.1.0-source.zip`，**60,710,986 bytes**，SHA256 `cabc924efe310fda3084bf02327509120771d5124a2766d9e1cf002bd745a4ec`。1,529个文件与该提交的Git树一致，未包含用户artifacts和三个未跟踪草稿。
- 应用目录：**514,639,375 bytes**（490.8 MiB），706个文件、31个x64 EXE/DLL。使用Windows .NET ZipArchive/SHA256独立读取压缩包，706个条目的尺寸及SHA逐一与已运行目录一致。
- 原生EXE：**4,851,200 bytes**，SHA256 `660fa869fbd01e25c7ae507deca1a3c520d362dd5c087c69f949a0670ac196cb`，与本轮性能复测的EXE一致。

| 最终包构成 | 字节 |
| --- | ---: |
| Electron及根目录CRT | 387,180,414 |
| React/应用JS/两个Node运行模块 | 6,363,098 |
| C++ EXE/DLL/CRT/数据/原生许可 | 88,830,231 |
| OCR模型与清单 | 31,751,677 |
| 其他第三方许可 | 513,955 |

`package:win`、`audit:release`、`test:release`全部成功。成品12组验收、35个子进程、10个原生角色、31次实际DLL模块采样通过；stdout非JSON行0，正常退出时存活子进程0。正式React截图已人工检查，成品测试成功后只清理自己的临时副本。缺模型/EXE负例失败且无Python或开发目录回退。

完整证据：`verification-cbZshU/report.json`、`process-trace.json`、重启/缺资源trace及`frlg-packaged.png`；逐文件/DLL清单`dependency-audit.json`；原始测量`benchmarks/`（此前数据在`previous/`）；命令结果与兼容缺陷修复前后证据`validation-logs/`。应用ZIP不包含这些开发验证文件。早期失败测试的13份Temp副本因清理被自动审批审查拒绝而保留，不影响此成品，报告未删除。

原有3项npm开发依赖告警未升级处理，报告`validation-logs/release-npm-audit.json`；相关concurrently/shell-quote/source-map-js不在Node生产白名单。前端大chunk与部分测试目标未使用ORT的链接提示保持原状态；构建退出码为0。

## 未验证与复现要求

- 真实Switch/目标采集卡/串口固件未接入：以实际游戏起点分别执行FRLG正式/时间轴、BDSP TID/定点/御三家，检查识别结论、完整按键轨迹与游戏结果。记录设备/固件、后端、分辨率/FPS与`logs/runs`；不能用synthetic结果代替。
- 本轮只读设备枚举仅发现Integrated Webcam、DroidCam和两类麦克风；COM5/8/9/20/21均为标准蓝牙串口，没有目标采集卡/已确认的控制器。未打开摄像头或真实串口；证据`final-device-inventory.json`，端口身份另由Windows设备清单核对。
- 硬件异常和长期时序：在持键、OCR、Seed捕获、等待和判闪中分别停止、拔插采集卡/串口、终止子进程，验证终态后释放、无迟到控制，并进行长时间多轮运行。
- 真实录像OCR/眨眼准确率、其他语言与不同缩放尚无覆盖；需要带预期文本/坐标/业务结论的录制样本。现有图片一致性不证明实机识别率。
- 更早历史共同区工程的升级分支缺独立样本；正式0.0.2及冻结变体已覆盖。用户已有存档、脚本与配置应先复制到隔离profile做读写/生成回放，不能覆盖原件验证。
- 前台键盘注入测试因当前桌面会话无法获得前台而未验证；真实hook启动/停止与映射黄金已通过。解锁可交互桌面后运行`node tests/run-electron.cjs controller-keyboard-electron.cjs`。完整`script-editor.cjs`的compact-height断言在新宿主和冻结旧启动器均失败；编译/错误定位专项已通过，该已有UI/环境问题单列保留，未删除或放宽测试。
- 原交付为本地未签名便携产物；随后用户另行授权推送迁移分支与main，源码整合记录见进度。未发布GitHub Release；目标保持未完成，直到必需实机/缺样本验收得到证据。
