//! 火叶设置与存档：按已知字段校验，保留扩展字段。

use super::*;

/// 设置文件大小上限。
const MAX_SETTINGS_BYTES: usize = 64 * 1024;

/// 设置文件中由本应用解释的字段。旧版脚本字段与其他扩展字段在磁盘原件中保留（CFG.4）。
const SETTINGS_FIELDS: [&str; 3] = ["request", "options", "saves"];

/// 火红叶绿存档数量上限，与珍钻复刻存档相同。
pub(super) const SAVE_LIMIT: usize = 20;
/// 存档名称最多字数（按字符计，去除首尾空白后）。
pub(super) const SAVE_NAME_MAX: usize = 20;
/// 存档编号最多字数。
const SAVE_ID_MAX: usize = 40;
/// 存档条目的已知字段；界面提交其他字段时拒绝，磁盘原件中的其他字段忽略。
const SAVE_FIELDS: [&str; 5] = ["id", "name", "game", "tid", "sid"];

/// 火红叶绿玩家存档。`game` 为 `SUPPORTED_GAMES` 中的游戏键（版本、语言与机型），
/// `tid` / `sid` 为 16 位游戏 ID。搜索与运行时由前端按当前存档填入请求。
#[derive(serde::Serialize, Deserialize)]
struct FrlgSave {
    id: String,
    name: String,
    game: String,
    tid: u16,
    sid: u16,
}

/// 设置中的 `saves`：整份存档列表与当前存档编号。保存时整体替换，不按字段合并。
///
/// 校验：1–20 项；编号与名称去除首尾空白后不为空、不超长，编号不重复；游戏键受支持；
/// `active` 必须指向列表中的存档。条目必须按字段名写成对象（CFG.3）。
fn parse_saves(value: &Value, origin: Origin) -> Result<Value, String> {
    let Some(object) = value.as_object() else {
        return Err("应为对象".into());
    };
    if origin == Origin::Client
        && let Some(key) = object
            .keys()
            .find(|key| !matches!(key.as_str(), "active" | "saves"))
    {
        return Err(format!("未知字段 {key}"));
    }
    let active = object
        .get("active")
        .and_then(Value::as_str)
        .ok_or("active 应为文字")?
        .trim()
        .to_owned();
    let entries = object
        .get("saves")
        .and_then(Value::as_array)
        .ok_or("saves 应为数组")?;
    if !(1..=SAVE_LIMIT).contains(&entries.len()) {
        return Err(format!("存档须为 1–{SAVE_LIMIT} 个"));
    }
    let mut saves = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(fields) = entry.as_object() else {
            return Err("存档条目应为对象".into());
        };
        if origin == Origin::Client
            && let Some(key) = fields
                .keys()
                .find(|key| !SAVE_FIELDS.contains(&key.as_str()))
        {
            return Err(format!("未知字段 saves.{key}"));
        }
        let known: Map<String, Value> = fields
            .iter()
            .filter(|(key, _)| SAVE_FIELDS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut save: FrlgSave =
            serde_json::from_value(Value::Object(known)).map_err(|error| error.to_string())?;
        save.id = save.id.trim().to_owned();
        save.name = save.name.trim().to_owned();
        if save.id.is_empty() || save.id.chars().count() > SAVE_ID_MAX {
            return Err("存档编号无效".into());
        }
        if save.name.is_empty() || save.name.chars().count() > SAVE_NAME_MAX {
            return Err(format!("存档名称须为 1–{SAVE_NAME_MAX} 个字"));
        }
        if !SUPPORTED_GAMES.contains(&save.game.as_str()) {
            return Err(format!("不支持的游戏 {}", save.game));
        }
        if saves.iter().any(|other: &FrlgSave| other.id == save.id) {
            return Err("存档编号重复".into());
        }
        saves.push(save);
    }
    if !saves.iter().any(|save| save.id == active) {
        return Err("当前存档不在列表里".into());
    }
    Ok(json!({"active": active, "saves": saves}))
}

/// 界面的最小帧数缺省值（原版 GUI/CLI 显式使用的 3000，见 FR-04）。设置里还没有搜索条件时，
/// 局部保存以它为底，而不是 API 缺省的 0。
const GUI_MIN_ADVANCES: i64 = 3000;

/// 设置值的来源：界面提交的补丁必须完全符合当前契约；磁盘原件可能由更新的版本写入，
/// 其中本版不认识的嵌套字段原样保留、不参与校验（CFG.4）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Client,
    Disk,
}

