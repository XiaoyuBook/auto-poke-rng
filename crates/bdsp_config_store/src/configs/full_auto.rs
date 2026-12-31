//! SPEC-39：全自动页的独立设置。与定点乱数、TID 乱数两页的文件互不读写目标、delay、轮数和脚本。

use super::{
    ConfigStore, HuntConfig, HuntDelay, HuntTarget, HuntTrainerProfile, LoopMode, STARTER_SPECIES,
    StartPoint, TidConfig, TrainerConfig,
    compat::{enum_name, named_object},
};
use crate::{StoreError, atomic, invalid};
use serde::{Deserialize, Serialize, de::Error as _};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// 御三家缺省 delay（帧），与托管配方的回退值一致。
const STARTER_DELAY: u32 = 66;

/// 玫瑰公园缺省的目标与 delay（帧）。delay 由反查校准，首轮只是起点。
const PARK_SPECIES: u32 = 249;
const PARK_DELAY: u32 = 100;
/// 玫瑰公园石台召唤的宝可梦，与撞帧流程支持的一致。
pub const PARK: [u32; 17] = [
    144, 145, 146, 150, 243, 244, 245, 249, 250, 377, 378, 379, 380, 381, 382, 383, 384,
];

/// 全自动的跑法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FullAutoMode {
    /// 先刷号码，命中后接着刷御三家。
    Both,
    /// 只刷号码。
    Tid,
    /// 只刷御三家，从已有的湖口存档开始。
    Starter,
    /// 只刷玫瑰公园的石台宝可梦，从石台前的存档开始。
    Park,
}

impl FullAutoMode {
    /// 是否要刷号码。
    pub fn wants_tid(self) -> bool {
        matches!(self, Self::Both | Self::Tid)
    }

    /// 是否要刷御三家。
    pub fn wants_starter(self) -> bool {
        matches!(self, Self::Both | Self::Starter)
    }
}

/// 玫瑰公园的设置。测种、过帧、撞帧和反查都由程序完成，因此没有脚本和测种配置。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParkConfig {
    /// 宝可梦与筛选条件。
    #[serde(deserialize_with = "named_object")]
    pub target: HuntTarget,
    /// 每轮搜索的上限（RNG 帧）。
    pub range: u32,
    /// 各宝可梦的 delay（帧），以全国图鉴号为键。反查得出唯一结果时更新。
    pub delays: BTreeMap<u32, u32>,
    /// 轮数。
    #[serde(rename = "loop", deserialize_with = "named_object")]
    pub loop_mode: LoopMode,
}

impl Default for ParkConfig {
    fn default() -> Self {
        Self {
            target: HuntTarget {
                species: PARK_SPECIES,
                ..HuntTarget::default()
            },
            range: HuntConfig::default().range,
            delays: BTreeMap::new(),
            loop_mode: LoopMode::Infinite,
        }
    }
}

impl ParkConfig {
    /// `species` 当前采用的 delay（帧）。
    pub fn delay(&self, species: u32) -> u32 {
        self.delays.get(&species).copied().unwrap_or(PARK_DELAY)
    }
}

/// 全自动页的持久配置，存于 `automation/full-auto.json`。
///
/// SPEC-9C：除 `park` 外各字段都没有 Serde 默认值，缺失、`null` 或位置数组一律报错，不会补成默认值后覆盖原件。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullAutoConfig {
    /// 跑法。
    #[serde(deserialize_with = "enum_name")]
    pub mode: FullAutoMode,
    /// 刷号码的起点：`script` 从桌面打开游戏，`capture` 已停在小卡比兽画面。
    #[serde(deserialize_with = "enum_name")]
    pub start: StartPoint,
    /// 六位目标号码，取值 `0..=999999`。
    #[serde(deserialize_with = "super::compat::tid_targets")]
    pub targets: Vec<u32>,
    /// 主角外观、名字与拼音。
    #[serde(deserialize_with = "whole_trainer")]
    pub trainer: TrainerConfig,
    /// 每轮搜索号码的上限（RNG 帧）。
    pub tid_range: u32,
    /// 号码 delay（帧）。
    pub tid_delay: u32,
    /// 刷号码的轮数。
    #[serde(deserialize_with = "named_object")]
    pub tid_loop: LoopMode,
    /// 御三家与筛选条件。
    #[serde(deserialize_with = "named_object")]
    pub starter: HuntTarget,
    /// 每轮搜索御三家的上限（RNG 帧）。
    pub starter_range: u32,
    /// 御三家 delay（帧），三只共用。
    pub starter_delay: u32,
    /// 刷御三家的轮数。
    #[serde(deserialize_with = "named_object")]
    pub starter_loop: LoopMode,
    /// 玫瑰公园的设置。加入这一跑法之前保存的文件没有此项，按缺省值读取。
    #[serde(default, deserialize_with = "park_object")]
    pub park: ParkConfig,
    /// SPEC-9C：保留其他版本写入的未知顶层字段。
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for FullAutoConfig {
    fn default() -> Self {
        Self {
            mode: FullAutoMode::Both,
            start: StartPoint::Script,
            targets: Vec::new(),
            trainer: TrainerConfig::default(),
            tid_range: TidConfig::default().range,
            tid_delay: TidConfig::default().delay,
            tid_loop: LoopMode::Infinite,
            starter: HuntTarget::default(),
            starter_range: HuntConfig::default().range,
            starter_delay: STARTER_DELAY,
            starter_loop: LoopMode::Infinite,
            park: ParkConfig::default(),
            extra: BTreeMap::new(),
        }
    }
}

