//! 上游 JSON 的严格解析。

use std::{collections::HashSet, fmt, marker::PhantomData};

use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error, MapAccess, Visitor},
};

use super::{
    Area, GenderRatio, Slot, SlotTable, Species, StaticEncounter, StaticTable, Type, Weather,
    available_weather, species as find_species,
};

/// 保留原有顺序的 JSON 对象，重名键报错。`serde_json` 直接解析成映射时会悄悄只留后一个。
pub(crate) struct Entries<V>(pub(crate) Vec<(String, V)>);

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Entries<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor<V>(PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for EntriesVisitor<V> {
            type Value = Entries<V>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("JSON 对象")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let (mut entries, mut seen) = (Vec::new(), HashSet::new());
                while let Some((key, value)) = map.next_entry::<String, V>()? {
                    if !seen.insert(key.clone()) {
                        return Err(A::Error::custom(format!("重名键 {key:?}")));
                    }
                    entries.push((key, value));
                }
                Ok(Entries(entries))
            }
        }

        deserializer.deserialize_map(EntriesVisitor(PhantomData))
    }
}

fn entries<V: DeserializeOwned>(text: &str) -> Result<Vec<(String, V)>, String> {
    serde_json::from_str::<Entries<V>>(text)
        .map(|entries| entries.0)
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct RawPersonal {
    egg_move_count: usize,
    egg_moves: Vec<String>,
    abilities: [String; 3],
    gender: u8,
    dev_id: u16,
    types: Vec<Type>,
    has_items: bool,
    items: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct RawSlotTable {
    min_level: u8,
    max_level: u8,
    encounters: Entries<RawSlot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct RawSlot {
    species: String,
    slot_min: u8,
    slot_max: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct RawStaticTable {
    encounters: Entries<RawStatic>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct RawStatic {
    species: String,
    level: u8,
    is_ability_locked: bool,
    ability: u8,
    is_shiny_locked: bool,
    #[serde(rename = "GuaranteedIVs")]
    guaranteed_ivs: u8,
    /// 唯一允许缺省的字段：上游只在锁性别的条目上写它，不写就是不锁。
    #[serde(default)]
    is_gender_locked: bool,
}

/// 内嵌数据只解析一次，留存到进程结束，所以字符串直接转成静态的。
fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

pub(super) fn species(text: &str) -> Result<Vec<Species>, String> {
    let mut dev_ids = HashSet::new();
    entries::<RawPersonal>(text)?
        .into_iter()
        .map(|(key, raw)| {
            if !dev_ids.insert(raw.dev_id) {
                return Err(format!("{key}：DevId {} 重复", raw.dev_id));
            }
            one_species(key.clone(), raw).map_err(|error| format!("{key}：{error}"))
        })
        .collect()
}

fn one_species(key: String, raw: RawPersonal) -> Result<Species, String> {
    let gender_ratio = match raw.gender {
        0 => GenderRatio::MaleOnly,
        31 | 63 | 127 | 191 => GenderRatio::Mixed,
        254 => GenderRatio::FemaleOnly,
        255 => GenderRatio::Genderless,
        other => return Err(format!("性别比 {other} 不认识")),
    };
    if !(1..=2).contains(&raw.types.len()) {
        return Err(format!("有 {} 个属性", raw.types.len()));
    }
    let mut abilities = [""; 3];
    for ((ability, written), suffix) in abilities
        .iter_mut()
        .zip(raw.abilities)
        .zip([" (1)", " (2)", " (H)"])
    {
        let name = written
            .strip_suffix(suffix)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("特性 {written:?} 应以 {suffix:?} 结尾"))?;
        *ability = leak(name.to_owned());
    }
    // 第三项在上游的数据里恒为空，生成器也不看它。
    let held_items = match (raw.has_items, raw.items.as_slice()) {
        (false, []) => [None; 2],
        (true, [first, second, third]) if third == "None" => {
            [first, second].map(|item| (item != "None").then(|| leak(item.clone())))
        }
        (has_items, items) => return Err(format!("持有物 {has_items} {items:?} 的形状不认识")),
    };
    if raw.has_items && held_items == [None; 2] {
        return Err("标着有持有物，两槽却都是空的".to_owned());
    }
    if raw.egg_move_count != raw.egg_moves.len() {
        return Err(format!(
            "蛋招式有 {} 个，写的是 {}",
            raw.egg_moves.len(),
            raw.egg_move_count
        ));
    }
    Ok(Species {
        key: leak(key),
        dev_id: raw.dev_id,
        gender_ratio,
        types: raw.types,
        abilities,
        held_items,
        egg_moves: raw.egg_moves.into_iter().map(leak).collect(),
    })
}

/// 解析一份 `{区域: {天气: 表}}`。结果含游戏里不会出现的天气。
fn areas<R: DeserializeOwned, T>(
    text: &str,
    table: fn(R) -> Result<T, String>,
) -> Result<Vec<Area<T>>, String> {
    entries::<Entries<R>>(text)?
        .into_iter()
        .map(|(area, tables)| {
            if available_weather(&area).is_none() {
                return Err(format!("区域 {area:?} 没有天气资料"));
            }
            let tables = tables
                .0
                .into_iter()
                .map(|(key, raw)| {
                    let weather = Weather::from_key(&key)
                        .ok_or_else(|| format!("{area}：天气 {key:?} 不认识"))?;
                    let parsed = table(raw).map_err(|error| format!("{area}／{key}：{error}"))?;
                    Ok((weather, parsed))
                })
                .collect::<Result<_, String>>()?;
            Ok(Area {
                key: leak(area),
                tables,
            })
        })
        .collect()
}

fn known_species(key: &str) -> Result<&'static Species, String> {
    find_species(key).ok_or_else(|| format!("物种 {key:?} 没有个体数据"))
}

pub(super) fn wild_areas(text: &str) -> Result<Vec<Area<SlotTable>>, String> {
    areas(text, |raw: RawSlotTable| {
        if raw.min_level == 0 || raw.min_level > raw.max_level {
            return Err(format!("等级 {} 到 {} 无效", raw.min_level, raw.max_level));
        }
        let mut next = 0;
        let mut slots = Vec::new();
        for (_, slot) in raw.encounters.0 {
            if slot.slot_min != next || slot.slot_max < slot.slot_min || slot.slot_max > 99 {
                return Err(format!(
                    "槽位 {} 到 {} 没有接上 {next}",
                    slot.slot_min, slot.slot_max
                ));
            }
            next = slot.slot_max + 1;
            slots.push(Slot {
                species: known_species(&slot.species)?,
                last: slot.slot_max,
            });
        }
        if next != 100 {
            return Err(format!("槽位只到 {next}"));
        }
        Ok(SlotTable {
            min_level: raw.min_level,
            max_level: raw.max_level,
            slots,
        })
    })
}

pub(super) fn static_areas(text: &str) -> Result<Vec<Area<StaticTable>>, String> {
    areas(text, |raw: RawStaticTable| {
        let mut table = StaticTable::new();
        for (_, entry) in raw.encounters.0 {
            let species = known_species(&entry.species)?;
            // 定点条目按物种键定位，重复就有歧义。
            if table.iter().any(|other| other.species.key == species.key) {
                return Err(format!("{} 出现了两次", species.key));
            }
            if entry.level == 0 || entry.level > 100 {
                return Err(format!("{}：等级 {} 无效", species.key, entry.level));
            }
            let locked_ability = match (entry.is_ability_locked, entry.ability) {
                (false, 0) => None,
                (true, index @ 0..=2) => Some(index),
                (locked, index) => {
                    return Err(format!("{}：特性 {locked} {index} 无效", species.key));
                }
            };
            if entry.guaranteed_ivs > 6 {
                return Err(format!(
                    "{}：保底 {} 项无效",
                    species.key, entry.guaranteed_ivs
                ));
            }
            table.push(StaticEncounter {
                species,
                level: entry.level,
                locked_ability,
                shiny_locked: entry.is_shiny_locked,
                guaranteed_ivs: entry.guaranteed_ivs,
                gender_locked: entry.is_gender_locked,
            });
        }
        if table.is_empty() {
            return Err("没有条目".to_owned());
        }
        Ok(table)
    })
}
