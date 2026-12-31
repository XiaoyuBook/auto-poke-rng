use super::{
    HuntGuard, HuntPreparation, HuntRecipe, HuntRound, HuntSeedTemplate, Position, eye::IDLE_MS,
};
use crate::ports::{BlinkOverlayGuard, CaptureWireMode, WorkflowEvent, WorkflowFailure};
use bdsp_actions::blink::{
    self, BlinkActionError, BlinkCapture, BlinkCaptureConfig, BlinkEntryMode, BlinkEvent,
};
use bdsp_config_store::configs::HuntCorrection;
use bdsp_ledger::{Phase, StopCode};
use bdsp_rng::{
    SeedPair64,
    blink::{AdvAnchor, AdvanceMode, ReidentifyMode},
};
use run_kit::timing::{ActionContext, ActionError};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CorrectionKind {
    Normal,
    FirstTransition,
    AfterTransition,
}

impl CorrectionKind {
    pub(super) fn active(passed_transition: bool) -> Self {
        if passed_transition {
            Self::AfterTransition
        } else {
            Self::Normal
        }
    }

    pub(super) fn settings(
        self,
        template: &HuntSeedTemplate,
        hint: u64,
        limit: u64,
    ) -> (ReidentifyMode, Option<u64>, u64, AdvanceMode) {
        let first = self == Self::FirstTransition;
        let hint = (!first).then_some(hint);
        // SPEC-03: 过场本身消耗的帧数难以估计，首校不使用提示窗口，固定全量搜索。
        let limit = if first { 1_000_000 } else { limit };
        // SPEC-03: 勾选项决定采样和校正后的时钟；配置的宝可梦数量独立用于时间线走表，0 也有效。
        if template.one_pk_npc {
            (
                ReidentifyMode::OnePokemonNpc,
                hint,
                limit.max(1_000_000),
                AdvanceMode::TimelineWithDelay(template.timeline),
            )
        } else {
            (
                ReidentifyMode::Regular { npc: template.npc },
                hint,
                limit,
                AdvanceMode::Tracking { npc: template.npc },
            )
        }
    }
}

