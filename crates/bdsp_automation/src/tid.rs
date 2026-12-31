//! 自动 TID 的测种、目标搜索与取名调度。

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use bdsp_actions::blink::{
    BlinkActionError, BlinkCapture, BlinkCaptureConfig, BlinkEntryMode, BlinkEvent, EyeTemplate,
    MunchlaxSeedCapture, capture_seed_munchlax_64,
};
use bdsp_actions::eye_locator::{eye_score, locate_munchlax_eye, scale_to_frame};
use bdsp_config_store::configs::{LoopMode, StartPoint, TidConfig};
use bdsp_ledger::{
    DelayStrategy, EvidenceItem, EvidenceTone, Phase, Progress, RoundFrozen, RoundKey,
    RoundObservation, RoundOutcome, StopCode, StopReport, TaskKind, TidColumns, TidOutcome, TidRow,
    TidTable, TimelineKind, TimelineValue,
};
use bdsp_rng::{
    blink::AdvAnchor,
    generator::{ScanRange, generate_numeric_ids},
    munchlax::MunchlaxAdvanceCounter,
    prng::SeedPair64,
};
use ecs_runtime::AdapterError;
use run_kit::timing::{ActionError, FrameCursor};

use crate::{
    loop_policy::allows_next,
    naming::{TrainerPlan, choose_trainer, close_running_game, finish_naming, wipe_save},
    opening::{SaveOwner, run_opening},
    ports::{
        AutomationContext, AutomationLogLevel, BlinkOverlayGuard, CaptureWireMode,
        NamingResultWire, NamingStatus, RunInfo, WorkflowEvent, WorkflowFailure,
    },
    scripts::FrozenScript,
};

/// 判断眼睛模板是否适用的最长观察时间，单位毫秒，跨过一次眨眼。
const EYE_CHECK_MS: u64 = 2_000;
const SEARCH_CHUNK: u64 = 8192;
const FULL_TABLE_ROW_LIMIT: u64 = 2_000_000;
const WAIT_POLL_MS: u64 = 750;
const DISPLAY_TID_COUNT: usize = 1_000_000;
/// 反推实际落点时向目标之后多找多少帧。
const HINT_RANGE: u64 = 2_000;
/// 反推实际落点时最多从目标之前多少帧找起，避免极大的 delay 占用过多内存。
const HINT_BEFORE: u64 = 100_000;

/// 到达触发帧后的取名方式。
#[derive(Clone)]
pub enum Naming {
    /// 玩家选择的取名脚本。
    Script(FrozenScript),
    /// SPEC-35：未选脚本时由程序选主角、输入名字。
    Builtin(TrainerPlan),
}

impl From<FrozenScript> for Naming {
    fn from(script: FrozenScript) -> Self {
        Self::Script(script)
    }
}

impl From<TrainerPlan> for Naming {
    fn from(plan: TrainerPlan) -> Self {
        Self::Builtin(plan)
    }
}

/// 在 Preparing 阶段一次冻结的 TID 配置和资源。整次运行及后续轮次共享该快照。
#[derive(Clone)]
pub struct TidRunFrozen {
    config: TidConfig,
    template: EyeTemplate,
    capture: BlinkCaptureConfig,
    seed: Option<FrozenScript>,
    naming: Naming,
    target_pool: Vec<bool>,
}

// SPEC-22: 启动预检和运行器共用允许的搜索长度（RNG 帧）。
pub(crate) const TID_SEARCH_LIMIT: u32 = 1_000_000_000;

impl TidRunFrozen {
    /// 接管已构建的眼睛模板、捕获参数及已编译脚本。捕获强制使用自动入口。
    /// `range` 和 `delay` 的单位为 RNG 帧，捕获超时为毫秒。
    /// 脚本起步缺少测种脚本时，每轮执行内置开局（SPEC-33）。
    /// 直接捕获且缺少测种脚本时只执行首轮。
    /// 缺资源或参数越界返回 `ScriptError`，且无设备读写。
    pub fn new(
        config: TidConfig,
        template: EyeTemplate,
        mut capture: BlinkCaptureConfig,
        seed: Option<FrozenScript>,
        naming: impl Into<Naming>,
    ) -> Result<Self, WorkflowFailure> {
        // SPEC-22: 搜索范围采用配置层的一十亿帧上界，与六位 Display TID 空间无关。
        if config.start == StartPoint::Correction
            || config.range > TID_SEARCH_LIMIT
            || config.delay > 1_000_000_000
            || matches!(config.loop_mode, LoopMode::Count { count } if !(1..=9_999).contains(&count))
            || config.targets.is_empty()
            || config.targets.len() > DISPLAY_TID_COUNT
            || config
                .targets
                .iter()
                .any(|&target| target as usize >= DISPLAY_TID_COUNT)
            || !(-1.0..=1.0).contains(&capture.threshold)
            || capture.timeout_ms == 0
        {
            return Err(WorkflowFailure::script("TID 启动参数无效"));
        }
        let mut target_pool = vec![false; DISPLAY_TID_COUNT];
        for &target in &config.targets {
            target_pool[target as usize] = true;
        }
        capture.entry = BlinkEntryMode::automated(config.wake_before_capture);
        Ok(Self {
            config,
            template,
            capture,
            seed,
            naming: naming.into(),
            target_pool,
        })
    }

    /// 读取启动时冻结的 TID 配置。
    pub fn config(&self) -> &TidConfig {
        &self.config
    }
}

/// 游戏里显示的号码与目标一致时，该号码对应的表里 ID。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TidHit {
    pub tid: u16,
    pub sid: u16,
}