// SPEC-9C：只接受对象。经 `Value` 解析，`delays` 的图鉴号键才能从文字还原成数字。
fn park_object<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<ParkConfig, D::Error> {
    let object = Map::<String, Value>::deserialize(deserializer)?;
    serde_json::from_value(Value::Object(object)).map_err(D::Error::custom)
}

// SPEC-9C：主角的各字段在 TID 配置里可缺省，这里要求写全，避免残缺对象被补成空名字。
fn whole_trainer<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<TrainerConfig, D::Error> {
    let object = Map::<String, Value>::deserialize(deserializer)?;
    for field in ["look", "name", "pinyin"] {
        if !object.contains_key(field) {
            return Err(D::Error::custom(format!("主角设置缺少 {field}")));
        }
    }
    serde_json::from_value(Value::Object(object)).map_err(D::Error::custom)
}

impl FullAutoConfig {
    /// 刷号码所用的自动 TID 配置。两个脚本槽恒为空，全程由内置流程执行（SPEC-33、SPEC-35）。
    pub fn tid(&self) -> TidConfig {
        TidConfig {
            targets: self.targets.clone(),
            range: self.tid_range,
            delay: self.tid_delay,
            start: self.start,
            loop_mode: self.tid_loop,
            trainer: self.trainer.clone(),
            ..TidConfig::default()
        }
    }

    /// 刷御三家所用的托管配置。`device` 只提供本机的判闪阈值、录像与唤醒画面三项，
    /// 它们随设备校准，不属于任何一页的目标。每轮都从读回湖口存档开始（SPEC-37）。
    pub fn starter(&self, device: &HuntConfig, profile: HuntTrainerProfile) -> HuntConfig {
        let delay = HuntDelay {
            base: self.starter_delay,
            next_estimate: self.starter_delay,
            ..HuntDelay::default()
        };
        HuntConfig {
            target: self.starter.clone(),
            profile,
            range: self.starter_range,
            start: StartPoint::Script,
            loop_mode: self.starter_loop,
            starter_auto: true,
            starter_delays_by_species: BTreeMap::from([(self.starter.species, delay)]),
            starter_shiny_threshold_sec: device.starter_shiny_threshold_sec,
            auto_record_on_shiny: device.auto_record_on_shiny,
            wake_before_capture: device.wake_before_capture,
            ..HuntConfig::default()
        }
    }

    /// 刷玫瑰公园所用的定点配置。脚本全部留空，由程序重开、过帧、撞帧和反查（SPEC-40 至 SPEC-43）。
    /// `device` 只提供本机的判闪阈值、录像与唤醒画面三项。
    pub fn park(&self, device: &HuntConfig, profile: HuntTrainerProfile) -> HuntConfig {
        let base = self.park.delay(self.park.target.species);
        let delay = HuntDelay {
            base,
            next_estimate: base,
            ..HuntDelay::default()
        };
        HuntConfig {
            target: self.park.target.clone(),
            profile,
            range: self.park.range,
            start: StartPoint::Script,
            loop_mode: self.park.loop_mode,
            delays_by_species: BTreeMap::from([(self.park.target.species, delay)]),
            reverse_auto: true,
            shiny_threshold_sec: device.shiny_threshold_sec,
            auto_record_on_shiny: device.auto_record_on_shiny,
            wake_before_capture: device.wake_before_capture,
            ..HuntConfig::default()
        }
    }

    /// 按自动 TID 与御三家托管各自的规则校验，并去除重复号码。
    fn normalize(mut self) -> Result<Self, StoreError> {
        self.targets = self.tid().normalize()?.targets;
        if !STARTER_SPECIES.contains(&self.starter.species) {
            return Err(invalid("请选择草苗龟、小火焰猴或波加曼。"));
        }
        if self.starter_range > 1_000_000_000 || self.starter_delay > 1_000_000_000 {
            return Err(invalid("御三家的搜索范围或 delay 无效。"));
        }
        self.starter(&HuntConfig::default(), HuntTrainerProfile::default())
            .validate()?;
        if !PARK.contains(&self.park.target.species)
            || self.park.delays.keys().any(|id| !PARK.contains(id))
        {
            return Err(invalid("请选择能在玫瑰公园石台召唤的宝可梦。"));
        }
        if self.park.range > 1_000_000_000
            || self
                .park
                .delays
                .values()
                .any(|&delay| delay > 1_000_000_000)
        {
            return Err(invalid("玫瑰公园的搜索范围或 delay 无效。"));
        }
        self.park(&HuntConfig::default(), HuntTrainerProfile::default())
            .validate()?;
        Ok(self)
    }
}

