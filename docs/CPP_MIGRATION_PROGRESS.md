# Python 生产运行时迁移进度

完整目标尚未完成。此文件是跨上下文的续作入口，不能用一个算法通过替代整体验收。

## 冻结点与工作区

- 开始日期：2026-10-13（Asia/Shanghai）。基线提交：`3f2916c806a031de94b1380cac6dbbd9747fb6c1`。
- 工作分支：`codex/python-to-cpp-migration`；不 push，不向独立会话派发任务。
- 起始工作区只有未跟踪的 `artifacts/shiny-audio-2026-10-02/`，归用户所有，禁止纳入提交或清理。
- Python 3.12.10：`.deps/script-python/Scripts/python.exe`；Node v24.18.0；MSVC/CMake/OpenCV SDK 已存在。
- 旧代码以基线 Git 对象冻结，新增期望值只能从该版本、已有黄金样本或独立上游提取；不得由 C++ 输出更新黄金数据。
- FRLG 467 项哈希参考来自上游 `5a5383ff226059cbf85f0b531c9de283f7b76c45`，保留列表顺序。当前应用包含后续有意行为调整，流程语义以本次冻结点为准。

## 阶段状态

| 阶段 | 状态 | 完成条件 |
| --- | --- | --- |
| 0 盘点、复用、契约、旧基线 | 已建立并持续扩展 | 已运行各旧入口；BDSP参考路由已修正，上游407/407及冻结应用439/439，无跳过 |
| 1 FRLG 原生批量计算/搜索/反查 | 已实现并接入生产 | 467 项、规划、全部计算/查表、主反查/细分、Vote、BINGO、孵蛋反查均完成差分 |
| 2 OCR/图像/眨眼 | 服务、ECS及BDSP自动流程入口已原生化 | 官方 ORT C++、同模型/处理/阈值、固定图片及帧回放、调用链 |
| 3 ECS/EasyCon | 编译器、执行器、完整 FRLG 宿主已原生化 | 资源/EXTERN/阶段与音频诊断、完整生成入口回放通过；实机未验证 |
| 4 流程与项目生成/辅助服务 | FRLG/TID/定点/御三家宿主已接原生并完成回放/页面集成 | 生成快照、历史数据/中文路径、键盘原生化；26 FRLG、6 TID及18定点完整会话精确回放 |
| 5 Electron 与生产依赖清理 | 生产启动/setup及oracle导出已清理，分发白名单与缺资源无回退已验证 | 所有角色统一原生路径，打包路径不回退开发目录；Python仅开发参考 |
| 6 Release/无 Python/性能体积 | Windows x64完整包、12组成品隔离验收和性能/体积测量已通过；实机及缺样本验收未完成 | 软件验证证据见CPP_MIGRATION_RELEASE.md；完整Goal仍需下面列明的外部条件 |

## 已核实的基线

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `npm run test:rng` | 31/31 通过，0 跳过 | 2026-10-13，9.915 秒；包含 467 组原版哈希及独立索引校验 |
| `npm test -- --maxWorkers=1` | 282/282 通过（32 文件） | 182.10 秒；前端/Vitest，不能代替 Node/C++/Python 测试 |
| `node --test --test-concurrency=1 tests/frlg-execution.cjs tests/frlg-execution-python.cjs` | 26/26 通过，0 跳过 | 194.726 秒；实际已找到同级审计脚本包，包含自适应策略/主反查 |
| `python -m unittest discover -s runtime/tests -p test_*.py` | 53/53 通过 | 12.404 秒；OCR/图像/帧/眨眼/音频/流程服务 |
| `node tools/migration-baseline.cjs fingerprints automation performance` | 完整保留逐命令结果 | `node_modules/.tmp/cpp-migration/baseline/{fingerprints,automation,performance}.json` |
| 以上 fingerprints 组 | FRLG/Project_Xs/BDSP 指纹全部通过 | 旧文档提到的三处 FRLG 差异在当前仓库已不存在 |
| 以上 automation 当前实现 | 439/439 通过 | 3.38 秒 |
| 以上 automation adapters | 67/67 Node + Python 测试通过 | 20.115 秒总耗时；旧文档的 activity 断言失败在当前版本未复现 |
| 以上 automation reference | 405 通过，3 失败，1 跳过 | 当前扩展测试引用旧上游缺少的 `requested_advances`/`record_shiny` 字段；原始日志完整保留，待修正 reference 测试路由，不能改旧上游产品行为 |

旧版性能（同机器，未启用 profiler）：默认大嘴蝠搜索冷 209.184ms，热 17.662/31.850ms；0–10000 慢查询 8545.421/8513.618/8659.896ms。导入分别约 234/231ms，单独计量；原始结果/请求及内核指标均在 performance.json。

## 已完成的 FRLG planner 子阶段

- 直接导入 PokeFinder 4.3.2 的 LCRNG/LCRNGReverse 原始文件；现有 49 个文件未改，新增 6 个文件（其中两个 Searcher 源文件用于审计行为），共 55 个文件逐项核验。
- `frlg_rng.cpp`：批量静态/野生/游走、IV 恢复/枚举/计数、隐藏力量和索引；`frlg_data.cpp`：原有二进制 Seed、重复项/偏移、缓存、更新表 SHA 验证；`frlg_planner.cpp`：验证、档位搜索、路线/模式、排序/去重/完整 JSON。
- `runtime/assets/frlg` 的 5 项 JSON/二进制数据从基线 Git 对象提取并锁定 SHA；普通 CMake 构建只需 Node 验证，不运行 Python。
- 实际 `electron/frlg-rng-client.cjs` 的 search/validate 调用 `poke-runtime --role rng`。没有计算回退。prepare/finalize 暂由旧 Python worker 处理，接受主进程保留的原生结果而不重新搜索；此边界必须在后续移除。
- 测试先失败后修复：旧二进制无原生方法；生产客户端原本启动 Python；长前导零 Seed、Python 接受的符号/下划线 HEX、超过 2^32 的指定 Advance；激活 Seed 表非法标志被误当作空结果。均已沉淀回归，未改旧产品语义。
- `npm run test:frlg:cpp`：7 项 Node 入口，包含 467 项原版哈希（全部核心/路线/模式/档位计数走 C++）、103 对跳步/距离、103 项完整规划响应、取消/立即重试、无计算回退、中文空格路径/缓存替换/损坏表、独立 Release 目录。
- 原有 `npm run test:rng` 再次 31/31 通过；`npm run build` 与 Windows x64 Release 构建通过。
- 实际 Electron：`FRLG_SCRIPT_PACKAGE=D:/project/auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip` + `node tests/run-electron.cjs frlg-electron.cjs` 通过，页面搜索显示 0.228 秒；真实生成/编译脚本、模拟视频/控制器、停止释放通过。截图 `node_modules/.tmp/frlg-review/`。脚本执行仍为旧 Python，此测试不代表完整运行时无 Python。
- 独立目录只含 EXE、OpenCV DLL、FRLG 数据，在 System32-only PATH 下运行普通/慢/静态/大整数规划，结果精确相同。实际加载模块中无 Python/开发 `.deps`；OpenCV 从独立目录加载。报告 `node_modules/.tmp/cpp-migration/frlg-isolation.json`，测试后只删除自身临时目录。
- `npm run benchmark:frlg:cpp` 的同输入完整 JSONL 实测与体积详见 [性能记录](FRLG_SEARCH_PERFORMANCE.md)；原始结果 `node_modules/.tmp/cpp-migration/frlg-performance.json`。

基础文档提交：`2bc6f20`。原生 planner 子阶段提交：`06a5937`。继续后续模块，不能将 Goal 标为完成。

## 已完成的 OCR 服务子阶段

- 官方 ONNX Runtime 1.30.0 C++ SDK（固定归档/DLL SHA）+ 已有 OpenCV 4.12.0；直接编译 pyclipper 1.4.0 对应的 Clipper 6.4.2 原文件。RapidOcrOnnx 经审计与当前 v6 流水线不完全兼容，使用其成熟底层组件，并按冻结 RapidOCR 3.9.2 处理语义适配；wheel 参考文件按 RECORD 核验、保存，生产不复制 Python。
- `ocr.cpp` 提供相同检测、坐标/裁剪、批量识别、CTC 解码、置信度舍入和语言校验；`ocr_business.cpp` 提供 text/field/notes/stats 的区域、数字、Unicode 与个性规则。词汇及 Unicode 15.0.0 字符分类从旧版导出为数据。
- `electron/ocr-client.cjs` 已启动 `poke-runtime --role ocr`，保留原有 JSONL/生命周期，无 Python 回退。ECS 内部 OCR 仍是脚本宿主阶段的旧生产边界，不能声称全应用无 Python。
- 旧提交冻结 64 张 PNG、153 项完整识别结果，文字/框/置信度/业务/错误精确比较。202 项业务规则及推理裁剪顺序/首尾像素固定为原生 CTest 资产。
- 测试先失败后修复：没有 OCR 角色、生产客户端启动 Python；布尔扩展参数、空参数诊断；单精度 ROI 偏移使原版候选 `58` 错选为 `67`，改为保留旧双精度后通过。
- 最新 `npm run test:ocr:cpp`：164/164 Node（内含 153 项模型用例，另驱动 202 项原生业务）；CTest 3/3；`npm run test:frlg:cpp` 7/7（含 467 hash）通过。Windows x64 Release 与前端构建通过。
- `node tests/run-electron.cjs ocr-electron.cjs`：真实 React 按钮、正式 IPC、保存 ROI、性格/繁体个性/HP、图像编辑器 OCR 接口通过，Python 路径不可用。输入是固定合成画面回放。截图 `node_modules/.tmp/ocr-review/native-ocr.png`。
- 独立中文空格目录仅有 EXE、OpenCV/ORT DLL、模型/许可；System32-only PATH，完整识别结果精确；已加载模块无 Python、`.deps` 或源码路径。`node_modules/.tmp/cpp-migration/ocr-isolation.json`。
- 实测冷启动约从 1.30–1.76s 降至 0.40–0.57s，热推理接近；当前原生子集 114,212,245 bytes（非最终 Electron 包）。同机逐请求结果、体积构成及未验证边界见 `docs/OCR_CPP_PARITY.md`，原始报告 `node_modules/.tmp/cpp-migration/ocr-performance.json`。

OCR 服务提交：`f44c960`，上游源码暂存字节与 manifest 逐项核验通过。

## 已完成的图像标签服务子阶段

