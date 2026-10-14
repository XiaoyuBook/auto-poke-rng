# BDSP 完整自动化流程迁移（进行中）

冻结源：`3f2916c806a031de94b1380cac6dbbd9747fb6c1`。本阶段目标是完整TID及定点/御三家生命周期，校准和工具子阶段完成不代表本阶段完成。

## 模块复用与事前契约

| 模块 | 已核实复用来源 | 必要适配/分发 |
| --- | --- | --- |
| 自动捕获、恢复/校正 | 已有OpenCV4.12、PKFRAME1 SharedFrameReader、BlinkDetector、PokeFinder4.3.2 BlinkRng/跳步、Project_Xs5439cec兼容恢复；版本/许可见CPP_MIGRATION_CONTRACT | 只迁移原Session的预热丢弃、窗口扩张、保活事件、Seed字段与生命周期；不重写图像算子/恢复算法，无新DLL |
| TID计数器与候选 | 原样PokeFinder IDGenerator8/IDFilter和已校验BlinkRng | 复用同一Xorshift原语，增加持续计数状态与诊断；不以每次重新搜索替代等待计时 |
| TID/定点状态机、御三家流程 | 固定旧应用与已核实上游测试资产 | 专有阶段/脚本参数/日志/控制协议，必须自行适配；保留旧重试、停止与错误行为 |
| OCR/计时/脚本/设备 | 已完成的官方ORT、OpenCV、bdsp_dialog、ECS和硬件隔离服务 | 用既有服务边界，不添加隐藏Python或不完整成功分支 |

## 测试矩阵

| 标识 | 输入/旧行为与比较 | 入口 | 状态 |
| --- | --- | --- | --- |
| C12/D09 自动捕获 | 固定眼睛PNG/完整帧序列、初次/TID/校正/过场、早期眨眼丢弃、窗口扩张、帧间断/尺寸变化/取消；全部事件及Seed精确，仅固定UUID，时钟注入不忽略 | `tools/freeze-bdsp-capture.py`；`npm run test:bdsp:capture:cpp` | 31项精确通过（含父测试32/32）；TID生产接入，玩家自动定点入口待接 |
| D10 TID完整状态机 | 固定Seed、默认真实ID生成器、虚拟时间/脚本/捕获服务，正常/空结果/多轮/错误/取消/延迟和迟到tick；日志/进度/所有调用与终态精确 | `tools/freeze-bdsp-tid.py`；`npm run test:bdsp:tid:cpp` | 73轨迹通过，正式kind:tid固定原生 |
| D10/E13/G12 完整TID宿主/页面 | 6个完整旧Session，真实31,534帧匹配及恢复/候选/等待/取名；React实际开始/停止、原生ECS/模拟串口、真共享内存、隔离目录 | `tools/freeze-bdsp-tid-host.py`；同D10；`npm run test:bdsp:tid:electron` | 全链成功/两处脚本失败精确；页面启停/持键释放/断连重启与spawn/DLL审计通过；实机未验证 |
| D11 定点/御三家完整状态机 | 冻结旧服务轨迹，搜索/校正/过场/撞闪/反查/循环及退出释放 | 待加入重复执行入口 | 待实现 |

全部模拟仅用于确定性兼容验证；真实Switch/采集卡/串口/长时序仍未验证。不得用虚拟时钟或替换服务的测试声称完整实机通过。生产切换需要另验证正式Electron调用链、无Python独立目录和取消后的资源释放。

捕获采集器初稿把未配置的cancel_stage与没有stage的事件都视为None，误取消正常场景。在任何C++比较之前修正采集条件，并加入“正常场景必须成功”的独立断言后重新运行旧实现；初稿保留于`node_modules/.tmp/cpp-migration/bdsp-capture-harness-before.zip`。其后冻结工具会逐项确认既有黄金没有改变。`player/elapsed-half`输入增加1.5秒解算耗时，并不声称最终差值恰好为半整数。

TID轨迹的默认搜索直接调用冻结ID生成器；显式search_batches仅用于空结果、重试等服务边界。反查阶段是旧Runner已有但当前生产正常取名链路不进入的分支，通过明确set_phase动作验证，不能说正常取名后会自动反查。所有日志、进度字段、时钟、等待诊断、sleep参数、请求、完整候选与最终counter状态精确比较，无时间容差；随机种子731。冻结ZIP616,675 bytes。

