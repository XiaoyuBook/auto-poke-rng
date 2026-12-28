# 议题 #101 调研：火叶文字识图改用 OCR

可复现的实验脚本与结果表，结论见[议题 #101](https://github.com/XiaoyuBook/auto-poke-rng/issues/101)。不参与产品构建。

| 文件 | 内容 |
| --- | --- |
| `ocr_bench.rs` | 合成画面、施加干扰，把同一画面交给仓库的 `Reader` 和产品 OCR 引擎，逐条写出原始读数 |
| `run.sh` | 在仓库外的临时工作树里把 `ocr_bench.rs` 挂成 `reader` 的子模块，编译并分片运行，不改当前检出 |
| `analyze.py` | 汇总三项计数、门槛扫描和逐档对比，只用标准库 |
| `restricted_decode.py` | 用同一份 `rec.onnx` 试限定字符集的解码（产品引擎目前没有这个入口） |
| `results/` | 汇总表 |

## 复现

1. 按 `tauri-shell/resources/ocr-manifest.json` 取得模型并核对 sha256，放进同一目录：`det.onnx`、`rec.onnx`、`dict.txt`（仓库内的 `ocr-dict.txt`）。清单地址不可达时，RapidAI 发布在 PyPI 的 `rapidocr` 3.9.2 包内有哈希相同的两份模型。
2. 运行库取自清单同一个 NuGet 包（Microsoft.ML.OnnxRuntime 1.30.0）里的 `runtimes/linux-x64/native/libonnxruntime.so`。
3. 依次运行：

```bash
export WORK=<仓库外的目录> VISION_TEST_MODEL_DIR=<模型目录> VISION_TEST_ORT_LIB=<libonnxruntime.so>
for t in calibrate phase timing detect; do ./run.sh $t; done
./run.sh name_check 4; ./run.sh exhaustive 2; ./run.sh pages 2; ./run.sh degraded 2; ./run.sh export_crops
python3 analyze.py $WORK/out results
python3 restricted_decode.py $WORK/out/crops $VISION_TEST_MODEL_DIR results   # 需要 numpy、pillow、onnxruntime
```

随机数种子固定。4 核机器上全部跑完约 45 分钟，`degraded` 占一半以上。

## 两套画面

- **拼图**：内置图片按标注区域居中贴在纯色底上，与 `reader.rs` 现有用例相同。多数图片裁掉了字的边缘，字间有接缝，对 OCR 偏难；对模板则是拿图片匹配它自己。
- **重绘**：从内置图片的像素网格还原出完整字形和阴影，按 6.5 倍放大重画。落点由 `phase` 扫描确定，正确模板的得分见 `calibrate`。`/` 与小写 `u` 不在图库里，按同字体自绘。

两套都没有真实的页面底纹、相邻文字和采集卡特性。