/// 校验后的全自动启动候选。丢弃时不改变磁盘。
pub struct PendingFullAuto {
    path: PathBuf,
    config: FullAutoConfig,
}

impl PendingFullAuto {
    /// 即将提交的同一份配置。
    pub fn config(&self) -> &FullAutoConfig {
        &self.config
    }

    /// 复核原件后原子写入一次，失败时保留原文件。
    pub fn commit(self) -> Result<FullAutoConfig, StoreError> {
        // SPEC-22/9C：接管期间文件可能损坏，不能用接管前的检查放行。
        saved(&self.path)?;
        atomic::write_json(&self.path, &self.config, false)?;
        Ok(self.config)
    }
}

fn saved(path: &Path) -> Result<Option<FullAutoConfig>, StoreError> {
    atomic::read_with_keys::<FullAutoConfig>(path, Some(atomic::Keys::All))
        .and_then(|config| config.map(FullAutoConfig::normalize).transpose())
        .map_err(|error| match error {
            StoreError::Io(_) => error,
            _ => invalid(format!(
                "全自动配置损坏，请先备份原文件 full-auto.json 后重新配置：{error}"
            )),
        })
}

impl ConfigStore {
    /// 读取 `full-auto.json`。文件缺失返回默认设置，坏文件返回错误。
    pub fn full_auto(&self) -> Result<FullAutoConfig, StoreError> {
        Ok(saved(&self.automation_path("full-auto.json"))?.unwrap_or_default())
    }

    /// 校验 IPC 提交的整份草稿，成功或失败均不写盘。残缺草稿一律拒绝，未知字段沿用磁盘值。
    pub fn prepare_full_auto(&self, mut raw: Value) -> Result<PendingFullAuto, StoreError> {
        let path = self.automation_path("full-auto.json");
        let previous = saved(&path)?;
        // SPEC-9C：不认识玫瑰公园的旧客户端不会提交此项，沿用已保存的设置，不能补成缺省值。
        if let (Some(previous), Some(draft)) = (&previous, raw.as_object_mut())
            && !draft.contains_key("park")
        {
            draft.insert("park".into(), serde_json::to_value(&previous.park)?);
        }
        let mut config: FullAutoConfig = serde_json::from_value(raw)?;
        for (key, value) in previous.map(|config| config.extra).unwrap_or_default() {
            config.extra.entry(key).or_insert(value);
        }
        Ok(PendingFullAuto {
            path,
            config: config.normalize()?,
        })
    }

    /// 由已保存的全自动设置、当前玩家存档和本机判闪阈值得出御三家配置。
    /// 首轮、每轮重读和命中后接续都走这里，不采用定点乱数页的目标、delay 与轮数。
    pub fn full_auto_starter(&self) -> Result<HuntConfig, StoreError> {
        self.starter_of(&self.full_auto()?)
    }

    /// 与 [`Self::full_auto_starter`] 相同，但采用尚未写盘的 `config`。
    pub fn starter_of(&self, config: &FullAutoConfig) -> Result<HuntConfig, StoreError> {
        Ok(config.starter(&self.hunt()?, self.active_profile()?))
    }

    /// 由已保存的全自动设置得出玫瑰公园的配置，来源同 [`Self::full_auto_starter`]。
    pub fn full_auto_park(&self) -> Result<HuntConfig, StoreError> {
        self.park_of(&self.full_auto()?)
    }

    /// 与 [`Self::full_auto_park`] 相同，但采用尚未写盘的 `config`。
    pub fn park_of(&self, config: &FullAutoConfig) -> Result<HuntConfig, StoreError> {
        Ok(config.park(&self.hunt()?, self.active_profile()?))
    }

    /// SPEC-39：把反查得出的 delay（帧）写回玫瑰公园的设置，其余字段保持磁盘上的最新值。
    /// 须与页面的保存串行执行，否则会互相覆盖。
    pub fn save_park_delay(&self, species: u32, delay: u32) -> Result<(), StoreError> {
        let mut config = self.full_auto()?;
        config.park.delays.insert(species, delay);
        PendingFullAuto {
            path: self.automation_path("full-auto.json"),
            config: config.normalize()?,
        }
        .commit()
        .map(drop)
    }

    /// 当前玩家存档的版本与号码。
    fn active_profile(&self) -> Result<HuntTrainerProfile, StoreError> {
        let saves = self.trainer_saves()?;
        let save = saves
            .saves
            .iter()
            .find(|save| save.id == saves.active)
            .ok_or_else(|| invalid("当前存档必须对应存档列表中的 ID。"))?;
        Ok(HuntTrainerProfile {
            version: save.version.clone(),
            tid: save.tid,
            sid: save.sid,
        })
    }
}
