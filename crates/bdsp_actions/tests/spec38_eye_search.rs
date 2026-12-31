//! SPEC-38：用实机截图核对放大指示框的读数，并回放按眨眼寻找眼睛。

use std::{fs, path::PathBuf};

use bdsp_actions::{
    blink_locator::{BlinkLocator, BlinkingEye},
    eye_locator::eye_score,
    video_hub::{PixelFormat, PlaneLayout, RawFrame},
    vision_ops::pixel::{RgbaImage, decode_image},
    zoom_control::{ZoomView, read_zoom_view},
};

fn image(path: &str) -> RgbaImage {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    decode_image(&fs::read(path).unwrap()).unwrap()
}

fn frame(image: RgbaImage, at: u64) -> RawFrame {
    let (width, height) = (image.width(), image.height());
    RawFrame {
        source_id: "eye".into(),
        frame_id: 1,
        frame_seq: 1,
        video_generation: 1,
        captured_at_ms: at,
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

fn zoom(path: &str) -> Option<ZoomView> {
    read_zoom_view(&frame(image(path), 0)).unwrap()
}

#[test]
fn spec38_reads_the_zoom_indicator_of_real_screens() {
    let near = |view: Option<ZoomView>, x: f64, y: f64, scale: f64| {
        let view = view.expect("应读出指示框");
        assert!(
            (view.center.0 - x).abs() < 0.03
                && (view.center.1 - y).abs() < 0.03
                && (view.scale - scale).abs() < 0.03,
            "{view:?}"
        );
    };
    near(
        zoom("tests/fixtures/eye_search/zoom_small.jpg"),
        0.5,
        0.5,
        0.62,
    );
    near(
        zoom("tests/fixtures/eye_search/zoom_a.jpg"),
        0.505,
        0.5,
        0.37,
    );
    near(
        zoom("tests/fixtures/eye_search/zoom_b.jpg"),
        0.79,
        0.23,
        0.24,
    );
}

#[test]
fn spec38_unzoomed_game_screens_are_never_read_as_zoomed() {
    // 误认成已放大会使程序不去打开放大，漏认则会多按一次双 HOME 把放大关掉。
    for name in ["open_720", "open_1080", "closed_720", "closed_1080"] {
        let path = format!("tests/fixtures/munchlax_eye/{name}.jpg");
        assert_eq!(zoom(&path), None, "{name}");
    }
}

/// 放大到最大倍率时的劲敌，人物与倍率均取自实机截图。
fn rival(name: &str, at: u64) -> RawFrame {
    let path = format!("tests/fixtures/eye_search/rival_{name}.jpg");
    frame(image(&path).resize_box(640, 360).unwrap(), at)
}

/// 每 100 毫秒一帧，逢 `blinks` 中的时刻播放一次闭眼到睁开。
fn replay(locator: &mut BlinkLocator, blinks: &[u64], until: u64) -> Option<(u64, BlinkingEye)> {
    for at in (0..until).step_by(100) {
        let name = match blinks
            .iter()
            .find(|&&from| (from..from + 200).contains(&at))
        {
            Some(&from) if at == from => "001834",
            Some(_) => "001956",
            None => ["001723", "002068", "008023"][(at / 1_000 % 3) as usize],
        };
        if let Some(eye) = locator.push(&rival(name, at)).unwrap() {
            return Some((at, eye));
        }
    }
    None
}

#[test]
fn spec38_two_real_blinks_become_a_template_that_tells_open_from_closed() {
    let mut locator = BlinkLocator::new((0.5, 0.5), 0.3);
    let (at, eye) = replay(&mut locator, &[1_500, 4_000], 10_000).expect("应找到眼睛");
    assert!(
        (7_500..8_500).contains(&at),
        "第二次眨眼之后，且看满六秒才能确认：{at}"
    );
    // 靠近睁眼一侧，只拍到半闭的一瞬也能记到。
    assert!((0.75..=0.9).contains(&eye.threshold), "{}", eye.threshold);
    let score = |name| eye_score(&rival(name, 0), &eye.template, eye.region).unwrap();
    for name in ["001723", "002068", "004874", "005103", "008023"] {
        assert!(score(name) >= eye.threshold, "{name} 是睁眼");
    }
    // 测种只把 0.01 以上、阈值以下的得分当作闭眼。
    for name in ["001834", "004993"] {
        let score = score(name);
        assert!(
            (0.01..eye.threshold).contains(&score),
            "{name} 是闭眼：{score}"
        );
    }
}

#[test]
fn spec38_breathing_one_blink_or_a_far_target_is_not_enough() {
    let far = |blinks: &[u64], expected| {
        replay(&mut BlinkLocator::new(expected, 0.12), blinks, 10_000).is_some()
    };
    assert!(!far(&[], (0.5, 0.5)), "头发和衣服晃动不是眨眼");
    assert!(!far(&[1_500], (0.5, 0.5)), "只眨一次还不能确认");
    assert!(!far(&[1_500, 4_000], (0.1, 0.1)), "离要看的人物太远");
}

#[test]
fn spec38_a_breathing_hat_is_never_taken_for_eyes() {
    // 实机反例：石台前主角的帽檐随呼吸起伏，每次近一秒对不上，
    // 只看几秒会凑够两次“变了又恢复”，认成眼睛。眼睛在这组画面的正中。
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/eye_search/breath");
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let frames: Vec<_> = names
        .iter()
        .map(|name| {
            let at = name.trim_end_matches(".jpg").parse().unwrap();
            frame(
                image(&format!("tests/fixtures/eye_search/breath/{name}")),
                at,
            )
        })
        .collect();
    assert!(frames.len() > 60);
    for skip in (0..40).step_by(5) {
        let mut locator = BlinkLocator::new((0.5, 0.5), 0.37);
        for frame in &frames[skip..] {
            if let Some(eye) = locator.push(frame).unwrap() {
                let middle = f64::from(eye.region.y) + f64::from(eye.region.height) / 2.0;
                assert!(
                    (middle / f64::from(frame.height) - 0.5).abs() < 0.06,
                    "从第 {skip} 帧看起，在 {} 误认：{:?}",
                    frame.captured_at_ms,
                    eye.region
                );
                break;
            }
        }
    }
}
