# BDSP 延迟估算与 TID 预览迁移

延迟估算与 TID 预览已完成差分并切换正式 Electron worker；完整自动流程/实机验证不在本子阶段完成范围内。

## 先定复用方案

| 旧职责 | 采用实现/版本/来源 | 兼容性、许可证和部署 | 必要项目适配 |
| --- | --- | --- | --- |
| `gen8_id/generator.py` | 既有固定 PokeFinder 4.3.2（`2d5c6af`）的 [IDGenerator8](https://github.com/Admiral-Fish/PokeFinder/blob/2d5c6afed9240f2bdb98634b5b8b1fab352aefa5/Core/Gen8/Generators/IDGenerator8.cpp)、IDFilter、RNGList、Xorshift | 上游生成次数为半开范围，旧preview先+1；sidtid跳过0及TSV公式一致；GPL-3.0-or-later，直接编译原文件、附原许可/来源，无新DLL | JSON字段、seed输入诊断、旧范围包含端点；分批取消保持每个advances结果 |
| `delay_strategy.py` | 既有 [Boost.Multiprecision 1.90.0 cpp_rational](https://www.boost.org/doc/libs/1_90_0/libs/multiprecision/doc/html/boost_multiprecision/tut/rational/cpp_rational.html)、标准容器 | 精确任意精度分数，BSL-1.0，现有固定SHA/头文件/许可，无新DLL | 按冻结旧实现保留每轮总权重1、窗口/排除、平手选择/半入舍入、输入校验；没有可直接替代这些项目策略的原生组件，不重写分数引擎 |
| `predict_tid_elapsed_seconds` | 已有PokeFinder/BlinkRng和Project_Xs时间规则 | 沿用GPL/MIT；相同double运算顺序，无新依赖 | 当前帧为0、每次小卡比兽眨眼1帧、间隔3–12秒+0.285；不借迁移改时序 |

## 固定契约与测试矩阵

冻结源 `3f2916c806a031de94b1380cac6dbbd9747fb6c1` 的真实 `automation_host.Session.run`，随机种子731。黄金值来自旧Git，不使用新实现。所有结果、候选行/顺序、状态/使用轮号、错误类型和消息精确比较；double到达时间也先要求精确，无容差。重采必须保证所有已有黄金行不变。

| ID | 输入 | 预期/比较 | 命令 | 状态 |
| --- | --- | --- | --- | --- |
| A12-delay | 431命令：八策略和别名、双候选策略、权重/平手/窗口/排除/空值、固定随机160项、INT32/UINT32边界、Unicode/日期/非法输入 | 原JSON及错误类型/消息精确；不以浮点替代Fraction | `npm run test:bdsp:utilities:cpp` | 通过 |
| A13-tid | 99命令：固定Seed、随机40组、包含端点/空/负范围/Seed错误、250000上限；286,576行ID；另直接核对原样id8.json | 全部ID行和elapsed逐值精确；相同进程重复一致 | 同上 | 通过 |
| E11/G10-utilities | 正式automation-worker命令、立即取消、独立Release中文目录、限制PATH/无效Python | 原result/done契约，不启动Python、不从开发路径加载DLL；缺EXE失败、重启无旧结果 | 同上中的`tests/bdsp-utilities-client.cjs` | 通过；不是完整自动流程 |

生成黄金：`.deps/script-python/Scripts/python.exe -X utf8 tools/freeze-bdsp-utilities.py`。530条旧命令（含60条精确错误），ZIP 7,353,984 bytes。Python仅用于开发期oracle。生产切换显式限定已经验证的两个命令，完整BDSP/TID自动流程仍由旧宿主承担，随后迁移；不存在原生失败后回退。

## 实现与验证

`bdsp_ids.cpp`直接调用原样PokeFinder IDGenerator8，每1024行分批以支持取消，初始Seed与绝对advances不变，保留两值前瞻及零sidtid重试。只包装旧字段及旧小卡比兽时间规则。新增9份上游文件；既有55份SHA全部不变，新manifest共64份由普通构建逐一校验。继续使用C++23原生算法子目标，设备及公共运行时保持C++20。

`bdsp_delay.cpp`复用cpp_rational，保留每轮等权、窗口、去重/负数过滤、mode/dense平手顺序、trimmed不足5轮回退和四舍五入。EWMA先按旧配置转换成double，再按其最短十进制字符串构造分数；不直接用二进制double的分子/分母。日期仅校验已有元数据，不转换时区；标准chrono检查日历/ISO周，语法适配参考[CPython 3.12.10 fromisoformat](https://github.com/python/cpython/blob/v3.12.10/Modules/_datetimemodule.c)。

新测试先复现缺少automation角色、生产工具仍启动Python；差分发现`None`诊断被写为`null`，修复原生格式，未改期望。控制协议为JSONL v1；单次worker保留原result/done结构，内部runtime.ready不向业务层增加事件。普通角色检查入口供开发差分复用同一函数。

- Windows x64 Release全量构建、9/9 CTest通过。
- `npm run test:bdsp:utilities:cpp`最终543/543通过，无跳过（530黄金命令、上游语料、正式客户端及父测试）。
- 旧delay/ID/TID单元测试64/64通过；相邻`test:automation:adapters`包含67项Node、22项automation Python及2项图像测试，全部通过；`test:rng`31/31通过（包括原467条FRLG参考）。
- `AUTO_POKE_PYTHON=Z:/missing-python.exe`运行`node tests/run-electron.cjs automation-electron.cjs`通过：真实React延迟设置、正式IPC及TID预览进入原生worker。该测试的完整自动流程由fixture worker模拟，不能宣称完整BDSP原生化；无关FRLG handler缺失和预期输入独占错误留在日志。
- 独立中文目录只有EXE/OpenCV，System32-only PATH、空Python环境。正式生产工具验证最大范围结果、错误、立即/重复取消与重启；同产物常驻automation角色在计算后审计DLL，无Python/ORT/开发路径；spawn记录所有工具请求均运行独立目录EXE。

日志和审计位于`node_modules/.tmp/cpp-migration/bdsp-utilities-{baseline,old-tests,before,client-before,build,parity,regressions,electron}.log`、`bdsp-utilities-isolation.json`。固定图像/设备为模拟；硬件时序不在本工具阶段范围内。

## 同机实测

命令：`npm run benchmark:bdsp:utilities:cpp`。每个输入交替执行旧/新各3次，均为正式worker的新进程，从启动计时至完整结果JSON解析；包含启动、计算、传输，不包含后续精确比较和进程清理。工具本来就是一次性worker，没有生产热进程指标；OS文件缓存不人为控制。全部结果先核对黄金值。原始CPU/系统/计时/字节数见`bdsp-utilities-performance.json`。

| 输入 | Python三次ms | C++三次ms |
| --- | --- | --- |
| 加权mean | 390.336 / 307.428 / 286.063 | 59.606 / 56.806 / 62.757 |
| dense interval平手 | 287.934 / 282.513 / 289.267 | 56.682 / 50.277 / 68.280 |
| TID范围0–4 | 288.756 / 316.725 / 277.406 | 66.487 / 54.637 / 51.676 |
| TID范围0–4097 | 359.229 / 325.716 / 360.797 | 71.623 / 82.546 / 80.224 |
| TID范围0–250000 | 4981.777 / 5068.661 / 4913.348 | 3477.819 / 3450.495 / 3259.292 |

最大TID范围中位数耗时减少约30.7%，小请求主要减少启动成本。这不是完整应用或硬件流程性能。当前EXE **4,237,824 bytes**、OpenCV **64,217,088 bytes**，工具子集合计 **68,454,912 bytes**；沿用Boost/PokeFinder许可，无新增DLL，最终Electron包体积尚待测量。
