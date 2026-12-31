use std::{
    num::NonZeroUsize,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use arbiter::{
    AutomationRunSlot, CancelToken, Clock, ReadinessCheckStatus, ReadinessChecker, StopPlan,
    VirtualClock,
};
use bdsp_actions::{
    blink::{BlinkCaptureConfig, BlinkEntryMode, EyeTemplate},
    controller_port::{ControllerPort, HatDir, MockEasyConTransport, SwitchButton},
    video_hub::{
        CaptureSource, FrameHub, LatestFrameHub, RawFrame, VideoError,
        synthetic::{Fault, SyntheticSource},
    },
    vision_ops::pixel::{GrayImage, Rect},
};
use bdsp_automation::{
    ports::{AutomationContext, AutomationSink, WorkflowEvent},
    preflight::{
        DeviceGeneration, HuntPreflight, PreflightDevices, PreflightRequest, TemplateReadiness,
        TidPreflight, hunt_preflight, prepare_hunt, prepare_tid, tid_preflight,
    },
    scripts::{FrozenScript, FrozenScripts},
};
use bdsp_config_store::{
    configs::{HuntConfig, HuntTarget, StartPoint, TidConfig},
    seed_config::SeedKind,
};
use bdsp_ledger::{Phase, RoundKey, RunLedger, StopCode};
use bdsp_rng::species::GameVersion;
use ecs_runtime::{AdapterError, ScriptBundle, ScriptValue};
use serde_json::json;

const GEN: DeviceGeneration = DeviceGeneration {
    video: 1,
    controller: 2,
};
const CAPTURE: BlinkCaptureConfig = BlinkCaptureConfig {
    region: Rect::full(2, 2),
    threshold: 0.9,
    entry: BlinkEntryMode::Automated,
    timeout_ms: 10_000,
};

fn template() -> EyeTemplate {
    EyeTemplate::new(GrayImage::new(2, 2, vec![0, 64, 192, 255]).unwrap()).unwrap()
}

fn script(text: &str) -> FrozenScript {
    FrozenScript::compile(&ScriptBundle::standalone("自动测试.ecs", text)).unwrap()
}

fn devices() -> PreflightDevices {
    PreflightDevices {
        generation: GEN,
        video_size: Some((8, 2)),
        controller_ready: true,
        ocr_ready: false,
    }
}

#[test]
fn tid_preflight_uses_runtime_range_and_allows_capture_without_restart_script() {
    let request = PreflightRequest::default();
    let template = template();
    let scripts = FrozenScripts::from([("naming".into(), script("A 1"))]);
    // SPEC-13 / SPEC-22: 直接捕获先跑首轮，启动门禁与运行器接受同一范围上限。
    for (range, mode) in [
        (1_000_000, bdsp_config_store::configs::LoopMode::Once),
        (300, bdsp_config_store::configs::LoopMode::Infinite),
        (
            999_999,
            bdsp_config_store::configs::LoopMode::Count { count: 2 },
        ),
        (
            1_000_000_000,
            bdsp_config_store::configs::LoopMode::Infinite,
        ),
        (1_000_000_001, bdsp_config_store::configs::LoopMode::Once),
    ] {
        let config = TidConfig {
            start: StartPoint::Capture,
            range,
            loop_mode: mode,
            targets: vec![42],
            scripts: [("naming".into(), Some("取名.ecs".into()))].into(),
            ..TidConfig::default()
        };
        let result = tid_preflight(&TidPreflight {
            request: &request,
            devices: devices(),
            config: &config,
            template: Some(TemplateReadiness {
                kind: SeedKind::Tid,
                template: Some(&template),
                capture: CAPTURE,
            }),
            scripts: &scripts,
        });
        assert_eq!(
            result.ready(),
            range <= 1_000_000_000,
            "{range} {mode:?} {result:?}"
        );
    }
}

#[test]
fn automatic_label_methods_require_ocr_only_for_referenced_text() {
    // SPEC-24/30：复用合法图像模板，枚举 .IL 接受的全部方法。每个脚本包另有无关文字标签。
    let template = template();
    let config = TidConfig {
        start: StartPoint::Capture,
        targets: vec![42],
        scripts: [("naming".into(), Some("取名.ecs".into()))].into(),
        ..TidConfig::default()
    };
    let mut image =
        ecs_runtime::ImageLabel::decode(include_bytes!("../../../script/ImgLabel/宝可表.IL"))
            .unwrap();
    let mut text = image.clone();
    text.name = "无关".into();
    text.search_method = 107;
    text.image_base64 = "宝可梦".into();
    for method in (0..=9).chain(11..=14).chain([107]) {
        let mut bundle = ScriptBundle::standalone("取名.ecs", "$v=@画面\nA 1");
        image.name = "画面".into();
        image.search_method = method;
        if method == 107 {
            image.image_base64 = "宝可梦".into();
        }
        bundle.labels.insert(image.name.clone(), image.clone());
        bundle.labels.insert(text.name.clone(), text.clone());
        let naming = FrozenScript::compile_for_slot(&bundle, "naming").unwrap();
        let scripts = FrozenScripts::from([("naming".into(), naming)]);
        for ocr_ready in [false, true] {
            let checks = TidPreflight {
                request: &PreflightRequest::default(),
                devices: PreflightDevices {
                    ocr_ready,
                    ..devices()
                },
                config: &config,
                template: Some(TemplateReadiness {
                    kind: SeedKind::Tid,
                    template: Some(&template),
                    capture: CAPTURE,
                }),
                scripts: &scripts,
            };
            let allowed = method != 107 || ocr_ready;
            let result = tid_preflight(&checks);
            assert_eq!(result.ready(), allowed, "{method} {ocr_ready} {result:?}");
            let slot = AutomationRunSlot::default();
            let decision = prepare_tid(&checks, &slot, StopPlan::default());
            assert_eq!(decision.admission.is_ok(), allowed, "{method} {ocr_ready}");
            assert_eq!(decision.items, result.items);
        }
    }
}

#[test]
fn tid_preflight_echoes_request_and_checks_stale_devices_without_ocr() {
    let req = PreflightRequest {
        request_id: Some("seed-draft-42".into()),
        config_revision: Some(42),
        device_generation: Some(GEN),
    };
    let config = TidConfig {
        start: StartPoint::Capture,
        targets: vec![42],
        scripts: [("naming".into(), Some("取名.ecs".into()))].into(),
        ..TidConfig::default()
    };
    let template = template();
    let scripts = FrozenScripts::from([("naming".into(), script("A 1"))]);
    let mut checks = TidPreflight {
        request: &req,
        devices: devices(),
        config: &config,
        template: Some(TemplateReadiness {
            kind: SeedKind::Tid,
            template: Some(&template),
            capture: CAPTURE,
        }),
        scripts: &scripts,
    };
    let result = tid_preflight(&checks);
    assert!(result.ready());
    assert_eq!(result.request_id, req.request_id);
    assert_eq!(result.config_revision, req.config_revision);
    assert_eq!(result.device_generation, req.device_generation);
    assert!(result.items.iter().all(|item| item.id != "displayTid"));
    checks.devices.generation.video += 1;
    let result = tid_preflight(&checks);
    assert!(!result.ready());
    assert!(
        result
            .items
            .iter()
            .any(|item| item.id == "video" && item.status == ReadinessCheckStatus::Missing)
    );
}

#[test]
fn starter_preflight_distinguishes_77_from_78_and_rejects_bad_filters() {
    let request = PreflightRequest::default();
    let template = template();
    let scripts = FrozenScripts::from([("reverse".into(), script("WAIT 1"))]);
    let config = HuntConfig {
        starter_auto: true,
        start: StartPoint::Capture,
        starter_shiny_threshold_sec: 1.5,
        target: HuntTarget {
            species: 387,
            groups: vec![json!({"shiny": "either"}).as_object().unwrap().clone()],
        },
        ..HuntConfig::default()
    };
    let mut check = HuntPreflight {
        request: &request,
        devices: PreflightDevices {
            ocr_ready: true,
            ..devices()
        },
        config: &config,
        version: GameVersion::Bd,
        template: Some(TemplateReadiness {
            kind: SeedKind::Starter,
            template: Some(&template),
            capture: CAPTURE,
        }),
        transition_template: None,
        scripts: &scripts,
        estimated_delay: Some(77),
        delay_update_issue: None,
        existing_seed: None,
    };
    assert!(hunt_preflight(&check).ready());
    // SPEC-08：本次提交里其他物种的非法托管更新也要让 Delay 检查项缺失，并原样展示定位说明。
    let issue = "编号 390 的御三家 delay 设定无效";
    check.delay_update_issue = Some(issue.into());
    let result = hunt_preflight(&check);
    assert!(result.items.iter().any(|item| item.id == "delay"
        && item.status == ReadinessCheckStatus::Missing
        && item.why == issue
        && item.fix.is_some()));
    assert!(!result.ready());
    check.delay_update_issue = None;
    check.estimated_delay = Some(78);
    assert!(
        hunt_preflight(&check)
            .items
            .iter()
            .any(|item| item.id == "delay" && item.status == ReadinessCheckStatus::Missing)
    );
    check.estimated_delay = Some(-1);
    assert!(!hunt_preflight(&check).ready());
    check.estimated_delay = Some(20);
    let invalid = HuntConfig {
        target: HuntTarget {
            species: 387,
            groups: vec![
                json!({"ivMin": [32, 0, 0, 0, 0, 0]})
                    .as_object()
                    .unwrap()
                    .clone(),
            ],
        },
        ..config.clone()
    };
    check.config = &invalid;
    assert!(
        hunt_preflight(&check)
            .items
            .iter()
            .any(|item| item.id == "target" && item.status == ReadinessCheckStatus::Missing)
    );
}

#[derive(Default)]
struct Sink(Mutex<Vec<WorkflowEvent>>);
impl AutomationSink for Sink {
    fn on_event(&self, event: WorkflowEvent) {
        self.0.lock().unwrap().push(event);
    }
    fn on_log(
        &self,
        _: Phase,
        _: &'static str,
        _: Option<&RoundKey>,
        _: bdsp_automation::ports::AutomationLogLevel,
        _: String,
    ) {
    }
}

struct CountingHub {
    inner: LatestFrameHub,
    reads: AtomicUsize,
}
impl FrameHub for CountingHub {
    fn publish(&self, frame: Arc<RawFrame>) -> Result<(), VideoError> {
        self.inner.publish(frame)
    }
    fn latest(&self, generation: u64) -> Result<Arc<RawFrame>, VideoError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.inner.latest(generation)
    }
}