- `image_labels.cpp` 复用 OpenCV 4.12.0 与 Windows Base64，保留原方法、分数、alpha/NaN、坐标、ceil 和旧零分方法语义；脚本共用 search/preflight/OCR-label 也已逐字段验证。
- 从冻结 Git 对象导出 300 项、34 张 PNG 和 9 项 Unicode 字符串样本；新增用例不能改变旧期望。`npm run test:image-labels:cpp` 305/305 通过，包含 C++ 脚本接口、重复解码、生命周期及隔离测试，无浮点容差。
- `electron/image-label-matcher.cjs` 正式启动 C++ image 角色，无 Python 回退；实际 Electron 标签搜索/保存/切换/独立窗口测试通过。ECS 自动校验仍会尝试旧 Python，明确是宿主阶段剩余项。
- Windows x64 Release 构建、CTest 4/4、OCR 164/164 回归通过。独立中文空格目录只有 EXE/OpenCV，已加载模块无 Python/ORT/开发目录。640×480 完整工作进程从约 295–349ms 降至 166–181ms。详情、命令、体积及证据见 `docs/IMAGE_LABEL_CPP_PARITY.md`。

图像标签服务提交：`fd5bd00`。

## 已完成的手动眨眼服务子阶段

- 直接复用 PokeFinder Xorshift/跳步、OpenCV 和 Windows 共享帧 API。Project_Xs 固定提交没有 C++ 恢复组件；读取完整参考源码后移植 128 位观测规则、首项搜索/噪声排序与时间线，std::bitset/search/priority_queue 提供通用容器操作。MIT 许可复制到 Release。
- 冻结 90 组（含 19,019 帧及 2,955 旧宿主事件），RNG/玩家/NPC/噪声/小卡比兽/单双眨眼/同画面等待/时间线/严格解码全精确通过，不放宽浮点断言。
- `npm run test:blink:cpp` 4/4 入口、旧 `npm run test:blink` 8/8、CTest 5/5、Windows x64 Release 构建通过。真实 Electron 框选/匹配/启动/停止及布局测试在无效 Python 路径下通过。
- 正式 `electron/blink-client.cjs` 已使用原生 JSONL v1；原有业务事件不变。隔离 EXE/OpenCV 在中文空格目录、System32-only PATH 下完成恢复与真实共享帧模拟预览，停止/重启/断开/发布进程崩溃通过；模块无 Python/ORT/开发目录。
- 热恢复约从玩家 947–1006ms 到 0.4ms、小卡比兽 158–165ms 到 0.3–0.5ms；100,000 范围噪声反查 1703–1772ms 到 29–31ms。具体冷/热数据、当前字节数与未验证项见 `docs/BLINK_CPP_PARITY.md`。
- `auto_bdsp_rng/blink_detection/project_xs.py` 的自动流程入口仍为 Python，必须在流程阶段接入共用核心，不能遗漏或将完整 Goal 标为完成。

## 后续工作与验收边界

键盘宿主已使用 Windows 官方 API 原生化，正式输入管理器改为 JSONL v1 keyboard 角色，无 Python 回退。冻结 1,047 次转换逐项精确通过，2 Node + 11 Vitest、13 控制器/设备回归、6 CTest 与 Release 构建通过。隔离中文空格目录仅 EXE/OpenCV，模块无 Python/ORT。完整前台按键 Electron 测试**未验证**：当前前台句柄为 0，原生及旧 Python/Tk 测试窗口均无法获得前台，存在 LogonUI；没有放宽测试。解锁可交互桌面后重新运行 `node tests/run-electron.cjs controller-keyboard-electron.cjs`。实测与详细边界见 [KEYBOARD_CPP_PARITY.md](KEYBOARD_CPP_PARITY.md)。

当前下一步：BDSP/TID 自动流程，复用已完成的原生 OCR/图像标签/BlinkTracking。完整 ECS 宿主、`.IL` 集合和 FRLG EXTERN/捕获后反查均已完成，详见后续按阶段保留的历史记录；历史段落中的“下一步”指当时状态。BDSP参考路由已修正：原样上游测试407/407、本项目全部测试对冻结应用439/439，均无跳过。

## 已完成的 ECS 编译器子阶段

- 审计 EasyCon 上游 C# Lexer/Parser/Binder/Evaluator；没有可直接替代本项目语言扩展的原生解释器，Assembly 只面向设备字节码。必要语法/作用域/诊断适配按冻结 Python 实现；任意精度整数使用 Boost.Multiprecision 1.90.0 官方头文件，固定 SHA/版本、附 Boost 许可，无新增 DLL。
- `ecs_core` 分离文本、AST、parser、validation、engine；保留整数 literal 任意精度、Unicode 码点、库自动加载/独立 globals、IMPORT、内置/EXTERN 签名及源码位置。生产 `ScriptRunner.validate` 已走 JSONL v1 原生 script 角色，没有校验回退；`start` 仍 Python，不能称完整 ECS 已完成。
- 冻结 **409 用例、121 诊断结果**，包含 22 项真实 ECS 资源、固定种子算式及完整执行期望；本阶段只验证编译 AST/元数据/诊断，执行轨迹仍待 evaluator 验证。开发数据中任意精度整数/非有限浮点用显式对象编码，唯一语义归一化为临时目录与绝对 trace 时钟。
- `npm run test:ecs:compiler:cpp`：412/412 Node、4/4 Vitest 通过；新增 13 边界用例先暴露 11 处差异（UTF-8 诊断、文件错误、CRLF/CR、非有限浮点序列化），修复后全部精确通过。正式脚本包 0.0.2 的两个入口经原生 validate 通过。
- 实际 Electron 在无效 Python 路径下通过导入/Unicode/诊断/定位/库错误：`node tests/run-electron.cjs script-editor-compiler.cjs`，截图 `node_modules/.tmp/ecs-compiler-review/native-diagnostic.png`。完整 `script-editor.cjs` 在 compact editor 高度断言失败；`script-editor-reference.cjs` 换回冻结启动器同样失败，记录为已有 UI/环境问题，不放宽断言、不声称整套通过。
- 隔离中文空格目录只有 EXE/OpenCV，System32-only PATH，下所有真实 ECS 资源解析及中文 IMPORT 通过；加载模块无 Python/ORT/Boost DLL/开发目录。原始清单 `node_modules/.tmp/cpp-migration/ecs-compiler-isolation.json`。
- 同机实际生产校验请求从 Python 199–323ms 到 C++ 44–75ms；当前 EXE 1,569,792 bytes + OpenCV 64,217,088 bytes。具体三轮数值、部署和剩余项见 [ECS_CPP_PARITY.md](ECS_CPP_PARITY.md)。这不代表脚本执行性能或最终发布包体积。

编译器子阶段提交：`279b163`。

## 已完成的 ECS 执行器内核（生产宿主仍待接入）

- `ecs_runtime.hpp` 提供纯执行接口及设备/输出/外部函数/时钟/随机/轨迹回调；`ecs_value.cpp` 提供显式数值/类型/数组值语义，`ecs_runtime.cpp` 提供作用域、控制流、函数及取消。继承 `ecs_core` 分层，不依赖游戏状态、视频或控制器所有权。
- Boost.Multiprecision 负责中间整数，所有 ECS 运算显式 mask32，不使用有符号溢出；std::mt19937 复用标准随机引擎，从冻结 Python Random 的 624 字状态注入后连拒绝采样结果也精确；标准 `to_chars`/`format` 负责数值转换，只适配已核实的 Python 格式选择。
- 黄金文件现有 **494 项、136 诊断结果，其中 321 完整执行项**；保留原 409 用例不变，新增随机/TIME/浮点格式/整数/取消/摇杆角度/EXTERN/10 项真实菜单回放。菜单输入取自冻结源码及 `tests/frlg_menu_model.py` 的确定性模型，C++ 消费其记录 getter 回放，并比较所有按键/输出/轨迹，非实机验证。
- `npm run test:ecs:runtime:cpp` 的 321 执行项与两个真实等待取消/无后续按键检查通过；`npm run test:ecs:compiler:cpp` 497/497 Node + 4 Vitest 通过；`tests/frlg-native-compat.py` 9/9 通过；Release 构建与 7/7 CTest 通过。
- 新用例先发现 `str(float)` 的 1e15 固定格式及 1e23 最短输出差异，修复后精确一致；EXTERN STRING 测试的旧记录回调会提前计算 dict.get 的默认 sum 并报错，原样保留该黄金值并修正 C++ 记录回调，新补无参数 STRING 返回用例验证转换，未篡改期望。
- 全仓搜索确认 `PauseControl/LiveProgram` 只由旧 Python engine/runtime 内部可选参数引用，Electron/src/生产 script_host 没有请求/调用入口；它们保留在开发参考中，不凭空新增暂停/热编辑产品行为。
- **尚未切换 `ScriptRunner.start`**：需要完整原生宿主、`.IL` 集合、脚本 OCR、全部 FRLG EXTERN/诊断/音频辅助先就绪，不能用仅执行器内核通过宣称完整 ECS 或 Goal 完成。内核性能尚未测量；先完成实际调用链再做生产端到端比较。

执行器内核提交：`fd7e41f`。

## 已完成的脚本图像资源加载（宿主接入仍待完成）

- `image_label_assets.cpp` 提供根优先级、Unicode casefold 稳定排序、非递归扩展名匹配、同名首项与失败文件统计，以及保留任意精度坐标的预检；共用已验证 OpenCV ImageLabel，不重写图像算子。
- 官方 Boost.JSON 1.90.0 SAX 解析器支持旧 JSON 的 Infinity/NaN/大整数（`allow_infinity_and_nan`、`number_precision::none`），用原 token 保留精度；nlohmann 仍为协议/DOM。Boost.JSON 单翻译单元静态编译，关闭 MSVC JSON/Container 自动链接，无新增下载或 DLL，沿用已附 BSL 许可。
- `tools/freeze-image-label-collection.py` 从冻结 Git 对象导出 **101 项**，包含6项真实 `.IL` 资源；临时目录前缀是唯一字符串归一化，大整数仍显式编码。`npm run test:image-labels:collection:cpp` **102/102 Node**（含父测试）通过，既有 `test:image-labels:cpp` **305/305**、Release 构建、**7/7 CTest** 通过。
- 新测试先因没有 `image.load_labels` 失败，再发现引号文件名诊断差异；共用已有 ECS Unicode `repr` 后精确一致，未改黄金值。`image.load_labels` 为共用资源检查入口；正式脚本执行仍待完整宿主，不能声称全应用已无 Python。

图像资源集合提交：`b750ee1`。

