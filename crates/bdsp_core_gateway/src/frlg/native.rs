//! FRLG-01：把 [`frlg_automation::flow`] 的流程接到采集总线、手柄端口、内置识图库和本次运行目录。
//! 与连续流程共用停止槽、设备租约、视频代、初始化、启动识别和反查。
pub(super) mod reader;

use super::{
    CoreGateway, FrlgRunHooks, GatewayError, PreparedPlan, RunGate, VideoWatch, clock, frame_image,
    images::Images,
    init,
    rounds::Rounds,
    sound::Sound,
    startup::{Signal, StartupObserver},
};
use ecs_runtime::{AdapterError, GamepadSink, ScriptInput, StickSide};
pub(super) use frlg_automation::flow::{Flow, Mode};
use frlg_automation::{
    console::Console,
    flow::{
        Battle, Event, Frame, Header, Job, Key, Listening, Port, Route, Startup, StatItems, Unread,
    },
    grass::Plan,
    initialization::{Screen, vision},
    map_reference::{LearnOutcome, LumaGrid},
    sound::WindowEvaluation,
};
use reader::Reader;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use video_hub::{FrameHub, RawFrame};
use vision_ops::pixel::ImageView;

#[cfg(test)]
pub(super) fn validate_images(images: &Images) -> Result<(), String> {
    reader::validate_images(images)
}

/// 一次运行冻结的方案、识图库和产物目录。
pub(crate) struct Calibration {
    job: Job,
    reader: Reader,
    dir: PathBuf,
    sound_device: Option<String>,
}

pub(super) struct Prepared {
    plan: Plan,
    reader: Reader,
    templates: init::Templates,
    tsv: u16,
    record: bool,
    debug: bool,
    sound_device: String,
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
    // #46：另一种主机的 HOME 图标只用于启动失败时提示选错了机型，不参与认页面。
    let icons = [Console::Switch, Console::Switch2].map(vision::home_label);
    let templates = vision::labels(plan.console())
        .chain(icons)
        .map(|key| Ok((key, images.template(key)?)))
        .collect::<Result<_, String>>()
        .map_err(invalid)?;
    let reader = Reader::load(&images, plan.route()).map_err(invalid)?;
    let tsv = (input.plan.request.tid ^ input.plan.request.sid) as u16;
    Ok(Prepared {
        plan,
        reader,
        templates,
        tsv,
        record: options.record_shiny_video,
        debug: options.debug_log_output == 1,
        sound_device: options.sound_device.clone(),
    })
}

// 利用合成彩条复现初始化交接后信号丢失，首个 HOME 应在实际发出前被拒。
#[cfg(test)]
pub(super) fn blocked_launch(dir: &Path) -> Calibration {
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    Calibration {
        job: Job {
            plan: Plan::new(&summary, &Default::default()).unwrap(),
            tsv: 0,
            mode: Mode::Single,
            record: false,
            debug: false,
        },
        reader: Reader::default(),
        dir: dir.to_owned(),
        sound_device: None,
    }
}

impl Prepared {
    /// 触发后是否有战斗。领取类没有，只靠能力页判闪。
    pub(super) fn in_battle(&self) -> bool {
        !self.plan.route().battle_species().is_empty()
    }

    /// 选了声音来源时，战斗是否听声音。
    pub(super) fn listens(&self) -> bool {
        self.plan.route().listens()
    }

    /// 方案对应的路线。
    pub(super) fn route(&self) -> &'static Route {
        self.plan.route()
    }

    /// 要听的录音设备。没有选，或目标不听声音时为 `None`。
    fn sound_device(&self) -> Option<&str> {
        let device = self.sound_device.trim();
        (self.listens() && !device.is_empty()).then_some(device)
    }

    pub(super) fn bind(self, dir: &Path, mode: Mode) -> (Calibration, FrlgRunHooks) {
        let sound_device = self.sound_device().map(str::to_owned);
        let init = init::Initialization::from_images(
            dir.to_owned(),
            self.plan.route().look(),
            self.plan.shortcut(),
            self.plan.mode,
            self.templates,
            self.debug,
        );
        let hooks = FrlgRunHooks {
            initialization: init,
        };
        (
            Calibration {
                job: Job {
                    plan: self.plan,
                    tsv: self.tsv,
                    mode,
                    record: self.record,
                    debug: self.debug,
                },
                reader: self.reader,
                dir: dir.to_owned(),
                sound_device,
            },
            hooks,
        )
    }
}