/// 执行自动 TID。设备、时钟及账本由调用方通过上下文提供。
#[derive(Clone, Copy, Debug, Default)]
pub struct TidRunner;

impl TidRunner {
    /// 同步运行已准入的 TID 工作流，供拥有 `RunPermit` 的后台线程调用。
    /// 已进入轮次的业务失败写入停机报告，阶段或账本提交失败通过 `Err` 返回。
    pub fn run(
        &self,
        ctx: &AutomationContext<'_>,
        frozen: &TidRunFrozen,
    ) -> Result<Arc<StopReport>, WorkflowFailure> {
        // SPEC-LOCK：独立调用者仍由运行器排空失败的槽位。
        let result = self.run_admitted(ctx, frozen);
        if let Err(error) = &result {
            ctx.abort_run(error.code);
        }
        result
    }

    /// 与 [`Self::run_admitted`] 相同，另返回号码是否已在游戏里核对命中，供接着刷御三家。
    pub fn run_for_hit(
        &self,
        ctx: &AutomationContext<'_>,
        frozen: &TidRunFrozen,
    ) -> Result<Option<TidHit>, WorkflowFailure> {
        let mut hit = None;
        self.execute(ctx, frozen, &mut hit)?;
        Ok(hit)
    }

    /// SPEC-06/LOCK：按已准入的上下文和冻结配置执行。宿主收到 `Err` 后须按是否已建轮
    /// 调用 [`AutomationContext::abort_with_report`] 或 [`AutomationContext::finish_run`]，
    /// 由同一次停机提供归中回执和保护警告。
    pub fn run_admitted(
        &self,
        ctx: &AutomationContext<'_>,
        frozen: &TidRunFrozen,
    ) -> Result<Arc<StopReport>, WorkflowFailure> {
        self.execute(ctx, frozen, &mut None)
    }

    fn execute(
        &self,
        ctx: &AutomationContext<'_>,
        frozen: &TidRunFrozen,
        hit: &mut Option<TidHit>,
    ) -> Result<Arc<StopReport>, WorkflowFailure> {
        ctx.start_run(RunInfo {
            kind: TaskKind::Tid,
            start_point: frozen.config.start,
            loop_mode: frozen.config.loop_mode,
            started_at: (ctx.wall_now_ms)(),
        })?;
        let mut round = 1;
        // SPEC-34：换算后的自带模板或临时模板只在本次运行内沿用，不写回测种配置。
        let mut eye = (frozen.template.clone(), frozen.capture);
        // SPEC-36：上一轮号码不符时，本轮开始前要删除的存档。
        let mut old_save: Option<SaveOwner> = None;
        loop {
            let key = RoundKey::new(ctx.permit.run_id(), round);
            let use_seed_script = round > 1 || frozen.config.start == StartPoint::Script;
            let initial_phase = if use_seed_script {
                Phase::SeedScript
            } else {
                Phase::Capture
            };
            ctx.start_round(
                &key,
                TaskKind::Tid,
                initial_phase,
                RoundFrozen {
                    delay: i64::from(frozen.config.delay),
                    delay_revision: None,
                    strategy: DelayStrategy::Fixed,
                    species: 0,
                    target: None,
                    script_wait_frames: 0,
                    shiny_threshold_sec: None,
                },
            )?;
            let result = run_round(
                ctx,
                &key,
                frozen,
                use_seed_script,
                old_save.take(),
                &mut eye,
            )
            .unwrap_or_else(RoundEnd::failure);
            if reopens(
                &result,
                use_seed_script || frozen.seed.is_some(),
                frozen.config.loop_mode,
                round,
            ) {
                if let Err(error) = ctx.check() {
                    return finish(ctx, &key, RoundEnd::failure(error));
                }
                ctx.finish_round(&key, result.round_outcome)?;
                old_save = result.old_save;
                round += 1;
            } else {
                *hit = result.hit;
                let mut result = result;
                if result.wrong_id
                    && result.old_save.is_none()
                    && allows_next(frozen.config.loop_mode, round)
                {
                    result.detail += "本轮不是从内置开局进入，或没有读到用户名，不能确认该删哪份存档，因此没有自动重开。";
                }
                return finish(ctx, &key, result);
            }
        }
    }
}

/// 本轮结束后是否开始下一轮。
/// SPEC-13 / SPEC-33 / SPEC-LOOP: 测种失败、无候选、错过触发只在能重跑测种脚本或内置开局
/// （`can_restart`）时计入新一轮。此时尚未取名，游戏里没有存档，关闭游戏即可重来。
/// SPEC-36：号码不符时已在湖口存档，须能删除本轮存档才接着开局。
fn reopens(end: &RoundEnd, can_restart: bool, mode: LoopMode, round: u32) -> bool {
    (end.can_continue && can_restart || end.old_save.is_some())
        && allows_next(mode, round)
        && round < u32::MAX
}

