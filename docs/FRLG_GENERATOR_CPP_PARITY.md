# FRLG 项目生成器 C++ 兼容记录

2026-10-14：正式 `FrlgRngClient` 的 search、validate、prepare、finalize 均使用原生 RNG 进程。项目生成客户端已移除 Python 启动器及 worker 协议；完整脚本宿主和 BDSP 自动流程仍在迁移，不能据此认定整个应用已不依赖 Python。

## 复用与兼容边界

- 项目专用生成规则来自冻结提交 `3f2916c806a031de94b1380cac6dbbd9747fb6c1`，输入为锁定 SHA 的正式 `frlg-automation/0.0.2.zip`。ECS 固定片段直接导出为资源，CMake 使用 Node 校验来源和资源 SHA，不调用 Python。
- `frlg_project_template/common/seeds/prepare.cpp` 负责模板配置、旧共同区升级、Seed 覆盖与工程组装。沿用已有 nlohmann/json、Windows CNG、ECS Unicode 和此前验证的生成库转换；历史 `python_*.json`、备份与 EXTERN 名称保留，均为数据或 ECS 兼容格式。
- 正则使用已有固定版本 [Boost.Regex 1.90.0](https://www.boost.org/doc/libs/1_90_0/libs/regex/doc/html/index.html)。本机 MSVC 14.44 标准库的 multiline 能力不足；Boost 自 1.77 起为 header-only，沿用已分发的 BSL 许可，不新增 DLL。Unicode 空白分类复用旧 ECS 冻结数据。
- 旧生成器持久化 `RunPlan.to_dict()`，不写入搜索响应的 `search_summary`。正式客户端回归先发现原生 manifest 多了该字段，再修正实现；黄金快照未修改。
- 取消和超时终止对应原生进程，清除旧计划并允许重新搜索。超时保留旧生成 worker 的错误信息。状态、原始源码、备份及失败后的部分生成文件按旧行为比较。

## 可重复验证

```powershell
npm run build:runtime
npm run test:frlg:generator:cpp
npm run test:frlg:generator-libraries:cpp
npm run test:frlg:generator-transforms:cpp
npm run test:frlg:cpp
node --test tests/frlg-execution.cjs
& 'C:/Program Files/CMake/bin/ctest.exe' --test-dir runtime/build -C Release --output-on-failure
npm run build
$env:FRLG_SCRIPT_PACKAGE='D:/project/auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip'
$env:AUTO_POKE_PYTHON='Z:/no-python/python.exe'
node tests/run-electron.cjs frlg-electron.cjs
```

生成器命令 **108/108**（42 项模板、42 项完整项目、19 项边界及其父测试、2 项正式客户端）通过。加上库转换34项、覆盖转换50项、流程适配20项，本次连续运行 **212/212**。FRLG 相邻回归 **113/113**（含467组计算哈希和104组预校准）、CTest **8/8**、Windows x64 Release 与前端构建均通过。

比较全文件清单；ECS、备份和普通资源按原字节比较，JSON 按完整结构精确比较，仅归一化测试私有绝对路径。非法输入也检查已产生的部分文件。不删除字段或放宽黄金期望。

正式客户端隔离测试在独立中文空格目录中仅复制 EXE、OpenCV 和 FRLG 数据，用 System32-only PATH、无效 Python 路径及空 PYTHONPATH/VIRTUAL_ENV 完成搜索、formal/timeline 生成与正式 ScriptRunner 校验。记录所有实际 spawn 和加载模块，三个子进程均为隔离目录的 `poke-runtime.exe`，无 Python、ORT、Boost DLL 或开发目录依赖。结果：`node_modules/.tmp/cpp-migration/frlg-generator-isolation.json`。

真实 Electron 页面验证搜索、实际1154标签脚本包生成/编译、模拟控制器/视频启动、停止与按键释放；截图在 `node_modules/.tmp/frlg-review/`。这不是完整抓捕/反查流程或实机时序验收。

旧基线复现入口（仅开发期）：`tools/freeze-frlg-generator.py`、`freeze-frlg-template.py`、`freeze-frlg-generator-edges.py`、`freeze-frlg-generator-client.py`。最后一个从冻结旧 host 执行 search→prepare，并验证输出与既有生成快照相同；不会从原生结果创建期望。

## 同机性能与体积

执行 `npm run benchmark:frlg:generator:cpp`；原始结果位于 `node_modules/.tmp/cpp-migration/frlg-generator-performance.json`。两版同输入、相同本地磁盘、独立空数据目录、同一机器顺序测量。首项包括进程启动、direct search 和 prepare；后两项为相同进程的新目录 prepare。计时结束后验证全部生成文件，校验耗时不计入生成耗时。

| 场景 | Python 冷/热1/热2（ms） | C++ 冷/热1/热2（ms） |
| --- | --- | --- |
| formal | 1222.837 / 357.383 / 340.617 | 1688.239 / 1573.478 / 1511.308 |
| timeline | 1025.424 / 381.052 / 421.674 | 1913.707 / 1594.816 / 1557.800 |

当前生成器没有速度收益，热生成约慢3.7–4.5倍。该成本发生在脚本启动前；本次保持兼容，文本转换性能分析作为后续优化，不能用其他模块的收益掩盖本项退化。

所需原生子集实测 **68,506,436 bytes**：EXE **3,517,440**、OpenCV **64,217,088**、FRLG 数据 **771,908**。这是规划/生成子集，不含 Electron、OCR 模型等，不能作为最终发布包体积。

## 保留的旧缺陷与未验证项

- 冻结旧 updater 渲染 mode0–9，而旧 materializer 要求 mode10。当前及旧版本激活缓存均会报 `ECS 数据缺少数组: $Seed_HEX_火红_m10`；补齐 mode10 的自定义缓存成功。三类行为已分别冻结，迁移未静默修复该缺陷。
- 更早共同区升级格式分支仍需独立历史工程样本回放；正式0.0.2及已冻结修改样本通过不代表所有历史格式均有覆盖。
- 完整宿主的回合/日志/诊断、音频、OCR名称、主反查、timeline 接口，以及 BDSP/TID 自动流程与最终发布审计继续迁移。真实 Switch/采集卡/串口、OCR准确率及长时序未验证。
