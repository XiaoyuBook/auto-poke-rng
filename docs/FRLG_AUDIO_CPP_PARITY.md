# FRLG 音频实验的 C++ 兼容迁移

冻结点：`3f2916c806a031de94b1380cac6dbbd9747fb6c1`。正式 `ScriptRunner` → C++ `script` 角色 → `AudioDiagnostic` 已接通；读取既有独立音频进程的 HTTP PCM，不另开设备，不启动 Python。音频仍是阈值 0.85 的日志实验，不参与抓捕或停止决策，不为控制语句增加等待。

## 复用与部署

| 能力 | 复用来源 | 项目适配/分发 |
| --- | --- | --- |
| FFT、相关匹配 | [OpenCV 4.12 DFT](https://docs.opencv.org/4.12.0/d2/de8/group__core__array.html)、`matchTemplate(TM_CCORR)` | 沿用已有 Apache-2.0 DLL；保留旧 8kHz 线性采样、Hanning/谱指纹、逐声道平均、首个最大值及输出舍入规则，没有新 FFT 引擎 |
| PCM WAV 读取 | [Windows 官方 MMIO](https://learn.microsoft.com/windows/win32/multimedia/multimedia-file-i-o) | RAII 管理 `HMMIO`；使用系统 `winmm.dll`，不增加第三方部署包 |
| 只读 PCM 消费者 | [cpp-httplib 0.20.1](https://github.com/yhirose/cpp-httplib/tree/v0.20.1) | 沿用 MIT 库、原单包/批协议；独立游标、格式/丢包检查、完整批解码后提交游标；400ms 超时使用可用的 duration 重载 |
| 窗口与生命周期 | 既有 ECS trace、Unicode/JSON、标准线程/RAII | 仅实现项目源代码采样门、缓存和诊断队列；采集和分析线程分离；16秒、3,200包及16MiB三重上限 |
| 参考音效 | 原有 `runtime/assets/frlg-audio/` 两份 WAV | 来源及限制保留于该目录 README；CMake 原样复制到 EXE 旁 `frlg-audio/`，没有 Python 资源路径回退 |

源代码采样门保持旧 lib17 甜甜香气/碎岩/钓鱼的已核实位置；嵌套 OCR 不提前截断，截止于我方入场 A 前、遭遇函数提前返回或时长上限。甜甜香气窗口仍为 13秒。250ms 尾包宽限只用于排空 PCM，不延长截止时间；读流失败报告“无法判定”，脚本可继续。关闭时等待本次诊断收尾并销毁读流/工作线程。

## 基线、比较规则及验证

`tools/freeze-frlg-audio.py` 和 `tools/freeze-audio-reader.py` 从冻结 Git 对象运行旧 Python，新增或重采不能改写既有期望。`frlg-audio-reference.zip` 为 14,881,867 bytes，包含 71用例、8固定时钟轨迹及52个 PCM/WAV/特征 blob；`audio-reader-reference.zip` 为26,980 bytes，包含25会话、38读取。

覆盖真实参考音效、立体反相/mono、增益、8k–192k采样率、零/短输入、固定噪声、100/1000/2000Hz周期输入、晚到音效/截止后排除、缺头尾/丢包/格式变化/时间戳错误、NaN/Inf、WAV元数据、真实生成库和Unicode空白。源代码轨迹覆盖重复 WAIT、嵌套 OCR、提前 RETURN、无后续 progress 时后台截止与 close。

发布的分数、offset、判断、错误和日志精确相等；内部 float32 谱特征及未舍入相关分数只允许预先约定的绝对误差 ≤2e−6，依据为两种 double FFT 实现和 float32 累加舍入。实测44,730个特征值最大绝对误差4.884981308350689e−7，raw score最大误差2.980232238769531e−7。真正完整窗口的 0.85±0.000002 两侧样本，最终 candidate/not_detected 均精确。

最早的两项 threshold 用例按未裁剪内核标定，旧窗口裁去首样本后均得到0.8244；保留这两个旧期望，另外追加 `window-threshold-*` 验证完整窗口阈值两侧，没有改名掩盖或放宽最终结论。

| 验证入口 | 结果 |
| --- | --- |
| `npm run test:frlg:audio:cpp` | 111/111，包含内核/固定时钟80、reader26、正式客户端5 |
| `node --test tests/frlg-audio-diagnostic.cjs` | 3/3；其中旧音频14/14、旧reader3/3 |
| `npm run build:runtime`；`ctest --test-dir runtime/build -C Release --output-on-failure` | Windows x64 Release全量构建、9/9 CTest；新增缓存三重上限后重建音频测试目标，1/1复验通过 |
| 宿主协议、日志、共享视频、生成客户端、FRLG执行、音频集成/监管、启动器相邻 Node 回归 | 114/114，命令见下方 |
| 两个冻结工具再次运行 | 已有期望不变 |

相邻回归命令：

```powershell
node --test --test-concurrency=1 tests/script-host-protocol-cpp.cjs tests/frlg-script-logs-cpp.cjs tests/script-host-video-cpp.cjs tests/frlg-generator-client.cjs tests/frlg-execution.cjs tests/audio-integration.cjs tests/audio-supervisor.cjs tests/runtime-launcher-regressions.cjs
.deps/script-python/Scripts/python.exe -X utf8 tools/freeze-frlg-audio.py
.deps/script-python/Scripts/python.exe -X utf8 tools/freeze-audio-reader.py
```

修复前，旧宿主兼容测试明确失败于原生宿主忽略 `audioDiagnostic`，缺少“音频源未连接”日志；保留修复前日志 `node_modules/.tmp/cpp-migration/audio-host-before.log`。现在启用/禁用音频实验的全部控制请求一致，停止音频子进程只产生 unknown；取消 WAIT 后只允许中性释放，按键与租约都释放。

正式客户端在中文空格独立目录、System32-only PATH、无效 Python 路径执行；目录仅有 EXE、OpenCV、许可和WAV。实际启动原生 script/controller/audio 角色，spawn和已加载DLL审计没有Python、ORT或开发目录，系统 WINMM 已实际加载。报告为 `node_modules/.tmp/cpp-migration/audio-diagnostic-isolation.json`。音频来自 synthetic、OCR/图像答案为ECS模拟，这不是实机或完整应用验收。

## 同机器实测

命令 `npm run benchmark:frlg:audio:cpp`，Windows 11、i7-11800H。双方常驻进程收到相同JSONL请求，每次读取相同PCM/WAV、构建同一窗口；3次交替，计时外比较发布结果精确相等。表中首列为该场景首次请求，后两列为热进程请求；OS文件缓存未控制。记录时间2026-10-14，原始报告 `node_modules/.tmp/cpp-migration/audio-performance.json`。

| 场景 | Python三次 / ms | C++三次 / ms |
| --- | --- | --- |
| opponent-with-comparison | 44.703 / 25.181 / 23.278 | 21.616 / 16.962 / 18.815 |
| late-opponent | 25.865 / 30.969 / 25.717 | 22.709 / 21.389 / 21.124 |
| post-cutoff-excluded | 41.967 / 37.078 / 40.135 | 26.000 / 28.968 / 28.776 |

进程启动单次Python370.304ms、C++45.267ms，单次观测不当作稳定统计。上表只衡量诊断窗口处理，不是完整脚本等待或最终应用性能。

| 当前原生子集 | 实测bytes |
| --- | ---: |
| poke-runtime.exe | 4,123,648 |
| opencv_world4120.dll | 64,217,088 |
| shiny-effect-original.wav | 148,268 |
| shiny-effect-enhanced.wav | 148,268 |
| 以上合计 | 68,637,272 |

系统DLL不计入产物。这里未包含Electron、OCR模型、其余数据/许可，不能作为最终包大小。实机采集、真实正负音效准确率及0.85阈值校准仍**未验证**：需连接Switch与采集卡，开启现有音频实验，用普通/闪光固定录制分别验证窗口、检出与无控制行为变化。完整FRLG/BDSP流程、生产Python清理与最终发布继续后续阶段，完整Goal未完成。
