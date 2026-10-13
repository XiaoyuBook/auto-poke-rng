# 图像标签 C++ 迁移

`electron/image-label-matcher.cjs` 的正式预览调用已进入 `poke-runtime --role image`，采用 JSONL v1，每次请求一个受控子进程。原有两任务上限、15 秒超时、关闭时终止、12MiB 单图限制和 UI 结果结构保持不变。缺少原生产物直接报错，无 Python 回退。

## 复用依据与兼容范围

- 使用现有 OpenCV 4.12.0 的 `matchTemplate/minMaxLoc/cvtColor/Sobel/GaussianBlur/Laplacian/threshold`，Apache-2.0，无新增 DLL。Base64 使用 Windows `CryptStringToBinary`，JSON 使用现有 nlohmann/json。
- 审计了 EasyCon 的 `CVSearch.cs`、`MatchFacts.cs`、`SearchMethod.cs`。可核实来源是 [auto-bdsp-rng 中的 EasyCon 快照](https://github.com/XiaoyuBook/auto-bdsp-rng/tree/76431843eb6ba3c3a021630cfafd7f5931a4bac2/third_party/EasyCon/src/EasyCon.Capture)，这些文件与该提交一致。其实现是 C#/OpenCvSharp，C++ 直接使用同一原生图像库；兼容适配遵循本项目冻结的 `easycon/native/image_labels.py`（GPL-3.0），不重新设计图像算法。
- 原方法 6–9、13 继续返回零分及相对位置 `(-1,-1)`；方法 11 保留负梯度饱和截断，方法 12 保留先模糊后边缘阈值；14 使用原 alpha mask，并将 NaN/Inf 替为 1 后裁剪。
- 非归一化分数、`ceil(score)`、阈值判定、稳定首个坐标、模板的灰度/BGRA 转换、128 项解码缓存均保留。OCR 标签的字符串相似度按 Python Unicode 码点计算，不退化为 UTF-16 代码单元。
- `ImageLabel::search/preflight` 是 C++ 脚本宿主共用的能力，已验证原脚本结果、输入帧不被修改和 OCR 回调裁剪。`image_label_assets.cpp` 已提供集合加载/根优先级/文件诊断；当前 ECS 生产宿主仍是 Python，正式执行入口的接入尚未完成。
- 集合JSON解析复用 [Boost.JSON 1.90.0](https://www.boost.org/doc/libs/1_90_0/libs/json/doc/html/index.html) 的官方 SAX，保留旧 JSON 接受的 Infinity/NaN 与超int64整数；坐标通过真实帧范围预检后才转换给 OpenCV。Boost来源/SHA/BSL-1.0与ECS相同；单翻译单元静态编译，关闭MSVC自动链接，不增加DLL、下载或解释器依赖。路径优先级、casefold排序与诊断为必要项目适配。

## 冻结与验证

`tools/freeze-image-label-reference.py` 只从基线 `3f2916c806a031de94b1380cac6dbbd9747fb6c1` 的 Git archive 导入旧实现，已有期望值不可覆盖。生成 34 张固定 PNG、300 项预览/脚本行为和 9 项 Unicode 相似度。随机种子 731，覆盖 640×480 画面、所有公开方法、空白、灰度、透明掩码、坐标/尺寸边界、亮度偏移、错误信息和阈值取整；全部字段精确比较，无浮点容差。

| ID | 输入与比较 | 命令 | 本阶段结果 |
| --- | --- | --- | --- |
| C04-IL | 300 项完整预览，冷/重复解码一致；脚本搜索/preflight/OCR 裁剪及 9 项字符串 | `npm run test:image-labels:cpp` | 305/305 Node，内含 C++ 全部用例，通过 |
| C05-IL | 两任务上限、关闭、缺 EXE、原生错误；禁用 Python | 同上 | 通过；迁移前分别因无 image 角色、Python ENOENT 失败 |
| E04-IL | React 搜索测试按钮→preload→正式 IPC→C++，标签保存/切换/独立窗口 | `npm run test:image-labels:electron` | 通过；未改前端，直接运行已构建页面完成验证 |
| G03-IL | 中文空格临时目录、仅 EXE/OpenCV、System32-only PATH、模块审计 | 同上 Node 命令的 isolated 测试 | 通过；没有 Python/ORT/开发目录模块 |
| C06-IL | 101项集合、6个真实IL；输入类型/编码/Unicode/大小写/大整数/非有限数/重复根/失败项/预检 | `npm run test:image-labels:collection:cpp` | 102/102 Node（含父测试）；输出全精确，资源从冻结Git提取 |

集合基线：`tools/freeze-image-label-collection.py` → `tests/fixtures/image-labels/collection.json`。没有改变旧黄金数据，临时根替换为 `<root>`，超int64以十进制对象编码。新测试先因缺少原生集合入口失败，再暴露含单引号名称的诊断差异；复用ECS已有Unicode repr后通过。集合完成后重新通过305图像测试、7/7 CTest与Windows Release构建。以下早期性能是图像匹配实测，不能作为新增集合加载的性能数据或最新EXE体积。

CTest 4/4、原有 OCR 164/164 回归再次通过。Electron 测试同时显示了尚未迁移的 ECS 自动校验 ENOENT，这不会被误记为脚本功能已经无 Python。实际硬件、游戏实拍和长期识别稳定性未验证；固定图和模拟视频不能代替实机。

## 同机实测

2026-10-13，i7-11800H，同一 640×480 固定输入，串行运行每个完整单次工作进程；每次均断言完整输出一致。所有测量包含进程启动，符合当前生产的一请求一进程路径。

| 方法 | Python 三次 ms | C++ 三次 ms |
| --- | --- | --- |
| CCOEFF_NORMED | 322.631 / 319.397 / 310.870 | 177.610 / 168.970 / 165.853 |
| alpha SQDIFF_NORMED | 348.834 / 325.517 / 328.945 | 167.769 / 167.197 / 167.389 |
| XY 边缘 | 294.811 / 328.858 / 330.002 | 175.411 / 168.733 / 181.070 |

命令 `npm run benchmark:image-labels:cpp`；原始报告 `node_modules/.tmp/cpp-migration/image-label-performance.json`。该功能必需的原生子集实测 65,290,240 bytes：EXE 1,073,152，OpenCV 64,217,088；没有为图像标签新增独立库。不是完整 Electron 发布体积。隔离模块清单在 `image-label-isolation.json`，差分日志在 `image-label-parity.log`，都位于上述报告目录。
