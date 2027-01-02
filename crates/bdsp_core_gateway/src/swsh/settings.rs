//! `swsh/settings.json`：玩家存档、上次搜索的填写内容和 Seed。

use std::fs;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use swsh_rng::encounter;

use super::{
    Game, Kind, MAX_ADVANCES, Origin, invalid_payload, parse_named, parse_seed, parse_weather,
    search::{FilterSpec, parse_lead},
};
use crate::{CoreGateway, GatewayError};

const MAX_SETTINGS_BYTES: usize = 1024 * 1024;
const SAVE_LIMIT: usize = 20;
const SAVE_NAME_MAX: usize = 20;
const SAVE_ID_MAX: usize = 40;
const KEY_MAX: usize = 80;

/// 一份玩家存档。`tid`、`sid` 是判定闪光用的 16 位内部编号，由玩家填写；训练家卡上的 6 位 ID
/// 由两者换算，不保存（R.1）。SPEC-SWSH：程序不读取也不推算内部编号，所以没有缺省值。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Save {
    id: String,
    name: String,
    version: Game,
    tid: u16,
    sid: u16,
    shiny_charm: bool,
    mark_charm: bool,
}

#[derive(Serialize, Deserialize)]
struct Saves {
    active: String,
    saves: Vec<Save>,
}

/// 搜索表单。切换遭遇类型时，暂时用不到的填写内容也留着，所以这里不判断各项是否适用，
/// 也不判断区域与天气的组合；开始搜索时再查（CFG.5）。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchForm {
    kind: Kind,
    area: Option<String>,
    weather: Option<String>,
    species: Option<String>,
    lead: Option<String>,
    recommended: [Option<String>; 4],
    kos: u16,
    menu_close: bool,
    npcs: u8,
    holding: bool,
    rain: bool,
    rain_ticks: u16,
    fly: bool,
    fly_area_load: u16,
    fly_npcs: u8,
    start: u64,
    count: u64,
    filter: FilterSpec,
}

/// 搜索起点。`confirmed` 表示由本程序测得并复核过，手填的恒为假。
#[derive(Serialize, Deserialize)]
struct Anchor {
    seed0: String,
    seed1: String,
    confirmed: bool,
}

/// 校验一份存档列表。可以为空：内部 TID/SID 没有合理的缺省值，必须由玩家填写。
fn check_saves(saves: &Saves) -> Result<(), String> {
    if saves.saves.len() > SAVE_LIMIT {
        return Err(format!("存档最多 {SAVE_LIMIT} 个"));
    }
    for (index, save) in saves.saves.iter().enumerate() {
        let trimmed = |text: &str, max: usize| {
            !text.is_empty() && text.trim() == text && text.chars().count() <= max
        };
        if !trimmed(&save.id, SAVE_ID_MAX) {
            return Err("存档编号无效".into());
        }
        if !trimmed(&save.name, SAVE_NAME_MAX) {
            return Err(format!("存档名称须为 1–{SAVE_NAME_MAX} 个字，首尾不留空格"));
        }
        if saves.saves[..index].iter().any(|other| other.id == save.id) {
            return Err("存档编号重复".into());
        }
    }
    let found = saves.saves.iter().any(|save| save.id == saves.active);
    if found || saves.saves.is_empty() && saves.active.is_empty() {
        Ok(())
    } else {
        Err("当前存档不在列表里".into())
    }
}

fn check_form(form: &SearchForm) -> Result<(), String> {
    if form
        .area
        .as_ref()
        .is_some_and(|area| area.is_empty() || area.chars().count() > KEY_MAX)
    {
        return Err("区域无效".into());
    }
    form.weather.as_deref().map(parse_weather).transpose()?;
    for key in form.species.iter().chain(form.recommended.iter().flatten()) {
        encounter::species(key).ok_or_else(|| format!("没有这种宝可梦：{key}"))?;
    }
    parse_lead(form.lead.as_deref())?;
    if form.start > MAX_ADVANCES || !(1..=MAX_ADVANCES).contains(&form.count) {
        return Err(format!("搜索范围超出 {MAX_ADVANCES}"));
    }
    form.filter.parse().map(drop)
}

/// 解析一项设置，返回规范写法。磁盘原件与请求共用同一套校验（CFG.5）。
fn setting(name: &str, raw: &Value, origin: Origin) -> Result<Value, String> {
    let value = match name {
        "saves" => {
            let saves: Saves = parse_named(raw, origin)?;
            check_saves(&saves)?;
            serde_json::to_value(saves)
        }
        "search" => {
            let form: SearchForm = parse_named(raw, origin)?;
            check_form(&form)?;
            serde_json::to_value(form)
        }
        _ => {
            let mut anchor: Anchor = parse_named(raw, origin)?;
            parse_seed(&anchor.seed0, &anchor.seed1)?;
            // SPEC-SWSH：界面上填的 Seed 一律没有经过程序确认，不能由请求声明成已确认。
            if origin == Origin::Client && anchor.confirmed {
                return Err("手动填写的 Seed 不能标为已确认".into());
            }
            for seed in [&mut anchor.seed0, &mut anchor.seed1] {
                seed.make_ascii_uppercase();
            }
            serde_json::to_value(anchor)
        }
    };
    value.map_err(|error| error.to_string())
}

