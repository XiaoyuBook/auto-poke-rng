# 第三方声明

本项目以 [GPL-3.0-or-later](LICENSE.txt) 发布。下列第三方内容保留各自的版权和许可，发行包的 `licenses/` 与 `ocr/` 附有相应的许可文件。

| 内容 | 用途 | 许可与依据 |
| --- | --- | --- |
| [EasyCon／伊机控](https://github.com/EasyConNS/EasyCon) | 控制器协议、键位和脚本的兼容参考，虚拟手柄的 Joy-Con 图层 | GPL-3.0，见 [LICENSE](third_party/EasyCon/LICENSE)。图层改动见[素材说明](frontend/src/assets/vpad/README.txt) |
| [PokéFinder](https://github.com/Admiral-Fish/PokeFinder) | 珍钻复刻的遭遇、个体和文字数据，生成与 IV 反推规则 | GPL-3.0-or-later，© 2017–2024 Admiral_Fish、bumba、EzPzStreamz，见[数据说明](data/pokefinder/README.md) |
| [Project_Xs](https://github.com/Lincoln-LM/Project_Xs)、[Project_Xs_CHN](https://github.com/HaKu76/Project_Xs_CHN) | 眨眼测种规则，随包的测种预设 | MIT，见[许可全文](crates/bdsp_rng/LICENSE.Project_Xs.txt) |
| [Ten Lines](https://github.com/lincoln-lm/ten-lines) 与 [frlg-auto-rng](https://github.com/axechaso/frlg-auto-rng) | 火红叶绿的算法、数据和流程参数 | 逐项来源见 [`frlg_rng`](crates/frlg_rng/README.md#来源与许可) 与 [`frlg_automation`](crates/frlg_automation/README.md#来源与许可) |
| 火红叶绿识图图片、界面文本数据与参考音效 | 画面识别、界面名称与特性映射、声音判闪 | 识图图片取自 `frlg-auto-rng` 0.0.3 脚本包，`crates/frlg_rng/resources/data/game_text.json` 与同目录的 `ability_en_to_zh.json` 取自 `frlg-auto-rng`，参考音效取自本项目归档版。经上游作者同意，随本项目分发 |
| [owoow](https://github.com/LegoFigure11/owoow) | 剑盾旷野乱数的算法、遭遇表与个体数据，各区域天气表（改编自 pkNX），以及由它们截取的前端演示目录 `frontend/src/sample/swsh-options.json` | GPL-3.0，见[许可全文](crates/swsh_rng/resources/owoow/LICENSE.txt)与[来源说明](crates/swsh_rng/resources/owoow/SOURCE.md) |
| [PKHeX](https://github.com/kwsch/PKHeX) | 剑盾的发生器语义与中文名文本 | GPL-3.0，逐条来源见 [`swsh_rng`](crates/swsh_rng/README.md#来源与许可) |
| MiSans | 界面字体 | MiSans 字体知识产权许可协议，不受本项目的 GPL 许可约束，见[字体说明](docs/assets/fonts/README.md) |
| PP-OCRv6 small 模型（取自 [RapidOCR](https://github.com/RapidAI/RapidOCR)） | 文字识别 | Apache-2.0，见 [OCR 清单](tauri-shell/resources/ocr-manifest.json) |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) | 运行 OCR 模型 | MIT，见 [OCR 清单](tauri-shell/resources/ocr-manifest.json) |
| Microsoft Visual C++ 运行库 | ONNX Runtime 的依赖 | 取自 Visual Studio 的可再发行文件（`VC/Redist`） |
| 宝可梦图标（`docs/assets/pokemon/*.png`，共 408 张） | 随前端构建产物分发，仅作非商业界面识别展示 | 取自 `PokeAPI/sprites`。宝可梦形象与精灵图著作权归 Nintendo / Creatures Inc. / GAME FREAK inc.，**排除在本仓库 `GPL-3.0-or-later` 许可之外**。见[图标说明](docs/assets/pokemon/README.md) |

宝可梦及相关名称是任天堂的商标。
