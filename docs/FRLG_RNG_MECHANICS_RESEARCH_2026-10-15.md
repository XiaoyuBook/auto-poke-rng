# 火叶乱数机制查证与校准设计依据

查证日期：2026-10-15。范围为火红／叶绿，重点是当前项目使用的 Switch / Switch 2 野生流程。本文记录公开资料、源码推导和本项目待验证项，不增加实机试验结果，也不改变现有统计口径。

已接受的任务约束：相同请求可以命中不同 Seed / ADV；TV 会放大游戏帧波动；目标出闪直接记成功，无需反查成功轮。历史运行样本仍以 [既有诊断](D:/codex_project/auto-poke-rng/docs/FRLG_CALIBRATION_DIAGNOSIS_2026-10-13.md) 的 2026-10-06～11 快照为准。

**后续设计决定（2026-10-15）：用户已指定暂按 313 ADV／TV 游戏帧开展算法设计。** [V2 设计](D:/codex_project/auto-poke-rng/docs/FRLG_CALIBRATION_V2_DESIGN_2026-10-15.md) 据此统一使用 K=313；下文的 314 保留为历史脚本和当时查证结论，不再作为新设计的前置阻碍，也不改写历史统计。本次仍未修改运行时常数。

**1. 游戏帧、ADV、毫秒必须分别记录。**