#[test]
fn advance_integer_declarations_match_the_executed_controller_inputs() {
    let controller = ControllerPort::new();
    let transport = MockEasyConTransport::new();
    let controller_gen = controller
        .connect_with("COM17", Box::new(transport.clone()))
        .unwrap();
    let report_baseline = transport.reports().len();
    let hub: Arc<dyn FrameHub> = Arc::new(LatestFrameHub::new(NonZeroUsize::MIN));
    let now = Arc::new(VirtualClock::default());
    let clock: Arc<dyn Clock> = now.clone();
    let sleeper = |duration: Duration, _: &CancelToken| {
        now.advance_by(duration);
    };
    let config = HuntConfig::normalize(json!({
        "start":"capture", "target":{"species":483,"groups":[{}]}, "shinyThresholdSec":0,
        "scripts":{"advance":"advance.txt","shiny":"shiny.txt"}
    }))
    .unwrap();
    let template = template();
    // SPEC-05：下标和分母即使在运行时有效，计算式也不能用于自动推进量声明。
    let expressions = [
        "$基准 = 0x10\n_目标帧数 = ($基准 + 1) * 2 # 初始值\nA _目标帧数",
        "$前 = ['错']\n$后 = [7]\n$表 = $前 + $后\n_目标帧数 = $表[1]\nA _目标帧数",
        "$参数 = 1\nIF 0\n$参数 = 0\nENDIF\n_目标帧数 = 10 / $参数\nA _目标帧数",
        "$参数 = 0\nIF 0\n$参数 = 1\nENDIF\n_目标帧数 = [8][$参数]\nA _目标帧数",
        "IF 1\n$参数 = 1\nELSE\n$参数 = 0\nENDIF\n_目标帧数 = 10 / $参数\nA _目标帧数",
    ];
    // SPEC-05：每个脚本独立冻结，分别用预留量、预留量加一页及两页验证真正发出的方向键。
    let bundled = [
        (include_str!("../../../script/神奥图鉴过帧.txt"), (400, 0)),
        (include_str!("../../../script/bdsp过帧.txt"), (300, 1)),
        (
            include_str!("../../../script/bdsp过帧(优化）.txt"),
            (300, 2),
        ),
    ];
    for (text, expected) in expressions
        .map(|text| (text, None))
        .into_iter()
        .chain(bundled.map(|(text, hats)| (text, Some(hats))))
    {
        let bundle = ScriptBundle::standalone("过帧.ecs", text);
        let advance = FrozenScript::compile_for_slot(&bundle, "advance").unwrap();
        let scripts = FrozenScripts::from([
            ("advance".into(), advance.clone()),
            ("shiny".into(), script("A 1")),
        ]);
        let checks = HuntPreflight {
            request: &PreflightRequest::default(),
            devices: devices(),
            config: &config,
            version: GameVersion::Bd,
            template: Some(TemplateReadiness {
                kind: SeedKind::Normal,
                template: Some(&template),
                capture: CAPTURE,
            }),
            transition_template: None,
            scripts: &scripts,
            estimated_delay: Some(0),
            delay_update_issue: None,
            existing_seed: None,
        };
        let slot = AutomationRunSlot::default();
        let admission = prepare_hunt(&checks, &slot, StopPlan::default());
        let Some((reserve, extra_hats)) = expected else {
            assert!(admission.admission.is_err(), "{text}");
            assert!(admission.items.iter().any(|item| item.id == "advance"
                && item.status == ReadinessCheckStatus::Missing
                && item.why.contains("_目标帧数")));
            assert!(transport.reports()[report_baseline..].is_empty());
            continue;
        };
        let permit = admission
            .admission
            .unwrap_or_else(|_| panic!("{:?}", admission.items));
        let ctx = AutomationContext {
            permit: &permit,
            slot: &slot,
            clock: &clock,
            wall_now_ms: &|| 1_000,
            frame_hub: &hub,
            video_generation: &|| GEN.video,
            expected_video_gen: GEN.video,
            controller: &controller,
            expected_controller_gen: controller_gen,
            ocr: None,
            ledger: &RunLedger::new(),
            sink: &Sink::default(),
            sleeper: Some(&sleeper),
        };
        for pages in [0, 1, 2] {
            let frames = reserve + pages * 180;
            let before = transport.reports().len();
            advance
                .run_with_parameters(&ctx, [("_目标帧数".into(), ScriptValue::Int(frames))])
                .unwrap();
            let reports = transport.reports();
            let sent = &reports[before..];
            let hats = sent
                .iter()
                .filter(|r| matches!(r.hat, HatDir::Right | HatDir::Left))
                .count();
            assert_eq!(
                hats,
                pages as usize + extra_hats,
                "预留 {reserve}，注入 {frames}"
            );
        }
        ctx.abort_run(StopCode::UserStopped);
    }
}

