//! 失败原因会原样显示在停机报告、时间线、日志和设备浮层中。这里逐一核对底层错误的说明：
//! 必须是可读的中文，不含错误码、类型名和调试格式，并且同一类型里各句互不相同。
//! 机器可读的代码另由 `code` 字段携带。

use std::collections::BTreeSet;

use arbiter::AdmissionError;
use bdsp_actions::{blink::BlinkActionError, ocr_panels::PanelOcrError, zoom::ZoomError};
use bdsp_rng::{blink::BlinkError, generator::ScanError};
use controller_port::ControllerError;
use run_kit::timing::ActionError;
use video_hub::{RectPx, VideoError};
use vision_ops::{ocr::OcrError, pixel::PixelError, template::TemplateError};

/// 说明中允许出现的拉丁字母词，均为界面通用的术语。
const TERMS: [&str; 4] = ["Switch", "Seed", "HOME", "OCR"];

fn assert_readable(text: &str) {
    assert!(
        text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
        "没有中文说明：{text}"
    );
    let rest = TERMS
        .iter()
        .fold(text.to_owned(), |rest, term| rest.replace(term, ""));
    assert!(
        !rest.chars().any(|c| c.is_ascii_alphabetic() || c == '_'),
        "含有内部名称：{text}"
    );
}

/// 列出一个错误类型的全部成员，左边是样本，右边是对应的模式。`match` 必须穷尽：
/// 新增成员时此处编译失败，提醒把它补进清单。
macro_rules! every {
    ($($sample:expr => $pattern:pat),+ $(,)?) => {{
        $(assert!(matches!($sample, $pattern), "样本与模式不对应");)+
        let all = vec![$($sample),+];
        for item in &all {
            match item {
                $($pattern => {})+
            }
        }
        all
    }};
}

fn video_errors() -> Vec<VideoError> {
    use VideoError::*;
    every![
        FrameExpired => FrameExpired,
        StaleFrame => StaleFrame,
        InvalidFrame => InvalidFrame,
        NoFrames => NoFrames,
        NoFramesTimeout(5) => NoFramesTimeout(_),
        SourceLost => SourceLost,
        WindowMinimized => WindowMinimized,
        WindowClosed => WindowClosed,
        StopTimedOut => StopTimedOut,
        Backend("设备拒绝访问".into()) => Backend(_),
    ]
}

fn controller_errors() -> Vec<ControllerError> {
    use ControllerError::*;
    every![
        ControllerLost => ControllerLost,
        LeaseExpired => LeaseExpired,
        Busy => Busy,
        TimedOut => TimedOut,
        Withheld => Withheld,
        WriteFailed("拒绝访问".into()) => WriteFailed(_),
    ]
}

fn blink_errors() -> Vec<BlinkError> {
    use BlinkError::*;
    every![
        InvalidObservation => InvalidObservation,
        Underdetermined => Underdetermined,
        Inconsistent => Inconsistent,
    ]
}

fn pixel_errors() -> Vec<PixelError> {
    use PixelError::*;
    every![
        InvalidLayout => InvalidLayout,
        InvalidRegion => InvalidRegion,
        InvalidHsvRange => InvalidHsvRange,
        Conversion("画面格式不受支持".into()) => Conversion(_),
        Codec("图片无法解码".into()) => Codec(_),
    ]
}

fn ocr_errors() -> Vec<OcrError> {
    use OcrError::*;
    every![
        ModelNotFound { path: "识别模型".into() } => ModelNotFound { .. },
        ModelIo { path: "识别模型".into(), message: "拒绝访问".into() } => ModelIo { .. },
        Runtime("内存不足".into()) => Runtime(_),
        Inference("内存不足".into()) => Inference(_),
        InvalidOptions => InvalidOptions,
        Unreadable => Unreadable,
        Cancelled => Cancelled,
        Busy => Busy,
        WorkerStopped => WorkerStopped,
    ]
}

/// 逐句检查一个错误类型的全部说明。
fn check<T: ToString>(errors: Vec<T>) {
    let texts: Vec<String> = errors.iter().map(ToString::to_string).collect();
    texts.iter().for_each(|text| assert_readable(text));
    // SPEC-06：玩家凭这句话分辨故障，同一类型的两种原因不能写成同一句。
    assert_eq!(
        texts.iter().collect::<BTreeSet<_>>().len(),
        texts.len(),
        "有两种原因写成了同一句：{texts:?}"
    );
}