ADV 是 RNG 被调用的次数。Switch 指南明确区分：继续界面通常每游戏帧推进 1 ADV，进入游戏后通常推进 2 ADV；环境对象等还可能增加调用。这是稳定场景下的推进率，不保证加载、转场、菜单和生成宝可梦期间都完全相同。[Pokémon Automation 原作者指南](https://pokemonautomation.github.io/Programs/PokemonFRLG/RngManipulationGuide.html)

项目历史脚本的 F1 和 TV 等待使用 60 FPS 换算，F2 使用 120 ADV/s 换算；因此 F2 的“1 帧”实际是 1 ADV 的名义等待量，不能与 TV 的“1 游戏帧”直接比较。命令延迟增加约 8.33 ms 也不等于游戏必然恰好多推进 1 ADV，输入仍需由游戏帧采样。[历史脚本换算位置](C:/Users/xiaoyu/AppData/Roaming/auto-poke-rng/scripts/.frlg-runs/d04012c7-e4af-4252-b328-8e4f61526865/main.ecs:7621)、[当前换算实现](D:/codex_project/auto-poke-rng/runtime/src/frlg_script_compute.cpp:122)

| 本项目量 | 应使用的单位 | 含义 |
| --- | --- | --- |
| Seed 等待 | ms | 调整初始 Seed 的生成时机 |
| F1 等待 | 继续界面游戏帧；稳定时 1 ADV/帧 | 初始化 Seed 后的推进 |
| TV 等待 | TV 游戏帧 | 乘以适用场景的 TV 推进率 |
| F2 等待 | ADV | 按名义 120 ADV/s 换算等待 |
| 总帧误差、TV 余差 | ADV | 与目标推进位置的差值及其分解 |

**2. 相同参数下有波动，与 RNG 的确定性并不矛盾。**

初始 Seed 在标题画面进入继续界面的流程中初始化；源码先等待淡出，再调用 SeedRngAndSetTrainerId，后者读取 16 位硬件计时器。初始化完成后的常规推进与重新生成初始 Seed 是不同操作。[标题流程](https://github.com/pret/pokefirered/blob/037335f4c725d7c9aecdac87066f2002b4bd7e14/src/title_screen.c#L735)、[计时器播种](https://github.com/pret/pokefirered/blob/037335f4c725d7c9aecdac87066f2002b4bd7e14/src/main.c#L264)

在相同起始状态、相同 RNG 调用顺序下，LCG 序列确定。但外部发送相同毫秒指令，并不能保证每次在相同游戏帧被采样、执行相同数量的调用。因此固定请求下仍会出现 Seed 或 ADV 的分布。这一解释与既有固定请求日志相容；仅凭末端落点无法确定某一轮具体在哪个阶段发生了跳帧。[RNG 机制说明](https://www.smogon.com/ingame/rng/pid_iv_creation)

初始 Seed 数值本身不能当作时间坐标。调参应沿当前游戏、语言、声音、启动按键等配置对应的 Seed 表判断前后关系；跨平台 Seed 表和时钟常数需要分别核实。Ten Lines 为 GBA、模拟器和 Switch 配置了不同 Seed 数据入口。[Ten Lines 数据映射](https://github.com/lincoln-lm/ten-lines/blob/fbd089b55e9a2a894cfa31d7da39f39febeb196a/src/tenLines/index.ts#L58)

**3. TV 的“一圈”是推进增量，不是 RNG 序列循环一周。**

反编译源码中，TV 选项画面的背景动画执行 12 × 26 = 312 次 Random 调用；选项任务每次更新都会运行这段动画。用户解释的“一帧波动变成一圈”具有明确机制基础。[TV 动画和选项任务](https://github.com/pret/pokefirered/blob/037335f4c725d7c9aecdac87066f2002b4bd7e14/src/teachy_tv.c#L632)

源码还存在 VBlank 的常规 Random 调用，以及启用无线通信路径时 RfuMain1 的额外调用。由此推导：若某稳定 TV 场景每帧同时执行动画、VBlank 和无线路径，则合计 312 + 1 + 1 = 314 ADV；无该额外路径时为 313。这个推导有明确条件，不能替代对本项目 TV 阶段的实际测量。[VBlank 实现](https://github.com/pret/pokefirered/blob/037335f4c725d7c9aecdac87066f2002b4bd7e14/src/main.c)、[无线处理](https://github.com/pret/pokefirered/blob/037335f4c725d7c9aecdac87066f2002b4bd7e14/src/link_rfu_2.c#L2109)

公开实现的数字仍存在差异：原版零售工具 BlisyTV 使用 313；本次读取的 Ten Lines 和 Pokémon Automation 的相关实现也使用 313，而项目历史脚本使用 314。现有查证不足以断言后两者只是过时文档，也不足以把本项目常数改为 313。后续应在同 Seed、同路径、同菜单状态下，对不同 TV 等待长度重复取样，核实每增加一个 TV 游戏帧的推进分布；单对样本相差 313 或 314 无法排除圈内噪声。[BlisyTV](https://github.com/papajefe/blisytv/blob/master/blisytv.cpp#L205)、[Ten Lines 换算](https://github.com/lincoln-lm/ten-lines/blob/fbd089b55e9a2a894cfa31d7da39f39febeb196a/src/tenLines/index.ts#L99)、[Pokémon Automation 换算](https://github.com/PokemonAutomation/Arduino-Source/blob/4dd891bfb69e3af3b67f28bbf3c574c7a0e7d979/SerialPrograms/Source/VideoGames/PokemonFRLG/Programs/RngManipulation/PokemonFRLG_RngCalibration.cpp#L143)、[项目 TV 常数](C:/Users/xiaoyu/AppData/Roaming/auto-poke-rng/scripts/.frlg-runs/d04012c7-e4af-4252-b328-8e4f61526865/main.ecs:446)

对同一可比较流程，可以把总 ADV 误差描述为：

`总误差 = 圈数 × K + 圈内余差`

其中 K 暂按项目当前的 314 记账。这个分解用于区分整圈落点与细小偏移；它不证明每个整圈误差都由 TV 跳帧引起，更不意味着余差为零就是命中。优化需要观察各圈出现的频率、圈内中心和目标圈是否可达，避免把不同圈简单平均后误以为中心正确。

**4. 奇偶是可达性问题，菜单还会改变推进总量。**

Switch 的 CFW 实测指南指出，普通推进通常是 2 ADV 一跳；打开再关闭队伍菜单或其他开始菜单选项，可能改变奇偶。[Billo 的 Switch 实测指南](https://billo-guides.github.io/cfw/ports/frlg/static/)

在起点、流程与额外调用均固定时，多等一个普通游戏帧只增加 2 ADV，所以持续命中 -1、+1 ADV 不足以证明等待几轮就能出现 0。反过来，整个流程还可能包含转场或额外调用，也不能仅凭一次奇数误差宣布永远不可达。

由此得到的设计要求是：先判断目标奇偶的可达性，再决定保持或切换菜单。菜单状态应带有自己的实际推进补偿和不确定度。公开资料只能支持“菜单可能改变奇偶”，不能证明本项目的 114 ADV 固定补偿适用于所有路径；既有日志中的额外偏移仍需本机配对验证。

**5. 野生生成方法和反查候选属于另一层不确定性。**

野生 FRLG 常用 H-1，也存在与 VBlank 插入调用有关的其他生成方法。Pokémon Automation 的野生指南说明校准时会检查所有相关方法。不同方法会改变 PID / IV 调用之间的关系，不能将方法差异一概解释成等待参数错误。[原作者野生指南](https://www.pokemonrng.com/emulator-frlg-wild-v2/)、[Switch 野生自动校准说明](https://pokemonautomation.github.io/Programs/PokemonFRLG/WildRng.html#rng-method)

对本项目的意义：反查唯一性、候选集合、生成方法和执行波动要分别记录。待消歧结果可以保留为证据，但不能被强行变成一个确定 Seed / ADV 后全额反馈。目标已确认出闪时，直接进入成功流程；上述反查要求只服务于未成功轮的校准。

**6. 外部控制器提供了可借鉴的处理方式，但没有证明其成功率优于本项目。**

Pokémon Automation 的源码会结合每轮当时的补偿，估计未补偿的落点，再汇总历史；遇到多候选时，还会比较历史一致性。这支持“先把可比较样本换算到共同基准，再累积证据”的设计方向。其接近目标时还会微调继续界面等待；其中半帧参数是时间偏移，不代表 RNG 可以执行半次调用。[历史估计、校准与消歧实现](https://github.com/PokemonAutomation/Arduino-Source/blob/4dd891bfb69e3af3b67f28bbf3c574c7a0e7d979/SerialPrograms/Source/VideoGames/PokemonFRLG/Programs/RngManipulation/PokemonFRLG_RngCalibration.cpp#L425)

这一做法不能直接迁移为“跨所有 TV 圈和菜单状态取均值”。本项目需要先验证哪些参数变化可以用已知响应消除，哪些变化会改变落点分布。保留证据时仍须区分路径、菜单状态和观察可信度。

时钟也存在工具口径差异：Ten Lines 的 NX / NX2 时间换算使用约 59.7275 FPS，Pokémon Automation 使用 59.999977 FPS。本项目采用 60 / 120，不能单凭前一个工具就认定换算错误。应在统一计时起止点后，检验剩余误差是否随等待长度增长，区分固定偏移与时钟比例偏差。[Ten Lines 时钟配置](https://github.com/lincoln-lm/ten-lines/blob/fbd089b55e9a2a894cfa31d7da39f39febeb196a/src/tenLines/index.ts#L80)、[Pokémon Automation 时钟配置](https://github.com/PokemonAutomation/Arduino-Source/blob/4dd891bfb69e3af3b67f28bbf3c574c7a0e7d979/SerialPrograms/Source/VideoGames/PokemonFRLG/Programs/RngManipulation/PokemonFRLG_RngCalibration.h#L22)

**后续优化所需的本机证据**

通用机制已足以支持设计优化；仍需测量的是当前硬件、指令和具体路径的响应，而非要求用户继续解释通用乱数概念。

1. 同请求重复运行的联合 Seed / ADV 分布，以及目标奇偶和目标 TV 圈是否可重复到达。
2. 同路径菜单开／关的推进差和波动范围；验证 114 ADV 补偿，而非直接套用日志拟合出的新常数。
3. TV 稳定阶段的有效推进率、进出 TV 的转场成本，以及相邻圈的出现频率。
4. Seed 等待、F1、F2 的局部响应和毫秒取整影响；判断哪些细调改善命中分布。
5. 保持、修正和重新校准的退出条件，用实际成功轮数及耗时评价；目标出闪即成功，未完成运行保留未完成状态。

据此，优先设计“按流程估计分布、验证可达性、修正稳定偏差、在近目标且可达时保留参数观察”的控制器。公开资料和历史日志支持这个方向，尚不能承诺一两轮成功，也没有将运行一百轮的原因归结为单一机制。
