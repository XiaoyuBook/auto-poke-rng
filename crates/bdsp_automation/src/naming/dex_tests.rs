use super::*;
use bdsp_actions::{
    video_hub::{PixelFormat, PlaneLayout},
    vision_ops::{
        ocr::{OcrBackend, OrtPaddleOcrEngine},
        pixel::decode_image,
    },
};
use park::{Stage, View};

const ROD: Key = Key::Right;
/// 滑块在第一只和最后一只时底边的纵坐标。
const TOP: u32 = 120;
const LAST: u32 = 669;

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Field,
    Dialog,
    Menu,
    Dex,
    Items,
    First,
    Second,
}

/// 按随机快慢推进的主机。能走动时按 A、菜单或图鉴开着时按 ＋、翻页中途按“下”之外的键都算失败。
struct Host {
    random: u64,
    now: u64,
    at: At,
    /// 切换画面的时刻，之前认不出画面。
    ready: u64,
    lossy: bool,
    /// 换画面最长多久、翻完一遍全国图鉴多久，单位毫秒。
    slow: u64,
    pass_ms: u64,
    has_national: bool,
    national: bool,
    /// 0 为第一只，1 为最后一只。
    spot: f64,
    lean: bool,
    cursor: usize,
    dex_item: usize,
    /// 全国图鉴和神奥图鉴各翻到底几遍，以及单独翻了几页。
    passes: [u32; 2],
    pages: u32,
    /// 这次打开图鉴以来翻的遍数与最多的一次。
    turned: u32,
    most: u32,
}

impl Host {
    fn new(seed: u64) -> Self {
        let mut host = Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            at: [At::Second, At::Field, At::Dialog][seed as usize % 3],
            ready: 0,
            lossy: seed % 2 == 1,
            slow: [500, 1_500, 2_800][seed as usize / 3 % 3],
            pass_ms: [1_500, 2_600, 9_000][seed as usize / 9 % 3],
            has_national: seed % 5 != 0,
            national: false,
            spot: 0.0,
            lean: false,
            cursor: 0,
            dex_item: 0,
            passes: [0; 2],
            pages: 0,
            turned: 0,
            most: 0,
        };
        host.national = host.has_national && host.below(2) == 0;
        host.cursor = host.below(8) as usize;
        host.dex_item = host.below(8) as usize;
        host
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn go(&mut self, at: At) {
        self.at = at;
        self.ready = self.now + 100 + self.below(self.slow);
    }

    fn pass(&mut self, ms: u64) {
        self.now += ms;
        if self.at == At::Dex && self.lean && self.now >= self.ready && self.spot < 1.0 {
            // 神奥图鉴的只数约为全国图鉴的三分之一。
            let full = self.pass_ms / if self.national { 1 } else { 3 };
            self.spot += ms as f64 / full as f64;
            // 每次跳 9 只，不足一跳时直接停在最后一只。
            if self.spot >= 0.98 {
                self.spot = 1.0;
                self.passes[usize::from(!self.national)] += 1;
                self.turned += 1;
                self.most = self.most.max(self.turned);
            }
        }
    }

    fn lost(&mut self) -> bool {
        self.now < self.ready || self.lossy && self.below(6) == 0
    }

    /// 一次文字识别用去的时间。
    fn read(&mut self) {
        let cost = 20 + self.below(200);
        self.pass(cost);
    }
}

