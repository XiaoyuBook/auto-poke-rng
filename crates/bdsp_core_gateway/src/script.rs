//! 脚本编辑、交互执行与手柄输入录制。

use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use arbiter::{CancelToken, InteractivePermit};
use bdsp_actions::script_bridge::{LeaseGamepadSink, VisionLabelEvaluator};
use bdsp_automation::scripts::{replace_save_layout, uses_save_layout};
use controller_port::{
    ControllerLease, ControllerPort, HatDir, ManualInputChange, ManualTap, NeutralReceipt,
    SwitchButton, SwitchReport,
};
use ecs_assets::{ScriptRepository, TextDocument};
use ecs_runtime::{
    AdapterError, GamepadSink, RuntimeClock, ScriptBundle, ScriptInput, ScriptProgress,
    ScriptRecorder, ScriptRunState, ScriptRuntime, ScriptStatus, StickSide, compile_bundle,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use table_and_logs::{LogLevel, LogMessage};

use crate::{CoreGateway, GatewayError, decode};

pub(crate) struct ScriptState(Mutex<ScriptSession>);

impl ScriptState {
    pub(crate) fn new(taps: mpsc::Receiver<ManualTap>) -> Self {
        Self(Mutex::new(ScriptSession {
            runtime: ScriptRunState::default(),
            active: None,
            recording: Recording::Off,
            pad_generation: 0,
            pad_open: false,
            pad_first_edge: None,
            pad_open_reported: false,
            pad_dom: [0; 4],
            taps,
            preparing: None,
            next_frlg_run: 0,
        }))
    }
}

/// 火红叶绿运行的准备阶段：从受理请求并预留手柄，到交给工作线程为止（FR-16、AUT.2）。
struct Preparing {
    run: u64,
    cancelled: Arc<AtomicBool>,
}

/// 一次火红叶绿运行请求的凭据：运行编号、取消标志、请求时的视频代与控制器连接代，
/// 以及受理时就占住的交互工具槽和控制器预留（FR-27、AUT.2）。
///
/// 准备期间 `scripts.stop`、宿主紧停（Esc）、断开或更换伊机控、关窗排空都会置位取消标志；
/// 编辑器脚本、录制、测种与 OCR 被工具槽挡住，手动串口被预留封住。交接时在脚本会话锁内先复核
/// 同一次请求，复核通过才从预留取得动作租约，之后由工作线程的取消令牌接管。
/// 凭据未交接就被丢弃时，准备登记、工具槽和预留随之撤销。
pub(crate) struct FrlgTicket<'a> {
    gateway: &'a CoreGateway,
    video: crate::frlg::VideoWatch,
    subscription: Option<video_hub::PublishGuard<'a>>,
    run: u64,
    cancelled: Arc<AtomicBool>,
    pub(crate) video_generation: u64,
    pub(crate) controller_generation: u64,
    permit: Option<InteractivePermit>,
    controller: Option<ControllerPort>,
    armed: bool,
}

impl FrlgTicket<'_> {
    /// 读包与检查期间的轻量复核（FR-46）：未被停止、视频与伊机控的代数均未变化。
    /// 尚未连接设备时不会提前报缺少设备，由 [`Self::check`] 在接管前统一核对。
    pub(crate) fn check_alive(&self) -> Result<(), GatewayError> {
        let stopped = || GatewayError::coded("STOPPED", "已停止，本次运行未启动。");
        // 先检查具体设备换代，再检查取消标志与工具槽令牌（重连会同时置位取消标志），
        // 确保断线重连透出准确的设备原因（FR-46）。
        let output = self.gateway.controller.output();
        if output.connection_generation != self.controller_generation {
            return Err(GatewayError::coded(
                "CONTROLLER_LOST",
                "伊机控在准备期间断开或重连，本次运行未启动。",
            ));
        }
        if self.gateway.frames.generation() != self.video_generation {
            return Err(GatewayError::coded(
                "VIDEO_UNAVAILABLE",
                "视频在准备期间断开或换源，本次运行未启动。",
            ));
        }
        self.video
            .check()
            .map_err(|reason| GatewayError::coded("VIDEO_UNAVAILABLE", reason))?;
        // FR-63：无锁复核宿主钩子是否已为本次运行收到 Esc，即使分发线程仍在休眠也须在首键前拦截。
        if self.gateway.host.frlg_stop_requested(self.run) {
            self.cancelled.store(true, Ordering::Release);
        }
        if self.cancelled.load(Ordering::Acquire) {
            return Err(stopped());
        }
        if self
            .permit
            .as_ref()
            .is_some_and(|permit| permit.cancel_token().is_cancelled())
        {
            return Err(stopped());
        }
        Ok(())
    }

    /// 同一次请求仍然有效：未被停止，视频仍是请求时那一代并有 1920×1080 画面，
    /// 伊机控仍是请求时那一次连接。
    pub(crate) fn check(&self) -> Result<(), GatewayError> {
        self.check_alive()?;
        let output = self.gateway.controller.output();
        if output.baud_rate.is_none() || output.connection_generation != self.controller_generation
        {
            return Err(GatewayError::coded(
                "CONTROLLER_LOST",
                "伊机控在准备期间断开或重连，本次运行未启动。",
            ));
        }
        crate::frlg::check_video(self.gateway.frames.as_ref(), self.video_generation)
            .map_err(|reason| GatewayError::coded("VIDEO_UNAVAILABLE", reason))
    }
}

impl Drop for FrlgTicket<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        {
            // 展开中也要撤销登记：锁中毒时取回内容，避免在 Drop 里二次 panic。
            let mut session = self
                .gateway
                .script
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if session
                .preparing
                .as_ref()
                .is_some_and(|p| p.run == self.run)
            {
                session.preparing = None;
            }
        }
        // 预留在会话锁外释放；工具槽释放后刷新活动状态。
        self.controller = None;
        if let Some(permit) = self.permit.take() {
            permit.complete();
        }
        self.gateway.sync_activity();
    }
}

struct ScriptSession {
    runtime: ScriptRunState,
    active: Option<ScriptWorker>,
    recording: Recording,
    pad_generation: u64,
    pad_open: bool,
    // 尚待写入首报的窗口边沿分界。宿主和页内输入共享编号器，同毫秒重开也能隔离旧边沿。
    pad_first_edge: Option<u64>,
    pad_open_reported: bool,
    // 主窗/浮窗各两类；只累计验收观察，不保存输入内容。
    pad_dom: [u32; 4],
    taps: mpsc::Receiver<ManualTap>,
    /// 准备中的火红叶绿运行。与 `active` 互斥。
    preparing: Option<Preparing>,
    next_frlg_run: u64,
}

struct ScriptWorker {
    cancel: CancelToken,
    commands: mpsc::Sender<Control>,
    /// 火红叶绿流程按毫秒定 Seed，阶段监督也按宿主时钟计时，运行中只能停止不能暂停。
    pausable: bool,
    /// 火红叶绿运行编号（与准备期 `Preparing::run` 共用同一单调编号，FR-15、FR-63）。
    frlg_run: Option<u64>,
}

// SPEC-LOCK：一次 poll 可先松开到期按键再执行下一条，恢复时也会连续重发按键。
// 每次实际输出前检查本次运行的停止信号。被抑制的抬键由真实租约在释放时统一归中。
// `guard` 是运行附加的发键前提（火红叶绿：视频仍可用、无阶段故障）。不满足时以适配器错误
// 终止脚本，之后只剩租约释放时的归中清理。
type FirstInput<'a> =
    dyn FnMut(&mut LeaseGamepadSink, &ScriptInput) -> Result<(), AdapterError> + 'a;

struct EditorGamepad<'a> {
    first: Option<&'a mut FirstInput<'a>>,
    cancel: &'a CancelToken,
    pad: LeaseGamepadSink,
    guard: &'a dyn Fn() -> Result<(), AdapterError>,
    host_stop: &'a dyn Fn() -> bool,
}

