use super::*;
use bdsp_actions::{
    video_hub::{PixelFormat, PlaneLayout},
    vision_ops::{
        ocr::{OcrBackend, OrtPaddleOcrEngine},
        pixel::decode_image,
    },
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Game,
    Desk {
        running: bool,
        prompt: bool,
    },
    User,
    /// 启动与片头，按 A 可提前结束。
    Intro,
    Title,
    Loading,
    Room,
    Items,
    First,
    Second,
}

/// 按随机快慢推进的主机。石台前按到 A、没有弹出道具圈就按方向，都算失败。
struct Host {
    random: u64,
    now: u64,
    at: At,
    /// 切换画面的时刻，之前显示 `cover`。
    ready: u64,
    cover: View,
    ends: u64,
    lossy: bool,
    /// 启动最长多久，单位毫秒。
    slow: u64,
    crashes: u32,
    rod_works: bool,
    homes: u32,
    warnings: usize,
}

const ROD: Key = Key::Right;

impl Host {
    fn new(seed: u64) -> Self {
        Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            at: At::Game,
            ready: 0,
            cover: View::Dark,
            ends: 0,
            lossy: seed % 2 == 1,
            slow: 30_000,
            crashes: 0,
            rod_works: true,
            homes: 0,
            warnings: 0,
        }
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn go(&mut self, at: At, busy: u64, cover: View) {
        self.at = at;
        self.ready = self.now + busy;
        self.cover = cover;
    }

    fn pass(&mut self, ms: u64) {
        self.now += ms;
        if self.now < self.ready {
            return;
        }
        if self.at == At::Intro && self.crashes > 0 {
            self.crashes -= 1;
            let busy = 1_000 + self.below(3_000);
            let desk = At::Desk {
                running: false,
                prompt: false,
            };
            self.go(desk, busy, View::Other(Screen::Unknown));
        } else if self.at == At::Intro && self.now >= self.ends {
            // 标题先闪亮再显出文字。
            let busy = self.below(1_500);
            self.go(At::Title, busy, View::Other(Screen::Unknown));
        } else if self.at == At::Loading {
            let busy = self.below(1_500);
            self.go(At::Room, busy, View::Other(Screen::Unknown));
        }
    }

    fn shown(&self) -> View {
        if self.now < self.ready {
            return self.cover.clone();
        }
        let dialog = |text: &str| View::Other(Screen::Dialog(text.into()));
        match self.at {
            At::Game | At::Room => View::Other(Screen::Unknown),
            At::Desk { running: true, .. } => View::Other(Screen::Running),
            At::Desk { .. } => View::Other(Screen::Home("宝可梦明亮珍珠".into())),
            At::User => View::Other(Screen::SelectUser("abc".into())),
            At::Intro | At::Loading => View::Dark,
            At::Title => View::Title,
            At::Items => View::Items,
            At::First => dialog("博士说过小雨这种东西"),
            At::Second if self.now < self.ready + 400 => dialog("小雨这种东西"),
            At::Second => dialog("小雨这种东西是要看场合来用的啊"),
        }
    }
}

impl Console for Host {
    fn now_ms(&self) -> u64 {
        self.now
    }
    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        unreachable!("石台重开只看 View")
    }
    fn stride(&mut self, _: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        unreachable!("石台前不走动")
    }
    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        unreachable!("石台重开不取名")
    }
    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        let screen = match self.shown() {
            View::Other(screen) => screen,
            _ => Screen::Unknown,
        };
        let ms = 50 + self.below(900);
        self.pass(ms);
        Ok(screen)
    }
    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        self.pass(HOLD_MS);
        self.homes += u32::from(key == Key::Home && self.at == At::Second);
        // 石台前的任何时刻，包括画面刚亮起时，都不能按 A，也不能让主角走动。
        assert!(
            !(self.at == At::Room && matches!(key, Key::A | ROD)),
            "石台前按了 {key:?}"
        );
        if self.at == At::Second {
            assert_eq!(key, Key::Home, "停在测种的一句后不能再按");
        }
        if self.now < self.ready || self.lossy && self.below(8) == 0 {
            return Ok(());
        }
        let quick = 200 + self.below(1_000);
        let unknown = View::Other(Screen::Unknown);
        match (self.at, key) {
            (At::Game, Key::Home) => {
                let desk = At::Desk {
                    running: true,
                    prompt: false,
                };
                self.go(desk, quick, unknown);
            }
            (At::Desk { running: true, .. }, Key::X) => {
                self.at = At::Desk {
                    running: true,
                    prompt: true,
                };
            }
            (At::Desk { prompt: true, .. }, Key::A) => {
                let desk = At::Desk {
                    running: false,
                    prompt: false,
                };
                self.go(desk, quick * 2, unknown);
            }
            (At::Desk { running: true, .. }, Key::A) => self.go(At::Game, quick, unknown),
            (At::Desk { .. }, Key::A) => self.go(At::User, quick, unknown),
            (At::User, Key::A) => {
                let boot = 2_000 + self.below(self.slow);
                self.go(At::Intro, boot, View::Dark);
                self.ends = self.ready + 20_000;
            }
            // 只有字幕出来之后按 A 才能跳过。
            (At::Intro, Key::A) => self.ends = self.now,
            (At::Title, Key::A) => {
                let load = 500 + self.below(self.slow);
                self.go(At::Loading, load, View::Dark);
            }
            (At::Room, Key::Plus) => {
                let shown = self.shown();
                self.go(At::Items, quick / 2, shown);
            }
            (At::Items, Key::Plus) => self.go(At::Room, quick / 2, View::Items),
            (At::Items, ROD) if self.rod_works => self.go(At::First, quick, unknown),
            (At::First, Key::A) => {
                let shown = self.shown();
                self.go(At::Second, quick / 2, shown);
            }
            _ => {}
        }
        Ok(())
    }
    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.pass(ms);
        Ok(())
    }
    fn say(&mut self, _: String) {}
}

