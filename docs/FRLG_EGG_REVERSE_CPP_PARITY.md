# FRLG 孵蛋反查 C++ 兼容验证

正式 `ScriptRunner` 的 `孵蛋反查_*` 共29个回调已使用独立 `EggReverseSession`。仅生成项目存在 `python_egg_reverse.json` 时绑定，沿用 `python_data.json` 性别表，不启动或回退到 Python。历史 EXTERN/sidecar 名称保留。

## 复用及必要适配

直接使用既有 PokeFinder 4.3.2（`2d5c6afed9240f2bdb98634b5b8b1fab352aefa5`）的 `PokeRNG.next/jump`、已验证生成数据回调、ECS Unicode/整数解析、Boost.Multiprecision 和 nlohmann/json，无新增 DLL。上游源码：[EggGenerator3.cpp](https://github.com/Admiral-Fish/PokeFinder/blob/2d5c6afed9240f2bdb98634b5b8b1fab352aefa5/Core/Gen3/Generators/EggGenerator3.cpp)。GPL/Boost/MIT 的既有分发义务不变。

核对后没有直接引入整个 EggGenerator3：上游按 Held/Pickup 排序，旧 Python 保留 Pickup 外循环；上游遗传数组 avoid 循环到 size，旧 Python 只移动到 size−1。改变它们会改变候选及IV。专有适配保留这些已冻结规则、初始状态/错误、负索引、保存上限和重置时机。正常 RNG 状态始终为非负16位分字；帧端点和偏移之和用64位整数，避免 INT32 加法/循环溢出。

保留并单列两个旧行为：`option_get`直接返回参数；非法 IV 范围写入 `观察已设置=0`，不清空之前的 `observation_set`。本阶段没有擅自修正旧产品缺陷。修复的是原生迁移差异，包括错误前部分修改双亲数据、静默接受未初始化遗传、HEX尾部/Unicode及缺sidecar仍执行后续按键。

## 冻结与验证

`tools/freeze-frlg-egg-reverse.py`从 Git `3f2916c806a031de94b1380cac6dbbd9747fb6c1`提取旧实现，生成 `tests/fixtures/frlg-egg-reverse-reference.zip`（141,995 bytes）。共271会话、3,008调用、9旧宿主脚本；全部返回/错误消息、候选数组顺序、完整终态精确比较。未用C++生成期望。重采拒绝改写既有样本。

其中266会话执行原样旧Python；5项INT32帧端点/大跳步采用**独立LCG仿射乘方 + 冻结扫描代码**，明确不称为旧逐步运行：数十亿步旧循环不适合回归。独立模2³²组合先与原样旧实现交叉验证18组（3 Seed × 负/零/1/16/1,024/100,000步），不使用PokeFinder表或新C++输出作依据。

覆盖四种孵蛋方法、三种兼容率、两Seed关系、全部筛选维度、双亲继承/重复遗传、特殊性别29/314、0/负/INT32边界、20,000宽度、空结果与保存封顶、Python负索引和初始化错误、中文/Unicode HEX、固定随机731，以及401×401扫描。新进程及热进程中的新会话状态一致。

验证命令与实际结果：

- `npm run test:frlg:egg-reverse:cpp`：283/283，含271会话、9正式宿主脚本及扫描内取消/重启。
- `.deps/script-python/Scripts/python.exe -X utf8 tests/frlg-stateful-migration.py`：8/8。
- Vote/BINGO/主反查/状态/宿主/生成客户端相邻测试：221/221。
- Windows x64 Release全量构建，CTest 8/8。

正式客户端复制EXE/OpenCV/许可和项目JSON到独立中文空格目录，PATH仅System32，Python路径无效；所有spawn均为复制的EXE，实际进程模块无Python/ORT/开发目录。错误后不发X；20001×20001扫描内部取消后只允许中性释放，租约可重获，新脚本精确恢复初始结果。报告为`node_modules/.tmp/cpp-migration/egg-reverse-isolation.json`。

## 同机实测

`npm run benchmark:frlg:egg-reverse:cpp`交替启动Python/C++各3次，使用相同正式生成库和ECS输入、相同模拟控制器应答；从spawn计时到`script.done`，计时外逐条比较非progress事件。操作系统文件缓存未清空，不能称物理冷缓存测试。

| 场景 | Python三次 ms | C++三次 ms |
| --- | --- | --- |
| 小扫描及候选读取 | 604.298 / 478.071 / 491.997 | 246.675 / 217.879 / 224.848 |
| 401×401扫描、256保存上限 | 1258.009 / 1251.752 / 1181.266 | 218.225 / 223.307 / 228.650 |

机器为i7-11800H / Windows 11，原始分项时长见`node_modules/.tmp/cpp-migration/egg-reverse-performance.json`。大扫描端到端中位数减少约82%；小脚本仍含原生进度线程100ms收尾开销，不将启动收益误算为纯扫描加速。实测EXE为3,904,512 bytes，OpenCV为64,217,088 bytes，二者68,121,600 bytes；不含Electron/模型/其他资源，不是最终包体积。该模块不使用模型，不增加运行依赖。

这是计算/宿主子阶段，**不是最终Electron包、完整孵蛋设备流程或实机准确率验收**。无实机Switch/采集卡/串口证据；完整Goal仍有音频诊断、完整FRLG/BDSP/TID编排和最终无Python发布验收待完成。
