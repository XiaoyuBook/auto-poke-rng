//! 火红叶绿：自动方案、本机图像校准和 2.0 工程生成与运行。
//!
//! 原生校准和连续脚本使用同一交互工具槽。初始化、识图和阶段监督共用该次运行的设备与停止凭据。

mod compute;
mod diagnostics;
mod images;
mod init;
pub(crate) mod native;
mod startup;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use arbiter::CancelToken;
use bdsp_actions::timing::frame_image;
use ecs_runtime::{
    AdapterError, LabelEvaluator, ScriptExternal, ScriptLocation, ScriptValue, compile_bundle,
};
use frlg_automation::{
    package::{
        EXPECTED_SCRIPT_FILE_COUNT, PackageInfo, ScriptCorpus, inspect_package, load_bundle,
        runtime_package_files, script_corpus, snapshot_package,
    },
    precalibration::{Context, FrameScope, MARKER_PREFIX as PRECALIBRATION_PREFIX, Store},
    project::{
        Entry, PlanSummary, ProjectTexts, RunOptions, configure_template, project_texts,
        run_support, write_frozen_project,
    },
    supervisor::StageSupervisor,
};
use frlg_rng::{
    data,
    planner::{
        PlanError, PlanRequest, SUPPORTED_GAMES, search_best_plan, static_categories,
        static_targets,
    },
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use table_and_logs::{LogLevel, LogMessage};
use video_hub::FrameHub;
use vision_ops::{
    ocr::{OcrConstraint, OcrEngine, OcrError, OcrPath},
    pixel::Rect,
};

use crate::{CoreGateway, GatewayError, decode};

/// 火红叶绿流程每次调度执行的字节码上限。2.0 脚本有大段纯计算，逐条调度会被状态发布拖慢；
/// 等待指令仍立即返回，控制消息最多延后这么多条指令。
pub(crate) const POLL_BUDGET: usize = 512;
/// 等待剩余不超过这么多毫秒时改用线程休眠。Windows 的通道和条件变量等待按系统计时器粒度
/// （默认约 15.6 ms）唤醒，标准库的线程休眠使用高精度计时器。
pub(crate) const PRECISE_WAIT_MS: u32 = 16;
/// 保留最近几次生成的运行工程，便于对照日志排查。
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
    /// 测试用：受理登记后预留手柄之前（`takeover_hook`）、首次读包之前、工程写好交接之前各调用一次，
    /// 模拟准备期间的停止、换源与改包。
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
}

#[cfg(test)]
pub(crate) type PreparedHook = Box<dyn FnOnce(&CoreGateway) + Send>;

#[cfg(test)]
pub(crate) type CancelHook = Box<dyn FnOnce(&CancelToken) + Send>;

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

/// 运行原生火红叶绿流程时的附加能力（不含脚本阶段监督和预校准）。
pub(crate) struct FrlgRunHooks {
    pub(crate) initialization: init::Initialization,
}

/// 运行旧版火红叶绿脚本工程时的附加能力。
pub(crate) struct FrlgScriptHooks {
    pub(crate) initialization: Option<init::Initialization>,
    supervision: bool,
    /// 开启“命中后更新预校准”时的记录文件与本次上下文。
    precalibration: Option<Precalibration>,
}

/// 一次运行冻结的预校准保存条件：记录文件、上下文、帧作用域，以及目标出闪也保存时的配置目标（FR-20）。
#[derive(Clone)]
pub(crate) struct Precalibration {
    pub(crate) store: Store,
    pub(crate) context: Context,
    pub(crate) scope: FrameScope,
    pub(crate) target_shiny: Option<u16>,
}

impl FrlgScriptHooks {
    pub(crate) fn session(&self) -> FrlgSession {
        FrlgSession {
            supervisor: StageSupervisor::new(self.supervision),
            precalibration: self.precalibration.clone(),
            marker: None,
            marker_conflict: false,
            first: None,
        }
    }
}

/// 一次运行中观察到的脚本输出：阶段监督与预校准命中标记。
pub(crate) struct FrlgSession {
    supervisor: StageSupervisor,
    precalibration: Option<Precalibration>,
    marker: Option<String>,
    /// 运行中出现过与首条不同的完整命中标记。
    marker_conflict: bool,
    /// 首个登记的停止原因（阶段故障或视频问题），之后不再改变。
    first: Option<FrlgEnd>,
}

/// 一次运行的唯一结束原因。只有 `Completed` 会保存预校准命中。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrlgEnd {
    /// 脚本自然结束，未取消、未出错、无故障。
    Completed,
    /// 阶段监督登记的故障（脚本 FAIL 或阶段超时）。
    Fault(String),
    /// 视频失效或不再是 1920×1080。
    Video(String),
    /// 玩家停止、控制器断开或脚本报错。
    Stopped,
}

impl FrlgSession {
    /// 处理一条脚本输出。返回 `false` 表示已登记故障（脚本 FAIL，或输出时刻当前阶段已超出预算），
    /// 调用方应在这条输出处中断本批指令（FR-17）。故障之后的输出不再记作命中标记。
    pub(crate) fn observe(&mut self, message: &str, now_ms: u64) -> bool {
        self.supervisor.observe(message, now_ms);
        if self.supervisor.faulted() {
            self.fault(now_ms);
            return false;
        }
        // FR-39：只采纳完整的命中标记；前面的调试或截断行不能占位。多条完整标记不一致时不保存。
        if self.precalibration.is_some()
            && message.contains(PRECALIBRATION_PREFIX)
            && frlg_automation::precalibration::parse_marker(message).is_some()
        {
            match &self.marker {
                None => self.marker = Some(message.to_owned()),
                Some(first) if first != message => self.marker_conflict = true,
                Some(_) => {}
            }
        }
        true
    }

    /// 已登记的阶段故障；阶段超时在此登记。
    pub(crate) fn fault(&mut self, now_ms: u64) -> Option<String> {
        let reason = self.supervisor.fault(now_ms)?.to_owned();
        self.first.get_or_insert(FrlgEnd::Fault(reason.clone()));
        Some(reason)
    }

    /// 记录视频问题。只有先于阶段故障发生时才成为结束原因。
    pub(crate) fn video_lost(&mut self, reason: String) {
        self.first.get_or_insert(FrlgEnd::Video(reason));
    }

    /// FR-40：首键复核故障独立于可选的阶段监督，收尾时仍保留首个原因。
    pub(crate) fn initialization_failed(&mut self, reason: String) {
        self.first.get_or_insert(FrlgEnd::Fault(reason));
    }

    /// 唯一结束原因：先登记的阶段故障或视频问题；都没有时看脚本是否正常跑完。
    /// 有故障时即使脚本随后自然结束也不算完成，避免保存失败尝试的命中。
    /// `cancelled`：玩家停止或控制器断开。此时只沿用已登记的故障，不再按收尾时刻补判超时，
    /// 否则停止后的归中耗时会把手动停止误报为阶段超时（FR-40）。
    pub(crate) fn end(&mut self, finished_cleanly: bool, cancelled: bool, now_ms: u64) -> FrlgEnd {
        if !cancelled {
            self.fault(now_ms);
        }
        match &self.first {
            Some(end) => end.clone(),
            None if finished_cleanly => FrlgEnd::Completed,
            None => FrlgEnd::Stopped,
        }
    }

    /// 运行结束后的收尾：故障只在这里报告一次；与原版一样只有正常跑完才保存预校准。
    pub(crate) fn finish(self, gateway: &CoreGateway, end: &FrlgEnd) {
        match end {
            FrlgEnd::Fault(reason) => {
                gateway.publish_frlg_warning(format!("标签故障保护已停止运行：{reason}"))
            }
            FrlgEnd::Video(reason) => {
                gateway.publish_frlg_warning(format!("视频不可用，已停止运行：{reason}"))
            }
            FrlgEnd::Completed | FrlgEnd::Stopped => {}
        }
        let Some(precalibration) = self.precalibration else {
            return;
        };
        if *end != FrlgEnd::Completed {
            return;
        }
        let (level, text) = match self.marker {
            Some(_) if self.marker_conflict => (
                LogLevel::Warn,
                "预校准更新失败，原记录保留：本次运行输出了多条不一致的命中标记".to_owned(),
            ),
            None => (
                LogLevel::Info,
                "没有完整命中记录，预校准未更新。".to_owned(),
            ),
            Some(marker) => match precalibration.store.update_from_output(
                &precalibration.context,
                &precalibration.scope,
                precalibration.target_shiny,
                &marker,
            ) {
                Ok(Some(_)) => (LogLevel::Info, "预校准已更新。".to_owned()),
                Ok(None) => (
                    LogLevel::Info,
                    "没有完整命中记录，预校准未更新。".to_owned(),
                ),
                Err(reason) => (
                    LogLevel::Warn,
                    format!("预校准更新失败，原记录保留：{reason}"),
                ),
            },
        };
        gateway
            .logs
            .publish(LogMessage::new(crate::wall_ms(), level, "frlg", text));
        gateway.sync_logs();
    }
}

/// 火红叶绿脚本包的识图和 OCR 坐标都按 1920×1080 画面编写（原版匹配器把 16:9 输入缩放到这个尺寸）。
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
                        reason: format!("视频采集尺寸变化 {}×{}，火红叶绿脚本只支持 {FRAME_WIDTH}×{FRAME_HEIGHT} 采集",frame.width, frame.height),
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
            "画面为 {}×{}，火红叶绿脚本只支持 {FRAME_WIDTH}×{FRAME_HEIGHT} 采集",
            meta.width, meta.height
        )),
        Err(video_hub::VideoError::NoFrames) => Err("视频还没有画面".into()),
        Err(video_hub::VideoError::FrameExpired | video_hub::VideoError::SourceLost) => {
            Err("视频已断开或换源".into())
        }
        Err(error) => Err(format!("视频不可用：{error}")),
    }
}

/// 火红叶绿运行在每次识图与 OCR 前后的关卡（FR-30）：已停止时立即以错误中断当前这批指令，
/// 否则复核阶段故障与视频（当前代、仍是 1920×1080，失败时登记视频问题）。
pub(crate) struct RunGate<'a> {
    cancel: &'a CancelToken,
    guard: &'a dyn Fn() -> Result<(), AdapterError>,
    host_stop: Option<&'a dyn Fn() -> bool>,
    interrupted: std::cell::Cell<bool>,
    trace: Option<diagnostics::Trace>,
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

    /// 是否因停止而中断过脚本。中断产生的运行错误在收尾时按停止处理。
    pub(crate) fn interrupted(&self) -> bool {
        self.interrupted.get()
    }
}

/// 识图标签求值前后都过 [`RunGate`]：读帧失败时也先复核视频，换源或分辨率改变会被登记。
pub(crate) struct GatedLabels<'a, E> {
    pub(crate) inner: E,
    pub(crate) gate: &'a RunGate<'a>,
}

impl<E: LabelEvaluator> LabelEvaluator for GatedLabels<'_, E> {
    fn evaluate(&mut self, label: &str, location: &ScriptLocation) -> Result<i32, AdapterError> {
        self.gate.pass()?;
        let score = self.inner.evaluate(label, location);
        self.gate.pass()?;
        score
    }
}

/// 原版伊机控 1.6.4a 的 `OCR` 内建函数：按源画面坐标裁剪最新帧并识别文字。
/// 原版用 Tesseract 读取 `frlg_battle`、`FRLG_EN_ALL` 两套英文模型，这里统一用应用的 OCR 引擎，
/// 与归档版做法相同；脚本的候选纠错和标签兜底保持不变。
pub(crate) struct FrlgBuiltins<'a> {
    hub: &'a dyn FrameHub,
    clock: &'a dyn arbiter::Clock,
    video_generation: u64,
    ocr: Option<&'a dyn OcrEngine>,
    gate: &'a RunGate<'a>,
}

impl<'a> FrlgBuiltins<'a> {
    pub(crate) fn new(
        hub: &'a dyn FrameHub,
        clock: &'a dyn arbiter::Clock,
        video_generation: u64,
        ocr: Option<&'a dyn OcrEngine>,
        gate: &'a RunGate<'a>,
    ) -> Self {
        Self {
            hub,
            clock,
            video_generation,
            ocr,
            gate,
        }
    }

    fn ocr_text(&self, args: &[ScriptValue]) -> Result<String, AdapterError> {
        // 与伊机控相同：参数无效时返回固定文字，由脚本自己处理。
        const ARGS_ERROR: &str = "OCR ARGS ERR!";
        const UNSUPPORTED: &str = "OCR NOT SUPPORT";
        let int = |value: &ScriptValue| match value {
            ScriptValue::Int(n) => u32::try_from(*n).ok(),
            _ => None,
        };
        let [x, y, w, h, ScriptValue::Text(_)] = args else {
            return Ok(ARGS_ERROR.into());
        };
        let (Some(x), Some(y), Some(width), Some(height)) = (int(x), int(y), int(w), int(h)) else {
            return Ok(ARGS_ERROR.into());
        };
        if width == 0 || height == 0 {
            return Ok(ARGS_ERROR.into());
        }
        let Some(ocr) = self.ocr else {
            return Ok(UNSUPPORTED.into());
        };
        // FR-30：取帧前后都复核停止与视频；读帧失败多半是视频断开，先让关卡登记原因。
        self.gate.pass()?;
        let frame = match self.hub.latest(self.video_generation) {
            Ok(frame) => frame,
            Err(error) => {
                self.gate.pass()?;
                return Err(AdapterError {
                    code: "OCR_VIDEO".into(),
                    message: error.to_string(),
                });
            }
        };
        // 同一视频代内也可能改成别的分辨率，坐标按 1920×1080 写死，不能在错位的像素上识别。
        if (frame.width, frame.height) != (FRAME_WIDTH, FRAME_HEIGHT) {
            self.gate.pass()?;
            return Err(AdapterError {
                code: "VIDEO_UNAVAILABLE".into(),
                message: format!(
                    "画面为 {}×{}，火红叶绿脚本只支持 {FRAME_WIDTH}×{FRAME_HEIGHT} 采集",
                    frame.width, frame.height
                ),
            });
        }
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        if !rect.fits(frame.width, frame.height) {
            return Ok(ARGS_ERROR.into());
        }
        let image = frame_image(&frame)
            .map_err(|error| AdapterError {
                code: "INVALID_FRAME".into(),
                message: error.to_string(),
            })?
            .crop_rgba(rect)
            .map_err(|_| AdapterError {
                code: "INVALID_FRAME".into(),
                message: "OCR 区域超出画面".into(),
            })?;
        // OCR 线程忙时短暂重试；脚本本身也在等待画面，不会因此错过时机。
        for _ in 0..40 {
            let result = ocr.recognize(&image, OcrPath::DetRec, OcrConstraint::FreeText, 0.0);
            // 识别期间可能已停止或断开视频：结果不再交给脚本。
            self.gate.pass()?;
            match result {
                Ok(reading) => return Ok(reading.text),
                Err(OcrError::Unreadable) => return Ok(String::new()),
                Err(OcrError::Busy) => std::thread::sleep(Duration::from_millis(25)),
                Err(error) => {
                    return Err(AdapterError {
                        code: "OCR_FAILED".into(),
                        message: error.to_string(),
                    });
                }
            }
        }
        Err(AdapterError {
            code: "OCR_BUSY".into(),
            message: "OCR 引擎持续繁忙".into(),
        })
    }
}

impl ScriptExternal for FrlgBuiltins<'_> {
    fn call(
        &mut self,
        module: &str,
        function: &str,
        args: &[ScriptValue],
        _location: &ScriptLocation,
    ) -> Result<ScriptValue, AdapterError> {
        // FRLG-01：扫描只读本次实参，下一次扩窗或吃糖后重新传入全部识别范围。
        if module == "frlg" && function == "等待开场" {
            return self.wait_startup(args);
        }
        if module == "frlg" && function == "反查下一帧" {
            return compute::next(args, || self.gate.pass());
        }
        if module == "@builtin" && function == "OCR" {
            return self.ocr_text(args).map(ScriptValue::Text);
        }
        Err(AdapterError {
            code: "EXTERN_UNBOUND".into(),
            message: format!("没有绑定外部函数 {module}.{function}"),
        })
    }
}