impl GamepadSink for EditorGamepad<'_> {
    fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
        if (self.host_stop)() {
            let _ = self.cancel.cancel();
        }
        if self.cancel.is_cancelled() {
            return Ok(());
        }
        // 松键与摇杆回中只会让手柄更安全：故障收尾的清理不能被同一个故障拦下，
        // 否则错误信息会多出误导性的“释放失败”（FR-40）。
        let release = matches!(input, ScriptInput::Button { pressed: false, .. })
            || matches!(input, ScriptInput::Stick { x: 128, y: 128, .. });
        if !release {
            (self.guard)()?;
            // FR-63 / AUT.1：guard 读钟或复核视频期间可能已写入宿主停止槽或取消令牌，
            // 非中立报文提交前再次复核，避免异步分发未赶到时仍下发首键。
            if (self.host_stop)() {
                let _ = self.cancel.cancel();
            }
            if self.cancel.is_cancelled() {
                return Ok(());
            }
        }
        if let Some(first) = self.first.take() {
            return first(&mut self.pad, input);
        }
        self.pad.apply(input)
    }

    fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
        self.pad.neutral_for_pause()
    }

    fn release_after_run(&mut self, attempted: bool, neutral: bool) -> Result<(), AdapterError> {
        self.pad.release_after_run(attempted, neutral)
    }
}

// FRLG-01：两种工作都由同一个控制器租约和停止槽服务，原生校准不构造脚本或解释器。
enum Work {
    Script {
        bundle: Box<(ScriptBundle, ecs_runtime::ScriptProgram)>,
        frlg: Option<crate::frlg::FrlgScriptHooks>,
    },
    Calibration {
        job: Box<crate::frlg::native::Calibration>,
        hooks: crate::frlg::FrlgRunHooks,
    },
}

enum Control {
    Pause,
    Resume(String, mpsc::SyncSender<Value>),
}

#[derive(Default)]
enum Recording {
    #[default]
    Off,
    On(Tape),
    Paused,
}

struct Tape {
    recorder: ScriptRecorder,
    started_ms: u64,
    started_edge: u64,
    last_ms: u64,
    hat: HatDir,
    generation: u64,
}

#[derive(Clone, Copy)]
struct RecordingCutoff {
    edge_seq: u64,
    at_ms: u64,
}

#[derive(Deserialize)]
struct PathRequest {
    path: String,
}

#[derive(Deserialize)]
struct TextRequest {
    text: String,
}

#[derive(Deserialize)]
struct EditRequest {
    path: String,
    text: String,
}

#[derive(Deserialize)]
struct RecordRequest {
    action: String,
}

struct ScriptClock<'a>(&'a dyn arbiter::Clock);

impl RuntimeClock for ScriptClock<'_> {
    fn now_ms(&self) -> u64 {
        self.0.now_ms()
    }
}

impl CoreGateway {
    pub(crate) fn request_script(
        &self,
        command: &str,
        payload: Value,
    ) -> Result<Value, GatewayError> {
        match command {
            "scripts.list" => {
                let repository = self.script_repository();
                let builtin = ScriptRepository::new(&self.scripts_dir, &self.scripts_dir);
                let paths = repository.list().map_err(GatewayError::from_error)?;
                let mut list = Vec::with_capacity(paths.len());
                for path in paths {
                    let doc = repository.read(&path).map_err(GatewayError::from_error)?;
                    let params = doc
                        .parameters()
                        .into_iter()
                        .map(|parameter| {
                            let value = parameter
                                .value
                                .parse::<i64>()
                                .ok()
                                .filter(|number| number.unsigned_abs() <= 9_007_199_254_740_991)
                                .map_or_else(|| json!(parameter.value), |number| json!(number));
                            (parameter.name, value)
                        })
                        .collect::<Map<String, Value>>();
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    list.push(json!({"path":path,"name":name,"category":script_category(&path),"params":params,"builtin":builtin.read(&path).is_ok()}));
                }
                return Ok(json!(list));
            }
            "scripts.read" => {
                let request: PathRequest = decode(payload)?;
                let doc = self
                    .script_repository()
                    .read(&request.path)
                    .map_err(GatewayError::from_error)?;
                return Ok(json!({"text":doc.text()}));
            }
            "scripts.save" => {
                let request: EditRequest = decode(payload)?;
                let repository = self.script_repository();
                let doc = match repository.read(&request.path) {
                    Ok(mut doc) => {
                        doc.replace_text(&request.text);
                        doc
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        TextDocument::new(request.text)
                    }
                    Err(error) => return Err(GatewayError::from_error(error)),
                };
                repository
                    .save(&request.path, &doc)
                    .map_err(GatewayError::from_error)?;
            }
            "scripts.run" => self.start_editor_script(decode(payload)?)?,
            "scripts.pause" => {
                let mut session = self.script.0.lock().unwrap();
                if session
                    .active
                    .as_ref()
                    .is_some_and(|active| !active.pausable)
                {
                    return Err(GatewayError::coded(
                        "NOT_PAUSABLE",
                        "火红叶绿流程按毫秒定 Seed，运行中不能暂停，只能停止。",
                    ));
                }
                if session.runtime.status == ScriptStatus::Running
                    && let Some(active) = &session.active
                {
                    active
                        .commands
                        .send(Control::Pause)
                        .map_err(GatewayError::from_error)?;
                    session.runtime.status = ScriptStatus::Pausing;
                    self.emit(session.event());
                }
            }
            "scripts.resume" => {
                let request: TextRequest = decode(payload)?;
                let (reply, received) = mpsc::sync_channel(1);
                {
                    let session = self.script.0.lock().unwrap();
                    let Some(active) = session
                        .active
                        .as_ref()
                        .filter(|_| session.runtime.status == ScriptStatus::Paused)
                    else {
                        return Ok(resume_failure("脚本尚未暂停。"));
                    };
                    if active
                        .commands
                        .send(Control::Resume(request.text, reply))
                        .is_err()
                    {
                        return Ok(resume_failure("脚本已停止。"));
                    }
                }
                return Ok(received
                    .recv()
                    .unwrap_or_else(|_| resume_failure("脚本已停止。")));
            }
            "scripts.stop" => {
                let mut session = self.script.0.lock().unwrap();
                // 准备中的火红叶绿运行也可停止：交接时复核取消标志，不会再启动（FR-16）。
                if let Some(preparing) = &session.preparing {
                    preparing.cancelled.store(true, Ordering::Release);
                }
                if let Some(active) = &session.active
                    && active.cancel.cancel()
                {
                    session.runtime.status = ScriptStatus::Stopping;
                    self.emit(session.event());
                }
            }
            "scripts.record" => {
                let request: RecordRequest = decode(payload)?;
                self.set_recording(&request.action)?;
            }
            _ => return Err(GatewayError::new("未知的脚本命令。")),
        }
        Ok(Value::Null)
    }

    pub(crate) fn script_runtime_state(&self) -> ScriptRunState {
        self.script.0.lock().unwrap().runtime.clone()
    }

    /// 交互脚本的工作线程是否仍在运行（收尾完成前为真）。
    #[cfg(test)]
    pub(crate) fn script_active(&self) -> bool {
        self.script.0.lock().unwrap().active.is_some()
    }

    /// 同一把锁下检查是否已空闲并读取终态快照，避免两次加锁之间线程退出返回陈旧 `running`（FR-55）。
    #[cfg(test)]
    pub(crate) fn script_state_if_idle(&self) -> Option<Value> {
        let session = self.script.0.lock().unwrap();
        session
            .active
            .is_none()
            .then(|| session.event()["state"].clone())
    }

    pub(crate) fn script_snapshot_event(&self) -> Value {
        self.script.0.lock().unwrap().event()
    }

    pub(crate) fn script_repository(&self) -> ScriptRepository {
        ScriptRepository::new(&self.scripts_dir, self.config_dir.join("script-overrides"))
    }

    fn start_editor_script(&self, request: EditRequest) -> Result<(), GatewayError> {
        let bundle = {
            let _labels = self.labels.lock_files();
            self.script_repository()
                .bundle_document(&request.path, TextDocument::new(request.text))
                .map_err(GatewayError::from_error)?
        };
        let mut program = compile_bundle(&bundle).map_err(GatewayError::from_error)?;
        // FR-59：编辑器脚本不绑定宿主外部能力，在接管手柄与发键前拦截 OCR 及外部函数。
        program
            .check_external_capabilities(&[])
            .map_err(GatewayError::from_error)?;
        if uses_save_layout(&program) {
            let layout = self.active_save_layout()?;
            replace_save_layout(&mut program, &layout);
        }
        self.start_script_bundle(bundle, program, None)
    }