/// 把 `old` 里本版不认识的字段带进 `new`，各层对象都处理（CFG.4）。
fn keep_unknown(new: &mut Value, old: &Value) {
    let (Value::Object(new), Value::Object(old)) = (new, old) else {
        return;
    };
    for (key, value) in old {
        match new.get_mut(key) {
            Some(known) => keep_unknown(known, value),
            None => {
                new.insert(key.clone(), value.clone());
            }
        }
    }
}

/// 用 `new` 替换 `old`，保留不认识的字段。
fn replace(name: &str, mut new: Value, old: Option<&Value>) -> Value {
    let Some(old) = old else { return new };
    // Seed 换了，原来附在上面的测量信息就不再成立，只有同一个 Seed 才保留附加字段。
    if name == "anchor"
        && ["seed0", "seed1", "confirmed"]
            .iter()
            .any(|key| new[key] != old[key])
    {
        return new;
    }
    keep_unknown(&mut new, old);
    if name == "saves" {
        for save in new["saves"].as_array_mut().into_iter().flatten() {
            let mut originals = old["saves"].as_array().into_iter().flatten();
            if let Some(original) = originals.find(|old| old["id"] == save["id"]) {
                keep_unknown(save, original);
            }
        }
    }
    new
}

const FIELDS: [&str; 3] = ["saves", "search", "anchor"];

impl CoreGateway {
    /// 读取并校验原件。不存在时是空对象；损坏、重复字段、已知字段缺失或类型不符时拒绝（CFG.1、CFG.3）。
    fn read_swsh_settings(&self) -> Result<Map<String, Value>, GatewayError> {
        let invalid = |reason: String| {
            GatewayError::coded(
                "CONFIG_INVALID",
                format!(
                    "剑盾设置文件无效（{reason}）。请先备份 swsh/settings.json，再删除或修复后重试。"
                ),
            )
        };
        let bytes = match fs::read(self.config_dir.join("swsh").join("settings.json")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(error) => return Err(GatewayError::from_error(error)),
        };
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        frlg_automation::json::reject_duplicate_keys(bytes).map_err(invalid)?;
        let Value::Object(settings) =
            serde_json::from_slice(bytes).map_err(|error| invalid(error.to_string()))?
        else {
            return Err(invalid("不是对象".into()));
        };
        for name in FIELDS {
            if let Some(raw) = settings.get(name) {
                setting(name, raw, Origin::Disk)
                    .map_err(|reason| invalid(format!("{name}：{reason}")))?;
            }
        }
        Ok(settings)
    }

    pub(super) fn swsh_settings(&self) -> Result<Value, GatewayError> {
        let _guard = self.swsh.settings.lock().unwrap();
        self.read_swsh_settings().map(Value::Object)
    }

    /// 只替换请求里出现的几项，其余原样保留；原件无效或请求无效时都不写（CFG.1–CFG.4）。
    pub(super) fn save_swsh_settings(&self, payload: &Value) -> Result<Value, GatewayError> {
        let patch = payload["settings"]
            .as_object()
            .filter(|_| payload.as_object().is_some_and(|fields| fields.len() == 1))
            .ok_or_else(|| invalid_payload("settings 应为对象".into()))?;
        let _guard = self.swsh.settings.lock().unwrap();
        let mut settings = self.read_swsh_settings()?;
        let mut changed = Map::new();
        for (name, raw) in patch {
            if !FIELDS.contains(&name.as_str()) {
                return Err(invalid_payload(format!("未知的设置 {name}")));
            }
            let value = setting(name, raw, Origin::Client)
                .map_err(|reason| invalid_payload(format!("设置无效，{name}：{reason}")))?;
            changed.insert(name.clone(), replace(name, value, settings.get(name)));
        }
        settings.extend(changed);
        let mut text =
            serde_json::to_string_pretty(&json!(settings)).map_err(GatewayError::from_error)?;
        text.push('\n');
        if text.len() > MAX_SETTINGS_BYTES {
            return Err(invalid_payload("设置内容过大".into()));
        }
        let dir = self.config_dir.join("swsh");
        fs::create_dir_all(&dir).map_err(GatewayError::from_error)?;
        ecs_assets::atomic_write_bytes(dir.join("settings.json"), text.as_bytes())
            .map_err(GatewayError::from_error)?;
        Ok(Value::Null)
    }
}