/// 脚本包兼容性检查，`frlg.package` 与 `frlg.run` 共用同一判定（R.3）。
pub(crate) struct PackageReport {
    info: PackageInfo,
    corpus: Option<ScriptCorpus>,
    warnings: Vec<String>,
}

impl PackageReport {
    fn to_json(&self) -> Value {
        let mut value = serde_json::to_value(&self.info).expect("检查结果可序列化");
        value["fingerprint"] = json!(self.corpus.as_ref().map(|c| c.sha256.clone()));
        value["version"] = json!(self.corpus.as_ref().and_then(|c| c.version));
        value["warnings"] = json!(self.warnings);
        value
    }
}

/// 检查入口引用的一个标签能否在 1920×1080 画面上按伊机控 1.6.4a 规则匹配：
/// 方法已知、范围在画面内、模板可解码且不大于范围、方法 14 的模板带透明通道。
fn check_label(
    name: &str,
    label: &ecs_assets::ImageLabel,
) -> Result<Option<vision_ops::pixel::RgbaImage>, String> {
    check_label_bytes(name, label, None)
}

// FR-23、FR-43、FR-50：图像导入、快照加载和运行包检复用相同的区域、透明度和尺寸约束。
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
    bdsp_actions::script_bridge::check_label_executable(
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

/// 生成前确认入口里的用户参数与进阶参数都只出现一次（用一份示例方案试写，不落盘）。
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

/// 包检用的定点可抓捕方案（超梦），覆盖定点路线的抓捕补丁。
fn sample_static_capture() -> PlanSummary {
    PlanSummary {
        method: "Static 1".into(),
        category: "Legend".into(),
        location: String::new(),
        species_id: 150,
        ..sample_summary()
    }
}

/// 校验工程中全部静态引用标签（R.3：包检、资格与运行共用同一份判定）。
fn check_bundle_labels(
    bundle: &ecs_runtime::ScriptBundle,
    program: &ecs_runtime::ScriptProgram,
    checked: &mut std::collections::BTreeSet<String>,
) -> Result<(), String> {
    for name in program.label_references() {
        if !checked.insert(name.clone()) {
            continue;
        }
        let label = bundle
            .labels
            .get(name.as_str())
            .ok_or_else(|| format!("脚本包缺少标签 {name}"))?;
        check_label(name, label)?;
    }
    Ok(())
}

fn check_package_deeply(dir: &Path, info: &PackageInfo) -> Result<ScriptCorpus, String> {
    let corpus = script_corpus(dir).map_err(|error| format!("无法读取脚本包：{error}"))?;
    // FR-66：与 `snapshot_package` 共用运行文件清单及 16 MiB 单文件上限，确保包检、资格与运行结论一致。
    runtime_package_files(dir).map_err(|error| format!("无法读取脚本包：{error}"))?;
    if corpus.count != EXPECTED_SCRIPT_FILE_COUNT {
        return Err(format!(
            "主脚本与 lib 共有 {} 个文件，2.0 脚本包应为 {EXPECTED_SCRIPT_FILE_COUNT} 个",
            corpus.count
        ));
    }
    let mut checked = std::collections::BTreeSet::new();
    for (entry, present) in [
        (Entry::Formal, info.formal),
        (Entry::Timeline, info.timeline),
    ] {
        if !present {
            continue;
        }
        let file = entry.file_name();
        let template = fs::read_to_string(dir.join(file))
            .map_err(|error| format!("无法读取入口 {file}：{error}"))?;
        configure_template(
            template.trim_start_matches('\u{feff}'),
            &sample_summary(),
            &RunOptions::default(),
        )
        .map_err(|reason| format!("入口 {file} 与生成器不匹配：{reason}"))?;
        // FR-37：野生与定点可抓捕两类方案、开启预校准时的全部补丁锚点都要在，补丁后还能编译。
        // 定点可抓捕改写的 18、20 号库与野生相同，只需核对锚点；编译与标签检查用野生工程。
        let mut compiled = None;
        for summary in [sample_summary(), sample_static_capture()] {
            let options = RunOptions {
                update_precalibration: true,
                ..RunOptions::default()
            };
            let context = Context::for_run(&summary, &options, entry)
                .map_err(|reason| format!("入口 {file} 无法生成预校准上下文：{reason}"))?;
            let scope = FrameScope::for_plan(&summary, &options)
                .map_err(|reason| format!("入口 {file} 无法生成预校准作用域：{reason}"))?;
            let mut texts = project_texts(
                dir,
                entry,
                &summary,
                &options,
                Some((&context, &scope, None)),
            )
            .map_err(|reason| format!("入口 {file} 与本应用的补丁不匹配：{reason}"))?;
            // FR-37：包检也编译实际执行的反查和肩键时序。
            let verified = corpus.version == Some("0.0.3");
            if verified {
                texts.main = compute::prepare(&texts.main, summary.is_wild())?;
            }
            if compiled.is_none() {
                compiled = Some(
                    compile_project(dir, entry, &texts, verified)
                        .map_err(|reason| format!("入口 {file}：{reason}"))?,
                );
            }
        }
        let (bundle, program) = compiled.expect("野生样例已编译");
        check_bundle_labels(&bundle, &program, &mut checked)?;
    }
    // FR-72：先保留具体的编译、模板错误；完整内容相符才允许提交运行快照。
    let labels = frlg_automation::package::verify_labels(dir)?;
    if corpus.version.is_some_and(|version| version != labels) {
        return Err("脚本与识图标签版本不一致，请重新解压完整脚本包".into());
    }
    Ok(corpus)
}

/// 检查脚本包：文件齐全、文件数、入口参数、引用标签的方法与坐标，并给出指纹。
pub(crate) fn check_package(dir: &Path) -> PackageReport {
    let mut info = inspect_package(dir);
    let mut corpus = None;
    let mut warnings = Vec::new();
    if info.problem.is_none() {
        match check_package_deeply(dir, &info) {
            Ok(found) => {
                if found.version.is_none() {
                    // FR-71：补丁锚点仍在也不能推断开场、电视和反查的控制流相同。
                    let reason = format!(
                        "脚本指纹未登记（{}），无法保证肩键提前、画面校时、电视首屏确认和原生反查，请使用完整的 0.0.3 包",
                        &found.sha256[..12]
                    );
                    warnings.push(reason.clone());
                    info.problem = Some(reason);
                }
                corpus = Some(found);
            }
            Err(problem) => info.problem = Some(problem),
        }
    }
    PackageReport {
        info,
        corpus,
        warnings,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanCommand {
    request: PlanRequest,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PackageCommand {
    package_dir: String,
}

/// 首键前检查解析出的方案（不读取脚本包目录和预校准文件）。
struct PreparedPlan {
    plan: frlg_rng::planner::PlanResult,
    package: PathBuf,
    summary: PlanSummary,
    options: RunOptions,
}

/// 通过首键前全部检查与编译的运行材料；`frlg.run` 直接落盘并运行这份已校验快照（FR-49）。
struct Admission {
    initialization: Option<init::Initialization>,
    prepared: PreparedPlan,
    precalibration: Option<LoadedPrecalibration>,
    report: PackageReport,
    texts: ProjectTexts,
    bundle: ecs_runtime::ScriptBundle,
    program: ecs_runtime::ScriptProgram,
}

type LoadedPrecalibration = (
    Store,
    Context,
    FrameScope,
    Option<frlg_automation::precalibration::Record>,
);

/// 在内存里组装生成后的工程（入口与改写过的库，库与标签取自脚本包）并编译（FR-37、FR-59、FR-62）。
fn compile_project(
    package: &Path,
    entry: Entry,
    texts: &ProjectTexts,
    verified: bool,
) -> Result<(ecs_runtime::ScriptBundle, ecs_runtime::ScriptProgram), String> {
    let mut bundle = load_bundle(package, entry.file_name())
        .map_err(|error| format!("无法读取脚本包：{error}"))?;
    // FR-62：运行目录最终落盘为 `main.ecs`（原模板文件随后被清理），编译前改用该入口名，
    // 确保报错位置能在工程目录直接打开；库内错误仍保留库名。
    bundle.entry = "main.ecs".into();
    bundle.main = ecs_assets::TextDocument::new(texts.main.clone());
    for (name, text) in &texts.overrides {
        let library = bundle
            .libraries
            .iter_mut()
            .find(|(path, _)| path == name)
            .ok_or_else(|| format!("脚本包缺少 {name}"))?;
        library.1 = ecs_assets::TextDocument::new(text.clone());
    }
    let program =
        compile_bundle(&bundle).map_err(|error| format!("补丁后的工程无法编译：{error}"))?;
    // FR-59：仅已核对指纹并变换过的包可以调用原生反查，其他包只开放 OCR。
    let capabilities = if verified {
        compute::CAPABILITIES
    } else {
        &["@builtin.OCR"]
    };
    program
        .check_external_capabilities(capabilities)
        .map_err(|error| format!("补丁后的工程无法编译：{error}"))?;
    Ok((bundle, program))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunCommand {
    package_dir: String,
    #[serde(default)]
    entry: Entry,
    request: PlanRequest,
    /// `frlg.plan` 返回的方案编号。缺省时按请求重新规划（仅用于玩家明确选择的指定模式与测试）。
    #[serde(default)]
    plan_id: Option<u64>,
    #[serde(default)]
    options: RunOptions,
    /// 只在当前请求中选择图像驱动的原生校准，缺省为连续脚本流程。
    #[serde(default)]
    native_calibration: bool,
    /// 原生首轮唯一普通命中且需要调整时，选择用新时序再校验一次。缺省为单轮。
    #[serde(default)]
    verify_calibration: bool,
    /// 只在显式选择时重复试捕并累计校正。缺省关闭，与复测一次互斥。
    #[serde(default)]
    continuous_calibration: bool,
    /// 原版“标签故障保护”，默认关闭。
    #[serde(default)]
    supervision: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsCommand {
    settings: Map<String, Value>,
}

/// 设置文件中由本应用解释的字段。其他字段原样保留（CFG.4）。
const SETTINGS_FIELDS: [&str; 6] = [
    "packageDir",
    "request",
    "options",
    "entry",
    "supervision",
    "saves",
];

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
        _ => serde_json::to_value(RunOptions {
            reverse_expansion: Some(frlg_automation::project::ReverseExpansion {
                layers: 0,
                seed_tolerances: [0; 3],
                frame_half_widths: [0; 3],
            }),
            ..RunOptions::default()
        })
        .expect("可序列化"),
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
        "packageDir" => value
            .as_str()
            .map(|_| value.clone())
            .ok_or_else(|| "应为文字".to_owned()),
        "supervision" => value
            .as_bool()
            .map(|_| value.clone())
            .ok_or_else(|| "应为开关".to_owned()),
        // serde 也接受 `{"timeline": null}` 这类外部标记写法，这里只收文字。
        "entry" => match value.as_str() {
            Some("formal" | "timeline") => Ok(value.clone()),
            _ => Err("应为 formal 或 timeline".to_owned()),
        },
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
            // 日版御三家模式 10 尚未接入：只拒绝玩家本次主动提交开启，不让原件残留字段锁死其他选项保存（FR-60）。
            if origin == Origin::Client
                && value
                    .get("japaneseStarter")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                return Err("日版御三家临时模式 10 尚未接入，不能开启".into());
            }
            Ok(normalized)
        }),
        _ => unreachable!("只解析已知字段"),
    };
    result.map_err(|reason| format!("{name}：{reason}"))
}

/// `frlg.plan` / `frlg.eligibility` / `frlg.run` 的请求形状（FR-38）：serde 会接受按位置写的结构体
/// 和 `{"timeline": null}` 式的枚举，这里先要求具名对象与纯文字枚举；未知键由结构体自身拒绝。
fn check_command_shape(payload: &Value) -> Result<(), GatewayError> {
    let invalid = |reason: &str| GatewayError::coded("INVALID_PAYLOAD", reason.to_owned());
    if let Some(entry) = payload.get("entry")
        && !matches!(entry.as_str(), Some("formal" | "timeline"))
    {
        return Err(invalid("entry 应为 formal 或 timeline"));
    }
    if payload.get("request").is_some_and(|v| !v.is_object()) {
        return Err(invalid("request 应为对象"));
    }
    if let Some(options) = payload.get("options") {
        if !options.is_object() {
            return Err(invalid("options 应为对象"));
        }
        if options
            .get("reverseExpansion")
            .is_some_and(|v| !(v.is_null() || v.is_object()))
        {
            return Err(invalid("options.reverseExpansion 应为对象或 null"));
        }
    }
    Ok(())
}

/// 自动搜索按启动等待最短选路线，之后才要求它能对应 2.0 的 Seed 模式 0–9（原版共有的行为，
/// 例如叶绿英文版的 stereo / R=A / 无附加键没有对应模式）。保持原版排序，给出准确原因和改法（FR-10）。
fn check_seed_mode(plan: &frlg_rng::planner::PlanResult) -> Result<(), GatewayError> {
    if plan.seed_mode().is_some() {
        return Ok(());
    }
    let settings = &plan.initial_seed.settings;
    let mut message = format!(
        "自动搜索选中的启动设置（声音 {}、按键模式 {}、Seed 按键 {}、附加键 {}，Seed {} 帧数 {}）没有对应的 2.0 Seed 模式，脚本无法执行。",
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
            "frlg.importImages" => {
                let request: PackageCommand = decode(payload)?;
                if request.package_dir.trim().is_empty() {
                    return Err(GatewayError::coded(
                        "INVALID_PAYLOAD",
                        "请先填写图像来源目录",
                    ));
                }
                let (labels, images) = images::Images::import(
                    Path::new(request.package_dir.trim()),
                    &self.frlg_dir(),
                )?;
                Ok(json!({"labels":labels,"images":images}))
            }
            "frlg.package" => {
                let request: PackageCommand = decode(payload)?;
                Ok(check_package(Path::new(&request.package_dir)).to_json())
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
                self.frlg_eligibility(decode(payload)?)
            }
            "frlg.exportDiagnostics" => {
                let file = diagnostics::export(&self.frlg_dir(), &self.config_dir.join("logs"))
                    .map_err(|reason| GatewayError::coded("DIAGNOSTICS_FAILED", reason))?;
                Ok(json!({"file": file}))
            }
            "frlg.run" => {
                // FR-75：页面卸载后失败也必须能从运行日志定位。
                check_command_shape(&payload)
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
        // 界面隐藏的选项不参与生成（FR-11）。
        let options = command.options.applicable(&support);
        // FR-67：在读包与快照前统一复用选项范围校验，与 `frlg.saveSettings` 和工程生成保持一致。
        options
            .validate()
            .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
        // FRLG-01：原生校准在判闪后保留现场，使用 HOME_BUFFER 和菜单奇偶。
        // 只接受界面展示的有效设置，避免把其他路线的保存或捕获策略带进来。
        if (command.verify_calibration || command.continuous_calibration)
            && !command.native_calibration
        {
            return Err(GatewayError::coded(
                "ROUTE_UNSUPPORTED",
                "复测和连续校准仅适用于原生校准",
            ));
        }
        if command.verify_calibration && command.continuous_calibration {
            return Err(GatewayError::coded(
                "ROUTE_UNSUPPORTED",
                "复测一次和连续校准只能选择一项",
            ));
        }
        if command.native_calibration {
            let single = RunOptions {
                record_shiny_video: options.record_shiny_video,
                debug_log_output: options.debug_log_output,
                ..RunOptions::default()
            };
            if options != single || command.entry != Entry::Formal || command.supervision {
                return Err(GatewayError::coded(
                    "ROUTE_UNSUPPORTED",
                    "原生校准使用 HOME_BUFFER、菜单奇偶与遇闪停止",
                ));
            }
        }
        Ok(PreparedPlan {
            plan,
            package: PathBuf::from(&command.package_dir),
            summary,
            options,
        })
    }

    /// 仅脚本入口使用：开启“命中后更新预校准”时读取预校准记录。
    fn load_precalibration(
        &self,
        summary: &PlanSummary,
        options: &RunOptions,
        entry: Entry,
    ) -> Result<Option<LoadedPrecalibration>, GatewayError> {
        if !options.update_precalibration {
            return Ok(None);
        }
        let context = Context::for_run(summary, options, entry)
            .map_err(|reason| GatewayError::coded("INVALID_REQUEST", reason))?;
        let scope = FrameScope::for_plan(summary, options)
            .map_err(|reason| GatewayError::coded("INVALID_REQUEST", reason))?;
        let store = Store::new(self.frlg_dir().join("precalibration.json"));
        let loaded = store
            .read(&context, &scope)
            .map_err(|reason| GatewayError::coded("PRECALIBRATION_INVALID", reason))?;
        Ok(Some((store, context, scope, loaded)))
    }

    /// 检查脚本包目录 `root`（资格检查为源目录，`frlg.run` 为本次独占快照目录）并生成、
    /// 编译与复核全部引用标签（R.3、FR-49）。
    fn check_and_compile(
        &self,
        root: &Path,
        entry: Entry,
        prepared: PreparedPlan,
        precalibration: Option<LoadedPrecalibration>,
        ticket: Option<&crate::script::FrlgTicket<'_>>,
    ) -> Result<Admission, GatewayError> {
        let mut report = check_package(root);
        report.info.dir = prepared.package.display().to_string();
        if let Some(problem) = report.info.problem.clone() {
            return Err(GatewayError::coded("PACKAGE_INVALID", problem));
        }
        let present = match entry {
            Entry::Formal => report.info.formal,
            Entry::Timeline => report.info.timeline,
        };
        if !present {
            return Err(GatewayError::coded(
                "PACKAGE_INVALID",
                format!("脚本包缺少所选入口 {}", entry.file_name()),
            ));
        }
        // 所选脚本包对该方案的运行资格（FR-37）：按运行时完全相同的步骤在内存里生成工程
        // （参数、搜索下界、预校准与闪光策略的全部锚点），再编译补丁后的工程并复核引用标签。
        let mut texts = project_texts(
            root,
            entry,
            &prepared.summary,
            &prepared.options,
            precalibration
                .as_ref()
                .map(|(_, context, scope, loaded)| (context, scope, loaded.as_ref())),
        )
        .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
        // FR-71：未登记包已在共用包检阶段拒绝，原生能力只授予完整匹配的 0.0.3。
        let supported =
            frlg_automation::initialization::applies(&prepared.summary, &prepared.options);
        let verified = report
            .corpus
            .as_ref()
            .is_some_and(|c| c.version == Some("0.0.3"));
        let probe = (supported && verified)
            .then(|| frlg_automation::project::split_initialization(&mut texts.main))
            .transpose()
            .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
        // AUT.5：只改已核对入口和库指纹的本次快照，预检仍使用无设备的原包查表。
        if verified {
            texts.main = compute::prepare(&texts.main, probe.is_some())
                .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
        }
        let (mut bundle, program) = compile_project(root, entry, &texts, verified)
            .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
        // FR-49：覆盖野生样例之外的目标/入口可能引用的全部标签。
        let mut checked = std::collections::BTreeSet::new();
        check_bundle_labels(&bundle, &program, &mut checked)
            .map_err(|reason| GatewayError::coded("PACKAGE_INVALID", reason))?;
        let initialization = probe
            .map(|probe| {
                init::prepare(
                    self,
                    root,
                    &prepared.summary,
                    prepared.options.debug_log_output == 1,
                    &mut bundle,
                    probe,
                    ticket,
                )
            })
            .transpose()?;
        Ok(Admission {
            initialization,
            prepared,
            precalibration,
            report,
            texts,
            bundle,
            program,
        })
    }

    /// AUT.1：两条入口始终从同一已选方案准备。原生校准直接使用内置识图库，脚本路径仍复核运行快照。
    fn frlg_admission(&self, command: &RunCommand) -> Result<(), GatewayError> {
        let prepared = self.prepare_plan(command)?;
        if command.native_calibration {
            return native::prepare(&prepared).map(|_| ());
        }
        let precalibration =
            self.load_precalibration(&prepared.summary, &prepared.options, command.entry)?;
        let package = prepared.package.clone();
        self.check_and_compile(&package, command.entry, prepared, precalibration, None)
            .map(|_| ())
    }

    fn run_calibration(
        &self,
        ticket: crate::script::FrlgTicket<'_>,
        prepared: PreparedPlan,
        mode: native::Mode,
    ) -> Result<Value, GatewayError> {
        let trial = native::prepare(&prepared)?;
        ticket.check()?;
        let plan = prepared.plan.to_json().map_err(plan_error)?;
        let runs = self.frlg_dir().join("native-runs");
        let out = create_run_dir(&runs).map_err(GatewayError::from_error)?;
        let started = (|| {
            let bytes = serde_json::to_vec_pretty(&plan).map_err(GatewayError::from_error)?;
            ecs_assets::atomic_write_bytes(out.join("plan.json"), &bytes)
                .map_err(GatewayError::from_error)?;
            let (job, hooks) = trial.bind(&out, mode);
            ticket.check()?;
            self.start_calibration(job, hooks, ticket)
        })();
        if let Err(error) = started {
            let _ = fs::remove_dir_all(&out);
            return Err(error);
        }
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
        Ok(
            json!({"project":out.display().to_string(),"plan":plan,"seedMode":prepared.summary.seed_mode}),
        )
    }

    /// 方案在所选脚本包、入口和选项下能否运行。路线支持见 `frlg.plan` 的 `runSupport`。
    fn frlg_eligibility(&self, command: RunCommand) -> Result<Value, GatewayError> {
        Ok(match self.frlg_admission(&command) {
            Ok(_) => json!({"canRun": true, "reason": null}),
            Err(error) => {
                let wire = serde_json::to_value(&error).unwrap_or_default();
                json!({"canRun": false, "code": wire["code"], "reason": wire["message"]})
            }
        })
    }

    fn frlg_run(&self, command: RunCommand) -> Result<Value, GatewayError> {
        // FR-46、AUT.1、AUT.2：受理即流程开始，在首次阻塞读包/检查之前登记可取消请求与
        // 请求时的设备代，并预留手柄直到交接或撤销。
        let ticket = self.begin_frlg_prepare()?;
        let prepared = self.prepare_plan(&command)?;
        ticket.check_alive()?;
        if command.native_calibration {
            let mode = if command.continuous_calibration {
                native::Mode::Continuous
            } else if command.verify_calibration {
                native::Mode::Verify
            } else {
                native::Mode::Single
            };
            return self.run_calibration(ticket, prepared, mode);
        }
        let precalibration =
            self.load_precalibration(&prepared.summary, &prepared.options, command.entry)?;
        #[cfg(test)]
        if let Some(hook) = self.frlg.read_package_hook.lock().unwrap().take() {
            hook(self);
        }
        ticket.check_alive()?;
        let package = prepared.package.clone();
        let initial = inspect_package(&package);
        if let Some(problem) = initial.problem {
            return Err(GatewayError::coded("PACKAGE_INVALID", problem));
        }
        let present = match command.entry {
            Entry::Formal => initial.formal,
            Entry::Timeline => initial.timeline,
        };
        if !present {
            return Err(GatewayError::coded(
                "PACKAGE_INVALID",
                format!("脚本包缺少所选入口 {}", command.entry.file_name()),
            ));
        }
        ticket.check_alive()?;
        let runs = self.frlg_dir().join("runs");
        let out = create_run_dir(&runs).map_err(GatewayError::from_error)?;
        let started = (|| {
            // FR-49：先将源脚本包一次性快照到独占运行目录，后续包检、补丁、编译、
            // 标签校验、落盘与运行全部基于该快照，避免源目录更新时混读两版内容。
            snapshot_package(&package, &out).map_err(|error| {
                GatewayError::coded("PACKAGE_INVALID", format!("读取脚本包快照失败：{error}"))
            })?;
            ticket.check_alive()?;
            let Admission {
                initialization,
                prepared:
                    PreparedPlan {
                        plan,
                        package,
                        summary,
                        options,
                    },
                precalibration,
                report,
                texts,
                bundle,
                program,
            } = self.check_and_compile(
                &out,
                command.entry,
                prepared,
                precalibration,
                Some(&ticket),
            )?;
            ticket.check_alive()?;
            let plan_json = plan.to_json().map_err(plan_error)?;
            let project = write_frozen_project(
                &package,
                &out,
                command.entry,
                &summary,
                &options,
                plan_json.clone(),
                precalibration
                    .as_ref()
                    .map(|(_, context, scope, loaded)| (context, scope, loaded.as_ref())),
                &texts,
            )
            .map_err(|reason| GatewayError::coded("PROJECT_FAILED", reason))?;
            // 手柄自受理起已由本次运行预留（AUT.2）；交接前复核停止、设备代与 1920×1080 画面。
            ticket.check()?;
            #[cfg(test)]
            if let Some(hook) = self.frlg.prepared_hook.lock().unwrap().take() {
                hook(self);
            }
            ticket.check()?;
            let hooks = FrlgScriptHooks {
                initialization,
                supervision: command.supervision,
                precalibration: precalibration.clone().map(|(store, context, scope, _)| {
                    Precalibration {
                        store,
                        context,
                        scope,
                        // 与生成清单一致：只在工程注入了目标出闪证据时接受该证据。
                        target_shiny:
                            project.manifest["precalibration"]["target_shiny_success"]["enabled"]
                                .as_bool()
                                .unwrap_or(false)
                                .then_some(summary.species_id),
                    }
                }),
            };
            self.start_script_bundle(bundle, program, Some((hooks, ticket)))?;
            Ok((project, plan_json, summary, report))
        })();
        let (project, plan_json, summary, report) = match started {
            Ok(done) => done,
            Err(error) => {
                // 未能启动的尝试不留工程，也不挤掉历史运行。
                let _ = fs::remove_dir_all(&out);
                return Err(error);
            }
        };
        prune_runs(&runs, KEPT_RUNS, &out);
        let mut entry = LogMessage::new(
            crate::wall_ms(),
            LogLevel::Info,
            "frlg",
            format!(
                "火红叶绿工程已生成：Seed {} 帧数 {} 模式 {}",
                summary.seed, summary.advances, summary.seed_mode
            ),
        );
        entry
            .context
            .insert("project".into(), json!(project.dir.display().to_string()));
        if let Some(corpus) = &report.corpus {
            entry
                .context
                .insert("packageFingerprint".into(), json!(corpus.sha256));
        }
        self.logs.publish(entry);
        for warning in report.warnings {
            self.publish_frlg_warning(warning);
        }
        self.sync_logs();
        Ok(json!({
            "project": project.dir.display().to_string(),
            "plan": plan_json,
            "seedMode": summary.seed_mode,
        }))
    }

    pub(crate) fn publish_frlg_warning(&self, text: String) {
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
        "captureSpecies": frlg_automation::project::CAPTURE_REQUIREMENT_SPECIES,
        "genders": data::GENDERS,
        "hiddenTypes": data::TYPES,
        "statics": statics,
        "wild": wild,
        "species": species,
        "speciesZh": text["species_en_to_zh"],
        "locationZh": text["location_en_to_zh"],
        "entries": [
            {"id": "formal", "file": Entry::Formal.file_name()},
            {"id": "timeline", "file": Entry::Timeline.file_name()},
        ],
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
    use crate::GatewayOptions;
    use frlg_automation::{precalibration::Kind, project::Entry};

    #[test]
    fn completed_run_saves_the_hit_marker_into_the_precalibration_store() {
        let dir = std::env::temp_dir().join(format!("frlg-session-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("scripts")).unwrap();
        let gateway = CoreGateway::new(GatewayOptions::new(&dir, dir.join("scripts"))).unwrap();
        let context = Context {
            game: "fr",
            nx_model: 1,
            seed_mode: 0,
            entry: Entry::Formal,
            kind: Kind::Wild,
            seed_startup_scheme: 0,
        };
        let store = Store::new(dir.join("precalibration.json"));
        let scope = FrameScope::for_run(&RunOptions::default()).unwrap();
        let hooks = FrlgScriptHooks {
            initialization: None,
            supervision: false,
            precalibration: Some(Precalibration {
                store: store.clone(),
                context: context.clone(),
                scope,
                target_shiny: None,
            }),
        };
        let marker = "PRECALIBRATION_UPDATE|V=2|GAME=FR|NX=1|MODE=0|STARTUP=0|ENTRY=FORMAL|KIND=WILD|PARITY=1|GIFT=0|SEED_INDEX=-3|FRAME_PRE=12|FRAME_ENABLED=1";

        // 中途停止的运行不保存，即使已经输出过标记。
        let mut stopped = hooks.session();
        assert!(stopped.observe(marker, 0));
        let end = stopped.end(false, true, 0);
        assert_eq!(end, FrlgEnd::Stopped);
        stopped.finish(&gateway, &end);
        assert_eq!(store.read(&context, &scope).unwrap(), None);

        let mut session = hooks.session();
        session.observe("已命中目标，脚本停止", 0);
        session.observe(marker, 1);
        let end = session.end(true, false, 2);
        assert_eq!(end, FrlgEnd::Completed);
        session.finish(&gateway, &end);
        let saved = store.read(&context, &scope).unwrap().unwrap();
        assert_eq!((saved.seed_ns1, saved.frame_ns1), (Some(-3), Some(12)));
        gateway.shutdown_drain().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    /// FR-03：结束原因唯一，先登记的阶段故障或视频问题优先于“脚本自然结束”，都不保存命中。
    #[test]
    fn end_reason_prefers_faults_over_a_clean_finish() {
        const BEGIN: &str = "FRLG_STAGE|BEGIN|s|g|1000|f|d|p|q|OR;x.IL:>=:90|!";
        for fail in [false, true] {
            for timeout in [false, true] {
                for video in [false, true] {
                    for clean in [false, true] {
                        for cancelled in [false, true] {
                            let hooks = FrlgScriptHooks {
                                initialization: None,
                                supervision: true,
                                precalibration: None,
                            };
                            let mut session = hooks.session();
                            session.observe(BEGIN, 0);
                            if fail {
                                assert!(!session.observe("FRLG_STAGE|FAIL|s|坏了|!", 1));
                            }
                            if video {
                                session.video_lost("断开".into());
                                session.video_lost("第二次".into());
                            }
                            let now = if timeout { 1000 } else { 999 };
                            let end = session.end(clean, cancelled, now);
                            // 先登记的原因胜出：FAIL（时刻 1）→ 视频（随后）→ 收尾时才发现的超时。
                            // 玩家停止时不再补判收尾时刻的超时（FR-40）。
                            let expected = if fail {
                                FrlgEnd::Fault("坏了".into())
                            } else if video {
                                FrlgEnd::Video("断开".into())
                            } else if timeout && !cancelled {
                                FrlgEnd::Fault("阶段 s（d）超过 1000 ms 未推进".into())
                            } else if clean {
                                FrlgEnd::Completed
                            } else {
                                FrlgEnd::Stopped
                            };
                            assert_eq!(
                                end, expected,
                                "{fail} {timeout} {video} {clean} {cancelled}"
                            );
                            // 已登记的故障与视频问题不随时间改变，收尾时再问仍是同一原因。
                            if matches!(end, FrlgEnd::Fault(_) | FrlgEnd::Video(_)) {
                                assert_eq!(session.end(clean, cancelled, now + 5000), end);
                            }
                        }
                    }
                }
            }
        }
    }

    /// 带虚拟伊机控（及可选视频）的网关，用来以火红叶绿附加能力运行最小脚本。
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

        fn start(&self, text: &str, hooks: FrlgScriptHooks) -> Result<(), GatewayError> {
            let project = self.dir.join(format!("p{}", crate::wall_ms()));
            fs::create_dir_all(project.join("lib")).unwrap();
            fs::write(project.join("main.ecs"), text).unwrap();
            let bundle = load_bundle(&project, "main.ecs").unwrap();
            let program = compile_bundle(&bundle).unwrap();
            let ticket = self.gateway.begin_frlg_run()?;
            self.gateway
                .start_script_bundle(bundle, program, Some((hooks, ticket)))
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

    fn hooks(supervision: bool) -> FrlgScriptHooks {
        FrlgScriptHooks {
            initialization: None,
            supervision,
            precalibration: None,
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

    #[test]
    fn stop_during_first_subscription_is_registered() {
        let rig = Rig::new("subscribe-stop", Some(None));
        // SPEC-LOCK: 重连握手成功后会补发一帧归中，后续被拒绝的准备与启动不得再新增串口写入。
        let writes = serial_writes(&rig);
        *rig.gateway.frlg.subscribe_hook.lock().unwrap() = Some(Box::new(|gateway| {
            gateway.stop_frlg_current();
        }));
        assert!(rig.gateway.begin_frlg_run().is_err(), "订阅期间的停止丢失");
        assert_eq!(serial_writes(&rig), writes);
        assert_eq!(rig.presses(), 0);
        assert!(rig.gateway.stoppable_frlg_run().is_none());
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
                    let pending = scope.spawn(|| rig.start("A 30\n", hooks(false)));
                    assert!(
                        slow.wait_until_entered(std::time::Instant::now() + Duration::from_secs(5))
                    );
                    rig.gateway.stop_frlg_current();
                    slow.release();
                    pending.join().unwrap()
                })
            } else {
                *rig.gateway.frlg.resubscribe_hook.lock().unwrap() =
                    Some(Box::new(|gateway| gateway.stop_frlg_current()));
                rig.start("A 30\n", hooks(false))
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
            assert!(rig.gateway.stoppable_frlg_run().is_none());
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
            let result = scope.spawn(|| rig.start("A 30\n", hooks(false)));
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
        let _retry = rig.gateway.begin_frlg_run().unwrap();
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
        let mut run = hooks(false);
        run.initialization = Some(init::unknown_screen_fixture(&rig.dir));
        rig.start("A 30\n", run).unwrap();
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
    fn map_changes_during_first_ecs_input_recognition() {
        let rig = Rig::new("init-commit", None);
        let gray = frlg_automation::initialization::vision::map_fixture();
        let bytes = (0..1920 * 1080)
            .map(|i| gray[i / 1920 / 6 * 320 + i % 1920 / 6])
            .collect();
        rig.gateway
            .frames
            .publish(Arc::new(video_hub::RawFrame {
                source_id: "交接地图".into(),
                frame_id: 1,
                frame_seq: 1,
                video_generation: rig.gateway.frames.generation(),
                captured_at_ms: rig.gateway.clock.now_ms(),
                width: 1920,
                height: 1080,
                pixel_format: video_hub::PixelFormat::Gray8,
                planes: vec![video_hub::PlaneLayout {
                    offset: 0,
                    stride: 1920,
                }],
                bytes: Arc::new(bytes),
            }))
            .unwrap();
        let gateway = rig.gateway.clone();
        *rig.gateway.frlg.init_match_hook.lock().unwrap() =
            Some(Box::new(move |_| publish_screen(&gateway, 2, 1920, 1080)));
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        let mut run = hooks(false);
        run.initialization = Some(init);
        rig.start("A 30\n", run).unwrap();
        let state = rig.wait_idle();
        assert_eq!(rig.presses(), 0, "{state}");
        assert_eq!(state["status"], "error");
    }

    #[test]
    fn initialization_map_changed_before_first_ecs_input() {
        let rig = Rig::new("init-handoff", Some(None));
        let mut init = init::unknown_screen_fixture(&rig.dir);
        init.already_at_map = true;
        let mut run = hooks(false);
        run.initialization = Some(init);
        rig.start("PRINT 交接后首键\nA 30\n", run).unwrap();
        let state = rig.wait_idle();
        assert!(rig.trail().iter().any(|line| line.contains("交接后首键")));
        assert_eq!(rig.presses(), 0, "{state}");
        assert_eq!(state["status"], "error");
        assert!(state["error"]["message"].as_str().unwrap().contains("地图"));
    }

    #[test]
    fn transient_size_during_preparation_cannot_be_cleared_by_next_frame() {
        let rig = Rig::new("init-size", None);
        publish_screen(&rig.gateway, 1, 1920, 1080);
        let ticket = rig.gateway.begin_frlg_run().unwrap();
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
        let mut run = hooks(false);
        run.initialization = Some(init::unknown_screen_fixture(&rig.dir));
        rig.start("A 30\n", run).unwrap();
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
                    gateway.stop_frlg_current();
                }));
            }
            let mut init = init::unknown_screen_fixture(&rig.dir);
            init.already_at_map = true;
            let run = FrlgRunHooks {
                initialization: init,
            };
            let ticket = rig.gateway.begin_frlg_run().unwrap();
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
            gateway.stop_frlg_current();
        }));
        let mut run = hooks(false);
        run.initialization = Some(init::unknown_screen_fixture(&rig.dir));
        rig.start("A 30\n", run).unwrap();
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
        let mut run = hooks(false);
        run.initialization = Some(init::unknown_screen_fixture(&rig.dir));
        rig.start("A 30\n", run).unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        rig.gateway.stop_frlg_current();
        assert!(drained.recv_timeout(Duration::from_secs(2)).unwrap());
        rig.wait_idle();
        assert_eq!(rig.presses(), 0);
        rig.gateway.shutdown_until(deadline).unwrap();
        assert!(std::time::Instant::now() < deadline);
    }

    // FRLG-01 / Issue #10 P2：原生校准直接使用内置图库，全新空目录或磁盘残损 images.frlg 均不影响准入与启动；
    // 冲突组合仍在首个按键前返回 ROUTE_UNSUPPORTED，旧导入接口遇坏包仍返回 IMAGES_INVALID 并保留原快照。
    #[test]
    fn native_calibration_uses_embedded_images_without_import() {
        let rig = Rig::new("native-images", Some(None));
        // SPEC-LOCK: 以连接成功后的归中基线为准，校验所有资格检查与被拒绝路径零新增串口写入。
        let writes = serial_writes(&rig);
        let command = json!({
            "packageDir":"", "entry":"formal","nativeCalibration":true,
            "request":{
                "game":"fr_nx2","sid":38448,"method":"All Wild Methods",
                "category":"Grass","location":"Cerulean Cave 1F","pokemon":"Golbat",
                "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
            },
            "options":{"debugLogOutput":1,"recordShinyVideo":true}
        });
        let dir = rig.gateway.frlg_dir();
        let library = dir.join(images::FILE);
        // 即使没有外部脚本包、没有导入过 images.frlg 或磁盘已有损坏快照，内置图库都直接就绪。
        for data in [None, Some(b"".as_slice()), Some(b"broken".as_slice())] {
            if let Some(bytes) = data {
                fs::create_dir_all(&dir).unwrap();
                fs::write(&library, bytes).unwrap();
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
        // 旧导入接口收到坏包仍返回 IMAGES_INVALID 且不破坏磁盘已有快照。
        let before_bad_import = fs::read(&library).unwrap();
        let bad = rig.dir.join("ImgLabel");
        fs::create_dir(&bad).unwrap();
        fs::write(bad.join("broken.IL"), b"{}").unwrap();
        let error = rig
            .gateway
            .request("frlg.importImages", json!({"packageDir":bad}))
            .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("IMAGES_INVALID"));
        assert_eq!(fs::read(&library).unwrap(), before_bad_import);
        let _ = fs::remove_file(&library);

        for (field, value) in [
            ("supervision", json!(true)),
            ("entry", json!("timeline")),
            ("options", json!({"continueCaptureAfterShiny":true})),
            ("options", json!({"updatePrecalibration":true})),
        ] {
            let mut unsupported = command.clone();
            unsupported[field] = value;
            let failed = rig
                .gateway
                .request("frlg.eligibility", unsupported.clone())
                .unwrap();
            assert_eq!(failed["code"], "ROUTE_UNSUPPORTED", "{failed}");
            assert_eq!(
                rig.gateway
                    .request("frlg.run", unsupported)
                    .unwrap_err()
                    .code
                    .as_deref(),
                Some("ROUTE_UNSUPPORTED")
            );
            assert_eq!(serial_writes(&rig), writes);
        }
        // FRLG-01：只有显式选择的一个原生策略可以自动重开。合法组合直接通过内置图库资格检查，
        // 冲突的组合在检查设备和发出首个游戏键前给出相同拒绝原因。
        for native in [false, true] {
            for verify in [false, true] {
                for continuous in [false, true] {
                    if !native && !verify && !continuous {
                        continue;
                    }
                    let mut trial = command.clone();
                    trial["nativeCalibration"] = json!(native);
                    trial["verifyCalibration"] = json!(verify);
                    trial["continuousCalibration"] = json!(continuous);
                    let result = rig
                        .gateway
                        .request("frlg.eligibility", trial.clone())
                        .unwrap();
                    if native && !(verify && continuous) {
                        assert_eq!(result["canRun"], true, "{trial}");
                    } else {
                        assert_eq!(result["code"], "ROUTE_UNSUPPORTED", "{trial}");
                        let failure = rig.gateway.request("frlg.run", trial).unwrap_err();
                        assert_eq!(failure.code.as_deref(), Some("ROUTE_UNSUPPORTED"));
                    }
                    assert_eq!(serial_writes(&rig), writes);
                }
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

        // 零外部脚本包、零导入快照下直接启动并停止原生单轮 / 复测一次 / 连续三种模式。
        for option in [None, Some("verifyCalibration"), Some("continuousCalibration")] {
            let mut trial = command.clone();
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
            rig.gateway.request("scripts.stop", json!({})).unwrap();
            rig.wait_idle();
            assert_eq!(rig.presses(), 0);
            assert_eq!(rig.gateway.frlg_busy(), None);
        }
    }

    #[test]
    fn fr71_unknown_script_fingerprint_blocks_both_entries() {
        let rig = Rig::new("init-admission", Some(None));
        let writes = serial_writes(&rig);
        let package = rig.dir.join("package");
        frlg_automation::testkit::write_synthetic_package(&package).unwrap();
        let mut command = json!({
            "packageDir":package, "entry":"formal",
            "request":{
                "game":"fr_nx2","sid":38448,"method":"All Wild Methods",
                "category":"Grass","location":"Cerulean Cave 1F","pokemon":"Golbat",
                "minAdvances":3000,"directMode":true,"directSeed":"7422","directAdvances":25296
            },
            "options":{}
        });
        // FR-71：只改注释也不能静默回落到缺少校时保护的原版脚本。
        for entry in ["formal", "timeline"] {
            let path = package.join(
                if entry == "formal" {
                    Entry::Formal
                } else {
                    Entry::Timeline
                }
                .file_name(),
            );
            let original = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{original}\n# changed\n")).unwrap();
            command["entry"] = json!(entry);
            for options in [
                json!({}),
                json!({"itemRngMode":true}),
                json!({"mysteryGiftEnabled":true}),
            ] {
                command["options"] = options;
                let eligibility = rig
                    .gateway
                    .request("frlg.eligibility", command.clone())
                    .unwrap();
                assert_eq!(eligibility["canRun"], false, "{eligibility}");
                assert!(
                    eligibility["reason"]
                        .as_str()
                        .unwrap()
                        .contains("指纹未登记")
                );
                assert!(rig.gateway.request("frlg.run", command.clone()).is_err());
                assert_eq!(serial_writes(&rig), writes);
                assert_eq!(rig.gateway.frlg_busy(), None);
            }
            fs::write(path, original).unwrap();
        }
    }

    #[test]
    fn fr72_decodable_label_replacement_blocks_both_entries_offline() {
        use frlg_automation::testkit::{SYNTHETIC_MASKED_LABEL, write_synthetic_package};
        let rig = Rig::new("fr72-offline", Some(None));
        let writes = serial_writes(&rig);
        let package = rig.dir.join("copy");
        write_synthetic_package(&package).unwrap();
        let dir = package.join("ImgLabel");
        let path = dir.join("出闪.IL");
        let other = dir.join(format!("{SYNTHETIC_MASKED_LABEL}.IL"));
        let mut label: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let replacement: Value = serde_json::from_slice(&fs::read(other).unwrap()).unwrap();
        label["ImgBase64"] = replacement["ImgBase64"].clone();
        fs::write(&path, serde_json::to_vec(&label).unwrap()).unwrap();
        assert!(
            check_package(&package)
                .info
                .problem
                .unwrap()
                .contains("标签内容")
        );
        for entry in ["formal", "timeline"] {
            let command = json!({"packageDir":package,"entry":entry,"request":{
                "game":"fr_nx2","sid":38448,"method":"All Wild Methods","category":"Grass",
                "location":"Cerulean Cave 1F","pokemon":"Golbat","minAdvances":3000,
                "directMode":true,"directSeed":"7422","directAdvances":25296},"options":{}});
            let eligibility = rig
                .gateway
                .request("frlg.eligibility", command.clone())
                .unwrap();
            assert_eq!(eligibility["code"], "PACKAGE_INVALID");
            assert!(rig.gateway.request("frlg.run", command).is_err());
            assert_eq!(serial_writes(&rig), writes);
        }
    }

    #[test]
    fn fr72_same_name_different_image_is_rejected() {
        let Some(source) = std::env::var_os("FRLG_SCRIPT_PACKAGE") else {
            return;
        };
        let rig = Rig::new("fr72", Some(None));
        let package = rig.dir.join("copy");
        snapshot_package(Path::new(&source), &package).unwrap();
        let dir = rig.gateway.frlg_dir();
        images::Images::import(&package, &dir).unwrap();
        let before = fs::read(dir.join(images::FILE)).unwrap();
        for name in ["出闪", "时差检测"] {
            let label = package.join(format!("ImgLabel/{name}.IL"));
            let original = fs::read(&label).unwrap();
            let mut value: Value = serde_json::from_slice(&original).unwrap();
            // 替换成同包另一张可解码图片，保留原标签名、识图方法和范围。
            let other: Value =
                serde_json::from_slice(&fs::read(package.join("ImgLabel/我方HP.IL")).unwrap())
                    .unwrap();
            value["ImgBase64"] = other["ImgBase64"].clone();
            fs::write(&label, serde_json::to_vec(&value).unwrap()).unwrap();
            assert!(check_package(&package).info.problem.is_some());
            assert!(images::Images::import(&package, &dir).is_err());
            assert_eq!(fs::read(dir.join(images::FILE)).unwrap(), before);
            fs::write(label, original).unwrap();
        }
    }

    #[test]
    fn initialization_unknown_frame_stops_without_supervision_and_keeps_png() {
        let rig = Rig::new("init-screen", Some(None));
        let mut run = hooks(false);
        run.initialization = Some(init::unknown_screen_fixture(&rig.dir));
        rig.start("A 30\n", run).unwrap();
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
            match (rig.start(script, hooks(false)), rejected) {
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
                (Ok(()), None) => {
                    rig.wait_idle();
                    assert_eq!(rig.presses(), 1);
                }
                (result, _) => panic!("{name}: {:?}", result.err()),
            }
        }
    }

    /// FR-02 / FR-55：运行中视频断开、换源或短暂改尺寸，用 OCR 同步关卡停在 A 与 X 之间，
    /// 下一次发键前必须停止、无 X/Y、只留归中，并报告一次原因。
    #[test]
    fn video_loss_stops_the_run_before_the_next_key() {
        for command in [
            "devices.disconnectVideo",
            "devices.reconnectVideo",
            "同代短暂改尺寸",
        ] {
            let (rig, seen, go) = blocking_ocr_rig("loss");
            let gen_before = rig.gateway.frames.generation();
            rig.start(
                "A 30\n$sync = OCR(310, 141, 360, 53, \"frlg_battle\")\nX 30\nWAIT 30\nY 30\n",
                hooks(false),
            )
            .unwrap();
            seen.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(rig.presses(), 1, "{command}: {:?}", rig.trail());
            let payload = if command == "devices.reconnectVideo" {
                json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID})
            } else {
                json!({})
            };
            if command == "同代短暂改尺寸" {
                let seq = rig
                    .gateway
                    .frames
                    .latest_meta(gen_before)
                    .unwrap()
                    .frame_seq
                    + 1000;
                publish_screen(&rig.gateway, seq, 1280, 720);
                publish_screen(&rig.gateway, seq + 1, 1920, 1080);
            } else {
                rig.gateway.request(command, payload).unwrap();
            }
            if command == "devices.reconnectVideo" {
                assert!(
                    rig.gateway.frames.generation() > gen_before,
                    "{command}: 视频代应已前进"
                );
            }
            go.send(()).unwrap();
            let state = rig.wait_idle();
            assert_eq!(rig.presses(), 1, "{command}: {:?}", rig.trail());
            assert!(
                state["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("视频"),
                "{command}: {state}"
            );
            if command == "同代短暂改尺寸" {
                assert!(
                    state["error"]["message"]
                        .as_str()
                        .unwrap()
                        .contains("1280×720"),
                    "{state}"
                );
            }
            // FR-28：故障收尾的状态是 error，不是带错误的 idle。
            assert_eq!(state["status"], "error", "{command}: {state}");
            let trail = rig.trail();
            assert_eq!(
                trail
                    .iter()
                    .filter(|row| row.starts_with("视频不可用，已停止运行"))
                    .count(),
                1,
                "{command}: {trail:?}"
            );
            // 停止后最后一份串口报告是归中。
            let last = trail
                .iter()
                .rev()
                .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
                .unwrap();
            assert!(last.ends_with(NEUTRAL), "{command}: {last}");
        }
    }

    /// FR-40：按住键时阶段故障停机，清理松键不被同一故障拦下：错误信息只有故障原因，
    /// 不再拼入“释放失败”，按住的键确实松开（最后一帧是中立）。
    #[test]
    fn fault_while_holding_a_key_releases_it_without_a_release_error() {
        const BEGIN: &str = "FRLG_STAGE|BEGIN|s|g|0|f|d|p|q|OR;x.IL:>=:90|!";
        for (hold, release) in [("A DOWN", "A UP"), ("LS DOWN", "LS RESET")] {
            let rig = Rig::new("fr40-hold", Some(None));
            rig.start(
                &format!(
                    "PRINT {BEGIN}\n{hold}\nWAIT 30\nPRINT FRLG_STAGE|FAIL|s|快捷登记失败|!\n{release}\n"
                ),
                hooks(true),
            )
            .unwrap();
            let state = rig.wait_idle();
            assert_eq!(state["status"], "error", "{hold}: {state}");
            let message = state["error"]["message"].as_str().unwrap();
            assert!(message.ends_with("快捷登记失败"), "{hold}: {message}");
            assert!(!message.contains("释放"), "{hold}: {message}");
            let trail = rig.trail();
            let last = trail
                .iter()
                .rev()
                .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
                .unwrap();
            assert!(last.ends_with(NEUTRAL), "{hold}: {trail:?}");
        }
    }

    /// FR-03 属性：FAIL 之后同批或后续的发键、成功标记、RETURN 都不执行；故障恰好报告一次；
    /// FAIL 之前出现的预校准命中不保存。
    #[test]
    fn stage_fail_stops_at_the_print_whatever_follows() {
        const BEGIN: &str = "FRLG_STAGE|BEGIN|s|g|0|f|d|p|q|OR;x.IL:>=:90|!";
        const MARKER: &str = "PRECALIBRATION_UPDATE|V=2|GAME=FR|NX=1|MODE=0|STARTUP=0|ENTRY=FORMAL|KIND=WILD|PARITY=1|GIFT=0|SEED_INDEX=-3|FRAME_PRE=12|FRAME_ENABLED=1";
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |n: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) % n
        };
        let rig = Rig::new("fail", Some(None));
        let context = Context {
            game: "fr",
            nx_model: 1,
            seed_mode: 0,
            entry: Entry::Formal,
            kind: Kind::Wild,
            seed_startup_scheme: 0,
        };
        let store = Store::new(rig.dir.join("precalibration.json"));
        let scope = FrameScope::for_run(&RunOptions::default()).unwrap();
        for case in 0..16 {
            let mut lines = Vec::new();
            let mut expected = 0;
            for _ in 0..next(3) {
                lines.push("A 20".to_owned());
                lines.push(format!("WAIT {}", next(20)));
                expected += 1;
            }
            lines.push(format!("PRINT {MARKER}"));
            lines.push(format!("PRINT {BEGIN}"));
            for _ in 0..next(4) {
                match next(4) {
                    0 => lines.push(format!("WAIT {}", next(30))),
                    1 => lines.push("PRINT FRLG_STAGE|PROGRESS|g|!".into()),
                    2 => {
                        lines.push("LCLICK 20".into());
                        expected += 1;
                    }
                    _ => lines.push("PRINT 进行中".into()),
                }
            }
            lines.push(match next(2) {
                0 => "PRINT FRLG_STAGE|FAIL|s|快捷登记失败|!".into(),
                _ => "PRINT 前缀 FRLG_STAGE|FAIL|s|快捷登记失败|! 后缀".into(),
            });
            for _ in 0..1 + next(4) {
                lines.push(
                    match next(5) {
                        0 => "B 30",
                        1 => "WAIT 0",
                        2 => "PRINT FRLG_STAGE|END|s|!",
                        3 => "RETURN",
                        _ => "X 30",
                    }
                    .into(),
                );
            }
            lines.push("Y 30".into());
            let text = lines.join("\n") + "\n";
            let before = rig.presses();
            let before_faults = rig
                .trail()
                .iter()
                .filter(|row| row.starts_with("标签故障保护已停止运行"))
                .count();
            rig.start(
                &text,
                FrlgScriptHooks {
                    initialization: None,
                    supervision: true,
                    precalibration: Some(Precalibration {
                        store: store.clone(),
                        context: context.clone(),
                        scope,
                        target_shiny: None,
                    }),
                },
            )
            .unwrap();
            let state = rig.wait_idle();
            let trail = rig.trail();
            assert_eq!(
                rig.presses() - before,
                expected,
                "case {case}:\n{text}\n{trail:?}"
            );
            assert_eq!(
                trail
                    .iter()
                    .filter(|row| row.starts_with("标签故障保护已停止运行"))
                    .count()
                    - before_faults,
                1,
                "case {case}"
            );
            assert!(
                state["error"]["message"]
                    .as_str()
                    .unwrap()
                    .ends_with("快捷登记失败"),
                "case {case}: {state}"
            );
            assert_eq!(state["status"], "error", "case {case}: {state}");
            assert_eq!(store.read(&context, &scope).unwrap(), None, "case {case}");
        }
    }

    /// FR-13：火红叶绿运行不可暂停，界面据此隐藏暂停按钮；监督计时因此不会在“暂停”中误判超时。
    #[test]
    fn frlg_runs_cannot_be_paused() {
        let rig = Rig::new("pause", Some(None));
        rig.start("WAIT 5000\n", hooks(true)).unwrap();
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

    #[test]
    fn ocr_builtin_answers_like_easycon_when_it_cannot_read() {
        let hub = video_hub::LatestFrameHub::new(std::num::NonZeroUsize::new(1).unwrap());
        let cancel = arbiter::CancelSource::new().token();
        let pass = || Ok(());
        let gate = RunGate::new(&cancel, &pass);
        let mut builtins =
            FrlgBuiltins::new(&hub, &bdsp_automation::ports::VideoClock, 0, None, &gate);
        let at = ScriptLocation {
            file: "main.ecs".into(),
            line: 1,
        };
        let call = |builtins: &mut FrlgBuiltins, args: Vec<ScriptValue>| {
            builtins.call("@builtin", "OCR", &args, &at).unwrap()
        };
        let text = |s: &str| ScriptValue::Text(s.into());
        let model = text("FRLG_EN_ALL");
        // 没有 OCR 引擎时与伊机控相同，脚本据此回退到标签识别。
        assert_eq!(
            call(
                &mut builtins,
                vec![
                    ScriptValue::Int(272),
                    ScriptValue::Int(783),
                    ScriptValue::Int(274),
                    ScriptValue::Int(96),
                    model.clone()
                ]
            ),
            text("OCR NOT SUPPORT")
        );
        assert_eq!(
            call(
                &mut builtins,
                vec![
                    ScriptValue::Int(-1),
                    ScriptValue::Int(0),
                    ScriptValue::Int(1),
                    ScriptValue::Int(1),
                    model.clone()
                ]
            ),
            text("OCR ARGS ERR!")
        );
        assert_eq!(
            call(
                &mut builtins,
                vec![
                    ScriptValue::Int(0),
                    ScriptValue::Int(0),
                    ScriptValue::Int(0),
                    ScriptValue::Int(1),
                    model
                ]
            ),
            text("OCR ARGS ERR!")
        );
        assert!(builtins.call("python", "frlg_x", &[], &at).is_err());
    }

    /// 真实单调时间加上测试注入的偏移；`OCR` 每次调用把偏移推进 `step` 毫秒，模拟一次耗时的识别。
    struct SlowOcr {
        offset: std::sync::Arc<std::sync::atomic::AtomicU64>,
    }

    impl arbiter::Clock for SlowOcr {
        fn now_ms(&self) -> u64 {
            bdsp_actions::video_hub::monotonic_ms()
                + self.offset.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn slow_ocr_rig(name: &str, step: u64) -> Rig {
        let offset = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let clock = SlowOcr {
            offset: offset.clone(),
        };
        Rig::with(name, Some(None), move |options| {
            options.clock = Some(std::sync::Arc::new(clock));
            options.ocr = Some(std::sync::Arc::new(vision_ops::ocr::MockOcrEngine::new(
                move |_, _| {
                    offset.fetch_add(step, std::sync::atomic::Ordering::SeqCst);
                    Ok(("GOLBAT".into(), 1.0))
                },
            )));
        })
    }

    fn precalibration_hooks(rig: &Rig, supervision: bool) -> (FrlgScriptHooks, Store) {
        let store = Store::new(rig.dir.join("precalibration.json"));
        let context = Context {
            game: "fr",
            nx_model: 1,
            seed_mode: 0,
            entry: Entry::Formal,
            kind: Kind::Wild,
            seed_startup_scheme: 0,
        };
        let hooks = FrlgScriptHooks {
            initialization: None,
            supervision,
            precalibration: Some(Precalibration {
                store: store.clone(),
                context,
                scope: FrameScope::for_run(&RunOptions::default()).unwrap(),
                target_shiny: None,
            }),
        };
        (hooks, store)
    }

    const HIT: &str = "PRECALIBRATION_UPDATE|V=2|GAME=FR|NX=1|MODE=0|STARTUP=0|ENTRY=FORMAL|KIND=WILD|PARITY=1|GIFT=0|SEED_INDEX=-3|FRAME_PRE=12|FRAME_ENABLED=1";

    /// FR-39：前面含前缀的调试或截断行不能占住命中标记；多条完整标记不一致时不保存。
    /// 属性：在合法标记前插入任意条不完整的前缀行，结果都与只输出合法标记相同。
    #[test]
    fn only_complete_markers_are_kept_and_conflicting_ones_are_not_saved() {
        let rig = Rig::new("fr39-marker", None);
        let junk = [
            "PRECALIBRATION_UPDATE|调试",
            "PRECALIBRATION_UPDATE|V=2|GAME=FR",
            "前缀 PRECALIBRATION_UPDATE|V=9|x",
        ];
        for count in 0..=junk.len() {
            let _ = fs::remove_file(rig.dir.join("precalibration.json"));
            let (hooks, store) = precalibration_hooks(&rig, false);
            let mut session = hooks.session();
            for line in &junk[..count] {
                assert!(session.observe(line, 0));
            }
            assert!(session.observe(HIT, 1));
            let end = session.end(true, false, 2);
            session.finish(&rig.gateway, &end);
            let context = hooks.precalibration.as_ref().unwrap();
            let saved = store
                .read(&context.context, &context.scope)
                .unwrap()
                .unwrap_or_else(|| panic!("前置 {count} 条不完整行后应保存"));
            assert_eq!(saved.seed_ns1, Some(-3), "{count}");
        }
        // 两条完整但不一致的标记：不保存，给出警告。
        let _ = fs::remove_file(rig.dir.join("precalibration.json"));
        let (hooks, store) = precalibration_hooks(&rig, false);
        let mut session = hooks.session();
        session.observe(HIT, 0);
        session.observe(&HIT.replace("SEED_INDEX=-3", "SEED_INDEX=5"), 1);
        let end = session.end(true, false, 2);
        session.finish(&rig.gateway, &end);
        let context = hooks.precalibration.as_ref().unwrap();
        assert_eq!(store.read(&context.context, &context.scope).unwrap(), None);
        assert!(
            rig.trail()
                .iter()
                .any(|row| row.contains("多条不一致的命中标记")),
            "{:?}",
            rig.trail()
        );
    }

    /// FR-17：识图让时钟越过 15 000 ms 预算后，同一批里迟到的 END／PROGRESS／新 BEGIN 不能清除超时；
    /// 之后的 B、命中标记与 RETURN 都不执行，故障报告一次，不保存。预算前 1 ms 照常完成并保存。
    #[test]
    fn late_stage_markers_cannot_rescue_an_expired_budget() {
        const BEGIN: &str = "FRLG_STAGE|BEGIN|s|g|15000|f|d|p|q|OR;x.IL:>:95|!";
        for late in [
            "FRLG_STAGE|END|s|!",
            "FRLG_STAGE|PROGRESS|g|!",
            "FRLG_STAGE|BEGIN|t|h|15000|f|e|p|q|OR;y.IL:>:95|!",
        ] {
            // R.4：预留 5 秒真实调度余量，避免并行测试下仅 10 ms 余量误触发超时；精确 1 ms 边界由监督单测覆盖。
            for (step, expired) in [(10_000, false), (15_001, true)] {
                let rig = slow_ocr_rig("late", step);
                let (hooks, store) = precalibration_hooks(&rig, true);
                let script = format!(
                    "PRINT {BEGIN}\n$n = OCR(310, 141, 360, 53, \"frlg_battle\")\nPRINT {late}\nB 30\nPRINT {HIT}\nRETURN\n"
                );
                rig.start(&script, hooks).unwrap();
                let state = rig.wait_idle();
                let trail = rig.trail();
                let faults = trail
                    .iter()
                    .filter(|row| row.starts_with("标签故障保护已停止运行"))
                    .count();
                if expired {
                    assert_eq!(rig.presses(), 0, "{late}: {trail:?}");
                    assert_eq!(faults, 1, "{late}: {trail:?}");
                    assert!(
                        state["error"]["message"]
                            .as_str()
                            .unwrap()
                            .contains("阶段 s")
                    );
                    assert_eq!(state["status"], "error", "{late}: {state}");
                    assert!(
                        !trail
                            .iter()
                            .any(|row| row.starts_with("PRECALIBRATION_UPDATE"))
                    );
                    assert!(!rig.dir.join("precalibration.json").exists());
                } else {
                    assert_eq!(rig.presses(), 1, "{late}: {trail:?}");
                    assert_eq!(faults, 0, "{late}: {trail:?}");
                    assert!(
                        store
                            .read(
                                &Context {
                                    game: "fr",
                                    nx_model: 1,
                                    seed_mode: 0,
                                    entry: Entry::Formal,
                                    kind: Kind::Wild,
                                    seed_startup_scheme: 0,
                                },
                                &FrameScope::for_run(&RunOptions::default()).unwrap()
                            )
                            .unwrap()
                            .is_some()
                    );
                }
            }
        }
    }

    /// FR-18：最后一批识图期间断开视频，之后不发键直接输出命中标记并 RETURN，也不算正常结束：
    /// 报告一次视频原因，不保存预校准。对照组在同样位置多一条 B，由发键保护拦下，结果相同。
    #[test]
    fn video_lost_during_the_last_batch_is_not_a_completed_run() {
        for (name, tail) in [("return", ""), ("press", "B 30\n")] {
            let (seen_tx, seen_rx) = std::sync::mpsc::channel::<()>();
            let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
            let gate = std::sync::Mutex::new((seen_tx, go_rx));
            let rig = Rig::with(name, Some(None), move |options| {
                options.ocr = Some(std::sync::Arc::new(vision_ops::ocr::MockOcrEngine::new(
                    move |_, _| {
                        let gate = gate.lock().unwrap();
                        gate.0.send(()).unwrap();
                        gate.1.recv().unwrap();
                        Ok(("GOLBAT".into(), 1.0))
                    },
                )));
            });
            let (hooks, _) = precalibration_hooks(&rig, false);
            let script = format!(
                "$n = OCR(310, 141, 360, 53, \"frlg_battle\")\n{tail}PRINT {HIT}\nRETURN\n"
            );
            let events = rig.gateway.subscribe_events();
            rig.start(&script, hooks).unwrap();
            seen_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            rig.gateway
                .request("devices.disconnectVideo", json!({}))
                .unwrap();
            go_tx.send(()).unwrap();
            let state = rig.wait_idle();
            let trail = rig.trail();
            assert_eq!(rig.presses(), 0, "{name}: {trail:?}");
            assert!(
                state["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("视频"),
                "{name}: {state}"
            );
            // FR-28：故障收尾的状态是 error，不是带错误的 idle。
            assert_eq!(state["status"], "error", "{name}: {state}");
            assert_eq!(
                trail
                    .iter()
                    .filter(|row| row.starts_with("视频不可用，已停止运行"))
                    .count(),
                1,
                "{name}: {trail:?}"
            );
            assert!(!trail.iter().any(|row| row == "预校准已更新。"), "{name}");
            assert!(!rig.dir.join("precalibration.json").exists(), "{name}");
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
                "{name}: {states:?}"
            );
            assert_eq!(states.last().unwrap()["status"], "error", "{name}");
        }
    }

    /// 串口写出的全部报告（含归中），用来确认被拒绝的交接没有碰串口。
    fn serial_writes(rig: &Rig) -> usize {
        rig.trail()
            .iter()
            .filter(|row| row.starts_with("VIRTUAL-EASYCON:"))
            .count()
    }

    fn prepared_bundle(
        rig: &Rig,
        text: &str,
    ) -> (ecs_runtime::ScriptBundle, ecs_runtime::ScriptProgram) {
        let project = rig.dir.join(format!("prepared-{}", crate::wall_ms()));
        fs::create_dir_all(project.join("lib")).unwrap();
        fs::write(project.join("main.ecs"), text).unwrap();
        let bundle = load_bundle(&project, "main.ecs").unwrap();
        let program = compile_bundle(&bundle).unwrap();
        (bundle, program)
    }

    /// FR-27：准备期占住交互工具槽并预留控制器：编辑器脚本与录制被拒，手动串口被封住
    /// （宿主据此让 Esc 紧停生效）；紧停后交接被拒且不写串口，撤销后一切恢复。
    #[test]
    fn fr27_preparation_excludes_other_tools_and_esc_cancels_without_serial_writes() {
        let rig = Rig::new("fr27-mutex", Some(None));
        let ticket = rig.gateway.begin_frlg_run().unwrap();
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
        assert!(rig.gateway.begin_frlg_run().is_err(), "同时只能准备一次");
        // 宿主 Esc 走 emergency_stop。
        rig.gateway.emergency_stop();
        let writes = serial_writes(&rig);
        let (bundle, program) = prepared_bundle(&rig, "A 30\n");
        let error = rig
            .gateway
            .start_script_bundle(bundle, program, Some((hooks(false), ticket)))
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
            let ticket = rig.gateway.begin_frlg_run().unwrap();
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
            let (bundle, program) = prepared_bundle(&rig, "A 30\nB 30\n");
            let error = rig
                .gateway
                .start_script_bundle(bundle, program, Some((hooks(false), ticket)))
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
        let mut ticket = rig.gateway.begin_frlg_run().unwrap();
        ticket.controller_generation += 1;
        let (bundle, program) = prepared_bundle(&rig, "A 30\n");
        let error = rig
            .gateway
            .start_script_bundle(bundle, program, Some((hooks(false), ticket)))
            .unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "CONTROLLER_LOST"
        );
        assert_eq!(rig.presses(), 0);
    }

    /// AUT.2：`frlg.run` 受理即流程开始。伊机控未连接时直接拒绝、不登记不读包；
    /// 已连接时受理后立刻预留手柄，读包失败（空目录、缺入口）也随凭据撤销预留，
    /// 之后手动通道可以重新启用，全程零游戏键。
    #[test]
    fn frlg_run_locks_the_controller_from_admission_and_releases_it_on_any_failure() {
        let rig = Rig::new("lock-admission", Some(None));
        let empty = rig.dir.join("empty-package");
        fs::create_dir_all(&empty).unwrap();
        let run = |dir: &Path| {
            rig.gateway.request(
                "frlg.run",
                json!({
                    "packageDir": dir.to_string_lossy(),
                    "entry": "formal",
                    "request": {
                        "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                        "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                        "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                        "directAdvances": 25296,
                    },
                    "options": {},
                }),
            )
        };
        // 1. 未连接伊机控：受理前拒绝，不登记准备态。
        rig.gateway
            .request("devices.disconnectEasyCon", json!({}))
            .unwrap();
        let error = run(&empty).unwrap_err();
        assert!(error.to_string().contains("请先连接伊机控"), "{error:?}");
        assert_eq!(rig.gateway.frlg_busy(), None);
        // 2. 已连接：读包期间手柄已被预留；读包失败后预留随凭据撤销。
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
        let error = run(&empty).unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "PACKAGE_INVALID"
        );
        assert_eq!(*locked.lock().unwrap(), Some(true), "读包时应已预留手柄");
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

    /// FR-30：识图阻塞时停止，放行后同一批后续的 OCR、标签与 PRINT 都不再执行，按停止收尾。
    #[test]
    fn fr30_stop_interrupts_the_rest_of_the_batch_after_a_blocked_ocr() {
        let (rig, seen, go) = blocking_ocr_rig("fr30-batch");
        rig.start(
            "$a = OCR(310, 141, 360, 53, \"frlg_battle\")\nPRINT 第二次之前\n\
             $b = OCR(310, 141, 360, 53, \"frlg_battle\")\nPRINT 不应出现\nA 30\n",
            hooks(false),
        )
        .unwrap();
        seen.recv_timeout(Duration::from_secs(10)).unwrap();
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        go.send(()).unwrap();
        let state = rig.wait_idle();
        let trail = rig.trail();
        assert!(
            !trail.iter().any(|row| row.contains("第二次之前")),
            "{trail:?}"
        );
        assert!(
            !trail.iter().any(|row| row.contains("不应出现")),
            "{trail:?}"
        );
        assert_eq!(rig.presses(), 0);
        // 停止不是错误。
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
    }

    /// FR-30：同一视频代改成 1280×720 时，OCR 与识图都按视频问题停止并登记，不在错位像素上识别。
    #[test]
    fn fr30_same_generation_resolution_change_stops_ocr_and_labels() {
        for line in [
            "$a = OCR(310, 141, 360, 53, \"frlg_battle\")",
            "IF @闪光 > 90\nA 30\nENDIF",
        ] {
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
            let at = ScriptLocation {
                file: "main.ecs".into(),
                line: 1,
            };
            if line.starts_with("$a") {
                let ocr = vision_ops::ocr::MockOcrEngine::new(|_, _| Ok(("X".into(), 1.0)));
                let mut builtins = FrlgBuiltins::new(
                    hub,
                    rig.gateway.clock.as_ref(),
                    video_generation,
                    Some(&ocr),
                    &gate,
                );
                let args = [310, 141, 360, 53]
                    .map(ScriptValue::Int)
                    .into_iter()
                    .chain([ScriptValue::Text("frlg_battle".into())])
                    .collect::<Vec<_>>();
                let error = builtins.call("@builtin", "OCR", &args, &at).unwrap_err();
                assert_eq!(error.code, "VIDEO_UNAVAILABLE", "{line}");
            } else {
                struct Never;
                impl LabelEvaluator for Never {
                    fn evaluate(
                        &mut self,
                        _: &str,
                        _: &ScriptLocation,
                    ) -> Result<i32, AdapterError> {
                        panic!("不应在 720p 画面上识图");
                    }
                }
                let mut labels = GatedLabels {
                    inner: Never,
                    gate: &gate,
                };
                let error = labels.evaluate("闪光", &at).unwrap_err();
                assert_eq!(error.code, "VIDEO_UNAVAILABLE", "{line}");
            }
            assert!(lost.borrow()[0].contains("1280×720"), "{line}");
        }
    }

    /// FR-33：没有 planId 的非直接指定请求不跑不可取消的完整搜索，立即拒绝。
    #[test]
    fn requests_without_a_plan_id_must_use_direct_mode() {
        let rig = Rig::new("fr33", None);
        let command = |direct: bool| {
            json!({
                "packageDir": rig.dir.join("无包").to_string_lossy(),
                "entry": "formal",
                "request": {
                    "game": "fr_nx", "sid": 38448, "method": "Static 1", "category": "Legend",
                    "pokemon": "Mewtwo", "shiny": "Any", "minAdvances": 0, "maxAdvances": 2000,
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
        // 直接指定模式照常通过方案这一步（这里停在缺少脚本包）。
        let eligibility = rig
            .gateway
            .request("frlg.eligibility", command(true))
            .unwrap();
        assert_eq!(eligibility["code"], "PACKAGE_INVALID", "{eligibility}");
    }

    /// 识图时阻塞在屏障上的网关：返回「已进入」接收端和「放行」发送端。
    fn blocking_ocr_rig(
        name: &str,
    ) -> (
        Rig,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (seen_tx, seen_rx) = std::sync::mpsc::channel::<()>();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Mutex::new((seen_tx, go_rx));
        let rig = Rig::with(name, Some(None), move |options| {
            options.ocr = Some(std::sync::Arc::new(vision_ops::ocr::MockOcrEngine::new(
                move |_, _| {
                    let gate = gate.lock().unwrap();
                    let _ = gate.0.send(());
                    let _ = gate.1.recv();
                    Ok(("GOLBAT".into(), 1.0))
                },
            )));
        });
        (rig, seen_rx, go_tx)
    }

    /// FR-15：宿主紧停（与 Esc 同一入口 `emergency_stop`）取消发起时的火红叶绿运行：
    /// 阻塞识图后不再发 B、不保存命中；准备中的请求不再启动；运行中的下一键不再发出。
    /// 旧会话的停止不影响随后的新运行。
    #[test]
    fn emergency_stop_cancels_the_frlg_run_it_finds() {
        // 阻塞识图：放行后 B 与命中标记都不生效。
        let (rig, seen, go) = blocking_ocr_rig("esc-ocr");
        let (precal, _) = precalibration_hooks(&rig, false);
        rig.start(
            &format!("$n = OCR(310, 141, 360, 53, \"frlg_battle\")\nB 30\nPRINT {HIT}\nRETURN\n"),
            precal,
        )
        .unwrap();
        seen.recv_timeout(Duration::from_secs(10)).unwrap();
        rig.gateway.emergency_stop();
        go.send(()).unwrap();
        rig.wait_idle();
        assert_eq!(rig.presses(), 0, "{:?}", rig.trail());
        assert!(!rig.dir.join("precalibration.json").exists());
        // 同一网关上的下一次运行不受旧停止影响。
        let _ = go.send(());
        rig.start("A 30\nWAIT 30\n", hooks(false)).unwrap();
        rig.wait_idle();
        assert_eq!(rig.presses(), 1);

        // 准备中：紧停之后交接被拒绝，零按键；准备登记撤销后可以重新开始。
        let rig = Rig::new("esc-prepare", Some(None));
        let ticket = rig.gateway.begin_frlg_run().unwrap();
        rig.gateway.emergency_stop();
        let project = rig.dir.join("prepared");
        fs::create_dir_all(project.join("lib")).unwrap();
        fs::write(project.join("main.ecs"), "A 30\n").unwrap();
        let bundle = load_bundle(&project, "main.ecs").unwrap();
        let program = compile_bundle(&bundle).unwrap();
        let error = rig
            .gateway
            .start_script_bundle(bundle, program, Some((hooks(false), ticket)))
            .unwrap_err();
        assert_eq!(serde_json::to_value(&error).unwrap()["code"], "STOPPED");
        assert_eq!(rig.presses(), 0);
        rig.start("A 30\nWAIT 30\n", hooks(false)).unwrap();
        rig.wait_idle();
        assert_eq!(rig.presses(), 1);

        // 运行中：第一键之后紧停，第二键不再发出。
        let rig = Rig::new("esc-run", Some(None));
        rig.start("A 30\nWAIT 600\nB 30\n", hooks(false)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while rig.presses() == 0 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        rig.gateway.emergency_stop();
        rig.wait_idle();
        assert_eq!(rig.presses(), 1, "{:?}", rig.trail());
    }

    /// FR-16：工程已写好、`frlg.run` 尚未返回时停止或换源：零按键、回收未启动的工程目录，
    /// 之后的新请求仍可启动。没有设置 `FRLG_SCRIPT_PACKAGE` 时用合成脚本包（FR-45）。
    #[test]
    fn stop_or_new_video_during_preparation_never_starts_the_run() {
        let synthetic =
            std::env::temp_dir().join(format!("frlg-prepare-pkg-{}", std::process::id()));
        let package = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let run = |rig: &Rig| {
            rig.gateway.request(
                "frlg.run",
                json!({
                    "packageDir": package.to_string_lossy(),
                    "entry": "formal",
                    "request": {
                        "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                        "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                        "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                        "directAdvances": 25296,
                    },
                    "options": {},
                }),
            )
        };
        let projects = |rig: &Rig| {
            fs::read_dir(rig.dir.join("frlg").join("runs"))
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
                    // 工程已写好：停止或换源都要得到成功响应。
                    let payload = if command == "devices.reconnectVideo" {
                        json!({"api": "auto", "device": crate::SYNTHETIC_VIDEO_ID})
                    } else {
                        json!({})
                    };
                    gateway.request(command, payload).unwrap();
                    *seen.lock().unwrap() = true;
                }));
            let error = run(&rig).unwrap_err();
            assert!(*observed.lock().unwrap(), "{command}");
            assert_eq!(
                serde_json::to_value(&error).unwrap()["code"],
                code,
                "{command}"
            );
            assert_eq!(rig.presses(), 0, "{command}: {:?}", rig.trail());
            assert_eq!(projects(&rig), 0, "{command}：未启动的工程应回收");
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
            run(&rig).unwrap();
            assert_eq!(projects(&rig), 1, "{command}");
            rig.gateway.request("scripts.stop", json!({})).unwrap();
            rig.wait_idle();
        }
        let _ = fs::remove_dir_all(&synthetic);
    }

    /// FR-46：受理后预留前（接管）、读包、交接三个阶段分别执行停止、紧停、换视频、换伊机控：
    /// 准备态从首次读包前就已登记（`app.activity.busy=true`），读包与交接时手柄已被预留（AUT.2），
    /// 停止或换代后零游戏键、不留工程并释放预留，下一次独立请求仍可正常启动。
    #[test]
    fn fr46_stop_or_device_change_in_every_preparation_stage_never_starts() {
        let synthetic = std::env::temp_dir().join(format!("frlg-fr46-pkg-{}", std::process::id()));
        let package = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let run = |rig: &Rig| {
            rig.gateway.request(
                "frlg.run",
                json!({
                    "packageDir": package.to_string_lossy(),
                    "entry": "formal",
                    "request": {
                        "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                        "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                        "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                        "directAdvances": 25296,
                    },
                    "options": {},
                }),
            )
        };
        let projects = |rig: &Rig| {
            fs::read_dir(rig.dir.join("frlg").join("runs"))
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
        for stage in ["read_package", "takeover", "prepared"] {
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
                        // AUT.2：受理即流程开始，读包与交接前手柄都已被本次运行独占，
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
                        "emergency_stop" => gateway.emergency_stop(),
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
                    "read_package" => {
                        *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(hook)
                    }
                    "takeover" => *rig.gateway.frlg.takeover_hook.lock().unwrap() = Some(hook),
                    _ => *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(hook),
                }
                let error = run(&rig).unwrap_err();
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
                run(&rig).unwrap();
                assert_eq!(projects(&rig), 1, "{stage}/{action}");
                rig.gateway.request("scripts.stop", json!({})).unwrap();
                rig.wait_idle();
            }
        }
        let _ = fs::remove_dir_all(&synthetic);
    }

    /// FR-49：源包在读取前被改成无效方法 6 时拒绝且零发键；在快照完成后被改坏时，
    /// 运行目录与内存里的编译结果都沿用已校验的旧快照，不会把方法 6 放进运行。
    #[test]
    fn fr49_source_mutation_cannot_smuggle_an_unchecked_label_into_a_run() {
        let copy_package = |source: &Path, dest: &Path| {
            let _ = fs::remove_dir_all(dest);
            snapshot_package(source, dest).unwrap();
        };
        let mut seed_dir =
            std::env::temp_dir().join(format!("frlg-fr49-src-{}", std::process::id()));
        let synthetic = seed_dir.clone();
        let (source, label_stem) = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => (PathBuf::from(package), "042_大嘴蝠_闪"),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                seed_dir = synthetic.clone();
                (
                    synthetic.clone(),
                    frlg_automation::testkit::SYNTHETIC_MASKED_LABEL,
                )
            }
        };
        let label_file = format!("{label_stem}.IL");
        let mutate_to_method_6 = |pkg: &Path, file: &str| {
            let path = pkg.join("ImgLabel").join(file);
            let mut label: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            label["searchMethod"] = json!(6);
            fs::write(&path, serde_json::to_vec(&label).unwrap()).unwrap();
        };
        let read_method = |pkg: &Path| -> i64 {
            let path = pkg.join("ImgLabel").join(&label_file);
            let label: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            label["searchMethod"].as_i64().unwrap()
        };
        // 用例 1：快照前改坏源包 -> 拒绝且零按键。
        let pkg1 = std::env::temp_dir().join(format!("frlg-fr49-case1-{}", std::process::id()));
        copy_package(&source, &pkg1);
        let original_method = read_method(&pkg1);
        assert_eq!(original_method, 14);
        let rig1 = Rig::new("fr49-before", Some(None));
        let pkg1_hook = pkg1.clone();
        let file1 = label_file.clone();
        *rig1.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |_| {
            mutate_to_method_6(&pkg1_hook, &file1);
        }));
        let error = rig1
            .gateway
            .request(
                "frlg.run",
                json!({
                    "packageDir": pkg1.to_string_lossy(),
                    "entry": "formal",
                    "request": {
                        "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                        "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                        "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                        "directAdvances": 25296,
                    },
                    "options": {},
                }),
            )
            .unwrap_err();
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "PACKAGE_INVALID"
        );
        assert_eq!(rig1.presses(), 0);

        // 用例 2：快照与编译完成后改坏源包 -> 运行目录仍保留方法 14 的已校验快照。
        let pkg2 = std::env::temp_dir().join(format!("frlg-fr49-case2-{}", std::process::id()));
        copy_package(&source, &pkg2);
        let rig2 = Rig::new("fr49-after", Some(None));
        let pkg2_hook = pkg2.clone();
        let file2 = label_file.clone();
        *rig2.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |_| {
            mutate_to_method_6(&pkg2_hook, &file2);
        }));
        let started = rig2
            .gateway
            .request(
                "frlg.run",
                json!({
                    "packageDir": pkg2.to_string_lossy(),
                    "entry": "formal",
                    "request": {
                        "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                        "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                        "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                        "directAdvances": 25296,
                    },
                    "options": {},
                }),
            )
            .unwrap();
        let out = PathBuf::from(started["project"].as_str().unwrap());
        assert_eq!(read_method(&out), 14);
        assert_eq!(read_method(&pkg2), 6);
        rig2.gateway.request("scripts.stop", json!({})).unwrap();
        rig2.wait_idle();
        let _ = fs::remove_dir_all(&pkg1);
        let _ = fs::remove_dir_all(&pkg2);
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&seed_dir);
        }
    }

    /// FR-50：方法 14 全透明模板（空遮罩）在包检、资格与启动时拒绝并指出标签；
    /// 仅含一个 alpha=1 的像素则通过边界检查。
    #[test]
    fn fr50_empty_alpha_mask_is_rejected_and_single_opaque_pixel_is_accepted() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let encode_png = |bytes: [u8; 64]| -> String {
            let image = vision_ops::pixel::RgbaImage::new(4, 4, bytes.to_vec()).unwrap();
            let png = vision_ops::pixel::encode_png(&image).unwrap();
            STANDARD.encode(png)
        };
        let empty = [0u8; 64];
        let mut one = [0u8; 64];
        one[3] = 1;
        let synthetic = std::env::temp_dir().join(format!("frlg-fr50-src-{}", std::process::id()));
        let (source, label_stem) = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => (PathBuf::from(package), "042_大嘴蝠_闪"),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                (
                    synthetic.clone(),
                    frlg_automation::testkit::SYNTHETIC_MASKED_LABEL,
                )
            }
        };
        let pkg = std::env::temp_dir().join(format!("frlg-fr50-pkg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&pkg);
        snapshot_package(&source, &pkg).unwrap();
        let label_path = pkg.join("ImgLabel").join(format!("{label_stem}.IL"));
        let write_template = |encoded: &str| {
            let mut label: Value = serde_json::from_slice(&fs::read(&label_path).unwrap()).unwrap();
            label["searchMethod"] = json!(14);
            label["ImgBase64"] = json!(encoded);
            fs::write(&label_path, serde_json::to_vec(&label).unwrap()).unwrap();
        };
        let rig = Rig::new("fr50", Some(None));
        let cmd = json!({
            "packageDir": pkg.to_string_lossy(),
            "entry": "formal",
            "request": {
                "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        });
        // 反例：全透明模板在包检、资格和启动均应拒绝并指出标签名。
        write_template(&encode_png(empty));
        let report = rig
            .gateway
            .request("frlg.package", json!({"packageDir": pkg.to_string_lossy()}))
            .unwrap();
        assert!(
            report["problem"]
                .as_str()
                .is_some_and(|p| p.contains(label_stem) && p.contains("不透明像素")),
            "{report}"
        );
        let elig = rig
            .gateway
            .request("frlg.eligibility", cmd.clone())
            .unwrap();
        assert_eq!(elig["canRun"], false, "{elig}");
        assert_eq!(elig["code"], "PACKAGE_INVALID", "{elig}");
        let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
        assert_eq!(
            serde_json::to_value(&err).unwrap()["code"],
            "PACKAGE_INVALID"
        );
        assert_eq!(rig.presses(), 0);
        // 边界：仅 1 个 alpha=1 的像素视为有效模板。
        write_template(&encode_png(one));
        let report = rig
            .gateway
            .request("frlg.package", json!({"packageDir": pkg.to_string_lossy()}))
            .unwrap();
        // FR-72：单个非零像素满足遮罩边界，但被换过的有效图也不能通过来源检查。
        let label = ecs_assets::ImageLabel::decode(&fs::read(&label_path).unwrap()).unwrap();
        assert!(check_label_bytes(label_stem, &label, None).is_ok());
        assert!(
            report["problem"].as_str().unwrap().contains("标签内容"),
            "{report}"
        );
        let elig = rig.gateway.request("frlg.eligibility", cmd).unwrap();
        assert_eq!(elig["canRun"], false, "{elig}");
        let _ = fs::remove_dir_all(&pkg);
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&synthetic);
        }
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
        save(json!({"packageDir": "D:/2.0"})).unwrap();
        save(json!({"saves": {"active": " b ", "saves": [entry("a", " 火红 ", "fr_nx"), entry(" b", "叶绿日版", "lg_jpn_nx2")]}})).unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["packageDir"], "D:/2.0");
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
            let error = save(json!({"saves": bad.clone(), "packageDir": "E:/other"})).unwrap_err();
            assert_eq!(error.code.as_deref(), Some("INVALID_PAYLOAD"), "{bad}");
            let after = rig.gateway.request("frlg.settings", json!({})).unwrap();
            assert_eq!(
                after["saves"]["saves"].as_array().unwrap().len(),
                1,
                "{bad}"
            );
            assert_eq!(after["packageDir"], "D:/2.0", "{bad}");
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
                json!({"settings": {"entry": "timeline"}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["saves"]["saves"][0]["color"], "red");
        assert_eq!(saved["saves"]["future"], 1);
        assert_eq!(saved["entry"], "timeline");
    }

    /// FR-52：更新反查扩窗同一嵌套对象时保留原件中的扩展字段；更改相邻选项与显式 `null` 语义明确。
    #[test]
    fn fr52_nested_options_merge_preserves_unknown_fields_and_honors_explicit_null() {
        let rig = Rig::new("fr52", None);
        let path = rig.dir.join("frlg").join("settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            json!({
                "options": {
                    "falseSwipe": false,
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
        // 更新同一个嵌套对象（省略客户端不能提交的 future）-> future 原样保留。
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"reverseExpansion": {
                    "layers": 2,
                    "seedTolerances": [1, 2, 3],
                    "frameHalfWidths": [4, 5, 6]
                }}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["reverseExpansion"]["layers"], 2);
        assert_eq!(saved["options"]["reverseExpansion"]["future"], true);
        assert_eq!(saved["options"]["future"], json!({"keep": 1}));
        // 更新相邻选项 -> reverseExpansion 与扩展都不受影响。
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"falseSwipe": true}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["falseSwipe"], true);
        assert_eq!(saved["options"]["reverseExpansion"]["layers"], 2);
        assert_eq!(saved["options"]["reverseExpansion"]["future"], true);
        // 显式 null -> 清空该嵌套对象，但保留 options.future。
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"reverseExpansion": null}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert!(saved["options"]["reverseExpansion"].is_null(), "{saved}");
        assert_eq!(saved["options"]["future"], json!({"keep": 1}));
    }

    /// FR-59：编辑器 `scripts.run`、热改 `scripts.resume` 与 FRLG 入口在接管或生效前拒绝未绑定的宿主能力，
    /// 零游戏按键；FRLG 仍保留 `@builtin.OCR` 正向能力。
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

        // 3. FRLG 入口注入未绑定 EXTERN FUNC：资格检查与运行均在首键前拒绝，报错指向 main.ecs（FR-62）。
        let synthetic = std::env::temp_dir().join(format!("frlg-fr59-src-{}", std::process::id()));
        let source = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let pkg = std::env::temp_dir().join(format!("frlg-fr59-pkg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&pkg);
        snapshot_package(&source, &pkg).unwrap();
        let entry_path = pkg.join(Entry::Formal.file_name());
        let original = fs::read_to_string(&entry_path).unwrap();
        fs::write(
            &entry_path,
            format!(
                "EXTERN FUNC advance($n:INT):INT FROM 'registered'\nA 30\n$xyz = advance(1)\n{original}"
            ),
        )
        .unwrap();
        let rig = Rig::new("fr59-frlg", Some(None));
        let cmd = json!({
            "packageDir": pkg.to_string_lossy(),
            "entry": "formal",
            "request": {
                "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        });
        let elig = rig
            .gateway
            .request("frlg.eligibility", cmd.clone())
            .unwrap();
        assert_eq!(elig["canRun"], false, "{elig}");
        assert!(
            elig["reason"]
                .as_str()
                .unwrap()
                .contains("registered.advance"),
            "{elig}"
        );
        let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
        let wire = serde_json::to_value(&err).unwrap();
        assert!(
            wire["message"]
                .as_str()
                .unwrap()
                .contains("registered.advance"),
            "{wire}"
        );
        assert_eq!(rig.presses(), 0);
        // FRLG-01 / FR-59：未登记指纹的用户脚本不能直接声明本应用生成入口的能力。
        for name in ["反查下一帧", "等待开场"] {
            fs::write(
                &entry_path,
                format!(
                    "EXTERN FUNC {name}($n:INT):INT FROM 'frlg'
A 30
$xyz = {name}(1)
{original}"
                ),
            )
            .unwrap();
            let elig = rig
                .gateway
                .request("frlg.eligibility", cmd.clone())
                .unwrap();
            assert_eq!(elig["canRun"], false, "{elig}");
            let reason = format!("frlg.{name}");
            assert!(elig["reason"].as_str().unwrap().contains(&reason), "{elig}");
            let error = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
            assert!(
                serde_json::to_value(error).unwrap()["message"]
                    .as_str()
                    .unwrap()
                    .contains(&reason)
            );
            assert_eq!(rig.presses(), 0);
        }
        let _ = fs::remove_dir_all(&pkg);
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&synthetic);
        }
    }

    /// FR-60：磁盘旧设置残留 `japaneseStarter: true` 时，保存其他选项不被合并值锁死；
    /// 玩家显式提交开启仍会被拒绝，未知扩展字段保留。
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
                    "future": {"keep": 1}
                }
            })
            .to_string(),
        )
        .unwrap();
        rig.gateway
            .request(
                "frlg.saveSettings",
                json!({"settings": {"options": {"falseSwipe": true}}}),
            )
            .unwrap();
        let saved = rig.gateway.request("frlg.settings", json!({})).unwrap();
        assert_eq!(saved["options"]["falseSwipe"], true);
        assert_eq!(saved["options"]["future"], json!({"keep": 1}));
        // 客户端主动提交开启仍被拒绝。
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

    /// FR-61：未参与运行的 `lib/seed_backup/` 大备份文件不阻断启动，也不会被复制到运行目录，
    /// 资格与启动结论一致。
    #[test]
    fn fr61_oversized_seed_backup_does_not_block_start_or_get_copied() {
        let synthetic = std::env::temp_dir().join(format!("frlg-fr61-src-{}", std::process::id()));
        let source = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let pkg = std::env::temp_dir().join(format!("frlg-fr61-pkg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&pkg);
        snapshot_package(&source, &pkg).unwrap();
        let backup = pkg.join("lib").join("seed_backup").join("table.bak");
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        let file = fs::File::create(&backup).unwrap();
        file.set_len(frlg_automation::package::MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        let rig = Rig::new("fr61", Some(None));
        let cmd = json!({
            "packageDir": pkg.to_string_lossy(),
            "entry": "formal",
            "request": {
                "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        });
        let elig = rig
            .gateway
            .request("frlg.eligibility", cmd.clone())
            .unwrap();
        assert_eq!(elig["canRun"], true, "{elig}");
        let started = rig.gateway.request("frlg.run", cmd).unwrap();
        let out = PathBuf::from(started["project"].as_str().unwrap());
        assert!(!out.join("lib").join("seed_backup").exists());
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
        let _ = fs::remove_dir_all(&pkg);
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&synthetic);
        }
    }

    /// FR-62：两种入口编译后都以 `main.ecs` 作为入口文件名（与运行目录落盘文件一致），
    /// 报错位置指向 `main.ecs` 而非已删除的原模板名，库内错误仍保留库名。
    #[test]
    fn fr62_compiled_project_reports_main_ecs_for_both_entries_and_keeps_library_names() {
        let synthetic = std::env::temp_dir().join(format!("frlg-fr62-src-{}", std::process::id()));
        let source = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let summary = sample_summary();
        let options = RunOptions::default();
        for entry in [Entry::Formal, Entry::Timeline] {
            let texts = project_texts(&source, entry, &summary, &options, None).unwrap();
            let (bundle, program) = compile_project(&source, entry, &texts, false).unwrap();
            assert_eq!(bundle.entry, "main.ecs", "{entry:?}");
            let mut bad_main = bundle.clone();
            bad_main.main = ecs_assets::TextDocument::new(
                "WAIT 1\nEXTERN FUNC advance($n:INT):INT FROM 'registered'\n$x = advance(1)\n"
                    .to_owned(),
            );
            let bad_prog = compile_bundle(&bad_main).unwrap();
            let err = bad_prog
                .check_external_capabilities(&["@builtin.OCR"])
                .unwrap_err();
            assert_eq!(
                (err.location.file.as_str(), err.location.line),
                ("main.ecs", 3)
            );
            let mut bad_lib = bundle;
            let lib_name = bad_lib.libraries[0].0.clone();
            bad_lib.libraries[0].1 =
                ecs_assets::TextDocument::new("FUNC _fr62(): INT\nRETURN 1 / 'x'\nENDFUNC\n");
            let err = compile_bundle(&bad_lib).unwrap_err();
            assert_eq!(err.location.file, lib_name, "{err:?}");
            assert!(
                program
                    .external_references()
                    .iter()
                    .all(|(_, l)| l.file != entry.file_name()),
                "{entry:?}"
            );
        }
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&synthetic);
        }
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
            fn frlg_stop_requested(&self, run: u64) -> bool {
                run != 0 && self.stop_run.load(Ordering::Acquire) == run
            }
        }

        let synthetic = std::env::temp_dir().join(format!("frlg-fr63-src-{}", std::process::id()));
        let source = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let stop_run = Arc::new(AtomicU64::new(0));
        let slot_for_host = Arc::clone(&stop_run);
        let rig = Rig::with("fr63", Some(None), move |opts| {
            opts.host = Arc::new(StopSlotHost {
                inner: crate::HeadlessHostPorts::default(),
                stop_run: slot_for_host,
            });
        });
        let cmd = json!({
            "packageDir": source.to_string_lossy(),
            "entry": "formal",
            "request": {
                "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        });

        // 1. 交错 A：读包准备期（手柄已预留、尚未交接）收到绑定本次运行的 Esc 停止请求 -> STOPPED、零按键。
        let slot_a = Arc::clone(&stop_run);
        let captured_run1 = Arc::new(AtomicU64::new(0));
        let cap1 = Arc::clone(&captured_run1);
        *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let run = gw.stoppable_frlg_run().expect("准备期应暴露运行编号");
            cap1.store(run, Ordering::Release);
            slot_a.store(run, Ordering::Release);
            gw.stop_frlg_run(run);
        }));
        let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
        assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
        assert_eq!(rig.presses(), 0);
        assert!(rig.gateway.stoppable_frlg_run().is_none());

        // 2. 交错 B：手柄已预留、交接前分发尚未出队，仅宿主原子槽已置位本次运行 -> STOPPED、零按键。
        let slot_b = Arc::clone(&stop_run);
        let cap1_check = Arc::clone(&captured_run1);
        *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let run = gw.stoppable_frlg_run().expect("已预留阶段仍保留同运行编号");
            assert!(run > cap1_check.load(Ordering::Acquire));
            slot_b.store(run, Ordering::Release);
        }));
        let err = rig.gateway.request("frlg.run", cmd.clone()).unwrap_err();
        assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
        assert_eq!(rig.presses(), 0);

        // 3. 随后新一轮启动期间收到上轮编号的迟到 stop_frlg_run(run1) -> 不受影响、正常启动。
        let stale_run = captured_run1.load(Ordering::Acquire);
        *rig.gateway.frlg.read_package_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let current = gw.stoppable_frlg_run().expect("新一轮应有更大运行编号");
            assert!(current > stale_run);
            gw.stop_frlg_run(stale_run);
        }));
        let started = rig.gateway.request("frlg.run", cmd).unwrap();
        assert!(started["project"].as_str().is_some());
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&synthetic);
        }
    }

    /// FR-63（R.4、AUT.1/2）：补测两个靠后检查点——
    /// 1) 最后一次 `ticket.check()` 返回未停止后、取得动作租约并发布运行态前置位同轮宿主停止槽，
    ///    `frlg.run` 必须释放租约与预留并返回 `STOPPED`，零游戏键且下一轮可正常启动；
    /// 2) 首键 `EditorGamepad::apply` 进入 `guard()` 读钟时、视频检查前置位同轮宿主停止槽，
    ///    必须拦下非中立报文、零游戏键并安全归中，对照组无停止时确实发出首键 A。
    #[test]
    fn fr63_late_host_stop_between_check_acquire_and_first_key_guard_sends_zero_keys() {
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

        struct LateStopHost {
            inner: crate::HeadlessHostPorts,
            stop_run: Arc<AtomicU64>,
            /// 大于 0 时倒数 `frlg_stop_requested` 调用次数；减到 0 的那一次返回 false 并立刻置位同轮停止槽，
            /// 精确固定「最后一次 `ticket.check()` 读到未停止之后、取得动作租约之前」的顺序。
            arm_after_check_countdown: Arc<AtomicUsize>,
            /// 标记已进入工作线程后计数 `frlg_stop_requested` 调用，供时钟在首键 `guard()` 内精准置位。
            in_worker: Arc<AtomicBool>,
            worker_stop_checks: Arc<AtomicUsize>,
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
            fn frlg_stop_requested(&self, run: u64) -> bool {
                if self.in_worker.load(Ordering::Acquire) {
                    self.worker_stop_checks.fetch_add(1, Ordering::AcqRel);
                }
                if run != 0 && self.stop_run.load(Ordering::Acquire) == run {
                    return true;
                }
                if run != 0 {
                    let prev = self
                        .arm_after_check_countdown
                        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
                    if prev == Ok(1) {
                        self.stop_run.store(run, Ordering::Release);
                    }
                }
                false
            }
        }

        struct GuardStopClock {
            base: std::time::Instant,
            armed: Arc<AtomicBool>,
            calls_after_prepare: Arc<AtomicUsize>,
            target_run: Arc<AtomicU64>,
            stop_run: Arc<AtomicU64>,
        }
        impl arbiter::Clock for GuardStopClock {
            fn now_ms(&self) -> u64 {
                // prepared_hook 之后只数脚本工作线程（frlg-script）的读钟：第 1 次在 ScriptRuntime::new，
                // 第 2 次在工作线程首轮循环顶部的 guard()，第 3 次精确落在首键 EditorGamepad::apply 内部
                // 调用 guard() 读钟、视频复核之前。合成视频源的采集线程按帧读同一时钟，计入它会让置位时刻
                // 随调度漂移，负载高时甚至落在入口取得租约之后、发布运行态之前，使本该启动的一轮返回 STOPPED。
                if self.armed.load(Ordering::Acquire)
                    && std::thread::current().name() == Some("frlg-script")
                {
                    let call = self.calls_after_prepare.fetch_add(1, Ordering::AcqRel) + 1;
                    if call == 3 {
                        let run = self.target_run.load(Ordering::Acquire);
                        if run != 0 {
                            self.stop_run.store(run, Ordering::Release);
                        }
                    }
                }
                self.base.elapsed().as_millis() as u64
            }
        }

        let pkg = std::env::temp_dir().join(format!("frlg-fr63-late-{}", std::process::id()));
        let _ = fs::remove_dir_all(&pkg);
        frlg_automation::testkit::write_synthetic_package(&pkg).unwrap();
        // FR-63：已登记的合成包首行发 A 30，无停止时必须产生非中立报文。

        let stop_run = Arc::new(AtomicU64::new(0));
        let countdown = Arc::new(AtomicUsize::new(0));
        let in_worker = Arc::new(AtomicBool::new(false));
        let calls_after_prepare = Arc::new(AtomicUsize::new(0));
        let target_run = Arc::new(AtomicU64::new(0));

        let host = Arc::new(LateStopHost {
            inner: crate::HeadlessHostPorts::default(),
            stop_run: Arc::clone(&stop_run),
            arm_after_check_countdown: Arc::clone(&countdown),
            in_worker: Arc::clone(&in_worker),
            worker_stop_checks: Arc::new(AtomicUsize::new(0)),
        });
        let clock = Arc::new(GuardStopClock {
            base: std::time::Instant::now(),
            armed: Arc::clone(&in_worker),
            calls_after_prepare: Arc::clone(&calls_after_prepare),
            target_run: Arc::clone(&target_run),
            stop_run: Arc::clone(&stop_run),
        });
        let rig = Rig::with("fr63-late", Some(None), move |opts| {
            opts.host = host;
            opts.clock = Some(clock);
        });
        let cmd = json!({
            "packageDir": pkg.to_string_lossy(),
            "entry": "formal",
            "request": {
                "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        });

        // 检查点 1：prepared_hook 之后有两次 ticket.check()（frlg_run 与 start_script_bundle 租约前），
        // 在第 2 次读到 false 后、取得动作租约前置位同轮停止槽，必须返回 STOPPED、零按键且释放预留。
        let cd1 = Arc::clone(&countdown);
        *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |_| {
            cd1.store(2, Ordering::Release);
        }));
        let checkpoint1 = rig.gateway.request("frlg.run", cmd.clone());
        let checkpoint1_ok = match checkpoint1 {
            Err(err) => {
                assert_eq!(serde_json::to_value(&err).unwrap()["code"], "STOPPED");
                assert_eq!(rig.presses(), 0, "检查点 1 不得发出游戏键: {:?}", rig.trail());
                assert!(rig.gateway.stoppable_frlg_run().is_none());
                assert!(!rig.gateway.controller.output().automation_reserved);
                assert!(!rig.gateway.controller.output().lease_active);
                true
            }
            Ok(_) => {
                rig.wait_idle();
                false
            }
        };
        let run1_stopped = stop_run.load(Ordering::Acquire);
        assert!(run1_stopped > 0);
        let presses_before_cp2 = rig.presses();

        // 检查点 2：首键 `EditorGamepad::apply` 进入 `guard()` 读钟时置位同轮停止槽，
        // 不得下发非中立报文，最后归中结束且不误杀下一轮。
        let in_w = Arc::clone(&in_worker);
        let t_run = Arc::clone(&target_run);
        let c_prep = Arc::clone(&calls_after_prepare);
        *rig.gateway.frlg.prepared_hook.lock().unwrap() = Some(Box::new(move |gw| {
            let run = gw.stoppable_frlg_run().expect("应有运行编号");
            assert!(run > run1_stopped);
            t_run.store(run, Ordering::Release);
            c_prep.store(0, Ordering::Release);
            in_w.store(true, Ordering::Release);
            // 模拟采集线程在交接前连读三次同一时钟（负载高时实际出现的顺序）：
            // 这些读钟不属于脚本工作线程，不得提前置位停止槽，本轮仍须正常启动。
            let clock = Arc::clone(&gw.clock);
            std::thread::Builder::new()
                .name("video-capture".into())
                .spawn(move || {
                    for _ in 0..3 {
                        clock.now_ms();
                    }
                })
                .unwrap()
                .join()
                .unwrap();
        }));
        let started = rig.gateway.request("frlg.run", cmd.clone()).unwrap();
        assert!(started["project"].as_str().is_some());
        let state = rig.wait_idle();
        in_worker.store(false, Ordering::Release);
        assert_eq!(state["status"], "idle", "{state}");
        assert!(state["error"].is_null(), "{state}");
        let cp2_presses = rig.presses() - presses_before_cp2;
        let last = rig
            .trail()
            .into_iter()
            .rev()
            .find(|row| row.starts_with("VIRTUAL-EASYCON:"))
            .unwrap();
        assert!(last.ends_with(NEUTRAL), "收尾应归中: {last}");

        // 统一断言两个检查点，便于修复前一次观察到两处缺口。
        assert!(
            checkpoint1_ok && cp2_presses == 0,
            "checkpoint1_stopped={checkpoint1_ok}, cp2_presses={cp2_presses}, trail={:?}",
            rig.trail()
        );

        // 对照：新的一轮无同轮停止（且保留旧轮 stop_run 残留）应正常启动并实际发出首键 A。
        target_run.store(0, Ordering::Release);
        let presses_before_ctrl = rig.presses();
        let started = rig.gateway.request("frlg.run", cmd).unwrap();
        assert!(started["project"].as_str().is_some());
        rig.wait_idle();
        assert_eq!(
            rig.presses() - presses_before_ctrl,
            1,
            "无同轮停止的对照轮应正常发出首键 A: {:?}",
            rig.trail()
        );

        let _ = fs::remove_dir_all(&pkg);
    }

    /// FR-66：ImgLabel 下无关超限备份（ZIP/子目录）不阻断包检、资格与运行且不复制到运行快照；
    /// 必要 `.IL` 文件在 16 MiB 上限与上限加一边界上三入口结论一致。
    #[test]
    fn fr66_unrelated_label_backups_are_ignored_and_necessary_labels_share_limit_across_entries() {
        let synthetic = std::env::temp_dir().join(format!("frlg-fr66-src-{}", std::process::id()));
        let source = match std::env::var_os("FRLG_SCRIPT_PACKAGE") {
            Some(package) => PathBuf::from(package),
            None => {
                let _ = fs::remove_dir_all(&synthetic);
                frlg_automation::testkit::write_synthetic_package(&synthetic).unwrap();
                synthetic.clone()
            }
        };
        let pkg = std::env::temp_dir().join(format!("frlg-fr66-pkg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&pkg);
        snapshot_package(&source, &pkg).unwrap();

        // 放入超过 16 MiB 的无关 ZIP 与子目录备份。
        fs::File::create(pkg.join("ImgLabel").join("labels-backup.zip"))
            .unwrap()
            .set_len(frlg_automation::package::MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        let nested = pkg.join("ImgLabel").join("backup").join("old.IL");
        fs::create_dir_all(nested.parent().unwrap()).unwrap();
        fs::File::create(&nested)
            .unwrap()
            .set_len(frlg_automation::package::MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();

        let rig = Rig::new("fr66", Some(None));
        let cmd = json!({
            "packageDir": pkg.to_string_lossy(),
            "entry": "formal",
            "request": {
                "game": "fr_nx", "sid": 38448, "method": "All Wild Methods",
                "category": "Grass", "location": "Cerulean Cave 1F", "pokemon": "Golbat",
                "minAdvances": 3000, "directMode": true, "directSeed": "7422",
                "directAdvances": 25296,
            },
            "options": {},
        });
        let report = rig
            .gateway
            .request("frlg.package", json!({"packageDir": pkg.to_string_lossy()}))
            .unwrap();
        assert!(report["problem"].is_null(), "{report}");
        let elig = rig
            .gateway
            .request("frlg.eligibility", cmd.clone())
            .unwrap();
        assert_eq!(elig["canRun"], true, "{elig}");
        let started = rig.gateway.request("frlg.run", cmd.clone()).unwrap();
        let out = PathBuf::from(started["project"].as_str().unwrap());
        assert!(!out.join("ImgLabel").join("labels-backup.zip").exists());
        assert!(!out.join("ImgLabel").join("backup").exists());
        rig.gateway.request("scripts.stop", json!({})).unwrap();
        rig.wait_idle();
        let presses_before_reject = rig.presses();

        // 必要文件（ImgLabel 直接子级 .IL）超过 16 MiB 时，包检、资格与运行三入口一致拒绝。
        let oversized_il = pkg.join("ImgLabel").join("oversized-unreferenced.IL");
        fs::File::create(&oversized_il)
            .unwrap()
            .set_len(frlg_automation::package::MAX_SCRIPT_FILE_BYTES + 1)
            .unwrap();
        let report = rig
            .gateway
            .request("frlg.package", json!({"packageDir": pkg.to_string_lossy()}))
            .unwrap();
        assert!(
            report["problem"]
                .as_str()
                .is_some_and(|m| m.contains("脚本文件过大")),
            "{report}"
        );
        let elig = rig
            .gateway
            .request("frlg.eligibility", cmd.clone())
            .unwrap();
        assert_eq!(elig["canRun"], false, "{elig}");
        assert_eq!(elig["code"], "PACKAGE_INVALID", "{elig}");
        let err = rig.gateway.request("frlg.run", cmd).unwrap_err();
        let wire = serde_json::to_value(&err).unwrap();
        assert_eq!(wire["code"], "PACKAGE_INVALID", "{wire}");
        assert_eq!(rig.presses(), presses_before_reject);

        let _ = fs::remove_dir_all(&pkg);
        if std::env::var_os("FRLG_SCRIPT_PACKAGE").is_none() {
            let _ = fs::remove_dir_all(&synthetic);
        }
    }
}