impl Calibration {
    /// 本次运行的轮次记录，编号取自 `run_id`。
    pub(super) fn rounds(&self, gateway: &CoreGateway, run_id: &str) -> Rounds {
        Rounds::new(run_id, &self.job.plan, gateway.frlg_dir())
    }

    /// 跑的是未经实机验证的路线，取自路线表。
    pub(super) fn unverified(&self) -> bool {
        self.job.plan.route().unverified
    }

    /// 写进按键记录、诊断和复现脚本开头的方案说明。
    fn described(&self) -> Value {
        let plan = &self.job.plan;
        let route = plan.route();
        let (category, location) = route.target.place();
        let mut plan = json!({
            "mode":self.job.mode.name(), "targetSpecies":plan.target_species, "seedMode":plan.mode,
            "targetSeed":format!("{:04X}", plan.target_seed().value), "advances":plan.target_advances(),
            "game":route.game, "location":location, "category":category,
        });
        // #104：可选字段，首轮检查就停下、没有结果文件时也看得出跑的是未验证路线。
        if route.unverified {
            plan["unverified"] = true.into();
        }
        plan
    }

    /// 这次运行会不会打开录音设备。
    pub(super) fn listening(&self) -> bool {
        self.sound_device.is_some()
    }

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
        gate.trace = Some(super::diagnostics::Trace::new(
            self.dir.clone(),
            self.described(),
        ));
        *gateway.frlg.recording.lock().unwrap() = Some((self.dir.clone(), 0));
        // 从首轮检查起就开始采集，到第一次触发时早已接通。
        gate.sound = self
            .sound_device
            .as_deref()
            .map(|device| Sound::open(gateway.audio.clone(), device));
        let mut pad = super::diagnostics::TracedPad {
            gateway,
            sink,
            trace: gate.trace.as_ref().unwrap(),
        };
        let map = init.run(gateway, generation, gate, video, &mut pad)?;
        self.run_rounds(gateway, generation, gate, video, (init, map), &mut pad)
    }

    // H24 / FR-40：取到失败的同时确定结果和截图，再执行可能阻塞的日志及磁盘写入。
    // 故障帧优先用 VideoWatch 锁定的原帧，避免在已关闭的运行闸门上二次读图。
    fn run_rounds(
        &self,
        gateway: &CoreGateway,
        generation: u64,
        gate: &RunGate<'_>,
        video: &VideoWatch,
        (init, map): (&init::Initialization, LearnOutcome),
        sink: &mut dyn GamepadSink,
    ) -> Result<(), AdapterError> {
        let mut device = Device {
            job: self,
            gateway,
            generation,
            gate,
            video,
            init,
            sink,
            round: 0,
            frame: None,
        };
        let mut flow = Flow::new(&mut device, &self.job, map);
        // 测试用：以给定动作代替整轮识图，仍经过真实的发键保护、收尾关卡与归中。
        #[cfg(test)]
        let hook = gateway.frlg.cycle_hook.lock().unwrap().take();
        #[cfg(test)]
        let result = match hook {
            Some(hook) => hook(&mut flow),
            None => flow.run(),
        };
        #[cfg(not(test))]
        let result = flow.run();
        let Err(mut message) = result else {
            // SPEC-FRLG：判出闪光就是最后的结论。之后按截图键、等分数时的停止或断流不能把它改写成停止或异常结束，
            // 否则玩家收不到出闪的通知。
            return if gate.outcome.shiny.get() {
                Ok(())
            } else {
                gate.pass()
            };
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
            && let Err(error) = device.save(&frame, "failure")
        {
            message.push_str(&format!("，校准现场保存失败，{error}"));
        }
        Err(AdapterError {
            code: "FRLG_CALIBRATION".into(),
            message,
        })
    }
}

// 流程的真实设备。图像观察都使用本次交接取得的设备，不另建采集会话。
struct Device<'a> {
    job: &'a Calibration,
    gateway: &'a CoreGateway,
    generation: u64,
    gate: &'a RunGate<'a>,
    video: &'a VideoWatch,
    init: &'a init::Initialization,
    sink: &'a mut dyn GamepadSink,
    round: u64,
    // 识图方法共用的当前帧。
    frame: Option<Arc<RawFrame>>,
}

