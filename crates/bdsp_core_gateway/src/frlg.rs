//! 火红叶绿：自动方案与纯代码原生流程。
//!
//! 运行占用自动运行槽，初始化、识图与设备保护共用同一次运行的令牌与控制器租约。

mod clock;
mod diagnostics;
mod export_script;
mod images;
mod init;
mod level;
mod native;
mod run;
#[cfg(test)]
mod sim;
mod sound;
mod startup;
mod targets;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use arbiter::CancelToken;
use ecs_runtime::AdapterError;
use frlg_automation::{
    flow::Route,
    project::{PlanSummary, RunOptions, run_support},
};
use frlg_rng::{
    data,
    planner::{
        PlanError, PlanRequest, SUPPORTED_GAMES, search_best_plan, static_categories,
        static_targets,
    },
};
use run_kit::timing::frame_image;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use table_and_logs::{LogLevel, LogMessage};
use video_hub::FrameHub;

use crate::{CoreGateway, GatewayError, decode};

/// 保留最近几次原生运行记录，便于对照日志排查。
const KEPT_RUNS: usize = 3;
/// 设置文件大小上限。
const MAX_SETTINGS_BYTES: usize = 64 * 1024;

/// 保留最近几次搜索出的方案，供运行按编号取用。
const KEPT_PLANS: usize = 16;

#[derive(Default)]
pub(crate) struct FrlgState {
    plan_cancel: Mutex<Option<Arc<AtomicBool>>>,
    plans: Mutex<PlanStore>,
    /// 串行化设置文件的读改写。
    settings: Mutex<()>,
    /// 正在记录按键的运行目录和轮次，运行收尾存完最后一轮后清空。
    recording: Mutex<Option<(PathBuf, u64)>>,
    /// 选声音来源时正在读音量的设备。
    meter: Mutex<Option<Arc<level::Meter>>>,
    /// 测试用：受理登记后预留手柄之前（`takeover_hook`）、载入内置图库之前（`read_package_hook`）、
    /// 运行目录写好而尚未交接时（`prepared_hook`）各调用一次，模拟准备期间的停止与换源。
    #[cfg(test)]
    pub(crate) read_package_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) takeover_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) prepared_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) init_match_hook: Mutex<Option<CancelHook>>,
    #[cfg(test)]
    pub(crate) init_failure_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) subscribe_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) resubscribe_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) subscription_error_hook: Mutex<Option<PreparedHook>>,
    #[cfg(test)]
    pub(crate) init_step_error_hook: Mutex<Option<PreparedHook>>,
    /// 测试用：`fresh_frame` 完成 `hub.latest` 物化之后、期限检查之前按实例触发一次（FR-86 / R.4）。
    #[cfg(test)]
    pub(crate) fresh_frame_hook: Mutex<Option<PreparedHook>>,
    /// 测试用：发布流程终态的前一刻在运行线程上触发，核对登记尚未对外交还。
    #[cfg(test)]
    pub(crate) finish_hook: Mutex<Option<PreparedHook>>,
    /// 测试用：收尾保存最后一轮按键的前一刻在运行线程上触发，核对手柄已经归中。
    #[cfg(test)]
    pub(crate) record_hook: Mutex<Option<PreparedHook>>,
    /// 测试用：代替原生校准的整轮流程，直接在运行线程上驱动发键与收尾（FR-18、FR-40）。
    #[cfg(test)]
    cycle_hook: Mutex<Option<CycleHook>>,
}

#[cfg(test)]
pub(crate) type PreparedHook = Box<dyn FnOnce(&CoreGateway) + Send>;

#[cfg(test)]
pub(crate) type CancelHook = Box<dyn FnOnce(&CancelToken) + Send>;

#[cfg(test)]
type CycleHook = Box<dyn FnOnce(&mut native::Flow<'_>) -> Result<(), String> + Send>;

/// 搜索结果按编号保存，内容不再改变。运行时按编号取出并核对请求，避免把自动结果改写成
/// 手工指定后重新规划而丢失目标个体（FR-09）。
#[derive(Default)]
struct PlanStore {
    next: u64,
    kept: std::collections::VecDeque<(u64, PlanRequest, frlg_rng::planner::PlanResult)>,
}

impl PlanStore {
    fn insert(&mut self, request: PlanRequest, plan: frlg_rng::planner::PlanResult) -> u64 {
        self.next += 1;
        self.kept.push_back((self.next, request, plan));
        while self.kept.len() > KEPT_PLANS {
            self.kept.pop_front();
        }
        self.next
    }

    fn get(
        &self,
        id: u64,
        request: &PlanRequest,
    ) -> Result<frlg_rng::planner::PlanResult, GatewayError> {
        let (_, stored, plan) = self
            .kept
            .iter()
            .find(|(kept, _, _)| *kept == id)
            .ok_or_else(|| GatewayError::coded("PLAN_EXPIRED", "方案已过期，请重新搜索。"))?;
        if stored != request {
            return Err(GatewayError::coded(
                "PLAN_STALE",
                "搜索条件已改变，与所选方案不一致，请重新搜索。",
            ));
        }
        Ok(plan.clone())
    }
}

/// 运行原生火红叶绿流程时的附加能力。
pub(crate) struct FrlgRunHooks {
    pub(crate) initialization: init::Initialization,
}

/// 火红叶绿内置识图坐标均按 1920×1080 画面编写。
pub(crate) const FRAME_WIDTH: u32 = 1920;
pub(crate) const FRAME_HEIGHT: u32 = 1080;

/// 同代内短暂变更分辨率也会让菜单坐标失效。首次异常的原始帧同时作为停机和截图依据。
#[derive(Clone, Default)]
pub(crate) struct VideoWatch(Arc<std::sync::OnceLock<InitFailure>>);

struct InitFailure {
    reason: String,
    frame: Option<Arc<video_hub::RawFrame>>,
    scores: String,
}

impl VideoWatch {
    pub(crate) fn subscribe<'a>(
        &self,
        hub: &'a dyn FrameHub,
        generation: u64,
    ) -> Result<Option<video_hub::PublishGuard<'a>>, GatewayError> {
        let fault = self.0.clone();
        hub.on_publish(
            generation,
            Box::new(move |frame| {
                if (frame.width, frame.height) != (FRAME_WIDTH, FRAME_HEIGHT) {
                    fault.get_or_init(|| InitFailure {
                        reason: format!("视频采集尺寸变化 {}×{}，火红叶绿只支持 {FRAME_WIDTH}×{FRAME_HEIGHT} 采集",frame.width, frame.height),
                        frame: Some(Arc::new(frame.clone())),
                        scores: format!("代={} 异常帧={} 采集={} ms",frame.video_generation,frame.frame_seq,frame.captured_at_ms),
                    });
                }
            }),
        )
        .map_err(|error| GatewayError::coded("VIDEO_UNAVAILABLE", format!("视频不可用：{error}")))
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if let Some(fault) = self.0.get() {
            return Err(fault.reason.clone());
        }
        Ok(())
    }
}

/// 检查视频的当前代仍有 1920×1080 的帧。运行前准入与运行中每次发键前都用它。
pub(crate) fn check_video(hub: &dyn FrameHub, generation: u64) -> Result<(), String> {
    if let Some(error) = hub.hard_fault(generation) {
        return Err(format!("视频故障：{error}"));
    }
    match hub.latest_meta(generation) {
        Ok(meta) if (meta.width, meta.height) == (FRAME_WIDTH, FRAME_HEIGHT) => Ok(()),
        Ok(meta) => Err(format!(
            "画面为 {}×{}，火红叶绿只支持 {FRAME_WIDTH}×{FRAME_HEIGHT} 采集",
            meta.width, meta.height
        )),
        Err(video_hub::VideoError::NoFrames) => Err("视频还没有画面".into()),
        Err(video_hub::VideoError::FrameExpired | video_hub::VideoError::SourceLost) => {
            Err("视频已断开或换源".into())
        }
        Err(error) => Err(format!("视频不可用：{error}")),
    }
}

/// 火红叶绿运行在每次识图前后与发键、按住期间的关卡（FR-30）：已停止时立即以错误中断流程，
/// 否则复核手柄连接代与视频（当前代、仍是 1920×1080）。
pub(crate) struct RunGate<'a> {
    cancel: &'a CancelToken,
    guard: &'a dyn Fn() -> Result<(), AdapterError>,
    host_stop: Option<&'a dyn Fn() -> bool>,
    interrupted: std::cell::Cell<bool>,
    trace: Option<diagnostics::Trace>,
    outcome: Outcome,
    /// 选定的声音来源，没有选时只用画面判闪。
    sound: Option<sound::Sound>,
}

/// 流程写下的最近一句状态，正常结束时说明停在哪里（出闪、已对齐或无需调整）。
#[derive(Default)]
struct Outcome {
    text: std::cell::RefCell<Option<String>>,
    /// 本轮结果已写盘。其后只有“结果已写入”之类的收尾说明，不能盖掉结论。
    settled: std::cell::Cell<bool>,
    /// 已经判出闪光。
    shiny: std::cell::Cell<bool>,
}

impl Outcome {
    fn note(&self, text: &str) {
        if !self.settled.get() {
            self.text.replace(Some(text.to_owned()));
        }
    }
}

impl<'a> RunGate<'a> {
    pub(crate) fn new(
        cancel: &'a CancelToken,
        guard: &'a dyn Fn() -> Result<(), AdapterError>,
    ) -> Self {
        Self {
            cancel,
            guard,
            host_stop: None,
            interrupted: std::cell::Cell::new(false),
            trace: None,
            outcome: Outcome::default(),
            sound: None,
        }
    }

    pub(crate) fn with_host_stop(mut self, host_stop: &'a dyn Fn() -> bool) -> Self {
        self.host_stop = Some(host_stop);
        self
    }

    // FR-85：归中和释放租约后再归档，导出异常只追加警告，首个设备故障仍是主错误。
    pub(crate) fn archive_failure(&self, gateway: &CoreGateway, message: &str) {
        if let Some(trace) = &self.trace
            && let Err(cause) = trace.save(&gateway.frlg_dir(), message, gateway.clock.now_ms())
        {
            gateway.publish_frlg_warning(format!("原生校准诊断保存失败，{cause}"));
        }
    }

    fn check_stop(&self) -> Result<(), AdapterError> {
        if self.host_stop.is_some_and(|f| f()) {
            let _ = self.cancel.cancel();
        }
        if self.cancel.is_cancelled() {
            self.interrupted.set(true);
            return Err(AdapterError {
                code: "SCRIPT_STOPPED".into(),
                message: "已停止".into(),
            });
        }
        Ok(())
    }

    pub(crate) fn pass(&self) -> Result<(), AdapterError> {
        self.check_stop()?;
        (self.guard)()?;
        self.check_stop()
    }

    /// 是否因停止而中断过流程。中断产生的运行错误在收尾时按停止处理。
    pub(crate) fn interrupted(&self) -> bool {
        self.interrupted.get()
    }
}

// FR-23、FR-43、FR-50：内置识图模板解码复用相同的区域、透明度和尺寸约束。
fn check_label_bytes(
    name: &str,
    label: &ecs_assets::ImageLabel,
    raw: Option<&[u8]>,
) -> Result<Option<vision_ops::pixel::RgbaImage>, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let known = u16::try_from(label.search_method)
        .ok()
        .and_then(|method| vision_ops::image_label::SearchMethod::try_from(method).ok());
    if known.is_none() {
        return Err(format!("标签 {name} 使用未知方法 {}", label.search_method));
    }
    // 与运行时同一判定（FR-23）：按伊机控 1.6.4a 编号、运行时的兼容模式和 1920×1080 画面，
    // 方法须有算子，实际读取的区域（图像方法为搜索范围，方法 107 为目标矩形）须在画面内。
    run_kit::script_bridge::check_label_executable(
        label,
        vision_ops::image_label::LabelDialect::EasyCon164a,
        vision_ops::image_label::ExtendedMode::Compatible,
        FRAME_WIDTH,
        FRAME_HEIGHT,
    )
    .map_err(|reason| format!("标签 {name} 的{reason}"))?;
    if label.search_method == 107 {
        // OCR 标签的模板字段保存的是待匹配原文。
        return Ok(None);
    }
    let range = label.range_rect();
    let decoded;
    let bytes = if let Some(bytes) = raw {
        bytes
    } else {
        let encoded: String = label
            .image_base64
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect();
        decoded = STANDARD
            .decode(encoded)
            .map_err(|_| format!("标签 {name} 的模板不是有效的 Base64"))?;
        &decoded
    };
    // 解码一次，同时得到是否带透明通道（FR-43）。
    let (template, alpha) = vision_ops::pixel::decode_image_with_alpha(bytes)
        .map_err(|error| format!("标签 {name} 的模板无法读取：{error}"))?;
    if label.search_method == 14 {
        if !alpha {
            return Err(format!("标签 {name} 使用方法 14，但模板缺少透明通道"));
        }
        // FR-50：复用匹配器的有效像素条件，全透明模板在包检、资格与启动前明确拒绝。
        if !vision_ops::image_label::has_opaque_mask_pixel(&template) {
            return Err(format!("标签 {name} 使用方法 14，但模板没有不透明像素"));
        }
    }
    if i64::from(template.width()) > i64::from(range.width)
        || i64::from(template.height()) > i64::from(range.height)
    {
        return Err(format!("标签 {name} 的模板大于搜索范围"));
    }
    Ok(Some(template))
}

