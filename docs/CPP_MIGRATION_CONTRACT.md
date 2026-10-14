# C++ 迁移契约与测试矩阵

基线：`3f2916c806a031de94b1380cac6dbbd9747fb6c1`。所有“待验证”均不是通过。保持 Electron/React/TypeScript 及既有设备隔离，生产路径不得嵌入 CPython、调用解释器、携带 Python 包或静默回退。

## 模块复用表

| 旧实现/职责 | 采用来源、版本与地址 | 兼容性、许可证/分发及成本 | 项目专用部分/状态 |
| --- | --- | --- | --- |
| BDSP对白计时/缩放恢复/校准宿主 | 现有ECS Unicode、OpenCV4.12、官方Win32 Base64/GetTickCount64、CPython3.12.10时钟语义与固定旧应用；详见BDSP_SERVICES_CPP_PARITY.md | 沿用已分发组件/标准库，无新增DLL；共享帧与独立ORT服务不变 | 项目关键词/两阶段事件/超时/取消/请求适配；校准正式C++，缩放核心已验证待完整自动状态机接入 |
| BDSP `delay_strategy.py`、`gen8_id`、TID预览 | 既有[Boost.Multiprecision 1.90.0 cpp_rational](https://www.boost.org/doc/libs/1_90_0/libs/multiprecision/doc/html/boost_multiprecision/tut/rational/cpp_rational.html)、[PokeFinder 4.3.2 IDGenerator8](https://github.com/Admiral-Fish/PokeFinder/blob/2d5c6afed9240f2bdb98634b5b8b1fab352aefa5/Core/Gen8/Generators/IDGenerator8.cpp)/IDFilter/RNGList/Xorshift | 沿用BSL/GPL许可；新增9原样上游文件，旧55份SHA不变，无新DLL；既有C++23算法子目标 | 项目每轮权重/平手/窗口/诊断/时间规则；530旧命令精确，正式delay-estimate/tid-preview已切C++。完整自动状态机继续迁移，见BDSP_UTILITIES_CPP_PARITY.md |
| `frlg_audio_diagnostic.py`及`clients/audio.py`：只记录日志的遭遇音频实验、只读PCM消费者 | 既有[OpenCV 4.12 DFT](https://docs.opencv.org/4.12.0/d2/de8/group__core__array.html)、[Windows MMIO](https://learn.microsoft.com/windows/win32/multimedia/multimedia-file-i-o)、[cpp-httplib 0.20.1](https://github.com/yhirose/cpp-httplib/tree/v0.20.1)、标准线程/RAII；既有两份WAV | OpenCV Apache-2.0/httplib MIT；winmm为Windows系统DLL，无新第三方运行包；参考音效来源见assets/frlg-audio/README.md | 仅适配冻结重采样/谱指纹/相关/0.85阈值、源代码采样门、批协议与后台队列；71固定用例/8轨迹及25读取会话通过，正式宿主已接入。仍只记录日志，不决定抓捕/停止；实机阈值未验证 |
| `frlg_egg_reverse_runtime.py`：孵蛋Held/Pickup反查与遗传会话 | 既有[PokeFinder 4.3.2 LCRNG](https://github.com/Admiral-Fish/PokeFinder/blob/2d5c6afed9240f2bdb98634b5b8b1fab352aefa5/Core/RNG/LCRNG.hpp)、已验证性别表/Unicode解析；核对同提交`Core/Gen3/Generators/EggGenerator3.cpp` | 既有GPL/Boost许可，无新DLL；上游按Held排序且avoid移动到size，冻结旧Python按Pickup排序且只移动到size−1，不能直接替换整个生成器 | 只适配旧扫描/遗传/筛选/保存顺序、初始化错误与会话状态；非法IV范围误写`观察已设置`的旧缺陷先保留。271会话/9宿主脚本通过，正式入口已接入 |
| `frlg_bingo_runtime.py`：计数格、显示文本、TV归一和稳定簇 | 既有nlohmann/json、Boost.Multiprecision 1.90.0、标准容器；冻结FRLG显示逻辑与原ECS测试 | 无新依赖；该逻辑为项目专用状态/格式，没有可直接替代的上游原生模块 | 全部32回调、30连续会话/2,848调用、GUI事件/独立文本及完整状态通过；修正生产绑定、辅助回调及整数边界，保留±4格与死区规则 |
| `frlg_vote_runtime.py`：投票、校准和跨轮共同区 | 已验证的计算/Seed回调、Boost.Multiprecision 1.90.0与标准容器/稳定排序；项目冻结源码 `3f2916c` | 沿用既有GPL/BSL，无新增DLL；通用舍入/MSE直接调用现有计算实现 | 项目窗口、首项平手、状态重置及负索引兼容；33连续会话/7,145调用/完整终态、4旧宿主脚本通过。VoteSession供主反查共享，不另建投票历史 |
| `frlg_main_reverse_runtime.py`与`frlg_candidate_refinement.py`：主扫描/候选选择/细分 | 直接复用上列PokeFinder LCRNG/跳步、已验证VoteSession与36计算回调；原项目没有可直接替代本地细分策略的C++组件 | 无新增依赖；保留原GPL/BSL分发与来源，冻结旧调用/生成脚本轨迹 | 原生状态桥、扫描顺序、收集/排序及既有细分策略已接生产；108会话/7宿主脚本全精确，详见FRLG_MAIN_REVERSE_CPP_PARITY.md |
| `frlg_flow_runtime.py`：支持判断与孵蛋Seed等待 | 已验证的生成项目Seed/Catalog/HEX查表；Boost.Multiprecision 1.90.0、既有冻结FRLG源 | 沿用GPL/Boost许可，无新依赖；表已125,027次差分，无需另建数据或搜索算法 | 首项Seed、机型偏移/索引校准/日志为专用算式；5,832调用+9缺表+3宿主脚本精确通过，正式宿主按sidecar接入 |
| `frlg_ocr_names.py`：编辑距离、候选排名和遇敌范围会话 | [RapidFuzz C++ 3.3.4](https://github.com/rapidfuzz/rapidfuzz-cpp/tree/v3.3.4)、[官方接口](https://rapidfuzz.github.io/rapidfuzz-cpp)；已有生成项目查表/Unicode能力 | MIT、header-only，无新DLL；固定官方ZIP SHA256 `b6bf06f5787af4f20c2d9eee5adfe7dbe8034260dd65f4fd9568e87ca245ede9`，发布附许可 | 标准单位权重Levenshtein；项目分数/剪枝/稳定排序/别名及整表范围为必要适配。25,997冻结调用、29快照与8旧宿主脚本精确通过，正式ScriptRunner已接入 |
| `tenlines.py`：LCRNG、IV 恢复、定点/野生/游走搜索 | [PokeFinder 4.3.2](https://github.com/Admiral-Fish/PokeFinder/tree/2d5c6afed9240f2bdb98634b5b8b1fab352aefa5)，沿用当前 pin | GPL-3.0-or-later，随产物附许可/对应源码；纯 C++ 无 Qt。已对照上游 LCRNGReverse 和旧 Python 的常量及枚举 | 直接编译 RNG 原文件；筛选/稳定顺序/游走缺陷和序列化需适配原契约，差分后接入 |
| `tenlines_utils.py`、`planner.py`：IV 档位、Seed 路线、选优/统计 | 同一 PokeFinder 原语；[FRLG 上游](https://github.com/XiaoyuBook/frlg-auto-rng) 的冻结算法和资源，来源清单 `frlg-planner-manifest.json` | 既有 GPL 资源/许可不变；不改 Seed 文件格式、动态覆盖与缓存刷新语义 | 项目特有的档位完整搜索、平手排序、路线/模式和错误信息必须移植 |
| `StaticGenerator8`、`IVChecker`：已原生 BDSP | 已有 PokeFinder 4.3.2 及上游测试/EncounterTableGenerator `7769c1d` | 保留 C++23 子目标，现有设备保持 C++20；无新增运行依赖 | 保留已有正确实现，扩展回归而非重写 |
| `ocr_service.py`、`easycon/native/ocr.py`、`automation_ocr.py`：PP-OCR 推理 | [ONNX Runtime 官方 C++ API](https://onnxruntime.ai/docs/api/c/) CPU 1.30.0；[RapidOCR 3.9.2](https://github.com/RapidAI/RapidOCR) 的 wheel 源码按 RECORD 核验；现有 PP-OCRv6 small 模型；Clipper 6.4.2 原文件 | ORT MIT、RapidOCR Apache-2.0、Clipper Boost-1.0；官方 SDK/模型/DLL 固定 SHA，分发许可和 notices，无 Python 构建步骤 | 已复用 ORT/OpenCV/Clipper并移植兼容处理；153 模型 + 202 业务黄金样本通过，正式服务已接入；ECS 内部入口待迁移 |
| `.IL`、帧裁剪/匹配 | [OpenCV 4.12.0](https://github.com/opencv/opencv/tree/4.12.0)、EasyCon C#/OpenCvSharp 和冻结 Python 语义；[Boost.JSON 1.90.0](https://www.boost.org/doc/libs/1_90_0/libs/json/doc/html/index.html) 官方 SAX | OpenCV Apache-2.0、EasyCon GPL-3.0、Boost BSL-1.0；已有 DLL，JSON静态编译、复用已固定SHA的Boost，无新增DLL | 300 图像 + 101 集合差分通过，预览已接入；根优先级/Unicode/诊断为项目适配，正式脚本入口待完整宿主，详见 IMAGE_LABEL_CPP_PARITY.md |
| 眨眼恢复/反查/时间线 | PokeFinder 4.3.2 Xorshift/跳步；[Project_Xs 5439cec](https://github.com/Lincoln-LM/Project_Xs/tree/5439cec701e96280981a1fa6664cd8d0e885d514) 原固定恢复/搜索规则；OpenCV、std::bitset/search/priority_queue | Project_Xs MIT、PokeFinder GPL-3.0-or-later；无新增 DLL；上游完整源树无 C++ 恢复模块，已审计参考源码 | 必要的固定 128 位观测/消元与时钟规则适配；90 项含 19,019 帧/2,955 事件精确一致；手动服务原生化，自动流程入口待接入 |
| `easycon/native`、`script_host.py`：解析/校验/执行、EXTERN、资源、轨迹 | [EasyCon 已核实源码](https://github.com/XiaoyuBook/auto-bdsp-rng/tree/76431843eb6ba3c3a021630cfafd7f5931a4bac2/third_party/EasyCon/src/EasyCon.Script)；项目冻结解释器；[Boost.Multiprecision 1.90.0](https://www.boost.org/doc/libs/1_90_0/libs/multiprecision/doc/html/index.html) | EasyCon GPL-3.0、Boost BSL-1.0；上游桌面解释器为 C#，设备 Assembly 不能代替扩展语言；Boost 固定官方 SHA，仅头文件、附许可，无新增 DLL | 编译器与正式编辑器校验已原生化，409 冻结语料、隔离/页面通过；仅项目语法/类型/诊断自行适配。运行/EXTERN/资源仍待迁移，详见 ECS_CPP_PARITY.md |
| `frlg_execution.py`、生成器、计算 EXTERN、投票/孵蛋/反查、记录/诊断 | 已冻结的 FRLG 脚本、生成模板、JSON 资源、已有逐函数差分 | 保留 GPL 来源、补丁 SHA 和旧工程 `python_*.json` 文件读取；文件名中的 python 是历史格式，不意味着可执行回退 | 必须移植全部会话状态/模板变换/持久化，保留本地自适应细分/Blackout R 修复 |
| `easycon118.py` 的库转换/sidecar生成 | 同一冻结FRLG源与正式0.0.2包；原17份EXTERN声明、19份ECS文本资源；nlohmann/json、Windows CNG与已有ECS Unicode | 沿用GPL及现有MIT库；资源和来源SHA固定，Node构建校验，无新增DLL或Python构建步骤 | 原生按实际用户ECS解析数据/签名，保留备份/错误/元数据；32个冻结库项目通过，完整prepare模板链继续迁移 |
| `easycon118.py`、`frlg_execution.py` 完整模板与生成 | 同一冻结FRLG源、原有nlohmann/CNG；[Boost.Regex 1.90.0](https://www.boost.org/doc/libs/1_90_0/libs/regex/doc/html/index.html) | Boost BSL、已有固定SDK；header-only，无新增DLL，解决本机MSVC multiline能力不足；固定ECS片段直接导出 | 原生主模板/共同区/Seed覆盖与manifest；完整文件精确差分，正式prepare已切换；历史升级分支覆盖仍有限，见 FRLG_GENERATOR_CPP_PARITY.md |
| `frlg_compute_runtime.py`：36个ECS计算接口 | 同一PokeFinder LCRNG/跳步表；原Boost.Multiprecision；冻结Python/ECS规则 | 复用现有GPL/BSL组件，无新增DLL；正常RNG输入用上游原语，非法负数分字语义不能直接等同无符号Seed | 原生回调及ECS绑定通过4,584次调用/4,582次完整执行；校准/IV范围/等待算式适配旧溢出和负除规则；完整生产宿主待接入 |
| `seed_table_runtime.py`、`frlg_data_runtime.py`、`frlg_catalog_runtime.py`、`frlg_text_runtime.py`、`frlg_wild_data_runtime.py`：生成项目纯查表 | 生成器保留的 ECS sidecar JSON；C++ `nlohmann/json` 读取，ECS Unicode/整数适配复用 `ecs_text`/`ecs_value` | 仅使用已有 nlohmann；历史 `python_*.json` 文件格式和备份文件仍可读，开发期 Python 仅作差分 oracle | 原生表回调通过125,027次调用、68个坏/最小项目变体；正式宿主绑定待完成 |
| `automation/precalibration.py`：预校准上下文、证据与持久化 | [Windows CNG](https://learn.microsoft.com/windows/win32/seccng/cng-portal)、[MoveFileExW](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-movefileexw)、已有 nlohmann/json/ECS Unicode | Windows 系统 API，无新增分发依赖；旧 SHA256 键/schema/JSON 字段不变 | 项目 marker、证据及旧键升级规则精确移植，104 冻结用例及生产原生 finalize 通过 |
| `frlg_round_records.py`、`script_host.py`日志策略 | 冻结本项目规则；已有Boost.Regex 1.90.0、ECS Unicode/整数、nlohmann/json与Windows时钟 | 无新依赖；沿用Boost BSL；Unicode十进制/空白显式适配，不改变JSON数字类型 | 回合/出闪/细分/校准证据与compact/full过滤为项目专用规则；2,802消息与3个实际ECS脚本精确通过，正式宿主已绑定 |
| `script_host.py`、`frlg_diagnostics.py`：预检、控制器请求和阶段诊断 | 已有ECS trace/Unicode/别名、nlohmann/json、标准to_chars、[Windows CNG SHA256](https://learn.microsoft.com/windows/win32/seccng/cng-portal) | 系统API及现有库，无新增包/DLL；生成器哈希提取为公共能力供宿主复用 | 项目两类阶段标记/事件上下文与生命周期适配；实际原生产物指纹替代Python源指纹，保留schema；29会话及5固定时钟轨迹通过 |
| `automation_host.py`、`auto_bdsp_rng`：BDSP 流程 | [auto-bdsp-rng](https://github.com/XiaoyuBook/auto-bdsp-rng) `494793e`，现有 reference/test 快照 | GPL-3.0；不引入 Qt；共用原生硬件进程和 RNG | 项目状态机、delay/OCR/控制租约/记录适配，按旧事件序列回放 |
| `keyboard_host.py`：全局键盘监听 | [Windows SDK LowLevelKeyboardProc](https://learn.microsoft.com/windows/win32/winmsg/lowlevelkeyboardproc)、现有原生进程/父进程观察 | Windows 系统 API，不需新的运行包；审计 EasyCon C#/PInvoke 后直接使用同一官方 API | 正式 JSONL v1 keyboard 角色；1,047 转换精确；隔离/真实钩子生命周期通过，交互桌面前台验证待恢复会话；详见 KEYBOARD_CPP_PARITY.md |
| JSON/HTTP/RAII/测试/日志 | 已有 [nlohmann/json 3.12.0](https://github.com/nlohmann/json/tree/v3.12.0)、[cpp-httplib 0.20.1](https://github.com/yhirose/cpp-httplib/tree/v0.20.1)、C++ RAII、CTest、node:test、Vitest | 两库 MIT，固定 SHA；沿用既有测试基础设施，stdout 仅协议、stderr 诊断 | 只写 JSONL/事件与既有 Node 客户端适配，无新通用框架 |
| 生产启动/配置/发布 | 现有 `runtime-client.cjs`、Electron、CMake/MSVC | 所有原生 DLL/模型/数据显式装入 Release；不带 `.deps/script-python`/Python 源码 | 需创建可复现发布/依赖审计，保留用户配置与脚本，不自动 push |

## 比较规则

图像标签复用方案已落实为 OpenCV/Windows API + EasyCon/冻结 Python 语义适配，300 项完整图像输出、101 项资源集合精确验证，正式预览及 ECS 执行宿主已接入。来源、许可证、测试 C04-IL/C05-IL/C06-IL/E04-IL/G03-IL 和实测见 [IMAGE_LABEL_CPP_PARITY.md](IMAGE_LABEL_CPP_PARITY.md)。

2026-10-14 当前状态：ECS 编译/执行/资源/全部 FRLG EXTERN、阶段/OCR/音频诊断以及生成 prepare 均已接入生产 C++；下表早期测试行描述的是各阶段验证范围。BDSP/TID 自动流程仍是生产 Python 入口。完整 FRLG 回放与真实硬件验证的边界见 D06；最终发布 G02/G03 仍未通过验收。

确定性输出按结构逐字段精确比较；数组顺序、重复项、去重首项、候选/排序、首个命中和错误类型/关键消息均属于契约。哈希语料使用既有 Python canonical JSON（键排序、紧凑分隔、保留数组顺序）。32 位回绕使用无符号运算再显式解释符号；ECS 除法向零截断、余数和位移先以旧测试实测确认，不能依赖 C++ 有符号溢出。

实时测试只归一化已声明的绝对时间戳、随机会话 ID、临时目录前缀，比较因果顺序、相对截止时间及取消后无动作。浮点/图像容差尚未获证据，不预设宽松容差；识别文本、坐标和业务判断先要求精确一致。推理浮点中间值若需容差，应在对应 fixture 写出来源和依据，不能放宽最终判断。发现已有失败单列，不改黄金样本/跳过核心功能来过关。

## 可重复测试矩阵

| ID/模块 | 输入/固定样本 | 旧行为/期望及比较 | 执行入口 | 状态 |
| --- | --- | --- | --- | --- |
| C11/D07/D08/E12/G11 BDSP服务 | 433冻结服务/时钟项、11真实共享帧/坏响应会话、3旧模型合成图片；Unicode/二阶段源/超时先于命中/逐检查点停止/WinError/111官方时钟函数边界 | 轨迹/事件/结果/异常及PNG请求精确无容差；真实时钟只验合法性。四条实际React校准、8次原生OCR结果精确；中文隔离/spawn与DLL审计 | `npm run test:bdsp:services:cpp`；`npm run test:bdsp:calibrate:electron`；`npm run benchmark:bdsp:calibrate:cpp` | 457/457、旧39/39、相邻546/546、Release/9 CTest通过；calibrate已切C++；完整自动流程/实机仍待，见BDSP_SERVICES_CPP_PARITY.md |
| A12/A13/E11/G10 BDSP工具 | 530旧宿主命令、随机731、431延迟/99TID、60错误、286,576 ID/时间值、上游id8、最大250000帧 | 全字段/顺序/时间/错误精确，无容差；正式客户端中文隔离/PATH受限/无Python、取消/重启/缺EXE不回退 | `npm run test:bdsp:utilities:cpp`；`npm run benchmark:bdsp:utilities:cpp` | 旧64/64、Release/9 CTest、adapters与RNG回归、实际Electron页面通过；工具子集无Python，完整BDSP流程未迁完 |
| D06/B14 完整FRLG入口 | 冻结旧生成器工程，formal/timeline各13场景；380,224轨迹、1,754观测、2,745请求；菜单/抓捕/已知7422与25296完整反查/校准、取消/错误 | 完整ECS及生产共享回调；事件/请求/轨迹SHA与条数/虚拟时钟/错误精确，仅去除绝对started_at与临时根；视频预检不在此模拟层 | `npm run test:frlg:workflows:cpp`；`tools/freeze-frlg-workflows.py` | 27/27、相邻132/132、正式视频客户端1/1、Release/9 CTest通过；详见FRLG_WORKFLOWS_CPP_PARITY.md；实机未验证 |
| C10/D05 音频实验 | 71固定PCM/WAV用例、8固定时钟轨迹、25读取会话/38读取；噪声种子、立体反相/变采样率、边界截断/缺块/格式变更、源代码门/后台收尾与正式宿主 | 发布分数/offset/结论/错误/日志精确；FFT后float32特征和未舍入相关分数另比较绝对误差≤2e−6（double FFT实现及float32累加舍入差异），不放宽0.85两侧结论；固定时钟轨迹精确 | `npm run test:frlg:audio:cpp`；`ctest --test-dir runtime/build -C Release --output-on-failure`；`tools/freeze-frlg-audio.py`、`tools/freeze-audio-reader.py` | 111/111、旧音频14/14与reader3/3、相邻114/114、Release/9 CTest通过；隔离无Python及性能/体积见FRLG_AUDIO_CPP_PARITY.md；实机未验证 |
| A11/B13/D04 孵蛋反查 | 271旧Git/独立跳步会话、3,008调用/9宿主脚本；固定731、四方法/三兼容率、保存上限/候选顺序、负索引/初始化/HEX/INT32边界 | 每次返回/错误、完整候选及终态精确；旧缺陷保留；正式宿主中文隔离/无Python、缺sidecar/取消后无后续控制、租约释放；5项大跳步另用独立模运算，先18次旧逐步交叉验证 | `npm run test:frlg:egg-reverse:cpp`；`tools/freeze-frlg-egg-reverse.py`；`npm run benchmark:frlg:egg-reverse:cpp` | 283/283、旧8/8、相邻221/221、Release/8 CTest通过；实测与局限见FRLG_EGG_REVERSE_CPP_PARITY.md；无实机证明 |
| A01 FRLG 批量 | `frlg-compute-reference.json`，随机种子 731、512 IV | 467 项 count/SHA 精确，Static/Wild 1/2/4、筛选/顺序/游走 | `npm run test:rng` | 旧通过 |
| A02 索引/边界/缓存 | 65536 Seed、IV 档位、替换 Seed 表 | 独立距离、穷举计数、重复/偏移、取消/工作量错误 | `python tests/frlg-compute-regressions.py` | 旧通过（A01 内） |
| A03 planner | 大嘴蝠/御三家 fixture、0–10000 慢查询 | 完整 JSON、同档完成后选优、冷/热一致 | `node --test tests/frlg-rng-host.cjs`；`tools/profile-frlg-planner.py --timing-only` | 旧 JSON 通过；基准待采 |
| A04 BDSP | 上游 `static8.json`、`ivchecker.json` | 原生生成器/筛选/反查/分批端点/取消 | `npm run test:rng` | 旧通过 |
| A05 FRLG EXTERN | 计算/Seed/状态/主扫描差分 probe | 全局状态、候选/日志、静态/野生/孵蛋精确 | `tests/frlg-{compute,seed-table,stateful,main-reverse}-migration.py`（Seed 用 `frlg-seed-table-runtime.py`） | 待执行 |
| A06 FRLG计算EXTERN | 4,584固定调用、种子731、int32极值、性格/IV/100,000跳步；4个ECS程序 | 函数结果、重复结果、4,582实际执行的PRINT及错误位置全精确 | `npm run test:frlg:script-compute:cpp`；`python tests/frlg-compute-migration.py` | 原生通过；旧3/3无跳过；生产宿主已接入 |
| A07 FRLG表EXTERN | 正式0.0.2资源包生成sidecar；125,027回调调用、全部Seed/目录/文本/野生键和边界；68坏/最小项目 | 数值/字符串/哨兵/INT32编码/错误类型及关键消息逐字段精确 | `npm run test:frlg:script-tables:cpp` | 原生通过；`script.tables`检查及正式脚本宿主已接入 |
| B01 ECS 基础 | 整数/数组/函数/中文/IN/EXTERN | 回绕、负运算/位移、局部/全局、类型错误/源码位置 | `python tests/frlg-native-compat.py`，新增冻结语义语料 | 旧9/9通过；原生详见B04/B05 |
| B02 ECS 真实工程 | 审计脚本包 `FRLG_SCRIPT_CORPUS`，两入口 | 生成/编译/执行、取消、错误、进度、按键释放 | `node --test tests/frlg-execution-python.cjs`；`python tests/frlg-generated-runtime.py <files>` | 待执行 |
| B04 ECS 编译 | 409 冻结用例、121 诊断、22 真实资源、Unicode/库/编码/整数/作用域 | AST、元数据、错误类别/消息/位置全精确；run 用例暂只编译，执行期望保留 | `npm run test:ecs:compiler:cpp` | 412 Node + 4 Vitest 通过 |
| B05 ECS 执行内核 | 扩展后 494 黄金项中的 321 执行项；10 菜单记录回放、两个真实等待取消 | 返回值、输出、设备调用、完整 trace/错误及部分失败轨迹精确；原随机状态、受控 TIME、无后续按键 | `npm run test:ecs:runtime:cpp`；CTest runtime-ecs | 全通过；编译扩展为 497 Node + 4 Vitest；正式执行宿主/FRLG EXTERN 已接入 |
| B06 宿主日志与回合证据 | 466种输入、12日志流（2,802次消息/4,912事件）、3真实ECS脚本（41事件）；随机种子731、Unicode、异常marker | 所有log/round/ecs.output事件内容和顺序精确，仅规范化两项绝对时钟及客户端runId；验证模拟控制器租约可重新取得 | `npm run test:frlg:script-logs:cpp`；旧期望由`tools/freeze-frlg-script-logs.py`冻结 | 17/17通过；正式ScriptRunner在Python不可用时通过；阶段/OCR/音频诊断仍待补齐 |
| B07/E08 宿主协议与诊断 | 29个冻结旧进程会话、5组固定时钟轨迹；错误/取消/EOF/AMIIBO/Unicode/无视频/阶段中断 | 请求/事件顺序及源码指纹全精确；仅规范化绝对时钟、实时时长，固定时长精确；runtimeFiles逐一验证实际EXE/DLL SHA | `npm run test:ecs:host:cpp`；`tools/freeze-script-host-protocol.py`重采时不许改变旧行 | 36/36通过；正式C++宿主接入，无Python启动；完整图像/音频/游戏会话待完成 |
| C07/E09 ECS内图像/OCR | 30个冻结旧宿主会话；既有PNG、真实PKFRAME1/ORT、五类模板/文字标签/中英日文/边界/锁占用/过时/停止 | 原始识别/分数/坐标/请求/诊断顺序和最终错误精确；仅规范化时钟、实时时长及最终合并进度；同模型目录SHA精确 | `npm run test:ecs:video:cpp`；`tools/freeze-script-host-video.py` | 31回放+1正式客户端隔离通过；推理取消和帧失败后无后续控制、按键与租约释放；模拟不替代实机 |
| C08/C09/B08/G08 名称会话 | 25,997冻结调用、630遇敌表、29快照、8真实ECS包装/加载脚本；固定种子42、别名/Unicode/清空/范围变更 | 所有候选、完整scores/scoredCount/排序/诊断/错误/源码位置精确，仅归一化时钟；正式ScriptRunner独立中文目录无Python，取消/释放/新运行状态重置 | `npm run test:frlg:ocr-names:cpp`；`npm run benchmark:frlg:ocr-names:cpp` | 48/48通过；旧14/14；图像判定与设备为模拟，详见FRLG_OCR_NAMES_CPP_PARITY.md |
| A08/B09 流程辅助 | 5,832调用、9缺表、3旧宿主脚本；所有物种/方法、Seed两游戏十模式/索引端点/首匹配、随机731、INT32边界 | 结果、全部日志及错误/源码位置精确；中间任意精度，ECS返回时才回绕；中文独立目录/System32 PATH/模块审计 | `npm run test:frlg:flow:cpp`；`tools/freeze-frlg-script-flow.py` | 5/5通过，旧stateful 8/8、相邻105/105及8/8 CTest；缺sidecar按旧行为失败且不发后续按键 |
| A09/B10 Vote共同区 | 33连续会话、7,145调用和完整终态；随机731、INT32端点/负周期与窗口/负索引/200容量/无Seed；4真实旧宿主脚本 | 每次调用/错误、状态数组和排序全精确；冷/热进程新会话一致；中文隔离目录/System32 PATH/无效Python、失败后无X且租约和按键释放 | `npm run test:frlg:vote:cpp`；`tools/freeze-frlg-vote.py` | 39/39通过；相邻63/63、Release及8/8 CTest。缺sidecar与扩配置未reset错误按旧行为；模拟不替代实机 |
| A10/B11/D03/G09 主反查/细分 | 108冻结会话、7旧宿主脚本；正式/时间轴原始状态桥、绿毛虫实际观测41×2,001×3扫描、随机731、取消/缺字段/4,097溢出/共同证据 | 逐操作结果、完整候选/顺序/投票与细分状态/错误/日志精确；缺字段部分写入也比较；中文独立目录/模块与spawn审计、取消扫描后无动作和租约释放 | `npm run test:frlg:main-reverse:cpp`；`npm run benchmark:frlg:main-reverse:cpp` | 117/117、旧14/14、相邻102/102、Release及8/8 CTest；完整设备流程/真实时序仍未验证，实测见专文 |
| B12/E10 BINGO状态/显示 | 30冻结会话、2,848调用、3旧宿主脚本；随机731、INT32端点/负TV、81格/圈数封顶/稳定簇/范围外计数/清空/Unicode | 全部返回、内部终态、每个GUI快照字段/格子/标记及独立文本逐字精确；中文隔离/System32 PATH/模块和spawn审计、缺sidecar无X、超大TV区间取消释放 | `npm run test:frlg:bingo:cpp`；`tools/freeze-frlg-bingo.py` | 31内核+5正式客户端通过；旧8/8、相邻58/58、Release/8 CTest。非实机；只改善取消检查，不变更未取消时归一规则 |
| E07 ECS 编辑器 | 实际页面、中文库、Unicode、错误导航；Python 路径无效 | 正式 IPC 到 C++ validate；诊断/行号/库路径精确 | `npm run test:ecs:compiler:electron` | 通过；完整 script-editor 的 compact-height 断言在新/冻结启动器均失败，单列跟踪 |
| G05 ECS 编译隔离/性能 | EXE/OpenCV-only、中文目录、所有真实 ECS；新进程同校验请求各3次 | 模块无 Python/ORT/开发目录；先比较结果再记录时间 | `npm run test:ecs:compiler:cpp`；`npm run benchmark:ecs:compiler:cpp` | 通过；仅编译器，不含尚未迁移的执行器 |
| C01 OCR | 冻结旧提交的 64 张合成图片、153 项模型响应 + 202 项业务/裁剪轨迹 | 文字/框/五位小数置信度/业务结论精确；真实画面准确率未验证 | `npm run test:ocr:cpp`、`test:ocr:electron`、`benchmark:ocr:cpp`；原生 CTest | 原生 164 Node + 202 业务、Electron、隔离运行通过；详见 OCR_CPP_PARITY.md |
| C02 .IL | 34 PNG、300 项模板/ROI/文本标签、9 Unicode 字符串 | 原始分数/坐标/阈值/命中/脚本预检全精确 | `npm run test:image-labels:cpp`、`test:image-labels:electron` | 305 Node 通过，正式页面与隔离通过；集合加载仍待 ECS |
| C06-IL 集合 | 101项冻结文件含6个真实资源；BOM/编码/类型/大整数/NaN/Infinity/顺序/重复根 | 集合顺序、优先级、失败项、精确坐标及预检诊断逐字段比较 | `npm run test:image-labels:collection:cpp` | 102/102 Node通过；既有305图像/7 CTest通过；正式脚本入口待宿主 |
| C03 眨眼 | Project_Xs 90 项固定 Seed/帧/时间/诊断，19,019 帧/2,955 事件 | Seed/Advance/时间线/所有事件精确；错误/取消/过时消息/断开 | `npm run test:blink:cpp`、`npm run test:blink`、`test:blink:electron` | 原生 4 入口全通过、旧 8/8、实际 Electron、无 Python 隔离通过；自动流程内入口待迁移 |
| D01 FRLG 流程 | 原版脚本、模拟控制器、候选记录 | 正常/取消/设备断开/提前事件/资源释放/失败不写校准 | `npm run test:frlg:execution`；`tests/frlg-precalibration.py` | 待执行 |
| D02 BDSP 流程 | 锁定上游测试、mock 服务 | 状态/事件/timeout/失败/停止后无指令 | `npm run test:automation:reference`；`npm run test:automation`；`npm run test:automation:adapters`；`node --test tests/automation-reference-routing.cjs` | 当前旧实现439/439，adapters67 Node及24 Python通过；reference路由修正为上游407/407和冻结应用439/439，无跳过，保留全部扩展断言；原生完整流程未完成 |
| E01 原生协议 | synthetic/mock，JSONL v1 非法输入 | 初始化、并发/取消/退出、stdout 纯 JSON | `npm run test:runtime` | 待执行 |
| E02 页面实际链 | Electron 隔离用户目录 | RNG/FRLG/blink/自动流程/脚本页面到原生 | `test:{rng,frlg,blink,automation}:electron` 和 `test:script-editor` | 待执行 |
| E03 设备租约 | 原生 synthetic/audio/mock + Electron 适配 | 独占、重连不重播、子进程退出/释放 | `test:devices:regression`、`test:devices:reconnect`、控制器集成 | 待执行 |
| E04-K 键盘 | 1,047 次冻结回调，真实 Win32 hook，独立前台测试程序 | 返回值/事件/pressed 精确，断连退出，无 Python 启动 | `npm run test:keyboard:cpp`；`node --test --test-concurrency=1 tests/controller-integration.cjs tests/device-regressions.cjs`；`test:controller-keyboard` | 2 Node + 11 Vitest、13 控制器/设备回归通过；前台集成未验证，旧/新测试窗口在当前桌面均无法获得前台 |
| F01 项目与历史 | 旧脚本包/配置/生成运行目录/中文空格路径 | 固定快照/语义、有限时间字段归一化 | `test:frlg:execution`、`test:scripts:repository`、`test:scripts:package` | 待执行 |
| F02 上游指纹 | vendored manifests 和本地补丁 | 不改既有指纹消除差异 | `node tools/vendor-frlg-runtime.mjs --check`，BDSP/Project_Xs check | 全部通过；旧文档三项差异当前不存在，见baseline/fingerprints.json |
| F02 预校准存储 | 104 冻结 marker/上下文/旧键/坏记录；中文空格路径、BOM/坏JSON | 精确结果/错误消息及存储语义；仅归一化 updated_at，失败原字节不变 | `npm run test:frlg:precalibration:cpp` | 106/106 原生通过，生产 finalize 无 Python 验证通过 |
| F03 真实生成器 | 正式0.0.2包、formal/timeline、野生/定点/日版、校准/细分/图鉴；42项含21成功项目 | 全文件清单与ECS/备份原字节；JSON结构精确，仅规范化绝对路径 | `npm run test:frlg:generator:cpp` | 43/43通过；正式prepare已切C++ |
| F06 生成模板与边界 | 42主模板、19坏工程/Unicode/null/缺字段/激活Seed缓存场景 | 原始文本、错误顺序/消息及部分失败文件精确 | 同F03；`tests/frlg-template-cpp.cjs`、`tests/frlg-generator-edge-cpp.cjs` | 63/63通过（含两个父测试）；保留旧mode10缺失缺陷 |
| G06 生产生成隔离 | 正式FrlgRngClient search→prepare→ScriptRunner校验；两入口、中文独立目录、PATH受限、Python不可用 | 冻结旧host响应及全部生成文件；spawn和DLL审计；取消/超时/失效计划/重试 | 同F03的`tests/frlg-generator-client.cjs`；`npm run benchmark:frlg:generator:cpp` | 2/2通过；真实Electron模拟启停通过；当前热生成更慢，实测见FRLG_GENERATOR_CPP_PARITY.md |
| F04 生成器库转换 | 32冻结场景：真实源、自定义名称/别名、9类库、坏数组/缺失函数/重复转换/备份 | 所有文件清单、元数据和JSON结构，ECS/备份原字节与错误类别/消息精确 | `npm run test:frlg:generator-libraries:cpp` | 34/34通过；完整prepare已接入 |
| F05 主反查/细分/OCR生成转换 | 21个真实旧生成工程的中间文件、7种错误；49项冻结场景 | 全文件清单、ECS/备份原字节、JSON结构、错误消息及失败后文件状态精确 | `npm run test:frlg:generator-transforms:cpp` | 50/50通过（49场景+父测试）；完整prepare及对应运行时均已完成 |
| G01 Release | Windows x64 MSVC/CMake | CTest、前端构建、DLL 完整/架构正确 | `npm run build:runtime`；`npm run build`；`npm run test:runtime` | 当前原生构建/9 CTest通过；最终发布待验证 |
| G02 无 Python | 独立发布目录、受控 PATH 和启动审计 | 所有主要功能，不读源码/.deps，不启动 Python，不改用户安装 | 发布/运行审计入口待实现 | 未验证 |
| G03 性能/体积 | 同机同请求、冷/热、端到端/内核分开 | 全结果先相等，再比较实测耗时/内存/字节数 | 基准/产物清单入口待实现 | 未验证 |
| H01 实机 | Switch、采集卡、串口、真实录制 | 正常/取消/拔插/时序/OCR 全路线 | 人工复现步骤随阶段补齐 | 未验证，模拟不可替代 |

`python` 在此仅指开发期基线解释器（本机 `.deps/script-python/Scripts/python.exe -X utf8`）。正式测试命令将随原生模块增加并保留开发差分入口；不能把 Python 测试工具误列为生产依赖，也不能把实际生产调用隐藏为测试工具。