fn run_round(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    frozen: &TidRunFrozen,
    use_seed_script: bool,
    old_save: Option<SaveOwner>,
    eye: &mut (EyeTemplate, BlinkCaptureConfig),
) -> Result<RoundEnd, WorkflowFailure> {
    ctx.check()?;
    let mut owner = None;
    // SPEC-01: 仅在测种脚本前恢复缩放；首轮直接捕获要保留玩家框选的画面。
    if use_seed_script {
        let label = if old_save.is_some() {
            "删除上一轮存档并重新打开游戏"
        } else if frozen.seed.is_some() {
            "运行测种脚本"
        } else if key.round > 1 {
            "关闭游戏并重新开局"
        } else {
            "从桌面打开游戏"
        };
        ctx.phase(key, Phase::SeedScript, label)?;
        ctx.recover_zoom()?;
        match &frozen.seed {
            Some(script) => script.run(ctx, None)?,
            // SPEC-33：内置开局从没有软件运行的桌面起步，停在小卡比兽画面后接着测种。
            None => {
                // 首轮不关闭玩家正在运行的软件。之后运行的只会是上一轮打开的游戏。
                match &old_save {
                    Some(old) => wipe_save(ctx, key, old)?,
                    None if key.round > 1 => close_running_game(ctx, key)?,
                    None => {}
                }
                owner = run_opening(ctx, key)?;
            }
        }
    }
    let captured = capture(ctx, key, eye)?;
    let SeedPair64(first, second) = captured.anchor.state.into();
    ctx.ledger.observe(
        key,
        RoundObservation {
            seed: Some([first, second]),
            ..RoundObservation::default()
        },
    )?;
    ctx.round_updated(key);
    note(
        ctx,
        key,
        TimelineKind::Result,
        format!("测种成功，起点 Adv {}。", captured.anchor.advances),
        BTreeMap::new(),
    )?;

    ctx.phase(key, Phase::Search, "搜索目标号码")?;
    let searched = search_rows(ctx, frozen, &captured)?;
    let total = searched.table.len();
    ctx.ledger.set_tid_rows(key, searched.table)?;
    if (total as u64) < u64::from(frozen.config.range) + 1 {
        note(
            ctx,
            key,
            TimelineKind::Info,
            format!(
                "搜索范围 Adv 0 至 {}，ID 表仅列出开头一段与锁定的目标。",
                frozen.config.range
            ),
            BTreeMap::new(),
        )?;
    }
    ctx.sink.on_event(WorkflowEvent::TidRowsPublished {
        key: key.clone(),
        total,
        matches: searched.matches,
    });
    let Some(target) = searched.target else {
        let end = RoundEnd::new(
            StopCode::NoCandidate,
            RoundOutcome::NoCandidate,
            TidOutcome::NoCandidate,
            "未找到可达的目标号码",
            format!(
                "Adv 0 至 {} 之内，没有可及时触发的目标号码。",
                frozen.config.range
            ),
            true,
        );
        note(
            ctx,
            key,
            TimelineKind::Result,
            end.detail.clone(),
            BTreeMap::new(),
        )?;
        return Ok(end);
    };
    ctx.ledger.observe(
        key,
        RoundObservation {
            locked_adv: Some(target.adv),
            ..RoundObservation::default()
        },
    )?;
    ctx.round_updated(key);
    let mut counter = captured.counter;
    let naming = wait_and_name(
        ctx,
        key,
        &frozen.naming,
        &target,
        captured.anchor,
        &mut counter,
    );
    ctx.sink.on_event(WorkflowEvent::ProgressCleared {
        run_id: key.run_id.clone(),
    });
    match naming {
        Ok(sample) => complete_naming(ctx, key, target, captured.anchor, sample, owner),
        Err(error) => {
            let sample = TimingSample::at(ctx, captured.anchor, &counter);
            if error.code == StopCode::MissedTrigger {
                emit_naming(ctx, key, &target, sample, NamingStatus::SkippedLate, None);
                let data = [
                    (
                        "实际 Adv".to_owned(),
                        TimelineValue::Number(sample.actual_adv as f64),
                    ),
                    (
                        "最近一次滞后（毫秒）".to_owned(),
                        TimelineValue::Number(counter.last_tick_lag() * 1000.0),
                    ),
                    (
                        "最大滞后（毫秒）".to_owned(),
                        TimelineValue::Number(counter.max_tick_lag() * 1000.0),
                    ),
                ]
                .into();
                note(ctx, key, TimelineKind::Warn, error.message.clone(), data)?;
                let mut end = RoundEnd::failure(error);
                end.evidence = target.evidence();
                end.evidence
                    .push(evidence("实际 Adv", sample.actual_adv.to_string()));
                Ok(end)
            } else {
                if error.code == StopCode::ScriptError {
                    emit_naming(ctx, key, &target, sample, NamingStatus::Failed, None);
                }
                Err(error)
            }
        }
    }
}