/// 示例野生方案，供原生校准单测复用。
#[cfg(test)]
fn sample_summary() -> PlanSummary {
    PlanSummary {
        game: "fr_nx".into(),
        method: "All Wild Methods".into(),
        category: "Grass".into(),
        location: "Cerulean Cave 1F".into(),
        species_id: 42,
        seed: "7422".into(),
        advances: 25296,
        seed_mode: 0,
        can_start: true,
        route_summary: String::new(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanCommand {
    request: PlanRequest,
}

/// 首键前检查解析出的原生方案。
struct PreparedPlan {
    plan: frlg_rng::planner::PlanResult,
    summary: PlanSummary,
    options: RunOptions,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunCommand {
    request: PlanRequest,
    /// `frlg.plan` 返回的方案编号。缺省时按请求重新规划（仅用于直接指定模式与测试）。
    #[serde(default)]
    plan_id: Option<u64>,
    #[serde(default)]
    options: RunOptions,
    /// 原生首轮唯一普通命中且需要调整时，选择用新时序再校验一次。缺省为单轮。
    #[serde(default)]
    verify_calibration: bool,
    /// 只在显式选择时重复试捕并累计校正。缺省关闭，与复测一次互斥。
    #[serde(default)]
    continuous_calibration: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsCommand {
    settings: Map<String, Value>,
}

/// 设置文件中由本应用解释的字段。旧版脚本字段与其他扩展字段在磁盘原件中保留（CFG.4）。
const SETTINGS_FIELDS: [&str; 3] = ["request", "options", "saves"];

/// 火红叶绿存档数量上限，与珍钻复刻存档相同。
const SAVE_LIMIT: usize = 20;
/// 存档名称最多字数（按字符计，去除首尾空白后）。
const SAVE_NAME_MAX: usize = 20;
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

/// 明确指定已删除脚本入口的请求必须直接报错，不能悄悄改跑原生流程（Issue #10 P5）。
fn reject_removed_script_entry(payload: &Value) -> Result<(), GatewayError> {
    let Some(object) = payload.as_object() else {
        return Ok(());
    };
    if let Some(entry) = object.get("entry") {
        if matches!(entry.as_str(), Some("formal" | "timeline")) {
            return Err(GatewayError::coded(
                "ROUTE_UNSUPPORTED",
                "火红叶绿已移除 2.0 脚本入口（正式版／时间轴版），不再编译或执行脚本，不能自动改跑原生流程。",
            ));
        }
        return Err(GatewayError::coded(
            "INVALID_PAYLOAD",
            "entry 已随火红叶绿脚本入口移除，不再支持指定脚本入口。",
        ));
    }
    if object.get("nativeCalibration") == Some(&Value::Bool(false)) {
        return Err(GatewayError::coded(
            "ROUTE_UNSUPPORTED",
            "火红叶绿已移除 2.0 脚本入口，不再编译或执行脚本，不能自动改跑原生流程。",
        ));
    }
    if object.get("supervision") == Some(&Value::Bool(true)) {
        return Err(GatewayError::coded(
            "ROUTE_UNSUPPORTED",
            "火红叶绿已移除 2.0 脚本入口与标签故障保护，不再编译或执行脚本。",
        ));
    }
    if object
        .get("packageDir")
        .and_then(Value::as_str)
        .is_some_and(|dir| !dir.trim().is_empty())
    {
        return Err(GatewayError::coded(
            "ROUTE_UNSUPPORTED",
            "火红叶绿已移除 2.0 脚本包与脚本入口，不再读取脚本包或执行脚本。",
        ));
    }
    Ok(())
}

/// `frlg.plan` / `frlg.eligibility` / `frlg.run` 的请求形状（FR-38）：serde 会接受按位置写的结构体，
/// 这里先要求具名对象；未知键由结构体自身拒绝。
fn check_command_shape(payload: &Value) -> Result<(), GatewayError> {
    let invalid = |reason: &str| GatewayError::coded("INVALID_PAYLOAD", reason.to_owned());
    if payload.get("request").is_some_and(|v| !v.is_object()) {
        return Err(invalid("request 应为对象"));
    }
    if payload.get("options").is_some_and(|v| !v.is_object()) {
        return Err(invalid("options 应为对象"));
    }
    Ok(())
}

/// 自动搜索按启动等待最短选路线，之后才要求它能对应支持的 Seed 模式 0–9（原版共有的行为，
/// 例如叶绿英文版的 stereo / R=A / 无附加键没有对应模式）。保持原版排序，给出准确原因和改法（FR-10）。
fn check_seed_mode(plan: &frlg_rng::planner::PlanResult) -> Result<(), GatewayError> {
    if plan.seed_mode().is_some() {
        return Ok(());
    }
    let settings = &plan.initial_seed.settings;
    let mut message = format!(
        "自动搜索选中的启动设置（声音 {}、按键模式 {}、Seed 按键 {}、附加键 {}，Seed {} 帧数 {}）没有对应的 Seed 模式，流程无法执行。",
        settings.sound,
        settings.button_mode,
        settings.seed_button,
        settings.extra_button,
        plan.initial_seed.seed,
        plan.initial_seed.advances
    );
    if plan.request.seed_mode.is_none() {
        message.push_str(
            "这是原版自动搜索也有的限制。请在“Seed 模式”里手动选择 0–9 中的一个模式后重新搜索。",
        );
    }
    Err(GatewayError::coded("SEED_MODE_UNSUPPORTED", message))
}

fn plan_error(error: PlanError) -> GatewayError {
    let code = match error {
        PlanError::Cancelled => "CANCELLED",
        PlanError::WorkLimit => "WORK_LIMIT",
        PlanError::NoMatchingTarget(_) => "NO_MATCHING_TARGET",
        PlanError::NoReachablePlan(_) => "NO_REACHABLE_PLAN",
        PlanError::Value(_) => "INVALID_REQUEST",
    };
    GatewayError::coded(code, error.to_string())
}

impl CoreGateway {
    fn frlg_dir(&self) -> PathBuf {
        self.config_dir.join("frlg")
    }

    pub(crate) fn request_frlg(
        &self,
        command: &str,
        payload: Value,
    ) -> Result<Value, GatewayError> {
        match command {
            "frlg.options" => Ok(frlg_options()),
            "frlg.settings" => self.frlg_settings(),
            "frlg.saveSettings" => {
                let request: SettingsCommand = decode(payload)?;
                self.save_frlg_settings(request.settings)?;
                Ok(Value::Null)
            }
            "frlg.plan" => {
                check_command_shape(&payload)?;
                let request: PlanCommand = decode(payload)?;
                self.frlg_plan(&request.request)
            }
            "frlg.cancelPlan" => {
                if let Some(flag) = self.frlg.plan_cancel.lock().unwrap().as_ref() {
                    flag.store(true, Ordering::Release);
                }
                Ok(Value::Null)
            }
            "frlg.eligibility" => {
                check_command_shape(&payload)?;
                if let Err(error) = reject_removed_script_entry(&payload) {
                    if error.code.as_deref() == Some("ROUTE_UNSUPPORTED") {
                        return Ok(json!({
                            "canRun": false,
                            "code": "ROUTE_UNSUPPORTED",
                            "reason": error.message,
                        }));
                    }
                    return Err(error);
                }
                self.frlg_eligibility(decode(payload)?)
            }
            "frlg.exportDiagnostics" => {
                let file = diagnostics::export(&self.frlg_dir(), &self.config_dir.join("logs"))
                    .map_err(|reason| GatewayError::coded("DIAGNOSTICS_FAILED", reason))?;
                Ok(json!({"file": file}))
            }
            "frlg.soundDevices" => {
                let failed = |reason| GatewayError::coded("AUDIO_UNAVAILABLE", reason);
                // 不支持录音与一个设备也没有要分开说明，所以前者不返回空列表。
                let audio = self.audio.as_ref();
                let audio = audio.ok_or_else(|| failed(level::NO_AUDIO.into()))?;
                let devices = audio.list_devices();
                Ok(json!(devices.map_err(|e| failed(e.to_string()))?))
            }
            "frlg.soundLevel" => self.frlg_sound_level(decode(payload)?),
            "frlg.targets" => targets::list(&decode(payload)?),
            "frlg.runs" => self.frlg_history(),
            "frlg.exportScript" => self.export_frlg_script(decode(payload)?),
            "frlg.run" => {
                // FR-75：页面卸载后失败也必须能从运行日志定位。
                check_command_shape(&payload)
                    .and_then(|()| reject_removed_script_entry(&payload))
                    .and_then(|()| self.frlg_run(decode(payload)?))
                    .inspect_err(|error| {
                        self.publish_frlg_warning(format!("火叶启动失败，{error}"))
                    })
            }
            _ => Err(Self::unknown(command)),
        }
    }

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

    fn frlg_settings(&self) -> Result<Value, GatewayError> {
        let _guard = self.frlg.settings.lock().unwrap();
        self.read_frlg_settings().map(Value::Object)
    }

    /// 合并保存：只改请求里出现的已知字段，原件中的其他字段原样保留；原件无效时拒绝且不改动。
    /// 串行执行、写独立临时文件后原子替换（CFG.1–CFG.4）。
    fn save_frlg_settings(&self, patch: Map<String, Value>) -> Result<(), GatewayError> {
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

    fn frlg_plan(&self, request: &PlanRequest) -> Result<Value, GatewayError> {
        let flag = Arc::new(AtomicBool::new(false));
        {
            let mut slot = self.frlg.plan_cancel.lock().unwrap();
            if let Some(previous) = slot.replace(flag.clone()) {
                // 同时只保留一次搜索：新的搜索开始时取消旧的。
                previous.store(true, Ordering::Release);
            }
        }
        let result = search_best_plan(request, &|| flag.load(Ordering::Acquire));
        let mut slot = self.frlg.plan_cancel.lock().unwrap();
        if slot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &flag))
        {
            *slot = None;
        }
        drop(slot);
        let plan = result.map_err(plan_error)?;
        check_seed_mode(&plan)?;
        let mut value = plan.to_json().map_err(plan_error)?;
        value["seedMode"] = json!(plan.seed_mode());
        let summary = PlanSummary::from_plan(&plan)
            .map_err(|reason| GatewayError::coded("INVALID_REQUEST", reason))?;
        value["runSupport"] = json!(run_support(&summary));
        value["planId"] = json!(
            self.frlg
                .plans
                .lock()
                .unwrap()
                .insert(request.clone(), plan)
        );
        Ok(value)
    }

    fn prepare_plan(&self, command: &RunCommand) -> Result<PreparedPlan, GatewayError> {
        let plan = match command.plan_id {
            Some(id) => self.frlg.plans.lock().unwrap().get(id, &command.request)?,
            // FR-33：没有 planId 时不能跑不可取消的完整搜索，只接受直接指定 Seed 与帧数的方案。
            None if command.request.direct_mode => {
                search_best_plan(&command.request, &|| false).map_err(plan_error)?
            }
            None => {
                return Err(GatewayError::coded(
                    "INVALID_REQUEST",
                    "缺少 planId：请先用 frlg.plan 搜索方案，或使用直接指定模式。",
                ));
            }
        };
        check_seed_mode(&plan)?;
        let summary = PlanSummary::from_plan(&plan)
            .map_err(|reason| GatewayError::coded("INVALID_REQUEST", reason))?;
        let support = run_support(&summary);
        if let Some(reason) = support.reason.clone() {
            return Err(GatewayError::coded("ROUTE_UNSUPPORTED", reason));
        }
        let options = command.options.clone();
        // R.3 / CFG.5：与 `frlg.saveSettings` 复用同一选项范围校验。
        options
            .validate()
            .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
        if command.verify_calibration && command.continuous_calibration {
            return Err(GatewayError::coded(
                "ROUTE_UNSUPPORTED",
                "复测一次和连续校准只能选择一项",
            ));
        }
        Ok(PreparedPlan {
            plan,
            summary,
            options,
        })
    }

    /// AUT.1：资格检查与启动共用同一原生方案准备和内置识图库校验（R.3）。
    fn frlg_admission(&self, command: &RunCommand) -> Result<&'static Route, GatewayError> {
        let prepared = self.prepare_plan(command)?;
        native::prepare(&prepared).map(|trial| trial.route())
    }

    fn run_calibration(
        &self,
        run: run::PreparingRun<'_>,
        prepared: PreparedPlan,
        mode: native::Mode,
    ) -> Result<Value, GatewayError> {
        #[cfg(test)]
        if let Some(hook) = self.frlg.read_package_hook.lock().unwrap().take() {
            hook(self);
        }
        let run_id = run.run_number().to_string();
        run.check_alive()?;
        let trial = native::prepare(&prepared)?;
        let (in_battle, listens) = (trial.in_battle(), trial.listens());
        let route = trial.route();
        run.check()?;
        let plan = prepared.plan.to_json().map_err(plan_error)?;
        let runs = self.frlg_dir().join("native-runs");
        let out = create_run_dir(&runs).map_err(GatewayError::from_error)?;
        let started = (|| {
            let bytes = serde_json::to_vec_pretty(&plan).map_err(GatewayError::from_error)?;
            ecs_assets::atomic_write_bytes(out.join("plan.json"), &bytes)
                .map_err(GatewayError::from_error)?;
            Self::mark_recorded(&out).map_err(GatewayError::from_error)?;
            let (job, hooks) = trial.bind(&out, mode);
            // 以交给运行的任务为准，界面写的才与实际一致。
            let listening = job.listening();
            run.check()?;
            #[cfg(test)]
            if let Some(hook) = self.frlg.prepared_hook.lock().unwrap().take() {
                hook(self);
            }
            run.check()?;
            run.start(job, hooks).map(|()| listening)
        })();
        let listening = match started {
            Ok(listening) => listening,
            Err(error) => {
                let _ = fs::remove_dir_all(&out);
                return Err(error);
            }
        };
        prune_runs(&runs, KEPT_RUNS, &out);
        init::log(
            self,
            format!(
                "原生校准已启动，Seed {}，目标 {} 帧，模式 {}，{}",
                prepared.summary.seed,
                prepared.summary.advances,
                prepared.summary.seed_mode,
                mode.name()
            ),
        );
        // SPEC-FRLG：没有选声音来源时照常运行，但要让玩家知道少了一道判断。领取没有战斗，与声音无关。
        if in_battle {
            let judged = if listening {
                "同时用画面和声音判闪"
            } else if listens {
                "没有选声音来源，只用画面判闪"
            } else {
                "这个目标的战斗不听声音，只用画面判闪"
            };
            init::log(self, judged.into());
        }
        for notice in route.notices() {
            init::log(self, notice.into());
        }
        let mut reply = json!({"runId":run_id,"project":out.display().to_string(),"plan":plan,"seedMode":prepared.summary.seed_mode});
        if route.unverified {
            reply["unverified"] = true.into();
        }
        Ok(reply)
    }

    /// 方案在原生流程下能否运行。路线支持见 `frlg.plan` 的 `runSupport`。
    fn frlg_eligibility(&self, command: RunCommand) -> Result<Value, GatewayError> {
        Ok(match self.frlg_admission(&command) {
            // #104：未经实机验证的路线照常可以运行，标记只取自路线表。
            Ok(route) if route.unverified => {
                json!({"canRun": true, "reason": null, "unverified": true})
            }
            Ok(_) => json!({"canRun": true, "reason": null}),
            Err(error) => {
                let wire = serde_json::to_value(&error).unwrap_or_default();
                json!({"canRun": false, "code": wire["code"], "reason": wire["message"]})
            }
        })
    }

    fn frlg_run(&self, command: RunCommand) -> Result<Value, GatewayError> {
        // FR-46、AUT.1、AUT.2：受理即流程开始，在准备之前登记可取消请求与
        // 请求时的设备代，并预留手柄直到交接或撤销。
        let run = self.admit_frlg()?;
        let prepared = self.prepare_plan(&command)?;
        run.check_alive()?;
        let mode = if command.continuous_calibration {
            native::Mode::Continuous
        } else if command.verify_calibration {
            native::Mode::Verify
        } else {
            native::Mode::Single
        };
        self.run_calibration(run, prepared, mode)
    }

    pub(crate) fn publish_frlg_warning(&self, text: String) {
        #[cfg(test)]
        sim::note(|| format!("警告 {text}"));
        let entry = LogMessage::new(crate::wall_ms(), LogLevel::Warn, "frlg", text);
        self.logs.publish(entry);
        self.sync_logs();
    }
}

/// 独占创建本次运行的工程目录，名称为毫秒时间戳，同一毫秒再追加序号。
fn create_run_dir(runs: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(runs)?;
    let stamp = crate::wall_ms();
    for attempt in 0u32.. {
        let name = if attempt == 0 {
            stamp.to_string()
        } else {
            format!("{stamp}-{attempt}")
        };
        let dir = runs.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!("序号不会耗尽")
}

/// 运行工程目录名中的时间戳与序号。不是本模块创建的目录返回 `None`，不会被清理。
fn run_dir_order(name: &str) -> Option<(u64, u32)> {
    match name.split_once('-') {
        Some((stamp, attempt)) => Some((stamp.parse().ok()?, attempt.parse().ok()?)),
        None => Some((name.parse().ok()?, 0)),
    }
}

/// 删除较早的运行工程，连同正在运行的 `current` 在内只保留 `keep` 个。只在新运行成功启动后调用。
/// 系统时间回拨时新目录的时间戳可能比旧的小，所以按名字排序之外始终保住 `current`（FR-42）。
fn prune_runs(runs: &Path, keep: usize, current: &Path) {
    let Ok(entries) = fs::read_dir(runs) else {
        return;
    };
    let mut dirs: Vec<((u64, u32), PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let order = run_dir_order(e.file_name().to_str()?)?;
            e.file_type().ok()?.is_dir().then(|| (order, e.path()))
        })
        .filter(|(_, path)| path.as_path() != current)
        .collect();
    dirs.sort_unstable();
    let excess = dirs.len().saturating_sub(keep.saturating_sub(1));
    for (_, dir) in dirs.into_iter().take(excess) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// 界面需要的固定选项：版本、性格、定点目标、野生地点与中文名称。
fn frlg_options() -> Value {
    let text = data::game_text();
    let mut wild = Map::new();
    for game in ["fr", "lg"] {
        let rows: Vec<Value> = data::encounter_keys(game)
            .into_iter()
            .map(|(location, category)| {
                let species = data::encounter_species(&location, &category, game);
                json!({"location": location, "category": category, "species": species})
            })
            .collect();
        wild.insert(game.into(), Value::Array(rows));
    }
    let mut statics = Map::new();
    for game in ["fr", "lg"] {
        let categories: Map<String, Value> = static_categories()
            .iter()
            .map(|category| {
                (
                    (*category).to_owned(),
                    json!(static_targets(game, category)),
                )
            })
            .collect();
        statics.insert(game.into(), Value::Object(categories));
    }
    let species: Vec<&str> = data::species_names().to_vec();
    // 按图鉴编号排列，与 `species` 对齐。
    let abilities: Vec<Vec<String>> = (0..species.len())
        .map(|id| data::species_abilities(id as u16))
        .collect();
    json!({
        "games": SUPPORTED_GAMES,
        "methods": ["Static 1", "All Wild Methods", "Wild 1", "Wild 2", "Wild 4"],
        "natures": data::NATURES,
        // 闪光筛选与原版界面相同：不限、星形、方形、星形或方形。个体结果的分类另见 `shininess`（FR-12）。
        "shinyFilters": ["Any", "Star", "Square", "Star/Square"],
        "shininess": data::SHININESS,
        "abilities": abilities,
        "abilityZh": data::ability_text(),
        "genders": data::GENDERS,
        "hiddenTypes": data::TYPES,
        "statics": statics,
        "wild": wild,
        "species": species,
        "speciesZh": text["species_en_to_zh"],
        "locationZh": text["location_en_to_zh"],
    })
}

#[cfg(test)]
mod tests {
    /// FR-42：系统时间回拨后新目录的时间戳更小，清理也不能删掉正在运行的工程；性质：任意已有目录与任意新目录，
    /// 清理后新目录仍在、总数不超过上限，留下的旧目录是名字最新的那几个，非本模块的目录不动。
    #[test]
    fn fr42_pruning_keeps_the_current_run_even_after_the_clock_goes_back() {
        let root = std::env::temp_dir().join(format!("frlg-prune-{}", std::process::id()));
        let mut seed = 0x2545_f491_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for trial in 0..200 {
            let runs = root.join(trial.to_string());
            fs::create_dir_all(runs.join("用户的笔记")).unwrap();
            // 最小反例（第 0 次）：已有 3 个旧目录时时间回拨，新目录名比它们都小。
            let (mut names, current): (Vec<String>, _) = if trial == 0 {
                (
                    vec!["9001".into(), "9002".into(), "9003".into()],
                    runs.join("5"),
                )
            } else {
                let old = (next() % 6) as usize;
                let names = (0..old)
                    .map(|_| format!("{}", 9_000 + next() % 100))
                    .collect();
                (names, runs.join(format!("{}-1", next() % 9_200)))
            };
            names.sort();
            names.dedup();
            for name in &names {
                fs::create_dir_all(runs.join(name)).unwrap();
            }
            fs::create_dir_all(&current).unwrap();
            prune_runs(&runs, 3, &current);
            assert!(current.is_dir(), "{trial}: 正在运行的工程被删");
            assert!(runs.join("用户的笔记").is_dir());
            let mut others: Vec<_> = names
                .iter()
                .filter(|name| runs.join(name) != current)
                .map(|name| (run_dir_order(name).unwrap(), name.clone()))
                .collect();
            others.sort();
            let kept = others.len().min(2);
            for (index, (_, name)) in others.iter().enumerate() {
                assert_eq!(
                    runs.join(name).is_dir(),
                    index >= others.len() - kept,
                    "{trial}: {name}"
                );
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    use super::*;
    mod lifecycle;
    mod replay;
    use crate::GatewayOptions;
    use std::time::Duration;

    /// 带虚拟伊机控（及可选视频）的网关，用来测试火红叶绿原生流程与设备保护。
    struct Rig {
        dir: PathBuf,
        gateway: CoreGateway,
    }

    impl Rig {
        /// `video`：`None` 不连视频；`Some(None)` 连 1080p 合成画面；`Some(Some((w, h)))` 连该尺寸的回放画面。
        fn new(name: &str, video: Option<Option<(u32, u32)>>) -> Self {
            Self::with(name, video, |_| {})
        }

        /// 同 [`Rig::new`]，`configure` 可再注入时钟或 OCR。
        fn with(
            name: &str,
            video: Option<Option<(u32, u32)>>,
            configure: impl FnOnce(&mut GatewayOptions),
        ) -> Self {
            let mut bytes = [0; 8];
            getrandom::fill(&mut bytes).unwrap();
            let dir = std::env::temp_dir().join(format!(
                "frlg-rig-{name}-{:016X}",
                u64::from_ne_bytes(bytes)
            ));
            fs::create_dir_all(dir.join("scripts")).unwrap();
            let mut options = GatewayOptions::new(&dir, dir.join("scripts"));
            options.synthetic.enabled = true;
            if let Some(Some((width, height))) = video {
                fs::write(
                    dir.join("frame.raw"),
                    vec![0u8; (width * height * 4) as usize],
                )
                .unwrap();
                let manifest = json!({"fps": 30, "frames": [{"path": "frame.raw", "raw": {
                    "width": width, "height": height, "pixelFormat": "bgra8",
                    "planes": [{"offset": 0, "stride": width * 4}]}}]});
                fs::write(dir.join("replay.json"), manifest.to_string()).unwrap();
                options.synthetic.replay_manifest = Some(dir.join("replay.json"));
            }
            configure(&mut options);
            let gateway = CoreGateway::new(options).unwrap();
            gateway
                .request(
                    "devices.connectEasyCon",
                    json!({"port": crate::VIRTUAL_EASYCON_PORT}),
                )
                .unwrap();
            if video.is_some() {
                gateway
                    .request(
                        "devices.connectVideo",
                        json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID}),
                    )
                    .unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while gateway
                    .frames
                    .latest_meta(gateway.frames.generation())
                    .is_err()
                {
                    assert!(std::time::Instant::now() < deadline, "视频没有画面");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Self { dir, gateway }
        }

        fn native_cmd(&self) -> Value {
            json!({
                "request": {
                    "game": "fr_nx2", "sid": 38448, "method": "All Wild Methods",
                    "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                    "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                    "directAdvances": 25296,
                },
                "options": {},
            })
        }

        fn start_native(&self, init: init::Initialization) -> Result<(), GatewayError> {
            let ticket = self.gateway.admit_checked()?;
            self.gateway.start_calibration(
                native::blocked_launch(&self.dir),
                FrlgRunHooks {
                    initialization: init,
                },
                ticket,
            )
        }

        /// 等工作线程收尾完毕，返回最终运行态（正常结束为 idle，出错为 error）。
        /// FR-55：在同一把会话锁下判断空闲并读取快照，避免返回陈旧的 `running`。
        fn wait_idle(&self) -> Value {
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(state) = self.gateway.script_state_if_idle() {
                    return state;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "脚本没有结束：{}",
                    self.gateway.script_snapshot_event()["state"]
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// 按时间顺序的串口报告与脚本输出、火红叶绿告警。
        fn trail(&self) -> Vec<String> {
            let logs = self
                .gateway
                .request(
                    "logs.query",
                    json!({"sources": ["easycon", "script", "frlg"], "limit": 2000}),
                )
                .unwrap();
            let mut rows: Vec<(u64, String)> = logs
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["id"].as_u64().unwrap(),
                        row["text"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect();
            rows.sort_unstable();
            rows.into_iter().map(|(_, text)| text).collect()
        }

        /// 非归中的串口报告数，即实际写出的按键。
        fn presses(&self) -> usize {
            self.trail()
                .iter()
                .filter(|row| row.starts_with("VIRTUAL-EASYCON:") && !row.ends_with(NEUTRAL))
                .count()
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = self.gateway.shutdown_drain();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    const NEUTRAL: &str = "00 00 01 08 04 02 01 80";

    // 同一代先发 720p 再恢复，检查跨过两帧的准备和识别也能留住首次异常。
    fn publish_screen(gateway: &CoreGateway, seq: u64, width: u32, height: u32) {
        gateway
            .frames
            .publish(Arc::new(video_hub::RawFrame {
                source_id: "初始化回放".into(),
                frame_id: seq,
                frame_seq: seq,
                video_generation: gateway.frames.generation(),
                captured_at_ms: gateway.clock.now_ms() + 1,
                width,
                height,
                pixel_format: video_hub::PixelFormat::Gray8,
                planes: vec![video_hub::PlaneLayout {
                    offset: 0,
                    stride: width as usize,
                }],
                bytes: Arc::new(vec![seq as u8; (width * height) as usize]),
            }))
            .unwrap();
    }

    /// 宿主停止查询是每次关卡复核的必经点，并在运行线程上同步执行。测试借它推进画面、时钟和故障：
    /// 触发点由流程自身的进度决定，不与另一线程抢时机（R.4）。返回真即宿主已收到本次运行的 Esc。
    type Probe = Box<dyn FnMut(u64) -> bool + Send>;

    struct ProbeHost {
        inner: crate::HeadlessHostPorts,
        probe: Arc<Mutex<Option<Probe>>>,
    }

    impl crate::GatewayHostPorts for ProbeHost {
        fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
            self.inner.write_clipboard(text)
        }
        fn save_path(&self, suggested_name: &str) -> Result<Option<PathBuf>, GatewayError> {
            self.inner.save_path(suggested_name)
        }
        fn toast(&self, event: &notifier::TerminalEvent) -> Result<(), GatewayError> {
            self.inner.toast(event)
        }
        fn secret_cipher(&self) -> Arc<dyn notifier::SecretCipher> {
            self.inner.secret_cipher()
        }
        fn stop_requested(&self, run: u64) -> bool {
            let mut probe = self.probe.lock().unwrap();
            probe.as_mut().is_some_and(|probe| probe(run))
        }
    }

    struct StepClock(std::sync::atomic::AtomicU64);

    impl arbiter::Clock for StepClock {
        fn now_ms(&self) -> u64 {
            self.0.load(Ordering::Acquire)
        }
    }

    /// 游戏画面与「HOME 正在游玩」画面。各用例共用同一份 1080p 像素，避免重复放大占满测试机。
    static PICTURES: std::sync::LazyLock<[Arc<Vec<u8>>; 2]> = std::sync::LazyLock::new(|| {
        [init::game_picture(), init::playing_picture()].map(|gray| Arc::new(init::enlarge(&gray)))
    });

    /// 一次关卡复核时的进度：运行编号，以及当前是否有键按住。
    struct Moment {
        run: u64,
        held: bool,
    }

    /// 连着真实合成采集卡与虚拟伊机控，画面内容由测试决定的运行现场。
    struct Stage {
        rig: Rig,
        probe: Arc<Mutex<Option<Probe>>>,
        clock: Arc<StepClock>,
        keys: Arc<Mutex<Vec<controller_port::SwitchButton>>>,
    }

    impl Stage {
        fn new(name: &str) -> Self {
            let probe = Arc::new(Mutex::new(None));
            let clock = Arc::new(StepClock(1000.into()));
            let (host_probe, host_clock) = (probe.clone(), clock.clone());
            let rig = Rig::with(name, Some(None), move |options| {
                options.clock = Some(host_clock);
                options.host = Arc::new(ProbeHost {
                    inner: crate::HeadlessHostPorts::default(),
                    probe: host_probe,
                });
            });
            Self {
                rig,
                probe,
                clock,
                keys: Arc::default(),
            }
        }

        /// 首键之前显示游戏画面，按下首键后显示「HOME 正在游玩」。每次关卡复核推进 4 ms 并发布一帧新画面，
        /// 再调用 `on_check`。因此首键之后只要漏掉一处保护，流程就会继续按下关闭游戏的 X。
        fn play(&self, mut on_check: impl FnMut(&CoreGateway, &Moment) -> bool + Send + 'static) {
            let gateway = self.rig.gateway.clone();
            let clock = self.clock.clone();
            let keys = self.keys.clone();
            keys.lock().unwrap().clear();
            let [game, playing] = PICTURES.clone();
            let generation = gateway.frames.generation();
            // 帧序号远超采集卡自己的帧，之后只有这里发布的画面有效，设备连接仍是真的。
            let mut seq = gateway.frames.latest_meta(generation).unwrap().frame_seq + 1_000_000;
            let mut held = false;
            let mut advance = move |run: u64| {
                let report = gateway.controller.output().report;
                let down = report != controller_port::SwitchReport::NEUTRAL;
                let mut keys = keys.lock().unwrap();
                if down && !held {
                    keys.extend(report.buttons);
                }
                held = down;
                seq += 1;
                let now = clock.0.fetch_add(4, Ordering::AcqRel) + 4;
                let picture = if keys.is_empty() { &game } else { &playing };
                // 注入断流或改尺寸后本代不再接收，发布失败即故障已经生效。
                let _ = gateway.frames.publish(Arc::new(video_hub::RawFrame {
                    source_id: "可控画面".into(),
                    frame_id: seq,
                    frame_seq: seq,
                    video_generation: generation,
                    captured_at_ms: now,
                    width: 1920,
                    height: 1080,
                    pixel_format: video_hub::PixelFormat::Gray8,
                    planes: vec![video_hub::PlaneLayout {
                        offset: 0,
                        stride: 1920,
                    }],
                    bytes: picture.clone(),
                }));
                drop(keys);
                run != 0 && on_check(&gateway, &Moment { run, held })
            };
            advance(0);
            *self.probe.lock().unwrap() = Some(Box::new(advance));
        }

        /// 首次按住按键时注入一次故障。返回的标志确认故障确实在按住期间触发。
        fn play_with_fault_while_held(&self, fault: &'static str) -> Arc<AtomicBool> {
            let fired = Arc::new(AtomicBool::new(false));
            let mark = fired.clone();
            self.play(move |gateway, moment| {
                if moment.held && !mark.swap(true, Ordering::AcqRel) {
                    inject(gateway, fault);
                }
                false
            });
            fired
        }

        fn start(&self) {
            self.rig
                .start_native(init::playing_fixture(&self.rig.dir))
                .unwrap();
        }

        /// 已按下的键，按先后排列。
        fn keys(&self) -> Vec<controller_port::SwitchButton> {
            self.keys.lock().unwrap().clone()
        }

        /// 恰好写出一次 HOME，紧接着归中，此后只有归中。
        fn assert_only_home(&self, context: &str) {
            assert_eq!(
                self.keys(),
                [controller_port::SwitchButton::Home],
                "{context}"
            );
            let trail = self.rig.trail();
            assert_eq!(self.rig.presses(), 1, "{context}: {trail:?}");
            let last = trail
                .iter()
                .rev()
                .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
                .unwrap();
            assert!(last.ends_with(NEUTRAL), "{context}: {trail:?}");
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            // 探针持有网关，先解除再排空，避免循环引用。
            *self.probe.lock().unwrap() = None;
        }
    }

    const RESIZE: &str = "同代短暂改尺寸";
    const VIDEO_FAULTS: [(&str, &str); 3] = [
        ("devices.disconnectVideo", "视频已断开或换源"),
        ("devices.reconnectVideo", "视频已断开或换源"),
        (RESIZE, "1280×720"),
    ];

    /// 在调用线程上执行一次玩家操作或设备故障。
    fn inject(gateway: &CoreGateway, fault: &str) {
        let payload = match fault {
            "emergency_stop" => return gateway.press_esc(),
            RESIZE => {
                let meta = gateway.frames.latest_meta(gateway.frames.generation());
                let seq = meta.unwrap().frame_seq + 1000;
                publish_screen(gateway, seq, 1280, 720);
                return publish_screen(gateway, seq + 1, 1920, 1080);
            }
            "devices.reconnectVideo" => {
                json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID})
            }
            "devices.reconnectEasyCon" => json!({"port": crate::VIRTUAL_EASYCON_PORT}),
            _ => json!({}),
        };
        gateway.request(fault, payload).unwrap();
    }

    /// 对照：没有故障时，同一套画面会让流程按 HOME、确认游玩状态并继续按 X 关闭游戏。
    /// 下面各用例的“没有新键”因此来自保护，而不是画面走不下去。
    #[test]
    fn without_faults_home_is_followed_by_the_next_key() {
        use controller_port::SwitchButton::{Home, X};
        let stage = Stage::new("hold-control");
        let keys = stage.keys.clone();
        stage.play(move |gateway, moment| {
            if moment.held && keys.lock().unwrap().len() == 2 {
                inject(gateway, "scripts.stop");
            }
            false
        });
        stage.start();
        let state = stage.rig.wait_idle();
        assert_eq!(stage.keys(), [Home, X], "{state}");
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
    }

    /// FR-30 / SPEC-LOCK：按住 HOME 期间用户停止，立即归中并以无错的 idle 收尾，不再按下一键。
    #[test]
    fn stop_while_holding_home_ends_idle_without_another_key() {
        let stage = Stage::new("hold-stop");
        let fired = stage.play_with_fault_while_held("scripts.stop");
        stage.start();
        let state = stage.rig.wait_idle();
        assert!(fired.load(Ordering::Acquire), "停止须在按住期间到达");
        stage.assert_only_home("scripts.stop");
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
    }

    /// AUT.2 / SPEC-LOCK：按住 HOME 期间更换或断开伊机控，旧端点写出归中后才关闭，
    /// 新连接不会收到本次运行的任何按键，终态说明手柄已断开或更换。
    #[test]
    fn controller_change_while_holding_home_neutralizes_and_stops() {
        for fault in ["devices.reconnectEasyCon", "devices.disconnectEasyCon"] {
            let stage = Stage::new("hold-easycon");
            let fired = stage.play_with_fault_while_held(fault);
            stage.start();
            let state = stage.rig.wait_idle();
            assert!(fired.load(Ordering::Acquire), "{fault}");
            stage.assert_only_home(fault);
            assert_eq!(state["status"], "error", "{fault}: {state}");
            assert_eq!(
                state["error"]["message"], "归中失败：伊机控已断开或更换",
                "{fault}"
            );
        }
    }

    /// 本流程的测试入口。`admit_checked` 相当于瞬间完成的 `frlg.run` 准备阶段（FR-16、FR-27），
    /// `press_esc` 与宿主键盘相同，按当前运行编号停止（FR-15、FR-63）。
    impl CoreGateway {
        fn admit_checked(&self) -> Result<run::PreparingRun<'_>, GatewayError> {
            let run = self.admit_frlg()?;
            run.check()?;
            Ok(run)
        }

        fn start_calibration(
            &self,
            job: native::Calibration,
            hooks: FrlgRunHooks,
            run: run::PreparingRun<'_>,
        ) -> Result<(), GatewayError> {
            run.start(job, hooks)
        }

        fn press_esc(&self) {
            if let Some(run) = self.stoppable_run() {
                self.stop_run(run);
            }
        }
    }

    #[test]
    fn stop_during_first_subscription_is_registered() {
        let rig = Rig::new("subscribe-stop", Some(None));
        // SPEC-LOCK: 重连握手成功后会补发一帧归中，后续被拒绝的准备与启动不得再新增串口写入。
        let writes = serial_writes(&rig);
        *rig.gateway.frlg.subscribe_hook.lock().unwrap() = Some(Box::new(|gateway| {
            gateway.stop_current_run();
        }));
        assert!(rig.gateway.admit_checked().is_err(), "订阅期间的停止丢失");
        assert_eq!(serial_writes(&rig), writes);
        assert_eq!(rig.presses(), 0);
        assert!(rig.gateway.stoppable_run().is_none());
    }

    #[test]
    fn stop_at_lease_and_subscription_boundaries_blocks_first_input() {
        for acquire in [true, false] {
            let rig = Rig::new("stop-handoff", Some(None));
            let serial = controller_port::MockEasyConTransport::new();
            rig.gateway
                .controller_port()
                .connect_with("COM17", Box::new(serial.clone()))
                .unwrap();
            let result = if acquire {
                // 取得租约时的归中已写出，回执尚未返回，停止须能取得会话锁。
                let slow = serial.block_next_write_completion();
                std::thread::scope(|scope| {
                    let pending =
                        scope.spawn(|| rig.start_native(init::unknown_screen_fixture(&rig.dir)));
                    assert!(
                        slow.wait_until_entered(std::time::Instant::now() + Duration::from_secs(5))
                    );
                    rig.gateway.stop_current_run();
                    slow.release();
                    pending.join().unwrap()
                })
            } else {
                *rig.gateway.frlg.resubscribe_hook.lock().unwrap() =
                    Some(Box::new(|gateway| gateway.stop_current_run()));
                rig.start_native(init::unknown_screen_fixture(&rig.dir))
            };
            assert_eq!(
                serde_json::to_value(result.unwrap_err()).unwrap()["code"],
                "STOPPED"
            );
            assert!(
                serial
                    .reports()
                    .iter()
                    .all(|report| *report == controller_port::SwitchReport::NEUTRAL)
            );
            assert!(rig.gateway.stoppable_run().is_none());
            assert!(!rig.gateway.controller.output().lease_active);
        }
    }

    #[test]
    fn second_subscription_failure_releases_before_return() {
        let rig = Rig::new("subscribe-error", None);
        let serial = controller_port::MockEasyConTransport::new();
        rig.gateway
            .controller_port()
            .connect_with("COM17", Box::new(serial.clone()))
            .unwrap();
        publish_screen(&rig.gateway, 1, 1920, 1080);
        let (tx, rx) = std::sync::mpsc::channel();
        *rig.gateway.frlg.resubscribe_hook.lock().unwrap() = Some(Box::new(move |gateway| {
            gateway.frames.advance_generation();
            tx.send(serial.block_next_write_completion()).unwrap();
        }));
        let (sent, observed) = std::sync::mpsc::channel();
        *rig.gateway.frlg.subscription_error_hook.lock().unwrap() =
            Some(Box::new(move |gateway| {
                let output = gateway.controller.output();
                sent.send((
                    output.lease_active,
                    output.automation_reserved,
                    gateway.arbiter.interactive_tools().try_acquire().is_ok(),
                ))
                .unwrap();
            }));
        std::thread::scope(|scope| {
            let result = scope.spawn(|| rig.start_native(init::unknown_screen_fixture(&rig.dir)));
            let slow = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(slow.wait_until_entered(std::time::Instant::now() + Duration::from_secs(2)));
            slow.release();
            assert!(result.join().unwrap().is_err());
        });
        assert_eq!(
            observed.recv().unwrap(),
            (false, false, true),
            "返回订阅错误时资源仍被占用"
        );
        publish_screen(&rig.gateway, 1, 1920, 1080);
        let _retry = rig.gateway.admit_checked().unwrap();
    }

    #[test]
    fn later_size_fault_cannot_replace_first_failure_frame() {
        let rig = Rig::new("first-fault", Some(None));
        *rig.gateway.frlg.init_step_error_hook.lock().unwrap() = Some(Box::new(|gateway| {
            let seq = gateway
                .frames
                .latest_meta(gateway.frames.generation())
                .unwrap()
                .frame_seq
                + 1000;
            publish_screen(gateway, seq, 1280, 720);
        }));
        rig.start_native(init::unknown_screen_fixture(&rig.dir))
            .unwrap();
        let state = rig.wait_idle();
        assert!(
            state["error"]["message"].as_str().unwrap().contains("超时"),
            "{state}"
        );
        let png =
            vision_ops::pixel::decode_image(&fs::read(rig.dir.join("initialization.png")).unwrap())
                .unwrap();
        assert_eq!((png.width(), png.height()), (1920, 1080), "{state}");
    }

    #[test]
    fn transient_size_during_preparation_cannot_be_cleared_by_next_frame() {
        let rig = Rig::new("init-size", None);
        publish_screen(&rig.gateway, 1, 1920, 1080);
        let ticket = rig.gateway.admit_checked().unwrap();
        publish_screen(&rig.gateway, 2, 1280, 720);
        publish_screen(&rig.gateway, 3, 1920, 1080);
        assert!(ticket.check().unwrap_err().to_string().contains("1280×720"));
        assert_eq!(rig.presses(), 0);
    }

    #[test]
    fn transient_size_during_match_saves_exact_fault_frame() {
        let rig = Rig::new("init-size-png", Some(None));
        let gateway = rig.gateway.clone();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
            let seq = gateway
                .frames
                .latest_meta(gateway.frames.generation())
                .unwrap()
                .frame_seq
                + 1000;
            publish_screen(&gateway, seq, 1280, 720);
            publish_screen(&gateway, seq + 1, 1920, 1080);
        }));
        rig.start_native(init::unknown_screen_fixture(&rig.dir))
            .unwrap();
        let state = rig.wait_idle();
        assert_eq!(rig.presses(), 0);
        let png =
            vision_ops::pixel::decode_image(&fs::read(rig.dir.join("initialization.png")).unwrap())
                .unwrap();
        assert_eq!((png.width(), png.height()), (1280, 720), "{state}");
        assert!(
            state["error"]["message"]
                .as_str()
                .unwrap()
                .contains("1280×720")
        );
    }

    // H24 / FR-40：设备已拒绝原生测量的 HOME，保存现场时到达的停止不能擦除首个失败。
    #[test]
    fn stop_while_saving_native_failure_preserves_error() {
        for stop in [false, true] {
            let rig = Rig::new("native-stop-png", Some(None));
            if stop {
                *rig.gateway.frlg.init_failure_hook.lock().unwrap() = Some(Box::new(|gateway| {
                    gateway.stop_current_run();
                }));
            }
            let mut init = init::unknown_screen_fixture(&rig.dir);
            init.already_at_map = true;
            let run = FrlgRunHooks {
                initialization: init,
            };
            let ticket = rig.gateway.admit_checked().unwrap();
            rig.gateway
                .start_calibration(native::blocked_launch(&rig.dir), run, ticket)
                .unwrap();
            let state = rig.wait_idle();
            assert_eq!(state["status"], "error", "停止={stop} {state}");
            assert!(
                state["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("静止地图"),
                "{state}"
            );
            assert!(rig.dir.join("failure.png").is_file());
            assert_eq!(rig.presses(), 0);
            // FR-85：从真实请求入口导出故障。晚到停止不得抹去失败，归档应能脱离运行目录查看。
            let result = rig
                .gateway
                .request("frlg.exportDiagnostics", json!({}))
                .unwrap();
            let path = rig.dir.join("logs").join(result["file"].as_str().unwrap());
            let report: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(report["failure"], state["error"]["message"]);
            assert!(
                report["failurePng"]
                    .as_str()
                    .is_some_and(|data| data.starts_with("iVBOR"))
            );
            assert_eq!(report["plan"]["seedMode"], sample_summary().seed_mode);
            // 提交前复核失败仍要归中，只允许出现归中回执。
            let inputs = report["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e.get("input").is_some())
                .collect::<Vec<_>>();
            assert_eq!(inputs.len(), 1, "{inputs:?}");
            assert_eq!(inputs[0]["input"], "归中");
            assert!(inputs[0]["writtenMs"].as_u64().unwrap() >= inputs[0]["ms"].as_u64().unwrap());
        }
    }

    #[test]
    fn stop_while_saving_initialization_failure_preserves_error() {
        let rig = Rig::new("init-stop-png", Some(None));
        *rig.gateway.frlg.init_failure_hook.lock().unwrap() = Some(Box::new(|gateway| {
            gateway.stop_current_run();
        }));
        rig.start_native(init::unknown_screen_fixture(&rig.dir))
            .unwrap();
        let state = rig.wait_idle();
        assert_eq!(state["status"], "error", "{state}");
        assert!(
            state["error"]["message"]
                .as_str()
                .unwrap()
                .contains("第 0 轮确认游戏画面或 HOME")
        );
        assert_eq!(rig.presses(), 0);
    }

    #[test]
    fn initialization_stop_drains_match_without_input() {
        let rig = Rig::new("init-blocked", Some(None));
        let (started, ready) = std::sync::mpsc::channel();
        let (finished, drained) = std::sync::mpsc::channel();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |cancel| {
            started.send(()).unwrap();
            cancel.wait_cancelled_until(std::time::Instant::now() + Duration::from_secs(5));
            finished.send(cancel.is_cancelled()).unwrap();
        }));
        rig.start_native(init::unknown_screen_fixture(&rig.dir))
            .unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        rig.gateway.stop_current_run();
        assert!(drained.recv_timeout(Duration::from_secs(2)).unwrap());
        rig.wait_idle();
        assert_eq!(rig.presses(), 0);
        rig.gateway.shutdown_until(deadline).unwrap();
        assert!(std::time::Instant::now() < deadline);
    }

    // FRLG-01 / Issue #10 P2 & P5：原生校准直接使用内置图库，全新空目录或残留旧文件均不影响准入与启动；
    // 明确指定已删除的脚本入口与冲突模式在首个按键前明确拒绝，单轮/复测/连续三种原生模式均可正常启停。
    #[test]
    fn native_calibration_uses_embedded_images_without_import() {
        let rig = Rig::new("native-images", Some(None));
        // SPEC-LOCK: 以连接成功后的归中基线为准，校验所有资格检查与被拒绝路径零新增串口写入。
        let writes = serial_writes(&rig);
        let command = json!({
            "request":{
                "game":"fr_nx2","sid":38448,"method":"All Wild Methods",
                "category":"Grass","location":"Cerulean Cave 1F","pokemon":"Golbat",
                "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
            },
            "options":{"debugLogOutput":1,"recordShinyVideo":true}
        });
        let dir = rig.gateway.frlg_dir();
        let legacy_library = dir.join("images.frlg");
        // 即使没有外部脚本包、没有导入过 images.frlg 或磁盘残留损坏旧文件，内置图库都直接就绪且不删旧文件。
        for data in [None, Some(b"".as_slice()), Some(b"broken".as_slice())] {
            if let Some(bytes) = data {
                fs::create_dir_all(&dir).unwrap();
                fs::write(&legacy_library, bytes).unwrap();
            }
            let eligibility = rig
                .gateway
                .request("frlg.eligibility", command.clone())
                .unwrap();
            assert_eq!(eligibility["canRun"], true, "{eligibility}");
            assert_eq!(serial_writes(&rig), writes);
            assert_eq!(rig.gateway.frlg_busy(), None);
            assert!(!dir.join("native-runs").exists());
        }
        assert_eq!(fs::read(&legacy_library).unwrap(), b"broken");

        // 已删除的脚本命令返回未知命令。
        assert!(
            rig.gateway
                .request("frlg.importImages", json!({"packageDir": "D:/2.0"}))
                .is_err()
        );
        assert!(
            rig.gateway
                .request("frlg.package", json!({"packageDir": "D:/2.0"}))
                .is_err()
        );

        // 明确指定已移除的脚本入口、脚本包或标签故障保护必须返回清楚的中文错误，不能悄悄改跑原生流程。
        for (field, value) in [
            ("entry", json!("formal")),
            ("entry", json!("timeline")),
            ("nativeCalibration", json!(false)),
            ("supervision", json!(true)),
            ("packageDir", json!("D:/2.0")),
        ] {
            let mut script_req = command.clone();
            script_req[field] = value;
            let failed = rig
                .gateway
                .request("frlg.eligibility", script_req.clone())
                .unwrap();
            assert_eq!(failed["canRun"], false, "{failed}");
            assert_eq!(failed["code"], "ROUTE_UNSUPPORTED", "{failed}");
            assert!(
                failed["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("脚本")),
                "{failed}"
            );
            let run_err = rig.gateway.request("frlg.run", script_req).unwrap_err();
            assert_eq!(run_err.code.as_deref(), Some("ROUTE_UNSUPPORTED"));
            assert!(run_err.message.contains("脚本"), "{run_err:?}");
            assert_eq!(serial_writes(&rig), writes);
        }

        // FRLG-01：复测一次与连续校准互斥，冲突组合在首个游戏键前拒绝。
        for verify in [false, true] {
            for continuous in [false, true] {
                let mut trial = command.clone();
                trial["verifyCalibration"] = json!(verify);
                trial["continuousCalibration"] = json!(continuous);
                let result = rig
                    .gateway
                    .request("frlg.eligibility", trial.clone())
                    .unwrap();
                if !(verify && continuous) {
                    assert_eq!(result["canRun"], true, "{trial}");
                } else {
                    assert_eq!(result["code"], "ROUTE_UNSUPPORTED", "{trial}");
                    let failure = rig.gateway.request("frlg.run", trial).unwrap_err();
                    assert_eq!(failure.code.as_deref(), Some("ROUTE_UNSUPPORTED"));
                }
                assert_eq!(serial_writes(&rig), writes);
            }
        }
        // R.5 / Issue #10 P2：凤王（250）在 native::prepare 与网关入口均于首个控制器输入前明确拒绝。
        let mut ho_oh = command.clone();
        ho_oh["request"] = json!({
            "game":"fr_nx2","sid":38448,"method":"Static 1",
            "category":"Event","location":"","pokemon":"Ho-Oh",
            "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
        });
        let ho_oh_elig = rig
            .gateway
            .request("frlg.eligibility", ho_oh.clone())
            .unwrap();
        assert_eq!(ho_oh_elig["canRun"], false, "{ho_oh_elig}");
        assert_eq!(ho_oh_elig["code"], "PROJECT_FAILED", "{ho_oh_elig}");
        assert!(
            ho_oh_elig["reason"]
                .as_str()
                .is_some_and(|r| r.contains("Ho-Oh") && r.contains("250")),
            "{ho_oh_elig}"
        );
        let ho_oh_run = rig.gateway.request("frlg.run", ho_oh).unwrap_err();
        assert_eq!(ho_oh_run.code.as_deref(), Some("PROJECT_FAILED"));
        assert!(ho_oh_run.message.contains("Ho-Oh") && ho_oh_run.message.contains("250"));
        assert_eq!(serial_writes(&rig), writes);

        // #39：火红的 13 个领取类定点都能通过资格检查，其他方法在按键前拒绝。
        // #104：同一目标在 Switch 1 上能运行，标为未经实机验证。标记只在未验证的路线上出现。
        for (category, names) in [
            ("Fossil", &["Omanyte", "Kabuto", "Aerodactyl"][..]),
            (
                "Gift",
                &["Hitmonlee", "Hitmonchan", "Magikarp", "Lapras", "Eevee"],
            ),
            (
                "GameCorner",
                &["Abra", "Clefairy", "Dratini", "Scyther", "Porygon"],
            ),
        ] {
            for name in names {
                let ask = |edit: Option<(&str, &str)>| {
                    let mut gift = command.clone();
                    gift["request"] = json!({
                        "game":"fr_nx2","sid":38448,"method":"Static 1",
                        "category":category,"location":"","pokemon":name,
                        "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
                    });
                    if let Some((key, value)) = edit {
                        gift["request"][key] = json!(value);
                    }
                    rig.gateway.request("frlg.eligibility", gift).unwrap()
                };
                assert_eq!(
                    ask(None),
                    json!({"canRun":true,"reason":null,"unverified":true}),
                    "{name}"
                );
                assert_eq!(ask(Some(("method", "Static 4")))["canRun"], false, "{name}");
                assert_eq!(
                    ask(Some(("game", "fr_nx"))),
                    json!({"canRun":true,"reason":null,"unverified":true}),
                    "{name}"
                );
            }
        }
        assert_eq!(serial_writes(&rig), writes);
        // #104：游走三兽、波克比、御三家、洛奇亚和代欧奇希斯都能运行并带标记。开启过神秘礼物的存档
        // 只有后两个能用，其余在两个入口给出同一原因，手柄没有动作。
        let menu = "存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面";
        for (category, name) in [
            ("Roaming", "Raikou"),
            ("Roaming", "Entei"),
            ("Roaming", "Suicune"),
            ("Gift", "Togepi"),
            ("Starter", "Bulbasaur"),
            ("Starter", "Charmander"),
            ("Starter", "Squirtle"),
            ("Event", "Lugia"),
            ("Event", "Deoxys"),
        ] {
            for gift in [false, true] {
                let mut asked = command.clone();
                asked["request"] = json!({
                    "game":"fr_nx2","sid":38448,"method":"Static 1",
                    "category":category,"location":"","pokemon":name,
                    "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
                });
                asked["options"] = json!({"mysteryGiftEnabled": gift});
                let ask = rig.gateway.request("frlg.eligibility", asked.clone());
                let reply = ask.unwrap();
                if !gift || category == "Event" {
                    assert_eq!(
                        reply,
                        json!({"canRun":true,"reason":null,"unverified":true})
                    );
                    continue;
                }
                assert_eq!(reply["reason"], menu, "{reply}");
                let error = rig.gateway.request("frlg.run", asked).unwrap_err();
                assert_eq!(error.code.as_deref(), Some("PROJECT_FAILED"));
                assert_eq!(error.message, menu);
                assert_eq!(serial_writes(&rig), writes);
            }
        }
        // R.5 / #104：叶绿的代欧奇希斯认不出普通还是闪光，两个入口给出同一原因，改设置也不能运行。
        for gift in [false, true] {
            let mut blocked = command.clone();
            blocked["request"] = json!({
                "game":"lg_nx2","sid":38448,"method":"Static 1",
                "category":"Event","location":"","pokemon":"Deoxys",
                "minAdvances":3000,"directMode":true,"directSeed":"997D","directAdvances":25296
            });
            blocked["options"] = json!({"mysteryGiftEnabled": gift});
            let reply = rig
                .gateway
                .request("frlg.eligibility", blocked.clone())
                .unwrap();
            assert_eq!(reply["canRun"], false, "{reply}");
            assert_eq!(reply["code"], "PROJECT_FAILED", "{reply}");
            assert_eq!(reply.get("unverified"), None, "{reply}");
            let forme = "缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取";
            assert_eq!(reply["reason"], forme);
            let error = rig.gateway.request("frlg.run", blocked).unwrap_err();
            assert_eq!(error.message, forme);
            assert_eq!(serial_writes(&rig), writes);
        }
        // #104：未验证的路线照常启动，日志写明未经验证，叶绿另写没有核对版本。已验证的不多写一行。
        for (game, seed, notes) in [
            ("fr_nx2", "7422", vec![]),
            ("fr_nx", "7422", vec!["未经实机验证"]),
            ("lg_nx2", "997D", vec!["未经实机验证", "未核对游戏版本"]),
        ] {
            let before = rig.trail().len();
            let mut trial = command.clone();
            trial["request"]["game"] = json!(game);
            trial["request"]["directSeed"] = json!(seed);
            let result = rig.gateway.request("frlg.run", trial).unwrap();
            let mark = (!notes.is_empty()).then_some(&Value::Bool(true));
            assert_eq!(result.get("unverified"), mark, "{game}");
            // 没有启动回执的窗口从运行态得到同一个标记，停下以后不再带着。
            let state = || rig.gateway.script_snapshot_event()["state"].clone();
            assert_eq!(state().get("unverified"), mark, "{game}");
            let trail = rig.trail();
            for note in ["未经实机验证", "未核对游戏版本"] {
                let said = trail[before..].iter().filter(|text| text.contains(note));
                assert_eq!(
                    said.count(),
                    usize::from(notes.contains(&note)),
                    "{game} {note}"
                );
            }
            rig.gateway.request("scripts.stop", json!({})).unwrap();
            rig.wait_idle();
            assert_eq!(state().get("unverified"), None, "{game}");
            assert_eq!(rig.presses(), 0, "{game}");
        }

        // 零外部脚本包、零导入快照下直接启动并停止原生单轮 / 复测一次 / 连续三种模式。
        for option in [
            None,
            Some("verifyCalibration"),
            Some("continuousCalibration"),
        ] {
            let mut trial = command.clone();
            // SPEC-FRLG：选没选声音来源都照常启动，日志写明用什么判闪。空白等于没有选。
            let device = option.map_or(" ", |_| "{mic}");
            trial["options"]["soundDevice"] = json!(device);
            if let Some(key) = option {
                trial[key] = json!(true);
            }
            let check = rig
                .gateway
                .request("frlg.eligibility", trial.clone())
                .unwrap();
            assert_eq!(check["canRun"], true, "{check}");
            let result = rig.gateway.request("frlg.run", trial).unwrap();
            let out = Path::new(result["project"].as_str().unwrap());
            assert!(out.join("plan.json").is_file());
            assert!(!out.join("main.ecs").exists());
            // SPEC-FRLG：启动时写明会保存按键，之后缺记录才能与旧版本区分。
            assert!(out.join("keys.json").is_file());
            let judged = match option {
                None => "没有选声音来源，只用画面判闪",
                Some(_) => "同时用画面和声音判闪",
            };
            let trail = rig.trail();
            let said = trail.iter().rfind(|text| text.contains("判闪")).unwrap();
            assert_eq!(said, judged);
            rig.gateway.request("scripts.stop", json!({})).unwrap();
            rig.wait_idle();
            assert_eq!(rig.presses(), 0);
            assert_eq!(rig.gateway.frlg_busy(), None);
        }
    }

    #[test]
    fn initialization_unknown_frame_stops_without_supervision_and_keeps_png() {
        let rig = Rig::new("init-screen", Some(None));
        rig.start_native(init::unknown_screen_fixture(&rig.dir))
            .unwrap();
        let state = rig.wait_idle();
        assert_eq!(state["status"], "error", "{state}");
        assert!(
            state["error"]["message"]
                .as_str()
                .unwrap()
                .contains("第 0 轮确认游戏画面或 HOME")
        );
        assert_eq!(rig.presses(), 0);
        let image =
            vision_ops::pixel::decode_image(&fs::read(rig.dir.join("initialization.png")).unwrap())
                .unwrap();
        assert_eq!((image.width(), image.height()), (1920, 1080));
        assert!(
            rig.trail()
                .iter()
                .any(|line| line.contains("初始化失败") && line.contains("bag="))
        );
    }

    /// FR-02 / FR-07：没有视频、或画面不是 1920×1080 时在首键前拒绝；纯编辑器脚本不受影响。
    #[test]
    fn frlg_runs_need_1080p_video_before_the_first_key() {
        let script = "A 30\nWAIT 30\n";
        for (name, video, rejected) in [
            ("none", None, Some("视频还没有画面")),
            ("720p", Some(Some((1280, 720))), Some("1280×720")),
            ("1080p", Some(None), None),
        ] {
            let rig = Rig::new(name, video);
            match (rig.gateway.request("frlg.run", rig.native_cmd()), rejected) {
                (Err(error), Some(reason)) => {
                    let wire = serde_json::to_value(&error).unwrap();
                    assert_eq!(wire["code"], "VIDEO_UNAVAILABLE", "{name}");
                    assert!(wire["message"].as_str().unwrap().contains(reason), "{wire}");
                    assert_eq!(rig.presses(), 0, "{name}");
                    // 同样的脚本走编辑器不要求视频。
                    rig.gateway
                        .request("scripts.run", json!({"path": "probe.ecs", "text": script}))
                        .unwrap();
                    rig.wait_idle();
                    assert_eq!(rig.presses(), 1, "{name}");
                }
                (Ok(_), None) => {
                    rig.gateway.request("scripts.stop", json!({})).unwrap();
                    rig.wait_idle();
                    assert_eq!(rig.presses(), 0);
                }
                (result, _) => panic!("{name}: {:?}", result.err()),
            }
        }
    }

    /// FR-02 / FR-55：原生运行中视频断开、换源或短暂改尺寸，下一次发键前必须停止、归中，
    /// 并报告一次原因。分别在首次识图时（尚未发键）和按住 HOME 期间（已发一键）触发。
    #[test]
    fn video_loss_stops_the_run_before_the_next_key() {
        for (fault, reason) in VIDEO_FAULTS {
            for held in [false, true] {
                let stage = Stage::new("loss");
                let rig = &stage.rig;
                let fired = if held {
                    stage.play_with_fault_while_held(fault)
                } else {
                    stage.play(|_, _| false);
                    let fired = Arc::new(AtomicBool::new(false));
                    let (mark, gateway) = (fired.clone(), rig.gateway.clone());
                    *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
                        inject(&gateway, fault);
                        mark.store(true, Ordering::Release);
                    }));
                    fired
                };
                stage.start();
                let state = rig.wait_idle();
                let context = format!("{fault} 按住={held}");
                assert!(fired.load(Ordering::Acquire), "{context}");
                if held {
                    stage.assert_only_home(&context);
                } else {
                    assert_eq!(rig.presses(), 0, "{context}: {:?}", rig.trail());
                }
                // FR-28：故障收尾的状态是 error，不是带错误的 idle。
                assert_eq!(state["status"], "error", "{context}: {state}");
                let message = state["error"]["message"].as_str().unwrap();
                assert!(message.contains(reason), "{context}: {message}");
                assert!(!message.contains("归中失败"), "{context}: {message}");
                let trail = rig.trail();
                assert_eq!(
                    trail
                        .iter()
                        .filter(|row| row.starts_with("原生校准停止：") && row.contains(reason))
                        .count(),
                    1,
                    "{context}: {trail:?}"
                );
                let last = trail
                    .iter()
                    .rev()
                    .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
                    .unwrap();
                assert!(last.ends_with(NEUTRAL), "{context}: {last}");
            }
        }
    }

    /// FR-40 / SPEC-LOCK：正式校准按住按键期间视频故障或停止，当次按键立即归中，同一故障不拦下松键：
    /// 错误只写故障原因、不拼入“归中失败”，后续按键在写出前被拒绝。无故障时两键都写出，作为对照。
    #[test]
    fn fault_while_holding_a_key_releases_it_without_a_release_error() {
        use controller_port::SwitchButton::{A, Home};
        use frlg_automation::flow::Key;
        for (fault, reason) in [(None, None), (Some("scripts.stop"), None)]
            .into_iter()
            .chain(VIDEO_FAULTS.map(|(fault, reason)| (Some(fault), Some(reason))))
        {
            let stage = Stage::new("fr40-hold");
            let fired = match fault {
                Some(fault) => stage.play_with_fault_while_held(fault),
                None => {
                    stage.play(|_, _| false);
                    Arc::new(AtomicBool::new(true))
                }
            };
            let released = Arc::new(AtomicBool::new(false));
            let (mark, gateway) = (released.clone(), stage.rig.gateway.clone());
            *stage.rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |run| {
                let first = run.tap(Key::Home, 0);
                // 归中须由本次按键自己完成，不能留到整轮收尾。
                let report = gateway.controller.output().report;
                mark.store(
                    report == controller_port::SwitchReport::NEUTRAL,
                    Ordering::Release,
                );
                let second = run.tap(Key::A, 0);
                first.and(second)
            }));
            let mut init = init::playing_fixture(&stage.rig.dir);
            init.already_at_map = true;
            stage.rig.start_native(init).unwrap();
            let state = stage.rig.wait_idle();
            assert!(fired.load(Ordering::Acquire), "{fault:?}");
            assert!(
                released.load(Ordering::Acquire),
                "{fault:?}：按键返回时未归中"
            );
            if fault.is_none() {
                assert_eq!(stage.keys(), [Home, A]);
            } else {
                stage.assert_only_home(&format!("{fault:?}"));
            }
            match reason {
                None => {
                    assert_eq!(state["status"], "idle", "{fault:?}: {state}");
                    assert!(state["error"].is_null(), "{fault:?}: {state}");
                }
                Some(reason) => {
                    assert_eq!(state["status"], "error", "{fault:?}: {state}");
                    let message = state["error"]["message"].as_str().unwrap();
                    assert!(message.contains(reason), "{fault:?}: {message}");
                    assert!(!message.contains("归中失败"), "{fault:?}: {message}");
                }
            }
        }
    }

    /// FR-13：火红叶绿原生运行不可暂停，界面据此隐藏暂停按钮；编辑器脚本仍可暂停。
    #[test]
    fn frlg_runs_cannot_be_paused() {
        let rig = Rig::new("pause", Some(None));
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |cancel| {
            let _ = seen_tx.send(());
            cancel.wait_cancelled_until(std::time::Instant::now() + Duration::from_secs(5));
            let _ = go_rx.try_recv();
        }));
        rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
        seen_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            rig.gateway.script_snapshot_event()["state"]["canPause"],
            false
        );
        let error = rig.gateway.request("scripts.pause", json!({})).unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "NOT_PAUSABLE"
        );
        assert_eq!(
            rig.gateway.script_snapshot_event()["state"]["status"],
            "running"
        );
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        let _ = go_tx.send(());
        rig.wait_idle();
        // 编辑器脚本仍可暂停。
        rig.gateway
            .request(
                "scripts.run",
                json!({"path": "p.ecs", "text": "WAIT 5000\n"}),
            )
            .unwrap();
        assert_eq!(
            rig.gateway.script_snapshot_event()["state"]["canPause"],
            true
        );
        rig.gateway.request("scripts.pause", json!({})).unwrap();
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
    }

    /// FR-18：最后一批动作已正常完成、收尾前视频断开，不能认定为正常结束：状态直接变为 error
    /// 并报告视频原因，收尾前不发布无错的空闲态。视频正常时同一收尾以无错的 idle 结束。
    #[test]
    fn video_lost_during_the_last_batch_is_not_a_completed_run() {
        for fault in [
            None,
            Some("devices.disconnectVideo"),
            Some("devices.reconnectVideo"),
        ] {
            let rig = Rig::new("fr18-loss", Some(None));
            let events = rig.gateway.subscribe_events();
            let gateway = rig.gateway.clone();
            *rig.gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(move |_| {
                if let Some(fault) = fault {
                    inject(&gateway, fault);
                }
                Ok(())
            }));
            let mut init = init::unknown_screen_fixture(&rig.dir);
            init.already_at_map = true;
            rig.start_native(init).unwrap();
            let state = rig.wait_idle();
            let trail = rig.trail();
            assert_eq!(rig.presses(), 0, "{fault:?}: {trail:?}");
            if fault.is_none() {
                assert_eq!(state["status"], "idle", "{state}");
                assert!(state["error"].is_null(), "{state}");
                continue;
            }
            // FR-28：故障收尾的状态是 error，不是带错误的 idle。
            assert_eq!(state["status"], "error", "{fault:?}: {state}");
            assert_eq!(
                state["error"]["message"], "视频已断开或换源",
                "{fault:?}: {state}"
            );
            assert_eq!(
                trail
                    .iter()
                    .filter(|row| row.starts_with("原生校准停止：") && row.contains("视频"))
                    .count(),
                1,
                "{fault:?}: {trail:?}"
            );
            // FR-28：收尾前不发布无错的空闲态（否则界面会先解锁启动按钮）。
            let states: Vec<_> = events
                .try_iter()
                .map(|envelope| envelope.event)
                .filter(|event| event["type"] == "script.state")
                .map(|event| event["state"].clone())
                .collect();
            assert!(
                !states
                    .iter()
                    .any(|state| state["status"] == "idle" && state["error"].is_null()),
                "{fault:?}: {states:?}"
            );
            assert_eq!(states.last().unwrap()["status"], "error", "{fault:?}");
        }
    }

    /// 串口写出的全部报告（含归中），用来确认被拒绝的交接没有碰串口。
    fn serial_writes(rig: &Rig) -> usize {
        rig.trail()
            .iter()
            .filter(|row| row.starts_with("VIRTUAL-EASYCON:"))
            .count()
    }

    /// FR-27：准备期占住交互工具槽并预留控制器：编辑器脚本与录制被拒，手动串口被封住
    /// （宿主据此让 Esc 紧停生效）；紧停后交接被拒且不写串口，撤销后一切恢复。
    #[test]
    fn fr27_preparation_excludes_other_tools_and_esc_cancels_without_serial_writes() {
        let rig = Rig::new("fr27-mutex", Some(None));
        let ticket = rig.gateway.admit_checked().unwrap();
        assert!(
            rig.gateway.controller.output().input_locked(),
            "Esc 依赖的锁定"
        );
        assert_eq!(rig.gateway.frlg_busy(), Some("preparing"));
        // FR-34：前端凭这一项在准备期锁住游戏切换。
        let activity = rig.gateway.request("app.activity", json!({})).unwrap();
        assert!(
            activity["blockers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["kind"] == "script"
                    && item["stage"] == "preparing"
                    && item["cancellable"] == true),
            "{activity}"
        );
        assert!(
            rig.gateway
                .request("scripts.run", json!({"path": "p.ecs", "text": "A 30\n"}))
                .is_err()
        );
        assert!(
            rig.gateway
                .request("scripts.record", json!({"action": "start"}))
                .is_err()
        );
        assert!(rig.gateway.admit_checked().is_err(), "同时只能准备一次");
        // 宿主 Esc 按当前运行编号停止。
        rig.gateway.press_esc();
        let writes = serial_writes(&rig);
        let error = rig
            .gateway
            .start_calibration(
                native::blocked_launch(&rig.dir),
                FrlgRunHooks {
                    initialization: init::unknown_screen_fixture(&rig.dir),
                },
                ticket,
            )
            .unwrap_err();
        assert_eq!(serde_json::to_value(&error).unwrap()["code"], "STOPPED");
        assert_eq!(serial_writes(&rig), writes, "{:?}", rig.trail());
        assert!(!rig.gateway.controller.output().input_locked());
        assert_eq!(rig.gateway.frlg_busy(), None);
        rig.gateway
            .request("scripts.run", json!({"path": "p.ecs", "text": "A 30\n"}))
            .unwrap();
        rig.wait_idle();
        assert_eq!(rig.presses(), 1);
    }

    /// FR-27：准备期间断开、重连伊机控（连接代变化）或关窗排空，交接都被拒绝，零按键。
    #[test]
    fn fr27_controller_change_or_shutdown_during_preparation_never_starts() {
        for command in [
            "devices.reconnectEasyCon",
            "devices.disconnectEasyCon",
            "shutdown",
        ] {
            let rig = Rig::new("fr27-gen", Some(None));
            let ticket = rig.gateway.admit_checked().unwrap();
            let shutdown = if command == "shutdown" {
                let gateway = rig.gateway.clone();
                let handle = std::thread::spawn(move || gateway.shutdown_drain());
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while !rig.gateway.closing() {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(5));
                }
                Some(handle)
            } else {
                rig.gateway
                    .request(command, json!({"port": crate::VIRTUAL_EASYCON_PORT}))
                    .unwrap();
                None
            };
            let error = rig
                .gateway
                .start_calibration(
                    native::blocked_launch(&rig.dir),
                    FrlgRunHooks {
                        initialization: init::unknown_screen_fixture(&rig.dir),
                    },
                    ticket,
                )
                .unwrap_err();
            let code = serde_json::to_value(&error).unwrap()["code"].clone();
            assert!(
                code == "STOPPED" || code == "CONTROLLER_LOST",
                "{command}: {code}"
            );
            if let Some(handle) = shutdown {
                // 凭据交还后排空能在预算内结束（排空后日志查询关闭，串口由排空自己归中）。
                handle.join().unwrap().unwrap();
                assert!(!rig.gateway.controller.output().input_locked());
            } else {
                assert_eq!(rig.presses(), 0, "{command}: {:?}", rig.trail());
            }
        }
        // 连接代不同但未经取消（例如重连事件尚未传到）时，复核本身也拒绝。
        let rig = Rig::new("fr27-check", Some(None));
        let mut ticket = rig.gateway.admit_checked().unwrap();
        ticket.controller_generation += 1;
        let error = rig
            .gateway
            .start_calibration(
                native::blocked_launch(&rig.dir),
                FrlgRunHooks {
                    initialization: init::unknown_screen_fixture(&rig.dir),
                },
                ticket,
            )
            .unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "CONTROLLER_LOST"
        );
        assert_eq!(rig.presses(), 0);
    }

    /// AUT.2：`frlg.run` 受理即流程开始。伊机控未连接时直接拒绝、不登记不准备；
    /// 已连接时受理后立刻预留手柄，准备失败（如目标帧低于下界）也随凭据撤销预留，
    /// 之后手动通道可以重新启用，全程零游戏键。
    #[test]
    fn frlg_run_locks_the_controller_from_admission_and_releases_it_on_any_failure() {
        let rig = Rig::new("lock-admission", Some(None));
        let mut low_adv = rig.native_cmd();
        low_adv["request"]["minAdvances"] = json!(0);
        low_adv["request"]["directAdvances"] = json!(19);
        // 1. 未连接伊机控：受理前拒绝，不登记准备态。
        rig.gateway
            .request("devices.disconnectEasyCon", json!({}))
            .unwrap();
        let error = rig
            .gateway
            .request("frlg.run", low_adv.clone())
            .unwrap_err();
        assert!(error.to_string().contains("请先连接伊机控"), "{error:?}");
        assert_eq!(rig.gateway.frlg_busy(), None);
        // 2. 已连接：准备期间手柄已被预留；准备失败后预留随凭据撤销。
        rig.gateway
            .request(
                "devices.connectEasyCon",
                json!({"port": crate::VIRTUAL_EASYCON_PORT}),
            )
            .unwrap();
        let locked = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&locked);
        *rig.gateway.frlg.read_package_hook.lock().unwrap() =
            Some(Box::new(move |gateway: &CoreGateway| {
                let output = gateway.controller.output();
                *seen.lock().unwrap() = Some(output.automation_reserved && output.input_locked());
            }));
        let error = rig.gateway.request("frlg.run", low_adv).unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "PROJECT_FAILED"
        );
        assert_eq!(*locked.lock().unwrap(), Some(true), "准备期间应已预留手柄");
        let output = rig.gateway.controller.output();
        assert!(!output.automation_reserved && !output.input_locked());
        assert_eq!(rig.gateway.frlg_busy(), None);
        rig.gateway
            .controller
            .manual_channel()
            .set_state(controller_port::ManualChannelState::Enabled)
            .unwrap();
        assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
    }

    /// FR-30：识图阻塞时停止，放行后立即中断：画面本可授权 HOME，但不再发出，
    /// 并按停止（idle）收尾而非报错。
    #[test]
    fn fr30_stop_during_blocked_recognition_withholds_the_pending_home() {
        let stage = Stage::new("fr30-match");
        stage.play(|_, _| false);
        let rig = &stage.rig;
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
            let _ = seen_tx.send(());
            let _ = go_rx.recv();
        }));
        stage.start();
        seen_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        go_tx.send(()).unwrap();
        let state = rig.wait_idle();
        assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
        // 停止不是错误。
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
    }

    /// FR-30：同一视频代改成 1280×720 时，开场观察器与原生初始化都按视频问题停止并登记，
    /// 不在错位像素上继续识别。
    #[test]
    fn fr30_same_generation_resolution_change_stops_ocr_and_labels() {
        let rig = Rig::new("fr30-720", Some(Some((1280, 720))));
        let video_generation = rig.gateway.frames.generation();
        let hub = rig.gateway.frames.as_ref();
        // 同一视频代里的画面是 720p（WGC 同代改分辨率时的情形）。
        assert!(check_video(hub, video_generation).is_err());
        let cancel = arbiter::CancelSource::new().token();
        let lost = std::cell::RefCell::new(Vec::new());
        let guard = || {
            check_video(hub, video_generation).map_err(|reason| {
                lost.borrow_mut().push(reason.clone());
                AdapterError {
                    code: "VIDEO_UNAVAILABLE".into(),
                    message: reason,
                }
            })
        };
        let gate = RunGate::new(&cancel, &guard);
        let observer =
            startup::StartupObserver::new(hub, rig.gateway.clock.as_ref(), video_generation, &gate);
        let error = observer
            .observe_startup(startup::Signal::Title, 500)
            .unwrap_err();
        assert_eq!(error.code, "VIDEO_UNAVAILABLE");
        assert!(lost.borrow()[0].contains("1280×720"));

        // 原生初始化关卡同样拒绝同代 720p 画面。
        let init = init::unknown_screen_fixture(&rig.dir);
        let video = VideoWatch::default();
        let mut sink = init::Offline;
        let error = init
            .run(&rig.gateway, video_generation, &gate, &video, &mut sink)
            .unwrap_err();
        assert!(error.message.contains("1280×720"), "{error:?}");
    }

    /// FR-33：没有 planId 的非直接指定请求不跑不可取消的完整搜索，立即拒绝。
    #[test]
    fn requests_without_a_plan_id_must_use_direct_mode() {
        let rig = Rig::new("fr33", None);
        let command = |direct: bool| {
            json!({
                "request": {
                    "game": "fr_nx2", "sid": 38448, "method": "All Wild Methods",
                    "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                    "shiny": "Any", "minAdvances": 0, "maxAdvances": 2000,
                    "directMode": direct, "directSeed": "7422", "directAdvances": 25296,
                },
                "options": {},
            })
        };
        let started = std::time::Instant::now();
        let eligibility = rig
            .gateway
            .request("frlg.eligibility", command(false))
            .unwrap();
        assert_eq!(eligibility["canRun"], false);
        assert_eq!(eligibility["code"], "INVALID_REQUEST");
        let error = rig.gateway.request("frlg.run", command(false)).unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "INVALID_REQUEST"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "不应先跑完整搜索"
        );
        // 直接指定模式照常通过方案与原生资格检查。
        let eligibility = rig
            .gateway
            .request("frlg.eligibility", command(true))
            .unwrap();
        assert_eq!(eligibility["canRun"], true, "{eligibility}");
    }

    /// FR-15：宿主 Esc（按运行编号停止）取消发起时的火红叶绿原生运行：
    /// 阻塞识图后不再发键；准备中的请求不再启动；运行中立即停机归中。
    /// 旧会话的停止不影响随后的新运行。
    #[test]
    fn emergency_stop_cancels_the_frlg_run_it_finds() {
        // 1. 阻塞识图：画面本可授权 HOME，放行后不发键、以 idle 收尾；同一网关下一次运行不受旧停止影响。
        let stage = Stage::new("esc-match");
        stage.play(|_, _| false);
        let rig = &stage.rig;
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() = Some(Box::new(move |_| {
            let _ = seen_tx.send(());
            let _ = go_rx.recv();
        }));
        stage.start();
        seen_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        rig.gateway.press_esc();
        go_tx.send(()).unwrap();
        let state = rig.wait_idle();
        assert_eq!(state["status"], "idle", "{state}");
        assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
        rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();

        // 2. 准备中：紧停之后交接被拒绝，零按键；准备登记撤销后可以重新开始。
        let rig = Rig::new("esc-prepare", Some(None));
        let ticket = rig.gateway.admit_checked().unwrap();
        rig.gateway.press_esc();
        let error = rig
            .gateway
            .start_calibration(
                native::blocked_launch(&rig.dir),
                FrlgRunHooks {
                    initialization: init::unknown_screen_fixture(&rig.dir),
                },
                ticket,
            )
            .unwrap_err();
        assert_eq!(serde_json::to_value(&error).unwrap()["code"], "STOPPED");
        assert_eq!(rig.presses(), 0);
        rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();

        // 3. 运行中：按住 HOME 期间紧停，立即归中并以无错的 idle 收尾，不再按下一键。
        let stage = Stage::new("esc-run");
        let fired = stage.play_with_fault_while_held("emergency_stop");
        stage.start();
        let state = stage.rig.wait_idle();
        assert!(fired.load(Ordering::Acquire), "紧停须在按住期间到达");
        stage.assert_only_home("emergency_stop");
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
    }

    /// FR-16：原生运行目录已写好、`frlg.run` 尚未返回时停止或换源：零按键、回收未启动的目录，
    /// 之后的新请求仍可启动。
    #[test]
    fn stop_or_new_video_during_preparation_never_starts_the_run() {
        let projects = |rig: &Rig| {
            fs::read_dir(rig.dir.join("frlg").join("native-runs"))
                .map(|entries| entries.count())
                .unwrap_or(0)
        };
        for (command, code) in [
            ("scripts.stop", "STOPPED"),
            ("devices.reconnectVideo", "VIDEO_UNAVAILABLE"),
        ] {
            let rig = Rig::new("prepare", Some(None));
            let observed = std::sync::Arc::new(std::sync::Mutex::new(false));
            let seen = observed.clone();
            *rig.gateway.frlg.prepared_hook.lock().unwrap() =
                Some(Box::new(move |gateway: &CoreGateway| {
                    let payload = if command == "devices.reconnectVideo" {
                        json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID})
                    } else {
                        json!({})
                    };
                    gateway.request(command, payload).unwrap();
                    *seen.lock().unwrap() = true;
                }));
            let error = rig
                .gateway
                .request("frlg.run", rig.native_cmd())
                .unwrap_err();
            assert!(*observed.lock().unwrap(), "{command}");
            assert_eq!(
                serde_json::to_value(&error).unwrap()["code"],
                code,
                "{command}"
            );
            assert_eq!(rig.presses(), 0, "{command}: {:?}", rig.trail());
            assert_eq!(projects(&rig), 0, "{command}：未启动的目录应回收");
            assert!(!rig.gateway.script_active());
            // 换源后等新一代出画面，再发起新请求。
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while rig
                .gateway
                .frames
                .latest_meta(rig.gateway.frames.generation())
                .is_err()
            {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
            rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
            assert_eq!(projects(&rig), 1, "{command}");
            rig.gateway.request("scripts.stop", json!({})).unwrap();
            rig.wait_idle();
        }
    }

    /// FR-46：受理后预留前（接管）、准备、交接三个阶段分别执行停止、紧停、换视频、换伊机控：
    /// 准备态从受理起就已登记（`app.activity.busy=true`），准备与交接时手柄已被预留（AUT.2），
    /// 停止或换代后零游戏键、不留目录并释放预留，下一次独立请求仍可正常启动。
    #[test]
    fn fr46_stop_or_device_change_in_every_preparation_stage_never_starts() {
        let projects = |rig: &Rig| {
            fs::read_dir(rig.dir.join("frlg").join("native-runs"))
                .map(|entries| entries.count())
                .unwrap_or(0)
        };
        let wait_video = |rig: &Rig| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while rig
                .gateway
                .frames
                .latest_meta(rig.gateway.frames.generation())
                .is_err()
            {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        for stage in ["prepare", "takeover", "prepared"] {
            for (action, code) in [
                ("scripts.stop", "STOPPED"),
                ("emergency_stop", "STOPPED"),
                ("devices.reconnectVideo", "VIDEO_UNAVAILABLE"),
                ("devices.reconnectEasyCon", "CONTROLLER_LOST"),
            ] {
                let rig = Rig::new("fr46", Some(None));
                let seen = std::sync::Arc::new(std::sync::Mutex::new(false));
                let mark = seen.clone();
                let hook: PreparedHook = Box::new(move |gateway: &CoreGateway| {
                    let activity = gateway.request("app.activity", json!({})).unwrap();
                    assert_eq!(activity["busy"], true, "{stage}/{action}: {activity}");
                    assert_eq!(gateway.frlg_busy(), Some("preparing"), "{stage}/{action}");
                    if stage != "takeover" {
                        // AUT.2：受理即流程开始，准备与交接前手柄都已被本次运行独占，
                        // 手动通道不能重新启用。
                        let output = gateway.controller.output();
                        assert!(
                            output.automation_reserved && output.input_locked(),
                            "{stage}/{action}"
                        );
                        assert!(
                            gateway
                                .controller
                                .manual_channel()
                                .set_state(controller_port::ManualChannelState::Enabled)
                                .is_err(),
                            "{stage}/{action}"
                        );
                    }
                    match action {
                        "emergency_stop" => gateway.press_esc(),
                        "devices.reconnectVideo" => {
                            gateway
                                .request(
                                    action,
                                    json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID}),
                                )
                                .unwrap();
                        }
                        "devices.reconnectEasyCon" => {
                            gateway
                                .request(action, json!({"port": crate::VIRTUAL_EASYCON_PORT}))
                                .unwrap();
                        }
                        _ => {
                            gateway.request(action, json!({})).unwrap();
                        }
                    }
                    *mark.lock().unwrap() = true;
                });
                match stage {
                    "prepare" => *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(hook),
                    "takeover" => *rig.gateway.frlg.takeover_hook.lock().unwrap() = Some(hook),
                    _ => *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(hook),
                }
                let error = rig
                    .gateway
                    .request("frlg.run", rig.native_cmd())
                    .unwrap_err();
                assert!(*seen.lock().unwrap(), "{stage}/{action}");
                assert_eq!(
                    serde_json::to_value(&error).unwrap()["code"],
                    code,
                    "{stage}/{action}"
                );
                assert_eq!(rig.presses(), 0, "{stage}/{action}: {:?}", rig.trail());
                assert_eq!(projects(&rig), 0, "{stage}/{action}");
                assert_eq!(rig.gateway.frlg_busy(), None, "{stage}/{action}");
                assert!(
                    !rig.gateway.controller.output().input_locked(),
                    "{stage}/{action}"
                );
                wait_video(&rig);
                rig.gateway.request("frlg.run", rig.native_cmd()).unwrap();
                assert_eq!(projects(&rig), 1, "{stage}/{action}");
                rig.gateway.request("scripts.stop", json!({})).unwrap();
                rig.wait_idle();
            }
        }
    }

    /// FR-50：方法 14 全透明模板（空遮罩）、越界区域与过大模板在原生识图校验时拒绝并指出标签；
    /// 仅含一个 alpha=1 的像素通过边界检查；内置全部方法 14 标签均满足非空遮罩与区域约束。
    #[test]
    fn fr50_empty_alpha_mask_is_rejected_and_single_opaque_pixel_is_accepted() {
        let make_label = |name: &str, method: i32, area: [i32; 4]| ecs_assets::ImageLabel {
            name: name.into(),
            search_method: method,
            image_base64: String::new(),
            range_x: area[0],
            range_y: area[1],
            range_width: area[2],
            range_height: area[3],
            target_x: area[0],
            target_y: area[1],
            target_width: area[2],
            target_height: area[3],
            extra: Default::default(),
        };
        let encode = |bytes: [u8; 64]| -> Vec<u8> {
            let image = vision_ops::pixel::RgbaImage::new(4, 4, bytes.to_vec()).unwrap();
            vision_ops::pixel::encode_png(&image).unwrap()
        };
        let empty = [0u8; 64];
        let mut one = [0u8; 64];
        one[3] = 1;
        let label = make_label("042_大嘴蝠_闪", 14, [0, 0, 4, 4]);

        // 反例 1：全透明模板必须拒绝并指出标签名与原因。
        let err = check_label_bytes("042_大嘴蝠_闪", &label, Some(&encode(empty))).unwrap_err();
        assert!(
            err.contains("042_大嘴蝠_闪") && err.contains("不透明像素"),
            "{err}"
        );
        // 边界：仅 1 个 alpha=1 的像素视为有效模板。
        assert!(check_label_bytes("042_大嘴蝠_闪", &label, Some(&encode(one))).is_ok());

        // 反例 2：模板大于搜索范围、区域超出 1920×1080 画面均拒绝。
        let too_small = make_label("042_大嘴蝠_闪", 14, [0, 0, 3, 4]);
        let err = check_label_bytes("042_大嘴蝠_闪", &too_small, Some(&encode(one))).unwrap_err();
        assert!(err.contains("模板大于搜索范围"), "{err}");
        let out_of_bounds = make_label("042_大嘴蝠_闪", 14, [1917, 0, 4, 4]);
        assert!(check_label_bytes("042_大嘴蝠_闪", &out_of_bounds, Some(&encode(one))).is_err());

        // 全部内置方法 14 标签均通过同一区域与不透明像素校验。
        let mut checked = 0usize;
        for item in frlg_automation::builtin_images::builtin_labels() {
            if item.method != 14 {
                continue;
            }
            let lbl = make_label(item.name, item.method, item.area);
            let tpl = check_label_bytes(item.name, &lbl, Some(item.bytes))
                .unwrap_or_else(|e| panic!("内置标签 {} 校验失败：{e}", item.name))
                .expect("方法 14 应返回图像模板");
            assert!(vision_ops::image_label::has_opaque_mask_pixel(&tpl));
            checked += 1;
        }
        assert_eq!(checked, 276);
    }

    /// 存档列表整体替换并去除首尾空白；无效列表整次拒绝、原件不变；其他设置字段不受影响。
    #[test]
    fn frlg_saves_replace_whole_list_and_reject_invalid_without_writing() {
        let rig = Rig::new("frlg-saves", None);
        let save = |settings: Value| {
            rig.gateway
                .request("frlg.saveSettings", json!({"settings": settings}))
        };
        let entry = |id: &str, name: &str, game: &str| json!({"id": id, "name": name, "game": game, "tid": 12345, "sid": 54321});
        save(json!({"options": {"recordShinyVideo": true}})).unwrap();
        save(json!({"saves": {"active": " b ", "saves": [entry("a", " 火红 ", "fr_nx"), entry(" b", "叶绿日版", "lg_jpn_nx2")]}})).unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["recordShinyVideo"], true);
        assert_eq!(saved["saves"]["active"], "b");
        assert_eq!(saved["saves"]["saves"][0]["name"], "火红");
        assert_eq!(saved["saves"]["saves"][1]["id"], "b");
        assert_eq!(saved["saves"]["saves"][1]["game"], "lg_jpn_nx2");
        // 整体替换：只剩一个存档。
        save(json!({"saves": {"active": "a", "saves": [entry("a", "火红", "fr_nx")]}})).unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["saves"]["saves"].as_array().unwrap().len(), 1);

        let long = "长".repeat(SAVE_NAME_MAX + 1);
        let invalid = [
            json!({"active": "a", "saves": []}),
            json!({"active": "a", "saves": (0..=SAVE_LIMIT).map(|i| entry(&i.to_string(), "x", "fr_nx")).collect::<Vec<_>>()}),
            json!({"active": "x", "saves": [entry("a", "火红", "fr_nx")]}),
            json!({"active": "a", "saves": [entry("a", "火红", "emerald")]}),
            json!({"active": "a", "saves": [entry("a", "  ", "fr_nx")]}),
            json!({"active": "a", "saves": [entry("a", &long, "fr_nx")]}),
            json!({"active": "a", "saves": [entry("a", "1", "fr_nx"), entry(" a ", "2", "lg_nx")]}),
            json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 65536, "sid": 0}]}),
            json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 1.5, "sid": 0}]}),
            json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 1}]}),
            json!({"active": "a", "saves": [{"id": "a", "name": "火红", "game": "fr_nx", "tid": 1, "sid": 2, "extra": 1}]}),
            json!({"active": "a", "saves": [["a", "火红", "fr_nx", 1, 2]]}),
            json!({"active": "a", "saves": [entry("a", "火红", "fr_nx")], "extra": 1}),
            json!({"saves": [entry("a", "火红", "fr_nx")]}),
            json!([1]),
            Value::Null,
        ];
        for bad in invalid {
            let error = save(json!({"saves": bad.clone(), "options": {"recordShinyVideo": false}}))
                .unwrap_err();
            assert_eq!(error.code.as_deref(), Some("INVALID_PAYLOAD"), "{bad}");
            let after = rig.gateway.request("frlg.settings", json!({})).unwrap();
            assert_eq!(
                after["saves"]["saves"].as_array().unwrap().len(),
                1,
                "{bad}"
            );
            assert_eq!(after["options"]["recordShinyVideo"], true, "{bad}");
        }
    }

    /// 磁盘原件中存档条目的未知字段（更新版本写入）不妨碍读取，也不会因保存其他字段而丢失（CFG.4）。
    #[test]
    fn frlg_saves_on_disk_tolerate_unknown_entry_fields() {
        let rig = Rig::new("frlg-saves-disk", None);
        let path = rig.dir.join("frlg").join("settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            json!({"saves": {"active": "a", "future": 1, "saves": [
                {"id": "a", "name": "火红", "game": "fr_nx", "tid": 1, "sid": 2, "color": "red"}
            ]}})
            .to_string(),
        )
        .unwrap();
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"recordShinyVideo": true}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["saves"]["saves"][0]["color"], "red");
        assert_eq!(saved["saves"]["future"], 1);
        assert_eq!(saved["options"]["recordShinyVideo"], true);
    }

    /// FR-52：更新 options 中保留字段时保留原件里的未知扩展与历史脚本字段；相邻字段互不覆盖。
    #[test]
    fn fr52_nested_options_merge_preserves_unknown_fields_and_honors_explicit_null() {
        let rig = Rig::new("fr52", None);
        let path = rig.dir.join("frlg").join("settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            json!({
                "options": {
                    "recordShinyVideo": false,
                    "debugLogOutput": 1,
                    "future": {"keep": 1},
                    "reverseExpansion": {
                        "layers": 1,
                        "seedTolerances": [1, 2, 3],
                        "frameHalfWidths": [4, 5, 6],
                        "future": true
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        // 更新保留选项 -> 未知扩展与历史字段原样保留。
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"recordShinyVideo": true}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["recordShinyVideo"], true);
        assert_eq!(saved["options"]["debugLogOutput"], 1);
        assert_eq!(saved["options"]["reverseExpansion"]["layers"], 1);
        assert_eq!(saved["options"]["reverseExpansion"]["future"], true);
        assert_eq!(saved["options"]["future"], json!({"keep": 1}));
        // 更新相邻选项 -> 其余字段与扩展都不受影响。
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"mysteryGiftEnabled": true}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["recordShinyVideo"], true);
        assert_eq!(saved["options"]["mysteryGiftEnabled"], true);
        assert_eq!(saved["options"]["future"], json!({"keep": 1}));
    }

    /// FR-59：编辑器 `scripts.run` 与热改 `scripts.resume` 在接管或生效前拒绝未绑定的宿主能力，零游戏按键。
    #[test]
    fn fr59_unbound_external_capabilities_are_rejected_before_first_key() {
        // 1. 编辑器脚本拒绝 OCR，零按键。
        let rig = Rig::new("fr59-editor", None);
        let error = rig
            .gateway
            .request(
                "scripts.run",
                json!({"path": "ocr.ecs", "text": "A 30\n$s = OCR(0,0,1,1,'eng')\nB 30\n"}),
            )
            .unwrap_err();
        let wire = serde_json::to_value(&error).unwrap();
        assert!(
            wire["message"].as_str().unwrap().contains("ocr.ecs:2")
                && wire["message"].as_str().unwrap().contains("OCR"),
            "{wire}"
        );
        assert_eq!(rig.presses(), 0);
        // 2. 热编辑恢复拒绝引入 OCR，原运行保持不变。
        rig.gateway
            .request(
                "scripts.run",
                json!({"path": "edit.ecs", "text": "WAIT 5000\n"}),
            )
            .unwrap();
        rig.gateway.request("scripts.pause", json!({})).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while rig.gateway.script_snapshot_event()["state"]["status"] != "paused" {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let resumed = rig
            .gateway
            .request(
                "scripts.resume",
                json!({"text": "WAIT 5000\n$s = OCR(0,0,1,1,'eng')\n"}),
            )
            .unwrap();
        assert_eq!(resumed["ok"], false, "{resumed}");
        assert!(
            resumed["reason"].as_str().unwrap().contains("OCR"),
            "{resumed}"
        );
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
    }

    /// FR-60：磁盘旧设置残留 `japaneseStarter: true` 等历史脚本字段时，保存保留选项不被合并值锁死；
    /// 玩家显式提交已移除字段仍会被拒绝，未知扩展字段保留。
    #[test]
    fn fr60_legacy_japanese_starter_does_not_block_unrelated_saves() {
        let rig = Rig::new("fr60", None);
        let path = rig.dir.join("frlg").join("settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            json!({
                "options": {
                    "nxModel": 2,
                    "japaneseStarter": true,
                    "falseSwipe": false,
                    "recordShinyVideo": false,
                    "future": {"keep": 1}
                }
            })
            .to_string(),
        )
        .unwrap();
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"recordShinyVideo": true}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["recordShinyVideo"], true);
        assert_eq!(saved["options"]["future"], json!({"keep": 1}));
        // 客户端主动提交已移除字段仍被拒绝。
        let err = rig
            .gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"japaneseStarter": true}}}),
            )
            .unwrap_err();
        assert_eq!(
            serde_json::to_value(&err).unwrap()["code"],
            "INVALID_PAYLOAD"
        );
    }

    /// FR-63：宿主原子停止槽与按运行号取消在交接前后均生效；两种交错都返回 STOPPED、零游戏键，
    /// 上轮迟到的取消不会误杀新一轮，且随后新一轮可正常启动。
    #[test]
    fn fr63_bound_stop_request_cancels_current_run_across_reservation_and_spares_next_run() {
        use std::sync::atomic::AtomicU64;
        struct StopSlotHost {
            inner: crate::HeadlessHostPorts,
            stop_run: Arc<AtomicU64>,
        }
        impl crate::GatewayHostPorts for StopSlotHost {
            fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
                self.inner.write_clipboard(text)
            }
            fn save_path(&self, suggested_name: &str) -> Result<Option<PathBuf>, GatewayError> {
                self.inner.save_path(suggested_name)
            }
            fn toast(&self, event: &notifier::TerminalEvent) -> Result<(), GatewayError> {
                self.inner.toast(event)
            }
            fn secret_cipher(&self) -> Arc<dyn notifier::SecretCipher> {
                self.inner.secret_cipher()
            }
            fn stop_requested(&self, run: u64) -> bool {
                run != 0 && self.stop_run.load(Ordering::Acquire) == run
            }
        }

        let stop_run = Arc::new(AtomicU64::new(0));
        let slot_for_host = Arc::clone(&stop_run);
        let rig = Rig::with("fr63", Some(None), move |opts| {
            opts.host = Arc::new(StopSlotHost {
                inner: crate::HeadlessHostPorts::default(),
                stop_run: slot_for_host,
            });
        });
        let cmd = rig.native_cmd();

        // 1. 交错 A：准备期（手柄已预留、尚未交接）收到绑定本次运行的 Esc 停止请求 -> STOPPED、零按键。
        let slot_a = Arc::clone(&stop_run);
        let captured_run1 = Arc::new(AtomicU64::new(0));
        let cap1 = Arc::clone(&captured_run1);
        *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let run = gw.stoppable_run().expect("准备期应暴露运行编号");
            cap1.store(run, Ordering::Release);
            slot_a.store(run, Ordering::Release);
            gw.stop_run(run);
        }));
        let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
        assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
        assert_eq!(rig.presses(), 0);
        assert!(rig.gateway.stoppable_run().is_none());

        // 2. 交错 B：手柄已预留、交接前分发尚未出队，仅宿主原子槽已置位本次运行 -> STOPPED、零按键。
        let slot_b = Arc::clone(&stop_run);
        let cap1_check = Arc::clone(&captured_run1);
        *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let run = gw.stoppable_run().expect("已预留阶段仍保留同运行编号");
            assert!(run > cap1_check.load(Ordering::Acquire));
            slot_b.store(run, Ordering::Release);
        }));
        let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
        assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
        assert_eq!(rig.presses(), 0);

        // 3. 随后新一轮启动期间收到上轮编号的迟到 stop_run(run1) -> 不受影响、正常启动。
        let stale_run = captured_run1.load(Ordering::Acquire);
        *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let current = gw.stoppable_run().expect("新一轮应有更大运行编号");
            assert!(current > stale_run);
            gw.stop_run(stale_run);
        }));
        let started = rig.gateway.request("frlg.run", cmd).unwrap();
        assert!(started["project"].as_str().is_some());
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
    }

    /// FR-63（R.4、AUT.1/2）：补测两个靠后检查点——
    /// 1) 最后一次 `PreparingRun::check` 返回未停止后、取得动作租约并发布运行态前置位同轮宿主停止槽，
    ///    `frlg.run` 必须释放租约与预留并返回 `STOPPED`，零游戏键且下一轮可正常启动；
    /// 2) 首键写出前的最后一次关卡复核才读到同轮宿主停止槽，必须拦截、零游戏键并安全归中；
    ///    停止槽只残留旧轮编号时首键照常发出。
    #[test]
    fn fr63_late_host_stop_between_check_acquire_and_first_key_guard_sends_zero_keys() {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        struct LateStopHost {
            inner: crate::HeadlessHostPorts,
            stop_run: Arc<AtomicU64>,
            /// 大于 0 时倒数 `stop_requested` 调用次数；减到 0 的那一次返回 false 并立刻置位同轮停止槽，
            /// 精确固定「最后一次 `PreparingRun::check` 读到未停止之后、取得动作租约之前」的顺序。
            arm_after_check_countdown: Arc<AtomicUsize>,
        }
        impl crate::GatewayHostPorts for LateStopHost {
            fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
                self.inner.write_clipboard(text)
            }
            fn save_path(&self, suggested_name: &str) -> Result<Option<PathBuf>, GatewayError> {
                self.inner.save_path(suggested_name)
            }
            fn toast(&self, event: &notifier::TerminalEvent) -> Result<(), GatewayError> {
                self.inner.toast(event)
            }
            fn secret_cipher(&self) -> Arc<dyn notifier::SecretCipher> {
                self.inner.secret_cipher()
            }
            fn stop_requested(&self, run: u64) -> bool {
                if run != 0 && self.stop_run.load(Ordering::Acquire) == run {
                    return true;
                }
                if run != 0 {
                    let prev = self.arm_after_check_countdown.fetch_update(
                        Ordering::AcqRel,
                        Ordering::Acquire,
                        |n| n.checked_sub(1),
                    );
                    if prev == Ok(1) {
                        self.stop_run.store(run, Ordering::Release);
                    }
                }
                false
            }
        }

        let stop_run = Arc::new(AtomicU64::new(0));
        let countdown = Arc::new(AtomicUsize::new(0));
        let host = Arc::new(LateStopHost {
            inner: crate::HeadlessHostPorts::default(),
            stop_run: Arc::clone(&stop_run),
            arm_after_check_countdown: Arc::clone(&countdown),
        });
        let rig = Rig::with("fr63-late", Some(None), move |opts| {
            opts.host = host;
        });
        let cmd = rig.native_cmd();

        // 检查点 1：prepared_hook 之后有两次 PreparingRun::check（run_calibration 与 start 取租约前），
        // 在第 2 次读到 false 后、取得动作租约前置位同轮停止槽，必须返回 STOPPED、零按键且释放预留。
        let cd1 = Arc::clone(&countdown);
        *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |_| {
            cd1.store(2, Ordering::Release);
        }));
        let err = rig.gateway.request("frlg.run", cmd).unwrap_err();
        assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
        assert_eq!(
            rig.presses(),
            0,
            "检查点 1 不得发出游戏键: {:?}",
            rig.trail()
        );
        assert!(rig.gateway.stoppable_run().is_none());
        assert!(!rig.gateway.controller.output().automation_reserved);
        assert!(!rig.gateway.controller.output().lease_active);
        assert!(stop_run.load(Ordering::Acquire) > 0);

        // 检查点 2：先完整跑到按住首键，数出此前共有几次关卡复核。画面和时钟只随复核推进，
        // 同一现场重跑的次数相同，因此可以让停止恰好在首键前的最后一次复核到达。
        let stage = Stage::new("fr63-first-key");
        let before_key = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&before_key);
        let mut pressed = false;
        stage.play(move |_, moment| {
            // 按住首键后由宿主停止槽结束本轮，计数到此为止。
            pressed |= moment.held;
            if !pressed {
                counter.fetch_add(1, Ordering::AcqRel);
            }
            pressed
        });
        stage.start();
        assert_eq!(stage.rig.wait_idle()["status"], "idle");
        stage.assert_only_home("计数轮");
        let last_check = before_key.load(Ordering::Acquire);

        let stopped = Arc::new(AtomicU64::new(0));
        let (slot, checks) = (Arc::clone(&stopped), AtomicUsize::new(0));
        stage.play(move |_, moment| {
            if checks.fetch_add(1, Ordering::AcqRel) + 1 == last_check {
                slot.store(moment.run, Ordering::Release);
            }
            slot.load(Ordering::Acquire) == moment.run
        });
        stage.start();
        let state = stage.rig.wait_idle();
        assert!(stopped.load(Ordering::Acquire) > 0, "停止应在首键前到达");
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
        assert!(stage.keys().is_empty(), "{:?}", stage.keys());
        // 只有计数轮的那一次 HOME。
        assert_eq!(stage.rig.presses(), 1, "{:?}", stage.rig.trail());

        // 对照：停止槽残留旧轮编号，新一轮照常发出首键。
        let stale = Arc::clone(&stopped);
        stage.play(move |gateway, moment| {
            assert_ne!(stale.load(Ordering::Acquire), moment.run);
            if moment.held {
                inject(gateway, "scripts.stop");
            }
            stale.load(Ordering::Acquire) == moment.run
        });
        stage.start();
        stage.rig.wait_idle();
        assert_eq!(stage.keys(), [controller_port::SwitchButton::Home]);
    }
}