impl Device<'_> {
    // 取序号不早于 seq 的可解码帧作为当前帧，超过期限返回 false。
    fn fetch(&mut self, seq: u64, until: Duration) -> Result<bool, String> {
        let frame = init::fresh_frame(self.gateway, self.generation, seq, self.gate, || {
            self.check().map_err(init::FreshFrameError::Failed)?;
            let left = until.saturating_sub(clock::uptime());
            if left.is_zero() {
                return Err(init::FreshFrameError::Deadline);
            }
            Ok(left.as_millis().max(1) as u64)
        });
        self.frame = match frame {
            Ok(frame) => Some(frame),
            Err(init::FreshFrameError::Deadline) => return Ok(false),
            Err(init::FreshFrameError::Failed(reason)) => return Err(reason),
        };
        Ok(true)
    }

    fn meta(&self) -> Result<video_hub::FrameMeta, String> {
        self.gateway
            .frames
            .latest_meta(self.generation)
            .map_err(|e| e.to_string())
    }

    fn current(&self) -> Result<&Arc<RawFrame>, String> {
        self.frame.as_ref().ok_or_else(|| "尚未取得画面".into())
    }

    fn view(&self) -> Result<ImageView<'_>, String> {
        frame_image(self.current()?).map_err(|e| e.to_string())
    }

    // 首轮与单次复测保留原文件名。连续运行按轮次独立保存，避免把未结束的
    // 捕获画面和上轮读数拼在一起。只清理本次新建的 rounds 下的旧轮次。
    fn output_dir(&self) -> PathBuf {
        if self.job.job.mode == Mode::Continuous && self.round > 1 {
            self.job.dir.join("rounds").join(self.round.to_string())
        } else {
            self.job.dir.clone()
        }
    }

    fn verifying(&self) -> bool {
        self.job.job.mode == Mode::Verify && self.round > 1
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
        let prefix = if self.verifying() { "verify-" } else { "" };
        let saved = fs::write(self.output_dir().join(format!("{prefix}{name}.png")), &png);
        if name == "failure"
            && let Some(trace) = &self.gate.trace
        {
            trace.failure_png.replace(Some(png));
        }
        saved.map_err(|e| e.to_string())
    }
}