## TID实现与已验证边界

`bdsp_capture.cpp`复用已校验的BlinkDetector/recover_blink，`bdsp_munchlax.cpp`统一预览与实时等待的计数器，`bdsp_tid.cpp`适配旧状态机。`automation_host.cpp`保留JSONL请求/停止，Electron负责原有控制权/脚本服务；没有新增DLL或推理引擎。`kind:tid`固定使用C++，原生EXE缺失时失败，完整定点/御三家仍明确走旧路径，尚未宣称整个生产系统无Python。

使用[冻结CPython3.12.10官方时钟源码](https://github.com/python/cpython/blob/v3.12.10/Python/pytime.c)核实`GetTickCount64`和`GetSystemTimeAsFileTime`及纳秒→double转换；QPC帧时间保持原边界。状态修改集中在工作线程，读管道线程只提交取消原因/标记并唤醒请求与sleep，首次停止原因不被重复消息覆盖。

31捕获场景ZIP3,715,492 bytes，6完整宿主ZIP32,962 bytes。完整宿主测试使用同一生产Session，只注入帧读取、clock、UUID，真实PNG匹配/恢复/ID生成/等待及所有输出不替换；正常单条4,756事件。测试EXE不进入生产分发，正式EXE不接收测试注入参数。

真实React测试在中文空格独立目录、System32-only PATH和无效Python路径下执行。完整成功用同一Session测试EXE的固定相机/时钟，真实ECS脚本与mock串口；生产EXE另验证PKFRAME1采集/停止/断连。取名脚本按住B后停止，只剩中性报告，无后续X；终态控制器租约可重新获取。断连后重连再次完成。测试最初在重连后点击尚disabled的开始按钮，改为等待按钮启用和设备connected后操作，没有改变产品行为或断言。

正式客户端先复现仍启动Python；切换后通过捕获、错误重试/缩放OCR、迟到回复、立即/重复停止、EOF/坏JSON/异常退出恢复、缺EXE不回退。复查补充了`command`优先于`kind`的两项冻结回归：修复前被新TID入口错误分派并报缺parameters，现保持旧工具命令优先；原532项工具黄金中旧530项不变。

## 同机测量（2026-10-14）

命令：`npm run benchmark:bdsp:tid:cpp`。i7-11800H / Windows 11，旧/新交替三轮新进程，同一固定31,534帧及虚拟游戏时间，脚本回复为null；从进程启动到完整done解析计实际墙钟时间。全部输出先与旧黄金精确比较。包含初始化、帧匹配/恢复、搜索、等待算术、JSONL；不包含游戏实际等待或设备动作，不代表实机速度或最终应用。OS缓存未控制，一次性工作流无热进程模式。

| 输入 | Python总耗时ms（三轮） | C++总耗时ms（三轮） | 中位数减少 |
| --- | --- | --- | --- |
| 测种脚本→捕获→等待3Adv→取名 | 2362.317 / 1919.069 / 2030.005 | 836.993 / 797.407 / 984.543 | 58.8% |
| 目标0Adv，无等待 | 1894.064 / 1894.726 / 1929.778 | 760.609 / 758.996 / 809.896 | 59.9% |

以上为原始JSON校对值，纠正进度消息中误抄的中位数范围。生产EXE **4,434,944 bytes**、OpenCV **64,217,088 bytes**，子集合计 **68,652,032 bytes**；不含Electron、OCR模型/ORT、脚本包，不是最终Release分发体积。复用许可/发布要求沿用`CPP_MIGRATION_CONTRACT.md`，无新增依赖成本。

最终TID套件93/93，捕获/工具/TID合并659/659、相邻472/472、adapters67 Node+24 Python、旧TID/ID23/23，全量Release/前端构建/9 CTest通过，0跳过。日志、原始性能与隔离报告：`node_modules/.tmp/cpp-migration/bdsp-tid-*`；页面报告/截图`bdsp-tid-electron/`。后续继续D11、并发判闪/反查、生产Python资源及setup清理、最终Windows分发/全应用无Python审计。真实Switch、采集卡/串口拔插、真实OCR准确率与长时序均未验证。
