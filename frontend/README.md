# 宝可梦自动乱数 · 新版前端

中文前端使用 React 18、TypeScript 和 Vite。正式构建由 Tauri v2 加载。浏览器通过 Vite 开发服务器使用 `src/sample/` 的本地数据和事件回放，侧栏左下角显示「样例数据」。侧栏顶部是游戏切换器，导航和命令面板都由 `src/data/games.ts` 的游戏注册表生成；珍钻复刻、火红·叶绿与剑·盾可用。当前游戏保存在 `ui.game` 并记在本机，运行任务或脚本时不能切换。火红·叶绿的「一键乱数」页（`src/pages/Frlg.tsx`）调用 `frlg.*` 命令搜方案并启动原生校准，运行态与停止沿用脚本槽。配置、运行和结果是同一页的几幕，走到哪一幕由 store 的 `frlgView` 判定：状态和请求在 `Frlg.tsx`，画面在 `FrlgStage.tsx`，点开一项后的内容在 `FrlgTarget.tsx`（目标与条件）和 `FrlgPanels.tsx`（方案与运行），运行时的场地在 `FrlgField.tsx`。能否开始和按钮旁的原因共用 `runChecks` 的判定。轮次、步骤、每轮差多少和停止原因由 `src/lib/frlg-progress.ts` 从来源为 `frlg` 的日志里读，认不出的话照原样显示。搜索用的游戏与 ID 取自侧栏的火红叶绿存档（`src/lib/frlg-saves.ts`，存于 `frlg.settings` 的 `saves`），存档弹窗与珍钻复刻共用 `src/ui/Saves.tsx` 的列表。样例后端用 `src/sample/frlg.ts` 的演示目录和按请求推出的固定方案走通这一页，点「开始」后默认回放一轮，约 20 秒；校准方式选「连续」时约 70 秒回放五轮直到命中，不做真实搜索；资格检查只按路线与神秘礼物判断。剑·盾只有「搜索」页（`src/pages/SwshSearch.tsx`）和共用的脚本页，调用 `swsh.*` 命令，不连接设备。点开一项后的内容在 `SwshTopics.tsx`，结果表的列在 `SwshTable.tsx`。缺省值、提交前的检查和写成请求都在 `src/lib/swsh-search.ts`，检查与后端的拒绝条件一致，对当前遭遇不起作用的填写内容在写成请求时去掉。启动检查提示设备、模板、脚本选择和目标号码等可见缺项。样例仅演示操作，实际检查以桌面端为准。

## 启动

```powershell
cd frontend
npm.cmd ci
npm.cmd run dev      # http://127.0.0.1:5173/
```

| 命令 | 作用 |
| --- | --- |
| `npm run dev` | 开发服务器（含样例后端） |
| `npm run build` | 类型检查 + 生产构建到 `dist/` |
| `npm test` | 单元测试（宿主适配器、任务状态、框选几何等） |
| `npx vitest run src/desktop/preview-bench.test.ts` | 用虚拟时钟逐帧统计主窗和独立预览窗的 store 监听、选择器、序列化、React 渲染及画布绘制次数 |
| `npx vitest run src/desktop/log-bench.test.ts` | 测量实时日志 1 千 / 1 万条时的连续增量渲染、引用读取、React 提交和 JS 堆 |
| `npm run verify:build-order` | 在临时目录检查干净构建、开发后构建、构建后开发再构建及重复构建的所有产物路径和 SHA-256 |
| `npm run shots` | 验收走查：用本机 Edge 无头浏览器走通关键情形，断言并截图到 `screenshots/`（需先 `npm run dev`；可用 `EDGE=` 指定浏览器路径） |
| `npm run verify:r2` | 第二轮整改验收：目标与条件组、测种配置弹窗的新增/编辑与框选、搜索选择器、表单对齐、监看栏、火叶的准备事项、声音来源与运行历史，截图到 `screenshots/r2/` |
| `npm run verify:video` | 视频画面可复现校验：固定时钟下把每个画面截图两次并比较，同时核对讲解锚点齐全，见下文「制作视频」 |

