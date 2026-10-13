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
| 0 盘点、复用、契约、旧基线 | 进行中 | 全部测试入口运行并记录已有失败/缺样本，冻结输入及期望 |
| 1 FRLG 原生批量计算/搜索/反查 | 进行中 | 原生上游复用、固定随机差分、467 项、规划及执行反查、实际调用链、性能、本地提交 |
| 2 OCR/图像/眨眼 | 待实施 | 官方 ORT C++、同模型/处理/阈值、固定图片及帧回放、调用链 |
| 3 ECS/EasyCon | 待实施 | 上游调研、完整语义及诊断/轨迹/取消/EXTERN/代表脚本差分 |
| 4 流程与项目生成/辅助服务 | 待实施 | FRLG/BDSP 模拟和回放、生成快照、历史数据/中文路径、键盘原生化 |
| 5 Electron 与生产依赖清理 | 待实施 | 每个生产入口进入 C++，移除 Python 启动/回退与生产资源 |
| 6 Release/无 Python/性能体积 | 待实施 | 隔离产物运行主要功能、DLL/子进程审计、实测报告和文档 |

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

首批原生差分测试 `tests/frlg-cpp-parity.py` 已在旧二进制上复现缺少 `frlg.compute` 的失败。已直接导入 PokeFinder 4.3.2 的 LCRNG/LCRNGReverse 原始文件，6,390 次 JSONL 调用的初版检查通过 467 项冻结语料及 103 组跳步/距离；这不表示 planner、流程或完整生产运行时已原生化。

## 后续工作与验收边界

先完成旧基线采集与原生 FRLG 批量计算。研究并校验现有 PokeFinder 4.3.2 的原始文件再导入；通用 RNG 恢复/跳步不能重复实现。现有设备进程角色和 JSONL v1 保留。

未验证：真实 Switch/采集卡/串口、真实 OCR 识别率和长时间硬件时序。模拟结果必须单独标记。最终仍需枚举模型、DLL、前端和数据资源的实际字节数，以及在隔离目录不带 Python 的运行证据。

模块复用和测试矩阵见 [CPP_MIGRATION_CONTRACT.md](CPP_MIGRATION_CONTRACT.md)。每次阶段提交前更新本文件的结果、命令、剩余项和实际产物位置。