## 已完成的 FRLG 计算 EXTERN 内核（完整宿主仍待接入）

- `frlg_script_compute.cpp` 保留36个公开函数名/参数/返回值。正常16位RNG字直接调用原有PokeFinder LCRNG/跳步表；负数和越界诊断输入保留旧分字运算，所有中间算术显式mask32，校准/等待/IV范围规则为必要兼容适配。没有另写RNG引擎或新依赖。
- `tools/freeze-frlg-script-compute.py` 从基线Git对象冻结 **4,584次调用**，随机种子731，覆盖int32端点/空IV范围/除零/所有性格/正常游戏数值/100,000步场景。另有4个冻结ECS程序，包含 **4,582次实际EXTERN执行**、完整PRINT输出和除零源码位置；两个早期bare PRINT语料按旧字面文本行为保留，不把它们计为EXTERN执行。
- `npm run test:frlg:script-compute:cpp` 逐调用及重复结果、完整ECS执行输出/错误精确通过；原 `tests/frlg-compute-migration.py` **3/3**（无跳过），Release构建、**7/7 CTest** 通过。新接口实现前已失败，调用绑定使用正式 `RuntimeOptions.extern_functions`。
- `script.compute`/`script.compute_run` 是可重复的检查入口；生产 `ScriptRunner.start` 尚未切换，Seed/数据/目录/文本/野生表、状态会话、宿主生命周期与诊断仍待完成。不把内核用例耗时当作生产性能。

## 已完成的 FRLG 生成项目表查找内核（完整宿主仍待接入）

- `frlg_script_tables.cpp` 读取生成项目已有的 `seed_tables.json`、`python_data.json`、`python_catalog.json`、`python_text.json`、`python_wild_data.json`，保留历史 EXTERN 名称、参数和无效索引哨兵。Seed/目标组合/野生表的 32 位编码和负数取模均显式实现；不把 `python_*.json` 改成新的格式。
- 表快照由 `tools/freeze-frlg-script-tables.py` 从冻结 Python 生成器和正式 `0.0.2.zip` 资源包导出，附资源包 SHA；**50 个回调、125,027 次调用**，覆盖全部 Seed 行/11 模式、386 号范围与名称别名、目标组合键、全部文本、630 野生键/槽边界、负数/无效哨兵/Unicode。另冻结 **68 个** BOM/坏 JSON/缺段/最小 sidecar 变体，期望来自旧 Python 运行时。
- `npm run test:frlg:script-tables:cpp` 通过；实现前入口不存在而失败，随后修复了 UTF-8 BOM、Python 空 sidecar 与 bool→INT 的精确差异。Release `poke-runtime` 构建通过；下一步仍需把这些回调绑定到真正的 C++ 脚本宿主。

原生表检查入口为 `script.tables`，用于冻结差分和资源审计；它不等同于生产脚本运行。表查找通过后继续实现脚本宿主的异步生命周期、控制器请求、视频共享帧、OCR/搜图、取消和 Electron 调用链。

未验证：真实 Switch/采集卡/串口、真实 OCR 识别率和长时间硬件时序。模拟结果必须单独标记。最终仍需枚举模型、DLL、前端和数据资源的实际字节数，以及在隔离目录不带 Python 的运行证据。

模块复用和测试矩阵见 [CPP_MIGRATION_CONTRACT.md](CPP_MIGRATION_CONTRACT.md)。每次阶段提交前更新本文件的结果、命令、剩余项和实际产物位置。

## 2026-10-14 当前接线与宿主审计

- `32ea4c9` 已把 `ScriptRunner.start` 接入 C++，绑定计算、查表和状态回调；此前段落描述的是各提交时的历史状态。该提交的状态宿主测试范围有限，**不能作为完整宿主兼容验收**。
- 继续审计发现仍需补齐旧宿主的回合记录、诊断/日志策略、音频、OCR 名称会话、主反查和时间轴 EXTERN，必须用真实工程及模拟设备/帧回放验证。
- `automation-worker.cjs` 仍启动 `automation_host.py`。BDSP/TID 自动流程及其取消/超时/设备断开路径尚未迁移。
- 未提交的 `frlg_execution_native.cpp` 是不完整生成器草稿，已从 CMake 和生产路由撤下。它遗漏正式模板的多项运行时覆盖；两项手写小模板测试不能证明兼容。需先建立正式脚本包的冻结全文件快照，再完成生成器并恢复接入。

## 已完成的预校准持久化子阶段

- `frlg_precalibration.cpp` 复用 Windows CNG SHA256、Windows 文件原子替换/FlushFileBuffers、nlohmann/json 与已有 ECS Unicode/整数工具，保留上下文键、旧 STARTUP 键升级、marker 优先级、目标出闪证据、范围及失败不修改原文件的行为。
- `tools/freeze-frlg-precalibration.py` 从基线 Git 对象取得 **104 个冻结旧行为样本**，仅规范化 `updated_at`。中文/全角数字、错误 marker、不同机型与入口/流程、旧记录合并逐字段精确通过；坏 JSON/BOM 原字节不变，成功时间戳格式另行校验。
- 正式 `FrlgRngClient.finalize` 已进入原生 `frlg.finalize`。不存在 Python 时成功，未启动旧生成 worker；测试的 Python 路径选择器已移入 `tests/python-reference.cjs`。`prepare` 暂保留明确的旧生成边界，不是失败回退，最终仍须移除。
- Windows x64 Release 全量构建通过；`npm run test:frlg:cpp` **113/113**（含 467 项原计算 hash、104 项预校准）、`node --test tests/frlg-execution.cjs` **20/20**、CTest **8/8**，均无跳过。
- 旧生成器/脚本参考 `node --test --test-concurrency=1 tests/frlg-execution-python.cjs` **6/6**，163.78 秒，包含自适应细分、预校准、OCR 名称与主反查。下一步先冻结真实生成工程、再移植生成器；完整 Goal 未完成。

## 用户要求暂停（2026-10-14）

- 预校准阶段提交：`8347a5e feat: 原生化预校准持久化并验证冻结行为`。相关构建和测试结果见上节；未 push。
- 用户要求先停止、等待后续安排。完整迁移暂停，不能标记完成；恢复必须由用户安排。
- 未提交草稿保留：`runtime/include/frlg_execution_native.hpp`、`runtime/src/frlg_execution_native.cpp`、`tests/frlg-native-execution.cjs`，均未接入 CMake/生产 prepare 或通过正式生成器兼容验收。
- 新增未提交冻结工具草稿 `tools/freeze-frlg-generator.py`，计划使用冻结 Git 旧生成器和正式 0.0.2 ZIP 建立全文件快照。首次运行在创建计划时发现固定 Seed `7422` 对 `lg_nx2` 不可达，已停止；尚未生成 `tests/fixtures/frlg-generator-reference.zip`，不能将计划中的样本数量计为已通过。恢复后先按各游戏冻结 Seed 表选择可达输入，再完成旧基线。
- 用户原有未跟踪 `artifacts/` 未修改、未提交。恢复后先核查工作区，再继续真实生成器、完整宿主/BDSP 流程、最终生产 Python 清理及 Release 验收。

## 2026-10-14 恢复推进：真实生成基线与原生库转换

- 收到继续 Goal 的指令，已核实任务状态恢复为 active，工作区沿用暂停断点；用户 `artifacts/` 不变。
- `tools/freeze-frlg-generator.py` 从冻结 Git 旧实现和固定 SHA 的正式 0.0.2 ZIP 导出 **42 项完整项目基线（21 正常、21 非法参数）**。覆盖正式/时间轴、火红/叶绿、日版御三家、运行选项、校准加载/开关、图鉴确认与用户备注。全量源脚本/库及两份真实 IL 作为生成输入，额外资源复制用中文空格路径验证；不把代表标签计为完整识别准确率验证。
- 冻结工具修正了样本 Seed 跨游戏不可达及遗漏 `lib/tenlines_nx_seed_state.json` 的采集错误；正常场景不成功时现在直接拒绝保存。首次无效的、尚未作为回归依据的输出已丢弃，其他已有黄金文件未改。最终基线重新执行时逐字节一致，用户数据根目录隔离，避免读取开发机下载表或校准。
- 42 项样本存储于 `tests/fixtures/frlg-generator-reference.zip`（6,574,922 bytes），包含去重后的214份实际文件。JSON按结构比较，唯一归一化为私有绝对路径；ECS/备份/资源按完整字节比较，保留Windows行尾。此文件固定旧期望，不意味着完整 C++ prepare 已通过。
- `frlg_project_libraries.cpp` 已迁移 Seed、计算声明、种族/名称、输入目录、显示文本、野生表、状态/BINGO及混合流程库转换。复用原有 nlohmann/json、Windows CNG、ECS Unicode工具与已审计的17份固定声明；自写部分仅为旧ECS文件数据提取和兼容元数据/备份规则。
- `generator-resources.json` 直接保存冻结上游常量/19份ECS文本资源，来源模块SHA及文件SHA已记录；CMake 用 Node 校验，不执行Python。历史 `python_*.json` 和 EXTERN 名称保留为兼容格式，不包含可执行Python。
- `npm run test:frlg:generator-libraries:cpp` **34/34**（32场景+2父测试），逐文件/元数据精确通过；包括自定义名称/别名、非法类型/长度、缺失函数、重复转换/备份保留。先因接口不存在失败，后修复整数AST包装误用于JSON值的差异，未改期望。
- Windows x64 Release 全量构建、**8/8 CTest**、`npm run test:frlg:cpp` **113/113**、`npm run test:frlg:script-tables:cpp`（125,027回调与68变体）通过。新库转换由 `frlg.materialize_libraries` 检查入口执行，等待完整 prepare 调用；未提交的旧生成器草稿继续不接生产。
- 下一步：主模板选项/校准/时间轴、Seed覆盖/共同区/信任门控、主反查及OCR名称转换，逐项与上述完整项目基线对照后接入 `prepare`。BDSP流程、完整宿主和最终无Python发布验收仍待完成。

## 2026-10-14 主反查、细分与OCR名称生成转换

