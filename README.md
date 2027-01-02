<p align="center"><img src="docs/assets/app-icon.png" alt="" width="96"></p>

# 宝可梦自动乱数（auto-poke-rng）

面向《宝可梦 晶灿钻石／明亮珍珠》《宝可梦 火红／叶绿》和《宝可梦 剑／盾》的免费开源 Windows 工具。珍钻复刻从游戏画面识别眨眼恢复 Seed，搜索定点或训练家 ID，再通过伊机控执行脚本。火红叶绿搜索方案后由程序自动操作并校准。剑盾目前只能按填入的 Seed 搜索旷野遭遇。各游戏目前支持的目标见[使用指南](docs/USAGE.md)。

**玩家下载** · [Windows x64 版 v0.0.1](https://github.com/XiaoyuBook/auto-poke-rng/releases/tag/v0.0.1) · [使用指南](docs/USAGE.md) · [更新记录](CHANGELOG.md) · [已知问题](docs/USAGE.md#已知问题)

在 Release 页的 **Assets** 中任选一个：

- 安装包：`auto-poke-rng-v0.0.1-windows-x64-setup.exe`，运行后按提示安装。
- 免安装包：`auto-poke-rng-v0.0.1-windows-x64.zip`，完整解压后运行 **tauri-shell.exe**。

两者都没有代码签名，可用同页的 `SHA256SUMS.txt` 核对。

**旧版（PySide6）** · 只支持珍钻复刻，最后一版是 [v3.4.5](https://github.com/XiaoyuBook/auto-poke-rng/releases/tag/v3.4.5)，已停止维护。使用方法见 [v3.4.5 使用指南](https://github.com/XiaoyuBook/auto-poke-rng/blob/v3.4.5/docs/USAGE.md)，源码在 [archive/pyside6](https://github.com/XiaoyuBook/auto-poke-rng/tree/archive/pyside6)。旧版不会提示更新到新版，换用前请看[从 PySide6 版迁移](docs/USAGE.md#从-pyside6-版迁移)。

## 运行主线桌面应用

`main` 的桌面入口是 Rust + Tauri。首次构建时在仓库根目录运行：

```powershell
git submodule update --init --recursive third_party/Project_Xs_CHN
npm.cmd --prefix frontend ci
npm.cmd --prefix frontend run build
cargo run --locked --manifest-path tauri-shell/Cargo.toml
```

无外设可在最后一条命令末尾加 `-- --synthetic`，试用合成相机和虚拟串口。Windows x64 便携包与 NSIS 安装包由 `.\scripts\package-tauri-windows.ps1` 构建。本地包名使用版本号（如 `0.0.1`），发布附件使用完整标签（如 `v0.0.1`）。[构建与启动参数](tauri-shell/README.md) · [使用指南](docs/USAGE.md) · [QQ 通知设置](docs/QQ_BOT_SETUP.md)

实机行为以经验证的 [PySide6 归档](https://github.com/XiaoyuBook/auto-poke-rng/tree/archive/pyside6) 为基准。Tauri 候选版需在真实 Switch、采集卡和伊机控上独立验收。[Electron/C++ 归档](https://github.com/XiaoyuBook/auto-poke-rng/tree/archive/electron-cpp) 供查阅旧实现和回放历史用例。[实机验收安排](docs/RUST_TAURI_ARCHITECTURE.md#六分发与实机验收)

V5b 新帧唤醒、判闪环和 OCR 预热的离线回放矩阵见[验证记录](docs/records/V5B_VALIDATION.md)。HW-05、HW-08、HW-09、HW-12 仍需真实设备复测。

## 反馈与致谢

反馈问题时请注明版本号，自行构建的请注明源码提交。请附复现步骤、设备型号和对应轮次的日志，画面识别问题也请注明游戏语言和分辨率。[问题反馈](https://github.com/XiaoyuBook/auto-poke-rng/issues) · [更新记录](CHANGELOG.md) · [感谢支持](SPONSORS.md)

项目采用 [GPL-3.0-or-later](LICENSE.txt)。眨眼测种参考 [Project_Xs](https://github.com/Lincoln-LM/Project_Xs) 与 [Project_Xs_CHN](https://github.com/HaKu76/Project_Xs_CHN)，定点与个体值计算参考 [PokeFinder](https://github.com/Admiral-Fish/PokeFinder)，脚本和控制器兼容 [EasyCon／伊机控](https://github.com/EasyConNS/EasyCon)。各项来源与许可见[第三方声明](THIRD_PARTY_NOTICES.md)。