impl Port for Device<'_> {
    fn now(&self) -> Duration {
        clock::uptime()
    }

    fn check(&self) -> Result<(), String> {
        self.gate.pass().map_err(|e| e.message)
    }

    fn down(&mut self, key: Key) -> Result<(), String> {
        self.sink
            .apply(&ScriptInput::Button {
                key: key.to_string(),
                pressed: true,
            })
            .map_err(|e| e.message)
    }

    fn up(&mut self, key: Key) -> Result<(), String> {
        self.sink
            .apply(&ScriptInput::Button {
                key: key.to_string(),
                pressed: false,
            })
            .map_err(|e| e.message)
    }

    fn tilt(&mut self, y: u8) -> Result<(), String> {
        self.sink
            .apply(&ScriptInput::Stick {
                side: StickSide::Left,
                x: 128,
                y,
            })
            .map_err(|e| e.message)
    }

    // SPEC-LOCK：归中失败立即登记为本次运行的故障，不能被正常的停止覆盖。
    fn neutral(&mut self) -> Result<(), String> {
        self.sink.neutral_for_pause().map_err(|error| {
            let reason = format!("归中失败：{}", error.message);
            self.video.0.get_or_init(|| super::InitFailure {
                reason: reason.clone(),
                frame: None,
                scores: String::new(),
            });
            reason
        })
    }

    fn wait_until(&mut self, at: Duration) -> Result<(), String> {
        loop {
            self.check()?;
            let remaining = at.saturating_sub(clock::uptime());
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

    fn floor(&self) -> Result<Frame, String> {
        let meta = self.meta()?;
        Ok(Frame {
            seq: meta.frame_seq,
            captured_ms: super::startup::observation_floor(meta, self.gateway.clock.as_ref()),
        })
    }

    fn next_frame(&mut self, after: Frame, until: Duration) -> Result<Option<Frame>, String> {
        let gateway = self.gateway;
        let wake = gateway.frames.frame_wake().ok_or("采集源没有新帧通知")?;
        loop {
            self.check()?;
            let now = clock::uptime();
            if now >= until {
                return Ok(None);
            }
            let version = wake.version();
            let meta = self.meta()?;
            if meta.frame_seq <= after.seq || meta.captured_at_ms <= after.captured_ms {
                clock::wait_frame(
                    wake,
                    version,
                    (until - now).min(Duration::from_millis(16)),
                    self.gate.cancel,
                );
                continue;
            }
            if !self.fetch(meta.frame_seq, until)? {
                return Ok(None);
            }
            let frame = self.current()?;
            let next = Frame {
                seq: frame.frame_seq,
                captured_ms: frame.captured_at_ms,
            };
            // 解码失败时总线可能退回旧像素，按实际取到的帧再核对一次。
            if next.seq <= after.seq || next.captured_ms <= after.captured_ms {
                continue;
            }
            if self.gate.trace.is_some() {
                self.job.reader.begin_scores();
            }
            return Ok(Some(next));
        }
    }

    fn current_frame(&mut self, until: Duration) -> Result<Option<Frame>, String> {
        let seq = self.meta()?.frame_seq;
        if !self.fetch(seq, until)? {
            return Ok(None);
        }
        let frame = self.current()?;
        Ok(Some(Frame {
            seq: frame.frame_seq,
            captured_ms: frame.captured_at_ms,
        }))
    }

    fn screen(&self) -> Result<Screen, String> {
        self.init.screen(self.view()?, || self.check())
    }

    fn luma(&self) -> Result<LumaGrid, String> {
        init::luma(self.view()?)
    }

    fn teachy_tv(&self) -> Result<bool, String> {
        #[cfg(test)]
        if let Some(shown) = super::sim::tv() {
            return Ok(shown);
        }
        let gray = init::thumbnail(self.view()?)?;
        Ok(vision::tv_screen(gray.bytes()) == Screen::TeachyTv)
    }

    fn score(&self, label: &str) -> Result<i32, String> {
        self.job.reader.score(self.view()?, label, || self.check())
    }

    fn knows(&self, label: &str) -> bool {
        self.job.reader.knows(label)
    }

    fn battle(&self) -> Result<Option<Battle>, String> {
        self.job.reader.battle(self.view()?, || self.check())
    }

    fn header(&self, species: u16) -> Result<Option<Header>, String> {
        self.job
            .reader
            .header(self.view()?, species, || self.check())
    }

    fn stats(&self, species: u16, header: Header) -> Result<Result<[u16; 6], Unread>, String> {
        self.job
            .reader
            .stats(self.view()?, species, header, || self.check())
    }

    fn stat_items(&self) -> Result<Option<StatItems>, String> {
        self.job.reader.items(self.view()?, || self.check())
    }

    fn startup(&mut self, signal: Startup, within: Duration) -> Result<bool, String> {
        let signal = match signal {
            Startup::Copyright => Signal::Copyright,
            Startup::Title => Signal::Title,
        };
        StartupObserver::new(
            self.gateway.frames.as_ref(),
            self.gateway.clock.as_ref(),
            self.generation,
            self.gate,
        )
        .observe_startup(signal, within.as_millis() as u64)
        .map_err(|e| e.message)
    }

    fn listen(&mut self, from: Duration, until: Duration) -> bool {
        let Some(sound) = &self.gate.sound else {
            return false;
        };
        sound.listen(from, until);
        true
    }

    fn heard(&mut self) -> Listening {
        match &self.gate.sound {
            Some(sound) => sound.heard(),
            None => Listening::Done(WindowEvaluation::unclear("没有选声音来源")),
        }
    }

    fn sound_lost(&mut self) -> bool {
        self.gate.sound.as_ref().is_none_or(Sound::lost)
    }

    fn launch(&mut self, from_map: Option<&LearnOutcome>) -> Result<(), String> {
        self.init.launch(
            self.gateway,
            self.generation,
            self.gate,
            self.video,
            self.sink,
            from_map,
        )
    }

    fn enter_round(&mut self, round: u64) -> Result<(), String> {
        self.round = round;
        self.gate.outcome.settled.set(false);
        self.gate.enter_record(round);
        // SPEC-FRLG：每轮的按键单独存盘。此时还没有发出下一轮的 HOME，写盘不占用定 Seed 的时间。
        self.gate.next_round(self.gateway, round, self.output_dir());
        if self.job.job.mode == Mode::Continuous && round > 1 {
            let out = self.output_dir();
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            super::prune_runs(&self.job.dir.join("rounds"), super::KEPT_RUNS, &out);
        }
        Ok(())
    }

    fn save_frame(&mut self, name: &str) -> Result<(), String> {
        self.save(self.current()?, name)
    }

    fn store_round(&mut self, result: &Value) -> Result<&'static str, String> {
        if let Some(trace) = &self.gate.trace {
            trace.round(result);
        }
        self.gate.record_result(result);
        self.gate.outcome.settled.set(true);
        let file = if self.verifying() {
            "verification.json"
        } else {
            "result.json"
        };
        #[cfg(test)]
        super::sim::note(|| format!("结果 {file} {result}"));
        let bytes = serde_json::to_vec_pretty(result).map_err(|e| e.to_string())?;
        let path = self.output_dir().join(file);
        ecs_assets::atomic_write_bytes(&path, &bytes).map_err(|e| e.to_string())?;
        self.gate.record_file(&path);
        Ok(file)
    }

    fn log(&mut self, event: Event<'_>) {
        let ms = self.gateway.clock.now_ms();
        self.gate.note_round(self.gateway, event);
        match event {
            Event::State(text) | Event::Shiny(text) => {
                if matches!(event, Event::Shiny(_)) {
                    self.gate.outcome.conclude(text);
                } else {
                    self.gate.outcome.note(text);
                }
                if let Some(trace) = &self.gate.trace {
                    trace.event(json!({"ms":ms,"round":self.round,"state":text}));
                }
                init::log(self.gateway, text.to_owned());
            }
            Event::Warning(text) => self.gateway.publish_frlg_warning(text.to_owned()),
            Event::Seen {
                stage,
                frame,
                matched,
            } => {
                if let Some(trace) = &self.gate.trace {
                    if let Some(raw) = &self.frame {
                        trace.frame(raw);
                    }
                    trace.event(
                        json!({"ms":ms,"seq":frame.seq,"capturedMs":frame.captured_ms,
                        "stage":stage,"matched":matched,"scores":self.job.reader.take_scores()}),
                    );
                }
            }
            Event::Timing(timing) => {
                if let Some(trace) = &self.gate.trace {
                    trace.keys.timing(timing);
                }
            }
            // 不记作停机说明：画面判出闪光之后才写分数时，不能盖掉“检测到闪光”。
            Event::Sound(result) => {
                if let Some(trace) = &self.gate.trace {
                    trace.event(json!({"ms":ms,"round":self.round,"sound":result.to_json()}));
                }
                init::log(self.gateway, result.describe());
            }
            Event::Search(read) => {
                if let Some(trace) = &self.gate.trace {
                    trace.event(json!({"ms":ms,"round":self.round,"search":read}));
                }
            }
            // 只供轮次记录，上面已经转交。
            Event::Lag(_) | Event::Heard => {}
        }
    }
}