#[test]
fn save_layout_replacement_changes_declared_direction_and_keeps_unset_default() {
    let controller = ControllerPort::new();
    let transport = MockEasyConTransport::new();
    let controller_gen = controller
        .connect_with("COM17", Box::new(transport.clone()))
        .unwrap();
    let hub: Arc<dyn FrameHub> = Arc::new(LatestFrameHub::new(NonZeroUsize::MIN));
    let now = Arc::new(VirtualClock::default());
    let clock: Arc<dyn Clock> = now.clone();
    let sleeper = |duration: Duration, _: &CancelToken| {
        now.advance_by(duration);
    };
    let script_text = "_钓竿方向 = 1\nIF _钓竿方向 == 1\n A 1\nELIF _钓竿方向 == 2\n B 1\nELIF _钓竿方向 == 3\n X 1\nELSE\n Y 1\nENDIF";
    let layout_script =
        FrozenScript::compile(&ScriptBundle::standalone("布局.ecs", script_text)).unwrap();
    let slot = AutomationRunSlot::default();
    let permit = ReadinessChecker::default()
        .check_and_prepare(&(), &slot, StopPlan::default())
        .admission
        .unwrap();
    let ctx = AutomationContext {
        permit: &permit,
        slot: &slot,
        clock: &clock,
        wall_now_ms: &|| 1_000,
        frame_hub: &hub,
        video_generation: &|| GEN.video,
        expected_video_gen: GEN.video,
        controller: &controller,
        expected_controller_gen: controller_gen,
        ocr: None,
        ledger: &RunLedger::new(),
        sink: &Sink::default(),
        sleeper: Some(&sleeper),
    };
    layout_script
        .with_save_layout(&[("_钓竿方向", 2)])
        .run(&ctx, None)
        .unwrap();
    assert!(
        transport
            .reports()
            .iter()
            .any(|report| report.buttons == [SwitchButton::B])
    );

    let before = transport.reports().len();
    layout_script.run(&ctx, None).unwrap();
    assert!(
        transport.reports()[before..]
            .iter()
            .any(|report| report.buttons == [SwitchButton::A])
    );
    ctx.abort_run(StopCode::UserStopped);
}

