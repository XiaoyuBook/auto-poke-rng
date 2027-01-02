//! 剑盾旷野乱数的搜索页：选项目录、设置、关菜单消耗与搜索作业。
//!
//! 只做不依赖设备的计算，不占用自动运行槽和手柄。遭遇表、算法和中文名都在 `swsh_rng`，
//! 这里负责解析请求、管理作业和给出界面要用的文字。

mod options;
mod search;
mod settings;

use std::sync::Mutex;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use swsh_rng::{
    encounter::{Version, Weather, WildKind},
    menu_close::{MenuClose, npc_candidates},
    prng::State,
};

use crate::{CoreGateway, GatewayError, decode};

pub(crate) use search::{HEADERS, TransferRequest, row_fields};

/// 各项输入的上限。选项目录把它们交给界面，界面不另写一份。
const MAX_NPCS: u8 = u8::MAX;
const MAX_TICKS: u16 = u16::MAX;
/// 起点与帧数各自的上限。两者之和仍在 32 位以内。
const MAX_ADVANCES: u64 = 1_000_000_000;
const MAX_CLOSES: u32 = 100;

#[derive(Default)]
pub(crate) struct SwshState {
    /// 串行化设置文件的读改写。
    settings: Mutex<()>,
    jobs: Mutex<search::Jobs>,
}

/// 遭遇类型，接口里的写法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Static,
    Symbol,
    Hidden,
    Fishing,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Static, Self::Symbol, Self::Hidden, Self::Fishing];

    /// 定点直接指定物种，不按槽位抽取。
    fn wild(self) -> Option<WildKind> {
        match self {
            Self::Static => None,
            Self::Symbol => Some(WildKind::Symbol),
            Self::Hidden => Some(WildKind::Hidden),
            Self::Fishing => Some(WildKind::Fishing),
        }
    }

    /// 有没有气场判定。打倒数只通过气场起作用，所以适用范围相同。
    fn has_aura(self) -> bool {
        matches!(self, Self::Symbol | Self::Fishing)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Static => "定点",
            Self::Symbol => "明雷",
            Self::Hidden => "暗雷",
            Self::Fishing => "钓鱼",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Game {
    #[serde(rename = "SW")]
    Sword,
    #[serde(rename = "SH")]
    Shield,
}

impl From<Game> for Version {
    fn from(game: Game) -> Self {
        match game {
            Game::Sword => Self::Sword,
            Game::Shield => Self::Shield,
        }
    }
}

/// 数据从哪里来。请求必须完全符合当前契约；磁盘原件可能由更新的版本写入，
/// 里面不认识的字段不算错（CFG.4）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Client,
    Disk,
}

/// 按字段名解析一个对象（CFG.3）。
///
/// serde 会把位置数组当成结构体、把 `{"变体":null}` 当成枚举、把缺少的可选字段当成空值。
/// 这里用解析结果重新写出的样子去核对原文，形状不一致就拒绝，不必逐个结构体手写。
/// 因此参与解析的结构体都要能写出全部字段，不能用 `skip_serializing_if`。
fn parse_named<T: DeserializeOwned + Serialize>(raw: &Value, origin: Origin) -> Result<T, String> {
    let parsed: T = serde_json::from_value(raw.clone()).map_err(|error| error.to_string())?;
    let expected = serde_json::to_value(&parsed).map_err(|error| error.to_string())?;
    check_shape(&expected, raw, origin, "")?;
    Ok(parsed)
}

fn check_shape(expected: &Value, raw: &Value, origin: Origin, path: &str) -> Result<(), String> {
    let at = |key: &str| {
        if path.is_empty() {
            key.to_owned()
        } else {
            format!("{path}.{key}")
        }
    };
    match (expected, raw) {
        (Value::Object(fields), Value::Object(actual)) => {
            for (key, value) in fields {
                let found = actual
                    .get(key)
                    .ok_or_else(|| format!("缺少字段 {}", at(key)))?;
                check_shape(value, found, origin, &at(key))?;
            }
            match actual.keys().find(|key| !fields.contains_key(*key)) {
                Some(key) if origin == Origin::Client => Err(format!("未知字段 {}", at(key))),
                _ => Ok(()),
            }
        }
        (Value::Array(items), Value::Array(actual)) => items
            .iter()
            .zip(actual)
            .enumerate()
            .try_for_each(|(index, (item, raw))| {
                check_shape(item, raw, origin, &at(&index.to_string()))
            }),
        (Value::Object(_) | Value::Array(_), _) | (_, Value::Object(_) | Value::Array(_)) => Err(
            format!("{} 的格式不对", if path.is_empty() { "数据" } else { path }),
        ),
        _ => Ok(()),
    }
}