// 用真实的总线、手柄和文件写入跑完一个虚拟场景，返回含结束原因的逐条记录。
#[cfg(test)]
fn play(dir: &Path, case: super::sim::game::Case) -> super::sim::game::World {
    play_until(dir, case, Interrupt::None)
}

/// 虚拟场景中途怎样被打断。
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(super) enum Interrupt {
    None,
    /// 到该毫秒时按停止。
    Stop(u64),
    /// 从该毫秒起视频断开。
    Lose(u64),
    /// 从该毫秒起伊机控断开：令牌随之取消，归中也写不出去。
    Unplug(u64),
    /// 从该毫秒起运行令牌被取消，例如关窗。
    Cancel(u64),
    /// 首轮结果写完后画面离开能力页，重开前的复核因此失败。
    LeavePage,
}

/// 同 [`play`]，按 `interrupt` 打断。结束后总是归档一份诊断。
#[cfg(test)]
pub(super) fn play_until(
    dir: &Path,
    case: super::sim::game::Case,
    interrupt: Interrupt,
) -> super::sim::game::World {
    play_target(dir, case, interrupt, |_| {})
}

/// 同 [`blocked_launch`]，但选了录音设备。
#[cfg(test)]
pub(super) fn listening_launch(dir: &Path, device: &str) -> Calibration {
    Calibration {
        sound_device: Some(device.into()),
        ..blocked_launch(dir)
    }
}

/// 同 [`blocked_launch`]，但判出闪光后长按截图键录像。
#[cfg(test)]
pub(super) fn recording_launch(dir: &Path) -> Calibration {
    let mut launch = blocked_launch(dir);
    launch.job.record = true;
    launch
}

// 同 play_until，`target` 可把方案换成别的目标，默认是华蓝洞窟草丛的大嘴蝠。
#[cfg(test)]
fn play_target(
    dir: &Path,
    case: super::sim::game::Case,
    interrupt: Interrupt,
    target: impl FnOnce(&mut super::PlanSummary),
) -> super::sim::game::World {
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    target(&mut summary);
    let plan = Plan::new(&summary, &Default::default()).unwrap();
    play_plan(dir, case, plan, interrupt)
}