#[test]
fn every_failure_reason_is_readable_and_distinct_chinese_text() {
    check(video_errors());
    check(controller_errors());
    check(blink_errors());
    check(pixel_errors());
    check(ocr_errors());
    check(every![
        ScanError::InvalidRequest => ScanError::InvalidRequest,
        ScanError::Cancelled => ScanError::Cancelled,
    ]);
    check(every![
        AdmissionError::Closed => AdmissionError::Closed,
        AdmissionError::AutomationBusy => AdmissionError::AutomationBusy,
        AdmissionError::InteractiveBusy => AdmissionError::InteractiveBusy,
        AdmissionError::IdExhausted => AdmissionError::IdExhausted,
    ]);
    check(every![
        TemplateError::LowTexture { variance: 0.25 } => TemplateError::LowTexture { .. },
        TemplateError::TemplateTooLarge => TemplateError::TemplateTooLarge,
        TemplateError::ImageTooLarge => TemplateError::ImageTooLarge,
    ]);
    check(every![
        ActionError::Cancelled => ActionError::Cancelled,
        ActionError::TimedOut => ActionError::TimedOut,
        ActionError::Video(VideoError::SourceLost) => ActionError::Video(_),
        ActionError::Pixel(PixelError::InvalidRegion) => ActionError::Pixel(_),
        ActionError::Controller(ControllerError::Busy) => ActionError::Controller(_),
    ]);
    check(every![
        BlinkActionError::Action(ActionError::TimedOut) => BlinkActionError::Action(_),
        BlinkActionError::Template(TemplateError::ImageTooLarge) => BlinkActionError::Template(_),
        BlinkActionError::Solver(BlinkError::Inconsistent) => BlinkActionError::Solver(_),
        BlinkActionError::InvalidConfig => BlinkActionError::InvalidConfig,
        BlinkActionError::InvalidRegion("眼睛范围超出画面".into()) => BlinkActionError::InvalidRegion(_),
        BlinkActionError::ReidentifyNotFound => BlinkActionError::ReidentifyNotFound,
    ]);
    check(every![
        PanelOcrError::Cancelled => PanelOcrError::Cancelled,
        PanelOcrError::InvalidRegion(RectPx { x: 1900, y: 1000, w: 200, h: 100 }) => PanelOcrError::InvalidRegion(_),
        PanelOcrError::Video(VideoError::NoFrames) => PanelOcrError::Video(_),
        PanelOcrError::Image(PixelError::InvalidRegion) => PanelOcrError::Image(_),
        PanelOcrError::Ocr(OcrError::Busy) => PanelOcrError::Ocr(_),
        PanelOcrError::TimedOut => PanelOcrError::TimedOut,
        PanelOcrError::StaleFrame => PanelOcrError::StaleFrame,
        PanelOcrError::VideoChanged => PanelOcrError::VideoChanged,
        PanelOcrError::Navigation("手柄正被占用".into()) => PanelOcrError::Navigation(_),
        PanelOcrError::StatsUnreadable => PanelOcrError::StatsUnreadable,
    ]);
    check(every![
        ZoomError::Action(ActionError::TimedOut) => ZoomError::Action(_),
        ZoomError::Ocr(OcrError::Unreadable) => ZoomError::Ocr(_),
        ZoomError::StillZoomed => ZoomError::StillZoomed,
        ZoomError::VerificationTimedOut => ZoomError::VerificationTimedOut,
    ]);
}

#[test]
fn reasons_stay_readable_after_each_layer_wraps_them() {
    for error in video_errors() {
        assert_readable(&ActionError::Video(error.clone()).to_string());
        assert_readable(&PanelOcrError::Video(error).to_string());
    }
    for error in controller_errors() {
        assert_readable(&BlinkActionError::from(ActionError::Controller(error)).to_string());
    }
    // 首个实机反例：求解落空时曾显示「眨眼求解失败：Inconsistent」。
    for error in blink_errors() {
        assert_readable(&BlinkActionError::Solver(error).to_string());
    }
    for error in pixel_errors() {
        assert_readable(&PanelOcrError::Image(error).to_string());
    }
    for error in ocr_errors() {
        assert_readable(&ZoomError::Ocr(error.clone()).to_string());
        assert_readable(&PanelOcrError::Ocr(error).to_string());
    }
}

#[test]
fn the_check_itself_rejects_codes_and_debug_output() {
    // 改写前的真实文案，确认上面的检查确实拦得住。
    for old in [
        "CONTROLLER_LOST",
        "视频采集故障：SOURCE_LOST",
        "眨眼求解失败：Inconsistent",
        "识别区域无效：RectPx { x: 0, y: 0, w: 0, h: 0 }",
    ] {
        assert!(
            std::panic::catch_unwind(|| assert_readable(old)).is_err(),
            "{old}"
        );
    }
}
