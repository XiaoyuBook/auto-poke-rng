# 眨眼服务 C++ 迁移

手动眨眼页面和实时眼睛观察现在通过 `electron/blink-client.cjs` 启动 `poke-runtime --role blink`。开始/时间线请求使用 JSONL v1；现有 ready/progress/solving/result/tracking/error 业务事件保持原样。生产客户端没有 Python 路径或回退。自动流程内部的 `auto_bdsp_rng/blink_detection/project_xs.py` 仍待流程阶段接入共用 C++ 能力，不把手动服务迁移当作全应用完成。

## 复用选择

| 职责 | 已核实来源 | 分发与兼容 |
| --- | --- | --- |
| Xorshift 与跳步 | 现有 PokeFinder 4.3.2，`2d5c6afed9240f2bdb98634b5b8b1fab352aefa5` | 直接编译原源；GPL-3.0-or-later；C++23 小目标封装 SIMD，设备/流程继续 C++20。用四个后续输出取得完整状态，无需改上游私有布局 |
| 模板/灰度/分数 | 已有 OpenCV 4.12.0 官方 Windows SDK | Apache-2.0；没有新增 DLL/图像算子。BGR 共享帧、灰度模板、CCOEFF_NORMED、ROI 和阈值保持冻结值 |
| 恢复与搜索规则 | [Project_Xs 5439cec](https://github.com/Lincoln-LM/Project_Xs/tree/5439cec701e96280981a1fa6664cd8d0e885d514)，MIT，现有 SHA manifest | 已查询该固定提交完整源树并读取 calc/rngtool/xorshift/时间线源码，原仓库无 C++ 恢复组件。保留 MIT 文本，生产只分发原生代码 |
| 128 位观测消元与窗口匹配 | 移植上述 calc 的固定列/主元/满秩检查；容器与按位操作用 `std::bitset<128>`，搜索用 `std::search`，时间队列用 `std::priority_queue` | 这是该 RNG 的固定观测规则适配；不引入通用推理或矩阵引擎。保留旧 NPC 验证循环、zip 前缀、首项匹配和 noisy 最小元组选择顺序 |
| 帧读取、时钟、编码 | 已有共享帧 v1 + Windows 命名映射/互斥量/QPC/CryptStringToBinary | 官方系统 API；按旧 Python ABI 复制像素、独立游标、逐槽新鲜度判断，绝不重新打开采集卡 |

`blink_rng.cpp` 只封装成熟 RNG；`blink_recovery.cpp` 是游戏观测规则；`blink_timing.cpp` 保留计时语义；`blink.cpp` 是帧处理/进程任务编排。源码中的 1.017/1.018、0.048 修正、安全区间小数、未计数的转换调用和第十一事件的第二延迟均来自冻结实现，不进行“顺手修正”。Python `round` 的偶数舍入显式实现，不使用 C++ 向外取整。

## 行为基线及验证

`tools/freeze-blink-reference.py` 只导入基线 Git archive 和已冻结 Project_Xs。90 组 fixture 包括随机种子 731 的 RNG/跳步、玩家/NPC 恢复、非零起点及空结果、噪声搜索、小卡比兽、末次眨眼一致性、全零状态、整数舍入、单/双眨眼、相同画面完成等待、时间线/NPC/两段延迟、ROI、灰度像素 SHA 和严格 Base64 诊断。

一组完整回放包含 19,019 帧和旧宿主的 2,955 条事件，输入时钟、帧时间戳和图像全部冻结。比较每条事件、Seed、Advance、坐标、分数、倒计时及延迟触发时点，全部精确一致；没有新增浮点容差。实时测试仅等待状态/因果顺序，不把 OS 调度绝对时间当成固定值。

| ID | 可重复命令 | 结果 |
| --- | --- | --- |
| C03-BLINK | `npm run test:blink:cpp` | 4/4 Node 入口，驱动全部 90 原生样本及完整帧回放；无跳过 |
| E05-BLINK | `npm run test:blink` | 原有 8/8，包括 Python/上游时间线、客户端晚消息、导入/窗口/视频切换回归 |
| E06-BLINK | `node tests/run-electron.cjs blink-electron.cjs` | 真实 React/preload/IPC/C++；框选、实时匹配、捕获启动/停止、配置和布局通过，Python 路径不存在 |
| G04-BLINK | C03 内的 `blink-native-lifecycle.cjs` | 中文空格隔离目录，只复制 EXE/OpenCV，System32-only PATH；恢复结果精确；实际共享帧预览、停止后无事件、立即重启、视频断开、发布进程崩溃均通过；模块无 Python/ORT/.deps |
| G01-BLINK | `npm run build:runtime`；`ctest --test-dir runtime/build -C Release --output-on-failure` | Windows x64 Release；CTest 5/5 |

先失败后修复：旧 EXE 没有 blink 角色；原客户端仍启动 Python；Windows Base64 默认接受部分旧版拒绝的输入且诊断不同，新增冻结样本先出现 7 个失败，再增加兼容校验后全部通过。没有修改既有黄金值。共享帧测试还覆盖旧的逐槽过期回归、游标独立、持有副本、丢帧计数和取消。

未验证：真实 Switch/采集卡、游戏实拍眨眼准确率、长期时钟漂移。当前 Electron 使用模拟视频，完整恢复使用固定回放，这些不能替代实机。

## 同机实测

i7-11800H，2026-10-13，同输入串行完整 JSONL；第一请求含进程启动，其后两次热请求，先断言完整 Seed/Advance 再记录时间。

| 用例 | Python 冷/热/热 ms | C++ 冷/热/热 ms |
| --- | --- | --- |
| 40 次玩家眨眼恢复 | 1506.579 / 1005.767 / 946.950 | 51.232 / 0.441 / 0.397 |
| 64 次小卡比兽恢复 | 437.264 / 164.525 / 157.888 | 48.466 / 0.454 / 0.309 |
| 噪声反查，范围 100,000 | 1956.138 / 1703.373 / 1771.926 | 75.913 / 31.281 / 29.199 |

命令 `npm run benchmark:blink:cpp`；原始报告 `node_modules/.tmp/cpp-migration/blink-performance.json`，它同时校验旧算法没有偏离冻结提交。性能报告对应 EXE 1,143,296 bytes；随后补齐 Base64 诊断后的实际 EXE 为 1,144,320 bytes，加 OpenCV 64,217,088，共 65,361,408 bytes。没有新增原生 DLL；这是眨眼服务子集，完整 Electron 发布体积待最后阶段。运行依赖报告为同目录的 `blink-isolation.json`。
