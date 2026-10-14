# BDSP 对白计时与流程服务迁移

完整 BDSP 自动状态机仍在迁移。本阶段固定对白计时、关键词归一化、缩放恢复和正式 `calibrate` 命令；不能以此代表 TID/定点/御三家自动流程已完成。

## 复用方案

| 旧实现/职责 | 采用的实现与来源 | 兼容、分发与项目适配 |
| --- | --- | --- |
| `dialog_timing.py` 关键词归一化 | 已冻结的 ECS Unicode/CPython 3.12 字符表；[CPython re 文档](https://docs.python.org/3.12/library/re.html) | 沿用已校验 `word` 字符规则，不以 locale 或 ASCII 替代 Unicode；项目仅保留两处标点/繁体转换 |
| `measure_keyword_interval`、`zoom_recovery.py` | 固定应用 `3f2916c806a031de94b1380cac6dbbd9747fb6c1` 的状态/事件规则，C++20 标准回调、时钟及取消 | 属于项目协议与流程规则；没有可直接复用的通用库。保持 OCR 完成时刻、超时先于命中、二阶段源切换及每个停止检查点 |
| `Session.frame/ocr/request` | 现有 PKFRAME1 `SharedFrameReader`、[OpenCV 4.12](https://docs.opencv.org/4.12.0/)、[Windows CryptBinaryToString](https://learn.microsoft.com/windows/win32/api/wincrypt/nf-wincrypt-cryptbinarytostringa)、现有 JSONL v1 | 图像复制/PNG 采用 OpenCV，Base64 采用官方 Win32 API；沿用 Electron 独立 OCR 服务及已迁移的官方 ONNX Runtime，不新建推理引擎。沿用既有 Apache/BSD/微软系统 API 分发要求，无新增 DLL |

## 事前行为契约与矩阵

冻结工具只从上述 Git 提交读取旧实现。期望不由 C++ 产生。虚拟时间以 double 执行与旧实现相同的加减顺序；所有事件时间、sleep、结果、建议阈值、错误类别/消息/超时元数据及调用顺序逐字段精确比较，**无容差**。生产真实时钟测试只断言有限、非负及建议阈值的独立计算关系，不用它替代固定时钟差分。

| 标识 | 输入/比较 | 命令 | 初始状态 |
| --- | --- | --- | --- |
| C11/D07 dialog | 固定文字序列、随机731、Unicode、同帧双关键词、OCR延迟、两源切换、deadline恰好相等、取消、capture/OCR异常、script完成与hard timeout；完整轨迹精确 | `npm run test:bdsp:services:cpp` | 433冻结服务/时钟项精确通过，含下行zoom；旧测试39/39 |
| D08 zoom | 4次固定观测/双HOME原脚本、假阳性、恢复后仍存在、逐检查点取消与异常；请求/时序精确 | 同上 | 核心回放通过；生产完整状态机接入仍在后续阶段 |
| E12/G11 calibrate | 正式 `automation-worker`、真实共享帧、两阶段OCR请求、失败/取消/进程退出/重启；中文独立目录、System32 PATH、Python不可用及模块审计 | 同上；`npm run test:bdsp:calibrate:electron` | 合计457/457；4次真实React校准/8次旧模型输出精确；实机未验证 |

图像/OCR本身的数值契约继续使用已有 `OCR_CPP_PARITY.md` 与共享帧测试。本阶段模拟识别文本不代表实机准确率、采集卡或长时序验证。

## 验证结果与边界

- `tools/freeze-bdsp-services.py` 冻结433项：322流程/文本/舍入与111时钟转换；后者直接调用固定CPython 3.12.10 DLL的 `_PyTime_AsSecondsDouble`，覆盖随机731与纳秒整数精度边界。另冻结11个真实共享帧/异常OCR响应会话，包含完整PNG请求。ZIP 71,425 bytes；重采逐项不变。
- 生产自动流程时钟按 [CPython v3.12.10 pytime.c](https://github.com/python/cpython/blob/v3.12.10/Python/pytime.c) 使用 `GetTickCount64`，先整型毫秒转纳秒再转double秒；QPC仍用于视频时间戳。不是凭“更高精度”切换时钟。接入前曾观察到两者差异，现有时钟冻结验证防止复发。
- `bdsp_dialog.cpp` 共用校准与未来判闪需要的双阶段计时核心。生产 `calibrate` 固定进入 C++，无失败回退。请求管道仅适配已有标准库线程/条件变量和既有宿主结构，支持多个请求ID、取消唤醒、EOF、非法JSON及迟到回复清理；不拥有硬件/模型。
- 新测试先确认Python不可用时旧入口ENOENT；扩展异常回放再发现JSON类型诊断与原异常发生层级不符，均修原生代码，未改旧期望。已销毁的共享映射保留本机旧 `[WinError 2]` 诊断；在公共读取异常中附加原始Win32错误码，其他已有消费者的code/message不变。WinError黄金文本采自本机中文Windows环境。
- `npm run test:bdsp:services:cpp` **457/457**、0跳过；Windows x64 Release及**9/9 CTest**通过。相邻工具/脚本视频/帧/眨眼**546/546**，最终公共类型函数调整后工具又**543/543**通过；adapters **67 Node+24 Python**通过。日志位于`node_modules/.tmp/cpp-migration/bdsp-services-*`。
- `tools/freeze-bdsp-calibration-images.py` 用冻结旧RapidOcrReader/同模型推理三张Pillow合成图片，冻结实际文字及置信度。真实React按钮→preload→生产IPC→原生automation→PKFRAME1→独立原生OCR/ORT→采用建议阈值，Turtwig/Chimchar/Piplup/Giratina四条通过。图像、请求、8次OCR结果精确；真实时钟只校验合法性，固定时钟轨迹承担精确数值契约。
- 两个正式客户端测试均使用中文空格独立EXE目录、System32-only PATH、无效Python/空Python环境。校准进程只加载EXE/OpenCV，OCR进程从同目录加载ORT/模型；spawn/DLL审计无Python或开发目录。报告为`bdsp-calibrate-isolation.json`及`bdsp-calibrate-electron/report.json`。测试发布器仅为相机输入，未分发。

## 实测

`npm run benchmark:bdsp:calibrate:cpp`：同机同固定帧/输入，每个species旧/新交替3次，均新建生产JSONL进程；时间从启动到解析结果，含PNG编码、IPC和原100ms轮询，清理/比较不计时。OCR答复为固定文字，完整请求及PNG字节精确；不是ORT推理耗时、游戏判闪准确率或完整应用性能。OS文件缓存未控制，无常驻热进程指标。

| 输入 | Python 总ms（三轮） | C++ 总ms（三轮） | Python ready ms | C++ ready ms |
| --- | --- | --- | --- | --- |
| species150 普通定点校准 | 818.905 / 652.903 / 589.345 | 277.498 / 187.468 / 157.835 | 696.121 / 525.492 / 451.661 | 151.543 / 68.495 / 52.655 |
| species387 御三家校准 | 545.004 / 555.186 / 525.411 | 140.320 / 154.949 / 153.489 | 411.264 / 416.172 / 383.405 | 43.344 / 49.093 / 42.447 |

总耗时中位数分别减少约71.3%/71.8%，主要来自启动开销。EXE **4,285,440 bytes**，OpenCV **64,217,088 bytes**，校准worker子集 **68,502,528 bytes**；不包含独立OCR角色模型/ORT或Electron，不是最终应用体积。原始数据与机器信息见`bdsp-calibrate-performance.json`。

仍待：完整TID/定点/御三家状态机、捕获/判闪并发及反查、最终生产Python路径清理与分发验收。Switch/采集卡/串口、真实画面准确率及长时序均未验证。
