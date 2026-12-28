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
    // R.4：新帧由 RunGate 逐次发布，两段观察的 2 秒期限不受机器快慢影响。
    let _clock = super::sim::WaitClock::start();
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
            let job = blocked_launch(dir.path());
            let mut device = Device {
                job: &job,
                gateway: &gateway,
                generation,
                gate: &gate,
                video: &VideoWatch::default(),
                init: &init::unknown_screen_fixture(dir.path()),
                sink: &mut init::Offline,
                round: 0,
                frame: None,
            };
            let seen = Flow::new(&mut device, &job.job, super::sim::game::learned())
                .observe("", 2000, |_| {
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

// SPEC-FRLG / AUT.3：读完元数据到取像素之间可能换帧。换来的帧序号更新、采集时刻却早于起始帧时，
// 拍到的仍是松键前的画面，不能据此授权下一键，要等到真正更晚采集的帧。
#[test]
fn a_frame_swapped_in_before_decoding_is_checked_again() {
    use std::cell::Cell;
    use video_hub::{PixelFormat, PlaneLayout};
    let dir = tempfile::tempdir().unwrap();
    let options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
    let gateway = CoreGateway::new(options).unwrap();
    let hub = gateway.frames.as_ref();
    let generation = hub.generation();
    let bytes = Arc::new(vec![0; 1920 * 1080]);
    let publish = |seq, captured_at_ms| {
        hub.publish(Arc::new(RawFrame {
            source_id: "回放".into(),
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
    };
    publish(2, 1100);
    let checks = Cell::new(0);
    let guard = || {
        checks.set(checks.get() + 1);
        match checks.get() {
            // 第 1 次核对在读元数据之前，第 2 次在取像素之前。
            2 => publish(3, 900),
            // 第 3 次核对时像素已经取到，此后才有更晚采集的帧。
            3 => publish(4, 1200),
            _ => {}
        }
        Ok(())
    };
    let token = arbiter::CancelSource::new().token();
    let job = blocked_launch(dir.path());
    let mut device = Device {
        job: &job,
        gateway: &gateway,
        generation,
        gate: &RunGate::new(&token, &guard),
        video: &VideoWatch::default(),
        init: &init::unknown_screen_fixture(dir.path()),
        sink: &mut init::Offline,
        round: 0,
        frame: None,
    };
    let after = Frame {
        seq: 1,
        captured_ms: 1000,
    };
    let until = clock::uptime() + Duration::from_secs(60);
    let next = device.next_frame(after, until).unwrap().unwrap();
    assert_eq!((next.seq, next.captured_ms), (4, 1200));
}

#[test]
fn delayed_good_frame_returns_none_then_a_later_map_window_can_match() {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;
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
    // 初始帧：observe 进入循环前会记住它的 seq 与 captured_at_ms。
    publish_next().unwrap();

    let cancel = arbiter::CancelSource::new();
    let token = cancel.token();
    // R.4：通过 RunGate 同步推进新帧，避免后台线程与 sleep(5ms) 竞争调度。
    let gate = RunGate::new(&token, &publish_next);
    let job = blocked_launch(dir.path());
    let init = init::unknown_screen_fixture(dir.path());
    let mut sink = init::Offline;
    let mut device = Device {
        job: &job,
        gateway: &gateway,
        generation,
        gate: &gate,
        video: &VideoWatch::default(),
        init: &init,
        sink: &mut sink,
        round: 0,
        frame: None,
    };
    let mut flow = Flow::new(&mut device, &job.job, super::sim::game::learned());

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
        let result = flow
            .observe("", budget_ms, |_| {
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
    assert!(flow.observe("", 500, |_| Ok(Some(()))).unwrap().is_some());
}

// SPEC-FRLG / SPEC-LOCK：归中失败时手柄可能仍按着。即使玩家同时按了停止、收尾的归中又成功了，
// 也要按设备故障上报，并且不能再按下一个键。
#[test]
fn a_failed_release_is_reported_even_when_stopped() {
    use super::sim::{self, game};
    for stop in [None, Some(5020)] {
        let dir = tempfile::tempdir().unwrap();
        let mut options = crate::GatewayOptions::new(dir.path(), dir.path().join("scripts"));
        options.clock = Some(Arc::new(sim::SimClock));
        let gateway = CoreGateway::new(options).unwrap();
        *gateway.frlg.cycle_hook.lock().unwrap() = Some(Box::new(|flow| {
            flow.tap(Key::A, 0)?;
            flow.tap(Key::B, 0)
        }));
        let job = blocked_launch(dir.path());
        let cancel = arbiter::CancelSource::new();
        let token = cancel.token();
        let guard = || Ok(());
        let gate = RunGate::new(&token, &guard);
        let setup = game::cases().remove(0).setup;
        let mut world = game::World::new(setup, 5000);
        world.stop_at = stop;
        sim::start(&gateway, &token, world);
        let video = VideoWatch::default();
        let result = job.run_rounds(
            &gateway,
            gateway.frames.generation(),
            &gate,
            &video,
            (&init::unknown_screen_fixture(dir.path()), game::learned()),
            &mut sim::Pad {
                failing: 1,
                gone: None,
            },
        );
        let world = sim::finish();
        let error = result.unwrap_err();
        assert_eq!(
            error.code, "FRLG_CALIBRATION",
            "{stop:?}：{}",
            error.message
        );
        assert!(error.message.contains("归中失败"), "{}", error.message);
        assert!(video.0.get().is_some(), "{stop:?}");
        let downs = world
            .trace
            .iter()
            .filter(|(_, text)| text.starts_with("按下"));
        assert_eq!(downs.count(), 1, "{stop:?}");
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

// Issue #10 P6：真实网关接虚拟游戏，按键、归中、日志、截图和结果逐条、逐毫秒与基线一致。
// 基线来自流程迁入 frlg_automation 之前的实现，不能用现有流程重新生成。
#[test]
fn flow_matches_the_recorded_baseline() {
    use super::sim::game;
    for case in game::cases() {
        let dir = tempfile::tempdir().unwrap();
        let (name, mode) = (case.name, case.mode);
        let world = play(dir.path(), case);
        let text = world
            .trace
            .iter()
            .map(|(ms, text)| format!("{ms} {text}\n"))
            .collect::<String>();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../frlg_automation/tests/fixtures/native_baseline/{}.txt",
            name
        ));
        assert_eq!(fs::read_to_string(&file).unwrap(), text, "{}", name);
        // 每轮结果要落在该轮自己的目录，内容与记录一致。连续校准从第 2 轮起分目录。
        let results = world
            .trace
            .iter()
            .filter_map(|(_, text)| text.strip_prefix("结果 "));
        for (index, row) in results.enumerate() {
            let (name, value) = row.split_once(' ').unwrap();
            let folder = match index {
                1.. if mode == "连续校准" => format!("rounds/{}", index + 1),
                _ => String::new(),
            };
            let saved = fs::read(dir.path().join(folder).join(name)).unwrap();
            let saved: Value = serde_json::from_slice(&saved).unwrap();
            assert_eq!(saved, serde_json::from_str::<Value>(value).unwrap());
        }
    }
}

// SPEC-FRLG：连续三轮无解要留存三轮的读数。中间夹着任意多次没咬钩的作废，也不能把它们挤掉，
// 作废的轮次本身不建目录、不写结果。
#[test]
fn voided_rounds_never_push_out_the_recorded_ones() {
    use super::sim::game::{self, Bite};
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::cases()
        .into_iter()
        .find(|case| case.name == "three_misses")
        .unwrap();
    let route = frlg_automation::flow::ROUTES
        .iter()
        .find(|route| route.target.place() == ("SuperRod", Some("Cerulean Cave 1F")))
        .unwrap();
    // 等级和能力都合法、但各层窗口里都没有的一只，流程因此反查无解。
    let area = frlg_rng::data::encounter("Cerulean Cave 1F", "SuperRod", "fr_nx2").unwrap();
    let slot = area.slots.iter().max_by_key(|slot| slot.max_level).unwrap();
    let base = frlg_rng::data::personal(slot.species, Some("fr_nx2")).stats;
    let mon = &mut case.setup.encounters[0];
    (mon.species, mon.level, mon.nature, mon.gender) = (slot.species, slot.max_level, 0, 0);
    mon.stats = std::array::from_fn(|i| {
        frlg_rng::stats::stat_value(i, base[i], 31, 0, slot.max_level, Some(0))
    });
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    summary.category = "SuperRod".into();
    summary.species_id = slot.species;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let void = [Bite::Nothing(6000), Bite::Never];
    case.setup.bites = vec![Bite::Hooked(6000)];
    for _ in 0..3 {
        case.setup.bites.extend(void.repeat(4));
        case.setup.bites.push(Bite::Hooked(6000));
    }
    let plan = Plan::for_route(route, &summary).unwrap();
    // 认不出咬钩时会一直作废，到这一刻强行停止，用例才会失败而不是卡住。
    let world = play_plan(dir.path(), case, plan, Interrupt::Stop(20_000_000));
    let (_, end) = world.trace.last().unwrap();
    assert!(end.contains("连续三轮反查无解"), "{end}");
    let voids = world
        .trace
        .iter()
        .filter(|(_, text)| text.contains("轮作废，"));
    assert_eq!(voids.count(), 24);
    for (round, folder) in [(1, ""), (2, "rounds/2"), (3, "rounds/3")] {
        let saved = fs::read(dir.path().join(folder).join("result.json")).unwrap();
        let saved: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(
            (&saved["round"], &saved["consecutiveMisses"]),
            (&json!(round), &json!(round))
        );
        // 每次重来都重新记录按键，导出的一轮只有最后一次抛竿，不含前面作废的 8 次。
        let keys = dir.path().join(folder).join(format!("keys-{round}.json"));
        let keys: Value = serde_json::from_slice(&fs::read(keys).unwrap()).unwrap();
        let count = |key: &str| {
            let rows = keys["keys"].as_array().unwrap().iter();
            rows.filter(|row| row["key"] == key && row["pressed"] == true)
                .count()
        };
        assert_eq!(count("Y"), 1, "{round}");
        assert_eq!(keys["result"]["round"], round);
        assert!(keys["timing"].is_object());
        // 导出的脚本据此写明从哪个画面开始。
        assert_eq!(keys["retried"], true);
    }
    assert_eq!(fs::read_dir(dir.path().join("rounds")).unwrap().count(), 2);
}

// #39：领取类整条流程经过真实网关。普通个体照常写结果，出闪后不按截图键，没领到时不反查。
#[test]
fn a_gift_runs_through_the_gateway() {
    use super::sim::game::{self, Encounter, Ending, Talk};
    let eevee = Encounter {
        species: 133,
        nature: 0,
        gender: 0,
        level: 25,
        // 六项个体值都是 15 的伊布，25 级，性格无修正。
        stats: [66, 36, 33, 31, 41, 36],
        ending: Ending::Caught,
        grown: &[],
    };
    for (shiny, refused) in [(false, false), (true, false), (false, true)] {
        let mut case = game::cases().remove(0);
        case.record = true;
        case.setup.summary_cursor = 0;
        case.setup.encounters = vec![Encounter {
            ending: if shiny {
                Ending::SummaryShiny
            } else {
                Ending::Caught
            },
            ..eevee
        }];
        case.setup.talk = Some(Talk {
            keys: vec!["A".into(), "B".into()],
            trigger: 0,
            last: Encounter { level: 26, ..eevee },
            refused,
        });
        let dir = tempfile::tempdir().unwrap();
        let world = play_target(dir.path(), case, Interrupt::None, |plan| {
            plan.method = "Static 1".into();
            plan.category = "Gift".into();
            plan.location = String::new();
            plan.species_id = 133;
        });
        let count = |text: &str| {
            let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
            rows.count()
        };
        assert_eq!(count("按下 CAPTURE"), 0);
        assert_eq!(count("在能力页检测到闪光"), usize::from(shiny));
        // 停机原因在日志和结束原因里各有一次。
        assert_eq!(count("请确认已领到宝可梦") > 0, refused);
        let ordinary = !shiny && !refused;
        // 只有普通个体翻到能力页并写结果。
        assert_eq!(count("按下 RIGHT"), usize::from(ordinary));
        assert_eq!(dir.path().join("result.json").exists(), ordinary);
        if ordinary {
            let saved = fs::read(dir.path().join("result.json")).unwrap();
            let saved: Value = serde_json::from_slice(&saved).unwrap();
            assert_eq!(
                (&saved["species"], &saved["level"]),
                (&json!(133), &json!(25))
            );
            assert_eq!(saved["encounterNameMs"], Value::Null);
        }
    }
}

// Issue #44：走路和骑车经过真实网关。同时按着的键、单独松开和摇杆都要送到手柄并记进复现脚本，
// 途中停止后全部归中。
#[test]
fn walking_and_riding_run_through_the_gateway() {
    use super::sim::game::{self, Beast, Encounter, Ending, Scene, Trip};
    use frlg_automation::flow::ROUTES;
    // 第一次走完，第二次停在再次遇到之前，那时正按着方向键。
    let mut walking = None;
    for (species, category, halt) in [
        (243, "Roaming", false),
        (243, "Roaming", true),
        (175, "Gift", false),
    ] {
        let stop = walking.filter(|_| halt);
        let mut case = game::egg_case();
        let mut summary = super::sample_summary();
        summary.game = "fr_nx2".into();
        summary.method = "Static 1".into();
        summary.category = category.into();
        summary.location = String::new();
        summary.species_id = species;
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        if species == 243 {
            // 只走到再次遇到为止，用不到能力值。
            let fled = Encounter {
                species,
                level: 50,
                gender: 2,
                ending: Ending::Fled,
                ..case.setup.encounters[0]
            };
            let ending = Ending::SpriteShiny;
            case.setup.encounters = vec![fled, Encounter { ending, ..fled }];
            case.setup.trip = Some(Trip::Beast(Beast {
                meets: vec![30, 5],
                appear_ms: 1500,
                unread: false,
                repel_turn: Some(2),
                edge: Scene::Forest,
            }));
        }
        let route = ROUTES
            .iter()
            .find(|route| route.target.species(route.game) == [species])
            .unwrap();
        let plan = Plan::for_route(route, &summary).unwrap();
        let dir = tempfile::tempdir().unwrap();
        // 找不到时会一直走，到这一刻强行停止，用例才会失败而不是卡住。
        let interrupt = Interrupt::Stop(stop.unwrap_or(20_000_000));
        let world = play_plan(dir.path(), case, plan, interrupt);
        let count = |text: &str| {
            let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
            rows.count()
        };
        let end = &world.trace.last().unwrap().1;
        assert_eq!(end.contains("SCRIPT_STOPPED"), halt, "{end}");
        if species == 243 {
            let mut rows = world.trace.iter().rev();
            let met = rows.find(|(_, row)| row.contains("正在核对野生精灵"));
            walking = met.map(|(at, _)| at - 200);
        }
        let keys = fs::read(dir.path().join("keys-1.json")).unwrap();
        let record = serde_json::from_slice(&keys).unwrap();
        let keys: Value = serde_json::from_slice(&keys).unwrap();
        let keys = keys["keys"].as_array().unwrap();
        // 每个键和摇杆按时间顺序记录，结束时都已松开。
        let mut held = std::collections::BTreeMap::new();
        for row in keys {
            if let Some(key) = row["key"].as_str() {
                held.insert(key.to_owned(), row["pressed"] == true);
            } else {
                held.insert("摇杆".into(), row["y"] != 128);
            }
        }
        assert!(held.values().all(|down| !down), "{species} {held:?}");
        if species == 175 {
            assert_eq!(held.get("摇杆"), Some(&false));
            // 没有糖，孵出来的波克比反查出多只时按多解停下，结果照常写出。
            let rides = keys.iter().filter(|row| row["y"] == 255).count();
            assert_eq!(rides, 1 + 203);
            assert_eq!((count("开始孵蛋"), count("原生反查")), (1, 1), "{end}");
            assert!(dir.path().join("result.json").exists());
            // 导出的脚本能重放摇杆。
            let text = super::export_script::script(&record, "1").unwrap();
            assert_eq!(text.matches("LS (128,0)").count(), 1 + 203, "{text}");
        } else {
            assert!(count("松开 DOWN") > 0);
            let sprayed = count("喷雾用完，补一瓶");
            assert_eq!((count("对方逃跑，继续寻找"), sprayed), (1, 1), "{end}");
            assert_eq!(count("检测到闪光，保留现场"), usize::from(!halt));
        }
    }
}

// #104：叶绿、Switch 1 和缺喷雾提示图的游走三兽经过真实网关，从重开走到判闪或反查。
// 结果文件写明未经验证，已验证的路线没有这一项。没有的标签不会送去匹配。
#[test]
fn unverified_routes_run_through_the_gateway_and_are_marked() {
    use super::sim::game::{self, Beast, Encounter, Ending, Scene, Trip};
    use frlg_automation::flow::ROUTES;
    for (game, category, marked) in [
        ("fr_nx2", "Grass", false),
        ("fr_nx", "Grass", true),
        ("lg_nx2", "Grass", true),
        ("lg_nx", "Grass", true),
        ("lg_nx", "Roaming", true),
    ] {
        let mut case = game::cases().remove(0);
        let mut summary = super::sample_summary();
        summary.game = game.into();
        summary.seed = if game.starts_with("lg") {
            "12BB"
        } else {
            case.seed
        }
        .into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let beast = category == "Roaming";
        if beast {
            summary.method = "Static 1".into();
            summary.category = category.into();
            summary.location = String::new();
            summary.species_id = 243;
            let fled = Encounter {
                species: 243,
                level: 50,
                gender: 2,
                ending: Ending::Fled,
                ..case.setup.encounters[0]
            };
            let ending = Ending::SpriteShiny;
            case.setup.encounters = vec![fled, Encounter { ending, ..fled }];
            case.setup.trip = Some(Trip::Beast(Beast {
                meets: vec![30, 5],
                appear_ms: 1500,
                unread: false,
                repel_turn: None,
                edge: Scene::Forest,
            }));
            super::sim::lack("喷雾用完");
        }
        let route = ROUTES
            .iter()
            .find(|route| route.game == game && route.target.place().0 == category)
            .unwrap();
        let plan = Plan::for_route(route, &summary).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let world = play_plan(dir.path(), case, plan, Interrupt::Stop(20_000_000));
        // 草丛场景的个体取自火红的启动表，叶绿反查不到它，写完结果再停。
        let end = if game.starts_with("lg") && !beast {
            "FRLG_CALIBRATION 已按原版范围扩窗，未找到对应的 Seed 和帧"
        } else {
            "正常结束"
        };
        assert_eq!(world.trace.last().unwrap().1, end, "{game} {category}");
        assert_eq!(world.game.lost, 0, "{game} {category}");
        // 导出的复现脚本开头同样写明，记录里没有标记的不写。
        let bytes = fs::read(dir.path().join("keys-1.json")).unwrap();
        let record = serde_json::from_slice(&bytes).unwrap();
        let text = super::export_script::script(&record, "1").unwrap();
        let said = text.lines().any(|line| line == "# 该目标未经实机验证");
        assert_eq!(said, marked, "{game} {category}");
        let saved = fs::read(dir.path().join("result.json"));
        if beast {
            // 再次遇到时判出闪光，保留现场，没有结果。
            assert!(saved.is_err());
            let notes = world.trace.iter();
            let notes = notes.filter(|(_, text)| text.contains("认不出喷雾用完的提示"));
            assert_eq!(notes.count(), 1);
            continue;
        }
        let saved: Value = serde_json::from_slice(&saved.unwrap()).unwrap();
        let mark = marked.then_some(&Value::Bool(true));
        assert_eq!(saved.get("unverified"), mark, "{game}");
    }
}

// Issue #43：狩猎地带经过真实网关。同时按着的 B、单独松开的方向键和摇杆都要送到手柄并记进复现脚本，
// 逃跑作废重来后只留最后一次的按键，途中停止后全部归中。
#[test]
fn the_safari_zone_runs_through_the_gateway() {
    use super::sim::game::{self, Ending, Safari, Scene};
    use frlg_automation::flow::ROUTES;
    let location = "Safari Zone Center";
    let place = ("Grass", Some(location));
    let route = ROUTES.iter().find(|route| route.target.place() == place);
    let mut walking = None;
    for halt in [false, true] {
        let mut case = game::cases()
            .into_iter()
            .find(|case| case.name == "continuous")
            .unwrap();
        // 用不到能力值：第一次逃跑，第二次出闪停机。
        for mon in &mut case.setup.encounters {
            mon.species = 32;
            mon.ending = Ending::Caught;
        }
        case.setup.encounters.truncate(2);
        case.setup.encounters[1].ending = Ending::SpriteShiny;
        case.setup.spot = 7;
        case.setup.safari = Some(Safari {
            goal: (-2, -3),
            fates: vec![(2, Scene::Fled)],
            ..Safari::default()
        });
        let mut summary = super::sample_summary();
        summary.game = "fr_nx2".into();
        summary.category = "Grass".into();
        summary.location = location.into();
        summary.species_id = 32;
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let plan = Plan::for_route(route.unwrap(), &summary).unwrap();
        let dir = tempfile::tempdir().unwrap();
        // 判闪失效时会一直作废重来，到这一刻强行停止，用例才会失败而不是卡住。
        let stop = walking.filter(|_| halt).unwrap_or(20_000_000);
        let world = play_plan(dir.path(), case, plan, Interrupt::Stop(stop));
        let end = &world.trace.last().unwrap().1;
        assert_eq!(end.contains("SCRIPT_STOPPED"), halt, "{end}");
        let count = |text: &str| {
            let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
            rows.count()
        };
        // 停在同时按着 B 和方向键的时候。
        let left = |(_, row): &&(u64, String)| row == "按下 LEFT";
        walking = walking.or(world.trace.iter().rfind(left).map(|(at, _)| at + 100));
        let bytes = fs::read(dir.path().join("keys-1.json")).unwrap();
        let record = serde_json::from_slice(&bytes).unwrap();
        let keys: Value = serde_json::from_slice(&bytes).unwrap();
        let mut held = std::collections::BTreeMap::new();
        for row in keys["keys"].as_array().unwrap() {
            if let Some(key) = row["key"].as_str() {
                held.insert(key.to_owned(), row["pressed"] == true);
            } else {
                held.insert("摇杆".into(), row["y"] != 128);
            }
        }
        assert!(held.values().all(|down| !down), "{held:?}");
        assert_eq!(
            (held.get("摇杆"), held.get("LEFT")),
            (Some(&false), Some(&false))
        );
        assert_eq!(count("轮作废，对方逃跑"), 1, "{end}");
        assert_eq!(world.game.safari_acts(), "/LLL");
        let text = super::export_script::script(&record, "1").unwrap();
        // 导出的一轮只含作废后重来的那次入园。
        assert_eq!(text.matches("LS (128,0)").count(), 1, "{text}");
        assert!(text.contains("上一次作废时的画面"));
        assert_eq!(count("检测到闪光，保留现场"), usize::from(!halt));
    }
}

// SPEC-FRLG：选了声音来源时，流程的监听要真正接到录音设备。录音正常时出场键等到认出名字后 2.2 秒。
// 没有录音功能时每轮立即得到没听清，结论写进日志和结果，出场键仍在原来的时刻按，时差才能照常兜底。
#[test]
fn a_chosen_recorder_is_really_listened_to() {
    use super::sim::game;
    let play_from = |sound: Option<Sound>, stop| {
        let mut case = game::cases().remove(0);
        case.setup.scent_ms = 9400;
        let mut summary = super::sample_summary();
        summary.game = "fr_nx2".into();
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let plan = Plan::new(&summary, &Default::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let world = play_heard(dir.path(), case, plan, Interrupt::Stop(stop), sound);
        // 中途停止的没有结果。
        let saved = fs::read(dir.path().join("result.json")).unwrap_or(b"{}".into());
        let saved: Value = serde_json::from_slice(&saved).unwrap();
        let named = world
            .trace
            .iter()
            .position(|(_, text)| text.contains("精灵和名称一致"));
        let pressed = |row: &&(u64, String)| row.1 == "按下 A";
        let (before, after) = world.trace.split_at(named.unwrap());
        let trigger = before.iter().rfind(pressed).unwrap().0;
        let sent = after.iter().find(pressed);
        let notes = world.trace.iter();
        let notes = notes.filter(|(_, text)| text.contains("声音判闪，没听清：此系统不支持录音"));
        let ended = (sent.unwrap().0, notes.count(), saved["sound"].clone());
        (trigger, ended)
    };
    let play = |sound, stop| play_from(sound, stop).1;
    let (plain, silent, nothing) = play(None, 20_000_000);
    assert_eq!((silent, nothing), (0, Value::Null));
    let (sent, notes, sound) = play(Some(Sound::open(None, "mic")), 20_000_000);
    assert_eq!(notes, 1);
    assert_eq!(sound["result"], "unclear");
    assert_eq!(sound["reason"], "此系统不支持录音");
    assert_eq!(sent, plain);
    // 录音正常但一直没有结论，停在投球之前，由停止结束。
    let sound = Sound::undecided(Arc::new(super::sound::NoDevice));
    let (sent, ..) = play(Some(sound), plain + 60_000);
    assert!((1500..1650).contains(&(sent - plain)), "{plain} {sent}");
    // 从触发键录到原定的出场时刻：一直静音的在原来的时刻按键，有声音的照常推迟。
    let (trigger, _) = play_from(None, 20_000_000);
    for (level, late) in [(0.0, false), (0.02, true)] {
        let buffer = Arc::new(audio_hub::AudioBuffer::new());
        for at in (trigger - 500..plain).step_by(20) {
            let block = audio_hub::RawAudioPacket {
                timestamp_ns: at * 1_000_000,
                sample_rate: 48_000,
                channels: 2,
                silent: false,
                discontinuity: false,
                timestamp_error: false,
                samples: vec![level; 1920],
            };
            buffer.publish(1, block, (at + 20) * 1_000_000).unwrap();
        }
        let device = Arc::new(super::sound::NoDevice);
        let sound = Sound::frozen(device, buffer, plain * 1_000_000);
        let (sent, ..) = play(Some(sound), plain + 60_000);
        let shift = if late { 1500..1650 } else { 0..1 };
        assert!(shift.contains(&(sent - plain)), "{level} {plain} {sent}");
    }
}

// SPEC-FRLG / SPEC-16：判出闪光后等声音分数时玩家停止或视频断开，任务仍按遇闪正常结束，
// 通知才会写明出闪。
#[test]
fn an_interruption_while_scoring_never_hides_the_shiny() {
    use super::sim::game;
    let find = || {
        let mut cases = game::cases().into_iter();
        cases.find(|case| case.name == "shiny_sprite").unwrap()
    };
    let play = |interrupt, sound| {
        let case = find();
        let mut summary = super::sample_summary();
        summary.game = "fr_nx2".into();
        summary.seed = case.seed.into();
        summary.seed_mode = case.seed_mode;
        summary.advances = case.advances;
        let plan = Plan::new(&summary, &Default::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        play_heard(dir.path(), case, plan, interrupt, sound)
    };
    let plain = play(Interrupt::Stop(20_000_000), None);
    let rows = |world: &game::World| {
        let rows = world.trace.iter().map(|(_, text)| text.clone());
        rows.collect::<Vec<_>>()
    };
    assert_eq!(rows(&plain).last().unwrap(), "正常结束");
    let at = plain.now + 1000;
    for interrupt in [Interrupt::Stop(at), Interrupt::Lose(at)] {
        // 录音设备一直没有结论，只能由停止或断流结束等待。
        let sound = Sound::undecided(Arc::new(super::sound::NoDevice));
        let ended = play(interrupt, Some(sound));
        assert!(ended.now >= at);
        assert_eq!(rows(&ended), rows(&plain));
    }
}

// 各类目标判出闪光的虚拟场景，都是连续校准并开录像。
#[cfg(test)]
fn shiny_scene(name: &str) -> (super::sim::game::Case, Plan) {
    use super::sim::game::{self, Encounter, Ending, Safari, Scene, Talk};
    let ending = if ["领取", "定点能力页"].contains(&name) {
        Ending::SummaryShiny
    } else {
        Ending::SpriteShiny
    };
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.location = String::new();
    let mut case = match name {
        "领取" => {
            (summary.category, summary.species_id) = ("Gift".into(), 133);
            let mut case = game::cases().remove(0);
            let eevee = Encounter {
                species: 133,
                level: 25,
                ..case.setup.encounters[0]
            };
            case.setup.summary_cursor = 0;
            case.setup.encounters = vec![eevee];
            case.setup.talk = Some(Talk {
                keys: vec!["A".into(), "B".into()],
                trigger: 0,
                last: eevee,
                refused: false,
            });
            case
        }
        "定点精灵图" | "定点能力页" => {
            (summary.category, summary.species_id) = ("Stationary".into(), 97);
            game::hypno_case()
        }
        "孵蛋" => {
            (summary.category, summary.species_id) = ("Gift".into(), 175);
            game::egg_case()
        }
        "狩猎地带" => {
            summary.method = "All Wild Methods".into();
            (summary.category, summary.species_id) = ("Grass".into(), 32);
            summary.location = "Safari Zone Center".into();
            let mut case = game::cases().remove(0);
            case.setup.encounters[0].species = 32;
            case.setup.spot = 7;
            case.setup.safari = Some(Safari {
                goal: (-2, -3),
                fates: vec![(0, Scene::Caught)],
                ..Safari::default()
            });
            case
        }
        _ => unreachable!("{name}"),
    };
    (case.mode, case.record, case.debug) = ("连续校准", true, false);
    case.setup.encounters[0].ending = ending;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let mut routes = frlg_automation::flow::ROUTES.iter();
    let route = routes
        .find(|route| {
            route.game == "fr_nx2"
                && if name == "狩猎地带" {
                    route.target.place() == ("Grass", Some("Safari Zone Center"))
                } else {
                    route.target.species(route.game) == [summary.species_id]
                }
        })
        .unwrap();
    (case, Plan::for_route(route, &summary).unwrap())
}

// SPEC-FRLG：经过真实网关，判出闪光后在按住截图键期间停止、取消、断开伊机控或断流，任务都按遇闪正常结束。
// 本轮记录写明遇闪，截图键照常归中，之后不再按键，游戏也不重开。
#[test]
fn an_interrupted_capture_still_ends_as_shiny() {
    use super::sim::game;
    for name in ["领取", "定点精灵图", "定点能力页", "孵蛋", "狩猎地带"] {
        let play = |interrupt| {
            let (case, plan) = shiny_scene(name);
            let dir = tempfile::tempdir().unwrap();
            let world = play_plan(dir.path(), case, plan, interrupt);
            let keys = fs::read(dir.path().join("keys-1.json")).unwrap();
            let keys: Value = serde_json::from_slice(&keys).unwrap();
            (world, keys)
        };
        let shiny = |world: &game::World| {
            let mut rows = world.trace.iter();
            rows.position(|(_, text)| text.contains("检测到闪光，保留现场"))
        };
        // 结论丢失时会一直重开，到这一刻强行停止，用例才会失败而不是卡住。
        let (whole, record) = play(Interrupt::Stop(20_000_000));
        let found = shiny(&whole).unwrap_or_else(|| panic!("{name} {:?}", whole.trace.last()));
        let (from, line) = whole.trace[found].clone();
        let line = line.strip_prefix("日志 ").unwrap();
        assert_eq!(record["ended"], line, "{name}");
        assert_eq!(whole.trace.last().unwrap().1, "正常结束", "{name}");
        let holds = name != "领取";
        for at in [from + 1, from + 20, from + 800, from + 1450] {
            for interrupt in [
                Interrupt::Stop(at),
                Interrupt::Cancel(at),
                Interrupt::Unplug(at),
                Interrupt::Lose(at),
            ] {
                let context = format!("{name} {interrupt:?} 在结论后 {} ms", at - from);
                let (world, record) = play(interrupt);
                assert_eq!(world.trace.last().unwrap().1, "正常结束", "{context}");
                assert_eq!(record["ended"], line, "{context}");
                assert_eq!(world.trace[..=found], whole.trace[..=found], "{context}");
                let after = world.trace[found..].iter().map(|(_, text)| text.as_str());
                let after: Vec<_> = after
                    .filter(|text| text.starts_with("按下") || *text == "归中")
                    .collect();
                let expected: &[&str] = if holds {
                    &["按下 CAPTURE", "归中"]
                } else {
                    &[]
                };
                assert_eq!(after, expected, "{context}");
                let notes = world.trace.iter();
                let notes = notes.filter(|(_, text)| text.contains("自动录像没有完成"));
                assert_eq!(notes.count(), usize::from(holds), "{context}");
                assert!(world.now < at + 100 || !holds, "{context}");
            }
        }
    }
}

// SPEC-FRLG：喂糖经过真实网关时，方向键、每颗糖后的截图和本轮结果都照常写出。
#[test]
fn candies_run_through_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let world = play(dir.path(), super::sim::game::candy_case());
    let count = |text: &str| world.trace.iter().filter(|(_, row)| row == text).count();
    assert_eq!(count("按下 LEFT"), 2);
    assert_eq!(count("截图 stats"), 1);
    assert_eq!(count("截图 stats-candy1"), 1);
    assert_eq!(count("正常结束"), 1);
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.path().join("result.json")).unwrap()).unwrap();
    assert_eq!(saved["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(saved["candies"][0]["level"], 47);
    assert!(saved["estimate"].is_object());
}

// Issue #86：能力没读出来和糖用完的轮次经过真实网关时，三轮的结果、截图和按键都按轮次留存。
#[test]
fn inconclusive_rounds_run_through_the_gateway() {
    use super::sim::game::{self, Encounter};
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::candy_case();
    case.mode = "连续校准";
    case.setup.candies = 0;
    let bag = case.setup.encounters[0];
    let unread = Encounter {
        stats: game::UNREADABLE,
        ..bag
    };
    case.setup.encounters = vec![unread, bag, unread];
    // 计数失灵时会一直重来，到这一刻强行停止，用例才会失败而不是卡住。
    let world = play_until(dir.path(), case, Interrupt::Stop(4_000_000));
    let (_, end) = world.trace.last().unwrap();
    assert!(
        end.contains("依次为能力没读出来、分不清是哪一只、能力没读出来"),
        "{end}"
    );
    for (round, folder, lack) in [
        (1, "", "能力没读出来"),
        (2, "rounds/2", "分不清是哪一只"),
        (3, "rounds/3", "能力没读出来"),
    ] {
        let folder = dir.path().join(folder);
        let read = |name: String| -> Value {
            serde_json::from_slice(&fs::read(folder.join(name)).unwrap()).unwrap()
        };
        let saved = read("result.json".into());
        assert_eq!(saved["inconclusive"], lack);
        assert_eq!(saved["consecutiveMisses"], round);
        assert_eq!(saved["stats"].is_null(), round != 2);
        // Issue #96：没读出来的一轮写明是哪一项、哪一位，其余轮次没有这个字段。
        let reason = saved.get("unreadReason").map(|text| text.as_str().unwrap());
        assert_eq!(reason.is_some(), round != 2);
        // 第一轮之后还要重开，只写先卡住的一项。第三轮停机，补读六项。
        match round {
            1 => assert_eq!(reason, Some("HP个位最高只有 84 分")),
            2 => {}
            _ => assert!(reason.unwrap().starts_with("HP个位最高只有 84 分；攻击")),
        }
        // 回到能力页的按键记在刚结束的一轮，导出的下一轮从 HOME 开始。
        let keys = read(format!("keys-{round}.json"));
        let rows = keys["keys"].as_array().unwrap();
        assert_eq!(rows[0]["key"], "HOME", "{round}");
        if round == 1 {
            assert_eq!(rows.last().unwrap()["key"], "LEFT");
        }
        // 起点按上一轮实际停下的页面写：没读出来的一轮停在信息页，从背包回来的停在能力页。
        let text = super::export_script::script(&serde_json::from_value(keys).unwrap(), "1");
        let from = [
            "测量轮结束时的地图",
            "上一轮结束时的信息页",
            "上一轮结束时的能力页",
        ];
        assert!(text.unwrap().contains(from[round - 1]), "{round}");
    }
    let shots = world
        .trace
        .iter()
        .filter(|row| row.1 == "截图 stats-unread");
    assert_eq!(shots.count(), 2);
}

// Issue #86：喂糖后才没读出来的一轮也停在信息页，此时结果里的六项仍是捕获时的读数。
#[test]
fn a_replay_after_an_unread_candy_starts_from_the_info_page() {
    use super::sim::game;
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::candy_case();
    case.mode = "连续校准";
    let mon = &mut case.setup.encounters[0];
    let mut grown = mon.grown.to_vec();
    grown[0].stats = game::UNREADABLE;
    mon.grown = Vec::leak(grown);
    play_until(dir.path(), case, Interrupt::Stop(4_000_000));
    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(dir.path().join(name)).unwrap()).unwrap()
    };
    let first = read("result.json");
    assert_eq!(first["inconclusive"], "能力没读出来");
    assert!(first["stats"].is_array());
    let keys = serde_json::from_value(read("rounds/2/keys-2.json")).unwrap();
    let text = super::export_script::script(&keys, "1").unwrap();
    assert!(text.contains("上一轮结束时的信息页"), "{text}");
}

// Issue #42：御三家经过真实网关时，几轮候选一起定位，每一轮的结果和截图照常留存。
// 开关菜单、领取和读能力的按键都送到手柄。
#[test]
fn starters_are_located_through_the_gateway() {
    use super::sim::game;
    let dir = tempfile::tempdir().unwrap();
    let case = game::starter_case();
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.category = "Starter".into();
    summary.location = String::new();
    summary.species_id = 4;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let mut routes = frlg_automation::flow::ROUTES.iter();
    let route = routes
        .find(|route| route.target.species(route.game) == [4])
        .unwrap();
    let plan = Plan::for_route(route, &summary).unwrap();
    // 定不出来时会一直重来，到这一刻强行停止，用例才会失败而不是卡住。
    let world = play_plan(dir.path(), case, plan, Interrupt::Stop(4_000_000));
    let count = |text: &str| {
        let rows = world.trace.iter().filter(|(_, row)| row.contains(text));
        rows.count()
    };
    assert_eq!(count("正常结束"), 1, "{:?}", world.trace.last());
    assert_eq!(count("在能力页检测到闪光"), 1);
    for (folder, settled) in [("", false), ("rounds/2", false), ("rounds/3", true)] {
        let file = dir.path().join(folder).join("result.json");
        let saved: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert!(saved["candidates"].as_array().unwrap().len() > 1);
        assert_eq!(saved["located"].is_object(), settled, "{folder}");
        assert_eq!(saved["inconclusive"].is_string(), !settled, "{folder}");
        assert_eq!(saved["consecutiveMisses"], 0);
    }
}

// #104：领取之后的主菜单是 6 行，真实识别返回“已领取”。虚拟画面与它一致，
// 流程换算成普通菜单才能打开队伍读能力。
#[test]
fn the_menu_after_claiming_is_converted_through_the_gateway() {
    use super::sim::game;
    use frlg_automation::initialization::Screen;
    let dir = tempfile::tempdir().unwrap();
    let mut case = game::starter_case();
    case.mode = "单轮";
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.category = "Starter".into();
    summary.location = String::new();
    summary.species_id = 4;
    summary.seed = case.seed.into();
    summary.seed_mode = case.seed_mode;
    summary.advances = case.advances;
    let mut routes = frlg_automation::flow::ROUTES.iter();
    let route = routes
        .find(|route| route.target.species(route.game) == [4])
        .unwrap();
    let plan = Plan::for_route(route, &summary).unwrap();
    super::sim::record_menus();
    // 认不出菜单时会超时停机，不会一直等。
    let world = play_plan(dir.path(), case, plan, Interrupt::Stop(4_000_000));
    let menus = super::sim::menus();
    // 这条路线领取之前只按固定时刻开关菜单，不识图，识别到的都是领取之后的 6 行菜单。
    let claimed = |screen: &Screen| matches!(screen, Screen::Claimed(_));
    assert!(!menus.is_empty() && menus.iter().all(claimed), "{menus:?}");
    let end = &world.trace.last().unwrap().1;
    assert!(dir.path().join("result.json").exists(), "{end}");
}

// Issue #40：战斗类定点经过真实网关时，触发前后的对话、抓获后的剧情和结果文件都照常。
#[test]
fn stationary_targets_run_through_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let world = play_target(
        dir.path(),
        super::sim::game::hypno_case(),
        Interrupt::None,
        |plan| {
            plan.method = "Static 1".into();
            plan.category = "Stationary".into();
            plan.location = String::new();
            plan.species_id = 97;
        },
    );
    let count = |text: &str| world.trace.iter().filter(|(_, row)| row == text).count();
    assert_eq!(count("正常结束"), 1, "{:?}", world.trace.last());
    assert_eq!(count("截图 stats"), 1);
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.path().join("result.json")).unwrap()).unwrap();
    assert_eq!(saved["species"], 97);
    let hits = saved["candidates"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (&hits[0]["rowDelta"], &hits[0]["frameDelta"]),
        (&json!(3), &json!(12))
    );
}
