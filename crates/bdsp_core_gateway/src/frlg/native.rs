//! FRLG-01：用内置游戏数据和内置纯 PNG 识图库做草丛校准。
//! 与连续流程共用停止槽、设备租约、视频代、初始化、启动识别和反查。
pub(super) mod reader;

use super::{
    CoreGateway, FrlgRunHooks, GatewayError, PreparedPlan, RunGate, VideoWatch, clock, frame_image,
    images::Images,
    init,
    startup::{Signal, StartupObserver},
};
use ecs_runtime::{AdapterError, GamepadSink, ScriptInput};
use frlg_automation::{
    grass::{Calibration as Tracker, Capture, Measurement, Plan, Timing, Waits},
    initialization::{ROUTE, Screen, vision},
};
use frlg_rng::data;
use reader::{Battle, Reader};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use video_hub::{FrameHub, RawFrame};
use vision_ops::pixel::ImageView;

#[cfg(test)]
pub(super) fn validate_images(images: &Images) -> Result<(), String> {
    reader::validate_images(images)
}

// FRLG-01：重开策略只在本次运行中生效。连续校准允许保留相同参数再采一票，
// 单次复测只在首轮确实有新的等待参数时执行。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Single,
    Verify,
    Continuous,
}

impl Mode {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Single => "单轮",
            Self::Verify => "复测一次",
            Self::Continuous => "连续校准",
        }
    }

    // SPEC-FRLG：只有成功捕获、排除闪光且读数合法后的空候选可以重试。
    // 多解仍会保留现场，同时终止无解连计。错误和手动停止均在此前直接返回。
    fn check_search(self, count: usize, misses: &mut u8) -> Result<(), String> {
        if count > 0 {
            *misses = 0;
            return Ok(());
        }
        *misses += 1;
        if self != Self::Continuous {
            return Err("已按原版范围扩窗，未找到对应的 Seed 和帧".into());
        }
        if *misses >= 3 {
            return Err("连续三轮反查无解，请核对能力值、画面和搜索范围".into());
        }
        Ok(())
    }

    fn restart(self, round: u64, changed: bool) -> bool {
        match self {
            Self::Single => false,
            Self::Verify => round == 1 && changed,
            Self::Continuous => true,
        }
    }
}

pub(crate) struct Calibration {
    plan: Plan,
    reader: Reader,
    record: bool,
    debug: bool,
    dir: PathBuf,
    tsv: u16,
    mode: Mode,
}

pub(super) struct Prepared {
    plan: Plan,
    reader: Reader,
    templates: init::Templates,
    tsv: u16,
    record: bool,
    debug: bool,
}

pub(super) fn prepare(input: &PreparedPlan) -> Result<Prepared, GatewayError> {
    let options = &input.options;
    let invalid = |reason: String| GatewayError::coded("PROJECT_FAILED", reason);
    // R.5 / Issue #10 P2：先于任何控制器输入校验物种内置识图支持（如拒绝 250 凤王）。
    frlg_automation::builtin_images::is_supported_species(input.summary.species_id)
        .map_err(invalid)?;
    let plan = Plan::new(&input.summary, options).map_err(invalid)?;
    // Issue #10 P2：原生校准直接使用编译内置的去重 PNG 图库，运行期不再读磁盘 images.frlg。
    let images = Images::embedded()?;
    let templates = vision::labels()
        .map(|key| Ok((key, images.template(key)?)))
        .collect::<Result<_, String>>()
        .map_err(invalid)?;
    let reader = Reader::load(&images).map_err(invalid)?;
    let tsv = (input.plan.request.tid ^ input.plan.request.sid) as u16;
    Ok(Prepared {
        plan,
        reader,
        templates,
        tsv,
        record: options.record_shiny_video,
        debug: options.debug_log_output == 1,
    })
}

// 利用合成彩条复现初始化交接后信号丢失，首个 HOME 应在实际发出前被拒。
#[cfg(test)]
pub(super) fn blocked_launch(dir: &Path) -> Calibration {
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    Calibration {
        tsv: 0,
        mode: Mode::Single,
        plan: Plan::new(&summary, &Default::default()).unwrap(),
        dir: dir.to_owned(),
        record: false,
        debug: false,
        reader: Reader::default(),
    }
}

impl Prepared {
    pub(super) fn bind(self, dir: &Path, mode: Mode) -> (Calibration, FrlgRunHooks) {
        let init = init::Initialization::from_images(
            dir.to_owned(),
            u8::from(self.plan.tv()),
            self.plan.mode,
            self.templates,
            self.debug,
        );
        let hooks = FrlgRunHooks {
            initialization: init,
        };
        (
            Calibration {
                tsv: self.tsv,
                mode,
                plan: self.plan,
                reader: self.reader,
                record: self.record,
                debug: self.debug,
                dir: dir.to_owned(),
            },
            hooks,
        )
    }
}

// FR-76：反查只消耗已完成的普通试捕。两组时间分别为第零轮和当前轮的测量值与指令开销。
struct Trial {
    read: Capture,
    baseline: (Measurement, i32),
    actual: (Measurement, i32),
    encounter_ms: u64,
    previous_ms: Option<u64>,
}

// 单次校准的图像观察都使用本次交接取得的设备，不另建采集会话。
pub(super) struct Run<'a> {
    job: &'a Calibration,
    gateway: &'a CoreGateway,
    generation: u64,
    gate: &'a RunGate<'a>,
    video: &'a VideoWatch,
    init: &'a init::Initialization,
    sink: &'a mut dyn GamepadSink,
    round: u64,
    buffer_ms: Option<u64>,
    misses: u8,
    shoulder: Option<serde_json::Value>,
}

impl Calibration {
    // FR-85：第零轮与后续轮次共享同一诊断时钟。停止请求不作为失败归档。
    pub(crate) fn run(
        &self,
        gateway: &CoreGateway,
        generation: u64,
        gate: &mut RunGate<'_>,
        video: &VideoWatch,
        init: &init::Initialization,
        sink: &mut dyn GamepadSink,
    ) -> Result<(), AdapterError> {
        let plan = json!({
            "mode":self.mode.name(), "targetSpecies":self.plan.target_species, "seedMode":self.plan.mode,
            "targetSeed":format!("{:04X}", self.plan.target_seed().value), "advances":self.plan.target_advances(),
            "game":ROUTE.game, "location":ROUTE.location, "category":ROUTE.category,
        });
        gate.trace = Some(super::diagnostics::Trace::new(self.dir.clone(), plan));
        let mut pad = super::diagnostics::TracedPad {
            gateway,
            sink,
            trace: gate.trace.as_ref().unwrap(),
        };
        init.run(gateway, generation, gate, video, &mut pad)?;
        self.run_rounds(gateway, generation, gate, video, init, &mut pad)
    }

