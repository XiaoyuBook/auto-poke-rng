use super::{Flipped, HuntRound, Position, Selection, park};
use crate::{
    naming::{dex_worthwhile, flip_dex},
    ports::{AutomationContext, WorkflowEvent, WorkflowFailure},
    preflight::uses_teleport_slot,
    scripts::FrozenScript,
};
use bdsp_actions::{controller_port::HatDir, zoom::ZoomOutcome};
#[cfg(test)]
use bdsp_ledger::RoundFrozen;
use bdsp_ledger::{Phase, Progress, StopCode};
use bdsp_rng::{
    blink::{AdvanceMode, TRACKING_PERIOD_SEC, TimelineClock, project_adv, time_to_adv_sec},
    prng::Xorshift128,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AdvanceRecovery {
    Relocate { hint: u64 },
    Recapture,
}

pub(super) fn advance_and_plan(
    script: &FrozenScript,
    ctx: &AutomationContext<'_>,
    current: u64,
    frames: u64,
    threshold: u32,
    passed_transition: bool,
    switch_lead: bool,
) -> Result<AdvanceRecovery, WorkflowFailure> {
    let parameter = i32::try_from(frames).map_err(WorkflowFailure::script)?;
    // SPEC-05: 离开地下后仍需多段逼近，补跑必须关闭原脚本的地下过帧开关。
    script.run_hunt_advance(ctx, parameter, passed_transition, switch_lead)?;
    Ok(if frames > u64::from(threshold) {
        AdvanceRecovery::Recapture
    } else {
        AdvanceRecovery::Relocate {
            hint: current.saturating_add(frames),
        }
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AdvancePlan {
    Wait,
    Advance(u64),
    Transition,
    Restart,
}

pub(super) fn advance_plan(
    remaining: u64,
    reserve: u32,
    max_wait: u32,
    switch_lead: bool,
    passed: bool,
    custom: bool,
    threshold: u32,
) -> AdvancePlan {
    if !custom {
        return AdvancePlan::Wait;
    }
    // SPEC-02: 地下高速过帧先逼近预留边界，进了边界才离开地下；预留零走普通路径。
    if !passed && reserve > 0 {
        return match remaining.checked_sub(u64::from(reserve)) {
            Some(frames) if frames > 0 => AdvancePlan::Advance(frames),
            _ => AdvancePlan::Transition,
        };
    }
    // SPEC-05/09：等待窗口内换队首也要运行过帧脚本。统一检查重测阈值，防止出洞后拿起点模板重测。
    if remaining <= u64::from(max_wait) && !switch_lead {
        AdvancePlan::Wait
    } else if passed && remaining > u64::from(threshold) {
        // SPEC-05: 过场后已离开起点；大幅过帧不能再用原地重测兜底。
        AdvancePlan::Restart
    } else {
        AdvancePlan::Advance(remaining)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FinalTiming {
    Wait,
    Calibrate,
    Adjust(i32),
    Missed,
}

/// 退出放大并确认一次最多占用的时间，单位秒。双按前后各有等待，另要认四张画面。
const LEAVE_ZOOM_SEC: f64 = 10.0;
const LEAVE_ZOOM_TRIES: u32 = 3;
/// 原地不动时每推进一帧的时间，单位毫秒。
const TICK_MS: u64 = 1_018;

pub(super) fn final_timing(remaining: u64, declared_flash: Option<u64>) -> FinalTiming {
    // SPEC-31 / SPEC-07: 过帧和过场判断之后复刻原版末段。显式零在校准后直接运行。
    match declared_flash {
        None => FinalTiming::Wait,
        Some(_) if remaining == 0 => FinalTiming::Missed,
        Some(fixed) if fixed == 0 || remaining == fixed => FinalTiming::Calibrate,
        Some(fixed) if remaining > fixed => FinalTiming::Wait,
        Some(_) if remaining >= 6 => FinalTiming::Adjust((remaining - 1) as i32),
        Some(_) => FinalTiming::Missed,
    }
}

impl HuntRound<'_, '_, '_> {
    pub(super) fn current(&self, position: &Position) -> Result<u64, WorkflowFailure> {
        project_adv(&position.anchor, self.ctx.now_sec())
            .ok_or_else(|| WorkflowFailure::script("无法推算当前帧"))
    }

    pub(super) fn advance(
        &mut self,
        current: u64,
        frames: u64,
        threshold: u32,
        passed: bool,
        switch_lead: bool,
    ) -> Result<AdvanceRecovery, WorkflowFailure> {
        self.dex.pending = None;
        if let Some(rod) = self.runner.frozen.prepared.advance_rod {
            return self.flip(rod, current, frames, threshold);
        }
        let script = self.get_script("advance")?;
        // SPEC-05/09：跨轮复用冻结脚本时按本段所需开关复核，缺声明须在控制器接管前拒绝。
        if let Some(issue) = script.missing_advance_input(passed, switch_lead) {
            return Err(WorkflowFailure::script(issue));
        }
        let recovery = advance_and_plan(
            script,
            self.ctx,
            current,
            frames,
            threshold,
            passed,
            switch_lead,
        )?;
        // SPEC-09: 脚本报错或取消不能当作交换成功；后续分段复用原始开关值。
        if switch_lead {
            self.sync_active = !self.sync_active;
        }
        Ok(recovery)
    }

    pub(super) fn hit(
        &mut self,
        position: &mut Position,
        selection: &Selection,
        start_observing: &mut dyn FnMut(),
        stop_hit: &arbiter::CancelToken,
    ) -> Result<bool, WorkflowFailure> {
        // SPEC-40：石台宝可梦未选撞闪脚本时由程序撞帧。
        let script = if park::builtin(&self.runner.frozen.config) {
            None
        } else {
            Some(self.get_script("shiny")?.clone())
        };
        let script_wait_frames = script.as_ref().map_or(0, |s| s.script_wait_frames);
        let now = self.ctx.now_sec();
        let mut timeline = TimelineClock::new(&position.anchor);
        let current = match &mut timeline {
            Some(clock) => clock.project(now),
            None => project_adv(&position.anchor, now),
        }
        .ok_or_else(|| WorkflowFailure::script("无法推算撞闪时刻"))?;
        let Some(remaining) = selection.trigger.checked_sub(current) else {
            return Ok(false);
        };
        let timing = final_timing(
            remaining,
            script.as_ref().and_then(|s| s.declared_flash_frames),
        );
        let mut flash_frames = None;
        let mut latest_start = selection.trigger;
        // SPEC-07/25：触发帧结束即下一帧开始的时刻。复核在运行线程，写出在串口线程，交接时被抢占
        // 就可能跨帧，因此串口线程写出前还要对照同一单调时钟。Timeline 从上面推算当前帧的位置继续
        // 推进，已在触发帧内时只看下一个事件，不从锚点重放而推迟首键；尚未到达时在等待之前算好。
        // 声明了 `_闪帧` 的脚本不按启动帧判首键，无须计算。
        let trigger_ends_at = if timing != FinalTiming::Missed && script_wait_frames == 0 {
            let next = selection.trigger.saturating_add(1);
            match &mut timeline {
                Some(clock) => clock.seek(next, || self.ctx.check())?.map(|(at, _)| at),
                None => time_to_adv_sec(&position.anchor, next),
            }
        } else {
            None
        };
        match timing {
            FinalTiming::Missed => return Ok(false),
            FinalTiming::Wait => {
                let target_due_sec = due_sec(self.ctx, &position.anchor, selection.candidate.adv)?;
                if script.is_none() {
                    self.leave_zoom_before(position, selection.trigger)?;
                }
                if !self.wait_hit_trigger(position, selection, target_due_sec)? {
                    return Ok(false);
                }
            }
            FinalTiming::Calibrate => {}
            FinalTiming::Adjust(frames) => {
                // SPEC-03/31：缩短量已含虚拟一帧。复核真实时钟时两边都不计这帧，
                // 沿用测量锚点，避免重放白屏补偿或把下一次真实推进推迟一拍。
                latest_start = current;
                flash_frames = Some(frames);
            }
        }
        let (target_due_sec, trigger_due_sec) = if timing == FinalTiming::Wait {
            (None, None)
        } else {
            (
                due_sec(self.ctx, &position.anchor, selection.candidate.adv)?,
                due_sec(self.ctx, &position.anchor, selection.trigger)?,
            )
        };
        self.phase(
            Phase::Shiny,
            if script.is_some() {
                "运行撞闪脚本"
            } else {
                "放上石板，走向宝可梦"
            },
        )?;
        if timing != FinalTiming::Wait {
            // SPEC-11/31：校准和缩短路径没有等待循环，进入撞闪脚本前补一条目标进度，
            // 让判闪阶段仍能显示当前 Adv、目标帧和倒计时。
            let now = self.ctx.now_sec();
            let progress = Progress {
                key: self.key.clone(),
                at: (self.ctx.wall_now_ms)(),
                current_adv: current,
                base_adv: position.anchor.advances,
                target_adv: selection.candidate.adv,
                trigger_adv: selection.trigger as i64,
                eta_ms: trigger_due_sec.map_or(0.0, |due_sec| (due_sec - now) * 1000.0),
                // 展示估计失败时保留旧字段并让前端回退，不新增停机路径。
                target_eta_ms: target_due_sec.map(|due_sec| (due_sec - now) * 1000.0),
                adv_per_sec: match position.anchor.mode {
                    AdvanceMode::Tracking { npc } | AdvanceMode::Player { npc } => {
                        Some((u64::from(npc) + 1) as f64 / TRACKING_PERIOD_SEC)
                    }
                    _ => None,
                },
            };
            self.ctx.ledger.set_progress(progress.clone())?;
            self.ctx
                .sink
                .on_event(WorkflowEvent::ProgressUpdated { progress });
        }
        // SPEC-07 / SPEC-11: 解释器准备后复核触发帧；敲首键前启动普通监看，游走等进战信号。
        let roamer = self.runner.frozen.encounter.roamer;
        let ctx = self.ctx;
        let anchor = position.anchor;
        let check = || {
            // SPEC-31: 正固定值等帧进入原版最终校准，重读时钟后仍需保留最小准备余量。
            if project_adv(&anchor, ctx.now_sec()).is_none_or(|adv| {
                adv > latest_start
                    || (timing == FinalTiming::Calibrate
                        && script_wait_frames > 0
                        && (1..5).contains(&(latest_start - adv)))
            }) {
                return Err(WorkflowFailure::new(
                    StopCode::MissedTrigger,
                    "撞闪脚本准备期间已错过触发帧",
                ));
            }
            Ok(())
        };
        // SPEC-07: `_闪帧` 是脚本计划内的等待，不能在首键时按脚本启动帧判迟到。
        let checks_first_input = flash_frames.is_none() && script_wait_frames == 0;
        let mut before_first_input = |_: &ecs_runtime::ScriptLocation| {
            check().map_err(|error| ecs_runtime::AdapterError {
                code: "MISSED_TRIGGER".into(),
                message: error.message,
            })?;
            Ok(trigger_ends_at.map(|ends_at| ctx.write_before(ends_at)))
        };
        let first_input = checks_first_input
            .then_some(&mut before_first_input as &mut crate::scripts::FirstInputCheck<'_>);
        let result = match &script {
            None => park::run(
                ctx,
                self.zoomed,
                &mut || {
                    check()?;
                    start_observing();
                    Ok(())
                },
                trigger_ends_at.map(|ends_at| ctx.write_before(ends_at)),
                stop_hit,
            ),
            Some(script) if roamer => {
                let mut on_battle = |label: &str, score| {
                    if label == "宝可表" && score < 95 {
                        start_observing();
                    }
                };
                // 游走脚本的首键用于遇敌，首键后继续等待图像标签确认进战。
                // SPEC-09: 481/488 用实际队首选择瞬移手，其他物种和关闭同步时保留脚本原值。
                let teleport_slot = (self.runner.frozen.sync_lead.is_some()
                    && uses_teleport_slot(u32::from(self.frozen.species)))
                .then_some(if self.sync_active { 1 } else { 2 });
                script.run_hunt_hit(
                    ctx,
                    Some(&mut || check()),
                    first_input,
                    Some(&mut on_battle),
                    (teleport_slot, flash_frames),
                    stop_hit,
                )
            }
            Some(script) => script.run_hunt_hit(
                ctx,
                Some(&mut || {
                    check()?;
                    start_observing();
                    Ok(())
                }),
                first_input,
                None,
                (None, flash_frames),
                stop_hit,
            ),
        };
        match result {
            Err(error) if error.code == StopCode::MissedTrigger => Ok(false),
            result => {
                result?;
                if flash_frames.is_some() {
                    // SPEC-04/07/31：成功才交接内存 Adv + 1，供战后逃跑切回线性时钟估计校正位置。
                    // 准备迟到仍按原校正锚点顺延；能缩短意味着距触发帧至少 6 帧，加一安全。
                    position.anchor.state = Xorshift128::new(anchor.state)
                        .advanced(current + 1 - anchor.advances)
                        .state();
                    position.anchor.advances = current + 1;
                    position.anchor.measured_at_sec = now;
                }
                Ok(true)
            }
        }
    }

    /// SPEC-40：最后一次校正之后只靠计时，趁等待退出放大并看画面确认，触发帧到来时直接起步。
    /// 主机可能没认出双按 HOME，此时按键全都到不了游戏，因此没退出就再试。
    /// 时间不够确认时不动，留到触发帧再双按。
    fn leave_zoom_before(
        &mut self,
        position: &Position,
        trigger: u64,
    ) -> Result<(), WorkflowFailure> {
        let Some(due) = due_sec(self.ctx, &position.anchor, trigger)? else {
            return Ok(());
        };
        if due - self.ctx.now_sec() < LEAVE_ZOOM_SEC || !self.zoomed {
            return Ok(());
        }
        self.phase(Phase::WaitTrigger, "退出放大，等待触发帧")?;
        self.leave_zoom(Some(due - LEAVE_ZOOM_SEC))?;
        Ok(())
    }

    /// 退出放大并看画面确认，没退出就再试。`until_sec` 之后不再重试。
    /// 返回画面原先有没有放大，来不及确认或收不到画面时为 `None`，此时仍可能放大着。
    fn leave_zoom(&mut self, until_sec: Option<f64>) -> Result<Option<bool>, WorkflowFailure> {
        let mut was = false;
        for tries in 1..=LEAVE_ZOOM_TRIES {
            match self.ctx.leave_zoom() {
                Ok(Some(outcome)) => {
                    self.zoomed = false;
                    return Ok(Some(was || outcome == ZoomOutcome::Recovered));
                }
                Ok(None) => {}
                Err(error) if error.code == StopCode::ScriptError && tries < LEAVE_ZOOM_TRIES => {
                    was = true;
                    self.warning(format!("{}，再试一次", error.message))?;
                }
                Err(error) => return Err(error),
            }
            if until_sec.is_some_and(|until| self.ctx.now_sec() > until) {
                break;
            }
        }
        Ok(None)
    }

    /// SPEC-43：由程序翻图鉴推进约 `frames` 帧，回到测种的画面。
    fn flip(
        &mut self,
        rod: HatDir,
        current: u64,
        frames: u64,
        threshold: u32,
    ) -> Result<AdvanceRecovery, WorkflowFailure> {
        let started_sec = self.ctx.now_sec();
        let scale = self.dex.scale;
        let flipped = if dex_worthwhile(frames, scale) {
            // 放大着翻图鉴会看不全画面，没放大时双按 HOME 又会打开放大，必须先确认。
            let zoomed = self
                .leave_zoom(None)?
                .ok_or_else(|| WorkflowFailure::script("收不到画面，无法确认是否已退出放大"))?;
            flip_dex(self.ctx, self.key, rod, frames, scale, zoomed)?
        } else {
            // 差得不多，等到进入等待上限为止。
            let wait = frames
                .saturating_sub(u64::from(self.runner.frozen.config.max_wait))
                .max(1);
            self.ctx.wait_ms(wait * TICK_MS)?;
            0
        };
        let spent = (self.ctx.now_sec() - started_sec) * 1_000.0 / TICK_MS as f64;
        // SPEC-05：推进太多时按原规则重测，此时量不出实际推进了多少。
        if frames > u64::from(threshold) {
            return Ok(AdvanceRecovery::Recapture);
        }
        self.dex.pending = (flipped > 0).then_some(Flipped {
            from: current,
            started_sec,
            frames: flipped,
        });
        Ok(AdvanceRecovery::Relocate {
            hint: current + (flipped as f64 * scale + spent) as u64,
        })
    }

    fn wait_hit_trigger(
        &mut self,
        position: &Position,
        selection: &Selection,
        target_due_sec: Option<f64>,
    ) -> Result<bool, WorkflowFailure> {
        self.phase(Phase::WaitTrigger, "等待触发帧")?;
        // SPEC-03: 时间线的推进包含野生宝可梦随机跳帧，必须共用时间线反解而非线性估计。
        let due_sec = match TimelineClock::new(&position.anchor) {
            Some(mut clock) if selection.trigger > position.anchor.advances => clock
                .seek(selection.trigger, || self.ctx.check())?
                .map(|(at, _)| at),
            _ => time_to_adv_sec(&position.anchor, selection.trigger),
        }
        .ok_or_else(|| WorkflowFailure::script("无法推算撞闪时刻"))?;
        // SPEC-03：进度采样按单调秒向前，不能每半秒重新排一次全部历史事件。
        let mut timeline = TimelineClock::new(&position.anchor);
        let adv_per_sec = match position.anchor.mode {
            AdvanceMode::Tracking { npc } | AdvanceMode::Player { npc } => {
                Some((u64::from(npc) + 1) as f64 / TRACKING_PERIOD_SEC)
            }
            _ => None,
        };
        let mut sample_at_sec = f64::NEG_INFINITY;
        loop {
            self.ctx.check()?;
            let now = self.ctx.now_sec();
            let current = match &mut timeline {
                Some(clock) => clock
                    .project(now)
                    .ok_or_else(|| WorkflowFailure::script("无法推算撞闪时刻"))?,
                None => self.current(position)?,
            };
            let eta_ms = (due_sec - now) * 1000.0;
            if now >= sample_at_sec || current >= selection.trigger {
                let progress = Progress {
                    key: self.key.clone(),
                    at: (self.ctx.wall_now_ms)(),
                    current_adv: current,
                    base_adv: position.anchor.advances,
                    target_adv: selection.candidate.adv,
                    trigger_adv: selection.trigger as i64,
                    eta_ms,
                    // SPEC-11：目标 ETA 仅用于展示，无法估计时交给前端回退旧显示。
                    target_eta_ms: target_due_sec.map(|due_sec| (due_sec - now) * 1000.0),
                    adv_per_sec,
                };
                self.ctx.ledger.set_progress(progress.clone())?;
                self.ctx
                    .sink
                    .on_event(WorkflowEvent::ProgressUpdated { progress });
                sample_at_sec = now + 0.5;
            }
            if current >= selection.trigger {
                if current > selection.trigger {
                    return Ok(false);
                }
                break;
            }
            // 500ms 只用于进度；最后一次 Sleep 对准单调时钟触发边界（扣除 1e-6 ms 避免 IEEE-754 尾数多进位 1 ms）。
            self.ctx
                .wait_ms((eta_ms - 1e-6).ceil().clamp(1.0, 500.0) as u64)?;
        }
        Ok(true)
    }
}

/// 计算展示用的目标时刻。时钟无法反解只让目标 ETA 为 None，不新增停机路径；
/// 反解期间的取消和设备故障照常上抛。
pub(super) fn due_sec(
    ctx: &AutomationContext<'_>,
    anchor: &bdsp_rng::blink::AdvAnchor,
    target: u64,
) -> Result<Option<f64>, WorkflowFailure> {
    Ok(match TimelineClock::new(anchor) {
        Some(mut clock) if target > anchor.advances => {
            clock.seek(target, || ctx.check())?.map(|(at, _)| at)
        }
        _ => time_to_adv_sec(anchor, target),
    })
}

#[cfg(test)]
pub(super) fn trigger_for(adv: u64, frozen: &RoundFrozen) -> Option<u64> {
    adv.checked_sub(u64::try_from(frozen.delay).ok()?)?
        .checked_sub(frozen.script_wait_frames)
}
