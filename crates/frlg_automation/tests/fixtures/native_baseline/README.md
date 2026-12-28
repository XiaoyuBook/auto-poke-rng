# 搬迁前原生流程的对照数据

每行是一条记录：虚拟毫秒时刻，加上按下、归中、日志、警告、截图或每轮结果。末行是流程的结束原因。

- 由搬迁前的 `native.rs` 在虚拟时钟上录下，**不得用现有流程的输出重新生成**。需要重录时检出录制提交（`git log --diff-filter=A` 查本目录的首次提交），在该提交上设置 `FRLG_RECORD_BASELINE=1` 运行 `cargo test -p bdsp_core_gateway --lib flow_matches_the_recorded_baseline`。
- `single_l`、`late_l`、`tv_menu` 是后补的场景，做法是在同一录制提交上只往 `game.rs` 的场景表加这三行再录，其余基线重录后逐字节不变。以后补场景也照此办理。
- 场景与虚拟设备见 [`game.rs`](../../support/game.rs)。识图结论由虚拟画面直接给出，因此这里只约束流程、时刻和结果，不约束识图本身。
