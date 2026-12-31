//! 测种前核对眼睛模板。模板对不上当前画面，或框住的地方不会眨眼时，自动放大画面并重新寻找。

use super::{HuntRecipe, HuntRound, HuntSeedTemplate, park};
use crate::ports::{AutomationLogLevel, WorkflowFailure};
use bdsp_actions::{
    blink::{BlinkActionError, BlinkCaptureConfig, EyeTemplate},
    blink_locator::{BlinkLocator, BlinkingEye},
    eye_locator::eye_score,
    video_hub::RawFrame,
    vision_ops::pixel::Rect,
    zoom::detect_zoom_overlay,
    zoom_control::{ZoomControl, ZoomView},
};
use bdsp_ledger::Phase;
use run_kit::timing::{ActionError, FrameCursor};
use std::sync::Arc;

/// 等待下一帧的时限，单位毫秒。画面中断时无从判断，交给采集环节按原有规则报告。
const FRAME_MS: u64 = 500;
/// 核对现有模板的时限，单位毫秒。睁眼一次即算对得上，时限须盖过一次连眨与画面淡入。
const MATCH_MS: u64 = 3_000;
/// 在一处等待眨眼的时限，单位毫秒。主角约每 8 秒眨一次，确认需要两次，漏判约为百分之二。
const WATCH_MS: u64 = 45_000;
/// 原地复核的时限，单位毫秒。误判会改动玩家的画面，因此多等一会儿。
const RECHECK_MS: u64 = 60_000;
/// 首次使用的模板多久没有记录到眨眼，就认为框住的不是眼睛，单位毫秒。
pub(super) const IDLE_MS: u64 = 50_000;
/// 屏幕中央找不到时，依次查看的四周位置，以屏幕宽高的比例表示。
/// 最大倍率只看得到屏幕的四分之一高，有的镜头里人物偏下，最后再往下看一处。
pub(super) const AROUND: [(f64, f64); 5] = [
    (0.0, -0.14),
    (0.0, 0.14),
    (-0.14, 0.0),
    (0.14, 0.0),
    (0.0, 0.26),
];
/// 首次查看时眼睛离预期位置的最远距离，以屏幕高度的比例表示，避开旁边的其他人物。
const REACH: f64 = 0.09;

/// 御三家测种时要看的人物。劲敌正对镜头，主角侧身只露出一点眼睛。
/// 坐标取自未放大的画面，以屏幕宽高的比例表示。
const RIVAL: (f64, f64) = (733.0 / 1280.0, 340.0 / 720.0);
/// 劲敌与主角的眼睛相距约屏幕高度的十分之一。
const RIVAL_REACH: f64 = 0.055;

/// 玫瑰公园的石台前镜头较高，主角的眼睛在画面下方，不在中央。取自实机画面。
const PARK: (f64, f64) = (0.5, 548.0 / 720.0);

/// 本次运行采用的眼睛。自动找到的模板只在运行期间使用，不改动玩家保存的配置。
/// 主机记得放大的倍率和位置，后续轮次通常可以直接沿用。
#[derive(Default)]
pub(super) struct Eyes {
    found: [Option<HuntSeedTemplate>; 2],
    /// 已经靠它测出过 Seed，或确认过框住的地方会眨眼。
    proven: [bool; 2],
}