#[test]
fn first_input_guard_releases_without_extra_report_or_video_access() {
    let controller = ControllerPort::new();
    let transport = MockEasyConTransport::new();
    let controller_gen = controller
        .connect_with("COM17", Box::new(transport.clone()))
        .unwrap();
    let hub = Arc::new(CountingHub {
        inner: LatestFrameHub::new(NonZeroUsize::MIN),
        reads: AtomicUsize::new(0),
    });
    let video_gen = hub.inner.generation();
    let mut source =
        SyntheticSource::color_bars("测试彩条", video_gen, 8, 2, 60, Fault::None).unwrap();
    hub.publish(source.next_frame(100).unwrap()).unwrap();
    let frame_hub: Arc<dyn FrameHub> = hub.clone();
    let virtual_clock = Arc::new(VirtualClock::default());
    let clock: Arc<dyn Clock> = virtual_clock.clone();
    let sleeper = |duration: Duration, _: &CancelToken| {
        virtual_clock.advance_by(duration);
    };
    let slot = AutomationRunSlot::default();
    let ledger = RunLedger::new();
    let sink = Sink::default();
    let req = PreflightRequest::default();
    let config = TidConfig {
        start: StartPoint::Capture,
        targets: vec![42],
        scripts: [("naming".into(), Some("取名.ecs".into()))].into(),
        ..TidConfig::default()
    };
    let template = template();
    let naming = script("_闪帧 = 7 # 固定帧\nWAIT 25\nA DOWN\nA UP");
    assert_eq!(naming.script_wait_frames, 7);
    let scripts = FrozenScripts::from([("naming".into(), naming.clone())]);
    let checks = TidPreflight {
        request: &req,
        devices: devices(),
        config: &config,
        template: Some(TemplateReadiness {
            kind: SeedKind::Tid,
            template: Some(&template),
            capture: CAPTURE,
        }),
        scripts: &scripts,
    };
    let permit = prepare_tid(&checks, &slot, StopPlan::default())
        .admission
        .unwrap();
    let generation = || hub.inner.generation();
    let ctx = AutomationContext {
        permit: &permit,
        slot: &slot,
        clock: &clock,
        wall_now_ms: &|| 1_000,
        frame_hub: &frame_hub,
        video_generation: &generation,
        expected_video_gen: video_gen,
        controller: &controller,
        expected_controller_gen: controller_gen,
        ocr: None,
        ledger: &ledger,
        sink: &sink,
        sleeper: Some(&sleeper),
    };
    let last_reports = transport.reports().len();
    let mut blocked = || {
        Err(bdsp_automation::ports::WorkflowFailure::new(
            StopCode::MissedTrigger,
            "准备迟到",
        ))
    };
    assert_eq!(
        naming
            .run_with_checks(&ctx, Some(&mut blocked), None)
            .unwrap_err()
            .code,
        StopCode::MissedTrigger
    );
    assert_eq!(transport.reports().len(), last_reports);
    let mut fence = |_: &ecs_runtime::ScriptLocation| {
        assert_eq!(clock.now_ms(), 25);
        assert_eq!(transport.reports().len(), last_reports);
        Err(AdapterError {
            code: "MISSED_TRIGGER".into(),
            message: "首键迟到".into(),
        })
    };
    assert_eq!(
        naming.run(&ctx, Some(&mut fence)).unwrap_err().code,
        StopCode::MissedTrigger
    );
    assert!(transport.reports()[last_reports..].is_empty());
    assert!(!controller.output().lease_active);
    assert_eq!(hub.reads.load(Ordering::Relaxed), 0);

    ctx.abort_run(StopCode::MissedTrigger);
    assert_eq!(transport.reports().len(), last_reports);
}

#[test]
fn spec31_flash_header_is_only_a_deadline_in_the_shiny_slot() {
    // SPEC-14/31：同一份脚本在取名等槽没有固定等待。保留撞闪首个固定整数、未声明和显式零的差异。
    for (body, expected) in [
        ("# _闪帧 = 10\nA 1", None),
        ("_闪帧 = 0\nA 1", Some(0)),
        ("_闪帧 = +10 # 帧\nIF _闪帧 == 10\nA 1\nENDIF", Some(10)),
        (
            "FUNC 先\n_闪帧 = + 005\nENDFUNC\nFUNC 后\n_闪帧 = 6\nENDFUNC",
            Some(5),
        ),
        ("_闪帧 = 1000000\nA 1", Some(1_000_000)),
    ] {
        let bundle = ScriptBundle::standalone("两用.ecs", body);
        for slot in ["shiny", "naming", "advance"] {
            let frozen = FrozenScript::compile_for_slot(&bundle, slot).unwrap();
            let frames = if slot == "shiny" { expected } else { None };
            assert_eq!(frozen.declared_flash_frames, frames);
            assert_eq!(frozen.script_wait_frames, frames.unwrap_or_default());
        }
    }
    // SPEC-14/31：撞闪槽按首个物理写入取值。普通槽的根作用域同名只读参数仍受类型检查。
    let text = "FUNC 先\n_闪帧 = + 005\nENDFUNC\n_闪帧 = 6";
    let bundle = ScriptBundle::standalone("两用.ecs", text);
    assert_eq!(
        FrozenScript::compile(&bundle)
            .unwrap()
            .declared_flash_frames,
        Some(5)
    );
    for slot in ["naming", "advance"] {
        let error = FrozenScript::compile_for_slot(&bundle, slot).unwrap_err();
        assert!(error.message.contains("两用.ecs:2: 变量 _闪帧 是只读的"));
    }
    for rhs in ["=-1", "=1000001", "=0x10", "=60+1", "+=1", "=$变量"] {
        let text = format!("_闪帧=60\nFUNC 后写\n_闪帧{rhs}\nENDFUNC");
        let bundle = ScriptBundle::standalone("等待.ecs", text);
        let issue = FrozenScript::compile_for_slot(&bundle, "shiny").unwrap_err();
        assert!(issue.message.contains("等待.ecs:3: _闪帧"), "{issue:?}");
    }
}