/// `request` / `options` 的字段模板：顶层与嵌套对象的已知键。
fn template(name: &str) -> Value {
    match name {
        "request" => serde_json::to_value(PlanRequest::default()).expect("可序列化"),
        _ => serde_json::to_value(RunOptions::default()).expect("可序列化"),
    }
}

/// 模板没有的一个键：顶层键、嵌套键（顶层时为 `None`）与原值。
type Unknown = (String, Option<String>, Value);

/// 拆出模板没有的键（含嵌套对象里的），返回去掉它们后的对象与被拆出的部分。
fn split_unknown(
    fields: &Map<String, Value>,
    template: &Value,
) -> (Map<String, Value>, Vec<Unknown>) {
    let mut known = Map::new();
    let mut unknown = Vec::new();
    for (key, value) in fields {
        let Some(slot) = template.get(key) else {
            unknown.push((key.clone(), None, value.clone()));
            continue;
        };
        if let (Some(object), Some(_)) = (value.as_object(), slot.as_object()) {
            let mut inner = Map::new();
            for (k, v) in object {
                if slot.get(k).is_some() {
                    inner.insert(k.clone(), v.clone());
                } else {
                    unknown.push((key.clone(), Some(k.clone()), v.clone()));
                }
            }
            known.insert(key.clone(), Value::Object(inner));
        } else {
            known.insert(key.clone(), value.clone());
        }
    }
    (known, unknown)
}

/// 按字段名解析一项设置；类型不符、为 `null` 或超出范围时返回原因（CFG.3）。返回规范化后的值。
///
/// `request`、`options` 是对象：先把请求里出现的字段并入 `base`（已保存的同名对象），
/// 再整体校验合并结果，未提交的字段保持原值（FR-21）。校验与规划、生成共用
/// （`PlanRequest::validate_basic`、`RunOptions::validate`）；嵌套对象只按字段名读取，枚举只收文字。
/// 界面提交的未知字段（含嵌套）一律拒绝；原件里本版不认识的字段保留（FR-38、CFG.4）。
fn settings_field(
    name: &str,
    value: &Value,
    base: Option<&Value>,
    origin: Origin,
) -> Result<Value, String> {
    fn merge_objects(
        base: &Map<String, Value>,
        patch: &Map<String, Value>,
        template: &Value,
    ) -> Map<String, Value> {
        let mut merged = base.clone();
        for (key, value) in patch {
            // FR-52：已知嵌套对象按字段合并，保留原件中同一对象下的未知扩展键；显式 null 仍替换清空。
            if let (Some(slot), Some(new_obj), Some(old_obj)) = (
                template.get(key).filter(|slot| slot.is_object()),
                value.as_object(),
                merged.get(key).and_then(Value::as_object),
            ) {
                merged.insert(
                    key.clone(),
                    Value::Object(merge_objects(old_obj, new_obj, slot)),
                );
            } else {
                merged.insert(key.clone(), value.clone());
            }
        }
        merged
    }
    fn merged(
        name: &str,
        value: &Value,
        base: Option<&Value>,
    ) -> Result<Map<String, Value>, String> {
        let Some(patch) = value.as_object() else {
            return Err("应为对象".into());
        };
        let empty = Map::new();
        let base = base.and_then(Value::as_object).unwrap_or(&empty);
        Ok(merge_objects(base, patch, &template(name)))
    }
    fn strict<T: serde::de::DeserializeOwned + serde::Serialize>(
        name: &str,
        value: &Value,
        fields: &Map<String, Value>,
        origin: Origin,
    ) -> Result<(T, Value), String> {
        let template = template(name);
        // serde 允许按位置用数组表示结构体，这里要求嵌套结构按字段名写。
        for (key, slot) in template.as_object().expect("模板是对象") {
            if slot.is_object()
                && let Some(nested) = fields.get(key)
                && !(nested.is_null() || nested.is_object())
            {
                return Err(format!("{key} 应为对象或 null"));
            }
        }
        if origin == Origin::Client
            && let Some(patch) = value.as_object()
            && let Some((key, nested, _)) = split_unknown(patch, &template).1.first()
        {
            // 未知字段说明前后端契约不一致，拒绝而不是静默丢弃。
            return Err(match nested {
                Some(nested) => format!("未知字段 {key}.{nested}"),
                None => format!("未知字段 {key}"),
            });
        }
        let (known, unknown) = split_unknown(fields, &template);
        let parsed: T = serde_json::from_value(Value::Object(known)).map_err(|e| e.to_string())?;
        let mut normalized = serde_json::to_value(&parsed).expect("可序列化");
        for (key, nested, value) in unknown {
            match nested {
                None => {
                    normalized[key.as_str()] = value;
                }
                Some(nested) if normalized[key.as_str()].is_object() => {
                    normalized[key.as_str()][nested.as_str()] = value;
                }
                Some(_) => {}
            }
        }
        Ok((parsed, normalized))
    }
    let result = match name {
        "request" => {
            let gui = json!({"minAdvances": GUI_MIN_ADVANCES});
            merged(name, value, base.or(Some(&gui))).and_then(|fields| {
                let (request, normalized) = strict::<PlanRequest>(name, value, &fields, origin)?;
                request
                    .validate_basic()
                    .map_err(|error| error.to_string())?;
                Ok(normalized)
            })
        }
        // 存档列表整体替换：一次提交就是玩家确认后的完整列表，不与原件逐项合并。
        "saves" => parse_saves(value, origin),
        "options" => merged(name, value, base).and_then(|fields| {
            let (options, normalized) = strict::<RunOptions>(name, value, &fields, origin)?;
            options.validate()?;
            Ok(normalized)
        }),
        _ => unreachable!("只解析已知字段"),
    };
    result.map_err(|reason| format!("{name}：{reason}"))
}

