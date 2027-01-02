//! 读取 owoow 实跑导出的对拍数据（`tests/fixtures/owoow-*.json`，格式见提取器的 README），
//! 并与本项目算出的结果比对。

use std::{collections::BTreeSet, path::PathBuf};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use swsh_rng::prng::State;

/// 逐帧结果只入库前 32 行，其余靠摘要。
pub const SHOWN_ROWS: usize = 32;

/// 一组结果。每行一条记录，各列用竖线隔开。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub name: String,
    pub columns: String,
    /// 总行数，不是 `rows` 的长度。
    pub count: usize,
    /// 全部 `count` 行的摘要。
    pub sha256: String,
    pub rows: Vec<String>,
}

pub fn test_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(relative)
}

pub fn read_json<T: for<'de> Deserialize<'de>>(relative: &str) -> T {
    let text = std::fs::read_to_string(test_path(relative)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// `name` 是不带前后缀的短名，如 `prng` 对应 `owoow-prng.json`。
pub fn load(name: &str) -> Vec<Table> {
    read_json(&format!("fixtures/owoow-{name}.json"))
}

pub fn scenarios() -> Value {
    read_json("extractor/scenarios.json")
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 提取器的摘要规则：每行之后接一个换行符。
pub fn digest<T: AsRef<str>>(rows: &[T]) -> String {
    let text: String = rows.iter().flat_map(|row| [row.as_ref(), "\n"]).collect();
    sha256(text.as_bytes())
}

/// 场景清单与对拍数据里的状态：两个 16 位十六进制数。
pub fn state(s0: &str, s1: &str) -> State {
    let word = |text| u64::from_str_radix(text, 16).unwrap();
    State::new(word(s0), word(s1)).unwrap()
}

pub fn state_of(case: &Value) -> State {
    let word = |index: usize| case["state"][index].as_str().unwrap();
    state(word(0), word(1))
}

/// 输出里的写法，与 [`state`] 相反。
pub fn words(state: State) -> String {
    format!("{:016X}|{:016X}", state.s0(), state.s1())
}

impl Table {
    /// 先逐字段比对入库的各行，再用行数和摘要盖住其余的行。
    pub fn check<T: AsRef<str>>(&self, actual: &[T]) {
        let columns: Vec<_> = self.columns.split('|').collect();
        for (index, expected) in self.rows.iter().enumerate() {
            let actual = actual.get(index).map(AsRef::as_ref);
            let Some(actual) = actual else {
                panic!("{}：只算出 {index} 行", self.name);
            };
            let (found, wanted): (Vec<_>, Vec<_>) =
                (actual.split('|').collect(), expected.split('|').collect());
            assert_eq!(
                found.len(),
                columns.len(),
                "{} 第 {index} 行的列数",
                self.name
            );
            let different: Vec<_> = columns
                .iter()
                .zip(found.iter().zip(&wanted))
                .filter(|(_, (found, wanted))| found != wanted)
                .map(|(column, (found, wanted))| format!("{column}：得到 {found}，应为 {wanted}"))
                .collect();
            assert!(
                different.is_empty(),
                "{} 第 {index} 行不符：{}\n  上游整行 {expected}",
                self.name,
                different.join("；")
            );
        }
        assert_eq!(actual.len(), self.count, "{} 的行数", self.name);
        assert_eq!(digest(actual), self.sha256, "{} 的整组摘要", self.name);
    }
}

/// 逐组比对一个文件。`actual` 给出每组的结果；两边的组名必须一一对应，漏掉哪一组都算失败。
pub fn check_all(tables: &[Table], actual: impl IntoIterator<Item = (String, Vec<String>)>) {
    let mut pending: BTreeSet<_> = tables.iter().map(|table| table.name.as_str()).collect();
    for (name, rows) in actual {
        let table = tables.iter().find(|table| table.name == name);
        table
            .unwrap_or_else(|| panic!("对拍数据里没有 {name}"))
            .check(&rows);
        pending.remove(name.as_str());
    }
    assert!(pending.is_empty(), "这几组没有比对：{pending:?}");
    let rows: usize = tables.iter().map(|table| table.count).sum();
    println!("比对 {} 组、{rows} 行", tables.len());
}