impl Stage for Host {
    fn view(&mut self) -> Result<View, WorkflowFailure> {
        // 画面取自识别之前，识别期间流程看不到变化。
        let seen = self.shown();
        let ms = if seen == View::Dark {
            30
        } else {
            50 + self.below(900)
        };
        self.pass(ms);
        Ok(seen)
    }
    fn warn(&mut self, _: String) {
        self.warnings += 1;
    }
}

#[test]
fn spec41_reopens_and_faces_the_camera_at_any_speed() {
    // SPEC-41：启动和读档各自最慢 20 分钟，丢键时也不能误放石板或走动。
    for seed in 0..600 {
        let mut host = Host::new(seed);
        host.slow = [2_000, 60_000, 1_200_000][seed as usize % 3];
        reload(&mut host, ROD).unwrap_or_else(|e| panic!("seed={seed} {}", e.message));
        assert_eq!((host.at, host.homes), (At::Second, 2), "seed={seed}");
    }
}

#[test]
fn spec41_slow_boot_only_warns() {
    let mut host = Host::new(2);
    host.at = At::Intro;
    host.ready = 1_900_000;
    host.ends = 1_900_000;
    face_camera(&mut host, ROD, Step::Desk).unwrap();
    assert_eq!(host.warnings, 3);
}

#[test]
fn spec41_reopens_after_a_crash_and_gives_up_on_the_third() {
    for seed in 0..60 {
        for crashes in 0..5 {
            let mut host = Host::new(seed);
            host.crashes = crashes;
            let result = reload(&mut host, ROD);
            assert_eq!(result.is_ok(), crashes < MAX_CRASHES, "{seed} {crashes}");
            if let Err(error) = result {
                assert!(error.message.contains("自行退出"), "{}", error.message);
            }
        }
    }
}

#[test]
fn spec41_stops_when_the_rod_does_nothing() {
    // SPEC-41：方向填错时没有对话，停机并说明原因，仍不能在石台前按 A。
    for seed in 0..60 {
        let mut host = Host::new(seed);
        host.rod_works = false;
        let error = reload(&mut host, ROD).unwrap_err();
        assert!(error.message.contains("钓竿方向"), "{}", error.message);
    }
}

/// 截图为 1280×720 实机画面，主角名字已涂白。测试模型目录与内置开局的截图用例相同。
#[test]
#[ignore = "需要真实 OCR 模型：设置 VISION_TEST_MODEL_DIR"]
fn spec41_real_screens_are_recognized() {
    let models =
        std::path::PathBuf::from(std::env::var_os("VISION_TEST_MODEL_DIR").expect("模型目录"));
    let ocr = OrtPaddleOcrEngine::open(&models, models.join("onnxruntime.dll"), OcrBackend::Cpu)
        .expect("加载 OCR 模型");
    let shots = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut failed = Vec::new();
    for (name, check) in [
        (
            "park/copyright",
            (|v| *v == View::Dark) as fn(&View) -> bool,
        ),
        ("park/logo", |v| *v == View::Dark),
        ("park/title_flash", |v| {
            *v != View::Dark && *v != View::Items
        }),
        ("park/title", |v| *v == View::Title),
        ("park/title_late", |v| *v == View::Title),
        ("park/room", |v| *v == View::Other(Screen::Unknown)),
        ("park/items", |v| *v == View::Items),
        (
            "park/first",
            |v| matches!(v, View::Other(Screen::Dialog(t)) if t.contains("博士") && t.contains("东西") && !t.contains("场合")),
        ),
        (
            "park/second",
            |v| matches!(v, View::Other(Screen::Dialog(t)) if t.contains("场合")),
        ),
        ("opening/home", |v| {
            matches!(v, View::Other(Screen::Home(_)))
        }),
        ("opening/select_user", |v| {
            matches!(v, View::Other(Screen::SelectUser(_)))
        }),
    ] {
        let image =
            decode_image(&std::fs::read(shots.join(format!("{name}.jpg"))).unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080), (960, 540)] {
            let image = image.resize_box(width, height).unwrap();
            let frame = RawFrame {
                source_id: "park".into(),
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
            };
            let seen = recognize_view(&frame, &ocr).unwrap();
            if !check(&seen) {
                failed.push(format!("{name} {width}×{height}：{seen:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
