//! M2 场景 4：经网关验证御三家两段定拍、选择帧及迟到弃轮。

use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use arbiter::{Clock, VirtualClock};
use bdsp_config_store::{
    Rect,
    configs::{ConfigStore, OcrRegion},
    seed_config::{PixelFormat as SeedPixelFormat, STARTER_ID, SaveMode, SeedStore, SourceFrame},
};
use bdsp_core_gateway::{CoreGateway, GatewayEventEnvelope, GatewayOptions};
use bdsp_rng::{
    blink::PLAYER_PERIOD_SEC,
    prng::{SeedPair64, Xorshift128},
};
use controller_port::{HatDir, MockEasyConTransport, SwitchButton, SwitchReport};
use serde_json::json;
use video_hub::{
    CaptureSource, FrameHub, LatestFrameHub, PixelFormat, PlaneLayout, RawFrame,
    synthetic::{Fault, SyntheticSource},
};
use vision_ops::ocr::{MockOcrEngine, OcrPath};

const W: u32 = 64;
const H: u32 = 100;
const OPEN: [u8; 4] = [0, 0, 255, 255];
const CLOSED: [u8; 4] = [0, 128, 128, 255];
const DOUBLE: [u8; 4] = [1, 128, 128, 254];
const SEED: SeedPair64 = SeedPair64(0xe7f4_6499_9a68_b157, 0x862f_9759_b465_07fe);
const DELAY: u64 = 40;
const START: &str = "确认起点对话";
const DOCTOR: &str = "推进至博士对话";
const ANCHOR: &str = "停留于博士对话，等待目标前 200 帧";
const FIRST: &str = "第一段倒计时";
const SECOND_DIALOG: &str = "推进至「搞什么啊」对话";
const SECOND: &str = "第二段倒计时";
const BALLS: &str = "推进至精灵球界面";
const POSITION: &str = "移动光标至目标精灵球";
const SELECT: &str = "光标已就位，等待触发帧";
const CONFIRM: &str = "已至触发帧，确认选择";

#[test]
fn starter_countdown_blocks_buttons_after_sustained_video_outage() {
    run(Case::VideoOutage, 0, 390);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    OnTime,
    LateFirst,
    LateSecond,
    LateCursor,
    CancelSelection,
    SingleStaleBalls,
    VideoOutage,
    HandoffInFrame,
    HandoffPastFrame,
}

struct FixtureDir(PathBuf);

impl FixtureDir {
    fn new(case: Case) -> Self {
        // 不同用例可能同时回放同一种情形，目录另加序号。
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "bdsp-starter-{}-{case:?}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn install_config(dir: &Path) {
    // 合成 2×2 眼睛模板经实际仓库保存，再由网关加载锁定的御三家 NPC 配置。
    let legacy = dir.join("legacy");
    fs::create_dir_all(legacy.join("configs")).unwrap();
    fs::write(
        legacy.join("configs").join(STARTER_ID),
        br#"{"view":[0,0,2,2],"thresh":0.9}"#,
    )
    .unwrap();
    let config_dir = dir.join("config");
    let mut seed = SeedStore::new(&config_dir, Some(&legacy));
    let config = seed.get(STARTER_ID).unwrap().unwrap();
    let rect = Rect {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
    };
    let rgb: Vec<_> = OPEN.into_iter().flat_map(|level| [level; 3]).collect();
    let draft = seed
        .capture_template(
            STARTER_ID,
            &SourceFrame {
                frame_id: 1,
                source_id: "starter-replay",
                width: 2,
                height: 2,
                stride: 6,
                format: SeedPixelFormat::Rgb24,
                pixels: &rgb,
            },
            rect,
        )
        .unwrap();
    seed.save_seed(&config, SaveMode::Update, Some(&draft.draft_id), None)
        .unwrap();
    let mut store = ConfigStore::new(&config_dir);
    for name in [
        "nature",
        "characteristic",
        "hp",
        "atk",
        "def",
        "spa",
        "spd",
        "spe",
        "shinyDialog",
        "starterBattle",
    ] {
        store
            .set_ocr_region(
                name,
                Some(OcrRegion {
                    width: W,
                    height: H,
                    rect,
                }),
            )
            .unwrap();
    }
}

struct Frames {
    hub: Arc<LatestFrameHub>,
    base: RawFrame,
    seq: u64,
}

impl Frames {
    fn new(hub: Arc<LatestFrameHub>) -> Self {
        let mut source =
            SyntheticSource::color_bars("starter-replay", hub.generation(), W, H, 60, Fault::None)
                .unwrap();
        let base = (*source.next_frame(100).unwrap()).clone();
        Self { hub, base, seq: 0 }
    }