开发资源由 `node scripts/copy-assets.mjs --dev` 准备，遇到 `public/sample` 中内容不同的同名文件时提示备份。正式构建按清单直接读取 `docs/assets` 中的字体和图标，保留 `public` 中的用户文件。`npm test` 包含用户文件保护及多分块污染反例，仓库根目录的 `.\scripts\test-affected.ps1 -Full` 还会执行四次隔离构建，并检查替换开发图标后发布包内容仍然一致。

宝可梦立绘不入库，放在本机 `public/home/<全国图鉴号>.webp`，闪光配色放在 `public/home/shiny/`，开发时直接显示。`npm run build` 默认不打包立绘和 `public/versions` 的版本图标，自用构建先设环境变量 `BDSP_LOCAL_ART=1`。画布为正方形，主体居中，建议 192 像素。取自 [PokeAPI/sprites](https://github.com/PokeAPI/sprites/tree/712e6d9f915a1d2bdfbe991d04eea75e3ad950e7/sprites/pokemon/other/home) 的 HOME 立绘。缺哪只就用 `docs/assets/pokemon` 的像素图标显示哪只。

两套走查默认连接 `http://127.0.0.1:5173/`，可以通过 `BASE` 指定独立开发服务器，用 `SCREENSHOT_DIR` 将输出放入新目录，保留以往截图。第二套脚本写入其下的 `r2/`。在 `frontend` 下打开两个 PowerShell 终端，分别执行下列命令。

```powershell
# 终端一
npm.cmd run dev -- --port 15173
```

```powershell
# 终端二
$env:BASE = 'http://127.0.0.1:15173/'
$env:SCREENSHOT_DIR = Join-Path $env:TEMP ("bdsp-shots-" + [guid]::NewGuid())
npm.cmd run shots
if ($LASTEXITCODE) { throw '浏览器场景走查失败' }
npm.cmd run verify:r2
if ($LASTEXITCODE) { throw '配置和画布走查失败' }
foreach ($check in 'hunt-config','hunt-compat','hunt-draft','hunt-script-fixes','records-logs','device-tools') {
  node "scripts/verify-$check.mjs" $env:BASE
  if ($LASTEXITCODE) { throw "$check 走查失败" }
}
```

专项走查使用当前双阈值配置。`hunt-compat` 使用 201 条样本实际翻页、划除和恢复，为「上次实际」回放两次估算响应。`device-tools` 回放活帧事件和校准取消回执，验证 64 眨测种锚点、已保存 OCR 框与重试。`hunt-script-fixes` 在 `hunt.preflight` 回执中注入过场或逃跑脚本失效项，选好脚本后恢复样例响应。走查和页面测试共用[网关预检夹具](../crates/core_scenarios/tests/fixtures/sample-preflight.json)，由 [`sample_preflight_matches_gateway`](../crates/core_scenarios/tests/ocr_readiness.rs#L141) 调用 Rust 网关逐项核对。

走查截图仅保留在本地或 CI 产物中，不纳入主线版本控制。历史完整快照可从 `archive/easycon` 分支恢复。

## 构建 Windows Tauri 桌面应用

`tauri-shell` 的默认入口加载 `frontend/dist` 中内置的 React 页面，并连接 Rust 核心网关。干净检出后，在仓库根目录执行以下 PowerShell 命令。需要 MSVC 构建工具、Node.js/npm 和 WebView2 Runtime。

```powershell
git submodule update --init --recursive third_party/Project_Xs_CHN
npm.cmd --prefix frontend ci
npm.cmd --prefix frontend run build
cargo build --locked --manifest-path tauri-shell/Cargo.toml --release
```

用 `tauri-shell/target/release/tauri-shell.exe` 启动后可离线加载 React 界面。若设置了 `CARGO_TARGET_DIR`，在该目录的 `release/` 下查找。启动参数与分发步骤见 [Tauri 宿主说明](../tauri-shell/README.md)。实机验收以 PySide6 为基准，见[验收安排](../docs/RUST_TAURI_ARCHITECTURE.md)。

[T26](../docs/records/RUST_TAURI_MIGRATION_TASKS.md#74-工作流桌面与合并顺序) 接入后，在合成设备模式连接 `synthetic:live-blink` 与 `VIRTUAL-EASYCON`，确认主窗和独立预览都能连续刷新，定格后可以框选并保存模板。再检查手动测种、脚本与自动任务预检，从自动任务页面点击「开始」并打开「轮次记录」。自动 TID 取名完成后由玩家人工核对训练家卡片，旧的屏幕 OCR 校验选项不再参与流程。需要实际 Windows WebView2 确认切窗、输入法组合期间的按键过滤以及这些合成设备的 IPC 行为。

## 样例场景

点击侧栏左下角「样例数据」可切换场景，切换时释放前一实例的订阅和定时器，重新加载一份快照。也可以通过下表中的 URL 直接打开。

定点任务点击「开始」时，界面先把本次要用的测种配置中改过的参数写回文件，再将当前配置和本次明确修改的 delay 一起提交给 `hunt.start`。受理后保存配置，拒绝时保留编辑草稿。浏览器可演示准备、捕获、取消和手动停止。脚本正文供编辑器读写，选择器从目录显示随包参数。普通定点的轮次摘要使用等待场景的固定帧数。等待场景只在收到进度事件时更新 Adv，倒计时沿用界面插值。`shots` 在切页期间回放第二条进度，检查信标和返回后的显示。要看一轮从头演到尾，用下文的回放参数 `&play=`。

定点数据、个体值和 TID/SID 由 `src/sample/rng.ts` 按所给 Seed 实际推算，与 Rust 共用[标准结果](../crates/test_corpus/rng/pokefinder_vectors.json)核对，因此教学画面里的数值与正式版一致。定点推算最多 300 万帧，ID 表最多 2 万行。剑盾的样例（`src/sample/swsh.ts`）只有几个区域，关菜单消耗照内核的公式推算，搜索结果按 Seed 打散得到，不是游戏里的真实结果。自动任务的候选从同一套推算里取样，Seed 和目标 Adv 仍是固定样例。眼睛和搜图标签画布用本地样例帧做归一化互相关匹配，便于观察框选位置和阈值变化。OCR、文字标签评分和校准使用固定回执。脚本编译、配置合法性、版本与同步条件、过场时序、判闪、搜索和 delay 准入与估算由 Rust 回放、桌面合成设备或实机验证。

| URL | 场景 |
| --- | --- |
| `?scene=setup` | 定点配置，只缺一份必需的撞闪脚本 |
| `?scene=capture` | 定点测种，眨眼进度 17/40 |
| `?scene=waiting` | 定点第 4 轮，等待触发帧（含同轮重新搜索） |
| `?scene=shiny` | 定点已过触发帧，撞闪脚本运行中 |
| `?scene=ocr` | 定点 OCR 判闪 |
| `?scene=guard` | OCR 未出闪，而反查唯一匹配为闪光，反查保护停机 |
| `?scene=starter` | 御三家全自动运行中，等待选择时机 |
| `?scene=starterUnknown` | 御三家未识别到战斗按钮，停机等待人工核对 |
| `?scene=tid` | TID 乱数，等待取名触发帧 |
| `?scene=tidDone` | 取名脚本已执行，显示确认结果 |
| `?scene=fresh` | 首次使用，设备未连接 |
| `&page=<页面>` | 直接打开某个页面：`hunt`、`tid`、`static`、`records`、`capture`、`iv`、`script`、`ocr`、`label` |
| `&page=frlg&game=frlg` | 本次会话切到火红·叶绿并打开一键乱数页（不改本机记住的游戏） |
| `?game=swsh` | 本次会话切到剑·盾并打开搜索页（不改本机记住的游戏） |
| `#/preview` | 独立视频预览窗口 |

`Ctrl+K` 打开命令面板，可跳转到任意页面或工具。

## 制作视频

宣传和教学视频由脚本驱动浏览器样例自动生成，不面向玩家。画面与玩家所见相同，地址参数只决定从哪里演起、怎样呈现：

| 参数 | 作用 |
| --- | --- |
| `&mode=record` | 隐藏「样例数据」标记（侧栏和预览窗），游戏切换器不显示规划中的游戏。样例不含个人路径和凭据，画面无需另做遮蔽 |
| `&motion=<倍率>` | 缩放全部动效时长，`0` 关闭动效，`2` 放慢一倍，取值 0～10 |
| `&play=<结局,…>` | 点「开始」后按后端发事件的顺序回放，一轮一个结局。定点有 `shiny` 出闪、`guard` 反查保护、`miss` 未出闪、`none` 没有候选、`error` 出错、`user` 等人点停止；自动 TID 有 `named` 取名完成、`late` 错过触发帧、`absent` 没有目标号码；测种页有 `solved` 和 `error`。样例缺的撞闪脚本会自动补上 |
| `&from=<阶段>` | 与 `&play=` 同用：打开页面就从这一步演起，此前各步的用时照常补齐。阶段名见 [`Phase`](src/contract/types.ts) |
| `&modal=` | 直接打开弹窗：`command`、`saves`、`log`、`keymap`、`scale`、`update`、`guide` |
| `&popover=` | 直接打开浮层：`video`、`easycon`、`notify`、`base`、`help`、`game` |

其余参数原样交给页面，例如 `page=static&seed0=…&seed1=…`、`page=tid&view=id-table`、`page=records&runId=R3M9A&round=3`、`page=records&view=cands`、`page=ocr&region=hp`、`page=label&name=…`。脚本里也可以调用 `window.__director.play({ kind: 'tid', rounds: ['absent', 'named'], speed: 2 })`，见 [`director.ts`](src/sample/director.ts)。

[`stage-clock.mjs`](scripts/stage-clock.mjs) 负责冻结和推进页面里的时间，出片脚本与 `npm run verify:video` 用同一份。逐帧截图的写法如下，按 1280×720 的版面放大 1.5 倍，成片 1920×1080，字号适合在手机上看。每帧约 0.1 秒，一分钟成片约需三分钟：

```js
import { chromium } from 'playwright-core';
import { openStage, STAGE_ARGS } from './stage-clock.mjs';

const browser = await chromium.launch({ executablePath, args: STAGE_ARGS });
const stage = await openStage(browser, `${base}?scene=setup&play=miss,shiny&mode=record&motion=1`, { width: 1280, height: 720, scale: 1.5 });
await stage.advance(1500);                            // 等入场动效结束
const box = await stage.locate('hunt-start');         // 讲解对象的位置和大小，用来画指针、放大和标注
await stage.click('[data-tour="hunt-start"]');
for (let i = 0; i < 300; i += 1) {
  await stage.advance(1000 / 30);                     // 每秒 30 帧
  writeFileSync(`${out}/${String(i).padStart(4, '0')}.png`, await stage.shot());
}
if (stage.errors.length) throw new Error(stage.errors.join('\n'));
```

讲解对象用 `data-tour` 属性定位，不依赖文案和样式类名：

| 页面 | 锚点 |
| --- | --- |
| 外壳 | `shell-game-switcher`、`nav-<页面>`、`device-dock`、`monitor-video`、`monitor-log`；运行时翻看其他页另有 `shell-beacon` |
| 定点配置 | `hunt-target`、`hunt-options`、`hunt-start`；清单 `hunt-item-eye`、`-scripts`、`-timing`、`-more`，已有 Seed 时另有 `hunt-item-seed`；点开的一项 `hunt-stage` |
| 自动 TID 配置 | `tid-target`、`tid-pool`、`tid-options`、`tid-start`；清单 `tid-item-eye`、`-scripts`、`-timing`、`-more`；点开的一项 `tid-stage` |
| 运行 | `run-hero` 正在进行的一步、`run-timeline` 本轮步骤、`run-locked` 条件或目标、`run-rounds` 各轮、`run-actionbar` 停止按钮；停机后为 `run-report`、`run-stats`，取名完成另有 `tid-result` |
| 定点数据 | `static-seed`、`static-save`、`static-generate`、`static-one`、`static-rows`；清单 `static-item-species`、`-range`、`-lead`、`-filter`；点开的一项 `static-stage`、`static-iv` |
| ID 表 | `idt-seed`、`idt-range`、`idt-targets`、`idt-generate`、`idt-rows` |
| 测种与校正 | `capture-beads`、`capture-config`、`capture-score`、`capture-go`、`capture-result`；校正时 `capture-known`、`capture-npc`；`capture-recent` 最近 Seed |
| 个体值计算 | `iv-species`、`iv-levels`、`iv-abacus`、`iv-nature`、`iv-characteristic`、`iv-hidden-power`、`iv-calculate` |
| 轮次记录 | `records-filter`、`records-rounds`、`records-export`、`record-summary`、`record-steps`、`record-numbers`、`record-seed`、`record-report`、`record-frlg`、`record-timeline`、`record-log`；候选 `record-one`、`record-rows` |
| 脚本 | `script-name`、`script-edit`、`script-code`、`script-go` |
| OCR 区域 | `canvas`、`ocr-now`、`ocr-regions`、`ocr-go`；判闪一组另有 `ocr-calibration`、`ocr-starter` |
| 搜图标签 | `canvas`、`label-list`、`label-name`、`label-method`、`label-template`、`label-text`、`label-test`、`label-save`、`label-new`、`label-use` |
| 火红·叶绿 | `frlg-species`、`frlg-conds`、`frlg-plan`、`frlg-run`、`hunt-start`，运行页锚点与上面相同 |
| 弹窗与浮层 | `seed-editor`（内有 `seed-score`、`seed-threshold`、`seed-timing`）、`delay-strategy`、`delay-estimate`、`delay-settings`、`delay-samples`、`correction`、`device-fault`、`command`、`full-log`、`scale`、`update`、`video-panel`、`easycon-panel`、`notify-panel`、`notify-qq`、`base-panel`、`help-menu` |

改动出片画面后运行 `npm run verify:video`：主要画面和几段回放各截图两次，两次须一致，锚点须在画面内，不得出现「样例」字样，也不得有加载失败。新增页面或锚点时，把它补进脚本的 `VIEWS`。维护时注意：

- 定时器、`Date` 和动画帧由 Playwright 的 `page.clock` 冻结，CSS 动画与过渡走浏览器自己的时间轴，由 `stage-clock.mjs` 逐个停住再摆到同一时刻。应用内没有虚拟时钟。
- 每推进一步都要等在途请求结束、真实渲染帧到达。缺了前者，懒加载模块、字体分片和帧图时有时无；缺了后者，画布会按旧尺寸多画一帧，球的走位越差越远。
- 打开页面前只调 `pauseAt`，不先调 `install`。后者让时间按真实流速先走几毫秒，动画帧的起点就不固定。
- 吸顶表头的文字偶尔落在不同的亚像素位置。这种差别只沿笔画边缘出现，5×5 邻域的平均差很小，校验予以放行；凡有一块 7×7 的方块全部不同，或平均差超限，即判为不一致，因此换一个数字、略微变色都会报出。

## 目录

```
src/
  contract/types.ts   前后端契约（事件、操作、数据结构）—— 对接以此为准
  store.ts            前端状态与事件归约，画布通过 usePreviewFrame 订阅同一快照中的预览帧
  desktop/            Tauri 适配：IPC 与事件 tauri.ts、实时预览 live-preview.ts、标题栏 window-chrome.ts
  data/               游戏注册表 games.ts、版本 versions.ts、宝可梦与文案常量 game.ts
  lib/                共用逻辑，如坐标换算 geometry.ts、格式化 format.ts、动效倍率 motion.ts
  ui/                 外壳、各页共用的工作台 desk.tsx 与清单 stage.tsx、视频舞台（Canvas 框选）、测种配置、运行页
  pages/              定点乱数、TID、定点数据、轮次记录、工具页、火红·叶绿、剑·盾搜索
  sample/             开发用样例：场景与命令回执 backend.ts、按 Seed 推算 rng.ts、一轮回放 director.ts、画布匹配 match.ts、火红·叶绿演示 frlg.ts、剑·盾演示 swsh.ts、脚本样例 scripts.ts
scripts/shots.mjs     验收走查脚本
scripts/verify-r2.mjs 第二轮整改验收脚本
scripts/stage-clock.mjs 冻结并推进页面时间，出片与 verify:video 共用
screenshots/          最近一次走查的实际渲染截图与 results.json
```

后端接入方式见 [BACKEND_CONTRACT.md](./BACKEND_CONTRACT.md)。