- `frlg_project_overlays.cpp` 实现旧工程的主反查状态桥、既有自适应细分覆盖和OCR名称/遇敌环境转换。沿用已审计FRLG实现、nlohmann/json、Windows CNG、ECS Unicode；9份固定ECS片段直接从冻结源码提取为资源并锁定SHA，无新运行依赖。
- `tools/freeze-frlg-generator-transforms.py` 用21个真实旧生成项目的中间文件运行冻结旧代码，取得49项场景（42正常转换、7错误）。错误用例也保存旧实现写入的备份等文件，比较部分失败行为；不使用原生输出生成期望。重新冻结后已有文件逐字节不变。
- `npm run test:frlg:generator-transforms:cpp` **50/50**（49场景+父测试），完整文件清单、ECS/备份字节、JSON结构与错误消息精确通过。测试先因原生阶段不存在失败；新增实现首次构建出现JSON与字符串比较编译错误，显式读取字符串后修复，无黄金修改。
- Windows x64 Release全量构建、**8/8 CTest**、生成库转换与脚本表查找回归通过。`frlg.materialize_libraries` 已接入 `main_reverse`/`ocr_names` 检查阶段；这仅是生成转换，**不是对应主反查/OCR名称运行时完成，也不是生产prepare完成**。
- 续作：完整主模板配置和覆盖、预校准加载、Seed更新/共同区、资源与manifest组装，对42项全项目黄金逐文件验证，再切换生产prepare。原有未提交 `frlg_execution_native.*` 草稿继续不使用，用户 `artifacts/` 不变。

## 2026-10-14 进度核对与当前暂停点

- 按用户“先停止、等待后续安排”的要求暂停；完整迁移未完成。本次仅核对状态、收取已启动测试的结果和记录断点，不继续实现或切换生产入口。
- 最近功能提交为 `8ae1872 feat: 原生化FRLG主反查与OCR生成转换`。其后的完整生成器 `frlg_project_{template,common,seeds,prepare}.cpp`、内部头文件、资源、冻结工具和测试保留在工作区，尚未提交；原有不完整 `frlg_execution_native.*` 草稿仍不编译、不接生产，用户 `artifacts/` 不变。
- 原生 `frlg.configure_template` 和 `frlg.prepare` 已实现并成功构建 Windows x64 Release。完整生成器此前通过 **42 个冻结场景、43/43 测试**；最后一轮边界修复后，模板 **42 项** 与边界 **19 项** 合计 **63/63 测试（含两个父测试）** 已收取退出码 0。完整42项生成测试尚需在这些最新修复后重跑；最近已完成的 CTest 为 **8/8**，不冒称最终整套回归已通过。
- 边界差分已修复 null 参数诊断、缺字段的错误顺序、缺启动函数的消息及激活 Seed 缓存路径格式，未修改黄金期望。冻结旧实现中“updater 只生成 mode0–9、materializer 却要求 mode10”的缺陷按原行为保留，单列后续修复。
- 主模板复用已有 **Boost.Regex 1.90.0**（自1.77起 header-only、BSL许可、无新增DLL），以支持本机 MSVC 标准库不具备的 multiline 行为；复用表和测试矩阵尚需在恢复时补充这一子阶段。
- 已核实 `electron/frlg-rng-client.cjs` 的 `prepare` 仍启动旧 Python worker，`electron/automation-worker.cjs` 仍启动 `automation_host.py`。新增生成器仅接入原生 RPC，尚未完成正式客户端切换、无 Python 页面集成及本阶段提交，不能称为生产迁移完成。
- 恢复顺序：正式客户端回归先覆盖旧 Python 依赖，再切换 prepare、验证中文隔离目录和真实 Electron 生成/编译/停止路径；补测试命令与契约文档，重跑完整生成及相邻回归后提交。随后完成脚本宿主的回合记录、日志/诊断、音频、OCR 名称会话、主反查与 timeline EXTERN，以及 BDSP/TID 流程、生产依赖清理、最终 Release、同机性能和实际体积验收。
- 实机 Switch/采集卡/串口、真实 OCR 准确率、长时序和受桌面会话限制的前台键盘验证仍未验证。既有单服务测量不能代表最终应用；本轮生成器尚无同条件新旧性能对比。

## 2026-10-14 用户授权继续：完整生成器正式接入

- 用户询问目标是否完成，并明确“没完成的话可以继续”；已恢复推进，Goal 为 active，完整目标仍未完成。
- 完整生成器、资源、冻结工具与原生RPC通过验证；`FrlgRngClient.prepare` 正式使用C++，删除旧Python worker、启动配置及协议解析。调用链保留失效计划、busy、取消/超时后清理与重试；历史JSON文件名不变。
- 新增正式客户端测试先复现缺失Python导致ENOENT，再复现 `plan.json` 错写搜索计数；修复实现，未改变黄金快照。冻结旧host search→prepare额外验证既有生成快照不变。
- 生成/模板/边界/客户端 **108/108**，包含库转换/覆盖转换/流程适配的连续运行 **212/212**；FRLG相邻回归 **113/113**，Release全量构建、CTest **8/8**、前端构建通过。独立中文路径、System32-only PATH、Python不可用时两入口生成和正式脚本校验通过；实际spawn和DLL均无Python/源码依赖。
- 真实Electron页面使用完整0.0.2包，Python路径无效，搜索、生成/编译、模拟视频和控制器启动、停止/释放通过。该测试没有跑完抓捕/反查流程，不替代完整宿主或实机验收。
- 同机生成实测当前C++热请求约1.51–1.59秒，Python约0.34–0.42秒；本模块没有速度收益。原生规划/生成子集68,506,436 bytes，不是最终Electron包。复用、命令、完整测量及旧Seed mode10缺陷见 [FRLG_GENERATOR_CPP_PARITY.md](FRLG_GENERATOR_CPP_PARITY.md)。
- 下一步继续完整脚本宿主（回合记录、日志/诊断、音频、OCR名称会话、主反查、timeline），补历史共同区升级回放和状态接口覆盖，再迁BDSP/TID流程及最终无Python发布验收。原不完整生成器草稿仍不使用，用户artifacts不变。

生成器阶段提交：`0a699b3`。

## 2026-10-14 原生脚本回合与日志策略

- `script_logs.cpp` 复用Boost.Regex、已冻结的ECS Unicode十进制/空白与整数转换，迁移原始输出诊断、compact/full GUI过滤、回合记录和出闪/目标/非目标/细分/校准证据。每个宿主独立记录状态，PRINT、ALERT及状态接口输出均接入同一策略，原始数据先归档再过滤。
- 从冻结Git旧host/回合模块及既有测试取得466种输入，组成12日志流，**2,802次消息、4,912个有序事件**；另由旧解释器实际执行plain/compact/full三个ECS脚本，冻结41个事件。仅规范化绝对时钟；Unicode数字、分行符、非法marker、重复字段和超过int32的计数保留原行为。
- 测试先暴露旧原生宿主缺失round/diagnostic及compact过滤；补齐后 **17/17**，实际ScriptRunner在无效Python路径、原生模拟控制器下精确比较并验证租约释放。冻结工具再运行确认黄金不变。
- 相邻状态宿主/流程适配/控制器和设备测试合计 **51/51**（包含上述17项），Release全量构建与 **8/8 CTest** 通过。该子阶段不代表完整脚本宿主已完成；阶段、预检、OCR及音频诊断与全部游戏EXTERN继续迁移。

日志阶段提交：`a2acebc`。

## 2026-10-14 宿主协议、预检与阶段诊断

- 从冻结旧提交实际执行29个JSONL宿主会话及5组固定时钟轨迹。新增测试先复现预检多发事件、AMIIBO先按键后报错、错误位置缺失、取消误报失败、Unicode别名和源码进度文本差异，均按旧行为修正，未改黄金期望。
- 原生宿主保留全AST AMIIBO拦截、取消/EOF终态、原始源码/Unicode换行、预检/控制器请求回复诊断及两个FRLG阶段标记。取消收尾先解reply锁再取channel锁，避免反向锁顺序。全部通过正式script角色，不依赖Python。
- `npm run test:ecs:host:cpp` **36/36**，重采基线确认不变。日志/状态/设备/流程回归 **51/51**；编译器/执行器内核/隔离校验/完整生成与生成边界回归通过；Windows x64 Release全量构建、**8/8 CTest**、4项编辑器校验Vitest通过。
- 复用已有Unicode/别名/trace、标准十进制舍入和Windows CNG；哈希工具提取为公共`fingerprint`。源码SHA精确，runtimeFiles改记实际EXE/OpenCV/ORT SHA，测试独立验算；实时elapsedMs只验证合法性，固定时钟耗时精确。详见 `ECS_CPP_PARITY.md`。
- 基线采集曾遗漏`runtime/clients`，已在新OCR缺视频用例接受前补齐并重采，旧17会话和5轨迹不变。文档明确记录为采集环境修正。
- 下一步：完整脚本图像/OCR共享帧（缓存、坐标错误与诊断）、音频实验、OCR名称/主反查/timeline；状态接口有int32边界与潜在溢出需补冻结差分。随后BDSP/TID和最终无Python发布/实测。完整Goal保持active，实机验收仍未验证。

宿主协议阶段提交：`af0e048`。

## 2026-10-14 脚本内图像/OCR与共享帧兼容

- `script_video.cpp`分离宿主视频适配，复用既有ONNX Runtime/OpenCV/PP-OCRv6及ImageLabel核心；固定图片通过真实PKFRAME1内存由冻结旧宿主回放，30会话精确通过。没有用新实现生成期望，没有新依赖。
- 修正无帧时静默复用缓存、OCR坐标加法溢出与诊断缺失、多缺失标签、模型/推理/图像事件时钟；所有预检先于控制器租约。每次读取重验时效，同序号新鲜帧允许重复使用。
- `npm run test:ecs:video:cpp`：31回放+1正式客户端隔离。中文独立目录、System32 PATH、无Python，三种识别执行和三类视频失败后按键/租约释放通过；推理开始时取消只允许中性释放，无后续按键。spawn/DLL审计报告见`node_modules/.tmp/cpp-migration/script-video-isolation.json`。
- OCR/图像/集合/宿主/日志/控制器相邻回归 **630/630**，冻结重采不变、全量Release和 **8/8 CTest**通过。一次测试发布器文件占用造成链接失败，退出后顺序重建已通过；以后构建与执行同一EXE的测试保持顺序。
- 仍需OCR名称会话/主反查/timeline、音频实验、状态边界差分、BDSP/TID和无Python最终发布。真实硬件/OCR准确率/长时序未验证，完整Goal未完成。详细比较规则与初采语法样本说明见`ECS_CPP_PARITY.md`。

脚本图像阶段提交：`0b44629`。

## 2026-10-14 OCR名称与遇敌范围会话