#[test]
fn spec05_loop_and_action_operand_types_follow_the_lexical_scope() {
    // SPEC-05/09/30：入口、调用栈与导入库的同名量要分开。布尔判断仍能用于 IF 和 WHILE，
    // 只有次数、边界、步长和动作时长等整数位置不能接收它。动态读数不靠执行脚本猜测。
    for expr in [
        "true",
        "1 OR 0",
        "NOT 0",
        "1==1",
        "1.5",
        "1/2.0",
        "'1'",
        "[1]",
        "判断()",
        "$值",
        "[true][0]",
    ] {
        for action in [
            format!("FOR {expr}\nNEXT"),
            format!("FOR $i={expr} TO 1\nNEXT"),
            format!("FOR $i=1 TO {expr}\nNEXT"),
            format!("FOR $i=1 TO 2 STEP {expr}\nNEXT"),
            format!("WAIT {expr}"),
            format!("CALL WAIT({expr})"),
            format!("HOME {expr}"),
            format!("LS (1,2), {expr}"),
            format!("RS 45.5, {expr}"),
        ] {
            let text = format!(
                "$值=1 AND 1\n_目标帧数=100\n{action}\nFUNC 判断(): BOOL\nRETURN true\nENDFUNC"
            );
            let bundle = ScriptBundle::standalone("入口.ecs", &text);
            let result = FrozenScript::compile_for_slot(&bundle, "advance");
            assert!(result.is_err(), "{action}");
            let why = result.unwrap_err().message;
            assert!(
                why.contains("入口.ecs:3:") && why.contains("整数"),
                "{action}: {why}"
            );
        }
    }
    for text in [
        "IF true\nFOR 2\nWAIT 0\nNEXT\nENDIF\nWHILE 1 OR 0\nBREAK\nEND",
        "$时长=true\nFOR $时长=0 TO 1\nWAIT $时长\nNEXT\nIF $时长\nA 1\nENDIF",
        "$时长=true\nFUNC 计时($时长: INT)\nWAIT $时长\nENDFUNC\nCALL 计时(3)",
        "FOR 次数()\nWAIT RAND(10)\nNEXT\nFUNC 次数(): INT\nRETURN 2\nENDFUNC",
        "LS 45.5, 30\nRS (128,128), 10\nA DOWN\nA UP\nWAIT LEN('时长')",
        "IF 0\nFOR 1/0\nNEXT\nFOR $i=1 TO 2 STEP 0\nNEXT\nENDIF\nWAIT $$TIME",
        "$a=['字']+[1]\nA $a[1]",
    ] {
        let bundle = ScriptBundle::standalone("合法.ecs", format!("_目标帧数=1\n{text}"));
        FrozenScript::compile_for_slot(&bundle, "advance")
            .unwrap_or_else(|e| panic!("{text}: {e:?}"));
    }
}

#[test]
fn spec05_integer_action_arguments_are_checked_inside_expressions() {
    // SPEC-05：外层 WAIT 或 FOR 看到返回 INT 不代表内层函数、下标和运算能完成。
    // 动作在前、声明在后也必须在冻结时指出实际错误行，不能先运行 B。
    for expr in ["false", "1 OR 0", "1.0", "'2'", "[1]", "$布尔", "判断()"] {
        for action in [
            format!("FOR RAND({expr})\nNEXT"),
            format!("FOR 计时({expr})\nNEXT"),
            format!("WAIT $表[{expr}]"),
            format!("WAIT LEN($表[{expr}:1])"),
            format!("WAIT LEN($表[0:{expr}])"),
            format!("WAIT ({expr}) + 1"),
        ] {
            let text = format!(
                "$表=[1,2]\n$布尔=false\nB 100\n{action}\n_目标帧数=10\nFUNC 判断(): BOOL\nRETURN true\nENDFUNC\nFUNC 计时($n: INT): INT\nRETURN $n\nENDFUNC"
            );
            let bundle = ScriptBundle::standalone("嵌套.ecs", text);
            let result = FrozenScript::compile_for_slot(&bundle, "advance");
            assert!(result.is_err(), "{action}");
            assert!(
                result.unwrap_err().message.contains("嵌套.ecs:4:"),
                "{action}"
            );
        }
    }
}

#[test]
fn spec09_ordinary_rhs_effects_remain_visible_to_action_type_checks() {
    // SPEC-05/09：通用检查按原文保留调用对下标的影响，只有自动注入的准入另要求固定数字。
    for (slot, name) in [
        ("shiny", "_瞬移精灵槽位"),
        ("naming", "_目标帧数"),
        ("advance", "_目标帧数"),
    ] {
        for (table, good) in [("[37]+[true]", 0), ("[true]+[37]", 1)] {
            let text = format!(
                "$i=0\nFUNC 改(): INT\n$i=1\nRETURN 10\nENDFUNC\n{name}=改()\nB 37\nA ({table})[$i]"
            );
            let bundle = ScriptBundle::standalone("分槽.ecs", &text);
            let checked = FrozenScript::compile_for_slot(&bundle, slot);
            if good == 1 {
                checked.unwrap_or_else(|e| panic!("{slot} {text} {e:?}"));
            } else {
                let issue = checked.unwrap_err();
                assert!(
                    issue.message.contains("分槽.ecs:8:") && issue.message.contains("整数"),
                    "{issue:?}"
                );
            }
        }
    }
}

