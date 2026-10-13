# OCR 原生迁移验证

2026-10-13。OCR 服务子阶段已接入 Electron；完整 Python 运行时迁移仍在进行中。ECS 内部的旧 Python OCR 适配随脚本宿主阶段移除，不能把此处结果称为整个应用不依赖 Python。

## 复用与兼容边界

- 官方 [ONNX Runtime C++ API](https://onnxruntime.ai/docs/api/c/) 1.30.0 Windows x64 CPU SDK，发布源码 `f2c39fe2f838cf35ce7da92824f5a5e3ee6e88a7`。归档 SHA-256 `c6ba983baf5681af108599675d2a89c2d145512d02de28aed0bff177cd0ba949`，构建再次核验 DLL SHA。MIT；附带官方 LICENSE 和 ThirdPartyNotices。
- 沿用 OpenCV 4.12.0 进行尺寸调整、轮廓、透视裁剪、PNG/JPEG 解码；没有自行实现图像算子。
- 直接编译 pyclipper 1.4.0 所用的 Clipper 6.4.2 原文件，提交 `f998920369565dca56d346bb30c5741e273f0b9b`。Boost-1.0；包装项目 MIT。源码及许可在 `third_party/clipper`，逐文件 SHA 可重复核验。
- RapidOCR 3.9.2 的预处理/后处理作为精确兼容参考。`third_party/rapidocr-reference` 从旧环境 wheel 提取，逐文件核验 RECORD；只作开发参考，不进入 Release 资源。没有声称它来自未经核实的 Git revision。Apache-2.0。
- 已审计 RapidOcrOnnx `675e73fe4c8b9e1d0be558bb5959a1b37696ed90`：其检测图量化、min/max 边、框取整、排序、裁剪和字符表与当前生产路径有差异，不能直接使用其默认流水线。原生实现仅适配既有语义，推理和算子仍由成熟库执行。
- 模型维持 `docs/ocr-model-selection.json` 中的三个固定文件及 SHA，字符表读取识别模型 metadata。方向分类器保持初始化/验证，不进行推理。
- BDSP 的区域、数字与文本判断移植冻结项目规则；Unicode 15.0.0 字符分类与词汇由旧 Python 3.12 导出为数据，不受 Windows 当前 locale 影响。

`poke-runtime --role ocr` 保留 `ocr.ready`/`ocr.error` 和 JSONL v1 请求响应，支持 `ocr.inspect`（默认方法）及行框诊断 `ocr.rows`。stdout 只输出 JSON；独立 OCR 进程不占有采集卡或控制器。推理 DLL 延迟加载，video/audio/controller/rng 角色无需加载模型或 ORT DLL。

保留的细节：reader 高度小于 64 时 cubic 放大两倍；通用引擎 min/max 边与窄图补边；按输入尺寸选择 960/1500/2000 检测上限；2×2 膨胀；0.2/0.45/1.4 检测参数；首点 y 分组后按 x 排序；6 张一批、48 像素高的识别输入；逐字符和均值两次五位小数舍入；0.5 文字阈值；首尾空白不自动删除。区域业务层保持框坐标加偏移后的双精度。

## 固定行为与验证

旧参考提交：`3f2916c806a031de94b1380cac6dbbd9747fb6c1`。冻结工具从 Git archive 导入旧模块；已有 golden 不允许被新输出覆盖。

| 资产 | 覆盖 | 比较规则 |
| --- | --- | --- |
| `tests/fixtures/ocr/reference.json` + 64 张 PNG | 153 项生产 reader/原始行框、中文/日文/英文/数字、多行、空画面、模糊/低对比、1×1 到 2200×768、64/960/1500 边界、裁剪、notes/stats/field 和错误 | 文字、顺序、框、五位小数置信度、业务 JSON、错误消息全部精确；只排除执行耗时 |
| `tests/fixtures/ocr/business-reference.json` | 202 项性质/个性、繁简与 Unicode、数字/HP/日期/歧义、坐标裁剪及扩展、置信度阈值、邻接文本和候选平手 | 精确结果及每次推理裁剪的尺寸、首尾像素、调用顺序 |
| `tests/ocr-client-regressions.cjs`、`ocr-cpp-client.cjs` | 迟到退出、启动取消、旧请求隔离、真实推理取消/立即重启、无 Python、缺失原生程序 | 原有生命周期断言与真实原生进程 |
| `tests/ocr-cpp-isolated.cjs` | 独立中文空格目录、System32-only PATH、模型及依赖全来自隔离目录 | 完整结果精确相等；枚举已加载模块，排除 Python、`.deps` 和源码目录 |
| `tests/ocr-electron.cjs` | React 页面按钮→预加载→正式 IPC→C++；保存的 ROI、繁体个性、HP、图像编辑器 OCR 接口 | 固定画面回放、页面实际显示、启动文件为 C++，Python 路径不可用 |

回归测试先失败后修复：旧程序缺少 OCR 角色；旧客户端仍启动 Python；布尔扩展参数和空参数错误信息；单精度 ROI 偏移将两个候选错误视为平手。最后一例旧版选 `58`，错误的单精度移植选 `67`，保留双精度后恢复，未放宽断言。

```powershell
npm run build:runtime
npm run test:ocr:cpp
npm run test:ocr:electron
npm run benchmark:ocr:cpp
npm run test:frlg:cpp
```

`test:ocr:cpp` 的 164 个 Node 测试通过，包含 153 个模型用例及原生测试程序中的 202 个业务规则；CTest 3/3 通过；FRLG 7 个入口（含原有 467 项 hash 和隔离运行）通过。前端构建通过。Electron 图像输入通过现有 `captureImage` 测试接口回放，不假称为硬件采集；页面等待保存的 ROI 加载后再点击，避免测试本身抢在配置初始化前操作。

原始结果：`node_modules/.tmp/cpp-migration/ocr-{parity.log,isolation.json,performance.json}`；页面截图 `node_modules/.tmp/ocr-review/native-ocr.png`。

## 实际性能与体积

同机、同输入、串行完整 JSONL 请求。第一项包含新进程启动与模型初始化，后两项复用进程；每次完整结果先与冻结值精确比较。毫秒：

| 请求 | Python 冷/热/热 | C++ 冷/热/热 |
| --- | --- | --- |
| 中文多行 | 1759.282 / 144.336 / 164.852 | 567.337 / 161.720 / 160.791 |
| 日文小字 | 1302.671 / 66.222 / 63.064 | 398.571 / 51.192 / 56.772 |
| 六项能力值、扩展一级 | 1436.670 / 221.102 / 207.734 | 572.324 / 194.365 / 211.152 |

收益主要来自移除解释器及包初始化；成熟推理引擎保持相同，不能把热推理的小幅波动当作普遍提速。

此时 `runtime/bin/Release` 原生子集实际为 **114,212,245 bytes**：EXE 1,049,600；OpenCV DLL 64,217,088；ORT DLL 16,462,648；ORT shared-provider DLL 21,816；三个模型 31,749,509；其余为 FRLG 数据、manifest 和第三方许可。不是最终 Electron 发布包；最终分发的 MSVC CRT 与其他模块仍须整体验收。

未验证：真实游戏画面识别率、真实采集卡/串口时序、全应用无 Python。现有图片明确为合成测试画面，适用于迁移一致性，不能代替实机准确率评估。