    /// 受理一次火红叶绿运行：首次阻塞操作前登记可取消的启动请求及请求时的设备代，
    /// 随即接管手动输入并按当前连接代预留控制器（FR-46、AUT.1、AUT.2、SPEC-LOCK 同口径）。
    ///
    /// 受理即视为流程开始：读包、快照、补丁与编译期间手柄已被本次运行独占，虚拟手柄、
    /// 编辑器脚本与录制都不能插入按键，宿主键盘按自动任务的锁定态处理 Esc。
    /// 伊机控未连接时直接拒绝，不读包；视频画面在交接前由 [`FrlgTicket::check`] 复核。
    /// 失败或凭据未交接就被丢弃时，准备登记、工具槽和预留随凭据一起撤销。
    pub(crate) fn begin_frlg_prepare(&self) -> Result<FrlgTicket<'_>, GatewayError> {
        {
            let session = self.script.0.lock().unwrap();
            if session.active.is_some() || session.preparing.is_some() {
                return Err(GatewayError::coded(
                    "SCRIPT_BUSY",
                    "已有脚本在运行或准备中，请先停止。",
                ));
            }
        }
        // AUT.2：预留需要当前连接；未连接时在受理前拒绝，不登记、不读包。
        if self.controller.output().baud_rate.is_none() {
            return Err(GatewayError::new("请先连接伊机控。"));
        }
        let permit = self
            .arbiter
            .interactive_tools()
            .try_acquire()
            .map_err(crate::capture::interactive_admission_error)?;
        let controller_generation = self.controller.output().connection_generation;
        let video_generation = self.frames.generation();
        let video = crate::frlg::VideoWatch::default();
        let mut session = self.script.0.lock().unwrap();
        if session.active.is_some() || session.preparing.is_some() {
            return Err(GatewayError::coded(
                "SCRIPT_BUSY",
                "已有脚本在运行或准备中，请先停止。",
            ));
        }
        session.next_frlg_run += 1;
        let run = session.next_frlg_run;
        let cancelled = Arc::new(AtomicBool::new(false));
        session.preparing = Some(Preparing {
            run,
            cancelled: cancelled.clone(),
        });
        drop(session);
        self.sync_activity();
        let mut ticket = FrlgTicket {
            gateway: self,
            video,
            subscription: None,
            run,
            cancelled,
            video_generation,
            controller_generation,
            permit: Some(permit),
            controller: None,
            armed: true,
        };
        // AUT.1：注册首帧会触发 MJPG 解码。停止必须能在解码期间定位到同一请求。
        #[cfg(test)]
        if let Some(hook) = self.frlg.subscribe_hook.lock().unwrap().take() {
            hook(self);
        }
        ticket.subscription = ticket
            .video
            .subscribe(self.frames.as_ref(), video_generation)?;
        ticket.check_alive()?;
        self.reserve_frlg_controller(&mut ticket)?;
        Ok(ticket)
    }

    /// 受理时接管手动输入并预留控制器（FR-27、AUT.2）。登记之后、预留之前收到的停止、
    /// 伊机控换代或关窗排空都在这里拒绝，预留前后均不写游戏键。
    fn reserve_frlg_controller(&self, ticket: &mut FrlgTicket<'_>) -> Result<(), GatewayError> {
        #[cfg(test)]
        if let Some(hook) = self.frlg.takeover_hook.lock().unwrap().take() {
            hook(self);
        }
        ticket.check_alive()?;
        self.takeover()?;
        ticket.check_alive()?;
        let session = self.script.0.lock().unwrap();
        let current = session
            .preparing
            .as_ref()
            .is_some_and(|p| p.run == ticket.run);
        if ticket.gateway.host.frlg_stop_requested(ticket.run) {
            ticket.cancelled.store(true, Ordering::Release);
        }
        if !current || ticket.cancelled.load(Ordering::Acquire) {
            return Err(GatewayError::coded("STOPPED", "已停止，本次运行未启动。"));
        }
        // 与自动任务相同：按录制会话、控制器的顺序预留，换代即 ControllerLost。
        let controller = self
            .controller
            .reserve_for_automation(ticket.controller_generation)
            .map_err(GatewayError::from_error)?;
        ticket.controller = Some(controller);
        drop(session);
        self.sync_activity();
        Ok(())
    }

    /// 测试用：受理一次火红叶绿运行并立即做交接前复核（视频须有 1920×1080 画面），
    /// 相当于读包与编译瞬间完成的 `frlg.run` 准备阶段（FR-16、FR-27）。
    #[cfg(test)]
    pub(crate) fn begin_frlg_run(&self) -> Result<FrlgTicket<'_>, GatewayError> {
        let ticket = self.begin_frlg_prepare()?;
        ticket.check()?;
        Ok(ticket)
    }

    /// 火红叶绿是否在准备或运行（占用控制器预留的是它，而不是自动任务）。
    pub(crate) fn frlg_busy(&self) -> Option<&'static str> {
        let session = self.script.0.lock().unwrap();
        if session.preparing.is_some() {
            Some("preparing")
        } else if session
            .active
            .as_ref()
            .is_some_and(|active| active.frlg_run.is_some())
        {
            Some("running")
        } else {
            None
        }
    }

    /// 当前可被 Esc 取消的火红叶绿运行编号（准备期与运行期共用同一单调编号，FR-63）。
    /// 准备期自受理起已预留手柄，宿主键盘按锁定态接收 Esc，编号用于把 Esc 绑定到本次运行。
    pub fn stoppable_frlg_run(&self) -> Option<u64> {
        let session = self.script.0.lock().unwrap();
        session
            .preparing
            .as_ref()
            .map(|p| p.run)
            .or_else(|| session.active.as_ref().and_then(|active| active.frlg_run))
    }

    /// 按运行编号取消火红叶绿运行（准备中或运行中，FR-63）。
    /// 编号不匹配时直接忽略，确保上轮迟到的 Esc 不会误杀新一轮。
    pub fn stop_frlg_run(&self, run: u64) {
        let mut session = self.script.0.lock().unwrap();
        if let Some(preparing) = &session.preparing
            && preparing.run == run
        {
            preparing.cancelled.store(true, Ordering::Release);
        }
        if let Some(active) = &session.active
            && active.frlg_run == Some(run)
            && active.cancel.cancel()
        {
            session.runtime.status = ScriptStatus::Stopping;
            self.emit(session.event());
        }
    }

    /// 宿主紧停：取消发起时的火红叶绿运行，准备中或运行中均可（FR-15）。
    /// 只作用于此刻登记的那一次；之后的新请求有自己的取消标志和令牌，不受影响。
    pub(crate) fn stop_frlg_current(&self) {
        let mut session = self.script.0.lock().unwrap();
        if let Some(preparing) = &session.preparing {
            preparing.cancelled.store(true, Ordering::Release);
        }
        if let Some(active) = &session.active
            && active.frlg_run.is_some()
            && active.cancel.cancel()
        {
            session.runtime.status = ScriptStatus::Stopping;
            self.emit(session.event());
        }
    }

    /// 在交互工具槽中运行已编译的脚本包。`frlg` 为火红叶绿脚本流程的附加能力：
    /// `OCR` 内建函数、阶段标记监督，以及不接受热改的恢复；凭据来自 [`Self::begin_frlg_run`]。
    pub(crate) fn start_script_bundle(
        &self,
        bundle: ScriptBundle,
        program: ecs_runtime::ScriptProgram,
        frlg: Option<(crate::frlg::FrlgScriptHooks, FrlgTicket<'_>)>,
    ) -> Result<(), GatewayError> {
        let (hooks, ticket) = match frlg {
            Some((hooks, ticket)) => (Some(hooks), Some(ticket)),
            None => (None, None),
        };
        self.start_work(
            Work::Script {
                bundle: Box::new((bundle, program)),
                frlg: hooks,
            },
            ticket,
        )
    }

    pub(crate) fn start_calibration(
        &self,
        job: crate::frlg::native::Calibration,
        hooks: crate::frlg::FrlgRunHooks,
        ticket: FrlgTicket<'_>,
    ) -> Result<(), GatewayError> {
        self.start_work(
            Work::Calibration {
                job: Box::new(job),
                hooks,
            },
            Some(ticket),
        )
    }

    fn start_work(&self, work: Work, mut ticket: Option<FrlgTicket<'_>>) -> Result<(), GatewayError> {
        let is_frlg = ticket.is_some();
        let frlg_run = ticket.as_ref().map(|ticket| ticket.run);
        let pausable = !is_frlg;
        let (commands, receiver) = mpsc::channel();
        let gateway = self.clone();
        let (permit, lease, generation) = if let Some(ticket) = ticket.as_mut() {
            // FR-27 / AUT.1：归中与订阅期间保留准备登记，允许停止命令取得会话锁。
            ticket.check()?;
            let controller = ticket.controller.take().expect("准备期间持有控制器预留");
            let lease = controller.acquire().map_err(GatewayError::from_error)?;
            // FR-63 / AUT.1：acquire() 阻塞归中期间可能收到同轮宿主停止（含未出队原子槽）或设备换代，
            // 取消时同步释放租约和预留，再返回 STOPPED。
            if let Err(error) = ticket.check() {
                if lease.release_neutral().is_err() {
                    let _ = lease.release_with_deadline(
                        std::time::Instant::now() + controller_port::SERIAL_TIMEOUT,
                    );
                }
                drop(lease);
                drop(controller);
                return Err(error);
            }
            let permit = ticket.permit.take().expect("准备期间持有交互工具槽");
            (permit, lease, ticket.video_generation)
        } else {
            let permit = self
                .arbiter
                .interactive_tools()
                .try_acquire()
                .map_err(crate::capture::interactive_admission_error)?;
            if self.controller.output().baud_rate.is_none() {
                return Err(GatewayError::new("请先连接伊机控。"));
            }
            self.takeover()?;
            let lease = self
                .controller
                .acquire()
                .map_err(GatewayError::from_error)?;
            // 与主线相同：编辑器脚本取接管之后的当前视频代。
            let generation = self.frames.generation();
            (permit, lease, generation)
        };
        let cancel = permit.cancel_token();
        let name = if is_frlg {
            "frlg-script"
        } else {
            "editor-script"
        };
        // FRLG-01：工作线程订阅成功后才释放准备期订阅，两者共享首次尺寸故障。
        let video = ticket.as_ref().map(|ticket| ticket.video.clone());
        let (ready, subscribed) = mpsc::channel();
        let (start, accepted) = mpsc::channel();
        self.spawn(name, move || {
            let _subscription = if let Some(video) = &video {
                #[cfg(test)]
                if let Some(hook) = gateway.frlg.resubscribe_hook.lock().unwrap().take() {
                    hook(&gateway);
                }
                match video.subscribe(gateway.frames.as_ref(), generation) {
                    Ok(subscription) => {
                        ready.send(Ok(())).expect("交接期间入口等待订阅");
                        subscription
                    }
                    Err(error) => {
                        ready.send(Err(error)).expect("交接期间入口等待订阅");
                        return;
                    }
                }
            } else {
                None
            };
            // 订阅前不接收租约。准备失败由入口在返回前同步归中，关闭通道即撤销工作线程。
            let Ok((permit, lease)) = accepted.recv() else {
                return;
            };
            // 入口先发布初始运行态，再允许第一条指令写手柄。
            drop(gateway.script.0.lock().unwrap());
            match work {
                Work::Calibration { job, hooks } => gateway.run_frlg_calibration(
                    permit,
                    lease,
                    *job,
                    hooks,
                    generation,
                    frlg_run,
                    video.expect("火红叶绿已订阅视频"),
                ),
                Work::Script { bundle, frlg } => gateway.run_editor_script(
                    permit, lease, *bundle, generation, receiver, frlg, frlg_run, video,
                ),
            }
        })?;
        let subscription = if ticket.is_some() {
            subscribed
                .recv()
                .map_err(GatewayError::from_error)
                .and_then(|result| result)
        } else {
            Ok(())
        };
        let mut session = self.script.0.lock().unwrap();
        if let Some(ticket) = ticket.as_mut() {
            // SPEC-LOCK：在停止命令共用的锁内复核并完成唯一一次准备态到运行态的交接。
            let checked = subscription.and_then(|()| ticket.check()).and_then(|()| {
                if cancel.is_cancelled()
                    || !session
                        .preparing
                        .as_ref()
                        .is_some_and(|p| p.run == ticket.run)
                {
                    Err(GatewayError::coded("STOPPED", "已停止，本次运行未启动。"))
                } else {
                    Ok(())
                }
            });
            if let Err(error) = checked {
                drop(session);
                let receipt = lease.release_with_deadline(
                    std::time::Instant::now() + controller_port::SERIAL_TIMEOUT,
                );
                drop(lease);
                permit.complete();
                #[cfg(test)]
                if let Some(hook) = self.frlg.subscription_error_hook.lock().unwrap().take() {
                    hook(self);
                }
                if let NeutralReceipt::Failed { error: release, .. } = receipt {
                    return Err(GatewayError::coded(
                        "CONTROLLER_LOST",
                        format!("{error}，归中失败：{release}"),
                    ));
                }
                return Err(error);
            }
            session.preparing = None;
            ticket.armed = false;
        }
        start
            .send((permit, lease))
            .map_err(|_| GatewayError::new("脚本工作线程提前结束"))?;
        session.runtime = ScriptRunState {
            status: ScriptStatus::Running,
            ..ScriptRunState::default()
        };
        session.active = Some(ScriptWorker {
            cancel,
            commands,
            pausable,
            frlg_run,
        });
        self.emit(session.event());
        drop(session);
        self.sync_activity();
        Ok(())
    }

    // SPEC-LOCK / FR-40：交接失败和原生校准都要等手柄归中，再向界面发布终态。
    // 存图时到达的停止与已经发生的故障分开处理，归中失败始终上报。
    pub(crate) fn finish_frlg_stage(
        &self,
        permit: InteractivePermit,
        mut pad: LeaseGamepadSink,
        stage: &str,
        gate: &crate::frlg::RunGate<'_>,
        result: Result<(), AdapterError>,
    ) {
        let mut state = ScriptRunState::default();
        let mut error = result
            .err()
            .filter(|e| e.code != "SCRIPT_STOPPED")
            .map(|e| e.message);
        let release = pad.release_after_run(true, true);
        drop(pad);
        if let Err(fault) = release {
            let reason = error.map_or_else(String::new, |reason| format!("{reason}，"));
            error = Some(format!("{reason}归中失败：{}", fault.message));
        }
        if let Some(message) = error {
            gate.archive_failure(self, &message);
            self.publish_frlg_warning(format!("{stage}停止：{message}"));
            state.status = ScriptStatus::Error;
            state.error = Some(message);
        }
        self.finish_script_worker(permit, state);
    }

    /// 运行原生火红叶绿校准：只保留停止、手柄连接代与视频有效性检查，不引用脚本专用类型。
    #[allow(clippy::too_many_arguments)]
    fn run_frlg_calibration(
        &self,
        permit: InteractivePermit,
        lease: ControllerLease,
        job: crate::frlg::native::Calibration,
        hooks: crate::frlg::FrlgRunHooks,
        video_generation: u64,
        frlg_run: Option<u64>,
        video: crate::frlg::VideoWatch,
    ) {
        let cancel = permit.cancel_token();
        let controller_generation = lease.token().connection_generation;
        let frames = self.frames.as_ref();
        // SPEC-LOCK：每次发键和识别前复核手柄连接代与当前 1080p 视频状态。
        let guard = || -> Result<(), AdapterError> {
            if self.controller.output().connection_generation != controller_generation {
                let _ = cancel.cancel();
                return Err(AdapterError {
                    code: "CONTROLLER_LOST".into(),
                    message: "伊机控连接已变化".into(),
                });
            }
            if let Err(reason) = video
                .check()
                .and_then(|()| crate::frlg::check_video(frames, video_generation))
            {
                return Err(AdapterError {
                    code: "VIDEO_UNAVAILABLE".into(),
                    message: reason,
                });
            }
            Ok(())
        };
        let host_stop = || frlg_run.is_some_and(|run| self.host.frlg_stop_requested(run));
        let mut pad = LeaseGamepadSink::new(lease);
        let mut gate = crate::frlg::RunGate::new(&cancel, &guard).with_host_stop(&host_stop);
        let result = job.run(
            self,
            video_generation,
            &mut gate,
            &video,
            &hooks.initialization,
            &mut pad,
        );
        self.finish_frlg_stage(permit, pad, "原生校准", &gate, result);
    }

    #[allow(clippy::too_many_arguments)]
    fn run_editor_script(
        &self,
        permit: InteractivePermit,
        lease: ControllerLease,
        script: (ScriptBundle, ecs_runtime::ScriptProgram),
        video_generation: u64,
        commands: mpsc::Receiver<Control>,
        frlg: Option<crate::frlg::FrlgScriptHooks>,
        frlg_run: Option<u64>,
        video: Option<crate::frlg::VideoWatch>,
    ) {
        let cancel = permit.cancel_token();
        let controller_generation = lease.token().connection_generation;
        let hot_edit = frlg.is_none();
        let budget = frlg.as_ref().map_or(1, |_| crate::frlg::POLL_BUDGET);
        let supervisor = std::cell::RefCell::new(frlg.as_ref().map(|hooks| hooks.session()));
        let clock = self.clock.as_ref();
        let frames = self.frames.as_ref();
        // 火红叶绿：每次发键前与每轮调度都复核阶段故障和视频（当前代、仍有 1920×1080 帧）。
        let guard = || -> Result<(), AdapterError> {
            // 监督状态正被输出回调占用时不能确认安全，按故障处理而不是放行。
            let Ok(mut slot) = supervisor.try_borrow_mut() else {
                return Err(AdapterError {
                    code: "FRLG_STAGE_FAULT".into(),
                    message: "阶段监督状态暂不可用".into(),
                });
            };
            let Some(session) = slot.as_mut() else {
                return Ok(());
            };
            // SPEC-LOCK：初始化等待和 ECS 发键共用同一连接代，换端口立即结束旧运行。
            if self.controller.output().connection_generation != controller_generation {
                let _ = cancel.cancel();
                return Err(AdapterError {
                    code: "CONTROLLER_LOST".into(),
                    message: "伊机控连接已变化".into(),
                });
            }
            if let Some(reason) = session.fault(clock.now_ms()) {
                return Err(AdapterError {
                    code: "FRLG_STAGE_FAULT".into(),
                    message: reason,
                });
            }
            if let Err(reason) = video
                .as_ref()
                .expect("火红叶绿已订阅视频")
                .check()
                .and_then(|()| crate::frlg::check_video(frames, video_generation))
            {
                session.video_lost(reason.clone());
                return Err(AdapterError {
                    code: "VIDEO_UNAVAILABLE".into(),
                    message: reason,
                });
            }
            Ok(())
        };
        let host_stop = || frlg_run.is_some_and(|run| self.host.frlg_stop_requested(run));
        let mut pad = LeaseGamepadSink::new(lease);
        let mut finished_cleanly = false;
        // FR-30 / FR-63：火红叶绿的识图与 OCR 也过停止（含锁外宿主停止槽）与视频关卡，停止后立即中断。
        let gate = crate::frlg::RunGate::new(&cancel, &guard).with_host_stop(&host_stop);
        // FRLG-01 / SPEC-LOCK：沿用准备期的租约和停止槽。初始化失败独立于可选阶段监督，
        // 只有确认交接画面后才构造正式解释器，避免把初始化耗时计入时间轴。
        let initialization = frlg
            .as_ref()
            .and_then(|hooks| hooks.initialization.as_ref())
            .zip(video.as_ref());
        if let Some((init, watch)) = initialization
            && let Err(error) = init.run(self, video_generation, &gate, watch, &mut pad, None)
        {
            return self.finish_frlg_stage(permit, pad, "初始化", &gate, Err(error));
        }
        let (mut bundle, program) = script;
        let labels = std::mem::take(&mut bundle.labels);
        let mut evaluator =
            VisionLabelEvaluator::new(self.frames.as_ref(), video_generation, &labels);
        if let Some(ocr) = &self.ocr {
            evaluator = evaluator.with_ocr(ocr.as_ref());
        }
        if frlg.is_some() {
            // 火红叶绿 2.0 脚本按伊机控 1.6.4a 编号，方法 14 为透明遮罩匹配（判闪与名称识别都依赖它）。
            evaluator = evaluator.with_dialect(vision_ops::image_label::LabelDialect::EasyCon164a);
        }
        // FRLG-01：首个物理输入由同一提交函数执行，复核与租约发送之间不经过解释器。
        let mut handoff = |pad: &mut LeaseGamepadSink, input: &ScriptInput| {
            let (init, watch) = initialization.expect("仅原生初始化安装首键复核");
            init.run(self, video_generation, &gate, watch, pad, Some(input))
                .inspect_err(|error| {
                    if error.code == "FRLG_INIT_FAILED" {
                        supervisor
                            .borrow_mut()
                            .as_mut()
                            .unwrap()
                            .initialization_failed(error.message.clone());
                    }
                })
        };
        let mut sink = EditorGamepad {
            cancel: &cancel,
            pad,
            guard: &guard,
            host_stop: &host_stop,
            first: if initialization.is_some() {
                Some(&mut handoff)
            } else {
                None
            },
        };
        let mut gated;
        let labels: &mut dyn ecs_runtime::LabelEvaluator = if frlg.is_some() {
            gated = crate::frlg::GatedLabels {
                inner: evaluator,
                gate: &gate,
            };
            &mut gated
        } else {
            &mut evaluator
        };
        let mut builtins = frlg.as_ref().map(|_| {
            crate::frlg::FrlgBuiltins::new(
                self.frames.as_ref(),
                clock,
                video_generation,
                self.ocr.as_deref(),
                &gate,
            )
        });
        let mut output = |alert, message: &str, location: &ecs_runtime::ScriptLocation| {
            self.publish_script_output(alert, message, location, None);
            if let Some(session) = supervisor.borrow_mut().as_mut()
                && !session.observe(message, clock.now_ms())
            {
                // 脚本主动报告失败：在这条输出处中断，同批后续指令（含发键）不再执行。
                return Err(AdapterError {
                    code: "FRLG_STAGE_FAULT".into(),
                    message: session.fault(clock.now_ms()).unwrap_or_default(),
                });
            }
            Ok(())
        };
        let mut runtime = ScriptRuntime::new(
            if hot_edit { "editor" } else { "frlg" },
            program,
            ScriptClock(self.clock.as_ref()),
            &mut sink,
            labels,
        )
        .with_output(&mut output);
        if let Some(builtins) = builtins.as_mut() {
            runtime = runtime.with_external(builtins);
        }
        let mut pending = None;
        let mut last_progress = None;
        loop {
            if host_stop() {
                let _ = cancel.cancel();
            }
            if cancel.is_cancelled()
                || self.controller.output().connection_generation != controller_generation
            {
                let _ = runtime.stop();
                break;
            }
            if guard().is_err() {
                // 与原版“标签故障保护”一致：立即停止并归中。原因在收尾时报告一次。
                let _ = runtime.stop();
                break;
            }
            if let Some(command) = pending.take().or_else(|| commands.try_recv().ok()) {
                match command {
                    Control::Pause if !hot_edit => {}
                    Control::Pause => {
                        let _ = runtime.pause();
                    }
                    // 火红叶绿运行不接受暂停（scripts.pause 已拒绝），也就没有可恢复的状态。
                    Control::Resume(_, reply) if !hot_edit => {
                        let _ = reply.send(resume_failure("火红叶绿流程运行中不能暂停或恢复。"));
                    }
                    Control::Resume(text, reply) => {
                        // 热改沿用启动时冻结的依赖、标签和租约。解释器拒绝已执行语句的变化。
                        let previous = bundle.main.clone();
                        bundle.main.replace_text(&text);
                        let result = compile_bundle(&bundle).and_then(|program| {
                            // FR-59：热改恢复前同样检查宿主外部能力，拒绝引入未绑定的 OCR/外部函数。
                            program.check_external_capabilities(&[])?;
                            runtime.live_edit(program)
                        });
                        let result = match result {
                            Ok(()) if !cancel.is_cancelled() => runtime.resume(),
                            Ok(()) => {
                                let _ = reply.send(resume_failure("脚本已停止。"));
                                continue;
                            }
                            Err(error) => {
                                bundle.main = previous;
                                Err(error)
                            }
                        };
                        // SPEC-LOCK：恢复首个按键在串口中等待时也可能停止，不能回复已恢复或继续解释。
                        if cancel.is_cancelled() {
                            let _ = reply.send(resume_failure("脚本已停止。"));
                            continue;
                        }
                        self.publish_script_state(runtime.state());
                        let wire = result.map_or_else(
                            |error| resume_failure(error.to_string()),
                            |_| json!({"ok":true}),
                        );
                        let _ = reply.send(wire);
                    }
                }
            }
            let progress = runtime.poll(budget);
            // FR-63：本轮 poll 内发键前若被宿主停止槽拦下，立即收尾而不进入等待休眠或发布运行态。
            if host_stop() {
                let _ = cancel.cancel();
            }
            if cancel.is_cancelled() {
                let _ = runtime.stop();
                break;
            }
            // FR-28：结束或出错的状态留到收尾核对后统一发布，不能先闪发一个无错的空闲态。
            if let Ok(current) = progress
                && publish_progress(hot_edit, current, clock.now_ms(), &mut last_progress)
            {
                self.publish_script_state(runtime.state());
            }
            let delay = match progress {
                Ok(ScriptProgress::Runnable) => continue,
                // 火红叶绿的启动时机按毫秒定 Seed。通道等待的精度受系统计时器粒度限制，
                // 最后一段改用高精度的线程休眠，期间不处理控制消息。
                Ok(ScriptProgress::Waiting(ms))
                    if !hot_edit && ms <= crate::frlg::PRECISE_WAIT_MS =>
                {
                    std::thread::sleep(Duration::from_millis(u64::from(ms)));
                    continue;
                }
                Ok(ScriptProgress::Waiting(ms)) if !hot_edit => {
                    u64::from(ms - crate::frlg::PRECISE_WAIT_MS).clamp(1, 25)
                }
                Ok(ScriptProgress::Waiting(ms)) => u64::from(ms.clamp(1, 25)),
                Ok(ScriptProgress::Paused) => 25,
                Ok(ScriptProgress::Finished) => {
                    // FR-18 / FR-63：最后一批没有发键、也不再进入下一次调度时，发键保护没有机会执行。
                    // 认定正常结束前复核同一组条件：未取消（含宿主停止槽）、控制器未换代、无阶段故障、原视频代仍有 1080p 画面。
                    if host_stop() {
                        let _ = cancel.cancel();
                    }
                    finished_cleanly = !cancel.is_cancelled()
                        && runtime.state().error.is_none()
                        && self.controller.output().connection_generation == controller_generation
                        && guard().is_ok();
                    break;
                }
                Err(_) => break,
            };
            pending = commands.recv_timeout(Duration::from_millis(delay)).ok();
        }
        let mut state = runtime.state();
        drop(runtime);
        drop(sink);
        if gate.interrupted() && cancel.is_cancelled() {
            // 停止打断了识图或 OCR：按停止收尾，不当作脚本错误。
            state.status = ScriptStatus::Idle;
            state.error = None;
        }
        if let Some(mut session) = supervisor.into_inner() {
            let cancelled = cancel.is_cancelled()
                || self.controller.output().connection_generation != controller_generation;
            let end = session.end(finished_cleanly, cancelled, clock.now_ms());
            if let crate::frlg::FrlgEnd::Fault(reason) | crate::frlg::FrlgEnd::Video(reason) = &end
            {
                // FR-28：阶段故障与视频问题都是错误收尾，状态与原因一起发布。
                state.status = ScriptStatus::Error;
                state.error.get_or_insert_with(|| reason.clone());
            }
            session.finish(self, &end);
        }
        self.finish_script_worker(permit, state);
    }

    fn finish_script_worker(&self, permit: InteractivePermit, state: ScriptRunState) {
        let mut session = self.script.0.lock().unwrap();
        session.active = None;
        session.runtime = state;
        self.emit(session.event());
        permit.complete();
        drop(session);
        self.sync_activity();
    }

    fn publish_script_state(&self, state: ScriptRunState) {
        let mut session = self.script.0.lock().unwrap();
        if session.runtime == state
            || matches!(session.runtime.status, ScriptStatus::Stopping)
            || (session.runtime.status == ScriptStatus::Pausing
                && state.status == ScriptStatus::Running)
        {
            return;
        }
        session.runtime = state;
        self.emit(session.event());
    }

    pub(crate) fn publish_script_output(
        &self,
        alert: bool,
        text: &str,
        location: &ecs_runtime::ScriptLocation,
        round: Option<&bdsp_ledger::RoundKey>,
    ) {
        let level = if alert {
            LogLevel::Warn
        } else {
            LogLevel::Info
        };
        let mut entry = LogMessage::new(crate::wall_ms(), level, "script", text);
        entry.context.insert(
            "command".into(),
            json!(if alert { "ALERT" } else { "PRINT" }),
        );
        entry.context.insert("location".into(), json!(location));
        if let Some(round) = round {
            entry = entry.with_round(round);
        }
        self.logs.publish(entry);
        self.sync_logs();
    }

    /// 取消编辑器或火红叶绿脚本，包括尚在准备的火红叶绿运行（断开、重连伊机控时调用，FR-27）。
    pub(crate) fn cancel_editor_script(&self) {
        let session = self.script.0.lock().unwrap();
        if let Some(preparing) = &session.preparing {
            preparing.cancelled.store(true, Ordering::Release);
        }
        if let Some(active) = &session.active {
            active.cancel.cancel();
        }
    }

    /// 外部手动通道关闭时完成录制。串口归中由该转换的发起方负责。
    pub(crate) fn stop_recording(&self) {
        let _ = self.update_recording(&mut self.script.0.lock().unwrap(), "stop", false);
    }

    /// SPEC-LOCK/29：按录制会话、控制器的顺序预留当前连接代数，失败返回串口错误。
    /// 预留会等在途按键写完再归中。此时若允许暂停或停止先结算，最后一笔按键会丢失。
    /// 只在交接期间持有会话锁，后续运行槽准入、宿主回调和工作线程均不带锁。
    pub(crate) fn reserve_automation_controller(
        &self,
        generation: u64,
    ) -> Result<ControllerPort, GatewayError> {
        let _session = self.script.0.lock().unwrap();
        self.controller
            .reserve_for_automation(generation)
            .map_err(GatewayError::from_error)
    }

    /// 在启用原生输入前登记单调递增的窗口代数与首帧水位。重复或过时代数不改变状态。
    pub fn gamepad_opening(&self, generation: u64) {
        let mut session = self.script.0.lock().unwrap();
        if generation <= session.pad_generation {
            return;
        }
        self.drain_manual_taps(&mut session, usize::MAX, None);
        if session.pad_open {
            let _ = self.update_recording(&mut session, "stop", false);
        }
        session.pad_generation = generation;
        session.pad_open = true;
        session.pad_first_edge = Some(self.host.next_manual_edge());
        session.pad_open_reported = false;
        session.pad_dom = [0; 4];
    }

    /// 采样启用后的手动状态。未提前登记的调用兼容原有的单步开窗接口。
    pub fn gamepad_opened(&self, generation: u64) {
        self.gamepad_opening(generation);
        let mut session = self.script.0.lock().unwrap();
        if !session.pad_open || session.pad_generation != generation || session.pad_open_reported {
            return;
        }
        session.pad_open_reported = true;
        let output = self.controller.output();
        let mut entry = pad_log(
            generation,
            output.connection_generation,
            "pad.open",
            LogLevel::Debug,
            "虚拟手柄已打开",
        );
        entry.context.extend([
            ("manualState".into(), json!(output.manual_state)),
            ("baudRate".into(), json!(output.baud_rate)),
            ("leaseActive".into(), json!(output.lease_active)),
        ]);
        self.logs.publish(entry);
    }

    /// 将分发线程汇总的映射键处理结果写入所属浮窗的日志。阶段只含处理结果，不含键值。
    pub fn gamepad_input(&self, generation: u64, stage: &'static str) {
        let (summary, level) = match stage {
            "hookAccepted" => ("虚拟手柄已收到映射键", LogLevel::Debug),
            "hookBlockedUi" => ("虚拟手柄映射键被当前菜单或对话框暂停", LogLevel::Info),
            "hookStandby" => ("虚拟手柄收到映射键时键盘控制未启用", LogLevel::Info),
            "hookInjected" => ("虚拟手柄已透传软件注入的映射键", LogLevel::Debug),
            "hookHeld" => ("虚拟手柄正在等先前按住的映射键松开", LogLevel::Debug),
            "shortcutAccepted" => ("虚拟手柄已接收关闭快捷键", LogLevel::Debug),
            "shortcutPassed" => ("虚拟手柄已透传关闭快捷键", LogLevel::Debug),
            "hookQueueReset" => ("虚拟手柄输入队列正在归中", LogLevel::Debug),
            "dispatchStale" => ("虚拟手柄映射键在分发前已超时，已请求归中", LogLevel::Warn),
            "dispatchFenced" => ("虚拟手柄映射键因输入状态切换而取消", LogLevel::Debug),
            "submitAccepted" => ("虚拟手柄映射输入已进入串口队列", LogLevel::Debug),
            "submitRejected" => ("虚拟手柄映射输入未获串口队列接收", LogLevel::Warn),
            _ => return,
        };
        let session = self.script.0.lock().unwrap();
        if session.pad_open && session.pad_generation == generation {
            let mut entry = pad_log(
                generation,
                self.controller.output().connection_generation,
                "pad.input",
                level,
                summary,
            );
            entry.context.insert("stage".into(), json!(stage));
            self.logs.publish(entry);
        }
    }

    /// 记录原生回调首见的分类。参数只含前台类型和输入类别，没有键值。
    pub fn gamepad_hook_probe(
        &self,
        generation: u64,
        foreground: &'static str,
        category: &'static str,
    ) {
        let session = self.script.0.lock().unwrap();
        if session.pad_open && session.pad_generation == generation {
            let mut entry = pad_log(
                generation,
                self.controller.output().connection_generation,
                "pad.hook",
                LogLevel::Debug,
                "虚拟手柄原生键盘回调观察",
            );
            entry.context.extend([
                ("foreground".into(), json!(foreground)),
                ("category".into(), json!(category)),
            ]);
            self.logs.publish(entry);
        }
    }

    /// 累计前台 WebView 的两个验收按键，其中 `shortcut` 表示关闭快捷键类别。
    pub fn gamepad_dom_probe(&self, generation: u64, overlay: bool, shortcut: bool) {
        let mut session = self.script.0.lock().unwrap();
        if !session.pad_open || session.pad_generation != generation {
            return;
        }
        let index = usize::from(overlay) * 2 + usize::from(shortcut);
        let count = session.pad_dom[index].saturating_add(1);
        session.pad_dom[index] = count;
        if count == 1 {
            self.log_pad_dom(generation, index, count);
        }
    }

    fn log_pad_dom(&self, generation: u64, index: usize, count: u32) {
        let mut entry = pad_log(
            generation,
            self.controller.output().connection_generation,
            "pad.dom",
            LogLevel::Debug,
            "虚拟手柄 WebView 键盘消息计数",
        );
        entry.context.extend([
            (
                "window".into(),
                json!(if index < 2 { "main" } else { "pad" }),
            ),
            // 每个窗口占两个计数槽，奇数槽记录关闭快捷键。
            ("shortcut".into(), json!(!index.is_multiple_of(2))),
            ("count".into(), json!(count)),
        ]);
        self.logs.publish(entry);
    }

    pub(crate) fn close_recording_pad(&self, generation: u64) {
        let mut session = self.script.0.lock().unwrap();
        if session.pad_open && session.pad_generation == generation {
            self.drain_manual_taps(&mut session, usize::MAX, None);
            session.pad_first_edge = None;
            for (index, &count) in session.pad_dom.iter().enumerate() {
                if count > 1 {
                    self.log_pad_dom(generation, index, count);
                }
            }
            session.pad_open = false;
            let _ = self.update_recording(&mut session, "stop", false);
        }
    }

    fn set_recording(&self, action: &str) -> Result<(), GatewayError> {
        self.update_recording(&mut self.script.0.lock().unwrap(), action, true)
    }

    fn update_recording(
        &self,
        session: &mut ScriptSession,
        action: &str,
        neutralize: bool,
    ) -> Result<(), GatewayError> {
        let mut neutral = None;
        match action {
            "start" | "resume" => {
                let required = if action == "start" {
                    matches!(session.recording, Recording::Off)
                } else {
                    matches!(session.recording, Recording::Paused)
                };
                if !required {
                    return Ok(());
                }
                let output = self.controller.output();
                // SPEC-LOCK/29：自动流程在倒计时和两段脚本之间没有动作租约，任务预留仍然生效。
                if output.baud_rate.is_none() || session.active.is_some() || output.input_locked() {
                    return Err(GatewayError::new("请连接伊机控并结束自动脚本后再录制。"));
                }
                // SPEC-29: 同毫秒恢复时，暂停期间产生的迟到边沿也不能进入新录制段。
                let started_edge = self.host.next_manual_edge();
                let now = self.clock.now_ms();
                session.recording = Recording::On(Tape {
                    recorder: ScriptRecorder::new(now),
                    started_ms: now,
                    started_edge,
                    last_ms: now,
                    hat: HatDir::Center,
                    generation: output.connection_generation,
                });
            }
            "pause" | "stop" => {
                if matches!(session.recording, Recording::Off)
                    || (action == "pause" && matches!(session.recording, Recording::Paused))
                {
                    return Ok(());
                }
                let next = if action == "pause" {
                    Recording::Paused
                } else {
                    Recording::Off
                };
                let end = RecordingCutoff {
                    edge_seq: self.host.next_manual_edge(),
                    at_ms: self.clock.now_ms(),
                };
                if matches!(session.recording, Recording::On(_)) {
                    // SPEC-29: 先结算已写出的边沿，避免快速输入后立刻点击结束时丢失按键。
                    self.drain_manual_taps(session, usize::MAX, Some(end));
                    // SPEC-LOCK/29：自动任务预留已等待在途按键、完成归中。若玩家在宿主
                    // 接管结束前点暂停或停止，只结算文本，不再用手动通道抢发第二次归中。
                    if neutralize && !self.controller.output().automation_reserved {
                        // SPEC-29: 点击结束即松键。归中回执之后再补收先前在驱动里写入的报告。
                        // 外部断开、浮窗关闭和接管由各自路径归中，避免重复发送和阻塞关机预算。
                        neutral = Some(self.controller.send_neutral());
                        self.drain_manual_taps(session, usize::MAX, Some(end));
                    }
                }
                if let Recording::On(tape) = std::mem::replace(&mut session.recording, next) {
                    // SPEC-29: 物理按键可能仍按住，脚本文本也要补齐对应的抬起或摇杆复位。
                    let written = tape.recorder.lines().len();
                    let text = tape
                        .recorder
                        .finish(end.at_ms.max(tape.last_ms))
                        .map_err(GatewayError::new)?;
                    self.emit_recorded(text.lines().skip(written).map(str::to_owned).collect());
                }
            }
            _ => return Err(GatewayError::new("未知的录制操作。")),
        }
        self.emit(session.event());
        // SPEC-29: 即使掉线导致归中失败，仍须保留已录内容和补写的释放，并把串口错误返回页面。
        if let Some(NeutralReceipt::Failed { error, .. }) = neutral {
            return Err(GatewayError::from_error(error));
        }
        Ok(())
    }

    pub(crate) fn sync_manual_taps(&self) {
        self.drain_manual_taps(&mut self.script.0.lock().unwrap(), 256, None);
    }

    fn drain_manual_taps(
        &self,
        session: &mut ScriptSession,
        limit: usize,
        end: Option<RecordingCutoff>,
    ) {
        // 窗口切换和观察线程共用接收者。关闭时先结算已写成功的边沿，避免 16 ms 观察周期吞掉首报。
        for _ in 0..limit {
            let Ok(tap) = session.taps.try_recv() else {
                break;
            };
            if session
                .pad_first_edge
                .is_some_and(|start| tap.edge.edge_seq > start)
                && tap.report != SwitchReport::NEUTRAL
            {
                session.pad_first_edge = None;
                self.logs.publish(pad_log(
                    session.pad_generation,
                    tap.edge.connection_generation,
                    "pad.firstWrite",
                    LogLevel::Debug,
                    "虚拟手柄首个非中立手动报告已写入串口",
                ));
            }
            self.record_manual_tap(session, tap, end);
        }
    }

    /// 只消费串口已成功写出的手动边沿。过期连接或录制开始前的排队输入不属于本段。
    fn record_manual_tap(
        &self,
        session: &mut ScriptSession,
        tap: ManualTap,
        end: Option<RecordingCutoff>,
    ) {
        let Recording::On(tape) = &mut session.recording else {
            return;
        };
        let edge = tap.edge;
        if edge.connection_generation != tape.generation
            || edge.observed_at_ms < tape.started_ms
            || edge.edge_seq <= tape.started_edge
            || end.is_some_and(|end| edge.edge_seq >= end.edge_seq)
        {
            return;
        }
        // 同一键盘帧共用保留赋值的最新观察时刻，显式边沿仍用各自源时间。
        // 两条路径交错时按写入顺序钳到上一时刻，避免产生负等待。
        // SPEC-29: 共享边沿号排除点击结束后的同毫秒输入；合并帧的时刻也不能越过结束边界。
        let at_ms = end.map_or(tap.effective_at_ms, |end| {
            tap.effective_at_ms.min(end.at_ms)
        });
        tape.last_ms = tape.last_ms.max(at_ms);
        let inputs = match edge.change {
            ManualInputChange::Button { button, pressed } => {
                vec![button_input(button_key(button), pressed)]
            }
            ManualInputChange::LeftStick(pos) => vec![ScriptInput::Stick {
                side: StickSide::Left,
                x: pos.x,
                y: pos.y,
            }],
            ManualInputChange::RightStick(pos) => vec![ScriptInput::Stick {
                side: StickSide::Right,
                x: pos.x,
                y: pos.y,
            }],
            ManualInputChange::Hat(hat) => {
                let old = std::mem::replace(&mut tape.hat, hat);
                if old == hat {
                    return;
                }
                hat_key(old)
                    .map(|key| button_input(key, false))
                    .into_iter()
                    .chain(hat_key(hat).map(|key| button_input(key, true)))
                    .collect()
            }
        };
        let mut lines = Vec::new();
        for input in inputs {
            if let Ok(written) = tape.recorder.record(tape.last_ms, &input) {
                lines.extend_from_slice(written);
            }
        }
        self.emit_recorded(lines);
    }

    fn emit_recorded(&self, lines: Vec<String>) {
        if !lines.is_empty() {
            self.emit(json!({"type":"script.recorded","lines":lines}));
        }
    }
}

