# 上游数据

九个 JSON 取自 [owoow](https://github.com/LegoFigure11/owoow) 提交 `dad88243af75c28301bea4920e789f399d23f3ce`，与该提交里的文件逐字节相同，不在本仓库里修改。owoow 以 GPL-3.0 发布，许可全文见 [LICENSE.txt](LICENSE.txt)。

| 文件 | 上游路径 | SHA-256 |
| --- | --- | --- |
| `personal.json` | `owoow.Core/Resources/Personal/personal.json` | `a5a2c033112787f5973c51244bba2b1f72569a345410d0f312c0a5b45d96b4c4` |
| `sh_fishing.json` | `owoow.Core/Resources/Shield/sh_fishing.json` | `0ddb3e8ecb1091ad9bf822af405f512a33a57e92a028490abc87ea50b5998876` |
| `sh_hidden.json` | `owoow.Core/Resources/Shield/sh_hidden.json` | `363059fadb725fc6a8feaca3bd77438956d7813f6b80e7bb4c0b697ca21aa44a` |
| `sh_static.json` | `owoow.Core/Resources/Shield/sh_static.json` | `ed30ab07579c04a12253b4f23cd10cc94549485f2b650d533795298ba4e8f0e8` |
| `sh_symbol.json` | `owoow.Core/Resources/Shield/sh_symbol.json` | `976ef9d7c1ba1d3f577c4b71cc9b926bed1b5615cb6f6a0a41481ac7c9e0d118` |
| `sw_fishing.json` | `owoow.Core/Resources/Sword/sw_fishing.json` | `f81a5765ef5e72afccd2139ad5de43e8ec26196ed2b30d0c0fffe7b9a8eae2fd` |
| `sw_hidden.json` | `owoow.Core/Resources/Sword/sw_hidden.json` | `693d38b77e016adf46e981fb2dd23d75e53b4720d81fea5771a92c92225a492a` |
| `sw_static.json` | `owoow.Core/Resources/Sword/sw_static.json` | `eb3360321291ab0f358132ca080badc2bfa8e50067c1972843e8ca3c5a14a3db` |
| `sw_symbol.json` | `owoow.Core/Resources/Sword/sw_symbol.json` | `76b7446ac96d097ba6fee0045a20c4f10187cc65c8162c633656e95ec5bc835d` |
| `LICENSE.txt` | `LICENSE.txt` | `3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986` |

换上游版本时，从新提交取出文件内容（`git cat-file blob <提交>:<路径>`，避免检出时改写换行），更新上表，再同步 [`weather_by_area.rs`](../../src/encounter/weather_by_area.rs) 和 `encounter` 测试里的规模数字。
