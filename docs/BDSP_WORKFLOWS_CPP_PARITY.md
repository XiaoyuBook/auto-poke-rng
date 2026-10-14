# BDSP 完整自动化流程迁移

冻结源：`3f2916c806a031de94b1380cac6dbbd9747fb6c1`。本阶段目标是完整TID及定点/御三家生命周期，校准和工具子阶段完成不代表本阶段完成。

## 模块复用与事前契约

| 模块 | 已核实复用来源 | 必要适配/分发 |
| --- | --- | --- |
| 自动捕获、恢复/校正 | 已有OpenCV4.12、PKFRAME1 SharedFrameReader、BlinkDetector、PokeFinder4.3.2 BlinkRng/跳步、Project_Xs5439cec兼容恢复；版本/许可见CPP_MIGRATION_CONTRACT | 只迁移原Session的预热丢弃、窗口扩张、保活事件、Seed字段与生命周期；不重写图像算子/恢复算法，无新DLL |
| TID计数器与候选 | 原样PokeFinder IDGenerator8/IDFilter和已校验BlinkRng | 复用同一Xorshift原语，增加持续计数状态与诊断；不以每次重新搜索替代等待计时 |
| TID/定点状态机、御三家流程 | 固定旧应用与已核实上游测试资产 | 专有阶段/脚本参数/日志/控制协议，必须自行适配；保留旧重试、停止与错误行为 |
| OCR/计时/脚本/设备 | 已完成的官方ORT、OpenCV、bdsp_dialog、ECS和硬件隔离服务 | 用既有服务边界，不添加隐藏Python或不完整成功分支 |
| 定点参数/决策/计数器 | 已有Boost.Regex/Multiprecision 1.90.0（[官方源码](https://github.com/boostorg/boost/tree/boost-1.90.0)，BSL-1.0）、ECS冻结Unicode表、PokeFinder BlinkRng及现有TimelineClock | 无新增DLL/分发成本；只适配项目参数名/错误/决策规则。共用时间轴调度实现，旧自动流程的初始RNG消耗推迟到时间轴开始；手动眨眼默认行为保持 |
| 御三家接管/后台对白 | 原项目StarterFlow/DialogObserver、已有BlinkTracking/TimelineClock、OpenCV裁剪、C++标准线程/条件变量 | 专有按键/锚点/代次丢弃适配；关闭不阻塞关键按键，宿主取消挂起请求后回收线程，无新增DLL |
| 反查个性/判闪 | 原样[PokeFinder 4.3.2 State::updateStats](https://github.com/Admiral-Fish/PokeFinder/blob/v4.3.2/Core/Parents/States/State.cpp)（GPL-3.0-or-later）、现有OCR中文表、bdsp_dialog | 个性同分/EC规则由成熟实现计算，项目中文映射/候选过滤及JSONL事件自行适配；判闪复用已有关键词计时，分发与既有PokeFinder许可一致 |

## 测试矩阵

| 标识 | 输入/旧行为与比较 | 入口 | 状态 |
| --- | --- | --- | --- |
| C12/D09 自动捕获 | 固定眼睛PNG/完整帧序列、初次/TID/校正/过场、早期眨眼丢弃、窗口扩张、帧间断/尺寸变化/取消；全部事件及Seed精确，仅固定UUID，时钟注入不忽略 | `tools/freeze-bdsp-capture.py`；`npm run test:bdsp:capture:cpp` | 31项精确通过（含父测试32/32）；TID生产接入，玩家自动定点入口待接 |
| D10 TID完整状态机 | 固定Seed、默认真实ID生成器、虚拟时间/脚本/捕获服务，正常/空结果/多轮/错误/取消/延迟和迟到tick；日志/进度/所有调用与终态精确 | `tools/freeze-bdsp-tid.py`；`npm run test:bdsp:tid:cpp` | 73轨迹通过，正式kind:tid固定原生 |
| D10/E13/G12 完整TID宿主/页面 | 6个完整旧Session，真实31,534帧匹配及恢复/候选/等待/取名；React实际开始/停止、原生ECS/模拟串口、真共享内存、隔离目录 | `tools/freeze-bdsp-tid-host.py`；同D10；`npm run test:bdsp:tid:electron` | 全链成功/两处脚本失败精确；页面启停/持键释放/断连重启与spawn/DLL审计通过；实机未验证 |
| D11 定点/御三家完整状态机 | 149冻结旧服务轨迹，搜索/校正/过场/撞闪/反查/循环、超大脚本参数及退出释放 | `tools/freeze-bdsp-static.py`；`npm run test:bdsp:static:cpp` | Runner150/150、完整Session19/19、正式客户端12/12通过；已切C++ |
| B15/D11a 定点脚本与时序决策 | 冻结Git原脚本包、Unicode空白/数字/换行、重复声明、缺失参数、固定种子731、INT32/INT64/80位边界、线性/时间轴逐事件及取消；文本/错误/全部时钟double/内部RNG与队列精确 | `tools/freeze-bdsp-static-core.py`；`npm run test:bdsp:static-core:cpp` | 1,198有效行为+3采集器证据，含父测试1,202/1,202通过；生产已接 |
| D11b 御三家接管/观察器 | 50项旧测试真实执行（29流程、12文字、9裁剪），13观察器代次轨迹；全部事件/按键/时钟/像素精确，真实线程另验证慢OCR、关闭、暂停恢复 | `tools/freeze-bdsp-starter.py`、`tools/freeze-bdsp-observer.py`；`npm run test:bdsp:starter:cpp` | 流程51/51、观察器15/15、真实Session接管5/5通过 |
| D11c 反查服务 | 2,072冻结Session.reverse/个性项、完整候选顺序/重复、三次扩张、个性平手/EC边界、delay过滤、错误/取消；所有请求/日志/history精确 | `tools/freeze-bdsp-reverse.py`；`npm run test:bdsp:reverse:cpp` | 2,073/2,073通过，原生生产已接 |
| D11d 并发判闪 | 48冻结Session.monitor_shiny，脚本结束/错误、游走事件匹配、关键词超时/确定非闪停止脚本/300秒失败；受控服务调度先固定顺序，再补真实线程生命周期 | `tools/freeze-bdsp-shiny.py`；`npm run test:bdsp:shiny:cpp` | 50/50通过；包含旧采集器证据；原生生产已接 |
| E14/G13 定点实际页面 | 原生PokeFinder11候选、真实ORT两图片旧黄金、ECS/mock控制器、完整Session；生产PKFRAME1停止/断开重连、持B取消不发X与租约释放 | `npm run test:bdsp:static:electron` | 通过；成功固定相机/时钟，实机与最终包未验证 |

B15/D11a已在C++比较前冻结1,149用例（53,288 bytes）；原有脚本/Runner测试146/146。测试唯一结构归一化是把时间轴heap底层数组按完整(time,type,sequence)排序后比较：两种标准库的heap存储形状不是行为契约，所有排队事件、顺序号、时刻及RNG字保持精确；原始黄金heap数组未修改。超出JS精确范围的整数用显式十进制标签比较，不转成double。

首次采集器保留队列引用到序列化时，旧1,149项均保留且重采确认不变；新增46条`immediate/*`深拷贝每步队列，现1,195项ZIP69,839 bytes。C++测试适配旧延迟序列化表示，额外即时快照比较实际逐步状态，未修改原黄金或放宽数值。共用TimelineClock添加事件序号、可选推迟初始RNG消费，既有手动Blink默认语义不变。

完整Runner冻结139轨迹ZIP63,735 bytes，测试由同一生产候选类执行，搜索/捕获/判闪/御三家/设备为明确服务输入。全progress/history/log/服务调用/终态精确；debug固定12:34:56，纯数值时钟不归一化。`stop/reached-*`明确断言到达停止阶段；早期未到达的过滤条件样本继续保留。随机0/8原实现40步仍在撞闪/等待间往返，按原轨迹比较，不能声称正常完成。动态调整消息说等待1帧但代码无sleep，保持并记录为旧缺陷。

全部模拟仅用于确定性兼容验证；真实Switch/采集卡/串口/长时序仍未验证。不得用虚拟时钟或替换服务的测试声称完整实机通过。生产切换需要另验证正式Electron调用链、无Python独立目录和取消后的资源释放。

判闪初采`bdsp-shiny-reference.zip`的48项原始记录保持不变：采集器只patch了宿主time.monotonic，未覆盖关键词函数在导入时绑定的默认参数，混用两个时钟。最小证据为normal-non-shiny在虚拟sleep(.1)后记录interval=0；该环境不能作为统一虚拟时钟的验收基线。修正采集器仅显式传入原函数已有monotonic边界，另存`bdsp-shiny-clock-reference.zip`，测试逐项核对初采的所有输入仍被覆盖，旧文件不改不删。计时算法/错误/事件函数仍执行冻结旧代码；全部输出精确比较，不引入容差或产品语义变更。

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

## 定点阶段最终验证与测量

生产`kind:static`现统一使用C++ Session，复用已验证的脚本/硬件/OCR/RNG服务。18完整冻结宿主逐项比较全部2,991或更多事件、帧读取/关闭、时钟和sleep；反查OCR或保存失败后继续完成是旧行为，保留原诊断。真实线程验证暂停/恢复、过时代次、挂起请求取消/EOF/非法输入/进程退出和迟到回复。所有后台任务在发布done前回收。御三家按键关键路径关闭观察器但不等待慢OCR，宿主收尾取消请求后join。

边界增量10条Runner黄金先复现超大正负`_闪帧`溢出/截断，Boost任意精度修复，原139项不变。时间轴新增3条真实旧数值输入精确通过。采集器重复复制已编码大整数时错误传入dict，产生另3条`immediate/timeline/wide-*`错误证据：原文件不改，测试验证完整错误状态及输入与数值原件一致，原生结果比较实际旧数值原件。它们是采集证据而不是额外产品边界，不能按dict错误修改生产行为。ZIP现70,298/65,400 bytes；整数比较从未转double或放宽容差。

最后组合回归其余2,929项通过，核心采集证据路由修正后单独1,202/1,202通过，共4,131项；9 CTest、282 Vitest、67 Node+24 Python适配器、Release及实际页面通过。测试配置修正仅补齐页面保存的expectedId、使用实际flow-card选择器；后台测试仅在对白阶段安排真实线程运行时间，没有改按键或识别期望。

`npm run benchmark:bdsp:static:cpp`在同一i7-11800H/Windows 11上交替新进程三轮，每轮全部协议事件与冻结旧Session精确核对。19,019张真实OpenCV帧、虚拟时钟、固定脚本调度与外部搜索/OCR答案；包含启动、检测恢复、状态机/等待计算、判闪/反查和JSONL，不代表游戏时长、真实识别或设备收益。OS缓存不控制，一次性会话无持久热进程模式。

| 输入 | Python墙钟ms（三轮） | C++墙钟ms（三轮） | 中位数减少 |
| --- | --- | --- | --- |
| 正常非闪 | 2358.147 / 2484.577 / 2426.077 | 630.342 / 661.745 / 541.409 | 74.0% |
| 非闪后反查扩张 | 2345.068 / 2297.757 / 2655.618 | 560.857 / 692.858 / 600.398 | 74.4% |

当前生产EXE4,850,176 bytes，OpenCV64,217,088 bytes，worker子集69,067,264 bytes；ORT16,462,648 bytes、provider21,816 bytes。不含Electron/模型等完整体积，最终发布待下一阶段。原始测量`node_modules/.tmp/cpp-migration/bdsp-static-performance.json`，隔离/页面/并发报告同目录。真实Switch/采集卡/串口/OCR准确率与长时序仍未验证。