fn pad_log(
    generation: u64,
    connection: u64,
    event: &str,
    level: LogLevel,
    summary: &str,
) -> LogMessage {
    let mut entry = LogMessage::new(crate::wall_ms(), level, "easycon", summary);
    entry.context.extend([
        ("event".into(), json!(event)),
        ("padGeneration".into(), json!(generation.to_string())),
        ("connectionGeneration".into(), json!(connection.to_string())),
    ]);
    entry
}

impl ScriptSession {
    fn event(&self) -> Value {
        let can_pause = self.active.as_ref().is_none_or(|active| active.pausable);
        let mut state = json!({"status":self.runtime.status,"canPause":can_pause,"recording":match self.recording {
            Recording::Off => "off",
            Recording::On(_) => "on",
            Recording::Paused => "paused",
        }});
        let (file, line) = self
            .runtime
            .position
            .as_ref()
            .map_or(("", 0), |position| (position.file.as_str(), position.line));
        if self.runtime.position.is_some() {
            state["line"] = json!(line);
            state["file"] = json!(file);
            state["source"] = json!(file);
        }
        if let Some(wait) = self.runtime.wait_left_ms {
            state["waitLeftMs"] = json!(wait);
        }
        if let Some(error) = &self.runtime.error {
            state["error"] = json!({"line":line,"file":file,"message":error});
        }
        json!({"type":"script.state","state":state})
    }
}