- `frlg_ocr_names.cpp`直接复用RapidFuzz C++ 3.3.4单位权重Levenshtein，项目适配保留分数、剪枝、完整候选/诊断顺序、范围切换和清空。沿用已有查表和Unicode能力，无新DLL；固定官方归档及解压文件SHA、附MIT许可，普通构建不使用Python。
- 冻结旧Git及正式0.0.2资源包：**9会话、25,997次调用、29坏/边界快照、8真实旧宿主脚本**。覆盖383名称、固定种子42错字、全部630遇敌表、别名范围/平手/Unicode、开始识别/取消后新运行、实际生成的图像确认包装及遇敌槽加载函数。
- `npm run test:frlg:ocr-names:cpp` **48/48**，旧名称测试 **14/14**，相邻回归 **133/133**、全量Windows Release和 **8/8 CTest**通过。新测试先失败、实现后全精确通过，重采不改变既有黄金行。仅归一化真实耗时和时钟，诊断scores/scoredCount和业务结论不放宽。
- 正式ScriptRunner在中文空格独立目录/System32-only PATH/无效Python下执行；spawn和DLL审计无Python/ORT/开发目录，取消后无X指令、按键中性、租约可重获。坏快照在租约前失败，缺快照不回退。OCR文本与图像判定是固定回放，不替代实机。
- 同机批量热请求：全库10,354调用从1009–1044ms到131–134ms，630表13,860调用从230–265ms到163–172ms。当前EXE 3,774,464 bytes，名称子集EXE/OpenCV/RapidFuzz许可合计67,992,636 bytes，非最终Electron包。详细三轮实测、资源和比较规则见 `FRLG_OCR_NAMES_CPP_PARITY.md`。
- 下一步补齐FRLG流程辅助（包括孵蛋Seed等待）、主反查/timeline共享会话、状态边界差分与音频实验；随后BDSP/TID及最终生产Python入口清理、发布与整体验收。完整Goal保持active，无实机条件项目仍为未验证。用户artifacts及三份旧草稿保持原样。

名称会话阶段提交：`f48c38b`。

## 2026-10-14 FRLG流程辅助与孵蛋Seed等待

- `frlg_script_flow.cpp`共用已验证Seed/Catalog/HEX查表与Boost.Multiprecision，补齐三项纯流程EXTERN。保留首个命中、版本/模式/机型校验顺序、NX偏移、索引校准和两行诊断；中间值/日志使用任意精度，返回ECS后才按原规则回绕。没有新依赖或重写查表。
- 冻结Git旧行为 **5,832调用、9缺表调用、3宿主脚本**；全部物种/方法、两游戏十模式、首末/中间Seed、固定种子731、INT32端点/非法文本/Unicode、错误位置与日志精确一致。`npm run test:frlg:flow:cpp` **5/5**，旧stateful测试 **8/8**，重采黄金不变。
- 最小回归先证明现有原生实现会在缺少`python_flow.json`时仍绑定辅助函数并发送后续X；现按旧宿主sidecar条件绑定，缺失时明确报错，不继续按键。属于纠正迁移实现差异，没有改动冻结旧产品行为。
- 独立中文目录仅EXE/OpenCV/许可/JSON，System32-only PATH，无Python环境；完整差分及实际原生script角色执行通过，模块审计无Python/ORT/开发目录，报告`node_modules/.tmp/cpp-migration/flow-isolation.json`。没有硬件调用的性能优化诉求，完整宿主计时仍待反查/音频完成后统一测量。
- Windows x64 Release全量构建、**8/8 CTest**、状态/名称/日志/表/宿主/生成客户端相邻回归 **105/105**通过。日志`flow-before.log`、`flow-after.log`、`flow-regressions.log`位于`node_modules/.tmp/cpp-migration/`。
- 下一步先冻结/补齐Vote共同区和其他状态边界，再让主反查共享同一Vote会话。时间轴实际由生成ECS及TIME/WAIT执行，需验证真实入口时序，不能凭名称另造缺失模块。音频实验、BDSP/TID和最终发布仍未完成，Goal保持active。

## 2026-10-14 Vote投票与跨轮共同区兼容

- `frlg_vote.cpp`抽出独立VoteSession供正式宿主及后续主反查共同持有；复用已验证计算回调的舍入/MSE、Seed查表、Boost任意精度整数和标准稳定排序，无新库或DLL。删除旧状态模块中可能溢出的int算式，保留非负余数、负索引/slice、首项平手、配置改变但未reset时的IndexError。
- 从冻结旧Git取得 **33连续会话、7,145调用、完整终态及4真实宿主脚本**。包含INT32两端/负周期与窗口、随机731、共同区容量/重复/排序/缺Seed、校准样本和平手。检查端点对超过JS精确范围整数显式编码，正式ECS返回边界保留32位转换；未放宽断言、未更换黄金期望。
- `npm run test:frlg:vote:cpp` **39/39**通过。最小回归先复现缺`python_vote.json`时仍执行原生回调及后续X，现按旧host条件注册，错误/源码位置和后续无按键通过。原stateful测试保留全部断言，只将输入准备为含sidecar的真实工程；CTest内核显式创建Vote，不借此放宽生产条件。
- 正式ScriptRunner在独立中文目录/System32-only PATH/无效Python下执行，模拟原生controller验证失败后中性按键和租约释放。测试等待每个脚本进程实际退出才删自己的临时目录，修正Windows占用导致的EPERM。此为计算/宿主隔离回放，不是实机、最终发布包或完整应用验证。
- 全量Windows x64 Release、**8/8 CTest**、状态/flow/compute/tables/host/logs/生成客户端相邻 **63/63**通过。结果在`node_modules/.tmp/cpp-migration/vote-{build,after,regressions}.log`；`vote-host-before.log`保留修复前失败证据。
- 下一步冻结主反查与自适应细分的逐调用、完整候选/投票状态和真实生成入口，再复用PokeFinder/VoteSession实现。BINGO/孵蛋反查状态边界、音频实验、BDSP/TID及最终依赖审计仍剩余；完整Goal保持active。用户artifacts及三份旧草稿未修改、未提交。

投票阶段提交：`e8155ff`。

## 2026-10-14 主反查与自适应细分正式接入

- `frlg_main_reverse.cpp`共用PokeFinder RNG/跳步、已有36计算回调、Seed查表、Boost及同一VoteSession。只实现旧项目的状态桥/候选规则/既有细分策略，没有新依赖或独立投票历史。
- 冻结 **108连续会话、7旧宿主脚本**，完整比较每个记录操作、候选顺序/终态、全部投票/共同区及细分状态、日志/错误/取消检查点。包含两组已有真实观测的41 Seed×2,001帧×3方法扫描；不虚构后续观测。ZIP 80,691 bytes，重采确认不变。
- `npm run test:frlg:main-reverse:cpp` **117/117**、旧主反查 **14/14**、相邻 **102/102**、全量Windows x64 Release及 **8/8 CTest**通过。新增缺字段回归先发现错误前状态更新顺序差异，修复原生实现，未改期望。测试/log/性能/隔离命令和边界见 `FRLG_MAIN_REVERSE_CPP_PARITY.md`。
- 正式ScriptRunner通过独立中文目录、System32-only PATH/无效Python、实际spawn与DLL审计。模拟控制器验证配置/运行错误后无X、长扫描内部取消后仅中性释放、租约释放及新会话状态重置。正式/时间轴计算桥已执行，完整菜单/捕获/时间轴实时时序未据此宣称通过。
- 同机相同生产宿主输入，大扫描Python7151–7304ms、C++5239–5434ms，约减少26%–27%；小脚本总时长也下降，但started→done含100ms原生进度线程收尾，比旧小脚本慢，单列后续优化。当前EXE 3,978,752 bytes + OpenCV 64,217,088 bytes；非最终Electron包。
- 下一步冻结并补齐BINGO/孵蛋反查边界及生产sidecar条件，随后音频实验、完整FRLG入口/BDSP/TID编排、最终生产Python清理和发布实测。实机条件与旧前台键盘限制仍未验证，完整Goal保持active；用户artifacts和三份旧草稿不变。

主反查阶段提交：`51f3688`。

## 2026-10-14 BINGO完整状态与显示兼容

- `frlg_bingo.cpp`单独持有每次脚本的计数格、文本、TV及稳定簇状态。沿用nlohmann/json/Boost.Multiprecision和标准容器；该部分是专有显示/计数规则，无新库、模型或DLL。原状态模块的不完整内联BINGO类已删除。
- 冻结旧Git **30会话、2,848次调用、3宿主脚本**，涵盖全部32回调、GUI快照和独立文本输出、完整内部终态、随机731、INT32边界、负/零TV周期、极端窗口、Unicode、稳定行/列、范围外计数及清空保留字段。黄金ZIP78,444 bytes，重采确认不变。
- 修复前3个真实生成库宿主场景均失败：原生GUI多输出了应静默的文字表格，缺sidecar仍执行按键，部分辅助回调未更新状态。现与旧行为精确一致，辅助函数实际实现文本/次数状态，未删除函数或更改旧期望。
- `npm run test:frlg:bingo:cpp`对应 **31内核+5正式客户端**通过，旧stateful **8/8**、相邻 **58/58**、全量Windows x64 Release及 **8/8 CTest**通过。前后日志及`bingo-isolation.json`位于`node_modules/.tmp/cpp-migration/`。
- 正式客户端独立中文目录/System32-only PATH/无效Python执行，实际spawn/DLL无Python/ORT/开发路径。超大TV范围增加可中断检查，不改变未取消结果；测试证明回调内部取消不发布半成品表格、不发送后续X、按键中性和租约释放。实机未验证，BINGO不单独声称性能收益，完整宿主/包实测继续后续阶段。
- 下一步：孵蛋反查。已核查旧实现的负索引、HEX解析、RNG推进与初始化错误；其中非法IV范围写入`观察已设置`而不是清空`observation_set`是冻结旧实现可复现缺陷，兼容迁移应先保留并单列，不能静默修复。音频实验、完整FRLG/BDSP/TID编排、最终生产Python移除与发布验收仍未完成，Goal保持active。

## 2026-10-14 孵蛋反查兼容与正式宿主

