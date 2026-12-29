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
mod rounds;
mod run;
mod settings;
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
    /// 测试用：准备期与运行期每次复核停止之前在流程自己的线程上调用，参数是运行编号。
    #[cfg(test)]
    check_probe: Mutex<Option<CheckProbe>>,
}

#[cfg(test)]
type CheckProbe = Box<dyn FnMut(u64) + Send>;

#[cfg(test)]
impl FrlgState {
    fn on_check(&self, run: u64) {
        if let Some(probe) = self.check_probe.lock().unwrap().as_mut() {
            probe(run);
        }
    }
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
    /// 测试用：每次复核停止之前调用。
    #[cfg(test)]
    on_check: Option<&'a dyn Fn()>,
    interrupted: std::cell::Cell<bool>,
    trace: Option<diagnostics::Trace>,
    outcome: Outcome,
    /// 选定的声音来源，没有选时只用画面判闪。
    sound: Option<sound::Sound>,
    /// 写进轮次记录的内容。没有时不写。
    rounds: Option<rounds::Rounds>,
}

/// 流程写下的最近一句状态，正常结束时说明停在哪里（出闪、已对齐或无需调整）。
///
/// SPEC-FRLG：判出闪光之后结论不再改变，收尾只能用 [`append`](Self::append) 追加说明。
#[derive(Default)]
struct Outcome {
    text: std::cell::RefCell<Option<String>>,
    /// 本轮结果已写盘。其后只有“结果已写入”之类的收尾说明，不能盖掉结论。
    settled: std::cell::Cell<bool>,
    /// 已经判出闪光，只由 [`conclude`](Self::conclude) 写入。
    shiny: std::cell::Cell<bool>,
}

impl Outcome {
    fn note(&self, text: &str) {
        // SPEC-FRLG：喂糖后判出闪光的一轮还会写反查的说明，不能盖掉“检测到闪光”。
        if !self.settled.get() && !self.shiny.get() {
            self.text.replace(Some(text.to_owned()));
        }
    }

    // SPEC-FRLG：判出闪光是最后的结论。本轮结果已写盘之后才看到出闪标志时，同样换成这一句。
    fn conclude(&self, text: &str) {
        self.text.replace(Some(text.to_owned()));
        self.shiny.set(true);
    }

    fn append(&self, note: &str) {
        let mut text = self.text.borrow_mut();
        let text = text.get_or_insert_default();
        if !text.is_empty() {
            text.push('，');
        }
        text.push_str(note);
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
            #[cfg(test)]
            on_check: None,
            interrupted: std::cell::Cell::new(false),
            trace: None,
            outcome: Outcome::default(),
            sound: None,
            rounds: None,
        }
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
        #[cfg(test)]
        if let Some(on_check) = self.on_check {
            on_check();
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
mod tests;