fn script_category(path: &str) -> &'static str {
    // SPEC-20: 出闪录像由自动流程内建，脚本列表不再提供录像槽分类。
    for (word, category) in [
        ("测种", "seed"),
        ("过帧", "advance"),
        ("过场", "transition"),
        ("取名", "naming"),
        ("反查", "reverse"),
        ("逃跑", "escape"),
    ] {
        if path.contains(word) {
            return category;
        }
    }
    match path {
        "阿尔宙斯.txt"
        | "达克莱伊.txt"
        | "冥王龙.txt"
        | "玫瑰公园.txt"
        | "红圣菇.txt"
        | "美梦神.txt"
        | "谢米.txt"
        | "御三家撞帧.txt" => "shiny",
        _ => "misc",
    }
}

fn resume_failure(reason: impl std::fmt::Display) -> Value {
    json!({"ok":false,"reason":reason.to_string()})
}

fn button_input(key: &str, pressed: bool) -> ScriptInput {
    ScriptInput::Button {
        key: key.to_owned(),
        pressed,
    }
}

fn button_key(button: SwitchButton) -> &'static str {
    match button {
        SwitchButton::A => "A",
        SwitchButton::B => "B",
        SwitchButton::X => "X",
        SwitchButton::Y => "Y",
        SwitchButton::L => "L",
        SwitchButton::R => "R",
        SwitchButton::Zl => "ZL",
        SwitchButton::Zr => "ZR",
        SwitchButton::Minus => "MINUS",
        SwitchButton::Plus => "PLUS",
        SwitchButton::LStick => "LCLICK",
        SwitchButton::RStick => "RCLICK",
        SwitchButton::Home => "HOME",
        SwitchButton::Capture => "CAPTURE",
    }
}