impl HuntRound<'_, '_, '_> {
    pub(super) fn active_template(
        prepared: &HuntPreparation,
        passed_transition: bool,
    ) -> &HuntSeedTemplate {
        if passed_transition {
            prepared.transition.as_ref().unwrap_or(&prepared.seed)
        } else {
            &prepared.seed
        }
    }

    pub(super) fn capture_with_guard(
        &mut self,
        guard: &mut HuntGuard,
        reseed: bool,
    ) -> Result<Option<Position>, WorkflowFailure> {
        // 找眼睛时会打开放大。
        self.zoomed = true;
        // 重新测种后帧数从头算，量不出刚翻的一段。
        self.dex.pending = None;
        self.phase(
            if reseed {
                Phase::Reseed
            } else {
                Phase::Capture
            },
            if reseed {
                "补救重测 Seed"
            } else {
                "记录 40 次眨眼"
            },
        )?;
        let mut rechecked = false;
        loop {
            // SPEC-38: 模板对不上画面时先自动寻找。找不到按一次测种失败处理，熔断与重开规则不变。
            if self.ready_eye(false)? {
                let (error, idle) = match self.capture_once()? {
                    Ok(position) => {
                        guard.captured();
                        self.prove_eye(false);
                        return Ok(Some(position));
                    }
                    Err(failed) => failed,
                };
                self.warning(if idle {
                    "一直没有看到眨眼，框住的可能不是眼睛".into()
                } else {
                    error.to_string()
                })?;
                // SPEC-38: 还没测出过 Seed 的模板可能只是凑巧相似，确认换过眼睛才原地重测一次。
                if !rechecked && !self.eye_proven(false) {
                    rechecked = true;
                    if self.recheck_eye(false)? {
                        continue;
                    }
                }
            }
            if guard.capture_failed() {
                return Err(WorkflowFailure::new(
                    StopCode::CaptureExhausted,
                    "连续 5 次测种失败，自动流程已停止。",
                ));
            }
            return Ok(None);
        }
    }

    /// 记录一次 40 眨。可重试的失败放在内层返回，附带是否因为一直没有眨眼而提前结束。
    fn capture_once(&self) -> Result<Result<Position, (BlinkActionError, bool)>, WorkflowFailure> {
        let template = self.eye(false);
        let lease = self.blink_lease()?;
        let _overlay = BlinkOverlayGuard::new(self.ctx.sink, self.ctx.expected_video_gen);
        // 首眨到达前先发出 0/40，确保自动测种与补救重测进入阶段后立即显示进度。
        self.emit_capture_progress(0, 40, CaptureWireMode::Seed);
        let mut capture = self.capture_inputs(template, Some(&lease))?;
        // SPEC-38: 首次使用的模板久未见到眨眼时提前结束，不必等满整个采集时限。
        let seen = AtomicBool::new(self.eye_proven(false));
        let idle = AtomicBool::new(false);
        let clock = self.ctx.action_context();
        let due = clock.peek_ms().saturating_add(IDLE_MS);
        let cancel = || {
            if !seen.load(Relaxed) && clock.peek_ms() >= due {
                idle.store(true, Relaxed);
                return true;
            }
            self.ctx.check().is_err()
        };
        capture.ctx = ActionContext::new(self.ctx, &cancel);
        let result = blink::capture_seed_40(&capture, template.npc, |event| {
            if matches!(event, BlinkEvent::Progress(_)) {
                seen.store(true, Relaxed);
            }
            self.capture_progress(event, CaptureWireMode::Seed)
        });
        drop(_overlay);
        let release = lease.release_neutral();
        self.ctx.check()?;
        release?;
        match result {
            Ok(seed) => {
                let seed_pair = SeedPair64::from(seed.anchor.state);
                // SPEC-15: 普通测种、托管测种及补救重测共用同一个工具页回填槽。
                let recipe = self.runner.frozen.recipe;
                self.ctx.sink.on_seed_captured(seed_pair, recipe.kind());
                let anchor = match recipe {
                    HuntRecipe::Managed(managed) => managed.anchor(seed.anchor),
                    HuntRecipe::Custom => AdvAnchor {
                        mode: AdvanceMode::Tracking { npc: template.npc },
                        ..seed.anchor
                    },
                };
                Ok(Ok(Position {
                    seed: seed_pair,
                    anchor,
                }))
            }
            Err(error) if idle.load(Relaxed) || recoverable_blink(&error) => {
                Ok(Err((error, idle.load(Relaxed))))
            }
            Err(error) => Err(self.blink_failure(error)),
        }
    }

    pub(super) fn blink_lease(
        &self,
    ) -> Result<bdsp_actions::controller_port::ControllerLease, WorkflowFailure> {
        // SPEC-18: 占锁与实际保活写入失败都需留下告警供玩家排障。
        self.ctx.lease_with_warning(|err| {
            let _ = self.warning(format!("保活未能取得手柄控制权：{err}"));
        })
    }

    fn capture_inputs<'a>(
        &'a self,
        template: &'a HuntSeedTemplate,
        keepalive: Option<&'a bdsp_actions::controller_port::ControllerLease>,
    ) -> Result<BlinkCapture<'a>, WorkflowFailure> {
        let eye = template
            .template
            .as_ref()
            .ok_or_else(|| WorkflowFailure::script("尚无眼睛模板"))?;
        Ok(BlinkCapture {
            ctx: self.ctx.action_context(),
            hub: self.ctx.frame_hub.as_ref(),
            video_generation: self.ctx.expected_video_gen,
            template: eye,
            config: BlinkCaptureConfig {
                entry: BlinkEntryMode::automated(self.runner.frozen.config.wake_before_capture),
                ..template.capture
            },
            keepalive,
        })
    }

    fn emit_capture_progress(&self, done: u32, total: u32, mode: CaptureWireMode) {
        self.ctx.sink.on_event(WorkflowEvent::CaptureProgress {
            key: self.key.clone(),
            done,
            total,
            mode,
        });
    }

    fn capture_progress(&self, event: BlinkEvent, mode: CaptureWireMode) {
        match event {
            BlinkEvent::Diagnostics {
                skipped_frames,
                ring_overflows,
            } => self.ctx.sink.on_log(
                self.phase,
                "hunt",
                Some(self.key),
                crate::ports::AutomationLogLevel::Debug,
                format!("眨眼采集跳过 {skipped_frames} 帧，缓冲溢出 {ring_overflows} 次"),
            ),
            BlinkEvent::Progress(progress) => {
                self.emit_capture_progress(progress.done as u32, progress.total as u32, mode);
            }
            BlinkEvent::Sample(sample) => {
                self.ctx
                    .sink
                    .on_blink_sample(self.ctx.expected_video_gen, Some(sample));
            }
            // SPEC-18: 保活失败不会打断采集，但用户必须看到日志和账本告警。
            BlinkEvent::KeepAliveFailed { blink, error } => {
                let message = if blink == 0 {
                    format!("采集前未能唤醒画面：{error}")
                } else {
                    format!("第 {blink} 次眨眼时保活失败：{error}")
                };
                let _ = self.warning(message);
            }
        }
    }

    pub(super) fn blink_failure(&self, error: BlinkActionError) -> WorkflowFailure {
        match error {
            BlinkActionError::Action(action) => self
                .ctx
                .with_action::<()>(Err(action))
                .expect_err("已提供动作错误"),
            other => WorkflowFailure::script(other),
        }
    }

    pub(super) fn relocate(
        &mut self,
        seed: SeedPair64,
        hint: u64,
        transition: bool,
        kind: CorrectionKind,
        attempts: u32,
    ) -> Result<Option<Position>, WorkflowFailure> {
        if attempts == 0 {
            return Ok(None);
        }
        self.zoomed = true;
        self.phase(Phase::Correction, "校正当前帧")?;
        let started = self.ctx.action_context().now_ms();
        if !self.ready_eye(transition)? {
            return Ok(None);
        }
        if self.phase != Phase::Correction {
            self.phase(Phase::Correction, "校正当前帧")?;
        }
        let template = self.eye(transition);
        // SPEC-38: 寻找眼睛期间游戏仍在推进，按每帧 1.018 秒把提示顺延，否则会错过搜索窗口。
        let spent = self.ctx.action_context().now_ms().saturating_sub(started);
        let hint = hint + spent / 1_018 * (u64::from(template.npc) + 1);
        let limit = u64::from(self.runner.frozen.config.correction.max_adv);
        let (mode, hint, limit, clock) = kind.settings(template, hint, limit);
        let total = match mode {
            ReidentifyMode::Regular { .. } => 7,
            ReidentifyMode::OnePokemonNpc => 20,
        };
        for _ in 0..attempts {
            self.ctx.check()?;
            // SPEC-18: 20 眨的第十眨按 L，复用当前自动流程的控制权，7 眨不发键。
            let lease = if mode == ReidentifyMode::OnePokemonNpc {
                Some(self.blink_lease()?)
            } else {
                None
            };
            let capture = self.capture_inputs(template, lease.as_ref())?;
            let _overlay = BlinkOverlayGuard::new(self.ctx.sink, self.ctx.expected_video_gen);
            // 每次校正尝试开始前先推 0/total，避免首眨前无进度显示及重试时沿用上次计数。
            self.emit_capture_progress(0, total, CaptureWireMode::Correction);
            // SPEC-03: 有提示的噪声校正窗口落空时由动作层复用采样回退全量；7 眨保留配置上限。
            let result = blink::reidentify_seed_with_limit(
                &capture,
                seed.into(),
                hint,
                mode,
                0,
                limit,
                |event| self.capture_progress(event, CaptureWireMode::Correction),
            );
            drop(_overlay);
            let released = lease.map(|lease| lease.release_neutral()).transpose();
            self.ctx.check()?;
            released?;
            match result {
                Ok(hit) => {
                    let anchor = AdvAnchor {
                        state: hit.state,
                        advances: hit.advances,
                        measured_at_sec: hit.measured_at_sec,
                        mode: clock,
                    };
                    let npc = self.eye(transition).npc;
                    if let Some(moved) = self.dex.learn(&anchor, npc) {
                        self.log(format!(
                            "翻图鉴实际推进 {moved} 帧，为估计值的 {:.0}%",
                            self.dex.scale * 100.0
                        ));
                    }
                    return Ok(Some(Position { seed, anchor }));
                }
                Err(error) if recoverable_blink(&error) => self.warning(error.to_string())?,
                Err(error) => return Err(self.blink_failure(error)),
            }
        }
        Ok(None)
    }

    pub(super) fn reseed(
        &mut self,
        guard: &mut HuntGuard,
    ) -> Result<Option<Position>, WorkflowFailure> {
        let correction: &HuntCorrection = &self.runner.frozen.config.correction;
        // SPEC-10: 普通校正可原地 40 眨补救；同轮最多一次，失败累计到全局熔断。
        if correction.on_fail != "reseed" || guard.rescued_this_round {
            return Ok(None);
        }
        guard.rescued_this_round = true;
        self.recapture_seed(guard)
    }

    pub(super) fn recapture_seed(
        &mut self,
        guard: &mut HuntGuard,
    ) -> Result<Option<Position>, WorkflowFailure> {
        for _ in 0..self.runner.frozen.config.correction.reseed_attempts {
            if let Some(seed) = self.capture_with_guard(guard, true)? {
                return Ok(Some(seed));
            }
        }
        Ok(None)
    }
}

fn recoverable_blink(error: &BlinkActionError) -> bool {
    matches!(
        error,
        BlinkActionError::Solver(_)
            | BlinkActionError::ReidentifyNotFound
            | BlinkActionError::Action(ActionError::TimedOut)
    )
}
