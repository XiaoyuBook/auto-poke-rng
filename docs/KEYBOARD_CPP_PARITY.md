# 全局键盘宿主 C++ 迁移

生产入口 `electron/controller-input.cjs` 已使用 `poke-runtime --role keyboard`，没有 Python 启动或回退。键盘钩子与 controller/video/audio 仍在独立进程；控制权租约、取消后队列丢弃、按键释放由原有输入管理器及原生 controller 保持。

## 复用与兼容

- 直接使用 Windows SDK 的 [LowLevelKeyboardProc](https://learn.microsoft.com/windows/win32/winmsg/lowlevelkeyboardproc)、[SetWindowsHookExW](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setwindowshookexw)、GetAsyncKeyState、消息循环和 UnhookWindowsHookEx，不增加第三方依赖。
- 对照 EasyCon 的 [LowLevelKeyboard.cs](https://github.com/XiaoyuBook/auto-bdsp-rng/blob/76431843eb6ba3c3a021630cfafd7f5931a4bac2/third_party/EasyCon/src/EasyCon.WinInput/LowLevelKeyboard.cs)。其实现是 C#/PInvoke；本次调用相同官方 API，项目专用代码仅负责现有捕获策略、状态和协议。
- Esc 始终捕获；映射键只在 enabled 时捕获；按下/抬起去重；Ctrl 状态按事件读取。disabled 时仍观察受关注的键；禁用清空 pressed，而修改映射不清空。重复按下、没有对应按下的抬起仍按当时捕获规则决定是否吞键。
- 保留 ready/key/error/stopped 业务事件。控制命令使用 JSONL v1 `keyboard.start/keys/enabled/stop`；父进程退出时 Windows 清除属于该进程的钩子。stop 等待钩子线程退出后应答。

## 冻结与验证（2026-10-13）

`tools/freeze-keyboard-reference.py` 直接执行冻结提交 `3f2916c806a031de94b1380cac6dbbd9747fb6c1` 的 callback，以假的 CallNextHookEx/GetAsyncKeyState 获取结果，不安装钩子。语料包含 5 组、1,047 次转换（固定随机种子 731），精确比较返回值、事件、pressed 集合。重跑导出会拒绝覆盖不同黄金值。

| ID | 输入/比较 | 命令 | 结果 |
| --- | --- | --- | --- |
| B03-K | 1,047 转换，去重/映射/禁用/系统键/Ctrl/Esc/负 code | `npm run test:keyboard:cpp` | 2 Node + 11 Vitest 通过；原生完整语料精确 |
| E04-K | 真实钩子创建、销毁、重启及独立中文空格路径 | 同上 | 通过；只带 EXE/OpenCV、System32 PATH，Python 指向不存在路径；加载模块无 Python/ORT/开发目录 |
| E05-K | controller 断连/offline 后真实钩子退出、取消、租约、队列和设备回归 | `node --test --test-concurrency=1 tests/controller-integration.cjs tests/device-regressions.cjs` | 13/13 通过；其中脚本测试仍涉及尚未迁移的 Python ECS |
| E06-K | 完整 React 工具栏、独立前台窗口 F24/F23、吞键/待机/最小化/Esc/Ctrl+Esc | `node tests/run-electron.cjs controller-keyboard-electron.cjs` | **未验证**：当前桌面前台句柄为 0，原生辅助窗口无法获得前台；冻结前的 Python/Tk 辅助程序同样报告 foreground=false，当前会话存在 LogonUI |
| G04-K | MSVC x64 Release、原生全套 | `npm run build:runtime`；`ctest --test-dir runtime/build -C Release --output-on-failure` | 构建通过，6/6 CTest 通过 |

新增测试在替换前因没有 keyboard 角色和原生测试程序而失败，替换后通过。原生测试辅助程序位于 `runtime/build/Release/windows-keyboard-probe.exe`，不分发到生产目录；仅允许 F22/F23/F24/Esc/LControl，失去前台拒绝注入，正常关闭释放自己按下的测试键并恢复原前台。E06-K 保留全部原有产品断言，未跳过或放宽；在解锁且可交互的 Windows 桌面重新运行上述命令验证。没有尝试解锁或更改用户会话设置。

## 实测

同机器 i7-11800H、同输入 `{keys:[135], enabled:false}`，交替启动旧冻结宿主与新原生宿主各三次，等待真实 hook-ready，再停止并等待退出。每次新建进程；未强行清理操作系统文件缓存，也不代表物理按键延迟。

| 实现 | hook-ready ms（三次） | 完整启动/停止 ms（三次） |
| --- | --- | --- |
| Python 3.12.10 | 149.379 / 121.783 / 132.318 | 171.854 / 158.808 / 158.796 |
| C++ Release | 56.007 / 66.431 / 59.231 | 163.825 / 176.803 / 178.259 |

原生就绪更快，完整停止耗时没有改善（共用父进程观察线程有 100ms 等待）。这不是输入时序优化任务，保留该现有机制。

`node tools/benchmark-keyboard-native.cjs` 可复现；报告 `node_modules/.tmp/cpp-migration/keyboard-performance.json`，隔离模块清单在同目录 `keyboard-isolation.json`。本阶段实际 EXE 1,160,704 bytes、OpenCV 64,217,088 bytes，独立键盘子集共 65,377,792 bytes。没有把该子集作为最终 Electron 产物体积；其他角色的 ORT、模型和资源另计。