impl HuntRound<'_, '_, '_> {
    /// 没有单独的过场模板时，过场前后共用一份。
    fn slot(&self, transition: bool) -> usize {
        usize::from(transition && self.runner.frozen.prepared.transition.is_some())
    }

    /// 当前采用的模板与时序。只有眼睛可能是自动找到的，NPC 数与时间线始终沿用配置。
    pub(super) fn eye(&self, transition: bool) -> &HuntSeedTemplate {
        self.eyes.found[self.slot(transition)]
            .as_ref()
            .unwrap_or_else(|| Self::active_template(&self.runner.frozen.prepared, transition))
    }

    pub(super) fn eye_proven(&self, transition: bool) -> bool {
        self.eyes.proven[self.slot(transition)]
    }

    pub(super) fn prove_eye(&mut self, transition: bool) {
        let slot = self.slot(transition);
        self.eyes.proven[slot] = true;
    }

    /// SPEC-38：测种或校正前核对模板，对不上或没有模板时自动寻找。
    /// 返回是否有可用的眼睛。对得上时不发任何按键，保留玩家调好的画面。
    pub(super) fn ready_eye(&mut self, transition: bool) -> Result<bool, WorkflowFailure> {
        if self.eye_matches(transition)? {
            return Ok(true);
        }
        self.find_eye(transition)
    }

    /// SPEC-38：测种失败后原地核对框住的地方会不会眨眼。
    /// 换上了新的眼睛时返回 `true`。原来的眼睛没有问题，或哪里都找不到时返回 `false`。
    pub(super) fn recheck_eye(&mut self, transition: bool) -> Result<bool, WorkflowFailure> {
        self.log("核对框住的地方会不会眨眼".into());
        let (expected, reach) = self.target();
        let view = self.zoom_view()?;
        let (expected, reach) = project(view, expected, reach);
        let current = self.eye(transition).capture.region;
        match self.watch(expected, reach, RECHECK_MS)? {
            Some(eye) if overlaps(eye.region, current) => {
                self.prove_eye(transition);
                Ok(false)
            }
            Some(eye) => {
                self.adopt(transition, eye);
                Ok(true)
            }
            None => self.find_eye(transition),
        }
    }

    /// 睁眼时达到阈值就算对得上。范围超出画面、容不下模板或没有模板时一律重新寻找。
    fn eye_matches(&self, transition: bool) -> Result<bool, WorkflowFailure> {
        let eye = self.eye(transition);
        let Some(template) = &eye.template else {
            return Ok(false);
        };
        let ctx = self.ctx.action_context();
        // SPEC-18: 先看已经在手的画面，对得上就立刻开始采集，不推迟首眨暖机的起点。
        if let Ok(frame) = self.ctx.frame_hub.latest(self.ctx.expected_video_gen) {
            if self.eye_out_of_view(&frame)? {
                return Ok(false);
            }
            if self.is_open(&frame, template, eye.capture)? == Some(true) {
                return Ok(true);
            }
        }
        let start = ctx.now_ms();
        let mut cursor = FrameCursor::new(self.ctx.frame_hub.as_ref(), self.ctx.expected_video_gen);
        loop {
            let now = ctx.now_ms();
            if now.saturating_sub(start) >= MATCH_MS {
                return Ok(false);
            }
            let frame = match cursor.next(ctx, start, now.saturating_add(FRAME_MS)) {
                Ok(frame) => frame,
                Err(ActionError::TimedOut) => return Ok(true),
                Err(error) => return self.ctx.with_action(Err(error)),
            };
            if self.eye_out_of_view(&frame)? {
                return Ok(false);
            }
            match self.is_open(&frame, template, eye.capture)? {
                Some(true) => return Ok(true),
                Some(false) => {}
                None => return Ok(false),
            }
        }
    }

    /// 这一帧里眼睛是否睁着并对得上。识别范围放不进画面时返回 `None`。
    fn is_open(
        &self,
        frame: &RawFrame,
        template: &EyeTemplate,
        capture: BlinkCaptureConfig,
    ) -> Result<Option<bool>, WorkflowFailure> {
        let size = (frame.width, frame.height);
        if template.validate_region(capture.region, size).is_err() {
            return Ok(None);
        }
        let score = self.blink_result(eye_score(frame, template, capture.region))?;
        Ok(Some(score >= capture.threshold))
    }

    /// SPEC-38：放大到最大，把目标移到中央，等它眨眼。中央没有就看四周。
    fn find_eye(&mut self, transition: bool) -> Result<bool, WorkflowFailure> {
        self.phase(Phase::Capture, "寻找眼睛")?;
        let (target, reach) = self.target();
        let lease = self.ctx.lease()?;
        let found = self.search_eye(&lease, target, reach);
        let released = lease.release_neutral();
        self.ctx.check()?;
        released?;
        let found = match found {
            Ok(found) => found,
            // 画面短暂停住时按没有找到处理，持续中断由运行期的视频保护停机。
            Err(Search::NoFrame) => None,
            Err(Search::Failed(error)) => return Err(error),
        };
        let Some(eye) = found else {
            self.warning("没有找到会眨的眼睛，请核对测种时人物是否在画面内".into())?;
            return Ok(false);
        };
        self.adopt(transition, eye);
        Ok(true)
    }

    fn search_eye(
        &self,
        lease: &bdsp_actions::controller_port::ControllerLease,
        target: (f64, f64),
        reach: f64,
    ) -> Result<Option<BlinkingEye>, Search> {
        let ctx = self.ctx.action_context();
        let mut cursor = FrameCursor::new(self.ctx.frame_hub.as_ref(), self.ctx.expected_video_gen);
        let mut control = ZoomControl {
            ctx,
            cursor: &mut cursor,
            lease,
        };
        // 双按 HOME 同时是退出手势，读不出指示框时再用文字确认一次，避免关掉已经打开的放大。
        if self.zoomed(control.view())?.is_none() && !self.zoom_text()? {
            self.log("打开主机的放大功能".into());
            if self.zoomed(control.open())?.is_none() && !self.zoom_text()? {
                return Err(WorkflowFailure::script(
                    "双按 HOME 后画面没有放大。请在 Switch 主机的设置中开启“缩放”功能后重试",
                )
                .into());
            }
        }
        self.log("放大到最大倍率".into());
        if self.zoomed(control.magnify())?.is_none() {
            // 主机版本不同时可能读不懂指示框，此时不移动画面，只在当前范围内寻找。
            return Ok(self.watch((0.5, 0.5), f64::INFINITY, WATCH_MS)?);
        }
        // 御三家的站位固定，只看劲敌，不能误认主角。
        let around: &[(f64, f64)] = match self.runner.frozen.recipe {
            HuntRecipe::Managed(_) => &[(0.0, 0.0)],
            HuntRecipe::Custom => &AROUND,
        };
        for (index, (dx, dy)) in std::iter::once(&(0.0, 0.0)).chain(around).enumerate() {
            let place = (target.0 + dx, target.1 + dy);
            let view = self.zoomed(control.aim(place))?;
            self.log(format!("第 {} 处：等待眨眼", index + 1));
            let (expected, near) = project(view, target, reach);
            let wide = index > 0 && matches!(self.runner.frozen.recipe, HuntRecipe::Custom);
            let near = if wide { f64::INFINITY } else { near };
            if let Some(eye) = self.watch(expected, near, WATCH_MS)? {
                return Ok(Some(eye));
            }
        }
        Ok(None)
    }

    fn zoomed<T>(&self, result: Result<T, ActionError>) -> Result<T, Search> {
        match result {
            Err(ActionError::TimedOut) => Err(Search::NoFrame),
            other => Ok(self.ctx.with_action(other)?),
        }
    }

    /// 等待画面中某处眨眼。到时仍没有找到时返回 `None`。
    fn watch(
        &self,
        expected: (f64, f64),
        reach: f64,
        limit_ms: u64,
    ) -> Result<Option<BlinkingEye>, WorkflowFailure> {
        let ctx = self.ctx.action_context();
        let mut cursor = FrameCursor::new(self.ctx.frame_hub.as_ref(), self.ctx.expected_video_gen);
        let start = ctx.now_ms();
        let deadline = start.saturating_add(limit_ms);
        let mut locator = BlinkLocator::new(expected, reach);
        loop {
            let frame = match cursor.next(ctx, start, deadline) {
                Ok(frame) => frame,
                Err(ActionError::TimedOut) => return Ok(None),
                Err(error) => return self.ctx.with_action(Err(error)),
            };
            if let Some(eye) = self.blink_result(locator.push(&frame))? {
                return Ok(Some(eye));
            }
        }
    }

    /// 要看的人物在屏幕上的位置，以及允许的偏差。普通定点测种时主角站在屏幕中央，石台前偏下。
    fn target(&self) -> ((f64, f64), f64) {
        match self.runner.frozen.recipe {
            HuntRecipe::Managed(_) => (RIVAL, RIVAL_REACH),
            HuntRecipe::Custom if self.at_park() => (PARK, REACH),
            HuntRecipe::Custom => ((0.5, 0.5), REACH),
        }
    }

    fn at_park(&self) -> bool {
        park::parked(&self.runner.frozen.config)
    }

    /// SPEC-38：石台前眼睛的位置是固定的，放大框里看不到它时，模板对得上也是认错了，直接移过去。
    fn eye_out_of_view(&self, frame: &RawFrame) -> Result<bool, WorkflowFailure> {
        if !self.at_park() {
            return Ok(false);
        }
        let inside = |at: f64| (0.05..=0.95).contains(&at);
        let view = self
            .ctx
            .with_action(bdsp_actions::zoom_control::read_zoom_view(frame))?;
        Ok(view.is_some_and(|view| {
            let (x, y) = view.project(PARK);
            !inside(x) || !inside(y)
        }))
    }

    fn zoom_view(&self) -> Result<Option<ZoomView>, WorkflowFailure> {
        let frame = self.ctx.frame_hub.latest(self.ctx.expected_video_gen)?;
        self.ctx
            .with_action(bdsp_actions::zoom_control::read_zoom_view(&frame))
    }

    fn zoom_text(&self) -> Result<bool, WorkflowFailure> {
        let frame = self.ctx.frame_hub.latest(self.ctx.expected_video_gen)?;
        detect_zoom_overlay(&frame, self.ctx.ocr.map(Arc::as_ref)).map_err(WorkflowFailure::script)
    }

    fn adopt(&mut self, transition: bool, eye: BlinkingEye) {
        let slot = self.slot(transition);
        let base = self.eye(transition).clone();
        let Rect {
            x,
            y,
            width,
            height,
        } = eye.region;
        self.log(format!(
            "已找到眼睛，识别范围 {x}, {y}, {width}×{height}，匹配阈值 {:.2}",
            eye.threshold
        ));
        self.eyes.found[slot] = Some(HuntSeedTemplate {
            template: Some(eye.template),
            capture: BlinkCaptureConfig {
                region: eye.region,
                threshold: eye.threshold,
                ..base.capture
            },
            ..base
        });
        // 寻找时已经看到它眨过眼。
        self.eyes.proven[slot] = true;
    }

    fn blink_result<T>(&self, result: Result<T, BlinkActionError>) -> Result<T, WorkflowFailure> {
        result.map_err(|error| self.blink_failure(error))
    }

    pub(super) fn log(&self, text: String) {
        self.ctx.sink.on_log(
            self.phase,
            "hunt",
            Some(self.key),
            AutomationLogLevel::Info,
            text,
        );
    }
}

/// 操作放大时的失败。没有新画面不等于主机没有开启放大。
enum Search {
    NoFrame,
    Failed(WorkflowFailure),
}

impl From<WorkflowFailure> for Search {
    fn from(error: WorkflowFailure) -> Self {
        Self::Failed(error)
    }
}

/// 屏幕上的位置与距离换算到放大后的画面。没有放大时保持不变。
fn project(view: Option<ZoomView>, at: (f64, f64), reach: f64) -> ((f64, f64), f64) {
    view.map_or((at, reach), |view| (view.project(at), reach / view.scale))
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}