    // H24 / FR-40：取到失败的同时确定结果和截图，再执行可能阻塞的日志及磁盘写入。
    // 故障帧优先用 VideoWatch 锁定的原帧，避免在已关闭的运行闸门上二次读图。
    fn run_rounds(
        &self,
        gateway: &CoreGateway,
        generation: u64,
        gate: &RunGate<'_>,
        video: &VideoWatch,
        init: &init::Initialization,
        sink: &mut dyn GamepadSink,
    ) -> Result<(), AdapterError> {
        let mut run = Run {
            job: self,
            gateway,
            generation,
            gate,
            video,
            init,
            sink,
            round: 0,
            buffer_ms: None,
            misses: 0,
            shoulder: None,
        };
        let Err(mut message) = run.cycle() else {
            return gate.pass();
        };
        let fault = video.0.get();
        if gate.interrupted() && fault.is_none() {
            return Err(AdapterError {
                code: "SCRIPT_STOPPED".into(),
                message,
            });
        }
        if let Some(reason) = fault.map(|f| &f.reason) {
            message = reason.clone();
        }
        let frame = fault
            .and_then(|f| f.frame.clone())
            .or_else(|| gateway.frames.latest(generation).ok());
        init::log(gateway, format!("原生校准停止，{message}"));
        #[cfg(test)]
        if let Some(hook) = gateway.frlg.init_failure_hook.lock().unwrap().take() {
            hook(gateway);
        }
        if let Some(frame) = frame
            && let Err(error) = run.save(&frame, "failure")
        {
            message.push_str(&format!("，校准现场保存失败，{error}"));
        }
        Err(AdapterError {
            code: "FRLG_CALIBRATION".into(),
            message,
        })
    }
}

// FRLG-01：沿用 2.0 的 HOME_BUFFER 间隔。首次命中后跨测量、正式和复测轮
// 沿用同一设备的间隔，连续三次明确落在普通退出时才解除锁定。计数从零开始。
fn buffer_delay(locked: Option<u64>, misses: u64) -> Option<u64> {
    if misses >= 20 {
        return None;
    }
    let steps = if locked.is_some() {
        misses.saturating_sub(2)
    } else {
        misses
    };
    locked
        .unwrap_or(1200)
        .checked_sub(steps * 50)
        .filter(|&ms| (100..=3000).contains(&ms))
}

enum Hold {
    Pulse(u64),
    Until(Instant),
}

impl Hold {
    fn press(
        self,
        key: &str,
        sink: &mut dyn GamepadSink,
        now: impl FnOnce() -> Instant,
    ) -> Result<Instant, String> {
        // H27：串口确认之前的排队时间不能挤掉短按的有效脉宽。肩键等绝对
        // 时刻则保留整段时钟，避免把写入耗时累积到正式 Seed 与推帧上。
        sink.apply(&ScriptInput::Button {
            key: key.into(),
            pressed: true,
        })
        .map_err(|e| e.message)?;
        Ok(match self {
            Self::Pulse(ms) => now() + Duration::from_millis(ms),
            Self::Until(target) => target,
        })
    }
}