/// 两段 Seed。格式不对和全零分开说明，玩家才知道改哪里。
fn parse_seed(seed0: &str, seed1: &str) -> Result<State, String> {
    let word = |text: &str, name: &str| {
        if text.len() != 16 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("{name} 须为 16 位十六进制数"));
        }
        u64::from_str_radix(text, 16).map_err(|error| format!("{name}：{error}"))
    };
    State::new(word(seed0, "Seed 0")?, word(seed1, "Seed 1")?)
        .ok_or_else(|| "两段 Seed 不能都是 0".to_owned())
}

fn parse_weather(key: &str) -> Result<Weather, String> {
    Weather::from_key(key).ok_or_else(|| format!("没有这种天气：{key}"))
}

/// 搜索前提或筛选条件不合法。开始之前就拒绝，并说明是哪一项。
fn invalid_search(reason: String) -> GatewayError {
    GatewayError::coded("INVALID_SEARCH", reason)
}

fn invalid_payload(reason: String) -> GatewayError {
    GatewayError::coded("INVALID_PAYLOAD", reason)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MenuCloseRequest {
    seed0: String,
    seed1: String,
    weather: String,
    holding: bool,
    npcs: u8,
    /// 连续开关几次菜单。
    closes: u32,
    /// 玩家实测关一次菜单推进了几次，用来反推 NPC 数。
    observed: Option<u32>,
}

impl CoreGateway {
    pub(crate) fn request_swsh(
        &self,
        command: &str,
        payload: Value,
    ) -> Result<Value, GatewayError> {
        match command {
            "swsh.options" => Ok(options::catalog().clone()),
            "swsh.settings" => self.swsh_settings(),
            "swsh.saveSettings" => self.save_swsh_settings(&payload),
            "swsh.menuClose" => menu_close(&payload),
            "swsh.search" => self.start_swsh_search(&payload),
            "swsh.cancelSearch" => self.cancel_swsh_search(decode(payload)?),
            "swsh.page" => self.swsh_page(decode(payload)?),
            "swsh.copy" | "swsh.export" => {
                self.transfer_swsh(decode(payload)?, command.ends_with(".export"))
            }
            _ => Err(Self::unknown(command)),
        }
    }
}

/// 从这个 Seed 起连续关菜单，每次消耗多少推进；给了实测值时再反推 NPC 数。
///
/// 推住方向且没有 NPC 时每次都是 0。内核的时间线这时仍给每行编号，那不是推进数，不往外传。
fn menu_close(payload: &Value) -> Result<Value, GatewayError> {
    let request: MenuCloseRequest =
        parse_named(payload, Origin::Client).map_err(invalid_payload)?;
    if !(1..=MAX_CLOSES).contains(&request.closes) {
        return Err(invalid_payload(format!("关菜单次数须为 1–{MAX_CLOSES}")));
    }
    let state = parse_seed(&request.seed0, &request.seed1).map_err(invalid_search)?;
    let weather = parse_weather(&request.weather).map_err(invalid_search)?;
    let close = MenuClose {
        npcs: request.npcs,
        holding_direction: request.holding,
    };
    let consumed: Vec<_> = close
        .timeline(weather, state, request.closes)
        .into_iter()
        .map(|step| step.consumed)
        .collect();
    let candidates = request
        .observed
        .map(|observed| npc_candidates(state, observed, weather, request.holding, MAX_NPCS));
    Ok(json!({"consumed": consumed, "candidates": candidates}))
}