- `frlg_egg_reverse.cpp`替换旧不完整内联类，复用PokeFinder RNG/跳步、既有性别表和Unicode/Boost整数。核实上游EggGenerator3的排序/遗传移动边界与旧产品不同，保留冻结专有规则，没有照搬导致候选变化。
- 冻结271会话、3,008调用及9个旧宿主脚本，ZIP141,995 bytes；包括266原样旧Python会话及5项独立LCG跳步边界（先18组旧逐步交叉验证），全部候选、内部状态、返回/错误和生产事件精确通过。新样本先复现缺sidecar、负索引/HEX/初始化错误等迁移差异，未放宽断言或修改旧期望。
- `npm run test:frlg:egg-reverse:cpp` **283/283**，旧stateful **8/8**，相邻 **221/221**，全量Windows x64 Release、**8/8 CTest**通过。真实生成库在独立中文目录/System32 PATH/无效Python执行，spawn/DLL审计通过；长扫描中取消后无后续X，按键及租约释放，新会话结果不继承取消状态。
- 同机新进程正式宿主401×401扫描：Python1181–1258ms，C++218–229ms，中位数减少约82%；含启动及模拟控制器，不是实机或最终应用收益。完整测量、复用、精确命令和旧缺陷见`FRLG_EGG_REVERSE_CPP_PARITY.md`及`node_modules/.tmp/cpp-migration/egg-reverse-*.{log,json}`。
- 下一步音频实验：已完整读旧实现/测试，0.85阈值仅诊断，不得参与抓捕或增加控制等待；优先OpenCV DFT和Windows官方WAV能力、既有cpp-httplib读取独立音频进程。之后完整FRLG/BDSP/TID与最终生产Python移除、Release包及全应用依赖验收。Goal保持active，用户artifacts和三份旧草稿不变。

孵蛋反查阶段提交：`614cc3a`。

## 2026-10-14 音频实验与只读PCM消费者

- `frlg_audio.cpp`复用OpenCV DFT/匹配及Windows官方MMIO，`audio_reader.cpp`复用cpp-httplib的既有单包/批协议；`frlg_audio_observer.cpp`负责项目采样门、独立采集/分析线程及关闭。正式C++脚本宿主已接入audioDiagnostic，原WAV复制到EXE旁，无Python资源回退；0.85阈值仍只写日志，不参与抓捕或停止。
- 冻结旧Git **71固定用例、8固定时钟轨迹、25读取会话/38读取**。最终分数/offset/结论/日志精确；内部float32特征/raw score按事前约定≤2e−6，实测最大分别4.885e−7/2.980e−7，完整窗口阈值两侧结论精确。周期音、立体反相、格式/丢包/尾包、Unicode源码门及采集缓存上限均覆盖；重采未改旧期望。
- `npm run test:frlg:audio:cpp` **111/111**、旧音频 **14/14**与reader **3/3**、相邻 **114/114**、Windows x64 Release及 **9/9 CTest**通过。修复前原生宿主忽略开关的失败已保留；启用/禁用控制请求一致，音频进程停止不失败脚本，取消后无后续按键，租约与线程释放。
- 正式客户端独立中文目录/System32-only PATH/无效Python，真实原生script/controller/audio进程，spawn/DLL审计无Python/ORT/开发路径。音频为synthetic、OCR/图像答案模拟，不替代实机。报告`audio-diagnostic-isolation.json`、`audio-numerical-parity.json`位于`node_modules/.tmp/cpp-migration/`。
- 同机三场景诊断窗口JSONL三轮：Python约23–45ms、C++约17–29ms；启动单次370/45ms。EXE4,123,648 bytes，EXE/OpenCV/两WAV子集合计68,637,272 bytes，非完整应用/最终包。完整复用、命令、数值规则与实测见`FRLG_AUDIO_CPP_PARITY.md`。实机准确率及阈值校准仍未验证。
- 下一步完整FRLG正式/时间轴入口的菜单、抓捕、错误/取消与释放回放，然后BDSP/TID流程、最终生产Python启动/资源清理、发布及全应用无Python验证。时间轴是生成ECS的TIME/WAIT，不额外构造Python模块。用户artifacts和三份旧草稿不变，完整Goal保持active。

音频阶段提交：`5fddfe9`。

## 2026-10-14 完整 FRLG 正式/时间轴回放

- `frlg_script_bindings.cpp` 将生产宿主的全部 FRLG 回调注册原样抽为共享工厂，独立测试程序与生产 ScriptHost 使用同一组实现；每次执行独立状态，无新依赖。
- 从冻结 Python 宿主和旧生成器工程录制 26 个完整入口：380,224 条语句轨迹、1,754 相机观测、2,745 请求。完整菜单/HOME、野生/御三家/定点、抓捕、主反查/独立唯一候选/精确校准、取消、模拟断开和超时全部精确。只替换配置与设备/相机/TIME 边界，不裁剪 ECS 函数；旧 HOME 恢复失败仍继续的行为保留。
- `npm run test:frlg:workflows:cpp` 27/27、相邻回归132/132、正式独立视频客户端1/1、Windows x64 Release及9/9 CTest通过。新回放 EXE 使用wmain保证中文路径，仅作测试，不进入发布。完整比较规则、场景差异、命令和日志见 `FRLG_WORKFLOWS_CPP_PARITY.md`。
- 此回放与旧包装器一致声明requiresVideo:false，不能据此声称真实视频预检/租约或实机通过；生产宿主、共享帧、取消后中性输入/租约释放由相邻正式客户端测试另行验证。没有新增性能收益主张，最终应用测量尚未完成。
- 标准npm构建复现PowerShell7模块路径污染Windows PowerShell5.1，Get-FileHash找不到。固定导入当前PSHOME官方Utility模块，不修改环境或绕过哈希；回归先失败后通过，标准全量构建通过。已独立提交 `bcb50d4`，测试 `node --test tests/runtime-build-environment.cjs`。
- 下一步冻结BDSP延迟/TID及完整状态机，再切生产automation-worker；同时整理开发参考工具对已删除pythonPath导出的依赖。最终启动/打包/无Python/体积和整体性能仍待验收，Goal active；用户artifacts和三份旧草稿保持原样。

FRLG完整入口阶段提交：`0b54bf1`。

## 2026-10-14 BDSP延迟估算与TID预览

- 从固定PokeFinder 4.3.2原样导入IDGenerator8/IDFilter等9文件，原55份SHA不变、现64份构建验证。TID分批调用成熟生成器；沿用BlinkRng的时间算式。延迟策略使用现有Boost cpp_rational，项目权重/窗口/平手/归一化适配，不重写分数引擎，无新DLL。
- 冻结530个真实旧Session命令（431延迟、99TID、60精确错误、286,576行ID与到达时间），随机种子731。最大范围0–250000完整比较，所有float时间精确无容差；另直接核对未改动的PokeFinder id8黄金。ZIP7,353,984 bytes；旧delay/ID/TID测试64/64通过。
- 正式automation-worker的delay-estimate/tid-preview已固定使用原生automation角色；其他BDSP命令暂保留显式旧路径，非回退。独立中文目录/System32 PATH/无效Python、真实spawn和DLL审计、错误/立即取消/重复stop/重启与缺EXE不回退通过。
- `npm run test:bdsp:utilities:cpp`最终543/543、0跳过；修复前缺角色/仍启动Python及None诊断差异保留在日志中。
- 原生Release、9/9 CTest、相邻adapters（67 Node+22 automation Python+2图像）及31 RNG通过。真实Electron自动流程页面在无效Python下通过延迟设置和TID预览；整个自动状态机在该页面测试仍为模拟，不能据此声称全应用无Python。
- 同机新进程完整JSONL最大TID预览中位数从4981.8ms到3450.5ms（约减少30.7%）；小请求约从282–390ms到50–83ms。EXE4,237,824 bytes，工具EXE/OpenCV子集68,454,912 bytes，非最终包；三轮数值、命令/许可证/验证边界见 `BDSP_UTILITIES_CPP_PARITY.md`。
- 下一步：修正旧BDSP参考测试路由，冻结完整TID/定点状态机、脚本参数转换、计时/判闪/缩放与捕获服务回放，再接原生automation宿主。最终生产Python清理、Release分发、全应用无Python及实机验收仍待完成。用户artifacts和三份旧草稿保持原样，完整Goal active。

BDSP工具阶段提交：`ca11982`。

## 2026-10-14 BDSP参考测试来源修正

- 旧`test:automation:reference`把带本地`requested_advances`、`record_shiny`扩展的当前测试直接用于更早的上游，三条失败已最小复现；原baseline日志保留，不改上游实现、黄金数据或业务断言。
- `tools/test-automation-reference.py`分别运行原样上游测试+固定`494793ed`源码，以及本项目全部当前测试+冻结`3f2916c8`源码。临时副本仅重定位脚本/Project_Xs/时序证据路径，并用AST逐条核对Assert没有变化；每组独立进程，防止模块缓存串用。
- `npm run test:automation:reference`：上游407/407、本项目439/439，均0跳过。`node --test tests/automation-reference-routing.cjs`先失败后1/1通过，确认旧出错的全部三条扩展断言在正确冻结应用上执行，上游对应原断言也执行；未用skip消除失败。
- 锁定66份上游指纹保持通过。日志`bdsp-reference-{routing-before,routing-after,baseline}.log`位于`node_modules/.tmp/cpp-migration/`。这是测试路由修复，不是产品语义改变，也不代表这些旧Python状态机已原生化。下一步继续完整BDSP/TID状态机与服务边界。

## 2026-10-14 BDSP对白服务与生产判闪校准

- `bdsp_dialog.cpp`迁移双阶段关键词计时/归一化/超时事件及缩放恢复；复用ECS Unicode、OpenCV、官方Win32 Base64、标准线程/条件变量与原JSONL。`automation_host.cpp`接入正式calibrate，共用原生共享帧和独立OCR服务，无新DLL。缩放核心已差分，完整自动状态机仍待接入。
- 冻结433服务/时钟项+11真实共享帧/坏响应会话；111时钟项直接调用固定CPython官方 `_PyTime_AsSecondsDouble`。核实Python3.12使用GetTickCount64，按原纳秒中间转换保留舍入；视频QPC不变。所有固定时间/事件/错误/请求全精确，无容差，重采不变。
- 最小失败先复现生产仍Python、随后原生坏OCR类型诊断/异常层级及映射销毁WinError差异；修原生代码，未修改旧期望。`test:bdsp:services:cpp`457/457、旧39/39、相邻546/546、最终工具543/543、adapters67 Node+24 Python、全量Release及9/9 CTest通过。
- 实际React校准按钮及采用建议阈值的4条路线通过；3张旧模型冻结合成图、8次真实ORT结果精确，生产automation/OCR/PKFRAME1均原生。中文独立目录/System32-only PATH/Python不可用、spawn/DLL审计及取消/EOF/非法输入/迟到回复/进程退出恢复通过。模拟图片不代表实机，完整BDSP流程仍Python。
- 同机新进程固定图/脚本化OCR答复，校准总时长中位数从约653/545ms降至187/153ms；主要减少启动开销，不是完整识别/游戏性能。EXE4,285,440 bytes+OpenCV64,217,088 bytes，校准worker子集68,502,528 bytes，非最终应用。完整复用/测试/测量/边界见BDSP_SERVICES_CPP_PARITY.md。
- 下一步完整TID捕获→搜索→等待→取名及定点/御三家状态机、并发判闪/反查，然后清除生产Python启动与打包依赖，最终Release分发/全应用实测。用户artifacts和三份旧草稿原样保留；完整Goal active，实机与最终分发仍未验收。