/// FR-48：珍钻复刻自动流程没有安装宿主 `OCR(...)` 函数；入口或导入库静态调用它时
/// 必须在冻结期拒绝（首键前零报文），不能等到发键后才报“OCR 没有宿主实现”。
#[test]
fn fr48_ocr_builtin_is_rejected_before_first_input_in_entry_and_import() {
    let counterexample = "_目标帧数 = 100\nA 1\n$s = OCR(0, 0, 1, 1, 'eng')\nB 2\n";
    let mut imported =
        ScriptBundle::standalone("入口.ecs", "IMPORT \"lib.ecs\"\n_目标帧数 = 100\nA 1\n");
    imported.libraries.push((
        "lib/lib.ecs".into(),
        ScriptBundle::standalone(
            "lib/lib.ecs",
            "FUNC 读字(): STRING\nRETURN OCR(0, 0, 1, 1, 'eng')\nENDFUNC\n",
        )
        .main,
    ));
    let cases = [
        (
            "入口反例",
            ScriptBundle::standalone("过帧.ecs", counterexample),
            "过帧.ecs:3:",
        ),
        (
            "未执行分支",
            ScriptBundle::standalone(
                "分支.ecs",
                "_目标帧数 = 100\nIF 0\n$s = ocr(0, 0, 1, 1, 'eng')\nENDIF\nA 1\n",
            ),
            "分支.ecs:3:",
        ),
        ("导入库调用", imported, "lib/lib.ecs:2:"),
    ];
    for (case, bundle, location) in cases {
        for slot in ["advance", "shiny", "naming"] {
            let error = FrozenScript::compile_for_slot(&bundle, slot).unwrap_err();
            assert!(
                error.message.contains(location) && error.message.contains("OCR"),
                "{case} / {slot}: {error:?}"
            );
        }
    }
    // 预检与启动入口共用同一份冻结结果：缺少可用的过帧脚本时拒绝且零报文。
    let transport = MockEasyConTransport::new();
    let config = HuntConfig::normalize(json!({
        "start":"capture", "target":{"species":483,"groups":[{}]}, "shinyThresholdSec":0,
        "scripts":{"advance":"过帧.ecs","shiny":"shiny.txt"}
    }))
    .unwrap();
    let template = template();
    let checks = HuntPreflight {
        request: &PreflightRequest::default(),
        devices: devices(),
        config: &config,
        version: GameVersion::Bd,
        template: Some(TemplateReadiness {
            kind: SeedKind::Normal,
            template: Some(&template),
            capture: CAPTURE,
        }),
        transition_template: None,
        scripts: &FrozenScripts::from([("shiny".into(), script("A 1"))]),
        estimated_delay: Some(0),
        delay_update_issue: None,
        existing_seed: None,
    };
    let slot = AutomationRunSlot::default();
    let admission = prepare_hunt(&checks, &slot, StopPlan::default());
    assert!(admission.admission.is_err());
    assert!(transport.reports().is_empty());
}

