#!/usr/bin/env bash
# 用法：WORK=<仓库外的目录> VISION_TEST_MODEL_DIR=<模型目录> VISION_TEST_ORT_LIB=<运行库> ./run.sh <用例> [分片数]
# 在临时工作树里把 ocr_bench.rs 挂成 reader 的子模块，编译测试并分片运行。不改动当前检出。
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
tree=$WORK/wt
export CARGO_TARGET_DIR=$WORK/target BENCH_OUT=${BENCH_OUT:-$WORK/out}
mkdir -p "$BENCH_OUT"
[ -d "$tree" ] || git -C "$root" worktree add -q --detach "$tree" "${BASE:-HEAD}"
native=$tree/crates/bdsp_core_gateway/src/frlg/native
mkdir -p "$native/reader"
cmp -s "$here/ocr_bench.rs" "$native/reader/ocr_bench.rs" || cp "$here/ocr_bench.rs" "$native/reader/ocr_bench.rs"
grep -q 'mod ocr_bench' "$native/reader.rs" || printf '\n#[cfg(test)]\nmod ocr_bench;\n' >> "$native/reader.rs"
cargo test --release --locked --no-run --manifest-path "$tree/crates/Cargo.toml" -p bdsp_core_gateway --lib 2>&1 | grep -E '^(error|warning: unused)|-->|Finished|^  *\|' || true
bin=$(ls -t "$CARGO_TARGET_DIR"/release/deps/bdsp_core_gateway-* | grep -v '\.' | head -1)
shards=${2:-1}
pids=()
for ((i = 0; i < shards; i++)); do
  BENCH_SHARD=$i/$shards "$bin" --ignored --nocapture --exact "frlg::native::reader::ocr_bench::$1" > "$BENCH_OUT/$1-$i.log" 2>&1 &
  pids+=($!)
done
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
grep -hvE "^$|^running" "$BENCH_OUT/$1"-*.log
exit "${failed:-0}"