/// SPEC-34：测种前确认眼睛模板适用于当前画面。依次尝试当前模板、按画面大小换算的模板，
/// 最后自动查找眼睛并截取临时模板。都不成功时保留原模板，由测种照旧等待并报告。
fn ensure_eye(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    eye: &mut (EyeTemplate, BlinkCaptureConfig),
) -> Result<(), WorkflowFailure> {
    let threshold = eye.1.threshold;
    let mut cursor = FrameCursor::new(ctx.frame_hub.as_ref(), ctx.expected_video_gen);
    let action = ctx.action_context();
    let log = |level, text: String| {
        ctx.sink
            .on_log(Phase::Capture, "tid", Some(key), level, text);
    };
    let deadline = action.now_ms() + EYE_CHECK_MS;
    let mut scaled = None;
    let mut checked = false;
    // 眼睛可能正闭着，多看几帧。一次眨眼约 0.7 秒。
    loop {
        let frame = match cursor.next(action, 0, deadline) {
            Err(ActionError::TimedOut) => break,
            result => ctx.with_action(result)?,
        };
        if eye_score(&frame, &eye.0, eye.1.region).is_ok_and(|score| score >= threshold) {
            return Ok(());
        }
        if !checked {
            checked = true;
            scaled = scale_to_frame(&eye.0, eye.1.region, (frame.width, frame.height))
                .map_err(WorkflowFailure::script)?;
        }
        if let Some((template, region)) = &scaled
            && eye_score(&frame, template, *region).is_ok_and(|score| score >= threshold)
        {
            log(
                AutomationLogLevel::Info,
                format!("眼睛模板已按 {} × {} 的画面换算", frame.width, frame.height),
            );
            eye.0 = template.clone();
            eye.1.region = *region;
            return Ok(());
        }
    }
    if !checked {
        return Ok(());
    }
    log(
        AutomationLogLevel::Info,
        "眼睛模板与当前画面不符，正在自动查找小卡比兽的眼睛".into(),
    );
    match locate_munchlax_eye(action, &mut cursor, &eye.0, threshold) {
        Ok(Some(found)) => {
            log(
                AutomationLogLevel::Info,
                format!(
                    "已找到眼睛（相似度 {:.2}），本次运行使用临时模板，测种配置不变",
                    found.score
                ),
            );
            eye.0 = found.template;
            eye.1.region = found.region;
            Ok(())
        }
        Ok(None) => {
            log(
                AutomationLogLevel::Warn,
                "未能自动找到小卡比兽的眼睛，仍用原模板测种。请核对画面是否停在小卡比兽".into(),
            );
            Ok(())
        }
        Err(BlinkActionError::Action(error)) => ctx.with_action(Err(error)),
        Err(error) => Err(WorkflowFailure::script(error)),
    }
}

fn capture(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    eye: &mut (EyeTemplate, BlinkCaptureConfig),
) -> Result<MunchlaxSeedCapture, WorkflowFailure> {
    ctx.phase(key, Phase::Capture, "记录 64 次眨眼")?;
    ensure_eye(ctx, key, eye)?;
    let warn_keepalive = |text: String| {
        ctx.sink.on_log(
            Phase::Capture,
            "tid",
            Some(key),
            AutomationLogLevel::Warn,
            text.clone(),
        );
        let _ = note(ctx, key, TimelineKind::Warn, text, BTreeMap::new());
    };
    // SPEC-13: 单轮只执行一次 64 眨采集并求解，旧 captureRetries 不参与轮次策略。
    // SPEC-18：占锁或接管归中失败时尚未开始测种，没有眨次可报。保留原停机原因并单独告警。
    let lease = ctx.lease_with_warning(|error| {
        warn_keepalive(format!("保活未能取得手柄控制权：{error}"));
    })?;
    let action = BlinkCapture {
        ctx: ctx.action_context(),
        hub: ctx.frame_hub.as_ref(),
        video_generation: ctx.expected_video_gen,
        template: &eye.0,
        config: eye.1,
        keepalive: Some(&lease),
    };
    let progress = |done| {
        ctx.sink.on_event(WorkflowEvent::CaptureProgress {
            key: key.clone(),
            done,
            total: 64,
            mode: CaptureWireMode::Tid,
        })
    };
    progress(0);
    let _overlay = BlinkOverlayGuard::new(ctx.sink, ctx.expected_video_gen);
    let result = capture_seed_munchlax_64(&action, |event| match event {
        BlinkEvent::Diagnostics {
            skipped_frames,
            ring_overflows,
        } => ctx.sink.on_log(
            Phase::Capture,
            "tid",
            Some(key),
            AutomationLogLevel::Debug,
            format!("眨眼采集跳过 {skipped_frames} 帧，缓冲溢出 {ring_overflows} 次"),
        ),
        BlinkEvent::Progress(value) => progress(value.done as u32),
        BlinkEvent::Sample(sample) => {
            ctx.sink
                .on_blink_sample(ctx.expected_video_gen, Some(sample));
        }
        BlinkEvent::KeepAliveFailed { blink, error } => {
            // SPEC-18: 先保留失败眨次和串口原因，再由设备检查决定继续采集或停机。
            if blink == 0 {
                warn_keepalive(format!("采集前未能唤醒画面：{error}"));
            } else {
                warn_keepalive(format!("第 {blink} 次眨眼时保活失败：{error}"));
            }
        }
    });
    drop(_overlay);
    // 保活完成后手柄已归中，静默交接。保活中断时由租约收尾确保归中。
    let released = lease.release_neutral();
    ctx.check()?;
    match result {
        Ok(captured) => {
            released?;
            // SPEC-15: 取名成功与否不影响已解出的 Seed，直接同步给工具页。
            ctx.sink
                .on_seed_captured(SeedPair64::from(captured.anchor.state), TaskKind::Tid);
            Ok(captured)
        }
        Err(BlinkActionError::Action(ActionError::Controller(error))) => Err(error.into()),
        Err(BlinkActionError::Action(error @ (ActionError::Cancelled | ActionError::Video(_)))) => {
            Err(error.into())
        }
        Err(error) => {
            released?;
            let detail = format!("测种失败：{error}");
            note(
                ctx,
                key,
                TimelineKind::Warn,
                detail.clone(),
                BTreeMap::new(),
            )?;
            Err(WorkflowFailure::new(StopCode::CaptureExhausted, detail))
        }
    }
}

#[derive(Clone, Copy)]
struct Target {
    ids: TidHit,
    display: u32,
    adv: u64,
    trigger: u64,
    trigger_at_sec: f64,
}

impl Target {
    fn evidence(self) -> Vec<EvidenceItem> {
        vec![
            evidence("目标号码", format!("{:06}", self.display)),
            evidence("目标 Adv", self.adv.to_string()),
            evidence("触发 Adv", self.trigger.to_string()),
        ]
    }
}

struct SearchResult {
    table: Arc<TidTable>,
    matches: Vec<u64>,
    target: Option<Target>,
}

