# FRLG OCR 名称会话原生兼容

生产 `ScriptHost` 使用 `frlg_ocr_names.cpp`，只在项目存在 `python_ocr_names.json` 时绑定原有六个 EXTERN。历史 sidecar、`python:` 来源字符串和 GUI 事件保持兼容；这些名称不启动解释器。每次运行拥有独立的候选和遇敌范围状态，与本次运行的查表回调共用数据。

## 复用与行为契约

- 通用编辑距离直接使用 [RapidFuzz C++ 3.3.4](https://github.com/rapidfuzz/rapidfuzz-cpp/tree/v3.3.4) 的 `levenshtein_distance`，默认插入/删除/替换权重均为 1、无 cutoff。输入先由已有 ECS Unicode 工具转为码点，不按 UTF-8 字节计算，不新增大小写或空白预处理。
- RapidFuzz 为 MIT/header-only，无新 DLL。`tools/setup-native-rapidfuzz.ps1` 核验官方固定 ZIP SHA256 及已解压的头文件/构建文件/许可；`npm run build:runtime` 自动安装。Release 附 `licenses/RapidFuzz-LICENSE.txt`。既有 OpenCV/ORT 推理实现不变。
- 得分奖金、长度/bigram 索引、可证明下界剪枝、前六初选、1000 分范围/前八候选、数据库顺序平手、尼多兰别名为本项目规则，按冻结旧实现适配。诊断中的完整 scores、scoredCount 和 mode 同样精确匹配。
- 当地遇敌范围遍历全部 100 个百分位，保留所有可达物种；不按概率偏置，不排除稀有种。当地候选全保留供图像确认，别名不能逃出范围。缺失或不完整数据清空限制并发出旧 reason；切换场景、开始识别时清空旧候选。
- 使用已有 nlohmann `ordered_json` 读取名称快照，保留旧版对字符串/对象 iterable、重复首项、布尔版本的兼容。错误适配保留冻结坏快照的类型、消息和 Unicode 字符位置，不自建 JSON 解析器。

## 冻结资产与执行

`tools/freeze-frlg-ocr-names.py` 从 Git 基线 `3f2916c806a031de94b1380cac6dbbd9747fb6c1` 和正式 `0.0.2.zip` 导出；资源包 SHA 记录在 `tests/fixtures/frlg-ocr-names-reference.json`。已有冻结行重采时必须逐项不变。

| 用例 | 输入与旧期望 | 比较与命令 | 状态 |
| --- | --- | --- | --- |
| C08 名称会话 | 9 会话、25,997 次调用；383 名称、随机种子42错字、Unicode/长度端点、稳定平手、别名、630表、坏/缺数据、状态清空 | `npm run test:frlg:ocr-names:cpp`；所有结果和诊断逐字段精确，同进程重复会话结果相同 | 通过 |
| C09 名称快照 | 29 个版本/根类型/坏JSON/BOM/Unicode/1..31字符/1000项/重复/历史iterable输入 | 同上；错误类型及字符位置精确，成功结果精确 | 通过 |
| B08/C10 真实脚本链 | 8 个冻结旧宿主脚本；原生成的名称/图像确认函数、真实遇敌槽加载函数、稀有种、回退受限、上轮状态、预检失败/缺sidecar | 同上；正式ScriptRunner执行，相同业务日志/诊断/位置/结束状态 | 通过 |
| G08 隔离部署 | 中文空格目录，只有EXE/OpenCV/许可/JSON/ECS；System32-only PATH、无效Python路径、空PYTHONPATH/VIRTUAL_ENV | 同上；实际spawn和已加载模块审计，无Python/ORT/开发目录；取消后无X指令、按键归零和租约重获 | 通过，模拟控制器 |

共 **48/48 Node 测试**（包含父测试）。旧 `tests/frlg-ocr-names.py` **14/14** 通过。实现前新测试因缺失入口失败，日志 `node_modules/.tmp/cpp-migration/ocr-names-before.log`；实现后日志 `ocr-names-after.log`。隔离报告 `ocr-names-isolation.json` 位于同目录。

确定性输出不使用容差。唯一数值归一化是实测 `elapsedMs`，同时要求有限且非负。宿主比较去除绝对时钟和客户端 runId；已有宿主套件负责精确消息结构/源码指纹与10Hz进度，当前脚本测试比较完整业务事件顺序和源码位置。Electron 原有终态空 `message` 与宿主省略字段作明确等价处理。冷/热测试均创建新会话，无结果缓存。

冻结工具初次运行发现测试自身误写 `IMPORT "lib/名称确认.ecs"` 和 STRING 复用 INT 变量，均在接受期望前按真实 ECS 语法修正；没有修改已保存的黄金行。后来新增 id20 的真实3号道路用例，明确覆盖 `scoped_alias`，原 id3 用例原样保留。

## 验收范围

图像确认结果和OCR文本在本套件中为固定 ECS 回放；实际ORT/共享帧推理由 `npm run test:ecs:video:cpp` 覆盖。模拟不替代真实设备、真实OCR准确率或长时间时序验证。完整游戏反查/timeline、音频实验和BDSP/TID仍待迁移，整个应用的无Python生产发布尚未验收。

## 实际验证与测量

Windows x64 Release全量构建、8/8 CTest通过。计算/查表/状态/日志/宿主/图像共享帧/真实生成器及客户端相邻回归 **133/133**，日志 `node_modules/.tmp/cpp-migration/ocr-names-regressions.log`。冻结工具重采不变。构建未引入本模块编译警告，原有状态模块整数转换警告另列后续审计。

性能命令为 `npm run benchmark:frlg:ocr-names:cpp`。2026-10-14，Windows 11 Home China、i7-11800H，同机器同JSONL输入，冻结旧Python与C++各测首请求（含进程启动）和两个热请求；完整结果和诊断在计时外核对。每个请求包含创建会话、读表、全部调用和诊断序列化，没有结果缓存。

| 批量输入 | Python 首次 / 热1 / 热2，ms | C++ 首次 / 热1 / 热2，ms |
| --- | --- | --- |
| 全库/固定错字/Unicode，10,354调用 | 1559.913 / 1043.517 / 1009.168 | 184.254 / 134.250 / 131.241 |
| 全630遇敌表，13,860调用 | 602.091 / 265.147 / 230.288 | 198.360 / 172.114 / 162.757 |

热请求分别约7.7倍和1.4–1.5倍提速，只表示本模块批量协议测量，不是包含推理/硬件的端到端速度。原始报告 `node_modules/.tmp/cpp-migration/ocr-names-performance.json`。

实际文件大小：`poke-runtime.exe` **3,774,464 bytes**、既有OpenCV DLL **64,217,088 bytes**、RapidFuzz许可 **1,084 bytes**；这三项合计 **67,992,636 bytes**。RapidFuzz无运行时DLL；该数字不含模型、JSON/ECS项目、其他许可及Electron，不能当作最终发布包体积。