impl Console for Host {
    fn now_ms(&self) -> u64 {
        self.now
    }
    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        unreachable!()
    }
    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        assert!(!self.lean, "推着摇杆时单独按了 {key:?}");
        let arrow = matches!(key, Key::Up | Key::Down | Key::Left | Key::Right);
        match (self.at, key) {
            (At::Field, Key::A) => panic!("能走动时按了 A"),
            (At::Field, _) if arrow => panic!("能走动时按了方向键"),
            (At::Menu | At::Dex, Key::Plus) => panic!("{:?} 开着时按了 ＋", self.at),
            (At::Dex, Key::X | Key::A) => panic!("图鉴里按了 {key:?}"),
            (_, Key::Home) => panic!("过帧期间按了 HOME"),
            _ => {}
        }
        let lost = self.lost();
        self.pass(HOLD_MS);
        if lost {
            return Ok(());
        }
        match (self.at, key) {
            (At::Dialog | At::Second, Key::A | Key::B) => self.go(At::Field),
            (At::Field, Key::X) => self.go(At::Menu),
            (At::Field, Key::Plus) => self.go(At::Items),
            (At::Menu, Key::B | Key::X) => self.go(At::Field),
            (At::Menu, Key::A) if self.cursor == self.dex_item => {
                self.spot = 0.0;
                self.turned = 0;
                self.go(At::Dex);
            }
            (At::Menu, Key::A) => panic!("打开了别的菜单项"),
            (At::Menu, Key::Down) => self.cursor = (self.cursor + 4) % 8,
            (At::Menu, Key::Right) => self.cursor = (self.cursor + 1) % 8,
            (At::Menu, Key::Left) => self.cursor = (self.cursor + 7) % 8,
            (At::Dex, Key::B) => self.go(At::Menu),
            (At::Dex, Key::R) if self.has_national => {
                self.national = !self.national;
                self.spot = 0.0;
                self.go(At::Dex);
            }
            (At::Dex, Key::Down) if self.spot >= 1.0 => self.spot = 0.0,
            (At::Dex, Key::Left | Key::Right) => self.pages += 1,
            (At::Items, ROD) => self.go(At::First),
            (At::First, Key::A) => self.go(At::Second),
            _ => {}
        }
        Ok(())
    }
    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        unreachable!()
    }
    fn stride(&mut self, _: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        unreachable!()
    }
    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        unreachable!()
    }
    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.pass(ms);
        Ok(())
    }
    fn say(&mut self, _: String) {}
}

impl Stage for Host {
    fn view(&mut self) -> Result<View, WorkflowFailure> {
        self.read();
        let dialog = |text: &str| View::Other(Screen::Dialog(text.into()));
        Ok(match self.at {
            _ if self.now < self.ready => View::Other(Screen::Unknown),
            At::Items => View::Items,
            At::First => dialog("大木博士说过这种东西"),
            At::Second => dialog("这种东西是要看场合来用的啊"),
            At::Field => View::Other(Screen::Unknown),
            at => panic!("{at:?} 还开着就去用钓竿"),
        })
    }
    fn warn(&mut self, _: String) {}
}

impl Reader for Host {
    fn page(&mut self) -> Result<Page, WorkflowFailure> {
        if let Some(bar) = self.bar()? {
            return Ok(Page::Dex(bar));
        }
        Ok(match self.at {
            _ if self.now < self.ready => Page::Other,
            At::Dialog | At::First | At::Second => Page::Dialog,
            At::Menu => Page::Menu {
                at: Some(self.cursor),
                dex: Some(self.dex_item),
            },
            _ => Page::Other,
        })
    }
    fn bar(&mut self) -> Result<Option<Bar>, WorkflowFailure> {
        // 只等下一张画面，不做文字识别。
        let cost = 5 + self.below(60);
        self.pass(cost);
        Ok((self.at == At::Dex && self.now >= self.ready).then(|| Bar {
            national: self.national,
            at: TOP + ((LAST - TOP) as f64 * self.spot) as u32,
        }))
    }
    fn lean(&mut self, lean: Lean) -> Result<(), WorkflowFailure> {
        assert!(self.at == At::Dex || lean == Lean::Off, "图鉴外推了摇杆");
        // 推摇杆和按“下”都可能丢，松开不会。
        if lean == Lean::Off {
            self.lean = false;
        } else if !self.lost() {
            self.lean = true;
            if lean == Lean::Wrap && self.spot >= 1.0 {
                self.spot = 0.0;
            }
        }
        self.pass(50);
        Ok(())
    }
}

#[test]
fn spec43_flips_every_pass_at_any_speed() {
    // SPEC-43：不论主机快慢、丢不丢键，翻的遍数都与计划一致，最后停在测种的对话。
    for seed in 0..400 {
        for frames in [500, 2_900, 31_000, 480_000] {
            let mut host = Host::new(seed);
            let counted = flip(&mut host, ROD, frames, 1.0)
                .unwrap_or_else(|e| panic!("{seed} {frames} {}", e.message));
            let case = format!("seed={seed} frames={frames}");
            let mut plan = Plan::new(frames, 1.0, host.has_national);
            if host.lossy && host.passes[0] == 0 {
                // 连着三次没切成时，当作没有全国图鉴。
                plan = Plan::new(frames, 1.0, false);
            }
            assert_eq!(host.at, At::Second, "{case}");
            assert_eq!(host.passes, [plan.national, plan.sinnoh], "{case}");
            assert_eq!(counted, plan.frames(), "{case}");
            assert!(host.pages <= plan.pages, "{case}");
            assert!(host.most <= 50, "{case} 连翻 {} 遍", host.most);
            assert!(!host.lean, "{case} 摇杆没有松开");
        }
    }
}

