//! 手动测种与校正。仅实际接受的结果可更新实时推进锚点。

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use arbiter::{CancelToken, InteractivePermit};
use bdsp_actions::blink::{
    BlinkActionError, BlinkCapture, BlinkCaptureConfig, BlinkEntryMode, BlinkEvent,
    blink_keepalive_due, capture_player_blinks, capture_seed_munchlax_64, player_seed_anchor,
    reidentify_seed_with_limit,
};
use bdsp_config_store::seed_config::SeedKind;
use bdsp_rng::{
    blink::{AdvAnchor, AdvanceMode, REGULAR_LAST_ADVANCE, ReidentifyMode, project_adv},
    prng::SeedPair64,
};
use run_kit::clock::CaptureClock;
use run_kit::timing::ActionContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use table_and_logs::{LogLevel, LogMessage};
use video_hub::FrameHub;

use crate::{
    CoreGateway, GatewayError, decode,
    seed::{ResolvedSeed, save_before_probe_error, vision_rect},
    wall_ms,
};

/// 手动 40 眨测种与校正超时预算（10 分钟）。
const CAPTURE_TIMEOUT_MS: u64 = 600_000;
/// 手动小卡比兽 64 眨测种超时预算（20 分钟，覆盖长间隔 64 眨回放与实机采集）。
const TID_CAPTURE_TIMEOUT_MS: u64 = 1_200_000;

fn manual_capture_timeout_ms(mode: Mode) -> u64 {
    if matches!(mode, Mode::Tid) {
        TID_CAPTURE_TIMEOUT_MS
    } else {
        CAPTURE_TIMEOUT_MS
    }
}

#[derive(Default)]
pub(crate) struct CaptureState(Mutex<CaptureSession>);

#[derive(Default)]
struct CaptureSession {
    // 测试固定入口晚于工作线程收尾的交错。
    #[cfg(test)]
    started_hook: Option<Box<dyn FnOnce() + Send>>,
    capture: Option<CancelToken>,
    live: Option<CancelToken>,
    accepted: Option<Accepted>,
    attempt: Option<Value>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Mode {
    Seed,
    Tid,
    Correction,
}

/// 配置试测传 `test: true` 和已保存 `seedConfigId`；兼容手动入口的旧 `configId` 字段。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CaptureConfigRequest {
    #[serde(alias = "configId")]
    seed_config_id: Option<String>,
    #[serde(default)]
    test: bool,
    #[serde(default)]
    use_draft: bool,
    #[serde(default)]
    unsaved_changes: bool,
}