fn search_rows(
    ctx: &AutomationContext<'_>,
    frozen: &TidRunFrozen,
    captured: &MunchlaxSeedCapture,
) -> Result<SearchResult, WorkflowFailure> {
    let anchor = captured.anchor;
    let mut schedule = captured.counter;
    let mut columns = TidColumns::default();
    let mut matches = Vec::new();
    let mut target = None;
    let base_wall = (ctx.wall_now_ms)().saturating_sub(
        ((ctx.now_sec() - anchor.measured_at_sec) * 1000.0)
            .max(0.0)
            .round() as u64,
    );
    let end = u64::from(frozen.config.range);
    let delay = u64::from(frozen.config.delay);
    // SPEC-14: 第 64 眨是 Adv=0。按原锚逐拍估算时刻，搜索或求解结束时不重置时钟。
    // SPEC-22: 按 Adv 升序分块搜索并检查取消。超大范围只物化首块和锁定目标，防止行表耗尽内存。
    let full_table = end - anchor.advances < FULL_TABLE_ROW_LIMIT;
    for from in (anchor.advances..=end).step_by(SEARCH_CHUNK as usize) {
        ctx.check()?;
        let count = (end - from + 1).min(SEARCH_CHUNK);
        // SPEC-14/22：逐帧排程和目标池只读数值，按原块边界检查设备并保留完整预览。
        let rows = generate_numeric_ids(
            anchor.state.into(),
            ScanRange {
                initial_adv: from - anchor.advances,
                extra_adv: count - 1,
                offset: 0,
            },
            None,
        )
        .map_err(|err| WorkflowFailure::script(format!("ID 表生成失败：{err}")))?;
        for row in rows {
            let adv = row.advances + anchor.advances;
            let arrive_at = schedule.last_tick_at().unwrap_or(anchor.measured_at_sec);
            let elapsed_ms = ((arrive_at - anchor.measured_at_sec) * 1000.0).round() as i64;
            let matches_pool = frozen.target_pool[row.display_tid as usize];
            if matches_pool
                && target.is_none()
                // SPEC-22: 先剔除扣减 Delay 后早于锚点的目标，再锁定 Adv 最早的目标。
                && let Some(trigger) = adv
                    .checked_sub(delay)
                    .filter(|&trigger| trigger >= anchor.advances)
            {
                // 只在锁定首个候选时计算一次精准触发时间，毫秒显示值不参与门禁。
                let trigger_at_sec = if trigger == adv {
                    arrive_at
                } else {
                    trigger_time(ctx, captured.counter, anchor, trigger)?
                };
                target = Some(Target {
                    ids: TidHit {
                        tid: row.tid,
                        sid: row.sid,
                    },
                    display: row.display_tid,
                    adv,
                    trigger,
                    trigger_at_sec,
                });
            }
            if full_table || from == anchor.advances || target.is_some_and(|hit| hit.adv == adv) {
                if matches_pool {
                    matches.try_reserve(1).map_err(WorkflowFailure::script)?;
                    matches.push(adv);
                }
                columns.push(TidRow {
                    adv,
                    tid: row.tid,
                    sid: row.sid,
                    tsv: row.tsv,
                    display: row.display_tid,
                    elapsed_ms: Some(elapsed_ms),
                    arrival_at: Some(base_wall.saturating_add(elapsed_ms as u64)),
                });
            }
            if adv < end {
                let next_tick = schedule.next_tick_at();
                advance(&mut schedule, next_tick)?;
            }
        }
        // SPEC-14/22：稀疏表仅发布首块和最早可达行。填完首块后，更晚的行不会改变
        // 这两项结果，继续扫描可能错过第 64 眨后的触发窗口。全表或尚未命中仍扫至上限。
        if !full_table && target.is_some() {
            break;
        }
    }
    ctx.check()?;
    Ok(SearchResult {
        table: Arc::new(TidTable::new(columns).map_err(WorkflowFailure::script)?),
        matches,
        target,
    })
}

fn trigger_time(
    ctx: &AutomationContext<'_>,
    mut counter: MunchlaxAdvanceCounter,
    anchor: AdvAnchor,
    trigger: u64,
) -> Result<f64, WorkflowFailure> {
    if trigger == anchor.advances {
        return Ok(anchor.measured_at_sec);
    }
    // SPEC-06/14：底层单次 ETA 限制 100,000 帧，远目标分段估算时也要响应取消与设备断开。
    while trigger - counter.current_advances() > 100_000 {
        ctx.check()?;
        let at = counter
            .estimate_target_at(counter.current_advances() + 100_000)
            .ok_or_else(|| WorkflowFailure::script("无法推算触发时刻"))?;
        advance(&mut counter, at)?;
    }
    counter
        .estimate_target_at(trigger)
        .ok_or_else(|| WorkflowFailure::script("无法推算触发时刻"))
}

fn advance(counter: &mut MunchlaxAdvanceCounter, now: f64) -> Result<(), WorkflowFailure> {
    counter
        .advance_to(now)
        .map(|_| ())
        .ok_or_else(|| WorkflowFailure::script("小卡比兽的推进时钟无效"))
}

#[derive(Clone, Copy)]
struct TimingSample {
    actual_adv: u64,
    waited_ms: f64,
    /// SPEC-36：游戏里显示的六位 ID，未读取时为 `None`。
    read_tid: Option<u32>,
}

