# FRLG 完整入口回放与 C++ 宿主绑定

2026-10-14，冻结 Python 参考为 `3f2916c806a031de94b1380cac6dbbd9747fb6c1`。正式 ScriptRunner 已调用原生 script 角色；本阶段将全部 FRLG 回调注册抽为 `frlg::bind_script_project`，供生产宿主和完整入口回放共用。每次运行创建独立状态，不新增库或 DLL。

## 复用与比较边界

沿用已验证的 PokeFinder RNG/跳步、原生 ECS、查表、主反查/细分、Vote、BINGO、孵蛋反查及 RapidFuzz 名称匹配。项目专用代码仅为回调工厂和测试边界适配，不重写现有算法。依赖版本、官方来源与许可证见 [模块复用表](CPP_MIGRATION_CONTRACT.md)。

黄金工程字节来自旧生成器的 `frlg-generator-reference.zip`；`tools/freeze-frlg-workflows.py` 从冻结 Git 提取旧宿主、旧回调及菜单模型。仅替换首个用户配置赋值，完整运行正式/时间轴 ECS，不替换函数体、不裁剪 AST。相机观测、设备回复及 TIME 时钟受控：每次 TIME 读取推进 1ms，控制序列按真实参数累计等待。既有黄金行重采必须保持不变。

26 个会话共 **380,224 条语句轨迹、1,754 次相机观测、2,745 次请求**。比较全部有序事件、控制请求、观测名称/参数/消费数量、完成状态和错误位置；每条 ExecutionPoint 除绝对 started_at 外以 canonical JSON 累计 SHA256，另比较总条数和最终虚拟时钟。临时工程根路径统一为 `<root>`；没有浮点容差。单会话 250,000 条独立保护上限，触发上限的结果不能作为完成用例。

这是完整 ECS 与正式 FRLG 回调的模拟边界回放，**不是完整生产宿主、真实视频预检或实机验证**。旧回放包装器和原生回放均声明 `requiresVideo:false`，固定输入代替相机；不声称取得视频租约。真实 ScriptRunner、共享帧/ORT、控制租约、断连和进程退出由已有宿主与正式客户端测试分别覆盖。

## 固定场景

每项均包含 formal / timeline 两个入口。

| 场景 | 冻结旧行为/覆盖 |
| --- | --- |
| wild-shiny | HOME_BUFFER 持续存在、恢复失败 20 次后仍继续并遇闪停止；这是旧行为，迁移没有修复它 |
| home-normal-shiny | 正常 HOME 恢复、初始化、第二轮遇闪 |
| menu-shiny | 旧 StartMenu 模型完整设置菜单/快捷登记，随后遇闪 |
| non-target-shiny | OCR 为 `Wild ZUBAT appeared!`，精确比较原输出 |
| capture-normal | 普通战斗形态、抓获后能力页出闪停止；不把它计为完整反查 |
| capture-shiny | 允许出闪继续抓捕、能力页出闪停止 |
| capture-reverse-exact | 完整抓捕、能力读数、主反查、独立唯一候选、精确校准命中并停止 |
| cancel-encounter | 早期未限定源码的取消样本实际发生在启动 WAIT 10000，原样保留 |
| cancel-inside-encounter | 明确在 `lib/17_获取_野生目标.ecs` 的 WAIT 10000 等待中取消 |
| controller-disconnect | 第 30 次请求报“模拟控制器已断开”，核对源码位置与终态 |
| controller-timeout | 第 35 次请求报“控制器序列执行超时”；模拟超时回复，不是实时时限测量 |
| starter-shiny | 完整御三家入口，能力页出闪停止 |
| static-shiny | 完整超梦定点入口，出闪停止 |

完整反查输入来自已有独立 `frlg-golbat-plan.json`：Seed `7422`、Advance `25296`、Hardy、母、LV46、IV `30/28/31/31/31/30`，按原种族值得到 `HP138/ATK91/DEF83/SPA79/SPD88/SPE101`。只在该模拟中关闭闪光标签、固定 Seed 容差 0 和 TV `25295–25297`，让流程进入反查。冻结工具强制要求“独立唯一落点”“已命中目标，脚本停止”“自动校准结束，停止脚本”，防止提前退出冒充成功。

## 验证命令与结果

| 命令 | 结果 |
| --- | --- |
| `.deps/script-python/Scripts/python.exe -X utf8 tools/freeze-frlg-workflows.py` | 从旧 Git 重采 26 会话，既有期望不变；ZIP 2,682,837 bytes |
| `npm run build:runtime` | Windows x64 Release 全量构建通过 |
| `npm run test:frlg:workflows:cpp` | 27/27（26 子场景及父测试），无跳过，20.374 秒 |
| `ctest --test-dir runtime/build -C Release --output-on-failure` | 9/9 通过 |
| `node --test --test-concurrency=1 tests/script-host-protocol-cpp.cjs tests/frlg-main-reverse-client.cjs tests/frlg-egg-reverse-client.cjs tests/frlg-bingo-client.cjs tests/frlg-vote-client.cjs tests/frlg-ocr-names-client.cjs tests/script-host-video-cpp.cjs tests/device-regressions.cjs tests/frlg-execution.cjs` | 132/132，无跳过，90.689 秒 |
| `node --test --test-concurrency=1 tests/script-host-video-client.cjs` | 1/1，独立 Release 中正式客户端、真实共享帧/ORT、帧失败后释放，17.646 秒 |

报告位于 `node_modules/.tmp/cpp-migration/workflows-{baseline,build,parity,ctest,regressions,video-client}.log` 及 `workflow-<id>.json`。原生回放使用 Unicode `wmain` 接收中文路径；`frlg-workflow-replay.exe` 仅用于测试，不进入发布包。

本阶段没有性能优化主张；上述回放耗时不能视为实机执行加速。各计算/推理模块的同机性能报告仍有效，完整发布包性能/体积和全应用无 Python 审计继续后续阶段。实机 Switch、真实 OCR/声音准确率、长时序与完整硬件抓捕均未验证。
