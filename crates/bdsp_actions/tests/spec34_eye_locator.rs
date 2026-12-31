//! SPEC-34：用实机截图核对官方模板的适用范围，并回放自动定位与眨眼确认。

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use bdsp_actions::{
    blink::EyeTemplate,
    eye_locator::{eye_score, find_munchlax_eye, locate_munchlax_eye, scale_to_frame},
    video_hub::{FrameHub, PixelFormat, PlaneLayout, RawFrame, VideoError},
    vision_ops::pixel::{Rect, RgbaImage, decode_image},
};
use run_kit::timing::{ActionClock, ActionContext, FrameCursor};

/// 官方 `config_munchlax.json` 的识别区与阈值，按 1280×720 画面标定。
const OFFICIAL: Rect = Rect {
    x: 487,
    y: 446,
    width: 32,
    height: 44,
};
const THRESHOLD: f64 = 0.85;

fn root(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn official() -> EyeTemplate {
    let path = root("../../third_party/Project_Xs_CHN/images/munchlax/eye.png");
    EyeTemplate::new(decode_image(&fs::read(path).unwrap()).unwrap().to_gray()).unwrap()
}

fn frame(image: RgbaImage) -> RawFrame {
    let (width, height) = (image.width(), image.height());
    RawFrame {
        source_id: "eye".into(),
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

fn shot(name: &str) -> RawFrame {
    let path = root("tests/fixtures/munchlax_eye").join(format!("{name}.jpg"));
    frame(decode_image(&fs::read(path).unwrap()).unwrap())
}

/// 四周加黑边，模拟采集画面没有铺满。
fn padded(source: &RawFrame, x: u32, y: u32) -> RawFrame {
    let (width, height) = (source.width + 2 * x, source.height + 2 * y);
    let mut bytes = vec![0; (width * height * 4) as usize];
    let row = source.width as usize * 4;
    for line in 0..source.height as usize {
        let to = ((line + y as usize) * width as usize + x as usize) * 4;
        bytes[to..to + row].copy_from_slice(&source.bytes[line * row..(line + 1) * row]);
    }
    frame(RgbaImage::new(width, height, bytes).unwrap())
}

#[test]
fn spec34_official_template_fits_720p_but_not_1080p() {
    let eye = official();
    assert!(eye_score(&shot("open_720"), &eye, OFFICIAL).unwrap() > 0.95);
    for closed in ["closed_720", "half_720"] {
        assert!(eye_score(&shot(closed), &eye, OFFICIAL).unwrap() < 0.7);
    }
    // 反例：同一画面换成 1080 行后，官方识别区落在别处。
    assert!(eye_score(&shot("open_1080"), &eye, OFFICIAL).unwrap() < THRESHOLD);
    // 按画面大小换算后可直接使用，睁眼与闭眼仍分得开。
    let (scaled, region) = scale_to_frame(&eye, OFFICIAL, (1920, 1080))
        .unwrap()
        .unwrap();
    let score = |name| eye_score(&shot(name), &scaled, region).unwrap();
    assert!(score("open_1080") > 0.95, "{}", score("open_1080"));
    assert!(score("closed_1080") < 0.7 && score("half_1080") < 0.7);
    assert!(
        scale_to_frame(&eye, OFFICIAL, (1280, 720))
            .unwrap()
            .is_none()
    );
}

#[test]
fn spec34_temporary_template_separates_open_and_closed_eyes() {
    let eye = official();
    for (size, center) in [("720", (501, 471)), ("1080", (752, 707))] {
        let open = shot(&format!("open_{size}"));
        let found = find_munchlax_eye(&open, &eye).unwrap().expect(size);
        let hit = (
            found.region.x + found.region.width / 2,
            found.region.y + found.region.height / 2,
        );
        assert!(
            hit.0.abs_diff(center.0) <= 4 && hit.1.abs_diff(center.1) <= 4,
            "{size}：{hit:?} {}",
            found.score
        );
        assert!(eye_score(&open, &found.template, found.region).unwrap() > 0.99);
        for state in ["closed", "half"] {
            let frame = shot(&format!("{state}_{size}"));
            let score = eye_score(&frame, &found.template, found.region).unwrap();
            assert!(score < THRESHOLD - 0.1, "{state}_{size}：{score}");
            // 闭眼时不能从别处截出模板。
            assert!(
                find_munchlax_eye(&frame, &eye).unwrap().is_none(),
                "{state}_{size}"
            );
        }
        // 截出的模板可以再当样本用，玩家自己截的模板也走同一条路。
        assert!(find_munchlax_eye(&open, &found.template).unwrap().is_some());
    }
}

#[test]
fn spec34_finds_the_eye_with_black_borders() {
    let eye = official();
    for (x, y) in [(64, 36), (0, 40), (107, 0)] {
        let open = padded(&shot("open_1080"), x, y);
        let found = find_munchlax_eye(&open, &eye)
            .unwrap()
            .expect("加黑边后仍能找到");
        let center = (752 + x, 707 + y);
        assert!((found.region.x + found.region.width / 2).abs_diff(center.0) <= 6);
        assert!((found.region.y + found.region.height / 2).abs_diff(center.1) <= 6);
    }
}

/// 每 100 毫秒一帧，`blink_at` 起的 700 毫秒为闭眼。没有眨眼时眼睛一直睁着。
struct Screen {
    clock: Arc<AtomicU64>,
    open: RawFrame,
    closed: RawFrame,
    blink_at: Option<u64>,
}

impl FrameHub for Screen {
    fn publish(&self, _: Arc<RawFrame>) -> Result<(), VideoError> {
        unreachable!()
    }

    fn latest(&self, _: u64) -> Result<Arc<RawFrame>, VideoError> {
        let now = self.clock.load(Relaxed) / 100 * 100;
        let closed = self
            .blink_at
            .is_some_and(|at| (at..at + 700).contains(&now));
        let mut frame = if closed { &self.closed } else { &self.open }.clone();
        frame.frame_seq = now / 100 + 1;
        frame.frame_id = frame.frame_seq;
        frame.captured_at_ms = now;
        Ok(Arc::new(frame))
    }
}

struct Time(Arc<AtomicU64>);

impl ActionClock for Time {
    fn now_ms(&self) -> u64 {
        self.0.load(Relaxed)
    }

    fn sleep(&self, duration: Duration) {
        self.0
            .fetch_add(duration.as_millis().max(1) as u64, Relaxed);
    }
}

#[test]
fn spec34_only_a_blinking_match_becomes_the_temporary_template() {
    let eye = official();
    // 起步时正闭眼、稍后才眨、始终不眨。
    for (blink_at, found) in [(Some(0), false), (Some(4_000), true), (None, false)] {
        let clock = Arc::new(AtomicU64::new(0));
        let hub = Screen {
            clock: clock.clone(),
            open: shot("open_720"),
            closed: shot("closed_720"),
            blink_at,
        };
        let time = Time(clock);
        let result = locate_munchlax_eye(
            ActionContext::new(&time, &|| false),
            &mut FrameCursor::new(&hub, 1),
            &eye,
            THRESHOLD,
        )
        .unwrap();
        assert_eq!(result.is_some(), found, "{blink_at:?}");
    }
}
