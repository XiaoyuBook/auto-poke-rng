//! 脚本编辑、交互执行与手柄输入录制。

use std::{
    io,
    sync::{Mutex, mpsc},
    time::Duration,
};

use arbiter::{CancelToken, InteractivePermit};
use bdsp_automation::scripts::{replace_save_layout, uses_save_layout};
use controller_port::{
    ControllerLease, ControllerPort, HatDir, ManualInputChange, ManualTap, NeutralReceipt,
    SwitchButton, SwitchReport,
};
use ecs_assets::{ScriptRepository, TextDocument};
use ecs_runtime::{
    AdapterError, GamepadSink, ScriptBundle, ScriptError, ScriptInput, ScriptProgress,
    ScriptRecorder, ScriptRunState, ScriptRuntime, ScriptStatus, StickSide, compile_bundle,
};
use run_kit::script_bridge::{LeaseGamepadSink, VisionLabelEvaluator};
use run_kit::script_loop::{HostedRuntime, ScriptClock, ScriptHost, drive_script};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use table_and_logs::{LogLevel, LogMessage};

use crate::{CoreGateway, GatewayError, decode, runs::RunKind};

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
            flow: None,
            unverified: false,
            #[cfg(test)]
            started_hook: None,
        }))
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
    /// `runtime` 此刻描述的是编号为该值的自动流程，空则属于编辑器脚本。只由流程在交接与收尾时写入，
    /// 期间交互工具槽被运行槽挡住，`active` 必为空。
    flow: Option<u64>,
    /// 自动流程跑的是未经实机验证的路线。只在 `flow` 占用期间有意义。
    unverified: bool,
    /// 测试用：放行工作线程之后、启动入口返回之前调用一次，用来固定两个线程的先后。
    #[cfg(test)]
    started_hook: Option<Box<dyn FnOnce() + Send>>,
}

struct ScriptWorker {
    cancel: CancelToken,
    commands: mpsc::Sender<Control>,
}

// SPEC-LOCK：一次 poll 可先松开到期按键再执行下一条，恢复时也会连续重发按键。
// 每次实际输出前检查本次运行的停止信号。被抑制的抬键由真实租约在释放时统一归中。
struct EditorGamepad<'a> {
    cancel: &'a CancelToken,
    pad: LeaseGamepadSink,
}

impl GamepadSink for EditorGamepad<'_> {
    fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
        if self.cancel.is_cancelled() {
            return Ok(());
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

enum Control {
    Pause,
    Resume(String, mpsc::SyncSender<Value>),
}

/// 编辑器脚本的循环配合：接受暂停、热改和恢复，并逐条语句发布运行状态。
struct EditorHost<'a> {
    gateway: &'a CoreGateway,
    cancel: &'a CancelToken,
    controller_generation: u64,
    bundle: ScriptBundle,
    commands: mpsc::Receiver<Control>,
    /// 等待期间收到、留到下次轮询前处理的命令。
    pending: Option<Control>,
}

impl EditorHost<'_> {
    /// 热改并恢复。返回 `false` 表示恢复期间已停止。
    fn resume(
        &mut self,
        runtime: &mut HostedRuntime<'_, '_>,
        text: &str,
        reply: &mpsc::SyncSender<Value>,
    ) -> bool {
        // 热改沿用启动时冻结的依赖、标签和租约。解释器拒绝已执行语句的变化。
        let previous = self.bundle.main.clone();
        self.bundle.main.replace_text(text);
        let result = compile_bundle(&self.bundle).and_then(|program| {
            // FR-59：热改恢复前同样检查宿主外部能力，拒绝引入未绑定的 OCR/外部函数。
            program.check_external_capabilities(&[])?;
            runtime.live_edit(program)
        });
        let result = match result {
            Ok(()) if !self.cancel.is_cancelled() => runtime.resume(),
            Ok(()) => Ok(()),
            Err(error) => {
                self.bundle.main = previous;
                Err(error)
            }
        };
        // SPEC-LOCK：恢复首个按键在串口中等待时也可能停止，不能回复已恢复或继续解释。
        if self.cancel.is_cancelled() {
            let _ = reply.send(resume_failure("脚本已停止。"));
            return false;
        }
        self.gateway.publish_script_state(runtime.state());
        let wire = result.map_or_else(
            |error| resume_failure(error.to_string()),
            |_| json!({"ok":true}),
        );
        let _ = reply.send(wire);
        true
    }
}