fn hat_key(hat: HatDir) -> Option<&'static str> {
    Some(match hat {
        HatDir::Up => "UP",
        HatDir::UpRight => "UPRIGHT",
        HatDir::Right => "RIGHT",
        HatDir::DownRight => "DOWNRIGHT",
        HatDir::Down => "DOWN",
        HatDir::DownLeft => "DOWNLEFT",
        HatDir::Left => "LEFT",
        HatDir::UpLeft => "UPLEFT",
        HatDir::Center => return None,
    })
}

// H14：纯计算每 512 条指令仍处理停止与设备故障，仅合并连续切片的界面位置。
// 进入或退出等待立即发状态，错误与结束由收尾在归中后发布。
fn publish_progress(
    hot_edit: bool,
    progress: ScriptProgress,
    now_ms: u64,
    last: &mut Option<u64>,
) -> bool {
    if !hot_edit && progress == ScriptProgress::Runnable {
        if last.is_some_and(|at| now_ms.saturating_sub(at) < 50) {
            return false;
        }
        *last = Some(now_ms);
        return true;
    }
    *last = None;
    progress != ScriptProgress::Finished
}

#[cfg(test)]
mod tests {
    use super::*;

    // H14：相邻计算切片可成千上万次到达，不能把位置逐条堆到窗口队列里。
    // 进入等待、结束等待、暂停、编辑器热改都应当立即可见。
    #[test]
    fn frlg_compute_progress_follows_clock_without_delaying_transitions() {
        use ScriptProgress::*;
        for step_ms in [0, 1, 2, 10, 49, 50, 51, 200] {
            let mut last = None;
            let mut expected = None;
            for i in 0..1000 {
                let now = i * step_ms;
                let due = expected.is_none_or(|then| now - then >= 50);
                assert_eq!(
                    publish_progress(false, Runnable, now, &mut last),
                    due,
                    "步长 {step_ms} 切片 {i}"
                );
                if due {
                    expected = Some(now);
                }
            }
            let now = 1000 * step_ms;
            for transition in [Waiting(10), Waiting(1), Paused] {
                assert!(publish_progress(false, transition, now, &mut last));
                assert!(publish_progress(false, Runnable, now, &mut last));
                assert!(!publish_progress(false, Runnable, now, &mut last));
            }
            for _ in 0..2 {
                assert!(publish_progress(true, Runnable, now, &mut last));
            }
            assert!(!publish_progress(false, Finished, now, &mut last));
        }
    }

    #[test]
    fn direction_changes_record_compilable_keys() {
        let mut recorder = ScriptRecorder::new(10);
        for (at, hat, pressed) in [
            (20, HatDir::UpRight, true),
            (30, HatDir::UpRight, false),
            (30, HatDir::DownLeft, true),
        ] {
            recorder
                .record(at, &button_input(hat_key(hat).unwrap(), pressed))
                .unwrap();
        }
        let text = recorder.finish(40).unwrap();
        assert!(text.contains("UPRIGHT DOWN\nWAIT 10\nUPRIGHT UP\nDOWNLEFT DOWN"));
        assert!(text.ends_with("DOWNLEFT UP"));
        assert!(compile_bundle(&ScriptBundle::standalone("recorded.txt", text)).is_ok());
    }
}