#[test]
fn spec43_plan_never_overshoots() {
    // SPEC-43：按参考主机实测的每遍推进量，首段用估计值、之后用实测比例，都不能翻过目标，
    // 每遍比学到的多 6% 也一样。同时不能剩得太多。
    const REAL: [f64; 3] = [7_000.0, 2_553.0, 197.0];
    for frames in (0..900_000).step_by(371) {
        for (scale, faster) in [(1.0, 1.0), (7_000.0 / 7_500.0, 1.06), (1.0, 1.06)] {
            for national in [false, true] {
                let plan = Plan::new(frames, scale, national);
                let moved = f64::from(plan.national) * REAL[0] * faster
                    + f64::from(plan.sinnoh) * REAL[1]
                    + f64::from(plan.pages) * REAL[2];
                let case = format!("{frames} {scale} {national} {plan:?}");
                assert!(moved <= frames.saturating_sub(RESERVE / 2) as f64, "{case}");
                assert!(national || plan.national == 0, "{case}");
                let left = frames as f64 - moved;
                assert!(
                    left <= frames as f64 * 0.16 + (RESERVE + PAGE + 200) as f64,
                    "{case}"
                );
            }
        }
    }
    assert!(!worthwhile(500, 1.0));
    assert!(worthwhile(520, 1.0));
}

#[test]
fn spec43_stops_when_the_list_does_not_move() {
    let mut host = Host::new(4);
    host.pass_ms = u64::MAX;
    let error = flip(&mut host, ROD, 20_000, 1.0).unwrap_err();
    assert!(error.message.contains("没有翻动"), "{}", error.message);
}

#[test]
#[ignore = "需要真实 OCR 模型：设置 VISION_TEST_MODEL_DIR"]
fn spec43_real_screens_are_recognized() {
    let models =
        std::path::PathBuf::from(std::env::var_os("VISION_TEST_MODEL_DIR").expect("模型目录"));
    let ocr = OrtPaddleOcrEngine::open(&models, models.join("onnxruntime.dll"), OcrBackend::Cpu)
        .expect("加载 OCR 模型");
    let shots = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let list = |national, rows: std::ops::Range<u32>| {
        move |page: &Page| match page {
            Page::Dex(bar) => {
                bar.national == national
                    && rows.contains(&bar.at)
                    && bar.end() == (rows.start >= 664)
            }
            _ => false,
        }
    };
    type Check = Box<dyn Fn(&Page) -> bool>;
    let mut failed = Vec::new();
    for (name, check) in [
        (
            "dex/national_first",
            Box::new(list(true, 115..125)) as Check,
        ),
        ("dex/national_middle", Box::new(list(true, 125..160))),
        ("dex/national_last", Box::new(list(true, 664..672))),
        ("dex/sinnoh_first", Box::new(list(false, 135..145))),
        ("dex/sinnoh_last", Box::new(list(false, 664..672))),
        (
            "dex/menu",
            Box::new(|p| {
                *p == Page::Menu {
                    at: Some(0),
                    dex: Some(0),
                }
            }),
        ),
        (
            "catch/menu_party",
            Box::new(|p| matches!(p, Page::Menu { at: Some(_), .. })),
        ),
        ("dex/field", Box::new(|p| *p == Page::Other)),
        ("park/copyright", Box::new(|p| *p == Page::Other)),
        ("park/items", Box::new(|p| !matches!(p, Page::Dex(_)))),
        ("park/second", Box::new(|p| *p == Page::Dialog)),
        ("catch/summary", Box::new(|p| !matches!(p, Page::Dex(_)))),
    ] {
        let image =
            decode_image(&std::fs::read(shots.join(format!("{name}.jpg"))).unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080), (960, 540)] {
            let image = image.resize_box(width, height).unwrap();
            let frame = RawFrame {
                source_id: "dex".into(),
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
            let seen = recognize_page(&frame, &ocr).unwrap();
            if !check(&seen) {
                failed.push(format!("{name} {width}×{height}：{seen:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