/// FR-65（SPEC-05 第 6 条、R.5）：数组元素赋值后必须保留其余可确定下标的类型，不能把异型拼接表
/// 或循环/分支/嵌套写后的未触及行降级为未知元素类型，也不得把无关标量误判为数组。
/// 完整预检/启动零报文回归另见 `crates/core_scenarios/tests/advance_parameters.rs`。
#[test]
fn fr65_array_element_write_preserves_other_slot_types_before_first_key() {
    let cases = [
        (
            "直写后读",
            "_目标帧数=100\n$t=[37]+[true]\n$t[0]=38\nA 30\nB $t[1]\n",
            ":5:",
        ),
        (
            "FOR循环内写后读",
            "_目标帧数=100\n$t=[37]+[true]\nFOR 2\n$t[0]=38\nNEXT\nA 30\nB $t[1]\n",
            ":7:",
        ),
        (
            "FOR循环替换整行后读未写行",
            "_目标帧数=100\n$t=[[37],[true]]\nFOR 2\n$t[0]=[38]\nNEXT\nA 30\nB $t[1][0]\n",
            ":7:",
        ),
        (
            "IF条件分支写后读",
            "_目标帧数=100\n$t=[37]+[true]\nIF RAND(2)\n$t[0]=38\nENDIF\nA 30\nB $t[1]\n",
            ":7:",
        ),
        (
            "动态外层内层局部写",
            "_目标帧数=100\n$t=[[37]+[true],[43]+[true]]\n$t[RAND(2)][0]=38\nA 30\nB $t[0][1]\n",
            ":5:",
        ),
        (
            "可证明新下标写后读",
            "_目标帧数=100\n$t=[37]+[true]\n$i=[0]\n$i[0]=1\nA 30\nB $t[$i[0]]\n",
            ":6:",
        ),
    ];
    for (name, code, line_marker) in cases {
        let bundle = ScriptBundle::standalone("数组写后读.ecs", code);
        let err = FrozenScript::compile_for_slot(&bundle, "advance")
            .expect_err(&format!("{name} 必须在冻结期拒绝"));
        assert!(
            err.message
                .contains(&format!("数组写后读.ecs{line_marker}"))
                && err.message.contains("整数"),
            "{name}: {err:?}"
        );
    }

    // 488 项属性矩阵：
    // 1) 循环次数 2/3 × 表长 2/3/4 × 穷举写行 != 读行 × {整行替换, 单元素写} × {未写行 BOOL, 未写行 INT}
    //    × {字面量 w, 等价表达式 w+0, 循环外不变量 $i=w} = 480 项；
    // 2) 1..=4 个数组行在表首或表尾拼独立 INT 39，动态下标只覆盖数组行做内层写，读独立 INT 槽 = 8 项。
    let mut checked = 0usize;
    for mode in ["literal", "add_zero", "outer_var"] {
        for loops in [2usize, 3] {
            for len in 2usize..=4 {
                for w in 0..len {
                    for r in 0..len {
                        if w == r {
                            continue;
                        }
                        for whole_row in [true, false] {
                            for read_bool in [true, false] {
                                let rows: Vec<String> = (0..len)
                                    .map(|idx| {
                                        if idx == r && read_bool {
                                            "[true]".to_owned()
                                        } else {
                                            format!("[{}]", 37 + idx)
                                        }
                                    })
                                    .collect();
                                let (prefix, idx_expr, expected_line) = match mode {
                                    "literal" => (String::new(), w.to_string(), 7usize),
                                    "add_zero" => (String::new(), format!("{w}+0"), 7usize),
                                    "outer_var" => (format!("$i={w}\n"), "$i".to_owned(), 8usize),
                                    _ => unreachable!(),
                                };
                                let write_stmt = if whole_row {
                                    format!("$t[{idx_expr}]=[38]")
                                } else {
                                    format!("$t[{idx_expr}][0]=38")
                                };
                                let code = format!(
                                    "_目标帧数=100\n{prefix}$t=[{}]\nFOR {loops}\n{write_stmt}\nNEXT\nA 30\nB $t[{r}][0]\n",
                                    rows.join(",")
                                );
                                let res = FrozenScript::compile_for_slot(
                                    &ScriptBundle::standalone("矩阵.ecs", &code),
                                    "advance",
                                );
                                if read_bool {
                                    let err = res.expect_err(&format!(
                                        "mode={mode} loops={loops} len={len} w={w} r={r} whole={whole_row} 应拒绝"
                                    ));
                                    assert!(
                                        err.message.contains(&format!("矩阵.ecs:{expected_line}:"))
                                            && err.message.contains("整数"),
                                        "{code}: {err:?}"
                                    );
                                } else {
                                    res.unwrap_or_else(|e| {
                                        panic!("mode={mode} loops={loops} len={len} w={w} r={r} whole={whole_row} 不应误拒: {e:?}")
                                    });
                                }
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    for rows in 1usize..=4 {
        let arrs: Vec<String> = (0..rows).map(|i| format!("[{}]", 37 + i)).collect();
        let arr_lit = format!("[{}]", arrs.join(","));
        for at_head in [false, true] {
            let (decl, write_expr, read_idx) = if at_head {
                (
                    format!("$t=[39]+{arr_lit}"),
                    format!("$t[1+RAND({rows})][0]=40"),
                    0usize,
                )
            } else {
                (
                    format!("$t={arr_lit}+[39]"),
                    format!("$t[RAND({rows})][0]=40"),
                    rows,
                )
            };
            let code = format!("_目标帧数=100\n{decl}\n{write_expr}\nA 30\nB $t[{read_idx}]\n");
            FrozenScript::compile_for_slot(
                &ScriptBundle::standalone("独立标量.ecs", &code),
                "advance",
            )
            .unwrap_or_else(|e| panic!("rows={rows} at_head={at_head} 不应误拒: {e:?}"));
            checked += 1;
        }
    }
    assert_eq!(checked, 488);

    // 有限计数器范围写前两行后读未写第 2 行 BOOL 必须在冻结期拒绝。
    let counter_err = FrozenScript::compile_for_slot(
        &ScriptBundle::standalone(
            "计数器写.ecs",
            "_目标帧数=100\n$t=[[37],[38],[true]]\nFOR $i=0 TO 1\n$t[$i]=[40]\nNEXT\nA 30\nB $t[2][0]\n",
        ),
        "advance",
    )
    .expect_err("FOR $i=0 TO 1 未写入第 2 行，应拒绝第 7 行 BOOL");
    assert!(
        counter_err.message.contains("计数器写.ecs:7:") && counter_err.message.contains("整数"),
        "{counter_err:?}"
    );

    // 默认工作线程冻结 100 个不同槽位循环写入不得栈溢出。
    let table = vec!["37"; 100].join(",");
    let writes = (0..100)
        .map(|k| format!("$t[{k}]=38\n"))
        .collect::<String>();
    let many_writes = format!("_目标帧数=100\n$t=[{table}]\nFOR 2\n{writes}NEXT\nA 30\nB $t[0]\n");
    FrozenScript::compile_for_slot(
        &ScriptBundle::standalone("百写.ecs", &many_writes),
        "advance",
    )
    .unwrap();

    // 合法对照：直写/循环/分支读合法整数、动态整行替换、可变下标与注入下标均通过冻结期校验。
    for (name, valid) in [
        (
            "直写整数",
            "_目标帧数=100\n$t=[37]+[true]\n$t[0]=38\nA 30\nB $t[0]\n",
        ),
        (
            "循环整数",
            "_目标帧数=100\n$t=[37]+[true]\nFOR 2\n$t[0]=38\nNEXT\nA 30\nB $t[0]\n",
        ),
        (
            "动态整行替换",
            "_目标帧数=100\n$t=[[37]+[true],[43]+[true]]\n$t[RAND(2)]=[38,39]\nA 30\nB $t[0][1]\n",
        ),
        (
            "循环内改写下标",
            "_目标帧数=100\n$i=0\n$t=[[37],[true]]\nFOR 2\n$t[$i]=[38]\n$i+=1\nNEXT\nA 30\nB $t[1][0]\n",
        ),
        (
            "注入下标",
            "_目标帧数=100\n$t=[[37],[true]]\nFOR 2\n$t[_目标帧数-100]=[38]\nNEXT\nA 30\nB $t[1][0]\n",
        ),
    ] {
        FrozenScript::compile_for_slot(
            &ScriptBundle::standalone("合法写后读.ecs", valid),
            "advance",
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}

#[test]
fn spec41_ground_species_reopen_without_a_seed_script() {
    // SPEC-41：地面定点不选测种脚本时由程序重开。没有文字识别时，从重开起步要拒绝，
    // 直接捕获仍可完成首轮。游走、地下定点，或选了却读不到时，仍按缺脚本处理。
    use ReadinessCheckStatus::{Missing, Ok, Warn};
    let template = template();
    for (species, start, picked, ocr_ready, expected) in [
        (249, "script", None, true, Ok),
        (249, "script", None, false, Missing),
        (249, "capture", None, true, Ok),
        (249, "capture", None, false, Warn),
        (249, "script", Some("丢失.txt"), true, Missing),
        (483, "script", None, true, Ok),
        (481, "script", None, true, Missing),
        (491, "script", None, true, Missing),
    ] {
        let config = HuntConfig::normalize(json!({
            "start":start, "target":{"species":species,"groups":[{}]},
            "shinyThresholdSec":0, "maxWait":1000, "range":1000,
            "scripts":{"seed":picked}
        }))
        .unwrap();
        let checks = HuntPreflight {
            request: &PreflightRequest::default(),
            devices: PreflightDevices {
                ocr_ready,
                ..devices()
            },
            config: &config,
            version: GameVersion::Sp,
            template: Some(TemplateReadiness {
                kind: SeedKind::Normal,
                template: Some(&template),
                capture: CAPTURE,
            }),
            transition_template: None,
            scripts: &FrozenScripts::new(),
            estimated_delay: Some(0),
            delay_update_issue: None,
            existing_seed: None,
        };
        let items = prepare_hunt(&checks, &AutomationRunSlot::default(), StopPlan::default()).items;
        let seed = items.iter().find(|item| item.id == "seed").unwrap();
        assert_eq!(
            seed.status, expected,
            "{species} {start} {picked:?} {ocr_ready}"
        );
    }
}

#[test]
fn spec43_ground_species_advance_without_a_script() {
    // SPEC-43：地面定点不选过帧脚本也能启动，靠文字识别认菜单。启用过场、地下定点，
    // 或选了却读不到时仍要求脚本。
    use ReadinessCheckStatus::{Missing, Ok};
    let template = template();
    for (species, picked, transition, ocr_ready, expected) in [
        (249, None, None, true, Ok),
        (483, None, None, true, Ok),
        (249, None, None, false, Missing),
        (249, Some("丢失.txt"), None, true, Missing),
        (249, None, Some("过场.txt"), true, Missing),
        (491, None, None, true, Missing),
        (488, None, None, true, Missing),
    ] {
        let config = HuntConfig::normalize(json!({
            "start":"capture", "target":{"species":species,"groups":[{}]},
            "shinyThresholdSec":0, "maxWait":300, "range":100_000, "transitionReserve":1000,
            "scripts":{"advance":picked,"transition":transition}
        }))
        .unwrap();
        let checks = HuntPreflight {
            request: &PreflightRequest::default(),
            devices: PreflightDevices {
                ocr_ready,
                ..devices()
            },
            config: &config,
            version: GameVersion::Sp,
            template: Some(TemplateReadiness {
                kind: SeedKind::Normal,
                template: Some(&template),
                capture: CAPTURE,
            }),
            transition_template: None,
            scripts: &FrozenScripts::new(),
            estimated_delay: Some(0),
            delay_update_issue: None,
            existing_seed: None,
        };
        let items = prepare_hunt(&checks, &AutomationRunSlot::default(), StopPlan::default()).items;
        let advance = items.iter().find(|item| item.id == "advance").unwrap();
        assert_eq!(
            (advance.status, advance.required),
            (expected, true),
            "{species} {picked:?} {transition:?} {ocr_ready}"
        );
    }
}

#[test]
fn spec40_park_species_start_without_a_hit_script() {
    // SPEC-40：石台宝可梦不选撞闪脚本也能启动；其他宝可梦，或选了却读不到时仍拒绝。
    let template = template();
    for (species, picked, ready) in [
        (249, None, true),
        (150, Some(" "), true),
        (249, Some("丢失.txt"), false),
        (483, None, false),
    ] {
        let config = HuntConfig::normalize(json!({
            "start":"capture", "target":{"species":species,"groups":[{}]},
            "shinyThresholdSec":0, "maxWait":1000, "range":1000,
            "scripts":{"shiny":picked}
        }))
        .unwrap();
        let checks = HuntPreflight {
            request: &PreflightRequest::default(),
            devices: devices(),
            config: &config,
            version: GameVersion::Sp,
            template: Some(TemplateReadiness {
                kind: SeedKind::Normal,
                template: Some(&template),
                capture: CAPTURE,
            }),
            transition_template: None,
            scripts: &FrozenScripts::new(),
            estimated_delay: Some(0),
            delay_update_issue: None,
            existing_seed: None,
        };
        let items = prepare_hunt(&checks, &AutomationRunSlot::default(), StopPlan::default()).items;
        let hit = items.iter().find(|item| item.id == "shiny").unwrap();
        assert_eq!(
            hit.status != ReadinessCheckStatus::Missing,
            ready,
            "{species} {picked:?} {}",
            hit.why
        );
    }
}

#[test]
fn spec42_builtin_reverse_needs_text_recognition() {
    // SPEC-42：由程序反查不缺脚本，但没有文字识别不能启动。没有开启时不检查文字识别。
    use ReadinessCheckStatus::{Missing, Ok, Warn};
    let template = template();
    for (species, auto, ocr_ready, reverse, ocr) in [
        (249, true, true, Some(Ok), Some(Ok)),
        (249, true, false, Some(Ok), Some(Missing)),
        (249, false, false, Some(Warn), None),
        (483, true, false, Some(Warn), None),
    ] {
        let config = HuntConfig::normalize(json!({
            "start":"capture", "target":{"species":species,"groups":[{}]},
            "shinyThresholdSec":0, "maxWait":1000, "range":1000, "reverseAuto":auto
        }))
        .unwrap();
        let checks = HuntPreflight {
            request: &PreflightRequest::default(),
            devices: PreflightDevices {
                ocr_ready,
                ..devices()
            },
            config: &config,
            version: GameVersion::Sp,
            template: Some(TemplateReadiness {
                kind: SeedKind::Normal,
                template: Some(&template),
                capture: CAPTURE,
            }),
            transition_template: None,
            scripts: &FrozenScripts::new(),
            estimated_delay: Some(0),
            delay_update_issue: None,
            existing_seed: None,
        };
        let items = prepare_hunt(&checks, &AutomationRunSlot::default(), StopPlan::default()).items;
        let status = |id: &str| {
            items
                .iter()
                .find(|item| item.id == id)
                .map(|item| item.status)
        };
        assert_eq!(status("reverse"), reverse, "{species} {auto} {ocr_ready}");
        assert_eq!(status("ocr"), ocr, "{species} {auto} {ocr_ready}");
    }
}
