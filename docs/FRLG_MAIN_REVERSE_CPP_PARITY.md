# FRLG 主反查与既有自适应细分的 C++ 兼容迁移

2026-10-14，冻结参考 `3f2916c806a031de94b1380cac6dbbd9747fb6c1`。
正式 ScriptRunner 的 C++ 宿主已绑定主反查，历史 `Python反查*`/`Python细分*` EXTERN 名和 JSON 文件名保留为项目格式。
这不表示全部流程或完整应用已无 Python。

## 复用与边界

- 直接复用既有 PokeFinder 4.3.2 的 `PokeRNG.next/nextUShort/jump`，没有另写随机数引擎或逐帧预消耗循环。
- 复用已验证的36项 FRLG 计算回调（能力值、性别、舍入、模周期、MSE）、Seed表回调及 Boost.Multiprecision 1.90.0。原有 GPL/BSL 分发要求不变，无新增 DLL。
- `MainReverseSession` 与所有投票 EXTERN 持有同一个 `VoteSession`。细分只保存/恢复旧实现指定的五个暂定投票数组；跨轮证据、样本及共同区不另建副本。
- 项目专用部分为输入/输出状态桥、Seed→帧→101/102/104顺序、平手首项、游走 IV 缺陷、槽/等级筛选、离群/MSE和已存在的细分政策。没有改变产品政策。
- 中间数值使用任意精度，只有旧源码显式 `_i32` 的位置才回绕。Python非负余数、ECS向零余数和舍入分开处理，不依赖C++有符号溢出。缺字段保持KeyError、缺槽保持IndexError及已有源码位置；错误发生前已写入的状态也比较。

## 冻结基线与验证

`tools/freeze-frlg-main-reverse.py`只导出冻结Git和已有冻结生成器资源。`tests/fixtures/frlg-main-reverse-reference.zip`为80,691 bytes，保留完整JSON内容，未删去候选字段或用新结果生成期望。重采确认所有已有会话/宿主结果不变。

108连续会话覆盖Static/Wild 1/2/4、199组合扫描、两游戏Seed端点、空范围/非法模式、INT32两端、非规范RNG分字、固定随机731、槽位/等级/性别、游走IV、观察更新、负TV周期/零周期、缺字段/Unicode、四个取消检查点，以及细分消歧、预算、无等级进展、4,097候选溢出、共同区可信和重复扫描替换暂定票。

另冻结7个真实旧宿主脚本：正式/时间轴生成器的原始状态桥、已有绿毛虫观测的大范围扫描、缺字段及三类缺sidecar。这里只完整执行了生成的计算桥，完整抓捕/菜单/时间轴时序仍须单独验收。

两组绿毛虫观测来自已有 `frlg-caterpie-observations.json`，每次扫描41个Seed、2,001帧和三个野生方法。保留实际等级交集，精确验证包括 `EBC0/25211`、`EBC0/25217`及`BD96/25290`的候选，不虚构后续能力值或宣称实机成功。

比较逐操作返回/错误、完整扫描状态、全部保留候选及其顺序、投票/共同区和细分终态、日志和检查点计数；同进程新会话重复结果相同。宿主仅排除实时时刻合并的进度事件和客户端runId，不放宽确定性字段。

```powershell
npm run test:frlg:main-reverse:cpp
& .deps/script-python/Scripts/python.exe -X utf8 tools/freeze-frlg-main-reverse.py
& .deps/script-python/Scripts/python.exe -X utf8 tests/frlg-main-reverse-migration.py
& 'C:/Program Files/CMake/bin/ctest.exe' --test-dir runtime/build -C Release --output-on-failure
npm run benchmark:frlg:main-reverse:cpp
```

原生117/117、旧主反查14/14、相邻Vote/状态/计算/表/flow/宿主/日志/生成客户端102/102、全量Windows x64 Release和8/8 CTest通过。缺`Seed最大索引`的最小回归曾发现报错前`扫描起始索引`未按旧顺序写入，已修正实现，黄金不变。

正式ScriptRunner在独立中文目录，仅EXE/OpenCV/许可及数据JSON、System32-only PATH和无效Python路径下运行。逐次spawn和实际加载模块无Python/ORT/源码目录依赖。原生模拟控制器验证缺配置/运行错误无后续X、长扫描内部取消后仅中性释放、租约可重获、新运行不继承部分候选。证据：`node_modules/.tmp/cpp-migration/main-reverse-isolation.json`。模拟不能替代Switch/串口/采集卡验证。

## 同机实测

i7-11800H、Windows 11 Home China。每轮均启动新生产脚本宿主，Python/C++交替三轮，相同ECS/Seed表/模拟请求响应；从spawn到`script.done`计时，完整非进度事件在计时外校验。系统文件缓存未清空，不能称为物理冷缓存基准。宿主按每次脚本独立进程运行，内核测试另验证热进程新会话结果一致。

| 输入 | Python总时长ms（三轮） | C++总时长ms（三轮） |
| --- | --- | --- |
| 正式生成状态桥、两次小扫描和细分 | 750.607 / 606.260 / 605.931 | 323.331 / 315.976 / 329.921 |
| 绿毛虫观测，41×2,001×3扫描 | 7179.449 / 7151.377 / 7304.300 | 5240.522 / 5239.025 / 5434.404 |

大范围总时长减少约26%–27%。`script.started`到`script.done`的范围包含宿主收尾：大扫描Python6547–6692ms、C++5024–5234ms；小脚本Python13–14ms、C++105–113ms。后者受到原生进度线程100ms收尾等待影响，不能说每个计算内核都更快；减少此等待记录为后续优化，不在本阶段改变生命周期。

原始报告：`node_modules/.tmp/cpp-migration/main-reverse-performance.json`。当前 `runtime/bin/Release/poke-runtime.exe`为3,978,752 bytes，OpenCV为64,217,088 bytes，两文件共68,195,840 bytes。该测试Seed数据为1,065,396 bytes，两个存在性sidecar各2 bytes；正式工程的完整元数据另由生成器保留。这不是最终Electron包体积，未计入本用例未用的模型及前端。

未验证：真实硬件、真实OCR/菜单后的端到端抓捕、完整时间轴入口实时时序、最终发布包无Python。其他剩余模块见`CPP_MIGRATION_PROGRESS.md`，完整Goal仍为active。
