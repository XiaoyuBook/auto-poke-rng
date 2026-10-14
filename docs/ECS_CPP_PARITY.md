# ECS 原生迁移

编译器和正式编辑器的语法检查已使用 `poke-runtime --role script`，JSONL v1 `script.validate` 返回原有业务结构。执行器内核已完成并通过冻结回放；`script_host.py`、FRLG EXTERN、图像/OCR 资源加载及流程尚未完成迁移，正式脚本执行入口仍为 Python；完整 Goal 仍未完成。

## 复用决策与部署

审计 [EasyCon.Script 的已核实来源](https://github.com/XiaoyuBook/auto-bdsp-rng/tree/76431843eb6ba3c3a021630cfafd7f5931a4bac2/third_party/EasyCon/src/EasyCon.Script)：桌面语义由 C# Lexer/Parser/Binder/Evaluator 提供，Assembly 输出设备字节码，不能直接执行项目扩展（数组、字符串、Unicode、导入、EXTERN）。因此仅项目语言、作用域、类型、错误适配自行实现，并逐字段对照冻结解释器；没有新增通用 VM、Unicode 编码器或数值库。

通用能力复用现有 nlohmann/json 3.12.0、Windows UTF 转换、标准 regex/容器及 [Boost.Multiprecision 1.90.0](https://www.boost.org/doc/libs/1_90_0/libs/multiprecision/doc/html/index.html)。Boost 官方 [归档与校验元数据](https://archives.boost.io/release/1.90.0/source/boost_1_90_0.zip.json) 的 SHA256 是 `bdc79f179d1a4a60c10fe764172946d0eeafad65e576a8703c4d89d49949973c`，对应 release commit `1bed2b0712b2119f20d66c5053def9173c8462a5`。`tools/setup-native-ecs.ps1` 只提取 headers 和 BSL-1.0 许可；源文件检查版本宏，CMake 将许可复制到 Release。不增加运行 DLL；首次下载完整官方 ZIP 291,450,238 bytes，仅开发构建需要。

`npm run build:runtime` 自动准备头文件并构建 MSVC x64 Release；直接 CMake 需预先准备 `.deps/boost_1_90_0`。正常构建不运行 Python。EasyCon/原脚本的 GPL 来源义务保持，发布仍需整体许可证及对应源码检查。

## 行为与验证

`tools/freeze-ecs-reference.py` 从 Git `3f2916c806a031de94b1380cac6dbbd9747fb6c1` 提取解释器和资源后实际执行。409 用例含 121 诊断、22 真实资源；整数/数组/作用域/导入/EXTERN/取消/完整轨迹的旧执行结果也已保存，不能将本阶段编译通过等同执行通过。

比较完整 AST、元数据、诊断类别/消息/源码位置。仅临时目录（含 OSError 的 repr 路径）替换为 `<root>`，ExecutionPoint 的绝对 started_at 省略；不归一化文本/位置/相对事件顺序。任意精度整数和非有限浮点采用显式 `{integer:decimal}`、`{float:inf}` 测试编码，保留精度和类型；不是将 inf 转成 null。

| 用例/入口 | 结果 |
| --- | --- |
| `npm run test:ecs:compiler:cpp` | 412/412 Node（409 冻结项 + 宿主测试）及 4/4 Vitest 通过 |
| `node tools/check-script-package.cjs D:/project/auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip` | 正式包两个入口经 C++ validate 通过；包检查中的 .IL 工具仍 Python |
| `npm run test:ecs:compiler:electron` | 实际编辑器中文导入、Unicode、错误提示/导航/库源码位置通过，Python 路径指向不存在文件 |
| 完整 `node tests/run-electron.cjs script-editor.cjs` | 编译、折叠、原 Python 执行/取消/库诊断均走到后部；compact editor height > 80 断言失败 |
| `node tests/run-electron.cjs script-editor-reference.cjs` | 换回冻结启动器后同一 compact-height 断言失败，不能视为迁移通过或放宽断言 |
| 隔离目录/模块审计 | EXE/OpenCV-only、System32 PATH；所有真实 ECS 资源与中文库通过；无 Python/ORT/Boost DLL/源码依赖 |

测试先行发现并修复：正式客户端仍启动 Python、原进程没有 script 角色，以及追加边界语料暴露的 UTF-8 起始/连续/过长/代理/截断/BOM 偏移诊断、不可读目录、库 CRLF/CR 归一化、无限浮点测试序列化。均为迁移兼容修正，没有修改旧产品语义或降低断言。

UI 测试只注册所测面板的宿主，其他页签的未注册 IPC 会输出已有诊断日志；这与 JSONL stdout 协议污染不同。完整 UI 紧凑布局问题保留为未解决基线项，后续验收须再次检查。截图在 `node_modules/.tmp/ecs-compiler-review/native-diagnostic.png`；日志和模块清单在 `node_modules/.tmp/cpp-migration/ecs-{compiler-full,editor-compiler,editor-reference}.log`、`ecs-compiler-isolation.json`。

## 同机实测（2026-10-13）

i7-11800H，Python 3.12.10 冻结宿主与 C++ Release 交替新建进程，每个输入各三次，包含启动/加载/实际校验到响应。结果逐字段相等后才记录。没有清空操作系统文件缓存，不代表脚本执行性能。

| 输入 | Python 响应 ms（三次） | C++ 响应 ms（三次） |
| --- | --- | --- |
| 小循环脚本 | 264.332 / 198.854 / 219.426 | 58.545 / 47.192 / 46.690 |
| 2500 个赋值 | 296.572 / 276.483 / 322.548 | 64.561 / 74.870 / 65.306 |
| 类型错误 | 203.851 / 221.695 / 219.498 | 47.995 / 43.902 / 45.941 |

`npm run benchmark:ecs:compiler:cpp` 重现；原始报告 `node_modules/.tmp/cpp-migration/ecs-compiler-performance.json` 含完整输入、响应、完整退出时间。当前 EXE **1,569,792 bytes**、OpenCV **64,217,088 bytes**，编译器可运行子集 **65,786,880 bytes**；Boost 无运行文件。不是最终 Electron 全包体积。

## 执行器内核验证

新增 `ecs_runtime` 的公共回调接口，以及独立数值/作用域/控制流实现。数组使用 nlohmann JSON 的值复制；整数经 Boost 运算后显式回绕，负数除法向零、圆整除法半数离零、余数沿用旧公式、位移计数 mask31。全局/库作用域分离、全局未赋值默认零、函数参数 STRING 转换、普通赋值严格类型、FOR 复用可见计数器等旧规则全部保留。

冻结语料扩展到 **494 项（136 诊断），其中 321 完整执行项**，包含 100 固定随机算式、旧 Random MT 状态、TIME 回绕、Unicode 索引、不可变数组、嵌套函数轨迹、EXTERN 错误/取消、摇杆角度，以及 10 项原项目菜单脚本完整回放。菜单 getter 样本来自冻结 `StartMenu` 模型，返回轨迹对应 OPTIONS 或 BAG→OPTIONS，不能冒充实际设备/识别结果。

`npm run test:ecs:runtime:cpp` 全精确通过；`npm run test:ecs:compiler:cpp` 扩展为 497/497 Node + 4/4 Vitest；原 Python `tests/frlg-native-compat.py` 9/9 通过；Release 与 7/7 CTest 通过。额外两个真实等待检查覆盖普通及 int64 最大等待值取消，验证 50ms 观察期仍在等待、停止后 1s 内返回、不会执行后续按键。该界限只检查存活/取消，不声称实时时序精度。超长等待使用经过时间比较，避免给纳秒 time_point 加法导致溢出。

新增浮点回调用例先暴露 3 处 `str(float)` 差异，现用标准 `to_chars` 的最短舍入转换并适配 Python 的固定/指数格式边界；没有放宽字符串断言。编译错误中的浮点 repr 和 OCR 语言元数据也共用此转换。

仍待：生产宿主接入、图像/OCR 文件资源、全套 FRLG 回调和辅助服务、最终无 Python 执行/隔离/性能。旧 PauseControl/LiveProgram 仅为 Python engine 的可选开发 API，仓库生产入口从不传 control；未新增暂停/热编辑界面。内核测试程序 `runtime/build/Release/ecs-runtime-tests.exe` 不进入生产包。

## 2026-10-14 宿主接入与日志证据

`32ea4c9` 已切换生产 `ScriptRunner.start`，但宿主仍在逐项补齐；以上各节是对应子阶段的历史状态。`script_logs.cpp` 现已迁移PRINT/ALERT/状态输出的原始诊断、GUI compact/full策略及回合证据。复用Boost.Regex和ECS Unicode/整数，未引入新运行库。

`npm run test:frlg:script-logs:cpp` **17/17**：冻结12日志流的2,802次消息/4,912事件，以及实际旧ECS执行的3脚本/41事件，逐项对照。只规范化`hostTimestamp`、`monotonicNs`，正式客户端另去除随机`runId`；仍检查时钟字段有效，所有候选/出闪结论及事件顺序精确。正式ScriptRunner与原生模拟控制器在Python不可用时运行，结束后可重新取得控制租约。该验证不涉及真实游戏画面或完整抓捕流程。

继续补齐阶段/预检/OCR诊断、音频、OCR名称会话、主反查及其他完整宿主接口，最终隔离和端到端性能尚待验收。