impl TimingSample {
    fn at(
        ctx: &AutomationContext<'_>,
        anchor: AdvAnchor,
        counter: &MunchlaxAdvanceCounter,
    ) -> Self {
        Self {
            actual_adv: counter.current_advances(),
            waited_ms: ((ctx.now_sec() - anchor.measured_at_sec) * 1000.0).max(0.0),
            read_tid: None,
        }
    }
}

fn wait_and_name(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    naming: &Naming,
    target: &Target,
    anchor: AdvAnchor,
    counter: &mut MunchlaxAdvanceCounter,
) -> Result<TimingSample, WorkflowFailure> {
    ctx.phase(key, Phase::WaitTrigger, "等待触发帧")?;
    loop {
        let now = ctx.now_sec();
        let current_adv = check_trigger(ctx, counter, target.trigger)?;
        let eta_ms = (target.trigger_at_sec - now) * 1000.0;
        let progress = Progress {
            key: key.clone(),
            at: (ctx.wall_now_ms)(),
            current_adv,
            base_adv: anchor.advances,
            target_adv: target.adv,
            trigger_adv: target.trigger as i64,
            eta_ms: eta_ms.max(0.0),
            target_eta_ms: None,
            adv_per_sec: None,
        };
        ctx.ledger.set_progress(progress.clone())?;
        ctx.sink
            .on_event(WorkflowEvent::ProgressUpdated { progress });
        if current_adv == target.trigger {
            break;
        }
        ctx.wait_ms((eta_ms.ceil() as u64).clamp(1, WAIT_POLL_MS))?;
    }
    let naming = match naming {
        Naming::Script(script) => script,
        Naming::Builtin(plan) => {
            ctx.phase(key, Phase::Naming, "选择主角并取名")?;
            let mut first = None;
            check_trigger(ctx, counter, target.trigger)?;
            let chosen = choose_trainer(ctx, plan, || {
                // SPEC-14：租约到手后再复核一次，并由串口线程在写出前按同一时钟复核。
                let now = ctx.now_sec();
                first = Some(TimingSample {
                    actual_adv: check_trigger_at(ctx, counter, target.trigger, now)?,
                    waited_ms: ((now - anchor.measured_at_sec) * 1000.0).max(0.0),
                    read_tid: None,
                });
                Ok(ctx.write_before(counter.next_tick_at()))
            });
            let lease = match chosen {
                Ok(lease) => lease,
                Err(error) => {
                    if error.code == StopCode::MissedTrigger
                        && counter.current_advances() == target.trigger
                    {
                        check_trigger(ctx, counter, target.trigger)?;
                    }
                    return Err(error);
                }
            };
            let read_tid = Some(finish_naming(ctx, key, plan, lease)?);
            ctx.check()?;
            return first
                .map(|sample| TimingSample { read_tid, ..sample })
                .ok_or_else(|| WorkflowFailure::script("内置取名未产生任何按键"));
        }
    };
    ctx.phase(key, Phase::Naming, "运行取名脚本")?;
    let counter = RefCell::new(counter);
    let mut first = None;
    let result = naming.run_with_checks(
        ctx,
        Some(&mut || {
            // SPEC-14: 解释器准备完成后、申请租约前，以第 64 眨为锚复核同一单调时钟。
            check_trigger(ctx, &mut counter.borrow_mut(), target.trigger)?;
            Ok(())
        }),
        Some(&mut |_| {
            // SPEC-14: 租约交接及首键准备也可能跨 Adv。复核迟到时静默释放归中租约，零按键。
            let now = ctx.now_sec();
            let mut counter = counter.borrow_mut();
            let actual_adv =
                check_trigger_at(ctx, &mut counter, target.trigger, now).map_err(|error| {
                    AdapterError {
                        code: if error.code == StopCode::MissedTrigger {
                            "MISSED_TRIGGER"
                        } else {
                            "TID_GATE"
                        }
                        .to_owned(),
                        message: error.message,
                    }
                })?;
            first = Some(TimingSample {
                actual_adv,
                waited_ms: ((now - anchor.measured_at_sec) * 1000.0).max(0.0),
                read_tid: None,
            });
            // SPEC-14：首键由串口线程写出，交接时被抢占也可能跨过下一眨，写出前按同一时钟再复核。
            Ok(Some(ctx.write_before(counter.next_tick_at())))
        }),
    );
    if let Err(error) = result {
        let counter = counter.into_inner();
        // SPEC-14：写出前复核拒绝时，推进时钟仍停在触发帧。补读当前时刻，报告跨帧后的实际 Adv。
        if error.code == StopCode::MissedTrigger && counter.current_advances() == target.trigger {
            check_trigger(ctx, counter, target.trigger)?;
        }
        return Err(error);
    }
    ctx.check()?;
    first.ok_or_else(|| WorkflowFailure::script("取名脚本未产生任何按键"))
}

fn check_trigger(
    ctx: &AutomationContext<'_>,
    counter: &mut MunchlaxAdvanceCounter,
    trigger: u64,
) -> Result<u64, WorkflowFailure> {
    check_trigger_at(ctx, counter, trigger, ctx.now_sec())
}

fn check_trigger_at(
    ctx: &AutomationContext<'_>,
    counter: &mut MunchlaxAdvanceCounter,
    trigger: u64,
    now: f64,
) -> Result<u64, WorkflowFailure> {
    ctx.check()?;
    advance(counter, now)?;
    let actual = counter.current_advances();
    if actual > trigger {
        return Err(WorkflowFailure::new(
            StopCode::MissedTrigger,
            format!("已错过触发帧 {trigger}，实际 Adv {actual}。"),
        ));
    }
    Ok(actual)
}

