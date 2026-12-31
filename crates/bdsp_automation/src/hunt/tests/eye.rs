//! SPEC-38：用模拟主机核对自动放大与寻找眼睛。画面由放大状态实时绘制，放大状态只受手柄报文影响。

use super::*;
use crate::hunt::eye::AROUND;
use bdsp_actions::{
    controller_port::SwitchReport,
    video_hub::{PixelFormat, PlaneLayout, RawFrame},
};
use std::time::Duration;

const W: u32 = 480;
const H: u32 = 270;

/// 主机的放大状态。位置与倍率以屏幕比例表示，关闭后仍记得上次的取值。
struct Console {
    enabled: bool,
    zoomed: bool,
    center: (f64, f64),
    scale: f64,
    handled: usize,
    homes: usize,
    seq: u64,
    /// 眨眼的眼睛与不会眨的假眼睛，以屏幕比例表示。
    eyes: Vec<(f64, f64)>,
    decoy: (f64, f64),
}

impl Console {
    /// 让当前按住的报文持续作用 `ms` 毫秒。
    fn step(&mut self, reports: &[SwitchReport], ms: f64) {
        let home = |report: &SwitchReport| report.buttons.contains(&SwitchButton::Home);
        for at in self.handled..reports.len() {
            if home(&reports[at]) && (at == 0 || !home(&reports[at - 1])) {
                self.homes += 1;
                if self.homes.is_multiple_of(2) && self.enabled {
                    self.zoomed = !self.zoomed;
                }
            }
        }
        self.handled = reports.len();
        let Some(held) = reports.last().filter(|_| self.zoomed) else {
            return;
        };
        if held.buttons.contains(&SwitchButton::X) {
            self.scale = (self.scale * 0.55_f64.powf(ms / 1_000.0)).max(0.24);
        }
        let push = |axis: u8| (f64::from(axis) - 128.0) / 127.0 * ms / 28.0;
        self.center.0 += push(held.left_stick.x) / 104.0;
        self.center.1 += push(held.left_stick.y) / 58.5;
        let half = self.scale / 2.0;
        self.center.0 = self.center.0.clamp(half, 1.0 - half);
        self.center.1 = self.center.1.clamp(half, 1.0 - half);
    }

    /// 屏幕某点的亮度，坐标以 1280×720 计。
    fn shade(&self, x: f64, y: f64, now: u64) -> u8 {
        // 每 3 秒眨一次，每次 300 毫秒。
        let shut = now % 3_000 < 300;
        let near = |(ex, ey): (f64, f64)| {
            let (dx, dy) = (x - ex * 1_280.0, y - ey * 720.0);
            (dx.abs() < 14.0 && dy.abs() < 12.0).then_some((dx, dy))
        };
        let look = |(dx, dy): (f64, f64), shut: bool| {
            let inside = (dx / 5.0).powi(2) + (dy / 7.0).powi(2) < 1.0;
            match (inside, shut) {
                (true, false) if dy < -2.0 && dx < 0.0 => 250,
                (true, false) => 40,
                (true, true) if (1.0..3.0).contains(&dy) => 90,
                _ if dx > 9.0 => 150,
                _ => 205,
            }
        };
        if let Some(at) = self.eyes.iter().find_map(|&eye| near(eye)) {
            return look(at, shut);
        }
        if let Some(at) = near(self.decoy) {
            return look(at, false);
        }
        // 背景有花纹，并随时间左右晃动，不能被当成眨眼。
        let sway = (now as f64 / 400.0).sin() * 1.5;
        let wave = ((x + sway) / 9.0).sin() * (y / 7.0).cos();
        (120.0 + wave * 45.0) as u8
    }

    fn draw(&mut self, now: u64) -> Arc<RawFrame> {
        let (scale, center) = if self.zoomed {
            (self.scale, self.center)
        } else {
            (1.0, (0.5, 0.5))
        };
        let mut bytes = Vec::with_capacity((W * H) as usize);
        for py in 0..H {
            for px in 0..W {
                let at = |p: u32, size: u32, center: f64| {
                    ((f64::from(p) + 0.5) / f64::from(size) - 0.5) * scale + center
                };
                let (x, y) = (at(px, W, center.0), at(py, H, center.1));
                bytes.push(self.shade(x * 1_280.0, y * 720.0, now));
            }
        }
        if self.zoomed {
            // 提示条在底部，右侧外框代表整个屏幕，小框代表放大的部分。
            let mut paint = |x: u32, y: u32, value: u8| bytes[(y * W + x) as usize] = value;
            for y in H - 33..H {
                for x in 0..W {
                    paint(x, y, 15);
                }
            }
            let (left, top, width, height) = (432, H - 28, 39, 21);
            for x in 0..width {
                for y in 0..height {
                    let edge = x == 0 || y == 0 || x == width - 1 || y == height - 1;
                    let inside = |p: u32, size: u32, center: f64| {
                        ((f64::from(p) + 0.5) / f64::from(size) - center).abs() <= scale / 2.0
                    };
                    if edge || (inside(x, width, center.0) && inside(y, height, center.1)) {
                        paint(left + x, top + y, if edge { 196 } else { 110 });
                    }
                }
            }
        }
        self.seq += 1;
        Arc::new(RawFrame {
            source_id: "模拟主机".into(),
            frame_id: self.seq,
            frame_seq: self.seq,
            video_generation: 1,
            captured_at_ms: now,
            width: W,
            height: H,
            pixel_format: PixelFormat::Gray8,
            planes: vec![PlaneLayout {
                offset: 0,
                stride: W as usize,
            }],
            bytes: bytes.into(),
        })
    }
}

