//! SPEC-33：用实机截图和真实 OCR 模型核对开局画面归类。

use std::{env, fs, path::PathBuf};

use bdsp_actions::{
    video_hub::{PixelFormat, PlaneLayout, RawFrame},
    vision_ops::{
        ocr::{OcrBackend, OrtPaddleOcrEngine},
        pixel::{RgbaImage, decode_image},
    },
};
use bdsp_automation::opening::{Screen, recognize_screen};

fn frame(image: RgbaImage) -> RawFrame {
    let (width, height) = (image.width(), image.height());
    RawFrame {
        source_id: "opening".into(),
        frame_id: 1,
        frame_seq: 1,
        video_generation: 1,
        captured_at_ms: 0,
        width,
        height,
        pixel_format: PixelFormat::Rgba8,
        planes: vec![PlaneLayout {
            offset: 0,
            stride: width as usize * 4,
        }],
        bytes: image.into_bytes().into(),
    }
}

/// 测试模型目录含 `det.onnx`、`rec.onnx`、`dict.txt` 和 `onnxruntime.dll`。
/// 截图为 1280×720，头像、用户名和其他软件的封面已涂灰。
#[test]
#[ignore = "需要真实 OCR 模型：设置 VISION_TEST_MODEL_DIR"]
fn spec33_real_screens_are_recognized_at_common_capture_sizes() {
    let models = PathBuf::from(env::var_os("VISION_TEST_MODEL_DIR").expect("模型目录"));
    let ocr = OrtPaddleOcrEngine::open(&models, models.join("onnxruntime.dll"), OcrBackend::Cpu)
        .expect("加载 OCR 模型");
    let shots = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opening");
    let dialog = |text: &str| Screen::Dialog(text.into());
    for (name, expected) in [
        ("home", Screen::Home("宝可梦明亮珍珠".into())),
        // 光标在“设置”等按钮上时底栏没有“开始”，不能按 A。
        ("home_settings", Screen::Unknown),
        ("settings", Screen::Unknown),
        ("close_prompt", Screen::Running),
        ("select_user", Screen::SelectUser("abc".into())),
        ("black", Screen::Unknown),
        ("language_typing", Screen::Unknown),
        ("select_language", Screen::SelectLanguage),
        // 问句已出现而“是／否”未弹出。
        ("confirm_typing", Screen::Unknown),
        ("confirm_language", Screen::ConfirmLanguage),
        ("first_line", dialog("唔嗯你来了啊")),
        (
            "long_line",
            dialog("在这个世界上到处都生活着许多叫做宝可梦的神奇生物"),
        ),
        ("goal", dialog("好了差不多该聊聊你的事了")),
    ] {
        let image = decode_image(&fs::read(shots.join(format!("{name}.jpg"))).unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080), (960, 540)] {
            let image = image.resize_box(width, height).unwrap();
            let seen = recognize_screen(&frame(image), &ocr).unwrap();
            assert_eq!(seen, expected, "{name} {width}×{height}");
        }
    }
}
