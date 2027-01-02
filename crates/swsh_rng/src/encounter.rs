//! 遭遇表、个体数据和各区域可能出现的天气。
//!
//! 数据是 owoow 的九个 JSON，原样编译进程序，首次使用时解析一次。区域和物种对外都用上游的
//! 英文原键。解析是严格的（编码规则 R.2）：形状或取值与预期不符就报错，不补默认值。
//! 入库的数据有测试保证能解析，所以运行时的查询不返回解析错误。

mod parse;
mod weather_by_area;

use std::sync::OnceLock;

use serde::Deserialize;

pub(crate) use parse::Entries;
use weather_by_area::WEATHER_BY_AREA;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Version {
    Sword,
    Shield,
}

/// 按槽位抽物种的遭遇。定点遭遇直接指定物种，用另一种表。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WildKind {
    /// 明雷：地图上看得见的宝可梦。
    Symbol,
    /// 暗雷：草丛里的感叹号。
    Hidden,
    Fishing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weather {
    Normal,
    Overcast,
    Raining,
    Thunderstorm,
    IntenseSun,
    Snowing,
    Snowstorm,
    Sandstorm,
    HeavyFog,
}

impl Weather {
    pub const ALL: [Self; 9] = [
        Self::Normal,
        Self::Overcast,
        Self::Raining,
        Self::Thunderstorm,
        Self::IntenseSun,
        Self::Snowing,
        Self::Snowstorm,
        Self::Sandstorm,
        Self::HeavyFog,
    ];

    /// 遭遇表里的天气键，也是中文名表的键。
    pub fn key(self) -> &'static str {
        match self {
            Self::Normal => "Normal Weather",
            Self::Overcast => "Overcast",
            Self::Raining => "Raining",
            Self::Thunderstorm => "Thunderstorm",
            Self::IntenseSun => "Intense Sun",
            Self::Snowing => "Snowing",
            Self::Snowstorm => "Snowstorm",
            Self::Sandstorm => "Sandstorm",
            Self::HeavyFog => "Heavy Fog",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|weather| weather.key() == key)
    }
}

/// 天气的集合，每种天气一位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WeatherSet(u16);

impl WeatherSet {
    const fn of(members: &[Weather]) -> Self {
        let (mut bits, mut index) = (0, 0);
        while index < members.len() {
            bits |= 1 << members[index] as u16;
            index += 1;
        }
        Self(bits)
    }

    const fn without(self, removed: &[Weather]) -> Self {
        Self(self.0 & !Self::of(removed).0)
    }

    fn contains(self, weather: Weather) -> bool {
        self.0 & Self::of(&[weather]).0 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
pub enum Type {
    Normal,
    Fighting,
    Flying,
    Poison,
    Ground,
    Rock,
    Bug,
    Ghost,
    Steel,
    Fire,
    Water,
    Grass,
    Electric,
    Psychic,
    Ice,
    Dragon,
    Dark,
    Fairy,
}

/// 性别比。生成器只区分这四种，两种性别都有时不看具体比例。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenderRatio {
    Genderless,
    MaleOnly,
    FemaleOnly,
    Mixed,
}

/// 一个物种（含形态）的个体数据。
#[derive(Debug, PartialEq, Eq)]
pub struct Species {
    /// 英文名加形态后缀，如 `Articuno-1`。
    pub key: &'static str,
    /// 上游的内部编号，只用来和图鉴推荐比对。形态条目从 901 起，与全国图鉴编号重叠，
    /// 不能当图鉴编号用。
    pub dev_id: u16,
    pub gender_ratio: GenderRatio,
    pub types: Vec<Type>,
    /// 特性一、特性二、隐藏特性。
    pub abilities: [&'static str; 3],
    /// 两个持有物槽，空槽为 `None`。两槽相同（包括都空）时生成器不取随机数。
    pub held_items: [Option<&'static str>; 2],
    pub egg_moves: Vec<&'static str>,
}

impl Species {
    /// 是否带 `-数字` 的形态后缀。`Ho-Oh`、`Porygon-Z` 的连字符是名字的一部分，不算。
    pub fn is_form(&self) -> bool {
        self.key.rsplit_once('-').is_some_and(|(_, suffix)| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
    }
}

/// 明雷、暗雷或钓鱼的一张表。
#[derive(Debug, PartialEq, Eq)]
pub struct SlotTable {
    pub min_level: u8,
    pub max_level: u8,
    /// 按槽位升序，合起来恰好覆盖 0 到 99。同一物种可以占多个条目。
    pub slots: Vec<Slot>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Slot {
    pub species: &'static Species,
    /// 本条目的最后一个槽位。第一个槽位紧接上一条目。
    pub last: u8,
}

impl SlotTable {
    /// 槽位 `roll`（0 到 99）上的物种。
    ///
    /// # Panics
    ///
    /// `roll` 不小于 100 时。
    pub fn species_at(&self, roll: u8) -> &'static Species {
        let index = self.slots.partition_point(|slot| slot.last < roll);
        self.slots[index].species
    }
}

/// 定点遭遇的一个条目。同一张表里物种不重复。
#[derive(Debug, PartialEq, Eq)]
pub struct StaticEncounter {
    pub species: &'static Species,
    pub level: u8,
    /// 锁定特性时是 [`Species::abilities`] 的下标，生成器不取随机数。
    pub locked_ability: Option<u8>,
    pub shiny_locked: bool,
    /// 保底几项个体值为 31。
    pub guaranteed_ivs: u8,
    pub gender_locked: bool,
}

pub type StaticTable = Vec<StaticEncounter>;

/// 一个区域的全部遭遇表，只含游戏里可能出现的天气。
#[derive(Debug, PartialEq, Eq)]
pub struct Area<T> {
    /// 上游的区域键，含细分后缀。
    pub key: &'static str,
    /// 按上游数据里的顺序。
    pub tables: Vec<(Weather, T)>,
}

impl<T> Area<T> {
    /// 这个天气下的表。这里不会出现该天气，或出现时没有这类遭遇，都返回 `None`。
    pub fn table(&self, weather: Weather) -> Option<&T> {
        self.tables
            .iter()
            .find(|(key, _)| *key == weather)
            .map(|(_, table)| table)
    }
}

/// 全部物种与形态，按上游数据里的顺序。
pub fn all_species() -> &'static [Species] {
    static SPECIES: OnceLock<Vec<Species>> = OnceLock::new();
    SPECIES.get_or_init(|| {
        embedded(parse::species(include_str!(
            "../resources/owoow/personal.json"
        )))
    })
}

pub fn species(key: &str) -> Option<&'static Species> {
    static INDEX: OnceLock<std::collections::HashMap<&str, &Species>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            all_species()
                .iter()
                .map(|species| (species.key, species))
                .collect()
        })
        .get(key)
        .copied()
}