    fn publish(&mut self, at_ms: u64, eye: [u8; 4], dialog: Option<u8>) {
        self.seq += 1;
        let mut bytes = vec![0; (W * H) as usize];
        bytes[..2].copy_from_slice(&eye[..2]);
        bytes[W as usize..W as usize + 2].copy_from_slice(&eye[2..]);
        if let Some(level) = dialog {
            for row in bytes.chunks_exact_mut(W as usize).skip(76).take(10) {
                row[8..56].fill(level);
            }
        }
        self.hub
            .publish(Arc::new(RawFrame {
                frame_id: self.seq,
                frame_seq: self.seq,
                captured_at_ms: at_ms,
                pixel_format: PixelFormat::Gray8,
                planes: vec![PlaneLayout {
                    offset: 0,
                    stride: W as usize,
                }],
                bytes: bytes.into(),
                ..self.base.clone()
            }))
            .unwrap();
    }
}

fn capture_frames() -> (VecDeque<(u64, [u8; 4])>, SeedPair64, u64) {
    // 沿用 blink_replay 的闭眼、双眨与冷却样本。此预选 Seed 在 NPC=1 时有 40 眨满秩观测，满足 120 秒的测种窗口。
    let mut rng = Xorshift128::new(SEED);
    let mut frames = VecDeque::from([(0, OPEN)]);
    let mut found = 0;
    for tick in 0..110 {
        let bits = rng.next_u32() & 0x0f;
        rng.next_u32();
        if bits <= 1 {
            let ms = 2_500 + (tick as f64 * PLAYER_PERIOD_SEC * 1_000.0).round() as u64;
            frames.push_back((ms, CLOSED));
            if bits == 1 {
                frames.push_back((ms + 320, DOUBLE));
            }
            frames.push_back((ms + 710, OPEN));
            found += 1;
            if found == 40 {
                return (
                    frames,
                    Xorshift128::new(SEED).advanced(2 * tick).state().into(),
                    ms,
                );
            }
        }
    }
    panic!("回放种子在测种时限内须有四十眨");
}

#[derive(Clone, Copy, Debug)]
struct Timeline {
    anchor_us: u64,
    first_us: u64,
    second_us: u64,
    select_us: u64,
    /// 选择帧之后首个推进事件的微秒，此刻起已不是选择帧。
    select_ends_us: u64,
}

impl Timeline {
    fn new(seed: SeedPair64, at_ms: u64, target: u64) -> Self {
        // 定拍基线为 archive/pyside6 的 starter_flow.py 及 tid_and_hunt_golden.json。
        // 启动锚只扣 200 帧，delay 只影响选球。以归档的两 NPC 事件队列求可观察时刻。
        let anchor = target - 200;
        let anchor_us = at_ms * 1_000 + (anchor / 2 - 1) * 1_018_000;
        let first_us = anchor_us + 11 * 1_018_000;
        let epoch = (first_us + 1_018_000) as f64 / 1_000_000.0;
        // SPEC-08：Adv=1 只标记相位。归档 TimelineClock 在 11 拍之后分别调用启动与关菜单的 next，
        // 两次都不显示为 Adv；再推进 41 帧、为两只宝可梦抽取初始入队时刻。
        let mut rng = Xorshift128::new(seed).advanced(anchor - 1 + 22);
        rng.next_u32();
        rng.next_u32();
        rng.advance(41);
        let mut next = [
            epoch + rng.rangefloat(3.0, 12.0) + 0.285,
            epoch + rng.rangefloat(3.0, 12.0) + 0.285,
        ];
        let mut second_us = 0;
        let mut select_us = 0;
        let select_event = target - DELAY - (anchor + 22 + 41 + 48);
        for event in 1..=select_event {
            let index = usize::from(next[1] < next[0]);
            let time = next[index];
            if event == 10 {
                second_us = (time * 1_000_000.0).ceil() as u64;
            }
            if event == select_event {
                select_us = (time * 1_000_000.0).ceil() as u64;
            }
            if event == 11 {
                rng.advance(48);
            }
            next[index] = time + rng.rangefloat(3.0, 12.0) + 0.285;
        }
        Self {
            anchor_us,
            first_us,
            second_us,
            select_us,
            select_ends_us: (next[0].min(next[1]) * 1_000_000.0).ceil() as u64,
        }
    }
}

struct Drive {
    event_rx: mpsc::Receiver<GatewayEventEnvelope>,
    frames: Frames,
    capture: VecDeque<(u64, [u8; 4])>,
    measured_seed: SeedPair64,
    measured_ms: u64,
    phase: String,
    timeline: Option<Timeline>,
    phase_reports: Vec<(String, u64, usize)>,
    transport: MockEasyConTransport,
}

struct ReplayClock {
    time: VirtualClock,
    case: Case,
    preparation_elapsed_us: u64,
    waiting_for_result: std::sync::atomic::AtomicBool,
    /// 串口线程下次读钟前要走到的微秒，零为不停顿。进入确认阶段时装填，只作用于选球首键。
    handoff_until_us: std::sync::atomic::AtomicU64,
    drive: Mutex<Option<Drive>>,
}

impl ReplayClock {
    fn read(&self, millis: bool) -> u64 {
        if thread::current().name() == Some("easycon-serial") {
            // SPEC-08：固定“运行线程复核通过后、串口线程写出前被抢占”的交错。
            let until = self
                .handoff_until_us
                .swap(0, std::sync::atomic::Ordering::Relaxed);
            assert!(until == 0 || self.time.advance_to_us(until));
        }
        // 仅自动化线程驱动时间。观察线程只读同一时钟，阶段跳点与真实串口写入同序。
        if thread::current().name() == Some("automation-run") {
            let mut guard = self.drive.lock().unwrap();
            let d = guard.as_mut().unwrap();
            let mut entered = false;
            while let Ok(envelope) = d.event_rx.try_recv() {
                let e = envelope.event;
                match e["type"].as_str() {
                    Some("search.snapshot") if e["snapshot"]["lockedAdv"].is_u64() => {
                        let target = e["snapshot"]["lockedAdv"].as_u64().unwrap();
                        d.timeline = Some(Timeline::new(d.measured_seed, d.measured_ms, target));
                    }
                    Some("phase") => {
                        d.phase = e["label"].as_str().unwrap().into();
                        let timeline = d.timeline;
                        let jump = match d.phase.as_str() {
                            // SPEC-08: 从末眨时刻算 Adv=243 的 20.360 秒起点，精确压在准备边界两侧。
                            "搜索目标" if self.preparation_elapsed_us > 0 => {
                                Some(d.measured_ms * 1_000 + self.preparation_elapsed_us)
                            }
                            ANCHOR => timeline.map(|t| t.anchor_us),
                            FIRST => timeline.map(|t| {
                                t.first_us
                                    + if self.case == Case::LateFirst {
                                        150_001
                                    } else {
                                        150_000
                                    }
                            }),
                            // SPEC-08：第二段真实归零含不足 1 微秒的尾数。向上取整后再等 150 ms，
                            // 恰是第一个已超时的微秒，不得发出该次 A。
                            SECOND if self.case == Case::LateSecond => {
                                timeline.map(|t| t.second_us + 150_000)
                            }
                            SECOND => timeline.map(|t| t.second_us),
                            POSITION if self.case == Case::LateCursor => {
                                timeline.map(|t| t.select_us)
                            }
                            // SPEC-08：取消用例将时钟停在定位后，等待真实 task.stop 收回输入权。
                            SELECT if self.case != Case::CancelSelection => {
                                timeline.map(|t| t.select_us)
                            }
                            _ => None,
                        };
                        if d.phase == FIRST && self.case == Case::VideoOutage {
                            // SPEC-06: 首段倒计时内让真实采集时钟走到断流，随后尝试推进触发时钟。
                            let hub = &d.frames.hub;
                            let deadline = Instant::now() + Duration::from_secs(7);
                            while hub.hard_fault(hub.generation()).is_none() {
                                assert!(Instant::now() < deadline, "托管倒计时未收到断流故障");
                                thread::sleep(Duration::from_millis(10));
                            }
                        }
                        if d.phase == CONFIRM
                            && let Some(until) = timeline.and_then(|t| match self.case {
                                Case::HandoffInFrame => Some(t.select_ends_us - 1),
                                Case::HandoffPastFrame => Some(t.select_ends_us),
                                _ => None,
                            })
                        {
                            self.handoff_until_us
                                .store(until, std::sync::atomic::Ordering::Relaxed);
                        }
                        if let Some(jump) = jump {
                            assert!(
                                self.time.advance_to_us(jump),
                                "阶段 {} 的回放时钟倒退",
                                d.phase
                            );
                        }
                        let level = match d.phase.as_str() {
                            START => Some(206),
                            DOCTOR => Some(207),
                            SECOND_DIALOG => Some(208),
                            BALLS => Some(209),
                            _ => None,
                        };
                        if let Some(level) = level {
                            d.frames.publish(self.time.now_ms(), OPEN, Some(level));
                        }
                        d.phase_reports.push((
                            d.phase.clone(),
                            self.time.now_us(),
                            d.transport.reports().len(),
                        ));
                        entered = true;
                    }
                    _ => {}
                }
            }
            if millis && !entered {
                match d.phase.as_str() {
                    "记录 40 次眨眼" => {
                        if d.transport
                            .reports()
                            .last()
                            .is_some_and(|r| r.buttons == [SwitchButton::L])
                        {
                            self.time.advance_by(Duration::from_millis(100));
                        } else if let Some((ms, eye)) = d.capture.pop_front() {
                            assert!(self.time.advance_to(ms));
                            d.frames.publish(ms, eye, None);
                        } else {
                            self.time.advance_by(Duration::from_millis(10));
                        }
                    }
                    START | DOCTOR | SECOND_DIALOG | BALLS | POSITION | CONFIRM => {
                        // 受限步进给观察线程留出两次稳定识别的机会，同时加快固定按键间隙。
                        self.time.advance_by(Duration::from_millis(10));
                        let level = match d.phase.as_str() {
                            START => Some(206),
                            DOCTOR => Some(207),
                            SECOND_DIALOG => Some(208),
                            BALLS => Some(209),
                            _ => None,
                        };
                        if let Some(level) = level
                            && !(self.case == Case::SingleStaleBalls && d.phase == BALLS)
                        {
                            d.frames.publish(self.time.now_ms(), OPEN, Some(level));
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                    "" | SELECT => {}
                    _ => {
                        self.time.advance_by(Duration::from_millis(10));
                    }
                }
            }
        }
        if millis {
            // SPEC-11: 观察线程与选球并发。选球脚本完成后才快进无匹配对话的超时。
            if thread::current().name() == Some("定点判闪")
                && self
                    .waiting_for_result
                    .load(std::sync::atomic::Ordering::Relaxed)
            {
                self.time.advance_by(Duration::from_secs(30));
            }
            self.time.now_ms()
        } else {
            self.time.now_us()
        }
    }
}

impl Clock for ReplayClock {
    fn is_virtual(&self) -> bool {
        true
    }

    // SPEC-18：复核每项期限不能释放下一道采样栅栏或驱动下一张画面。
    fn peek_ms(&self) -> u64 {
        self.time.now_ms()
    }

    fn now_ms(&self) -> u64 {
        self.read(true)
    }
    fn now_us(&self) -> u64 {
        self.read(false)
    }
    fn now_instant(&self) -> Instant {
        self.time.now_instant()
    }
}

/// 等待一轮托管结束的期限。
const LIMIT: Duration = Duration::from_secs(30);

fn run(case: Case, preparation_elapsed_us: u64, species: u16) {
    run_with_pad(case, preparation_elapsed_us, species, false);
}

#[derive(Debug, Default, PartialEq)]
struct TaskReports {
    all_task_reports: Vec<SwitchReport>,
    timed_windows: Vec<(u64, SwitchReport)>,
}

/// 返回任务内全部报告和精确定拍段的微秒时刻。pad 为真时全程不停开关只看浮窗。
fn run_with_pad(case: Case, preparation_elapsed_us: u64, species: u16, pad: bool) -> TaskReports {
    let dir = FixtureDir::new(case);
    install_config(&dir.0);
    let clock = Arc::new(ReplayClock {
        time: VirtualClock::default(),
        case,
        preparation_elapsed_us,
        waiting_for_result: Default::default(),
        handoff_until_us: Default::default(),
        drive: Mutex::new(None),
    });
    let mut options = GatewayOptions::new(dir.0.join("config"), dir.0.join("scripts"));
    options.legacy_root = Some(dir.0.join("legacy"));
    options.clock = Some(clock.clone());
    let ocr_clock = clock.clone();
    options.ocr = Some(Arc::new(MockOcrEngine::new(move |image, path| {
        let text = if path == OcrPath::DetRec && (image.width(), image.height()) == (48, 10) {
            match image.bytes()[0] {
                206 => "怎麼回事？剛才那兩人……",
                207 => "想還給博士",
                208 => "搞什麼啊",
                209 => {
                    if case == Case::SingleStaleBalls {
                        ocr_clock.time.advance_by(Duration::from_millis(2100));
                    }
                    "要選哪隻"
                }
                _ => "",
            }
        } else {
            ""
        };
        Ok((text.into(), 1.0))
    })));
    let core = CoreGateway::new(options).unwrap();
    let transport = MockEasyConTransport::new();
    core.controller_port()
        .connect_with("COM19", Box::new(transport.clone()))
        .unwrap();
    // 每条报告写出的微秒，下标从已有报告数起算。读钟发生在串口线程，未复核的写出同样会走过停顿。
    let first_logged = transport.reports().len();
    let written_us = Arc::new(Mutex::new(Vec::new()));
    let (log, log_clock) = (written_us.clone(), clock.clone());
    let port = core.controller_port();
    transport.observe_reports(move |_| {
        let mine = core_scenarios::written_by_task(&port);
        log.lock().unwrap().push((log_clock.now_us(), mine));
    });
    if case == Case::VideoOutage {
        let generation = core.frame_hub().generation();
        let source = SyntheticSource::color_bars(
            "starter-outage",
            generation,
            W,
            H,
            60,
            Fault::NoFramesAfter(0),
        )
        .unwrap();
        core.video_capture()
            .lock()
            .unwrap()
            .start(source, 1_000)
            .unwrap();
    }
    let mut frames = Frames::new(core.frame_hub());
    frames.publish(0, OPEN, None);
    let events = core.subscribe_events();
    let (capture, measured_seed, measured_ms) = capture_frames();
    *clock.drive.lock().unwrap() = Some(Drive {
        event_rx: core.subscribe_events(),
        frames,
        capture,
        measured_seed,
        measured_ms,
        phase: String::new(),
        timeline: None,
        phase_reports: vec![],
        transport: transport.clone(),
    });
    let request = json!({
        "config": {
            "starterAuto": true, "start": "capture", "loop": {"kind": "once"}, "wakeBeforeCapture": false,
            "target": {"species": species, "groups": [{"shiny": "any"}]}, "range": 400, "maxWait": 400,
            "starterDelaysBySpecies": {(species.to_string()): {"strategy": "fixed", "base": DELAY, "nextEstimate": DELAY, "window": 5}},

        }
    });
    let ready = core.request("hunt.preflight", request.clone()).unwrap();
    let churn = pad.then(|| core_scenarios::ViewPad::new(&core).churn(LIMIT));
    let start = core
        .request("hunt.start", request)
        .unwrap_or_else(|e| panic!("{e:?}; {ready}"));
    let deadline = Instant::now() + LIMIT;
    let mut seen = vec![];
    let terminal = loop {
        let event = events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|err| panic!("{case:?} {err}: {seen:?}"))
            .event;
        if event["type"] == "run.stopped" {
            break event;
        }
        if case == Case::CancelSelection && event["label"] == SELECT {
            core.request("task.stop", json!({"runId":start["runId"]}))
                .unwrap();
        }
        if event["label"] == "识别对话，判断是否出闪" {
            clock
                .waiting_for_result
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        seen.push(event);
    };
    if let Some(churn) = churn {
        assert!(churn.finish() > 0, "运行期间没有开关过浮窗");
    }
    core.shutdown_drain().unwrap();
    if case == Case::VideoOutage {
        assert_eq!(terminal["report"]["code"], "deviceLost");
        assert!(
            terminal["report"]["detail"]
                .as_str()
                .unwrap()
                .starts_with("视频采集故障：连续 5 秒无新帧")
        );
        let guard = clock.drive.lock().unwrap();
        let (_, _, fence) = guard
            .as_ref()
            .unwrap()
            .phase_reports
            .iter()
            .find(|(label, _, _)| label == FIRST)
            .unwrap();
        let reports = transport.reports();
        assert_eq!(reports[*fence], SwitchReport::NEUTRAL);
        assert_eq!(
            reports[*fence..]
                .iter()
                .filter(|r| r.buttons == [SwitchButton::Home])
                .count(),
            1
        );
        assert!(
            reports[*fence..]
                .iter()
                .all(|r| *r == SwitchReport::NEUTRAL || r.buttons == [SwitchButton::Home])
        );
        return TaskReports::default();
    }
    let capture_event = seen
        .iter()
        .find(|e| e["type"] == "capture.lastSuccessfulSeed")
        .unwrap();
    assert_eq!(
        capture_event["lastSuccessfulSeed"],
        json!({
            "seed0":format!("{:016X}", measured_seed.0), "seed1":format!("{:016X}", measured_seed.1), "source":"starter"
        })
    );
    let search = seen
        .iter()
        .find(|e| e["type"] == "search.snapshot")
        .unwrap();
    let expected_adv = if preparation_elapsed_us < 1_170_000 {
        243
    } else {
        245
    };
    assert_eq!(search["snapshot"]["lockedAdv"], expected_adv, "{search}");
    let guard = clock.drive.lock().unwrap();
    let drive = guard.as_ref().unwrap();
    let timeline = drive
        .timeline
        .unwrap_or_else(|| panic!("未锁定目标：{terminal}"));
    let stage = |name| {
        drive
            .phase_reports
            .iter()
            .find(|(label, _, _)| label == name)
            .unwrap_or_else(|| panic!("缺少 {name}：{terminal}"))
    };
    let raw = transport.reports();
    let pressed = |from, to| {
        raw[from..to]
            .iter()
            .filter(|r| **r != SwitchReport::NEUTRAL)
            .cloned()
            .collect::<Vec<_>>()
    };
    let a = SwitchReport {
        buttons: vec![SwitchButton::A],
        ..SwitchReport::NEUTRAL
    };
    let right = SwitchReport {
        hat: HatDir::Right,
        ..SwitchReport::NEUTRAL
    };
    let up = SwitchReport {
        hat: HatDir::Up,
        ..SwitchReport::NEUTRAL
    };
    assert_eq!(terminal["report"]["runId"], start["runId"]);
    assert_eq!(stage(ANCHOR).1, timeline.anchor_us);
    assert_eq!(stage(FIRST).2, stage(ANCHOR).2);
    match case {
        Case::VideoOutage => unreachable!("断流用例已断言终态与保护动作"),
        Case::OnTime => {
            // SPEC-08：此组 40 眨在 108.268 秒交接。用归档脚本直接回放得到的微秒上取整值
            // 校验驱动器本身，避免场景时钟与被测代码同时漏掉相同的 RNG 调用。
            let archived = if expected_adv == 243 {
                (182_448_488, 330_432_628)
            } else {
                (179_288_887, 333_692_388)
            };
            assert_eq!((timeline.second_us, timeline.select_us), archived);
            assert_eq!(stage(FIRST).1, timeline.first_us + 150_000);
            assert_eq!(stage(SECOND).1, timeline.second_us);
            assert_eq!(
                pressed(stage(FIRST).2, stage(SECOND_DIALOG).2),
                std::slice::from_ref(&a)
            );
            assert_eq!(
                pressed(stage(SECOND).2, stage(BALLS).2),
                std::slice::from_ref(&a)
            );
            assert_eq!(stage(SELECT).1, timeline.select_us);
            assert_eq!(stage(CONFIRM).1, timeline.select_us);
            assert_eq!(
                pressed(stage(POSITION).2, stage(SELECT).2),
                vec![right; usize::from((species - 387) / 3)]
            );
            assert_eq!(pressed(stage(CONFIRM).2, raw.len()), [a.clone(), up, a]);
            // SPEC-11/12：选球时并发监听，回放未提供判闪文本，必须按未知停机。
            assert_eq!(terminal["report"]["code"], "starterUnknown", "{terminal}");
        }
        Case::HandoffInFrame => {
            // SPEC-08：选择帧的最后一微秒仍须照常确认，写出前复核不能提前拒绝。
            let confirm = stage(CONFIRM).2;
            assert_eq!(pressed(confirm, raw.len()), [a.clone(), up, a]);
            assert_eq!(
                written_us.lock().unwrap()[confirm - first_logged].0,
                timeline.select_ends_us - 1
            );
        }
        Case::HandoffPastFrame => {
            // SPEC-08：复核通过后、写出前跨过选择帧，与准备阶段迟到同样按错过时机结束，不发确认键。
            assert_eq!(terminal["report"]["code"], "missedTrigger", "{terminal}");
            assert!(
                terminal["report"]["detail"]
                    .as_str()
                    .unwrap()
                    .contains("已错过选择帧"),
                "{terminal}"
            );
            assert!(seen.iter().any(|e| e["type"] == "round.updated"
                && e["summary"]["runId"] == start["runId"]
                && e["summary"]["outcome"] == "starterMissed"));
            assert!(pressed(stage(CONFIRM).2, raw.len()).is_empty());
        }
        Case::CancelSelection => {
            // SPEC-08/LOCK：光标已定位，取消后不得再发第一个确认 A 或进入判闪。
            assert_eq!(terminal["report"]["code"], "userStopped", "{terminal}");
            assert_eq!(pressed(stage(POSITION).2, raw.len()), [right]);
            assert!(
                drive
                    .phase_reports
                    .iter()
                    .all(|(label, _, _)| label != CONFIRM)
            );
        }
        Case::SingleStaleBalls => {
            assert!(
                terminal["report"]["detail"]
                    .as_str()
                    .unwrap()
                    .contains("画面停滞"),
                "{terminal}"
            );
            assert!(
                drive
                    .phase_reports
                    .iter()
                    .all(|(label, _, _)| label != POSITION && label != CONFIRM)
            );
            let after_balls = pressed(stage(BALLS).2, raw.len());
            assert!(after_balls.iter().all(|report| *report == a));
            // 允许进入精灵球界面的尾部固定 A，选择序列还需要定位和确认。
            assert!(after_balls.len() <= 1, "{after_balls:?}");
        }
        Case::LateFirst | Case::LateSecond | Case::LateCursor => {
            assert_eq!(terminal["report"]["code"], "missedTrigger", "{terminal}");
            assert!(
                seen.iter().any(|e| e["type"] == "round.updated"
                    && e["summary"]["runId"] == start["runId"]
                    && e["summary"]["outcome"] == "starterMissed"),
                "{seen:?}"
            );
            assert!(
                drive
                    .phase_reports
                    .iter()
                    .all(|(label, _, _)| label != CONFIRM)
            );
            let (boundary, detail) = match case {
                Case::LateFirst => (FIRST, "第一段倒计时的按键已迟"),
                Case::LateSecond => (SECOND, "第二段倒计时的按键已迟"),
                Case::LateCursor => (POSITION, "光标尚未移动"),
                _ => unreachable!(),
            };
            assert!(
                terminal["report"]["detail"]
                    .as_str()
                    .unwrap()
                    .contains(detail),
                "{terminal}"
            );
            assert!(pressed(stage(boundary).2, raw.len()).is_empty());
        }
    }
    // SPEC-LOCK：关对话的时刻随识别进度浮动，只比报告次序，含每一次归中。
    // 运行交还手柄之后的归中（关窗、关机排空）与流程无关，同样不比较。
    // 提前结束的情形没有走到的阶段留空，最后一段取到末尾。
    let written = written_us.lock().unwrap();
    let from = |name| {
        let phase = drive
            .phase_reports
            .iter()
            .find(|(label, _, _)| label == name);
        phase.map_or(raw.len(), |phase| phase.2)
    };
    project_reports(
        &raw,
        &written,
        first_logged,
        [
            from(FIRST)..from(SECOND_DIALOG),
            from(SECOND)..from(BALLS),
            from(CONFIRM)..raw.len(),
        ],
    )
}

fn project_reports(
    raw: &[SwitchReport],
    written: &[(u64, bool)],
    first_logged: usize,
    windows: [std::ops::Range<usize>; 3],
) -> TaskReports {
    let all_task_reports = raw[first_logged..]
        .iter()
        .zip(written)
        .filter(|(_, (_, mine))| *mine)
        .map(|(report, _)| report.clone())
        .collect();
    let timed_windows = windows
        .into_iter()
        .flatten()
        .filter(|at| written[at - first_logged].1)
        .map(|at| (written[at - first_logged].0, raw[at].clone()))
        .collect();
    TaskReports {
        all_task_reports,
        timed_windows,
    }
}

/// SPEC-LOCK：御三家托管全程反复开关只看浮窗，选球帧、判定与报告仍满足既有断言，
/// 按倒计时发出的按键次序和微秒时刻与不开浮窗时相同。
#[test]
fn view_only_pad_leaves_the_managed_starter_unchanged() {
    let baseline = run_with_pad(Case::OnTime, 0, 390, false);
    assert_eq!(run_with_pad(Case::OnTime, 0, 390, true), baseline);
}

#[test]
fn managed_starter_selects_at_target_minus_delay() {
    // SPEC-08：余量比 19.190 秒多 1 微秒时锁定 243，等号及少 1 微秒都顺延至 245。
    for (elapsed_us, species) in [
        (0, 390),
        (1_169_999, 387),
        (1_170_000, 393),
        (1_170_001, 390),
    ] {
        run(Case::OnTime, elapsed_us, species);
    }
}

#[test]
fn managed_starter_cancel_after_position_suppresses_confirmation() {
    run(Case::CancelSelection, 0, 390);
}

#[test]
fn managed_starter_skips_when_countdown_is_over_150_ms_late() {
    run(Case::LateFirst, 0, 390);
    run(Case::LateSecond, 0, 390);
}

#[test]
fn managed_starter_skips_when_cursor_reaches_selection_frame() {
    run(Case::LateCursor, 0, 390);
}

#[test]
fn managed_starter_never_confirms_past_the_selection_frame() {
    for species in [387, 390, 393] {
        run(Case::HandoffInFrame, 0, species);
        run(Case::HandoffPastFrame, 0, species);
    }
}

#[test]
fn managed_starter_rejects_one_stopped_frame_with_delayed_ocr() {
    run(Case::SingleStaleBalls, 0, 390);
}

#[test]
fn dialog_reports_reject_every_extra_neutral() {
    // SPEC-LOCK：对话内的同微秒、相邻归中和首尾插缝都必须可见，只有时刻可以浮动。
    let project = |extra: Option<usize>, dialog_us: u64, first_us: u64| {
        let mut raw = vec![SwitchReport::NEUTRAL; 33];
        for index in (0..32).step_by(3) {
            raw[index].buttons.push(SwitchButton::A);
        }
        if let Some(index) = extra {
            raw.insert(index, SwitchReport::NEUTRAL);
        }
        let n = raw.len();
        let mut written = vec![(dialog_us, true); n];
        written[n - 1].0 = first_us;
        project_reports(&raw, &written, 0, [n - 1..n, n..n, n..n])
    };
    let base = project(None, 1, 3);
    assert_eq!(base, project(None, 2, 3));
    assert_ne!(base, project(None, 1, 4));
    for gap in 0..=32 {
        let extra = project(Some(gap), 1, 3);
        assert_eq!(base.timed_windows, extra.timed_windows);
        assert_ne!(base, extra, "插入位置 {gap}");
    }
}
