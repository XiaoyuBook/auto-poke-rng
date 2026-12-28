# BDSP 运行账本

`RunLedger` 由工作流启动一次轮次，随后按 `RoundKey` 提交阶段、进度、观测、时间轴、反查结果及不可变表。`finish_round` 归档中间轮，`finish_run` 原子归档最终轮和报告并发布 `LedgerTerminalEvent`。结束后的写入被拒绝。调用方可先 `subscribe_terminal()`，再读取 `snapshot()` 补齐状态，并按 `seq` 去重。通知桥接可以调用 `frame.png()` 共享现场 PNG 字节。

`record_round` 一次写入一条已结束的轮次，供不登记活跃轮的火红叶绿流程使用。它不占活跃轮，不发布 `LedgerTerminalEvent`，不改变最近启动的运行编号，轮号规则与 `start_round` 相同。失败时返回错误且账本不变，写锁中毒时也不会 panic。

`snapshot()` 原子获取同一 `epoch` 的活跃状态和历史。`arc-swap` 发布版本，[im 15.1](https://docs.rs/im/15.1.0/im/struct.OrdMap.html) 的持久化树及向量共享未修改的历史和时间轴，读取和处理旧快照无需持有运行写锁。账本及轮次信息保存在当前进程内。大型候选索引和 TID 表应在提交前构建；搜索建列可通过 `CandidateColumns::push_search_row` 与 `SearchCandidateRow` 按数值写入紧凑列，仅在分页、查询或导出时物化 `Candidate` 文本字段；反查合表可通过 `CandidateColumns::append_rows` 复用已有静态列与搜索视图状态，仅增量追加尾部行。

`clear_round` 按精确运行轮删除历史。`clear_history` 支持某次运行或整个会话。`clear_history_keys` 原子提交并返回此次实际删除的轮次键，网关从这些键计算事件水位。查询、复制和导出准备在轮次已删除时给出空页或 `Ok(None)`。历史删除先于导出进入 `Saving` 时取消该导出。已进入 `Saving` 时，临时文件持有完整结果，可以在删除后提交。活跃轮和手动表有各自的生命周期。

表格复制使用 TSV。TID 导出的 `ElapsedMs` 和 `ArrivalAt` 列为原始毫秒值，后者以 Unix epoch 为基准。桌面 UI 的本地时间展示由宿主负责。

从工作区根目录验证。

```powershell
cargo test --manifest-path crates/Cargo.toml -p bdsp_ledger --all-features
cargo clippy --manifest-path crates/Cargo.toml -p bdsp_ledger --all-features -- -D warnings
```