/// 图鉴推荐的格子可以填的物种：图鉴应用不区分形态，所以去掉形态条目。
pub fn recommendable_species() -> impl Iterator<Item = &'static Species> {
    all_species().iter().filter(|species| !species.is_form())
}

/// 有定点遭遇的区域。
pub fn static_areas(version: Version) -> &'static [Area<StaticTable>] {
    static AREAS: [OnceLock<Vec<Area<StaticTable>>>; 2] = [const { OnceLock::new() }; 2];
    AREAS[version as usize].get_or_init(|| {
        let text = match version {
            Version::Sword => include_str!("../resources/owoow/sw_static.json"),
            Version::Shield => include_str!("../resources/owoow/sh_static.json"),
        };
        possible(embedded(parse::static_areas(text)))
    })
}

/// 有明雷、暗雷或钓鱼遭遇的区域。
pub fn wild_areas(version: Version, kind: WildKind) -> &'static [Area<SlotTable>] {
    static AREAS: [[OnceLock<Vec<Area<SlotTable>>>; 3]; 2] =
        [const { [const { OnceLock::new() }; 3] }; 2];
    AREAS[version as usize][kind as usize]
        .get_or_init(|| possible(embedded(parse::wild_areas(wild_text(version, kind)))))
}

fn wild_text(version: Version, kind: WildKind) -> &'static str {
    match (version, kind) {
        (Version::Sword, WildKind::Symbol) => include_str!("../resources/owoow/sw_symbol.json"),
        (Version::Sword, WildKind::Hidden) => include_str!("../resources/owoow/sw_hidden.json"),
        (Version::Sword, WildKind::Fishing) => include_str!("../resources/owoow/sw_fishing.json"),
        (Version::Shield, WildKind::Symbol) => include_str!("../resources/owoow/sh_symbol.json"),
        (Version::Shield, WildKind::Hidden) => include_str!("../resources/owoow/sh_hidden.json"),
        (Version::Shield, WildKind::Fishing) => include_str!("../resources/owoow/sh_fishing.json"),
    }
}

fn embedded<T>(parsed: Result<T, String>) -> T {
    parsed.unwrap_or_else(|error| panic!("内置的剑盾数据无效：{error}"))
}

fn available_weather(area: &str) -> Option<WeatherSet> {
    WEATHER_BY_AREA
        .iter()
        .find(|(key, _)| *key == area)
        .map(|(_, weather)| *weather)
}

/// 滤掉游戏里不会出现的天气。
fn possible<T>(mut areas: Vec<Area<T>>) -> Vec<Area<T>> {
    for area in &mut areas {
        let available = available_weather(area.key).expect("解析时核对过区域");
        area.tables
            .retain(|(weather, _)| available.contains(*weather));
    }
    areas
}

#[cfg(test)]
mod tests;