## 2026-10-14 完整BDSP TID生产迁移

- `bdsp_capture.cpp`复用OpenCV/BlinkDetector/Project_Xs恢复/PokeFinder；`bdsp_munchlax.cpp`让预览/实时等待共用计数器；`bdsp_tid.cpp`迁移专有阶段/日志/重试/停止。正式`kind:tid`已切原生automation，script请求由既有原生ECS/独立控制器执行；没有新库或DLL、没有失败后Python回退。
- 冻结旧Git31捕获场景（实际PNG/最多31,534帧）、73完整Runner轨迹与6完整Session。所有事件/候选/请求/时钟/等待诊断/错误/最终counter精确；旧空结果/负触发重测和正常取名后完成行为保留。测试EXE只注入相机与clock，不替换算法/宿主，不能据此声称实机通过。
- Windows x64 Release与9/9 CTest、前端构建通过。TID最终93/93，捕获/工具/TID合并659/659，相邻服务/眨眼472/472、adapters67 Node+24 Python、旧TID/ID23/23通过。补command优先于kind的2项旧黄金，已先复现错误分派并修复；旧530项工具黄金逐项不变。
- 真实React开始/停止、9行ID、完整原生Session+真实ECS/mock串口通过；生产EXE/PKFRAME1采集取消、挂起请求/迟到回复、EOF/非法JSON、意外退出恢复/缺EXE失败、持B取消后无X且按键/租约释放、控制器断连重连均通过。中文独立目录、System32 PATH、无效Python，spawn/DLL审计通过。完整成功使用固定相机/clock测试EXE，生产EXE另验真实共享帧，范围如实区分。
- 同机新进程完整固定31,534帧工作流，Python中位数2030.005/1894.726ms、C++836.993/760.609ms，减少58.8%/59.9%；这是同一宿主的回放开销，不是游戏时间收益。EXE4,434,944 bytes+OpenCV64,217,088 bytes，子集68,652,032 bytes，非最终包。详见`BDSP_WORKFLOWS_CPP_PARITY.md`及`bdsp-tid-performance.json`。
- 下一步：完整定点/御三家Runner、脚本参数/校正/过场/逃跑/反查与并发判闪。已读取models和runner前380行，后段分批读取不能依赖被截断输出；生产`kind:static`仍Python。之后setup/资源/开发oracle入口清理、最终Release分发/全应用无Python和整体测量。Goal active；用户artifacts与三份旧草稿不变，实机仍未验证。

完整TID阶段提交：`1ab0865`。

## 2026-10-14 定点状态机继续实施（未提交、未切换生产）

- 已完整读取旧Runner（至1930行）、scripts/models、宿主starter/shiny/monitor/reverse与StarterFlow。新增`bdsp_scripts`/`bdsp_static_core`/`bdsp_static`；复用Boost.Regex/Multiprecision、ECS Unicode、PokeFinder BlinkRng与现有TimelineClock，无新增DLL。
- `tools/freeze-bdsp-static-core.py`冻结1,195项，ZIP69,839 bytes；参数/决策/线性与时间轴、Unicode/重复声明/全部旧脚本/INT32及大整数、取消精确通过，`npm run test:bdsp:static-core:cpp` **1,196/1,196**。旧脚本/Runner146/146；相邻眨眼/ECS/日志/TID96/96及9/9 CTest通过。
- 首次时间轴采集保留了可变heap引用至最终序列化，原1,149黄金逐项不变，测试回放对应原延迟序列化；另新增46项即时深拷贝队列快照。二者均比较完整事件，唯一结构归一化是按(time,type,sequence)排列heap，时刻与RNG精确。不是修改黄金消除失败。
- `tools/freeze-bdsp-static.py`冻结139条完整服务轨迹，ZIP63,735 bytes；`npm run test:bdsp:static:cpp` **140/140**，包含脚本/捕获/校正/过场/等待/动态调整/逃跑/反查/多轮/同步双表/延迟冻结/服务失败/取消及御三家服务边界。初采部分停止phase未实际到达，保留原样并新增7条带“必须触发停止”断言的路径；重复输入赋独立ID，旧期望不变。
- 旧“动态调整后等待1帧”消息与实际没有sleep的行为不一致，兼容实现按实际行为保留，不在迁移中顺带修复。随机场景0/8在40步仍未终止是旧软件等待的状态振荡，原样保留、未宣称这些场景成功完成。
- 仍需御三家真实接管/observer、并发判闪及反查Session冻结与实现、正式kind:static接入、React/共享帧/原生ECS/控制器/无Python隔离验证。之后完整Release发布、全调用链与资源审计/性能体积。Goal active，用户artifacts及三份旧草稿保留。
- 当前代码全部未提交。日志在`node_modules/.tmp/cpp-migration/bdsp-static*`。共享TimelineClock变更已通过手动Blink回归；新增static代码用独立测试EXE，尚未声明生产定点迁移完成。

## 2026-10-14 定点服务与宿主继续接入（未提交）

- 御三家50旧样本（含29流程、12文本、9逐像素裁剪）51/51通过，observer13轨迹+真实线程测试15/15通过。后台读取不占计时锁，暂停恢复丢弃旧代次，关闭不阻塞关键按键；宿主取消挂起请求后join，已结束的观察器在下轮回收。
- `bdsp_reverse.cpp`复用PokeFinder原样State::updateStats和既有OCR中文表；2,072项个性/完整Session.reverse/search服务记录，2,073/2,073通过。包含最大值同分/负EC/短IV/超byte兼容、候选顺序/重复、三次扩张、负delay过滤与超过int64中间值。反查延迟运算用Boost任意精度，无新DLL。
- `bdsp_shiny.cpp`共用已验证关键词计时，标准线程包装只负责完成/错误/等待。48旧调度轨迹+采集证据检查50/50通过。初采混用了导入时绑定的真实时钟，原`bdsp-shiny-reference.zip`48项原样保留；修正显式monotonic边界另存`bdsp-shiny-clock-reference.zip`，所有输入逐项覆盖，不修改产品算法或断言。详见BDSP_WORKFLOWS_CPP_PARITY。
- `automation_host.cpp`接入完整StaticRunner/御三家/判闪/反查，reader仅提交取消/匹配battle，只有主工作线程修改Runner；结束前取消所有pending并回收后台线程。18条冻结完整Session、真实19,019帧匹配/恢复/等待/脚本/判闪/反查/记录，19/19精确通过，ZIP73,567 bytes。
- Electron自动worker现在统一启动原生automation，无失败后Python回退。新测试先复现static仍调用开发Python，再切换。独立中文目录/System32 PATH/无效Python、实际PKFRAME1采集和DLL审计、真实并发脚本/OCR停止/EOF/坏JSON/进程退出/迟到回复/游走battle ID/新会话通过，client12/12。成功并发轨迹使用同一Session测试EXE的固定相机/clock；实机和最终包未验证。
- 正在补：御三家完整宿主的后台OCR/控制接管验证、实际React定点页面/原生RNG/ORT/ECS/控制释放；之后全量Release/相邻回归、同机性能、阶段提交。生产setup与开发参考pythonPath导出尚待移出，最终分发/全应用依赖和整体体积未完成。Goal active；用户artifacts及三份旧草稿保持不动。

## 2026-10-14 定点/御三家阶段验证完成

- 御三家完整Session真实后台线程5/5：12次按键、定位→选择→双区域判闪→反查保存，观察中/按键中取消及定位失败均通过。测试只在对白识别阶段放慢虚拟时钟，让后台OCR有调度机会；暂停观察器的时间轴阶段保持虚拟推进。产品时钟和按键规则未改，实机未验证。
- 实际React定点页面完成原生PokeFinder的11候选、真实ORT两张固定图片、ECS/mock串口及完整Session，逐项对照旧识别黄金。生产EXE另验证真实PKFRAME1采集取消、持B时停止无后续X、租约释放、断连失败/重连成功；中文隔离目录、System32-only PATH、无效Python和spawn/DLL审计通过。成功回放仍使用测试EXE固定相机/时钟，测试EXE不分发。
- 先复现超大正负`_闪帧`在过滤/请求计算中溢出或截断，新增10条旧Runner黄金；复用Boost任意精度修正，149轨迹+父测试150/150。时间轴增加3条旧INT64/80位帧数黄金，共享计数器改任意精度。即时复制采集阶段误把十进制标记dict重新传给旧int()的3条错误证据原样保留并单列，核心共1,198条有效旧行为+3条采集器证据，测试1,202/1,202；不是把这些错误当作产品期望，详见专文。
- 最终组合回归中其余2,929项全部通过；修正上述3条采集器证据的比较路由后核心1,202项单独通过，共4,131项无跳过。Windows x64 Release、9/9 CTest、67 Node+24旧Python适配器、282/282 Vitest及实际React验证通过。日志位于`node_modules/.tmp/cpp-migration/bdsp-static-*`；核心边界最终日志`bdsp-counter-integer-after.log`。
- 同机同输入新进程交替三轮，19,019帧完整定点宿主：普通非闪Python中位数2426.077ms/C++630.342ms；反查扩张2345.068ms/600.398ms，减少74.0%/74.4%。全部2,991/3,007事件先精确核对；外部OCR/search/script答案固定，非游戏时间或实机提速。生产EXE4,850,176 bytes，EXE/OpenCV子集69,067,264 bytes，仍非最终应用。
- 下一步：移除生产pythonPath/setup依赖，修复开发oracle工具入口，采用成熟Electron打包工具建立明确资源清单；构建完整Windows x64分发并完成全调用链隔离、依赖与体积审计。Goal保持active；用户artifacts和三份旧草稿未动，不push。

定点阶段提交：`868f382`。

## 2026-10-14 生产启动与开发参考分离