/// 在模拟主机上运行一轮中的一段，返回结果与期间按下 HOME、X 的次数。
fn with_console<T>(
    console: Console,
    prepare: impl FnOnce(&mut HuntRunFrozen, &mut dyn FnMut(Rect) -> EyeTemplate),
    act: impl FnOnce(&mut HuntRound<'_, '_, '_>, &Mutex<Console>) -> T,
) -> (T, usize, usize) {
    let h = Harness::new();
    let video = Arc::new(LatestFrameHub::new(NonZeroUsize::MIN));
    let frames: Arc<dyn FrameHub> = video.clone();
    let console = Mutex::new(console);
    let drawn = Mutex::new(0);
    let sleep = |duration: Duration, _: &arbiter::CancelToken| {
        h.now.advance_by(duration);
        let now = h.now.now_ms();
        let mut console = console.lock().unwrap();
        console.step(&h.transport.reports(), duration.as_secs_f64() * 1_000.0);
        let mut drawn = drawn.lock().unwrap();
        if now >= *drawn + 100 {
            *drawn = now;
            video.publish(console.draw(now)).unwrap();
        }
    };
    let mut ctx = h.context(&sleep);
    ctx.frame_hub = &frames;
    let provider = Provider::default();
    let mut run = fixture_run(
        ctx.expected_video_gen,
        ctx.expected_controller_gen,
        LoopMode::Once,
    );
    prepare(&mut run, &mut |region| {
        // 取睁眼的一刻。
        let frame = console.lock().unwrap().draw(1_500);
        let view = run_kit::timing::frame_image(&frame).unwrap();
        EyeTemplate::new(view.crop_gray(region).unwrap()).unwrap()
    });
    let runner = HuntRunner::new(run, &provider);
    let key = RoundKey::new(ctx.permit.run_id(), 1);
    let mut round = start_search(&runner, &ctx, &key);
    let base = h.transport.reports().len();
    let result = act(&mut round, &console);
    let presses = |button| {
        let reports = h.transport.reports();
        let held = |at: usize| reports[at].buttons.contains(&button);
        (base..reports.len())
            .filter(|&at| held(at) && !held(at - 1))
            .count()
    };
    (
        result,
        presses(SwitchButton::Home),
        presses(SwitchButton::X),
    )
}

fn console(eyes: &[(f64, f64)]) -> Console {
    Console {
        enabled: true,
        zoomed: false,
        center: (0.5, 0.5),
        scale: 0.62,
        handled: 0,
        homes: 0,
        seq: 1_000,
        eyes: eyes.to_vec(),
        decoy: (0.5, 0.56),
    }
}

/// 识别区中心换算回屏幕位置，须落在期望的眼睛上。
fn assert_on(round: &HuntRound<'_, '_, '_>, console: &Mutex<Console>, eye: (f64, f64)) {
    let found = round.eye(false);
    let Rect {
        x,
        y,
        width,
        height,
    } = found.capture.region;
    let console = console.lock().unwrap();
    let (scale, center) = if console.zoomed {
        (console.scale, console.center)
    } else {
        (1.0, (0.5, 0.5))
    };
    let at = |start: u32, size: u32, whole: u32, center: f64| {
        ((f64::from(start) + f64::from(size) / 2.0) / f64::from(whole) - 0.5) * scale + center
    };
    let (sx, sy) = (at(x, width, W, center.0), at(y, height, H, center.1));
    assert!(
        (sx - eye.0).abs() < 0.008 && (sy - eye.1).abs() < 0.014,
        "识别区在 ({sx:.3}, {sy:.3})，眼睛在 {eye:?}"
    );
    assert!(found.template.is_some());
}

#[test]
fn spec38_opens_zoom_and_builds_a_template_without_any_setup() {
    // 主机上次停在别处、倍率也不是最大。
    let mut start = console(&[(0.49, 0.47)]);
    start.center = (0.35, 0.6);
    let ((), home, x) = with_console(
        start,
        |run, _| run.prepared.seed.template = None,
        |round, console| {
            assert!(round.ready_eye(false).unwrap());
            assert_on(round, console, (0.49, 0.47));
            assert!(console.lock().unwrap().scale < 0.26);
            // 模板随即可用，不再发任何按键。
            assert!(round.ready_eye(false).unwrap() && round.eye_proven(false));
        },
    );
    assert_eq!(home, 2);
    assert!(x > 0);
}

#[test]
fn spec38_keeps_an_open_zoom_and_searches_around_the_center() {
    // 已经放大时双按 HOME 会退出，因此一次也不能按。眼睛不在中央的画面里，要移动去找。
    let mut start = console(&[(0.5, 0.31)]);
    start.zoomed = true;
    let ((), home, _) = with_console(
        start,
        |run, _| run.prepared.seed.template = None,
        |round, console| {
            assert!(round.ready_eye(false).unwrap());
            assert_on(round, console, (0.5, 0.31));
        },
    );
    assert_eq!(home, 0);
}

#[test]
fn spec38_goes_straight_to_the_eyes_at_the_park() {
    // 实机反例：放大框停在石台上方，画面里只有花纹。石台前眼睛在画面高度约 76% 处，
    // 从屏幕中央往四周看都会把它压在边上。
    let eye = (0.5, 548.0 / 720.0);
    for zoomed in [true, false] {
        let mut start = console(&[eye]);
        start.zoomed = zoomed;
        (start.center, start.scale) = ((0.5, 0.25), 0.25);
        with_console(
            start,
            |run, sample| {
                run.config.target.species = 249;
                if !zoomed {
                    run.prepared.seed.template = None;
                    return;
                }
                // 模板碰巧取自这片花纹，对得上也不能留在原处。
                let region = Rect {
                    x: 235,
                    y: 130,
                    width: 10,
                    height: 10,
                };
                run.prepared.seed.template = Some(sample(region));
                run.prepared.seed.capture.region = region;
                run.prepared.seed.capture.threshold = 0.99;
            },
            |round, console| {
                let start = round.ctx.now_sec();
                assert!(round.ready_eye(false).unwrap());
                assert_on(round, console, eye);
                // 第一处就看到，没有去别处找。
                assert!(round.ctx.now_sec() - start < 45.0);
                let console = console.lock().unwrap();
                assert!(
                    (console.center.1 - eye.1).abs() < 0.03,
                    "{:?}",
                    console.center
                );
            },
        );
    }
}

#[test]
fn spec38_views_cover_the_middle_of_the_screen() {
    // 其他地面定点不知道人物在哪。放到最大只看得到四分之一，依次看过的几处须连成一片，
    // 眼睛不能总压在边上，否则怎么看都认不出。
    for step in 28..=86 {
        let eye = f64::from(step) / 100.0;
        let seen = std::iter::once(&(0.0, 0.0))
            .chain(&AROUND)
            .filter(|(dx, _)| *dx == 0.0)
            .any(|(_, dy)| {
                let center = (0.5 + dy).clamp(0.125, 0.875);
                (eye - center).abs() <= 0.125 - 0.015
            });
        assert!(seen, "眼睛在 {eye} 处");
    }
}

#[test]
fn spec38_stops_with_guidance_when_zoom_is_disabled() {
    let mut start = console(&[(0.5, 0.5)]);
    start.enabled = false;
    let (error, home, x) = with_console(
        start,
        |run, _| run.prepared.seed.template = None,
        |round, _| round.ready_eye(false).unwrap_err(),
    );
    assert!(error.message.contains("开启“缩放”"), "{error:?}");
    assert_eq!((home, x), (2, 0));
}

#[test]
fn spec38_a_matching_template_leaves_the_view_untouched() {
    let ((), home, x) = with_console(
        console(&[(0.5, 0.5)]),
        |run, sample| {
            let region = Rect {
                x: 235,
                y: 130,
                width: 10,
                height: 10,
            };
            run.prepared.seed.template = Some(sample(region));
            run.prepared.seed.capture.region = region;
        },
        |round, _| assert!(round.ready_eye(false).unwrap() && !round.eye_proven(false)),
    );
    assert_eq!((home, x), (0, 0));
}

#[test]
fn spec38_replaces_a_look_alike_that_never_blinks() {
    // 模板对得上画面，但框住的是不会眨的假眼睛。
    let mut start = console(&[(0.5, 0.45)]);
    start.zoomed = true;
    start.scale = 0.25;
    let ((), home, x) = with_console(
        start,
        |run, sample| {
            // 假眼睛在屏幕 (0.5, 0.56)，放大四倍后中心约在 (240, 200)。
            let region = Rect {
                x: 228,
                y: 187,
                width: 24,
                height: 26,
            };
            run.prepared.seed.template = Some(sample(region));
            run.prepared.seed.capture.region = region;
        },
        |round, console| {
            assert!(round.ready_eye(false).unwrap());
            assert!(round.recheck_eye(false).unwrap());
            assert_on(round, console, (0.5, 0.45));
        },
    );
    // 原地就能看出来，不需要动画面。
    assert_eq!((home, x), (0, 0));
}

#[test]
fn spec38_starter_watches_the_rival_instead_of_the_trainer() {
    // 主角与劲敌各眨各的，御三家只能认劲敌。
    let rival = (0.573, 0.472);
    let ((), _, _) = with_console(
        console(&[(0.513, 0.465), rival]),
        |run, _| {
            run.prepared.seed.template = None;
            run.recipe = HuntRecipe::Managed(ManagedRecipe::from_species(387).unwrap());
        },
        |round, console| {
            assert!(round.ready_eye(false).unwrap());
            assert_on(round, console, rival);
        },
    );
}