fn complete_naming(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    target: Target,
    anchor: AdvAnchor,
    sample: TimingSample,
    owner: Option<SaveOwner>,
) -> Result<RoundEnd, WorkflowFailure> {
    let landed = match sample.read_tid {
        Some(id) if id != target.display => landed_adv(&target, anchor, id),
        _ => Ok(None),
    };
    // 取名已经完成，反推失败也要先报告读到的号码。
    let known = landed.as_ref().ok().copied().flatten();
    emit_naming(ctx, key, &target, sample, NamingStatus::Done, known);
    let landed = landed?;
    let (title, detail) = match sample.read_tid {
        // SPEC-24: 取名脚本完成即停在游戏现场，零屏幕校验读帧，交由玩家核对训练家卡片。
        None => (
            "取名脚本已执行完毕",
            "请于游戏内核对训练家卡片上的号码。".to_owned(),
        ),
        Some(id) if id == target.display => (
            "号码与目标一致",
            format!("游戏显示 {id:06}。存档位于湖口，读取后尚未选择宝可梦。"),
        ),
        Some(id) => (
            "号码与目标不符",
            format!(
                "游戏显示 {id:06}，目标为 {:06}。{}",
                target.display,
                delay_hint(&target, landed)
            ),
        ),
    };
    let mut end = RoundEnd::new(
        StopCode::Completed,
        RoundOutcome::Named,
        TidOutcome::Named,
        title,
        detail,
        false,
    );
    end.hit = (sample.read_tid == Some(target.display)).then_some(target.ids);
    end.evidence = target.evidence();
    let mut text = end.title.to_owned();
    if let Some(id) = sample.read_tid {
        end.evidence.push(evidence("游戏显示", format!("{id:06}")));
        if end.hit.is_none() {
            // 接着重开时没有停机报告，实际号码和建议的 delay 只能从时间轴查到。
            text = format!("{}：{}", end.title, end.detail);
            end.wrong_id = true;
            // SPEC-36：只删除由内置开局新建、确知用户的存档。
            end.old_save = owner;
        }
    }
    note(ctx, key, TimelineKind::Result, text, BTreeMap::new())?;
    Ok(end)
}

/// SPEC-36：由实际号码反推落在哪一帧。
/// 从触发帧找到目标之后 2,000 帧，同一号码出现多次时取离目标最近的一处。
fn landed_adv(target: &Target, anchor: AdvAnchor, id: u32) -> Result<Option<u64>, WorkflowFailure> {
    let from = target.trigger.max(target.adv.saturating_sub(HINT_BEFORE));
    let rows = generate_numeric_ids(
        anchor.state.into(),
        ScanRange {
            initial_adv: from - anchor.advances,
            extra_adv: target.adv - from + HINT_RANGE,
            offset: 0,
        },
        None,
    )
    .map_err(|err| WorkflowFailure::script(format!("ID 表生成失败：{err}")))?;
    Ok(rows
        .into_iter()
        .filter(|row| row.display_tid == id)
        .map(|row| row.advances + anchor.advances)
        .min_by_key(|adv| adv.abs_diff(target.adv)))
}

/// SPEC-36：说明实际号码早晚了多少，以及 delay 应改为多少。
fn delay_hint(target: &Target, landed: Option<u64>) -> String {
    match landed {
        Some(adv) => format!(
            "该号码位于 Adv {adv}，较目标{} {} 帧，请将 delay 改为 {}。",
            if adv < target.adv { "早" } else { "晚" },
            adv.abs_diff(target.adv),
            adv - target.trigger,
        ),
        None => "目标附近没有这个号码，测种结果可能有误。".to_owned(),
    }
}

fn emit_naming(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    target: &Target,
    sample: TimingSample,
    status: NamingStatus,
    landed_adv: Option<u64>,
) {
    ctx.sink.on_event(WorkflowEvent::NamingFinished {
        result: NamingResultWire {
            run_id: key.run_id.clone(),
            round: key.round,
            status,
            target_tid: target.display,
            target_adv: target.adv,
            trigger_adv: target.trigger as i64,
            actual_adv: sample.actual_adv,
            waited_ms: sample.waited_ms,
            read_tid: sample.read_tid,
            landed_adv,
        },
    });
}

fn note(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    kind: TimelineKind,
    text: String,
    data: BTreeMap<String, TimelineValue>,
) -> Result<(), WorkflowFailure> {
    let id = ctx
        .ledger
        .append_timeline(key, (ctx.wall_now_ms)(), kind, text, data)?;
    if let Some(round) = ctx.ledger.snapshot().active()
        && let Some(item) = round.timeline().find(|item| item.id == id)
    {
        ctx.sink.on_event(WorkflowEvent::TimelineAppended {
            item: item.as_ref().clone(),
        });
    }
    Ok(())
}

fn evidence(label: &str, value: String) -> EvidenceItem {
    EvidenceItem {
        label: label.to_owned(),
        value,
        compare: None,
        tone: Some(EvidenceTone::Neutral),
    }
}

struct RoundEnd {
    code: StopCode,
    round_outcome: RoundOutcome,
    outcome: TidOutcome,
    title: &'static str,
    detail: String,
    can_continue: bool,
    evidence: Vec<EvidenceItem>,
    hit: Option<TidHit>,
    /// 游戏显示的号码与目标不符。
    wrong_id: bool,
    /// 号码不符时，重开前要删除的存档。
    old_save: Option<SaveOwner>,
}