impl Run<'_> {
    fn log(&self, text: impl Into<String>) {
        let text = text.into();
        if let Some(trace) = &self.gate.trace {
            trace.event(json!({"ms":self.gateway.clock.now_ms(),"round":self.round,"state":text}));
        }
        init::log(self.gateway, text);
    }

    fn check(&self) -> Result<(), String> {
        self.gate.pass().map_err(|e| e.message)
    }

    fn frame(&self, seq: u64, deadline: Instant) -> Result<Arc<RawFrame>, init::FreshFrameError> {
        init::fresh_frame(self.gateway, self.generation, seq, self.gate, || {
            self.check().map_err(init::FreshFrameError::Failed)?;
            let left = deadline.saturating_duration_since(clock::now());
            if left.is_zero() {
                return Err(init::FreshFrameError::Deadline);
            }
            Ok(left.as_millis().max(1) as u64)
        })
    }

    // 首轮与单次复测保留原文件名。连续运行按轮次独立保存，避免把未结束的
    // 捕获画面和上轮读数拼在一起。只清理本次新建的 rounds 下的旧轮次。
    fn output_dir(&self) -> PathBuf {
        if self.job.mode == Mode::Continuous && self.round > 1 {
            self.job.dir.join("rounds").join(self.round.to_string())
        } else {
            self.job.dir.clone()
        }
    }

    fn save(&self, frame: &RawFrame, name: &str) -> Result<(), String> {
        #[cfg(test)]
        if super::sim::note(|| format!("截图 {name}")) {
            return Ok(());
        }
        let view = frame_image(frame).map_err(|e| e.to_string())?;
        let png = init::opaque(view)
            .and_then(|v| vision_ops::pixel::encode_png(&v))
            .map_err(|e| e.to_string())?;
        let prefix = if self.job.mode == Mode::Verify && self.round > 1 {
            "verify-"
        } else {
            ""
        };
        let saved = fs::write(self.output_dir().join(format!("{prefix}{name}.png")), &png);
        if name == "failure"
            && let Some(trace) = &self.gate.trace
        {
            trace.failure_png.replace(Some(png));
        }
        saved.map_err(|e| e.to_string())
    }

    fn wait_until(&self, deadline: Instant) -> Result<(), String> {
        loop {
            self.check()?;
            let remaining = deadline.saturating_duration_since(clock::now());
            if remaining.is_zero() {
                return Ok(());
            }
            if remaining <= Duration::from_millis(16) {
                clock::sleep(remaining);
            } else {
                clock::wait_cancelled(
                    self.gate.cancel,
                    clock::now()
                        + (remaining - Duration::from_millis(16)).min(Duration::from_millis(25)),
                );
            }
        }
    }

    fn wait(&self, ms: u64) -> Result<(), String> {
        self.wait_until(clock::now() + Duration::from_millis(ms))
    }

    // SPEC-LOCK：按下后等待被打断也要发归中。故障回执不能被正常的停止覆盖。
    fn hold(&mut self, key: &str, hold: Hold) -> Result<(), String> {
        self.check()?;
        let deadline = hold.press(key, self.sink, clock::now)?;
        let elapsed = self.wait_until(deadline);
        if let Err(error) = self.sink.neutral_for_pause() {
            let reason = format!("归中失败：{}", error.message);
            self.video.0.get_or_init(|| super::InitFailure {
                reason: reason.clone(),
                frame: None,
                scores: String::new(),
            });
            return Err(reason);
        }
        elapsed
    }

    pub(super) fn tap(&mut self, key: &str, after_ms: u64) -> Result<(), String> {
        let pulse = if key == "HOME" { 100 } else { 50 };
        self.hold(key, Hold::Pulse(pulse))?;
        self.wait(after_ms)
    }

    // AUT.3：只统计调用后到达的不同帧。识别在截止时刻之后完成的结果必须丢弃。
    fn observe<T: Eq + Copy>(
        &self,
        name: &str,
        budget: u64,
        read: impl Fn(ImageView<'_>) -> Result<Option<T>, String>,
    ) -> Result<Option<T>, String> {
        Ok(self
            .observe_timed(name, budget, read)?
            .map(|(value, _)| value))
    }

    // FR-81：返回最终稳定区间首帧的采集毫秒。识图与保存图片的耗时不能计入遭遇延迟。
    fn observe_timed<T: Eq + Copy>(
        &self,
        name: &str,
        budget: u64,
        read: impl Fn(ImageView<'_>) -> Result<Option<T>, String>,
    ) -> Result<Option<(T, u64)>, String> {
        let deadline = clock::now() + Duration::from_millis(budget);
        let hub = self.gateway.frames.as_ref();
        let wake = hub.frame_wake().ok_or("采集源没有新帧通知")?;
        let meta = hub
            .latest_meta(self.generation)
            .map_err(|e| e.to_string())?;
        let mut seq = meta.frame_seq;
        let mut captured = super::startup::observation_floor(meta, self.gateway.clock.as_ref());
        let mut previous = None;
        let mut since = 0;
        loop {
            self.check()?;
            let now = clock::now();
            if now >= deadline {
                return Ok(None);
            }
            let version = wake.version();
            let meta = hub
                .latest_meta(self.generation)
                .map_err(|e| e.to_string())?;
            if meta.frame_seq <= seq || meta.captured_at_ms <= captured {
                clock::wait_frame(
                    wake,
                    version,
                    (deadline - now).min(Duration::from_millis(16)),
                    self.gate.cancel,
                );
                continue;
            }
            let frame = match self.frame(meta.frame_seq, deadline) {
                Ok(frame) => frame,
                Err(init::FreshFrameError::Deadline) => return Ok(None),
                Err(init::FreshFrameError::Failed(reason)) => return Err(reason),
            };
            if frame.frame_seq <= seq || frame.captured_at_ms <= captured {
                continue;
            }
            seq = frame.frame_seq;
            captured = frame.captured_at_ms;
            if self.gate.trace.is_some() {
                self.job.reader.begin_scores();
            }
            let result = read(frame_image(&frame).map_err(|e| e.to_string())?);
            if let Some(trace) = &self.gate.trace {
                trace.frame(&frame);
                trace.event(json!({"ms":self.gateway.clock.now_ms(),"seq":seq,"capturedMs":captured,
                    "stage":name,"matched":matches!(result, Ok(Some(_))),"scores":self.job.reader.take_scores()}));
            }
            let current = result?;
            self.check()?;
            if clock::now() >= deadline {
                return Ok(None);
            }
            if current != previous {
                since = captured;
                previous = current;
            } else if current.is_some() && captured - since >= 100 {
                // SPEC-FRLG：反查时已经离开读数步骤，保留授权本轮反查的原帧。
                if !name.is_empty() && (self.job.debug || name == "stats") {
                    self.save(&frame, name)?;
                }
                return Ok(current.map(|value| (value, since)));
            }
        }
    }

    fn score(&self, view: ImageView<'_>, label: &str) -> Result<i32, String> {
        self.job.reader.score(view, label, || self.check())
    }

    fn screen(&self, view: ImageView<'_>, expected: Screen) -> Result<Option<()>, String> {
        let seen = self.init.screen(view, || self.check())?;
        Ok((seen == expected).then_some(()))
    }

    // FR-82：按下、松开相对开场 A 松开计毫秒，观测与固定时刻必须可以区分。
    fn record_shoulder(
        &self,
        (key, observed, down, up): (&str, bool, u128, u128),
    ) -> serde_json::Value {
        if !observed {
            self.gateway.publish_frlg_warning(format!(
                "未确认版权页暗转，按固定时刻触发 {key}，按下 {down} ms，松开 {up} ms"
            ));
        }
        json!({"key":key, "observed":observed, "downMs":down, "upMs":up})
    }

    // H12 / H16：肩键由版权页退场触发，晚到时间从保持段扣除。
    // 第 0 轮只测命令开销和固定段，正式轮保留目标表的封面时刻。
    fn cover(&mut self, measure: bool, request: i32) -> Result<(i32, Instant), String> {
        if request <= 0 || (self.job.plan.shoulder.is_some() && request < Plan::RELEASE_MS) {
            return Err("校正后的启动时限不足".into());
        }
        let startup = StartupObserver::new(
            self.gateway.frames.as_ref(),
            self.gateway.clock.as_ref(),
            self.generation,
            self.gate,
        );
        let started = clock::now();
        self.tap("A", 0)?;
        let origin = clock::now();
        let deadline = origin + Duration::from_millis(request as u64);
        let mut edge = None;
        if let Some(key) = self.job.plan.shoulder {
            let fallback = if key == "R" { 3700 } else { 4700 };
            let ok = startup
                .observe_startup(Signal::Copyright, fallback - 16)
                .map_err(|e| e.message)?;
            if !ok {
                self.wait_until(origin + Duration::from_millis(fallback))?
            }
            let down = clock::now().duration_since(origin).as_millis();
            self.hold(
                key,
                Hold::Until(origin + Duration::from_millis(Plan::RELEASE_MS as u64)),
            )?;
            edge = Some((
                key,
                ok,
                down,
                clock::now().duration_since(origin).as_millis(),
            ));
        }
        let mut skipped = 0;
        let remain = deadline.saturating_duration_since(clock::now()).as_millis() as u64;
        if measure
            && remain > 100
            && startup
                .observe_startup(Signal::Title, remain - 100)
                .map_err(|e| e.message)?
        {
            skipped = deadline.saturating_duration_since(clock::now()).as_millis() as i32;
        } else {
            self.wait_until(deadline)?;
        }
        let cost = clock::now().duration_since(started).as_millis() as i32 - (request - skipped);
        let pressed = clock::now();
        self.hold(
            self.job.plan.cover,
            Hold::Until(pressed + Duration::from_millis(3000)),
        )?;
        self.shoulder = edge.map(|edge| self.record_shoulder(edge));
        if self.job.debug {
            if let Some((key, ok, down, up)) = edge {
                self.log(format!(
                    "原生开场 {key}，暗转 {ok}，按下 {down} ms，松开 {up} ms"
                ));
            }
            self.log(format!(
                "原生封面 {}，请求 {request} ms，节省 {skipped} ms，指令开销 {cost} ms",
                self.job.plan.cover
            ));
        }
        self.wait_until(pressed + Duration::from_millis(3500))?;
        Ok((cost, pressed))
    }

    // 可执行菜单动作前确认光标。识别和等待共用同一段时间，避免把正常识图开销叠加到推帧上。
    fn menu(&mut self, key: &str, row: u8) -> Result<(), String> {
        self.tap(key, 0)?;
        let due = clock::now() + Duration::from_millis(500);
        self.observe("", 2000, |frame| self.screen(frame, Screen::Menu(row)))?
            .ok_or_else(|| format!("菜单光标未到第 {} 行", row + 1))?;
        self.wait_until(due)
    }

    // H20：读档动画、采集和串口延迟都会影响电视可操作时刻。识图跟计划等待并行，
    // 第 0 轮里超出原固定段的时间从 F2 扣回。确认回到地图后才允许 X。
    fn television(&mut self, ticks: i32) -> Result<i32, String> {
        self.tap("Y", 0)?;
        let fixed = clock::now() + Duration::from_millis(1000);
        let planned = fixed + Duration::from_millis(ticks as u64 * 100 / 6);
        self.observe("", 4000, |view| {
            #[cfg(test)]
            if let Some(tv) = super::sim::tv() {
                return Ok(tv.then_some(()));
            }
            let gray = init::thumbnail(view)?;
            Ok((vision::tv_screen(gray.bytes()) == Screen::TeachyTv).then_some(()))
        })?
        .ok_or("未确认 TEACHY TV 首屏")?;
        self.wait_until(planned)?;
        let variable = clock::now().duration_since(fixed).as_millis() as i32;
        self.tap("B", 0)?;
        let exit = clock::now() + Duration::from_millis(1500);
        self.observe("", 4000, |view| self.screen(view, Screen::Map))?
            .ok_or("TEACHY TV 退出后未确认地图")?;
        self.wait_until(exit)?;
        Ok(variable)
    }

    // FRLG-01：只有捕捉到稳定的普通 HOME 且正处于游玩状态，才允许按提前
    // 50 ms 的策略重试。未知画面或弹窗停留原处，关闭游戏仍由初始化逐页确认。
    fn home_buffer(&mut self, from_map: bool) -> Result<(), String> {
        if !from_map {
            self.tap("HOME", 0)?;
        }
        let mut misses = 0;
        while let Some(delay) = buffer_delay(self.buffer_ms, misses) {
            self.init.launch(
                self.gateway,
                self.generation,
                self.gate,
                self.video,
                self.sink,
                from_map && misses == 0,
            )?;
            self.wait(delay)?;
            self.tap("HOME", 0)?;
            let confirmed = self
                .observe("", 6000, |view| {
                    let score = self.score(view, "HOME_BUFFER正确退出_NS2")?;
                    if self.score(view, "错误退出_NS2")? >= 90 {
                        return Ok(None);
                    }
                    if score >= 95 {
                        return Ok(Some(true));
                    }
                    if score < 90 && self.screen(view, Screen::Playing)?.is_some() {
                        return Ok(Some(false));
                    }
                    Ok(None)
                })?
                .ok_or("没有确认 HOME_BUFFER 或普通游玩标志，已停在系统界面")?;
            if self.job.debug {
                self.log(format!(
                    "HOME_BUFFER 等待 {delay} ms，尝试 {}，窗口命中 {confirmed}",
                    misses + 1
                ));
            }
            if confirmed {
                self.buffer_ms = Some(delay);
                return Ok(());
            }
            misses += 1;
        }
        Err("HOME_BUFFER 只有普通退出，已达尝试次数或延迟下限".into())
    }

    fn start(&mut self, timing: Option<Timing>) -> Result<(Measurement, i32), String> {
        let measure = timing.is_none();
        let request = timing.map_or_else(|| self.job.plan.seed_wait(0, 0), |t| t.seed_ms);
        let round = self.round;
        self.log(format!(
            "原生第 {round} 轮，模式 {}，Seed {:04X}，请求 {request} ms",
            self.job.plan.mode,
            self.job.plan.target_seed().value
        ));
        // 测量轮停在甜甜香气的确认前。此时按 HOME 重开，不确认技能。
        self.home_buffer(measure)?;
        let (cost, cover) = self.cover(measure, request)?;
        let f1 = clock::now();
        let f1_ms = f1.duration_since(cover).as_millis() as i32;
        self.hold("A", Hold::Until(f1 + Duration::from_millis(1000)))?;
        self.wait(500)?;
        self.tap("B", 2500)?;
        let wait = timing.map(|t| t.waits).unwrap_or(Waits {
            tv: 0,
            f2: 0,
            menu: false,
        });
        if wait.menu {
            self.menu("X", 0)?;
            self.tap("B", 500)?;
        }
        let variable = if self.job.plan.tv() {
            self.television(wait.tv)?
        } else {
            0
        };
        self.menu("X", 0)?;
        self.menu("DOWN", 1)?;
        self.tap("A", 1500)?;
        self.tap("A", 1000)?;
        self.tap("DOWN", 500)?;
        let f2_ms = clock::now().duration_since(f1).as_millis() as i32 - variable;
        if measure && self.job.plan.tv() {
            self.log(format!(
                "已确认电视首屏并返回地图，扣除 {variable} ms 电视等待"
            ));
        }
        if !measure {
            let target = clock::now() + Duration::from_millis(wait.f2 as u64 * 100 / 12);
            self.log(format!("甜甜香气推帧 {}，固定段实耗 {f2_ms} ms", wait.f2));
            self.wait_until(target)?;
            self.tap("A", 0)?;
        }
        Ok((Measurement { f1_ms, f2_ms }, cost))
    }

    fn shiny(&mut self, where_seen: &str) -> Result<(), String> {
        self.log(format!("原生校准在{where_seen}检测到闪光，保留现场"));
        if self.job.record {
            self.hold("CAPTURE", Hold::Pulse(1500))?;
        }
        Ok(())
    }

    fn capture(&mut self, previous_ms: Option<u64>) -> Result<Option<(u16, u64)>, String> {
        let encounter = clock::now();
        let released_ms = self.gateway.clock.now_ms();
        self.log("正在核对野生精灵与名称");
        let (battle, named_ms) = self
            .observe_timed("battle", 20000, |view| {
                self.job.reader.battle(view, || self.check())
            })?
            .ok_or("未能同时确认野生名称和精灵图，请检查当前画面")?;
        // FR-81：以完整名称和精灵同帧出现为可重复测量的时点，和同任务上一轮普通个体比较。
        // 录像尚不足以确定判闪阈值，差值仅用于复核，精灵图、时差和能力页仍各自判闪。
        let elapsed = named_ms.saturating_sub(released_ms);
        let delta = previous_ms
            .map(|ms| {
                format!(
                    "，比上轮普通遭遇 {:+} ms",
                    i128::from(elapsed) - i128::from(ms)
                )
            })
            .unwrap_or_default();
        self.log(format!("甜甜香气到野生名称出现 {elapsed} ms{delta}"));
        let id = match battle {
            Battle::Shiny(id) => {
                self.shiny(&format!("{} 精灵图", data::species_name(id)))?;
                return Ok(None);
            }
            Battle::Ordinary(id) => id,
        };
        self.log(format!(
            "精灵和名称一致，{}（{id}）",
            data::species_name(id)
        ));
        // 2.0 的时差判闪相对甜甜香气与确认键取样。先到达名称页时也要保留时差基准。
        self.wait_until(encounter + Duration::from_secs(10))?;
        self.tap("A", 3000)?;
        let ready_deadline = clock::now() + Duration::from_secs(15);
        let ready = self
            .observe("ready", 15000, |view| {
                if self.score(view, "抓捕就绪")? > 95 {
                    return Ok(Some(true));
                }
                if self.score(view, "时差检测")? > 95 {
                    return Ok(Some(false));
                }
                if self.score(view, "某一方死了")? > 95 || self.score(view, "野生逃跑")? > 95
                {
                    return Err("未捕获，战斗已结束，请确认球袋首位是大师球".into());
                }
                Ok(None)
            })?
            .ok_or("等待抓捕菜单超时")?;
        if !ready {
            self.shiny("战斗时差")?;
            return Ok(None);
        }
        let meta = self
            .gateway
            .frames
            .latest_meta(self.generation)
            .map_err(|e| e.to_string())?;
        let frame = match self.frame(meta.frame_seq, ready_deadline) {
            Ok(frame) => frame,
            Err(init::FreshFrameError::Deadline) => return Err("等待可解码的新画面超时".into()),
            Err(init::FreshFrameError::Failed(reason)) => return Err(reason),
        };
        let view = frame_image(&frame).map_err(|e| e.to_string())?;
        if self.score(view, "抓捕就绪")? <= 95 || self.score(view, "我方HP")? < 95 {
            return Err("请确认抓捕菜单和队首 HP".into());
        }
        self.log("确认普通遭遇，使用球袋第一位");
        for (key, delay) in [
            ("RIGHT", 500),
            ("UP", 500),
            ("A", 1500),
            ("RIGHT", 500),
            ("RIGHT", 500),
            ("A", 500),
            ("A", 0),
        ] {
            self.tap(key, delay)?;
        }
        let caught = self
            .observe("ball", 30000, |view| {
                if self.score(view, "抓获成功")? > 95 {
                    return Ok(Some(true));
                }
                for label in ["晃0下", "晃1下", "晃2下", "晃3下", "野生逃跑", "某一方死了"]
                {
                    if self.score(view, label)? > 95 {
                        return Ok(Some(false));
                    }
                }
                Ok(None)
            })?
            .ok_or("等待投球结果超时")?;
        if !caught {
            return Err("未捕获，请确认球袋首位是大师球，已保留当前画面".into());
        }
        self.log("抓获成功，等待返回地图");
        // 试捕后从收到的地图帧立即结束对话，避免固定连按把等待读档时间算入捕获。
        for _ in 0..22 {
            self.tap("B", 0)?;
            if self
                .observe("", 500, |frame| self.screen(frame, Screen::Map))?
                .is_some()
            {
                return Ok(Some((id, elapsed)));
            }
        }
        Err("捕获后未确认静止地图".into())
    }

    fn summary(&mut self, id: u16) -> Result<Option<Capture>, String> {
        self.log("已回到地图，正在读取捕获个体");
        self.menu("X", 1)?;
        for (key, delay) in [("A", 1500), ("UP", 500), ("UP", 500), ("A", 500), ("A", 0)] {
            self.tap(key, delay)?;
        }
        let header = self
            .observe("summary", 6500, |view| {
                let Some(header) = self.job.reader.header(view, id, || self.check())? else {
                    return Ok(None);
                };
                Ok(Some((self.score(view, "出闪")? < 85).then_some(header)))
            })?
            .ok_or("性格、等级或性别未能一致识别")?;
        let Some(header) = header else {
            self.shiny("能力页")?;
            return Ok(None);
        };
        self.log(format!(
            "{} 级，性格 {}，性别 {}",
            header.level,
            data::NATURES[header.nature as usize],
            ["公", "母", "无性别"][header.gender as usize]
        ));
        self.tap("RIGHT", 0)?;
        let stats = self
            .observe("stats", 5000, |view| {
                self.job.reader.stats(view, id, header, || self.check())
            })?
            .ok_or("六项能力未能完整识别，请检查能力页")?;
        self.log(format!("能力值 {stats:?}"));
        Ok(Some(Capture {
            species: id,
            gender: header.gender,
            level: header.level,
            nature: header.nature,
            stats,
        }))
    }

    // FRLG-01 / AUT.4：固定测量基准和方案只属于本次任务。用实际执行的行数和帧数
    // 还原每次试捕的落点。多解、遇闪或对齐时保留现场。无解按 SPEC-FRLG 处理。
    fn cycle(&mut self) -> Result<(), String> {
        // 测试用：以给定动作代替整轮识图，仍经过真实的发键保护、收尾关卡与归中。
        #[cfg(test)]
        if let Some(hook) = self.gateway.frlg.cycle_hook.lock().unwrap().take() {
            return hook(self);
        }
        let (measured, cost) = self.start(None)?;
        let measurement_shoulder = self.shoulder.take();
        let mut history = Tracker::new(&self.job.plan, measured, cost);
        let mut timing = history.timing()?;
        self.log(format!(
            "实测 F1 {} ms、F2 {} ms，指令开销 {cost} ms。正式轮 TV {}，F2 {}，菜单 {}",
            measured.f1_ms, measured.f2_ms, timing.waits.tv, timing.waits.f2, timing.waits.menu
        ));
        self.round = 1;
        let mut previous_ms = None;
        loop {
            let actual = self.start(Some(timing))?;
            let Some((id, encounter_ms)) = self.capture(previous_ms)? else {
                break;
            };
            let Some(read) = self.summary(id)? else {
                break;
            };
            let trial = Trial {
                read,
                baseline: (measured, cost),
                actual,
                encounter_ms,
                previous_ms,
            };
            let Some(next) =
                self.resolve(trial, timing, &mut history, measurement_shoulder.as_ref())?
            else {
                break;
            };
            previous_ms = Some(encounter_ms);
            if !self.job.mode.restart(self.round, next != timing) {
                break;
            }
            self.check()?;
            self.round += 1;
            if self.job.mode == Mode::Continuous {
                let out = self.output_dir();
                fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                super::prune_runs(&self.job.dir.join("rounds"), super::KEPT_RUNS, &out);
            }
            // AUT.3：写盘和反查期间画面可能切换。每次重开前重新取样核对六项能力。
            let header = reader::Header {
                level: read.level,
                nature: read.nature,
                gender: read.gender,
            };
            self.observe("", 2000, |view| {
                let stats = self
                    .job
                    .reader
                    .stats(view, read.species, header, || self.check())?;
                Ok((stats == Some(read.stats)).then_some(()))
            })?
            .ok_or("重开前未能重新确认本次捕获的能力页，已保留现场")?;
            let (rows, frames) = history.applied();
            self.log(format!(
                "第 {} 轮累计校正，Seed 索引 {rows:+}，消耗帧 {frames:+}",
                self.round
            ));
            timing = next;
        }
        Ok(())
    }

    // SPEC-FRLG：用已确认的六项能力反查并先保存现场，只有成功返回的时序可以进入重开复核。
    fn resolve(
        &mut self,
        trial: Trial,
        timing: Timing,
        history: &mut Tracker<'_>,
        measurement_shoulder: Option<&serde_json::Value>,
    ) -> Result<Option<Timing>, String> {
        let Trial {
            read,
            baseline: (measured, cost),
            actual: (actual, overhead),
            encounter_ms,
            previous_ms,
        } = trial;
        let plan = &self.job.plan;
        let start = clock::now();
        let mut windows = Vec::new();
        if let Some(trace) = &self.gate.trace {
            // 输入在反查前单独登记，即使个体值非法、计算中断也能复查读数。
            trace.event(json!({"ms":self.gateway.clock.now_ms(),"round": self.round,
                "search":{"species":read.species,"level":read.level,"gender":read.gender,
                "nature":read.nature,"stats":read.stats}}));
        }
        let hits = plan.search_with_windows(
            read,
            || self.check(),
            |rows, frames| {
                windows.push(json!({"rows":rows,"frames":frames}));
            },
        )?;
        let micros = clock::now().duration_since(start).as_micros();
        self.log(format!(
            "原生反查 {} 个候选，耗时 {micros} 微秒",
            hits.len()
        ));
        let status = self.job.mode.check_search(hits.len(), &mut self.misses);
        let mut candidates = Vec::new();
        for hit in &hits {
            let (seed, row, frames) = plan.offsets(hit).ok_or("反查超出启动表")?;
            self.log(format!(
                "反查 Seed {:04X} / {}，索引偏差 {row:+}，帧偏差 {frames:+}，IV {:?}",
                seed.value, hit.position.advances, hit.ivs
            ));
            candidates.push(json!({
                "seed": format!("{:04X}", seed.value),
                "advances": hit.position.advances,
                "method": hit.position.method,
                "rowDelta": row,
                "frameDelta": frames,
                "ivs": hit.ivs,
            }));
        }
        let (rows, frames) = history.applied();
        let is_verification = self.job.mode == Mode::Verify && self.round > 1;
        // 当前捕获已完成。即使设备预算容不下校正后的时序，也先保留本轮实测值。
        // SPEC-FRLG：空候选不进入校正历史，写完现场再报告错误或走相同的能力页复核。
        let estimate = if hits.is_empty() {
            status.map(|()| Some(timing))
        } else if is_verification {
            Ok(None)
        } else {
            history.observe(&hits, self.job.tsv)
        };
        let next = estimate
            .as_ref()
            .ok()
            .copied()
            .flatten()
            .filter(|new| *new != timing || self.job.mode == Mode::Continuous);
        if hits.is_empty() {
            self.log(format!(
                "第 {} 轮反查无解，连续 {} 轮",
                self.round, self.misses
            ));
        } else if hits
            .iter()
            .any(|h| frlg_rng::pokemon::shiny(h.pid, self.job.tsv) != 0)
        {
            self.log("按表里 ID 复算候选含闪光，保留现场");
        } else if hits.len() > 1 {
            self.log("候选有多解，保留全部帧位");
        } else if matches!(plan.offsets(&hits[0]), Some((_, 0, 0))) {
            if read.species == plan.target_species {
                self.log("Seed、消耗帧与目标物种一致，保留现场");
            } else {
                self.log("Seed 和消耗帧已对齐，实际物种与目标不同，保留现场");
            }
        } else if let Some(adjusted) = next {
            if adjusted == timing {
                self.log("本轮保留当前时序，继续采样");
            } else {
                self.log(format!(
                    "校正后预计等待 {} ms，TV {}，F2 {}，菜单 {}",
                    adjusted.seed_ms, adjusted.waits.tv, adjusted.waits.f2, adjusted.waits.menu
                ));
            }
        } else if !is_verification && estimate.is_ok() {
            self.log("实测偏差无需调整，保留现场");
        }
        self.check()?;
        let params = |t: Timing| {
            json!({
                "seedMs": t.seed_ms,
                "tv": t.waits.tv,
                "f2": t.waits.f2,
                "menu": t.waits.menu,
            })
        };
        let result = json!({
            "round": self.round,
            "appliedRows": rows,
            "appliedFrames": frames,
            "homeBufferMs": self.buffer_ms,
            "encounterNameMs":encounter_ms,
            "previousOrdinaryMs":previous_ms,
            "species": read.species,
            "level": read.level,
            "gender": read.gender,
            "nature": data::NATURES[read.nature as usize],
            "stats": read.stats,
            "overheadMs": cost,
            "f1Ms": measured.f1_ms,
            "f2Ms": measured.f2_ms,
            "candidates": candidates,
            "hitWindow": (!hits.is_empty()).then_some(windows.len()),
            "searchWindows": windows,
            "consecutiveMisses": self.misses,
            "shoulder": self.shoulder,
            "measurementShoulder": measurement_shoulder,
            "estimate": next.map(params),
            "estimateError": estimate.as_ref().err(),
            "executed": params(timing),
            "actualOverheadMs": overhead,
            "actualF1Ms": actual.f1_ms,
            "actualF2Ms": actual.f2_ms,
            "searchUs": micros,
        });
        if let Some(trace) = &self.gate.trace {
            trace.round(&result);
        }
        let (file, stage) = if is_verification {
            ("verification.json", "自动复测".to_owned())
        } else if self.round == 1 {
            ("result.json", "首轮校准".to_owned())
        } else {
            ("result.json", format!("第 {} 轮校准", self.round))
        };
        #[cfg(test)]
        super::sim::note(|| format!("结果 {file} {result}"));
        let bytes = serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?;
        ecs_assets::atomic_write_bytes(self.output_dir().join(file), &bytes)
            .map_err(|e| e.to_string())?;
        self.log(format!("{stage}完成，结果已写入 {file}"));
        estimate?;
        self.check()?;
        Ok(next)
    }
}

// FRLG-01：只有选择连续校准后，才会在第二轮之后或收集相邻帧票数时重开。
#[test]
fn repetition_requires_the_selected_policy() {
    for round in [1, 2, 3, 12, 40] {
        for changed in [false, true] {
            assert!(!Mode::Single.restart(round, changed));
            assert_eq!(Mode::Verify.restart(round, changed), round == 1 && changed);
            assert!(Mode::Continuous.restart(round, changed));
        }
    }
}

// FRLG-01：模拟选人后不同设备的命中窗口。既不能连按穿过系统菜单，
// 也不能因一次抖动抛弃本次已经测出的缓冲延迟。
#[test]
fn home_buffer_follows_device_window_and_reuses_confirmed_delay() {
    for limit in (100..=1300).step_by(25) {
        let found = (0..=20)
            .filter_map(|n| buffer_delay(None, n))
            .find(|&ms| ms <= limit);
        let expected = (limit >= 250).then_some((limit / 50 * 50).min(1200));
        assert_eq!(found, expected, "{limit} ms");
        if let Some(ms) = found {
            for n in 0..=2 {
                assert_eq!(buffer_delay(found, n), Some(ms))
            }
            assert_eq!(buffer_delay(found, 3), Some(ms - 50));
        }
    }
    assert_eq!(buffer_delay(Some(100), 3), None);
    assert_eq!(buffer_delay(Some(150), 3), Some(100));
    assert_eq!(buffer_delay(Some(150), 4), None);
    for locked in [None, Some(100), Some(1200)] {
        assert_eq!(buffer_delay(locked, 20), None);
    }
}

// H27：模拟从提交到实际写出的耗时。短按和主机录像都需要完整脉宽，
// 版权退场后的肩键则必须对齐同一松键时刻。
#[test]
fn serial_delay_preserves_pulses_and_absolute_edges() {
    use std::cell::Cell;
    struct Pad<'a> {
        clock: &'a Cell<Instant>,
        latency: Duration,
    }
    impl GamepadSink for Pad<'_> {
        fn apply(&mut self, _: &ScriptInput) -> Result<(), AdapterError> {
            self.clock.set(self.clock.get() + self.latency);
            Ok(())
        }
        fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
            Ok(())
        }
    }
    for ms in [0, 1, 16, 49, 50, 80, 100, 160] {
        for pulse in [50, 100, 1500] {
            let start = Instant::now();
            let now = Cell::new(start);
            let mut sink = Pad {
                clock: &now,
                latency: Duration::from_millis(ms),
            };
            let due = Hold::Pulse(pulse)
                .press("A", &mut sink, || now.get())
                .unwrap();
            assert_eq!(
                due.saturating_duration_since(now.get()),
                Duration::from_millis(pulse),
                "串口 {ms} ms"
            );
            let target = start + Duration::from_millis(Plan::RELEASE_MS as u64);
            let release = Hold::Until(target)
                .press("R", &mut sink, || now.get())
                .unwrap();
            assert_eq!(release, target);
        }
    }
}