impl CoreGateway {
    /// 读取并校验设置原件。文件不存在返回空对象；损坏、重复字段或已知字段类型不符时拒绝（CFG.1、CFG.3）。
    fn read_frlg_settings(&self) -> Result<Map<String, Value>, GatewayError> {
        let invalid = |reason: String| {
            GatewayError::coded(
                "CONFIG_INVALID",
                format!(
                    "火红叶绿设置文件无效（{reason}）。请先备份 frlg/settings.json，再删除或修复后重新保存。"
                ),
            )
        };
        let bytes = match fs::read(self.frlg_dir().join("settings.json")) {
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
        for name in SETTINGS_FIELDS {
            if let Some(value) = settings.get(name) {
                settings_field(name, value, None, Origin::Disk).map_err(invalid)?;
            }
        }
        Ok(settings)
    }

    pub(super) fn frlg_settings(&self) -> Result<Value, GatewayError> {
        let _guard = self.frlg.settings.lock().unwrap();
        self.read_frlg_settings().map(Value::Object)
    }

    /// 合并保存：只改请求里出现的已知字段，原件中的其他字段原样保留；原件无效时拒绝且不改动。
    /// 串行执行、写独立临时文件后原子替换（CFG.1–CFG.4）。
    pub(super) fn save_frlg_settings(&self, patch: Map<String, Value>) -> Result<(), GatewayError> {
        if let Some(name) = patch
            .keys()
            .find(|name| !SETTINGS_FIELDS.contains(&name.as_str()))
        {
            return Err(GatewayError::coded(
                "INVALID_PAYLOAD",
                format!("未知的设置字段 {name}，请刷新页面后重试。"),
            ));
        }
        let _guard = self.frlg.settings.lock().unwrap();
        let mut settings = self.read_frlg_settings()?;
        // 对象字段按字段合并到原值后整体校验；任一项无效则整次不写（FR-21）。
        let mut normalized = Map::new();
        for (name, value) in &patch {
            let value = settings_field(name, value, settings.get(name), Origin::Client).map_err(
                |reason| GatewayError::coded("INVALID_PAYLOAD", format!("设置无效：{reason}")),
            )?;
            normalized.insert(name.clone(), value);
        }
        settings.extend(normalized);
        let mut text = serde_json::to_string_pretty(&Value::Object(settings))
            .map_err(GatewayError::from_error)?;
        text.push('\n');
        if text.len() > MAX_SETTINGS_BYTES {
            return Err(GatewayError::coded("INVALID_PAYLOAD", "设置内容过大。"));
        }
        let dir = self.frlg_dir();
        fs::create_dir_all(&dir).map_err(GatewayError::from_error)?;
        ecs_assets::atomic_write_bytes(dir.join("settings.json"), text.as_bytes())
            .map_err(GatewayError::from_error)
    }
}