- 移除Electron最后的pythonPath导出；新增`runtime-path.cjs`共用Node path和Electron官方app.isPackaged，生产只选择resources/runtime，开发使用原有Release目录，保留显式AUTO_POKE_RUNTIME覆盖；缺文件不回退。全部角色已接同一解析器，无新依赖。
- `setup:runtime`只运行原生构建。旧安装器移为`setup-python-reference.ps1`/`setup:reference`，历史setup-script-host手动入口转调原生构建。开发解释器解析移至tools；修复planner对照/脚本包检查对已删除生产Python接口的引用，保留tests兼容导入。
- 两条生产回归先失败后通过；原生客户端64/64、adapters67 Node+24 Python、实际React定点页、标准setup:runtime通过。planner两场景真实旧源码对照通过；FRLG0.0.2和BDSP阿尔宙斯0.0.4在临时目录安装、全部入口原生编译及旧标签检查通过。取消预检测试从已失效pythonPath桩改为观察实际spawn，保留原断言。
- 只读审计确认本机ignored start-gui.bat只调用npm/dev，无Python；未修改用户启动文件。C++运行源码没有CreateProcess/ShellExecute/system/popen启动另一个解释器。生产依赖最终证据仍以分发目录审计为准。
- 下一步复用官方`@electron/packager 20.3.0`（BSD-2-Clause）及`@electron/asar 4.3.1`（MIT），保留锁定Electron44.4.3，采用明确应用资源清单及EXE/DLL外置；记录分发许可与对应源码、x64依赖、隔离主要功能及实测体积。最终包和实机尚未验收，Goal active。

生产入口清理提交：`10deb95`。

## 2026-10-14 完整Windows分发（进行中）

- 使用官方Packager20.3.0、锁定Electron44.4.3、Playwright Core1.64.0、Acorn8.19.0及既有fflate；本机TypeScript7不暴露旧AST API，依赖闭包审计采用成熟Acorn解析器。白名单复制app/native数据，原生C++需读取御三家内置ECS，故明确asar:false，不保留直接asar开发依赖（packager传递依赖不变）。
- `package:win`构建并生成独立版本目录/ZIP；`audit:release`用VS官方dumpbin检查x64、普通/延迟DLL、包内VC CRT、文件SHA/体积和Electron require闭包。VC143来自VS Redist正式x64目录14.44.35112，禁止从开发机System32借用CRT。
- 补OpenCV/第三方、PokeFinder、原生GPL、nlohmann/json、cpp-httplib及前端/Node许可；源码ZIP仅在已提交、无tracked改动的构建生成，未提交review构建如实标dirty。源码参考与生产ZIP完全分开。
- 验收矩阵G02/G03已明确成品输入/比较方式，尚未运行。计划真实main/React/IPC、RNG/FRLG生成/ECS/ORT/图像/眨眼/BDSP工具与流程取消、synthetic video/audio/mock串口、配置重启，以及进程/DLL审计。实机仍未验证。
- npm audit已有3项开发构建依赖告警（concurrently/shell-quote、source-map-js），不进入白名单Node运行模块ws/fflate；未执行无关audit fix或升级。具体报告node_modules/.tmp/cpp-migration/release-npm-audit.json。
- 首个review包`release/0.1.0-win-x64-kGBo4M`：706文件/31 x64二进制，目录514,638,304 bytes、ZIP226,481,651 bytes；所有普通/延迟依赖通过，另有两个早期打包失败staging目录。最终提交后需重建干净源码ZIP。产物不会进入Git。
- 成品正向主链已通过至完整生成文件比较：真实main/React、10原生角色、旧OCR/IL/ECS黄金、独立音视频/控制器、BDSP两类捕获取消、F24钩子生命周期、FRLG实际搜索/生成/运行/停止。测试使用校验SHA的原0.0.2完整包1154标签；生成快照独立使用原冻结精简输入，不改黄金。正在完成重启/缺模型与缺EXE负例及一次完整串行验收。
- 测试驱动修正了packaged EXE忽略-r、Playwright隔离evaluate没有require、Electron自身内建cache条目、短命进程退出采样等边界；通过官方--user-data-dir和独立APPDATA/LOCALAPPDATA隔离，观察器在运行中注入，无业务替换。旧PRINT字面量/换行行为不能凭C++惯例编写期望，最终直接复用冻结ECS语料。初次profile断言已在任何功能操作前失败并退出；后续全部使用独立配置。
- `test:production`3/3、`test:scripts:repository`42 Node+27 Vitest、另两个FRLG入口（含原467黄金）通过。全量标准test:runtime和最后同机基准待顺序执行。用户artifacts和三份旧草稿未改、不提交；Goal仍active，真实硬件/旧历史独立样本未验证。

## 2026-10-14 最终回归与分发收尾

- 首轮完整review成品12组通过，证据在`release/0.1.0-win-x64-kGBo4M/verification-URW7Vj`：35个原生子进程/10角色、31次模块采样、stdout非JSON为0、退出后子进程为0。测试随后增加正式的所有子进程退出断言，最终包必须重新运行。
- 标准runtime回归复现脚本宿主在已关闭视频映射上只报`Cannot open frame mapping`，丢失旧Windows错误码。冻结`3f2916c`新增一条最小会话，确认只有`script.done failed/[WinError 2]`、没有控制权请求；原29条期望不变。新回归先失败后通过，日志`missing-frame-before.log`/`missing-frame-oracle.log`，未放宽原runtime断言。
- 复用BDSP已有官方FormatMessageW适配，提取共用兼容诊断；脚本映射打开/读取应用该格式，通用原生消费者错误保持原协议。Release通过，修复后611 Node（宿主37、runtime53、图像32、BDSP服务457、捕获32）+9 CTest+8开发Python参考全通过，0跳过。本地提交`e130b89`。
- 13个早期失败成品测试临时目录均核实为本任务复制品、保有verification报告且无进程使用；删除操作被自动审批审查以`blocked by policy`拒绝，未删除、不换通道重试。目录保留在系统Temp；源码/用户artifacts未受影响。
- 同机串行性能复测进行中；原始阶段数据已保存在review目录`previous-benchmarks`。下一步提交已验证分发代码，干净提交重建并附对应源码ZIP，再复跑全成品验收。
- 同机四组复测通过：慢搜索热均值约92.4倍加速，OCR冷启动明显缩短/热推理接近；定点会话中位减少73.6%/75.0%。FRLG正式/时间轴热生成仍慢4.06/3.87倍，保留完整原始三次数据和所有文件校验，详见CPP_MIGRATION_RELEASE.md。
- 重新尝试前台键盘验收，先发现旧测试强制app.isPackaged后仍依赖源码回退；为该测试显式指定已构建EXE，恢复真实controller连接。之后仍因独立窗口不能获取OS前台而在注入前断言失败，未放宽/跳过，键盘完整前台仍未验证。只读枚举仅有Webcam/DroidCam、麦克风和5个蓝牙COM，没有目标采集卡/已确认控制器。

## 2026-10-14 最终交付及真正阻塞

- 分发实现提交`baf28b4`，诊断修复`e130b89`；干净提交构建`release/0.1.0-win-x64-NjDFmD`，与该提交对应的源码ZIP同时交付。没有push。用户artifacts和三个未跟踪草稿原样保留。
- `package:win`/`audit:release`/`test:release`成功：706文件/31个x64二进制，目录514,639,375 bytes、ZIP226,482,469 bytes、源码ZIP60,710,986 bytes；Windows .NET独立校验全部ZIP条目尺寸/SHA与运行目录一致，源码1,529文件与Git树一致。原生EXE4,851,200 bytes/SHA与最终性能复测一致。
- 12组真实main/React/IPC及原生服务隔离验收通过，35子进程/10角色/31次模块采样、stdout非JSON0、退出后存活0；截图已检查。新独立profile、System32-only PATH、无Python、缺资源不回退、配置/原脚本/生成工程重启均通过。证据在`verification-cbZshU`，基准/前后失败证据复制到发布目录`benchmarks`和`validation-logs`。
- 可在当前机器完成的软件迁移、回归、构建、分发及测量已交付。完整Goal**仍未完成**：真实Switch/采集卡/串口固件、真实录像OCR/眨眼准确率、长期时序/拔插；可交互前台键盘测试；更早历史工程独立样本仍未验证。原有script-editor compact-height在新/旧宿主均失败的UI/环境问题单列保留。不得把模拟或专项通过写成这些项目通过。
- 后续恢复从CPP_MIGRATION_RELEASE.md的“未验证与复现要求”开始；接入目标设备/可交互桌面及带标注的录像、历史工程后继续验收。不要重复迁移已完成模块或改写黄金样本来结案。

## 2026-10-14 整合 main 的既有御三家修复

- 用户先授权推送迁移分支并暂停实机验收，随后明确要求推送到main。原迁移分支`665ff56`已推送并保留；本地整合分支将39项迁移提交rebase到`origin/main=f664079`，保留`7cbf704`实测确认时序与`f664079`反查0.0.5脚本。没有文本冲突，range-diff仅有.gitattributes上下文变化。
- 语义检查发现C++确认脚本仍为旧30ms序列；main的Electron/Python已使用50ms点击以及800ms、100ms松开等待。此次仅同步既有main行为，不另行更改流程时序或delay策略。
- `tools/freeze-bdsp-starter.py --main-timing`从固定`f664079eb145504bde8f0f0e679fe6a511f1c5e7`的Python与测试帮助函数重新执行50项，独立保存`bdsp-starter-main-reference.zip`。旧50项黄金ZIP保持原字节；测试逐项确认两个基线仅14个成功流程的最终脚本改变，其余输入、事件、按键、时钟、RNG状态、错误、Unicode和像素全部不变。
- 在C++修复前执行新增回归，14个成功流程精确失败于旧30ms返回值，其余36项与基线差异检查通过；失败实际/期望保存在`node_modules/.tmp/cpp-migration/bdsp-starter-*.json`。修复后验证结果另见本节续项。
- 原交付ZIP仍对应`baf28b4`，不含此次main上已有的两项修复及C++同步。该ZIP的已测体积/性能/验收记录只代表原交付；使用整合后的源码运行或重新执行`npm run package:win`获取新的包，不能把旧ZIP称为main对应产物。实机/真实样本/前台键盘验收继续由用户完成，完整Goal保持暂停。
- 修复后`build:runtime`完整Windows x64 Release与`build`前端/TypeScript均通过；`test:bdsp:starter:cpp`72/72、`test:automation:adapters`67 Node+24 Python、旧御三家参考38/38、`test:runtime`53 Node+9 CTest+8 Python、`test:scripts:repository`42 Node+27 Vitest、`test:production`3/3全部通过，无跳过。内置反查SHA核对为`0ffc05b35a37fdf8dcae749e8c81332b847ed6a79ead8b8772c35320af26c442`；旧御三家黄金未修改。