// H25：构造「已经按完键、解码队列才交付旧画面」的采集卡。前 10 张即使
// 帧序号递增且跨过 100 ms 稳定条件，也只能由第 11 张及以后的采集作决定。
#[test]
fn delayed_frames_cannot_authorize_new_input() {
    use std::cell::Cell;
    use video_hub::{PixelFormat, PlaneLayout};
    struct Receipt;
    impl arbiter::Clock for Receipt {
        fn now_ms(&self) -> u64 {
            1000
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    options.clock = Some(Arc::new(Receipt));
    let gateway = CoreGateway::new(options).unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    let bytes = Arc::new(vec![0; 1920 * 1080]);
    let mut last = 0;
    for startup in [false, true] {
        let receipt = Cell::new(0u64);
        let publish = || {
            let captured = receipt.get();
            let seq = last + captured / 100 + 1;
            hub.publish(Arc::new(RawFrame {
                source_id: "回放".into(),
                frame_seq: seq,
                frame_id: seq,
                video_generation: generation,
                captured_at_ms: captured,
                width: 1920,
                height: 1080,
                pixel_format: PixelFormat::Gray8,
                planes: vec![PlaneLayout {
                    offset: 0,
                    stride: 1920,
                }],
                bytes: bytes.clone(),
            }))
            .unwrap();
            receipt.set(captured + 100);
            Ok(())
        };
        publish().unwrap();
        let token = arbiter::CancelSource::new().token();
        let gate = RunGate::new(&token, &publish);
        if startup {
            let decoder = StartupObserver::new(hub, gateway.clock.as_ref(), generation, &gate);
            assert!(decoder.observe_startup(Signal::Fade, 2000).unwrap());
            assert!(receipt.get() > 1100, "开场使用了松键前的暗转帧");
        } else {
            let run = Run {
                job: &blocked_launch(dir.path()),
                gateway: &gateway,
                generation,
                gate: &gate,
                video: &VideoWatch::default(),
                init: &init::unknown_screen_fixture(dir.path()),
                sink: &mut init::Offline,
                round: 0,
                buffer_ms: None,
                misses: 0,
                shoulder: None,
            };
            let seen = run
                .observe_timed("", 2000, |_| {
                    assert!(receipt.get() > 1100, "校准使用了松键前的画面");
                    Ok(Some(()))
                })
                .unwrap();
            let (_, first_ms) = seen.unwrap();
            assert!(first_ms > 1000 && first_ms + 100 < receipt.get());
        }
        last = hub.latest_meta(generation).unwrap().frame_seq;
    }
}

#[test]
fn delayed_good_frame_returns_none_then_a_later_map_window_can_match() {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use video_hub::{PixelFormat, PlaneLayout};

    let dir = tempfile::tempdir().unwrap();
    let gateway = CoreGateway::new(crate::GatewayOptions::new(
        dir.path(),
        dir.path().join("scripts"),
    ))
    .unwrap();
    let hub = gateway.frame_hub();
    let generation = hub.generation();
    let bytes = Arc::new(vec![0; 1920 * 1080]);
    let next_seq = Cell::new(1u64);
    let next_ms = Cell::new(video_hub::monotonic_ms() + 1000);
    let publish_next = || {
        let seq = next_seq.get();
        let captured_at_ms = next_ms.get();
        next_seq.set(seq + 1);
        next_ms.set(captured_at_ms + 100);
        hub.publish(Arc::new(RawFrame {
            source_id: "解码延迟回放".into(),
            frame_seq: seq,
            frame_id: seq,
            video_generation: generation,
            captured_at_ms,
            width: 1920,
            height: 1080,
            pixel_format: PixelFormat::Gray8,
            planes: vec![PlaneLayout {
                offset: 0,
                stride: 1920,
            }],
            bytes: bytes.clone(),
        }))
        .unwrap();
        Ok(())
    };
    // 初始帧：observe_timed 进入循环前会记住它的 seq 与 captured_at_ms。
    publish_next().unwrap();

    let cancel = arbiter::CancelSource::new();
    let token = cancel.token();
    // R.4：通过 RunGate 同步推进新帧，避免后台线程与 sleep(5ms) 竞争调度。
    let gate = RunGate::new(&token, &publish_next);
    let job = blocked_launch(dir.path());
    let init = init::unknown_screen_fixture(dir.path());
    let mut sink = init::Offline;
    let run = Run {
        job: &job,
        gateway: &gateway,
        generation,
        gate: &gate,
        video: &VideoWatch::default(),
        init: &init,
        sink: &mut sink,
        round: 0,
        buffer_ms: None,
        misses: 0,
        shoulder: None,
    };

    // SPEC-FRLG：抓获后地图确认允许连续多个窗口因物化越过期限而返回 Ok(None)，
    // 后续 B 窗口仍要继续等图。通过每实例 fresh_frame_hook 确认真正命中了 Deadline 分支。
    for window in 0..2 {
        let hook_fired = Arc::new(AtomicBool::new(false));
        let flag = hook_fired.clone();
        let budget_ms = 25u64;
        let overshoot = Instant::now() + Duration::from_millis(budget_ms + 25);
        *gateway.frlg.fresh_frame_hook.lock().unwrap() = Some(Box::new(move |_| {
            flag.store(true, Ordering::SeqCst);
            let now = Instant::now();
            if overshoot > now {
                std::thread::sleep(overshoot - now);
            }
        }));
        let read_calls = Cell::new(0usize);
        let result = run
            .observe_timed("", budget_ms, |_| {
                read_calls.set(read_calls.get() + 1);
                Ok(Some(()))
            })
            .unwrap();
        assert_eq!(
            result, None,
            "window {window} 应在 fresh_frame 期限耗尽后返回 None"
        );
        assert!(
            hook_fired.load(Ordering::SeqCst),
            "window {window} 必须真正进入 fresh_frame 并触发每实例钩子"
        );
        assert_eq!(
            read_calls.get(),
            0,
            "window {window} 越过期限的帧不得进入 read 识别回调"
        );
    }

    // 后续地图窗口无物化超时，RunGate 同步发布间隔 100 ms 的新帧，应立即命中返回 Some。
    assert!(
        run.observe_timed("", 500, |_| Ok(Some(())))
            .unwrap()
            .is_some()
    );
}

#[test]
fn fr76_only_consecutive_empty_searches_in_continuous_mode_can_restart() {
    // 穷举五轮内无解、唯一解、多解组合，含两次无解后有解再无解的原始反例。
    for mode in [Mode::Single, Mode::Verify, Mode::Continuous] {
        for mut code in 0..3_usize.pow(5) {
            let mut misses = 0;
            let mut streak = 0;
            for _ in 0..5 {
                let count = code % 3;
                code /= 3;
                streak = if count == 0 { streak + 1 } else { 0 };
                let result = mode.check_search(count, &mut misses);
                if count == 0 && (mode != Mode::Continuous || streak == 3) {
                    let error = result.unwrap_err();
                    if streak == 3 {
                        assert!(error.contains("连续三轮反查无解"));
                    }
                    break;
                }
                result.unwrap();
                assert_eq!(misses, streak);
            }
        }
    }
}

// FR-76 / FR-82：使用实录的三合一磁怪，改 1 点速度形成合法但全窗无解的读数。
// 从真实反查、历史、文件一路验证到重开决策。此处所有手柄操作都会触发断言。
#[test]
fn fr76_replay_empty_windows_preserves_timing_and_records_each_attempt() {
    struct NoInput;
    impl GamepadSink for NoInput {
        fn apply(&mut self, input: &ScriptInput) -> Result<(), AdapterError> {
            panic!("反查与停止阶段不得发键 {input:?}");
        }
        fn neutral_for_pause(&mut self) -> Result<(), AdapterError> {
            Ok(())
        }
    }
    for mode in [Mode::Single, Mode::Verify, Mode::Continuous] {
        let dir = tempfile::tempdir().unwrap();
        let gateway = CoreGateway::new(crate::GatewayOptions::new(
            dir.path(),
            dir.path().join("scripts"),
        ))
        .unwrap();
        let cancel = arbiter::CancelSource::new();
        let token = cancel.token();
        let gate = RunGate::new(&token, &|| Ok(()));
        let mut job = blocked_launch(dir.path());
        job.mode = mode;
        let mut run = Run {
            job: &job,
            gateway: &gateway,
            generation: gateway.frames.generation(),
            gate: &gate,
            video: &VideoWatch::default(),
            init: &init::unknown_screen_fixture(dir.path()),
            sink: &mut NoInput,
            round: 1,
            buffer_ms: Some(1200),
            misses: 0,
            shoulder: None,
        };
        let measured = Measurement {
            f1_ms: 3500,
            f2_ms: 10908,
        };
        let mut history = Tracker::new(&job.plan, measured, 49);
        let timing = history.timing().unwrap();
        let read = Capture {
            species: 82,
            nature: 8,
            gender: 2,
            level: 49,
            stats: [116, 63, 110, 113, 82, 83],
        };
        let trial = || Trial {
            read,
            baseline: (measured, 49),
            actual: (measured, 50),
            encounter_ms: 9900,
            previous_ms: None,
        };
        let measurement = run.record_shoulder(("L", true, 4338, 29771));
        for round in 1..=3 {
            run.round = round;
            fs::create_dir_all(run.output_dir()).unwrap();
            run.shoulder = Some(run.record_shoulder(("R", false, 3700, 29770)));
            let next = run.resolve(trial(), timing, &mut history, Some(&measurement));
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(run.output_dir().join("result.json")).unwrap())
                    .unwrap();
            assert_eq!(value["candidates"], json!([]));
            assert_eq!(value["stats"], json!(read.stats));
            assert_eq!(value["searchWindows"].as_array().unwrap().len(), 5);
            assert_eq!(value["hitWindow"], serde_json::Value::Null);
            assert_eq!(value["consecutiveMisses"], round);
            assert_eq!(value["measurementShoulder"]["observed"], true);
            assert_eq!(
                value["shoulder"],
                json!({"key":"R","observed":false,"downMs":3700,"upMs":29770})
            );
            assert_eq!(history.applied(), (0, 0));
            assert_eq!(history.timing().unwrap(), timing);
            if mode != Mode::Continuous || round == 3 {
                let error = next.unwrap_err();
                assert_eq!(value["estimateError"], error);
                assert_eq!(error.contains("连续三轮反查无解"), round == 3);
                break;
            }
            assert_eq!(next.unwrap(), Some(timing));
            assert_eq!(value["estimate"], value["executed"]);
        }
        token.cancel();
        assert!(run.start(Some(timing)).is_err());
    }
}

// Issue #10 P6：搬迁前的流程在虚拟时钟上逐条录下按键、归中、日志、截图和结果，作为搬迁后的对照。
#[test]
fn flow_matches_the_recorded_baseline() {
    use super::sim::{self, game};
    for case in game::cases() {
        let dir = tempfile::tempdir().unwrap();
        let mut options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
        options.clock = Some(Arc::new(sim::SimClock));
        let gateway = CoreGateway::new(options).unwrap();
        let mut summary = super::sample_summary();
        summary.game = "fr_nx2".into();
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let job = Calibration {
            plan: Plan::new(&summary, &Default::default()).unwrap(),
            reader: Reader::default(),
            record: case.record,
            debug: case.debug,
            dir: dir.path().to_owned(),
            tsv: case.tsv,
            mode: [Mode::Single, Mode::Verify, Mode::Continuous]
                .into_iter()
                .find(|mode| mode.name() == case.mode)
                .unwrap(),
        };
        let cancel = arbiter::CancelSource::new();
        let token = cancel.token();
        let guard = || Ok(());
        let mut gate = RunGate::new(&token, &guard);
        gate.trace = Some(super::diagnostics::Trace::default());
        sim::start(&gateway, &token, game::World::new(case.setup, 5000));
        let result = job.run_rounds(
            &gateway,
            gateway.frames.generation(),
            &gate,
            &VideoWatch::default(),
            &init::unknown_screen_fixture(dir.path()),
            &mut sim::Pad,
        );
        let mut world = sim::finish();
        world.note(match result {
            Ok(()) => "正常结束".into(),
            Err(e) => format!("{} {}", e.code, e.message),
        });
        let text = world
            .trace
            .iter()
            .map(|(ms, text)| format!("{ms} {text}\n"))
            .collect::<String>();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../frlg_automation/tests/fixtures/native_baseline/{}.txt",
            case.name
        ));
        if std::env::var_os("FRLG_RECORD_BASELINE").is_some() {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, &text).unwrap();
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), text, "{}", case.name);
    }
}