impl CaptureConfigRequest {
    fn config_id(&self) -> Result<&str, GatewayError> {
        // SPEC-15: 兼容旧请求以便给出保存提示，但不允许拿任何草稿开始采集。
        if self.use_draft || self.unsaved_changes {
            return Err(save_before_probe_error());
        }
        self.seed_config_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                if self.test {
                    save_before_probe_error()
                } else {
                    GatewayError::new("请选择测种配置。")
                }
            })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartRequest {
    #[serde(flatten)]
    config: CaptureConfigRequest,
    mode: Mode,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CorrectRequest {
    #[serde(flatten)]
    config: CaptureConfigRequest,
    seed0: String,
    seed1: String,
    npc_mode: Option<NpcMode>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum NpcMode {
    Normal,
    OnePkNpc,
}

#[derive(Clone, Copy)]
struct Correction {
    seed: SeedPair64,
    npc_mode: NpcMode,
}

#[derive(Clone, Copy)]
struct Accepted {
    generation: u64,
    mode: Mode,
    seed: SeedPair64,
    anchor: AdvAnchor,
    measured_at: u64,
}

impl Accepted {
    fn wire(self, adv: u64) -> Value {
        json!({"mode":self.mode,"seed0":format!("{:016X}",self.seed.0),"seed1":format!("{:016X}",self.seed.1),"adv":adv,"measuredAt":self.measured_at})
    }
}

impl CoreGateway {
    pub(crate) fn request_capture(
        &self,
        command: &str,
        payload: Value,
    ) -> Result<Value, GatewayError> {
        match command {
            "capture.start" => {
                let request: StartRequest = decode(payload)?;
                if matches!(request.mode, Mode::Correction) {
                    return Err(GatewayError::new("捕获模式无效。"));
                }
                self.start_capture(
                    request.mode,
                    request.config.config_id()?,
                    request.config.test,
                    None,
                )?;
            }
            "capture.correct" => {
                let request: CorrectRequest = decode(payload)?;
                let config_id = request.config.config_id()?;
                let seed = SeedPair64(
                    parse_seed_word(&request.seed0)?,
                    parse_seed_word(&request.seed1)?,
                );
                if seed == SeedPair64(0, 0) {
                    return Err(GatewayError::new("Seed 不可全为零。"));
                }
                let npc_mode = if request.config.test {
                    // 试测在读盘后按保存的 onePkNpc 决定眨眼模式。
                    NpcMode::Normal
                } else {
                    request
                        .npc_mode
                        .ok_or_else(|| GatewayError::new("请选择校正模式。"))?
                };
                self.start_capture(
                    Mode::Correction,
                    config_id,
                    request.config.test,
                    Some(Correction { seed, npc_mode }),
                )?;
            }
            "capture.stop" => {
                let state = self.lock_capture();
                // SPEC-15/18：编辑卡卸载时发出的停止可能晚于下一次手动捕获，持同一把锁核对来源。
                // 手动采集的进度省略 test。旧窗口的空参数仍停止当前采集。
                let testing = state.attempt.as_ref().is_some_and(|a| a["test"] == true);
                if let Some(cancel) = &state.capture
                    && payload.get("test").is_none_or(|test| test == testing)
                {
                    cancel.cancel();
                }
            }
            "capture.state" => return Ok(self.capture_state_wire()),
            "capture.liveStart" => {
                let mut state = self.lock_capture();
                self.start_live(&mut state)?;
            }
            "capture.liveStop" => self.stop_capture_live(),
            _ => return Err(GatewayError::new("未知的捕获命令。")),
        }
        Ok(Value::Null)
    }

    /// 等持有会话锁的一方发布完，见网关的 `wait_interactive_results`。
    pub(crate) fn wait_capture_published(&self) {
        self.wait_session(&self.capture.0);
    }

    // SPEC-LOCK：持锁发布时异常，已登记的采集和走表仍要能停止；不能丢掉会话或连累关窗排空。
    fn lock_capture(&self) -> MutexGuard<'_, CaptureSession> {
        self.capture
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn active_capture(&self) -> bool {
        self.lock_capture().capture.is_some()
    }

    pub(crate) fn capture_state_wire(&self) -> Value {
        let state = self.lock_capture();
        let mut wire = json!({"live":state.live.is_some()});
        if let Some(seed) = self.last_successful_seed() {
            wire["lastSuccessfulSeed"] = seed;
        }
        if let Some(accepted) = state.accepted {
            wire["accepted"] = accepted.wire(accepted.anchor.advances);
        }
        if let Some(attempt) = &state.attempt {
            wire["attempt"] = attempt.clone();
        }
        wire
    }

    /// 隐藏实时推进，保留测量锚点供同一视频代重新打开。
    pub(crate) fn stop_capture_live(&self) {
        let mut state = self.lock_capture();
        if let Some(cancel) = state.live.take() {
            cancel.cancel();
            if let Some(accepted) = state.accepted {
                self.publish_live(accepted, false);
            }
        }
    }

    fn start_capture(
        &self,
        mode: Mode,
        config_id: &str,
        test: bool,
        mut correction: Option<Correction>,
    ) -> Result<(), GatewayError> {
        // SPEC-15: 先校验试测是否已保存，设备故障不能覆盖明确的保存提示。
        let saved_probe = test
            .then(|| self.resolve_seed(config_id, true))
            .transpose()?;
        let frame = self.lookup_frame(None, None)?;
        let generation = frame.video_generation;
        let seed = match saved_probe {
            Some(seed) => seed,
            None => self.resolve_seed(config_id, false)?,
        };
        if test && let Some(correction) = &mut correction {
            correction.npc_mode = if seed.config.one_pk_npc {
                NpcMode::OnePkNpc
            } else {
                NpcMode::Normal
            };
        }
        let region = seed.config.roi;
        let template_size = seed.template_size;
        // SPEC-15: 两类模板都允许闭区间配置。匹配分数下界只判闭眼，空区间仍可启动采集。
        if !(0.0..=1.0).contains(&seed.config.threshold) {
            return Err(GatewayError::new("匹配阈值须为 0 至 1。"));
        }
        // SPEC-15: 手动采集和试测检查同一份保存尺寸，识别区越界要在申请采集槽或发键前报错。
        if !vision_rect(region).fits(frame.width, frame.height) {
            return Err(GatewayError::new("眼睛范围须完整位于当前画面之内"));
        }
        // SPEC-15: 逐边比较模板与识别区的原始像素，同尺寸恰好可以匹配。
        for (axis, template, search) in [
            ("宽度", template_size.0, region.w),
            ("高度", template_size.1, region.h),
        ] {
            if template > search {
                return Err(GatewayError::new(format!(
                    "眼睛模板的{axis}（{template} 像素）大于眼睛范围的{axis}（{search} 像素）"
                )));
            }
        }
        let npc = if matches!(mode, Mode::Tid) {
            0
        } else {
            u8::try_from(seed.config.npc).map_err(|_| GatewayError::new("NPC 数须为 0 至 255。"))?
        };
        let total = match (mode, correction.map(|value| value.npc_mode)) {
            (Mode::Seed, _) => 40,
            (Mode::Tid, _) => 64,
            (_, Some(NpcMode::OnePkNpc)) => 20,
            _ => 7,
        };
        let permit = self
            .arbiter
            .interactive_tools()
            .try_acquire()
            .map_err(crate::capture::interactive_admission_error)?;
        let cancel = permit.cancel_token();
        let gateway = self.clone();
        let mut state = self.lock_capture();
        // 前一次采集归还交互槽后仍持有该锁，直到结果发布完。任务开始后从该锁读到完整进度。
        self.spawn("manual-capture", move || {
            gateway.run_capture(permit, mode, generation, seed, npc, total, test, correction)
        })?;
        state.capture = Some(cancel);
        self.publish_capture_progress(&mut state, mode, 0, total, test);
        if !test && let Some(live) = state.live.take() {
            live.cancel();
            if let Some(accepted) = state.accepted {
                self.publish_live(accepted, false);
            }
        }
        #[cfg(test)]
        let started_hook = state.started_hook.take();
        drop(state);
        #[cfg(test)]
        if let Some(hook) = started_hook {
            hook();
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_capture(
        &self,
        permit: InteractivePermit,
        mode: Mode,
        generation: u64,
        seed: ResolvedSeed,
        npc: u8,
        total: usize,
        test: bool,
        correction: Option<Correction>,
    ) {
        let token = permit.cancel_token();
        {
            // 等待入口发布进度后才提交识别参数，也避免启动前就发生设备接管。
            let _state = self.lock_capture();
            if !token.is_cancelled() && self.frames.generation() == generation {
                self.set_capture_overlay(generation, Some(&seed));
            }
        }
        // SPEC-LOCK：由持槽线程在会话锁外发布忙碌，即使首帧换源或已取消也先于结果与空闲。
        self.sync_activity();
        let entry = if test { "试测：" } else { "" };
        let action = match mode {
            Mode::Seed => "测种",
            Mode::Tid => "TID 测种",
            Mode::Correction => "校正",
        };
        let mut log = LogMessage::new(
            wall_ms(),
            LogLevel::Info,
            "capture",
            format!("{entry}{action}开始，须记录 {total} 次眨眼"),
        );
        log.context = BTreeMap::from([
            ("mode".into(), json!(mode)),
            ("test".into(), json!(test)),
            ("configId".into(), json!(seed.config.id)),
            ("threshold".into(), json!(seed.config.threshold)),
            ("roi".into(), json!(seed.config.roi)),
            (
                "templateSize".into(),
                json!({"w":seed.template_size.0,"h":seed.template_size.1}),
            ),
            ("videoGeneration".into(), json!(generation)),
            ("npc".into(), json!(npc)),
            ("total".into(), json!(total)),
            ("done".into(), json!(0)),
            ("status".into(), json!("running")),
            ("stage".into(), json!("observe")),
        ]);
        if test && seed.config.kind == SeedKind::Transition {
            // SPEC-15: 过场试测保留磁盘高级参数便于核对；手动校正从观测末眨起算，无白屏段。
            log.context
                .insert("advanced".into(), json!(seed.config.advanced));
        }
        if let Some(correction) = correction {
            log.context
                .insert("maxAdv".into(), json!(REGULAR_LAST_ADVANCE));
            log.context
                .insert("npcMode".into(), json!(correction.npc_mode));
            log.context
                .insert("seed0".into(), json!(format!("{:016X}", correction.seed.0)));
            log.context
                .insert("seed1".into(), json!(format!("{:016X}", correction.seed.1)));
        }
        self.logs.publish(log.clone());
        self.sync_logs();
        let controller = self.controller.output();
        let lease = if blink_keepalive_due(10, total)
            && controller.baud_rate.is_some()
            && !token.is_cancelled()
            && self.frames.generation() == generation
        {
            // SPEC-18: 已连接手柄占锁失败仍可观测，但必须告警让玩家知道未执行保活。
            match self.controller.acquire() {
                Ok(lease) => Some(lease),
                Err(error) => {
                    self.capture_keepalive_warning(mode, test, None, &error);
                    None
                }
            }
        } else {
            None
        };
        let clock = CaptureClock {
            clock: self.clock.as_ref(),
            token: &token,
        };
        // SPEC-06/18：保活期间虚拟时间可能停住，同代故障仍须打断租期并松键，收尾保留故障原因。
        let virtual_fault = || {
            self.clock
                .is_virtual()
                .then(|| self.frames.hard_fault(generation))
                .flatten()
        };
        let cancelled = || {
            token.is_cancelled()
                || self.frames.generation() != generation
                || virtual_fault().is_some()
        };
        let capture = BlinkCapture {
            ctx: ActionContext::new(&clock, &cancelled),
            hub: self.frames.as_ref(),
            video_generation: generation,
            template: &seed.template,
            config: BlinkCaptureConfig {
                region: vision_rect(seed.config.roi),
                threshold: seed.config.threshold,
                entry: BlinkEntryMode::ManualOrConfigTest,
                timeout_ms: manual_capture_timeout_ms(mode),
            },
            keepalive: lease.as_ref(),
        };
        let mut done = 0;
        let on_event = |event| {
            match event {
                BlinkEvent::Diagnostics {
                    skipped_frames,
                    ring_overflows,
                } => {
                    log.context
                        .insert("skippedFrames".into(), json!(skipped_frames));
                    log.context
                        .insert("ringOverflows".into(), json!(ring_overflows));
                }
                BlinkEvent::Progress(progress) => {
                    done = progress.done;
                    if !cancelled() {
                        let mut state = self.lock_capture();
                        self.publish_capture_progress(&mut state, mode, done, total, test);
                    }
                }
                BlinkEvent::Sample(sample) => {
                    if !cancelled() {
                        self.publish_blink_sample(generation, Some(&seed.config.id), sample);
                    }
                }
                // SPEC-18: 实际写入失败继续观测，将眨次和驱动错误推给日志与工具页。
                BlinkEvent::KeepAliveFailed { blink, error } => {
                    self.capture_keepalive_warning(mode, test, Some(blink), &error);
                }
            }
        };
        let mut failed_observation = None;
        let result = match (mode, correction) {
            (Mode::Seed, _) => {
                capture_player_blinks(&capture, total, on_event).and_then(|observation| {
                    let result = player_seed_anchor(&observation, npc);
                    // 求解期间停止或视频换代时，优先收尾，不能发布求解结果或据此更新锚点。
                    capture.ctx.check()?;
                    if result.is_err() {
                        failed_observation = Some(observation);
                    }
                    result.map(|anchor| (anchor.state.into(), anchor))
                })
            }
            (Mode::Tid, _) => capture_seed_munchlax_64(&capture, on_event)
                .map(|result| (result.anchor.state.into(), result.anchor)),
            (Mode::Correction, Some(correction)) => {
                let reidentify_mode = match correction.npc_mode {
                    NpcMode::Normal => ReidentifyMode::Regular { npc },
                    NpcMode::OnePkNpc => ReidentifyMode::OnePokemonNpc,
                };
                // SPEC-25: 手动校正无提示，7/20 眨均覆盖 0..=1_000_000，含最后一帧。
                reidentify_seed_with_limit(
                    &capture,
                    correction.seed.into(),
                    None,
                    reidentify_mode,
                    0,
                    REGULAR_LAST_ADVANCE,
                    on_event,
                )
                .map(|result| {
                    (
                        correction.seed,
                        AdvAnchor {
                            state: result.state,
                            advances: result.advances,
                            measured_at_sec: result.measured_at_sec,
                            mode: correction_advance_mode(correction.npc_mode, npc),
                        },
                    )
                })
            }
            _ => Err(bdsp_actions::blink::BlinkActionError::InvalidConfig),
        };
        if let Some(lease) = lease {
            let _ = lease.release_neutral().or_else(|_| {
                lease.release_with_deadline(Instant::now() + Duration::from_millis(500));
                Ok::<(), controller_port::ControllerError>(())
            });
        }
        let mut state = self.lock_capture();
        let (status, (stage, stage_label), message, accepted) = if token.is_cancelled() {
            (
                "stopped",
                ("cancelled", "停止"),
                "测种已停止，仍保留上次求得的 Seed。".to_owned(),
                None,
            )
        } else if self.frames.generation() != generation {
            (
                "failed",
                ("sourceChanged", "视频源更换"),
                "视频源已断开或更换，本次测种已停止。".to_owned(),
                None,
            )
        } else if let Some(error) = virtual_fault() {
            ("failed", ("observe", "采集"), error.to_string(), None)
        } else {
            match result {
                Ok((seed, anchor)) => {
                    let age_ms = self
                        .clock
                        .now_ms()
                        .saturating_sub((anchor.measured_at_sec * 1000.0).round() as u64);
                    let accepted = Accepted {
                        generation,
                        mode,
                        seed,
                        anchor,
                        measured_at: wall_ms().saturating_sub(age_ms),
                    };
                    let message = match mode {
                        Mode::Seed => "已求得 Seed".to_owned(),
                        Mode::Tid => "已求得 Seed".to_owned(),
                        Mode::Correction => format!("校正完成，当前 Adv {}", anchor.advances),
                    };
                    ("success", ("complete", "完成"), message, Some(accepted))
                }
                Err(error) => {
                    let stage = match error {
                        BlinkActionError::Solver(_) => ("solve", "求解"),
                        BlinkActionError::ReidentifyNotFound => ("reidentify", "校正搜索"),
                        _ => ("observe", "采集"),
                    };
                    ("failed", stage, error.to_string(), None)
                }
            }
        };
        let mut event = accepted.map_or_else(
            || json!({"mode":mode}),
            |accepted| accepted.wire(accepted.anchor.advances),
        );
        if let Some(accepted) = accepted.filter(|_| !matches!(mode, Mode::Correction)) {
            let words = bdsp_rng::prng::SeedState32::from(accepted.seed).0;
            event["seeds"] = json!(words.map(|word| format!("{word:08X}")));
        }
        event["type"] = json!("capture.result");
        event["ok"] = json!(accepted.is_some());
        event["message"] = json!(message);
        let mut attempt =
            json!({"mode":mode,"done":done,"total":total,"status":status,"message":message});
        if test {
            event["test"] = json!(true);
            attempt["test"] = json!(true);
        }
        log.ts = wall_ms();
        log.level = if status == "failed" {
            LogLevel::Error
        } else {
            LogLevel::Info
        };
        log.summary = format!("{entry}{action}（{stage_label}，{done}/{total}）：{message}");
        log.context.insert("status".into(), json!(status));
        log.context.insert("stage".into(), json!(stage));
        log.context.insert("done".into(), json!(done));
        if stage == "solve"
            && let Some(observation) = failed_observation
        {
            log.context.insert("observation".into(), json!(observation));
        }
        self.logs.publish(log);
        self.sync_logs();
        state.attempt = Some(attempt);
        self.end_capture(permit, state, (mode, test, generation), event, accepted);
    }

    /// 采集收尾的最后一步，调用前手柄已归中、终态日志已写入。先归还交互槽，再发布结果：
    /// 收到 `capture.lastSuccessfulSeed` 或 `capture.result` 即可再次启动，不会被误拒为 `TOOL_BUSY`。
    /// `state` 是采集会话锁，持有到结果发布完，期间获准的下一次采集要等本次结果发完才公布进度。
    fn end_capture(
        &self,
        permit: InteractivePermit,
        mut state: MutexGuard<'_, CaptureSession>,
        (mode, test, generation): (Mode, bool, u64),
        event: Value,
        accepted: Option<Accepted>,
    ) {
        state.capture = None;
        // 识别框在归还槽之前清除，避免清掉随后启动的任务的识别框。
        self.set_capture_overlay(generation, None);
        // SPEC-LOCK / R.4：槽空出后结果才对外可见。终态日志不能移到这之后，关窗排空等到槽归还就落盘。
        permit.complete();
        if let Some(accepted) = accepted.filter(|_| test || !matches!(mode, Mode::Correction)) {
            // SPEC-15: 试测校正写入观测末眨的真实状态；手动校正仅更新自身走表锚点。
            self.record_last_successful_seed(
                accepted.anchor.state.into(),
                if test { "probe" } else { "manual" },
            );
        }
        self.emit(event);
        if !test && let Some(accepted) = accepted {
            state.accepted = Some(accepted);
            let _ = self.start_live(&mut state);
        }
        drop(state);
        self.publish_current_overlay();
        self.sync_activity();
    }

    fn capture_keepalive_warning(
        &self,
        mode: Mode,
        test: bool,
        blink: Option<usize>,
        error: &controller_port::ControllerError,
    ) {
        let message = match blink {
            Some(0) => format!("采集前未能唤醒画面：{error}"),
            Some(blink) => format!("第 {blink} 次眨眼时保活失败：{error}"),
            None => format!("保活未能取得手柄控制权：{error}"),
        };
        let mut warning = LogMessage::new(wall_ms(), LogLevel::Warn, "capture", &message);
        warning.context = BTreeMap::from([
            ("mode".into(), json!(mode)),
            ("test".into(), json!(test)),
            ("blink".into(), json!(blink)),
            ("stage".into(), json!("keepAlive")),
        ]);
        self.logs.publish(warning);
        self.sync_logs();
        self.emit(json!({"type":"capture.warning","mode":mode,"test":test,"blink":blink,"message":message}));
    }

    fn publish_capture_progress(
        &self,
        state: &mut CaptureSession,
        mode: Mode,
        done: usize,
        total: usize,
        test: bool,
    ) {
        let mut attempt = json!({"mode":mode,"done":done,"total":total});
        if test {
            attempt["test"] = json!(true);
        }
        let mut event = attempt.clone();
        attempt["status"] = json!("running");
        event["type"] = json!("capture.progress");
        state.attempt = Some(attempt);
        self.emit(event);
    }

    fn start_live(&self, state: &mut CaptureSession) -> Result<(), GatewayError> {
        let accepted = state
            .accepted
            .filter(|accepted| accepted.generation == self.frames.generation())
            .ok_or_else(|| GatewayError::new("请先完成测种或校正。"))?;
        if state.live.is_some() {
            return Ok(());
        }
        let cancel = CancelToken::default();
        let token = cancel.clone();
        let gateway = self.clone();
        self.spawn("manual-capture-live", move || {
            while !token.wait_cancelled_until(Instant::now() + Duration::from_millis(200)) {
                let mut state = gateway.lock_capture();
                if token.is_cancelled() {
                    return;
                }
                if gateway.stopping() || gateway.frames.generation() != accepted.generation {
                    state.live = None;
                    gateway.publish_live(accepted, false);
                    return;
                }
                gateway.publish_live(accepted, true);
            }
        })?;
        state.live = Some(cancel);
        self.publish_live(accepted, true);
        Ok(())
    }

    fn publish_live(&self, accepted: Accepted, active: bool) {
        let adv = project_adv(&accepted.anchor, self.clock.now_ms() as f64 / 1000.0)
            .unwrap_or(accepted.anchor.advances);
        let mut event = accepted.wire(adv);
        event["type"] = json!("capture.live");
        event["active"] = json!(active);
        self.emit(event);
    }
}

/// 将交互槽的准入失败转为桌面可显示的错误。
pub(crate) fn interactive_admission_error(error: arbiter::AdmissionError) -> GatewayError {
    use arbiter::AdmissionError;
    match error {
        AdmissionError::Closed => {
            GatewayError::coded("SHUTTING_DOWN", "程序正在关闭，不再接受新的任务。")
        }
        AdmissionError::AutomationBusy | AdmissionError::InteractiveBusy => {
            GatewayError::coded("TOOL_BUSY", "已有任务正在运行，请停止后重试。")
        }
        AdmissionError::IdExhausted => GatewayError::new("任务编号已用尽，请重启应用。"),
    }
}

fn correction_advance_mode(mode: NpcMode, npc: u8) -> AdvanceMode {
    // SPEC-25: 7 眨沿用 1.018 s 线性走表；20 眨从末眨开始包含 1 只宝可梦的 Timeline。
    match mode {
        NpcMode::Normal => AdvanceMode::Player { npc },
        NpcMode::OnePkNpc => AdvanceMode::Timeline {
            npc,
            pokemon_npc: 1,
        },
    }
}

fn parse_seed_word(value: &str) -> Result<u64, GatewayError> {
    if value.is_empty() || value.len() > 16 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(GatewayError::new(
            "Seed0 与 Seed1 均须为 1 至 16 位十六进制数。",
        ));
    }
    u64::from_str_radix(value, 16).map_err(GatewayError::from_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slot_order;

    #[test]
    fn manual_capture_timeout_extends_for_munchlax_64_blinks() {
        assert_eq!(manual_capture_timeout_ms(Mode::Seed), 600_000);
        assert_eq!(manual_capture_timeout_ms(Mode::Correction), 600_000);
        assert_eq!(manual_capture_timeout_ms(Mode::Tid), 1_200_000);
    }

    fn accepted(gateway: &CoreGateway) -> Accepted {
        let seed = SeedPair64(1, 2);
        Accepted {
            generation: gateway.frames.generation(),
            mode: Mode::Seed,
            seed,
            anchor: AdvAnchor {
                state: bdsp_rng::prng::Xorshift128::new(seed).state(),
                advances: 0,
                measured_at_sec: 0.0,
                mode: AdvanceMode::Player { npc: 0 },
            },
            measured_at: 0,
        }
    }

    // SPEC-LOCK：交互槽归还后、结果发布前就获准的下一次采集，进度须排在本次全部事件之后。
    // 守住“会话锁持有到发布完”，先放锁再发布时，下一次的进度会插到本次结果之前。
    #[test]
    fn next_capture_progress_follows_every_event_of_the_finished_one() {
        for (test, own) in [
            (true, &["capture.lastSuccessfulSeed", "capture.result"][..]),
            (
                false,
                &[
                    "capture.lastSuccessfulSeed",
                    "capture.result",
                    "capture.live",
                ][..],
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let gateway = slot_order::gateway(&dir);
            slot_order::saved_seed(&gateway);
            let accepted = accepted(&gateway);
            let trail = slot_order::Trail::default();
            slot_order::NextStart {
                command: "capture.start",
                payload: json!({"seedConfigId":"config_slot.json","mode":"seed","test":test}),
                ending: |event| event["type"] == "capture.result",
                locked: |gateway| gateway.capture.0.try_lock().is_err(),
                label: |event| {
                    event["type"]
                        .as_str()
                        .filter(|kind| kind.starts_with("capture."))
                },
                evidence: "capture.progress",
            }
            .arm(&gateway, &trail);
            let permit = gateway.arbiter.interactive_tools().try_acquire().unwrap();
            gateway.end_capture(
                permit,
                gateway.capture.0.lock().unwrap(),
                (Mode::Seed, test, accepted.generation),
                json!({"type":"capture.result","mode":"seed","ok":true}),
                Some(accepted),
            );
            let seen = trail.wait_for("capture.progress");
            let (before, next) = seen.split_at(own.len().min(seen.len()));
            assert_eq!(before, own, "test={test}：{seen:?}");
            assert_eq!(next[0], "capture.progress", "test={test}：{seen:?}");
            gateway.shutdown_drain().unwrap();
        }
    }

    #[test]
    fn immediate_capture_publishes_busy_before_result_and_idle() {
        // SPEC-15 / SPEC-LOCK：首条进度就换源，或放行时立即停止，入口不能代发忙碌。
        for (manual, stop) in [(true, false), (true, true), (false, false)] {
            for test in [false, true] {
                for mode in ["seed", "tid", "normal", "onePkNpc"] {
                    let dir = tempfile::tempdir().unwrap();
                    let mut options = crate::GatewayOptions::new(dir.path(), dir.path());
                    options.manual_scan = manual;
                    let gateway = CoreGateway::new(options).unwrap();
                    slot_order::saved_seed(&gateway);
                    let events = gateway.subscribe_events();
                    if !stop {
                        *gateway.emit_hook.lock().unwrap() =
                            Some(std::sync::Arc::new(|gateway, event| {
                                if event["type"] == "capture.progress" && event["done"] == 0 {
                                    gateway.frames.advance_generation();
                                }
                            }));
                    }
                    let worker = gateway.clone();
                    gateway.capture.0.lock().unwrap().started_hook = Some(Box::new(move || {
                        if stop {
                            worker.request_capture("capture.stop", json!({})).unwrap();
                        }
                        let mut busy = false;
                        loop {
                            let event = events.recv_timeout(Duration::from_secs(10)).unwrap().event;
                            if event["type"] == "app.activity" {
                                assert_eq!(event["activity"]["busy"], true);
                                busy = true;
                            } else if event["type"] == "capture.result" {
                                break;
                            }
                        }
                        assert!(!worker.arbiter.interactive_tools().is_occupied());
                        assert!(busy, "{mode} test={test} 缺少忙碌");
                        loop {
                            let event = events.recv_timeout(Duration::from_secs(10)).unwrap().event;
                            if event["type"] == "app.activity" && event["activity"]["busy"] == false
                            {
                                break;
                            }
                        }
                    }));
                    let (cmd, payload) = if matches!(mode, "seed" | "tid") {
                        (
                            "capture.start",
                            json!({"seedConfigId":"config_slot.json","mode":mode,"test":test}),
                        )
                    } else {
                        (
                            "capture.correct",
                            json!({"seedConfigId":"config_slot.json","seed0":"0000000000000001","seed1":"0000000000000002","npcMode":mode,"test":test}),
                        )
                    };
                    gateway.request(cmd, payload).unwrap();
                    gateway.shutdown_drain().unwrap();
                }
            }
        }
    }

    // SPEC-LOCK：采集线程持会话锁发布结果时 panic，锁随之中毒。无关请求返回前的活动读取只借锁排队，
    // 须照常返回并广播空闲，不能跟着 panic。
    #[test]
    fn unrelated_requests_survive_a_capture_that_panicked_while_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = slot_order::gateway(&dir);
        gateway.capture.0.lock().unwrap().accepted = Some(accepted(&gateway));
        gateway.request("capture.liveStart", json!({})).unwrap();
        *gateway.before_emit_hook.lock().unwrap() = Some(std::sync::Arc::new(|_, event| {
            assert_ne!(event["type"], "capture.result", "模拟发布途中 panic");
        }));
        let permit = gateway.arbiter.interactive_tools().try_acquire().unwrap();
        gateway.sync_activity();
        let events = gateway.subscribe_events();
        let worker = gateway.clone();
        let ended = std::thread::spawn(move || {
            worker.end_capture(
                permit,
                worker.capture.0.lock().unwrap(),
                (Mode::Seed, false, worker.frames.generation()),
                json!({"type":"capture.result","mode":"seed","ok":false}),
                None,
            );
        })
        .join();
        assert!(ended.is_err() && gateway.capture.0.is_poisoned());
        gateway.request("scripts.list", json!({})).unwrap();
        let activity = events
            .try_iter()
            .map(|envelope| envelope.event)
            .filter(|event| event["type"] == "app.activity")
            .last()
            .unwrap();
        assert_eq!(activity["activity"]["busy"], false);
        // SPEC-LOCK：走表仍在运行，恢复时不能清掉取消令牌，也不能让 OCR 泄漏交互槽。
        *gateway.before_emit_hook.lock().unwrap() = None;
        assert_eq!(
            gateway.request("capture.state", json!({})).unwrap()["live"],
            true
        );
        let _ = gateway.snapshot_bundle();
        for command in ["ocr.testAll", "ocr.calibrateShiny"] {
            let error = gateway.request(command, json!({})).unwrap_err();
            assert_ne!(error.code.as_deref(), Some("TOOL_BUSY"));
            assert!(!gateway.active_ocr());
        }
        gateway.request("capture.stop", json!({})).unwrap();
        gateway.shutdown_drain().unwrap();
    }

    // SPEC-LOCK：求解成功的收尾依次发布最近 Seed、结果和走表，每一条送达时交互槽都已归还。
    #[test]
    fn every_success_event_arrives_after_the_slot_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = slot_order::gateway(&dir);
        let accepted = accepted(&gateway);
        for (test, expected) in [
            (true, &["capture.lastSuccessfulSeed", "capture.result"][..]),
            (
                false,
                &[
                    "capture.lastSuccessfulSeed",
                    "capture.result",
                    "capture.live",
                ][..],
            ),
        ] {
            let admissions = slot_order::probe(&gateway, |event| {
                event["type"].as_str().unwrap().starts_with("capture.")
            });
            let permit = gateway.arbiter.interactive_tools().try_acquire().unwrap();
            gateway.end_capture(
                permit,
                gateway.capture.0.lock().unwrap(),
                (Mode::Seed, test, accepted.generation),
                json!({"type":"capture.result","mode":"seed","ok":true}),
                Some(accepted),
            );
            // 只核对收尾同步发布的事件，走表线程随后的周期刷新不计。
            for kind in expected {
                let (event, admission) = admissions.try_recv().unwrap();
                assert_eq!(event["type"], *kind);
                assert_eq!(admission, Ok(()), "{kind} 早于交互槽归还");
            }
        }
        gateway.stop_capture_live();
    }
}
