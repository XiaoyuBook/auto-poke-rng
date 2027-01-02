//! 界面要用的选项目录。内容固定，首次请求时生成一次。

use std::sync::OnceLock;

use serde_json::{Value, json};
use swsh_rng::{
    encounter::{self, Type, Version, Weather},
    filter::HeightBand,
    generate::{LeadAbility, NATURES},
    mark::Mark,
    names::{Category, display},
    search::DEFAULT_LIMIT,
};

use super::{Kind, MAX_ADVANCES, MAX_NPCS, MAX_TICKS};

pub(super) fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(build)
}

fn build() -> Value {
    // SPEC-SWSH：名称都取自内置对照表，界面不另备一份。
    let named = |category, key: &str| json!({"key": key, "name": display(category, key)});
    let species: Vec<_> = encounter::all_species()
        .iter()
        .map(|species| {
            let mut entry = named(Category::Species, species.key);
            // 形态条目的编号是上游内部编号，与全国图鉴号重叠，不能拿去找图标。
            entry["dex"] = json!((!species.is_form()).then_some(species.dev_id));
            entry
        })
        .collect();
    let recommendable: Vec<_> = encounter::recommendable_species()
        .map(|species| species.key)
        .collect();
    let areas = |version| {
        Kind::ALL
            .into_iter()
            .map(|kind| (wire_name(kind), json!(areas(version, kind))))
            .collect::<serde_json::Map<_, _>>()
    };
    json!({
        "weathers": Weather::ALL.map(|weather| named(Category::Weather, weather.key())),
        "species": species,
        "recommendable": recommendable,
        "areas": {"SW": areas(Version::Sword), "SH": areas(Version::Shield)},
        "leads": LeadAbility::ABILITIES.map(|(key, effect)| {
            let (note, kinds) = lead_effect(effect);
            json!({
                "key": key,
                "name": display(Category::Ability, key),
                "note": note,
                "kinds": kinds.iter().map(|kind| wire_name(*kind)).collect::<Vec<_>>(),
            })
        }),
        "natures": NATURES.map(|key| named(Category::Nature, key)),
        "marks": Mark::all()
            .map(|mark| named(Category::Mark, mark.key()))
            .collect::<Vec<_>>(),
        "heights": HeightBand::ALL.map(|band| {
            let (min, max) = band.range().into_inner();
            json!({"key": height_key(band), "min": min, "max": max})
        }),
        "limits": {
            "npcs": MAX_NPCS,
            "ticks": MAX_TICKS,
            "advances": MAX_ADVANCES,
            "results": DEFAULT_LIMIT,
        },
    })
}

fn wire_name(kind: Kind) -> String {
    match serde_json::to_value(kind) {
        Ok(Value::String(name)) => name,
        other => unreachable!("遭遇类型写成文字：{other:?}"),
    }
}

/// 体型档位的写法，如 `XXXS`。
pub(super) fn height_key(band: HeightBand) -> String {
    format!("{band:?}").to_ascii_uppercase()
}

/// 一个版本里有这类遭遇的区域，每个区域列出会出现的天气和各天气下的宝可梦。
/// 只列真实存在的组合，界面据此限制可选项。
fn areas(version: Version, kind: Kind) -> Vec<Value> {
    let area = |key: &str, tables: Vec<Value>| json!({"key": key, "name": display(Category::Area, key), "tables": tables});
    match kind.wild() {
        None => encounter::static_areas(version)
            .iter()
            .map(|entry| {
                let tables = entry.tables.iter().map(|(weather, table)| {
                    let species: Vec<_> = table.iter().map(|entry| entry.species.key).collect();
                    let locked: Vec<_> = table
                        .iter()
                        .filter(|entry| entry.shiny_locked)
                        .map(|entry| entry.species.key)
                        .collect();
                    json!({"weather": weather.key(), "species": species, "shinyLocked": locked})
                });
                area(entry.key, tables.collect())
            })
            .collect(),
        Some(kind) => encounter::wild_areas(version, kind)
            .iter()
            .map(|entry| {
                let tables = entry.tables.iter().map(|(weather, table)| {
                    let mut species: Vec<_> =
                        table.slots.iter().map(|slot| slot.species.key).collect();
                    // 同一物种可以占几个不相邻的槽位。
                    let mut seen = std::collections::HashSet::new();
                    species.retain(|key| seen.insert(*key));
                    json!({"weather": weather.key(), "species": species, "shinyLocked": []})
                });
                area(entry.key, tables.collect())
            })
            .collect(),
    }
}

/// 队首特性的作用，以及对哪几类遭遇有作用。依据是生成器在哪几类里用到它。
fn lead_effect(effect: LeadAbility) -> (&'static str, &'static [Kind]) {
    const WILD: &[Kind] = &[Kind::Symbol, Kind::Hidden, Kind::Fishing];
    match effect {
        LeadAbility::NoEffect => ("没有影响", &[]),
        LeadAbility::IncreaseEncounterRate => ("走草丛更快遇敌", &[Kind::Hidden]),
        LeadAbility::DecreaseEncounterRate => ("走草丛更慢遇敌", &[Kind::Hidden]),
        LeadAbility::Synchronize => ("性格与队首相同", &Kind::ALL),
        LeadAbility::CuteCharm => ("容易遇到与队首异性的", &Kind::ALL),
        LeadAbility::TypePulling(pulled) => (
            match pulled {
                Type::Steel => "容易遇到钢属性",
                Type::Electric => "容易遇到电属性",
                Type::Fire => "容易遇到火属性",
                Type::Water => "容易遇到水属性",
                Type::Grass => "容易遇到草属性",
                _ => "容易遇到特定属性",
            },
            WILD,
        ),
        LeadAbility::IncreaseItemRate => ("更容易带着持有物", WILD),
    }
}