impl ScriptHost for EditorHost<'_> {
    // H14：每执行一条语句就发布位置，热改后也能看到当前行。
    const POLL_STEPS: usize = 1;

    fn before_poll(&mut self, runtime: &mut HostedRuntime<'_, '_>) -> bool {
        if self.cancel.is_cancelled()
            || self.gateway.controller.output().connection_generation != self.controller_generation
        {
            return false;
        }
        match self
            .pending
            .take()
            .or_else(|| self.commands.try_recv().ok())
        {
            Some(Control::Pause) => {
                let _ = runtime.pause();
                true
            }
            Some(Control::Resume(text, reply)) => self.resume(runtime, &text, &reply),
            None => true,
        }
    }

    fn after_poll(
        &mut self,
        runtime: &HostedRuntime<'_, '_>,
        progress: &Result<ScriptProgress, ScriptError>,
    ) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        // FR-28：结束或出错的状态留到收尾核对后统一发布，不能先闪发一个无错的空闲态。
        if let Ok(current) = progress
            && publish_progress(*current)
        {
            self.gateway.publish_script_state(runtime.state());
        }
        true
    }

    fn wait(&mut self, remaining_ms: Option<u32>) -> bool {
        // 最多 25 ms 醒来一次以刷新剩余等待，控制命令会立即打断。
        let delay = remaining_ms.map_or(25, |ms| u64::from(ms.clamp(1, 25)));
        self.pending = self
            .commands
            .recv_timeout(Duration::from_millis(delay))
            .ok();
        true
    }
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
                // FR-13：流程按毫秒定 Seed，暂停会让整轮落点作废。
                if session.flow.is_some() {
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
                // FR-16：火红叶绿页的停止也走这里，准备中的运行同样可停，按编号只作用于此刻这一次。
                if let Some((run, RunKind::Frlg)) = self.active_run() {
                    self.stop_run(run);
                }
                let mut session = self.script.0.lock().unwrap();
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

    /// 等持有会话锁的一方发布完，见网关的 `wait_interactive_results`。
    pub(crate) fn wait_script_published(&self) {
        drop(self.script.0.lock().unwrap());
    }

    /// 测试用：脚本会话锁此刻是否被持有。
    #[cfg(test)]
    pub(crate) fn script_session_held(&self) -> bool {
        self.script.0.try_lock().is_err()
    }

    pub(crate) fn script_runtime_state(&self) -> ScriptRunState {
        self.script.0.lock().unwrap().runtime.clone()
    }

    /// 交互脚本的工作线程是否仍在运行（收尾完成前为真）。
    #[cfg(test)]
    pub(crate) fn script_active(&self) -> bool {
        let session = self.script.0.lock().unwrap();
        session.active.is_some() || session.flow.is_some()
    }

    /// 同一把锁下检查是否已空闲并读取终态快照，避免两次加锁之间线程退出返回陈旧 `running`（FR-55）。
    #[cfg(test)]
    pub(crate) fn script_state_if_idle(&self) -> Option<Value> {
        let session = self.script.0.lock().unwrap();
        (session.active.is_none() && session.flow.is_none())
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
        self.start_script_bundle(bundle, program)
    }

    /// 自动流程交接：在会话锁内执行 `commit`（把运行槽推进到 `Running`），成功才发布运行态。
    /// 停止请求先取消令牌再取会话锁，因此要么让 `commit` 失败，要么看到运行态并改为“停止中”。
    /// `unverified` 随运行态一起发布，别的窗口和刷新后的页面没有启动回执，也要标得出来（#104）。
    pub(crate) fn begin_flow(
        &self,
        run: u64,
        unverified: bool,
        commit: impl FnOnce() -> bool,
    ) -> bool {
        let mut session = self.script.0.lock().unwrap();
        if !commit() {
            return false;
        }
        session.flow = Some(run);
        session.unverified = unverified;
        session.runtime = ScriptRunState {
            status: ScriptStatus::Running,
            ..ScriptRunState::default()
        };
        self.emit(session.event());
        true
    }

    /// 编号为 `run` 的自动流程正在运行时发布“停止中”。准备期没有运行态可改，重复停止不重复发布，
    /// 上一轮迟到的停止也不能改写新一轮的状态。
    pub(crate) fn publish_flow_stopping(&self, run: u64) {
        let mut session = self.script.0.lock().unwrap();
        if session.flow == Some(run) && session.runtime.status == ScriptStatus::Running {
            session.runtime.status = ScriptStatus::Stopping;
            self.emit(session.event());
        }
    }

    /// SPEC-LOCK / FR-55：自动流程收尾的最后一步。运行槽和手柄预留已释放，并与交还登记同时生效，
    /// 界面据此解锁启动按钮后可以立即开始下一次。
    pub(crate) fn finish_flow(&self, state: ScriptRunState) {
        #[cfg(test)]
        if let Some(hook) = self.frlg.finish_hook.lock().unwrap().take() {
            hook(self);
        }
        let mut session = self.script.0.lock().unwrap();
        session.flow = None;
        session.runtime = state;
        self.emit(session.event());
    }

    /// 是否有编辑器脚本占用脚本会话。
    pub(crate) fn editor_script_running(&self) -> bool {
        self.script.0.lock().unwrap().active.is_some()
    }

    /// 在交互工具槽中运行已编译的编辑器脚本包（珍钻复刻与手动脚本页专用）。
    pub(crate) fn start_script_bundle(
        &self,
        bundle: ScriptBundle,
        program: ecs_runtime::ScriptProgram,
    ) -> Result<(), GatewayError> {
        let (commands, receiver) = mpsc::channel();
        let gateway = self.clone();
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
        let cancel = permit.cancel_token();
        // 与主线相同：编辑器脚本取接管之后的当前视频代。
        let generation = self.frames.generation();
        let mut session = self.script.0.lock().unwrap();
        self.spawn("editor-script", move || {
            // 入口先发布初始运行态，再允许第一条指令写手柄。
            drop(gateway.script.0.lock().unwrap());
            // SPEC-LOCK：忙碌由持有交互工具槽的工作线程在执行首条指令前发布，与收尾的空闲同一线程、
            // 先后固定。首条语句就出错的脚本可能在启动入口返回前收尾，若由启动入口发布，
            // 它读到的已是空闲，界面收不到这次运行的忙碌与随后的空闲。
            gateway.sync_activity();
            gateway.run_editor_script(permit, lease, (bundle, program), generation, receiver);
        })?;
        session.runtime = ScriptRunState {
            status: ScriptStatus::Running,
            ..ScriptRunState::default()
        };
        session.active = Some(ScriptWorker { cancel, commands });
        self.emit(session.event());
        #[cfg(test)]
        let started_hook = session.started_hook.take();
        drop(session);
        #[cfg(test)]
        if let Some(hook) = started_hook {
            hook();
        }
        Ok(())
    }

    fn run_editor_script(
        &self,
        permit: InteractivePermit,
        lease: ControllerLease,
        script: (ScriptBundle, ecs_runtime::ScriptProgram),
        video_generation: u64,
        commands: mpsc::Receiver<Control>,
    ) {
        let cancel = permit.cancel_token();
        let controller_generation = lease.token().connection_generation;
        let (mut bundle, program) = script;
        let labels = std::mem::take(&mut bundle.labels);
        let mut evaluator =
            VisionLabelEvaluator::new(self.frames.as_ref(), video_generation, &labels);
        if let Some(ocr) = &self.ocr {
            evaluator = evaluator.with_ocr(ocr.as_ref());
        }
        let mut sink = EditorGamepad {
            cancel: &cancel,
            pad: LeaseGamepadSink::new(lease),
        };
        let mut output = |alert, message: &str, location: &ecs_runtime::ScriptLocation| {
            self.publish_script_output(alert, message, location, None);
            Ok(())
        };
        let mut runtime = ScriptRuntime::new(
            "editor",
            program,
            ScriptClock(self.clock.as_ref()),
            &mut sink,
            &mut evaluator,
        )
        .with_output(&mut output);
        let mut host = EditorHost {
            gateway: self,
            cancel: &cancel,
            controller_generation,
            bundle,
            commands,
            pending: None,
        };
        // 正常结束、停止和出错都由解释器终态描述，统一在收尾时发布。
        let _ = drive_script(&mut runtime, &mut host);
        let state = runtime.state();
        drop(runtime);
        drop(sink);
        self.finish_script_worker(permit, state);
    }

    fn finish_script_worker(&self, permit: InteractivePermit, state: ScriptRunState) {
        let mut session = self.script.0.lock().unwrap();
        session.active = None;
        session.runtime = state;
        // SPEC-LOCK / R.4：先归还交互槽再发布终态，玩家看到脚本结束即可再次启动，不会被误拒为
        // `TOOL_BUSY`。会话锁持有到终态发布完，下一次运行的状态不会排到它前面。
        permit.complete();
        self.emit(session.event());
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

    /// 取消编辑器脚本，断开或更换伊机控时调用。
    pub(crate) fn cancel_editor_script(&self) {
        let session = self.script.0.lock().unwrap();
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
                    return Err(GatewayError::new(
                        "请先连接伊机控，并待自动脚本结束后再行录制。",
                    ));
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
        let can_pause = self.flow.is_none();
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
        if self.flow.is_some() && self.unverified {
            state["unverified"] = true.into();
        }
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

// H14 / FR-28：编辑器脚本每执行一步都立即发布位置，热改后也能看到当前行。
// 错误与结束由收尾在归中后发布。
fn publish_progress(progress: ScriptProgress) -> bool {
    progress != ScriptProgress::Finished
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slot_order;

    /// SPEC-LOCK：首条语句就出错或立即结束的脚本，可能在启动入口返回前已经收尾。
    /// 界面仍须依次收到这次运行的忙碌和空闲。
    #[test]
    fn script_finished_before_the_start_returns_still_publishes_busy_then_idle() {
        for (text, status) in [("$a = 0\nWAIT 1 / $a\n", "error"), ("PRINT 完成\n", "idle")] {
            let dir = tempfile::tempdir().unwrap();
            let mut options = crate::GatewayOptions::new(dir.path(), dir.path());
            // 关闭后台扫描，避免它在脚本运行期间碰巧补发忙碌。
            options.manual_scan = true;
            let gateway = CoreGateway::new(options).unwrap();
            gateway
                .controller_port()
                .connect_with(
                    "COM17",
                    Box::new(controller_port::MockEasyConTransport::new()),
                )
                .unwrap();
            gateway.sync_controller();
            // 启动入口停在放行工作线程之后，直到脚本发布终态并交还交互工具槽。
            let terminal = gateway.subscribe_events();
            let worker = gateway.clone();
            gateway.script.0.lock().unwrap().started_hook = Some(Box::new(move || {
                loop {
                    let event = terminal
                        .recv_timeout(Duration::from_secs(10))
                        .expect("脚本没有结束")
                        .event;
                    if event["type"] == "script.state" && event["state"]["status"] != "running" {
                        break;
                    }
                }
                // 收尾持会话锁发布终态并交还工具槽，取得该锁即表示两者都已完成。
                assert!(!worker.script_active());
                assert!(!worker.arbiter.interactive_tools().is_occupied());
            }));
            let events = gateway.subscribe_events();
            gateway
                .request("scripts.run", json!({"path": "p.ecs", "text": text}))
                .unwrap();
            let events: Vec<_> = events.try_iter().map(|e| e.event).collect();
            gateway.shutdown_drain().unwrap();
            let last = events.iter().rfind(|e| e["type"] == "script.state");
            assert_eq!(last.unwrap()["state"]["status"], status, "{text}");
            let activity: Vec<_> = events
                .iter()
                .filter(|e| e["type"] == "app.activity")
                .map(|e| {
                    let activity = &e["activity"];
                    (
                        activity["busy"].clone(),
                        activity["blockers"][0]["kind"].clone(),
                    )
                })
                .collect();
            assert_eq!(
                activity,
                [(json!(true), json!("script")), (json!(false), Value::Null)],
                "{text}"
            );
        }
    }

    // SPEC-LOCK：交互槽归还后、终态发布前就获准的下一次脚本，运行态与按键须排在本次终态之后。
    // 守住“会话锁持有到发布完”，先放锁再发布时，下一次的按键会早于本次终态。
    #[test]
    fn next_script_state_and_keys_follow_the_finished_run() {
        for text in ["WAIT 10\n", "WAIT 10\n$a = 0\n$b = 1 / $a\n"] {
            let dir = tempfile::tempdir().unwrap();
            let clock = std::sync::Arc::new(arbiter::VirtualClock::default());
            let mut options = crate::GatewayOptions::new(dir.path(), dir.path());
            options.manual_scan = true;
            options.clock = Some(clock.clone());
            let gateway = CoreGateway::new(options).unwrap();
            let serial = controller_port::MockEasyConTransport::new();
            let trail = slot_order::Trail::default();
            let keys = trail.clone();
            serial.observe_reports(move |report| {
                if report.buttons == [SwitchButton::A] {
                    keys.push("按下 A");
                }
            });
            gateway
                .controller_port()
                .connect_with("COM17", Box::new(serial))
                .unwrap();
            slot_order::NextStart {
                command: "scripts.run",
                payload: json!({"path":"next.ecs","text":"A 10\n"}),
                ending: |event| {
                    event["type"] == "script.state"
                        && matches!(event["state"]["status"].as_str(), Some("idle" | "error"))
                },
                locked: |gateway| gateway.script.0.try_lock().is_err(),
                label: |event| {
                    (event["type"] == "script.state").then(|| {
                        match event["state"]["status"].as_str() {
                            Some("idle" | "error") => "终态",
                            _ => "运行态",
                        }
                    })
                },
                evidence: "按下 A",
            }
            .arm(&gateway, &trail);
            let events = gateway.subscribe_events();
            gateway
                .request("scripts.run", json!({"path":"first.ecs","text":text}))
                .unwrap();
            // 启动请求已返回，脚本停在 WAIT。此后只有它的工作线程会取会话锁。
            loop {
                let event = events.recv_timeout(Duration::from_secs(10)).unwrap().event;
                if event["type"] == "script.state" && event["state"]["waitLeftMs"] == 10 {
                    break;
                }
            }
            clock.advance_to(10);
            let seen = trail.wait_for("按下 A");
            assert_eq!(
                seen[..4.min(seen.len())],
                ["运行态", "终态", "运行态", "按下 A"],
                "{text}"
            );
            gateway.shutdown_drain().unwrap();
        }
    }

    // H14 / FR-28：运行、等待与暂停都立即可见，只有结束留给收尾发布。
    #[test]
    fn editor_progress_is_published_immediately_except_the_end() {
        use ScriptProgress::*;
        for visible in [Runnable, Waiting(10), Waiting(1), Paused] {
            assert!(publish_progress(visible), "{visible:?}");
        }
        assert!(!publish_progress(Finished));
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