impl RoundEnd {
    fn new(
        code: StopCode,
        round_outcome: RoundOutcome,
        outcome: TidOutcome,
        title: &'static str,
        detail: String,
        can_continue: bool,
    ) -> Self {
        Self {
            code,
            round_outcome,
            outcome,
            title,
            detail,
            can_continue,
            evidence: Vec::new(),
            hit: None,
            wrong_id: false,
            old_save: None,
        }
    }

    fn failure(error: WorkflowFailure) -> Self {
        let (round, outcome, title, can_continue) = match error.code {
            StopCode::User | StopCode::UserStopped => (
                RoundOutcome::UserStopped,
                TidOutcome::UserStopped,
                "TID 任务已停止",
                false,
            ),
            StopCode::DeviceLost => (
                RoundOutcome::DeviceLost,
                TidOutcome::DeviceLost,
                "设备连接已中断",
                false,
            ),
            // SPEC-13: 捕获超时或求解失败可交给外层判断是否按轮次重开。
            StopCode::CaptureExhausted => (
                RoundOutcome::CaptureExhausted,
                TidOutcome::CaptureExhausted,
                "测种失败",
                true,
            ),
            StopCode::MissedTrigger => (
                RoundOutcome::MissedTrigger,
                TidOutcome::MissedTrigger,
                "已错过触发帧",
                true,
            ),
            _ => (
                RoundOutcome::ScriptError,
                TidOutcome::ScriptError,
                "TID 任务执行出错",
                false,
            ),
        };
        Self::new(
            error.code,
            round,
            outcome,
            title,
            error.message,
            can_continue,
        )
    }
}

fn finish(
    ctx: &AutomationContext<'_>,
    key: &RoundKey,
    end: RoundEnd,
) -> Result<Arc<StopReport>, WorkflowFailure> {
    let snapshot = ctx.ledger.snapshot();
    let row = snapshot.active();
    let report = StopReport {
        key: key.clone(),
        phase: row.map_or(Phase::Idle, |row| row.phase),
        code: end.code,
        title: end.title.to_owned(),
        detail: end.detail,
        evidence: end.evidence,
        candidate_ids: Vec::new(),
        suggestions: Vec::new(),
        outcome: Some(end.outcome),
        inputs_stopped: None,
        controller_neutral: None,
        candidate_refs: Vec::new(),
        frame_preserved: row.and_then(|row| row.frame.as_ref()).map(|_| true),
        frame_path: None,
    };
    ctx.finish_run(key, end.round_outcome, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SPEC-36：号码不符时按轮数上限重开，且只在确知存档属于哪个用户时。命中不重开。
    /// SPEC-33：测种失败等在取名之前结束的一轮没有存档，能重跑开局就重开。
    #[test]
    fn spec36_a_wrong_id_reopens_only_when_the_save_can_be_wiped() {
        let end = |old_save: bool, can_continue: bool| {
            let mut end = RoundEnd::new(
                StopCode::Completed,
                RoundOutcome::Named,
                TidOutcome::Named,
                "",
                String::new(),
                can_continue,
            );
            end.old_save = old_save.then(|| SaveOwner {
                user: "abc".into(),
                title: "宝可梦明亮珍珠".into(),
            });
            end
        };
        for (mode, round, more) in [
            (LoopMode::Once, 1, false),
            (LoopMode::Count { count: 3 }, 2, true),
            (LoopMode::Count { count: 3 }, 3, false),
            (LoopMode::Infinite, 9, true),
            (LoopMode::Infinite, u32::MAX, false),
        ] {
            assert_eq!(reopens(&end(true, false), false, mode, round), more);
            // 命中目标，或不能确认存档属于谁。
            assert!(!reopens(&end(false, false), false, mode, round));
            // 直接捕获且没有测种脚本时无从重来，其余情况按轮数重开。
            assert!(!reopens(&end(false, true), false, mode, round));
            assert_eq!(reopens(&end(false, true), true, mode, round), more);
        }
    }

    /// SPEC-36：游戏显示的号码早于或晚于目标时，提示里的 delay 必须正好让下次落在目标上。
    #[test]
    fn spec36_a_wrong_id_tells_which_delay_would_have_hit() {
        let anchor = AdvAnchor {
            state: bdsp_rng::prng::SeedState32([
                0x1234_5678,
                0x9abc_def0,
                0x0fed_cba9,
                0x8765_4321,
            ]),
            advances: 0,
            measured_at_sec: 0.0,
            mode: bdsp_rng::blink::AdvanceMode::Munchlax,
        };
        let rows = generate_numeric_ids(
            anchor.state.into(),
            ScanRange {
                initial_adv: 0,
                extra_adv: 1_000,
                offset: 0,
            },
            None,
        )
        .unwrap();
        let display = |adv: usize| rows[adv].display_tid;
        let target = Target {
            ids: TidHit { tid: 0, sid: 0 },
            display: display(500),
            adv: 500,
            trigger: 382,
            trigger_at_sec: 0.0,
        };
        for landed in [382, 499, 503, 900] {
            let found = landed_adv(&target, anchor, display(landed)).unwrap();
            assert_eq!(found, Some(landed as u64));
            let hint = delay_hint(&target, found);
            let side = if landed < 500 { "早" } else { "晚" };
            assert_eq!(
                hint,
                format!(
                    "该号码位于 Adv {landed}，较目标{side} {} 帧，请将 delay 改为 {}。",
                    landed.abs_diff(500),
                    landed - 382
                )
            );
        }
        // 触发帧之前的号码不可能由这次按键产生。
        let found = landed_adv(&target, anchor, display(100)).unwrap();
        assert_eq!(found, None);
        let hint = delay_hint(&target, found);
        assert!(hint.contains("测种结果可能有误"), "{hint}");
    }
}
