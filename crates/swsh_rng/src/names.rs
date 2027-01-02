//! 英文原键到中文名的只读查询。
//!
//! 对照表在 `resources/names_zh.json`，编译进程序，首次使用时解析一次。界面、复制和导出都用
//! 这里查到的名字；配置和计算只用英文原键，改译名不影响它们。

use std::{collections::HashMap, sync::OnceLock};

use serde::Deserialize;

use crate::encounter::Entries;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    /// 含形态后缀，如 `Articuno-1`。
    Species,
    Area,
    Weather,
    /// 不带槽位后缀 ` (1)`、` (2)`、` (H)`。
    Ability,
    Item,
    Move,
    Nature,
    /// 证章，键是 PKHeX 的名字去掉 `Mark` 前缀，另有上游合并上报的 `Time`、`Weather`。
    Mark,
}

/// 中文名。对照表里没有这个键时返回 `None`。
pub fn zh(category: Category, key: &str) -> Option<&'static str> {
    table()[category as usize].get(key).map(String::as_str)
}

/// 显示用的名字：有中文名就用中文名，没有就原样显示英文键。
pub fn display(category: Category, key: &str) -> &str {
    zh(category, key).unwrap_or(key)
}

type Names = HashMap<String, String>;

fn table() -> &'static [Names; 8] {
    static TABLE: OnceLock<[Names; 8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        parse(include_str!("../resources/names_zh.json"))
            .unwrap_or_else(|error| panic!("内置的中文名表无效：{error}"))
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTable {
    species: Entries<RawName>,
    areas: Entries<RawName>,
    weather: Entries<RawName>,
    abilities: Entries<RawName>,
    items: Entries<RawName>,
    moves: Entries<RawName>,
    natures: Entries<RawName>,
    marks: Entries<RawName>,
}

/// 运行时只用 `name`。其余字段是译名的出处，留在文件里供人查，解析时只核对形状。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawName {
    name: String,
    source: String,
    status: Status,
    note: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status {
    /// 逐字取自 PKHeX。
    Pkhex,
    /// 由 PKHeX 的词拼合。
    Composed,
    /// 本项目起草，还没有依据。
    Uncertain,
}

/// 解析对照表，结果的顺序与 [`Category`] 相同。
fn parse(text: &str) -> Result<[Names; 8], String> {
    let raw: RawTable = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let categories = [
        raw.species,
        raw.areas,
        raw.weather,
        raw.abilities,
        raw.items,
        raw.moves,
        raw.natures,
        raw.marks,
    ];
    let mut names = [const { None }; 8];
    for (names, entries) in names.iter_mut().zip(categories) {
        let parsed: Result<Names, String> = entries
            .0
            .into_iter()
            .map(|(key, raw)| {
                check(&raw).map_err(|error| format!("{key:?}：{error}"))?;
                Ok((key, halfwidth(&raw.name)))
            })
            .collect();
        *names = Some(parsed?);
    }
    Ok(names.map(|names| names.expect("八类都已解析")))
}

fn check(raw: &RawName) -> Result<(), String> {
    let blank = |text: &str| text.is_empty() || text.trim() != text;
    if blank(&raw.name) {
        return Err(format!("译名 {:?} 为空或首尾有空白", raw.name));
    }
    if blank(&raw.source) || raw.note.as_deref().is_some_and(blank) {
        return Err("出处或备注为空，或首尾有空白".to_owned());
    }
    if raw.status == Status::Pkhex && raw.source == "none" {
        return Err("标为取自 PKHeX，却没有出处".to_owned());
    }
    Ok(())
}

/// PKHeX 原文里的数字和拉丁字母是全角的，显示时折成半角。全角括号、间隔号是中文标点，不折。
fn halfwidth(name: &str) -> String {
    name.chars()
        .map(|char| match char {
            '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => {
                char::from_u32(char as u32 - ('０' as u32 - '0' as u32)).expect("折算后是 ASCII")
            }
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests;