// 同 play_target，方案由调用方给出，用来跑还不能运行的路线。
#[cfg(test)]
fn play_plan(
    dir: &Path,
    case: super::sim::game::Case,
    plan: Plan,
    interrupt: Interrupt,
) -> super::sim::game::World {
    play_heard(dir, case, plan, interrupt, None)
}

// 同 play_plan，另给出选定的声音来源。
#[cfg(test)]
fn play_heard(
    dir: &Path,
    case: super::sim::game::Case,
    plan: Plan,
    interrupt: Interrupt,
    sound: Option<Sound>,
) -> super::sim::game::World {
    play_on(&offline(dir), dir, case, plan, interrupt, sound)
}

/// 用虚拟时钟的网关，供 [`play_on`] 使用。
#[cfg(test)]
pub(super) fn offline(dir: &Path) -> CoreGateway {
    let mut options = crate::GatewayOptions::new(dir, dir.join("scripts"));
    options.clock = Some(Arc::new(super::sim::SimClock));
    CoreGateway::new(options).unwrap()
}

/// 同 play_heard，网关由调用方给出，结束后可以查询轮次记录。运行编号固定为 `1`。
#[cfg(test)]
pub(super) fn play_on(
    gateway: &CoreGateway,
    dir: &Path,
    case: super::sim::game::Case,
    plan: Plan,
    interrupt: Interrupt,
    sound: Option<Sound>,
) -> super::sim::game::World {
    use super::sim::{self, game};
    let job = Calibration {
        reader: Reader::default(),
        dir: dir.to_owned(),
        sound_device: None,
        job: Job {
            plan,
            record: case.record,
            debug: case.debug,
            tsv: case.tsv,
            mode: [Mode::Single, Mode::Verify, Mode::Continuous]
                .into_iter()
                .find(|mode| mode.name() == case.mode)
                .unwrap(),
        },
    };
    let cancel = arbiter::CancelSource::new();
    let token = cancel.token();
    let lost = match interrupt {
        Interrupt::Lose(at) => at,
        _ => u64::MAX,
    };
    let gone = match interrupt {
        Interrupt::Unplug(at) => Some(at),
        _ => None,
    };
    let reached = |at: u64| clock::uptime() >= Duration::from_millis(at);
    let guard = || {
        if gone.is_some_and(reached) {
            let _ = token.cancel();
            return Err(AdapterError {
                code: "CONTROLLER_LOST".into(),
                message: "伊机控连接已变化".into(),
            });
        }
        if matches!(interrupt, Interrupt::Cancel(at) if reached(at)) {
            let _ = token.cancel();
        }
        if !reached(lost) {
            return Ok(());
        }
        Err(AdapterError {
            code: "VIDEO_UNAVAILABLE".into(),
            message: "视频已断开或换源".into(),
        })
    };
    let mut gate = RunGate::new(&token, &guard);
    gate.sound = sound;
    gate.rounds = Some(job.rounds(gateway, "1"));
    let route = job.job.plan.route();
    gate.trace = Some(super::diagnostics::Trace::new(
        dir.to_owned(),
        job.described(),
    ));
    let mut sink = sim::Pad { failing: 0, gone };
    let mut pad = super::diagnostics::TracedPad {
        gateway,
        sink: &mut sink,
        trace: gate.trace.as_ref().unwrap(),
    };
    let mut world = game::World::new(case.setup, 5000);
    if let Interrupt::Stop(at) = interrupt {
        world.stop_at = Some(at);
    }
    sim::start(gateway, &token, world);
    if matches!(interrupt, Interrupt::LeavePage) {
        sim::leave_page_after_result();
    }
    let mut init = init::unknown_screen_fixture(dir);
    init.look = route.look();
    let result = job.run_rounds(
        gateway,
        gateway.frames.generation(),
        &gate,
        &VideoWatch::default(),
        (&init, game::learned()),
        &mut pad,
    );
    let failure = result.as_ref().err().filter(|e| e.code != "SCRIPT_STOPPED");
    let failure = failure.map(|e| e.message.as_str());
    gate.close_round(gateway, failure, result.is_ok(), Ok(()));
    gate.archive_failure(gateway, failure.unwrap_or_default());
    let mut world = sim::finish();
    world.note(match result {
        Ok(()) => "正常结束".into(),
        Err(e) => format!("{} {}", e.code, e.message),
    });
    world
}

#[cfg(test)]
mod tests;
