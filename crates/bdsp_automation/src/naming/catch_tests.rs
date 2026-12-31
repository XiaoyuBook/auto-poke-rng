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
    /// 入场对话，等一会儿出现战斗菜单。
    Entry,
    Command,
    Moves,
    Ball(usize),
    /// 捉到之后的第几条提示。
    Notice(usize),
    /// 离场动画，等一会儿可以走动。
    Leaving,
    Field,
    Menu(usize),
    Party {
        row: usize,
        menu: bool,
    },
    Summary(usize),
    Notes(usize),
}

/// 按随机快慢推进、会丢按键的主机。扔错球、选错宝可梦、存档都算失败。
struct Host {
    random: u64,
    now: u64,
    at: At,
    /// 切换画面的时刻，之前显示无法识别的画面。
    ready: u64,
    lossy: bool,
    slow: u64,
    balls: Vec<&'static str>,
    party: Vec<&'static str>,
    /// “宝可梦”在菜单第几项，菜单打开时光标在第几项。
    party_item: usize,
    cursor: usize,
    full: bool,
    cautions: Vec<String>,
}

const NOTICES: [&str; 6] = [
    "太好了捉到洛奇亚了",
    "获得了经验值",
    "上升到了等级29",
    "洛奇亚的数据新登记到了图鉴",
    "要给洛奇亚起昵称吗",
    "已将洛奇亚加入到同行的宝可梦里",
];

impl Host {
    fn new(seed: u64) -> Self {
        let mut host = Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            at: At::Entry,
            ready: 0,
            lossy: seed % 2 == 1,
            slow: [2_000, 20_000, 60_000][seed as usize % 3],
            balls: vec!["高级球", "超级球", "大师球", "精灵球"],
            party: vec!["椰蛋树", "胡地", "斗笠菇"],
            party_item: 1,
            cursor: 0,
            full: false,
            cautions: vec![],
        };
        host.ready = host.below(host.slow);
        host.party_item = host.below(8) as usize;
        host.cursor = host.below(8) as usize;
        host
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn go(&mut self, at: At, busy: u64) {
        self.at = at;
        self.ready = self.now + busy;
    }

    fn pass(&mut self, ms: u64) {
        self.now += ms;
        if self.now >= self.ready {
            match self.at {
                At::Entry => self.at = At::Command,
                At::Leaving => self.at = At::Field,
                _ => {}
            }
        }
    }

    fn shown(&self) -> Sight {
        if self.now < self.ready {
            // 淡入到一半时光标颜色会认错，名字也还没显示。
            return match self.at {
                At::Party { menu: false, .. } if self.ready - self.now < 400 => Sight::Party {
                    last: true,
                    menu: false,
                },
                At::Summary(_) if self.ready - self.now < 400 => Sight::Summary(String::new()),
                _ => Sight::Other(Scene::Other),
            };
        }
        match self.at {
            At::Entry | At::Leaving | At::Field => Sight::Other(Scene::Other),
            At::Command => Sight::Other(Scene::Battle { moves: false }),
            At::Moves => Sight::Other(Scene::Battle { moves: true }),
            At::Ball(ball) => Sight::Ball(self.balls[ball].into()),
            At::Notice(5) if self.full => Sight::Other(Scene::Dialog {
                text: "要将洛奇亚发送到哪里".into(),
                choice: None,
            }),
            // 图鉴登记页归不了类。
            At::Notice(3) => Sight::Other(Scene::Other),
            At::Notice(notice) => Sight::Other(Scene::Dialog {
                text: NOTICES[notice].into(),
                choice: (notice == 4).then_some(true),
            }),
            At::Menu(at) => Sight::Menu {
                at: Some(at),
                party: Some(self.party_item),
            },
            At::Party { row, menu } => Sight::Party {
                last: row + 1 == self.party.len(),
                menu,
            },
            At::Summary(row) => Sight::Summary(self.party[row].into()),
            At::Notes(_) => Sight::Other(Scene::Notes),
        }
    }
}

impl Console for Host {
    fn now_ms(&self) -> u64 {
        self.now
    }
    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        unreachable!("捕捉只看 Sight")
    }
    fn stride(&mut self, _: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        unreachable!("捕捉时不走动")
    }
    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        unreachable!("捕捉时不取名")
    }
    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        unreachable!("捕捉时不回桌面")
    }
    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        assert!(
            !matches!(key, Key::R | Key::Home | Key::Plus),
            "按了 {key:?}"
        );
        self.pass(HOLD_MS);
        if self.now < self.ready || self.lossy && self.below(8) == 0 {
            return Ok(());
        }
        let quick = 100 + self.below(700);
        match (self.at, key) {
            (At::Command, Key::A) => self.go(At::Moves, quick),
            (At::Moves, Key::B) | (At::Ball(_), Key::B) => self.go(At::Command, quick),
            (At::Command, Key::X) => self.go(At::Ball(0), quick),
            (At::Ball(ball), Key::Right) => {
                self.at = At::Ball((ball + 1) % self.balls.len());
            }
            (At::Ball(ball), Key::A) => {
                assert_eq!(self.balls[ball], "大师球");
                self.party.extend((!self.full).then_some("洛奇亚"));
                self.go(At::Notice(0), 12_000);
            }
            (At::Notice(4), Key::A) => panic!("进了取名"),
            (At::Notice(5), Key::B) => {
                let busy = 8_000 + self.below(self.slow);
                self.go(At::Leaving, busy);
            }
            (At::Notice(notice), Key::A | Key::B) => self.go(At::Notice(notice + 1), quick),
            (At::Field, Key::X) => self.go(At::Menu(self.cursor), quick),
            (At::Field, Key::A) => panic!("捉完后按了 A"),
            (At::Menu(_), Key::B) => self.go(At::Field, quick),
            (At::Menu(at), Key::A) => {
                assert_eq!(at, self.party_item);
                self.go(
                    At::Party {
                        row: 0,
                        menu: false,
                    },
                    quick,
                );
            }
            (At::Menu(at), Key::Down | Key::Up) => self.at = At::Menu((at + 4) % 8),
            (At::Menu(at), Key::Right) => self.at = At::Menu(at / 4 * 4 + (at + 1) % 4),
            (At::Menu(at), Key::Left) => self.at = At::Menu(at / 4 * 4 + (at + 3) % 4),
            (At::Party { row, menu: false }, Key::Up) => {
                let row = (row + self.party.len() - 1) % self.party.len();
                self.at = At::Party { row, menu: false };
            }
            (At::Party { row, menu: false }, Key::A) => {
                assert_eq!(row + 1, self.party.len(), "选错了宝可梦");
                self.go(At::Party { row, menu: true }, 200);
            }
            (At::Party { row, menu: true }, Key::A) => self.go(At::Summary(row), quick),
            (At::Summary(row), Key::Right) => self.go(At::Notes(row), quick),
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

impl Arena for Host {
    fn sight(&mut self) -> Result<Sight, WorkflowFailure> {
        // 画面取自识别之前，识别期间流程看不到变化。
        let seen = self.shown();
        let ms = 50 + self.below(900);
        self.pass(ms);
        Ok(seen)
    }
    fn caution(&mut self, text: String) {
        self.cautions.push(text);
    }
}

#[test]
fn spec42_catches_with_the_master_ball_at_any_speed() {
    // SPEC-42：加载快慢、丢键、球和菜单的排列都不影响，最后停在刚捉到那只的笔记。
    for seed in 0..900 {
        let mut host = Host::new(seed);
        let turn = host.below(4) as usize;
        host.balls.rotate_left(turn);
        let size = 1 + host.below(3) as usize;
        host.party.truncate(size);
        let done = run(&mut host, "洛奇亚").unwrap_or_else(|e| panic!("seed={seed} {}", e.message));
        assert!(done, "seed={seed} {:?}", host.cautions);
        assert_eq!(host.at, At::Notes(size), "seed={seed}");
        assert!(host.cautions.is_empty());
    }
}

#[test]
fn spec42_never_throws_another_ball() {
    // SPEC-42：没有大师球时只提醒，不拿别的球代替，也不停机。
    for seed in 0..120 {
        for balls in [
            &["高级球"][..],
            &["高级球", "精灵球"],
            &["高级球", "超级球", "精灵球"],
        ] {
            let mut host = Host::new(seed);
            host.balls = balls.to_vec();
            assert!(!run(&mut host, "洛奇亚").unwrap(), "seed={seed}");
            assert!(host.cautions[0].contains("大师球"), "{:?}", host.cautions);
        }
    }
}

#[test]
fn spec42_skips_when_the_catch_is_not_in_the_party() {
    // SPEC-42：进了盒子，或队伍最后一只不是目标时，不能拿别的宝可梦反查。
    for seed in 0..120 {
        let mut host = Host::new(seed);
        host.full = true;
        assert!(!run(&mut host, "洛奇亚").unwrap(), "seed={seed}");
        assert!(host.cautions[0].contains("盒子"), "{:?}", host.cautions);

        let mut host = Host::new(seed);
        assert!(!run(&mut host, "急冻鸟").unwrap(), "seed={seed}");
        assert!(
            host.cautions[0].contains("不是刚捉到"),
            "{:?}",
            host.cautions
        );
    }
}

#[test]
fn spec42_stops_when_the_battle_never_starts() {
    let mut host = Host::new(0);
    host.ready = u64::MAX;
    let error = run(&mut host, "洛奇亚").unwrap_err();
    assert!(error.message.contains("战斗菜单"), "{}", error.message);
}

/// 截图为 1280×720 实机画面，主角名字与 ID 已涂白。测试模型目录与内置开局的截图用例相同。
#[test]
#[ignore = "需要真实 OCR 模型：设置 VISION_TEST_MODEL_DIR"]
fn spec42_real_screens_are_recognized() {
    let models =
        std::path::PathBuf::from(std::env::var_os("VISION_TEST_MODEL_DIR").expect("模型目录"));
    let ocr = OrtPaddleOcrEngine::open(&models, models.join("onnxruntime.dll"), OcrBackend::Cpu)
        .expect("加载 OCR 模型");
    let shots = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catch");
    fn says(sight: &Sight, word: &str) -> bool {
        matches!(sight, Sight::Other(Scene::Dialog { text, .. }) if text.contains(word))
    }
    let mut failed = Vec::new();
    for (name, check) in [
        (
            "battle",
            (|s| *s == Sight::Other(Scene::Battle { moves: false })) as fn(&Sight) -> bool,
        ),
        (
            "ball_master",
            |s| matches!(s, Sight::Ball(b) if b == "大师球"),
        ),
        (
            "ball_great",
            |s| matches!(s, Sight::Ball(b) if b.contains('球') && !b.contains('大')),
        ),
        ("caught", |s| says(s, "捉到")),
        ("experience", |s| says(s, "经验值")),
        ("nickname", |s| says(s, "昵称")),
        ("joined", |s| says(s, "同行")),
        ("boxed", |s| says(s, "盒子")),
        ("menu_party", |s| {
            matches!(
                s,
                Sight::Menu {
                    at: Some(1),
                    party: Some(1)
                }
            )
        }),
        ("menu_map", |s| {
            matches!(
                s,
                Sight::Menu {
                    at: Some(4),
                    party: Some(1)
                }
            )
        }),
        ("party_first", |s| {
            matches!(
                s,
                Sight::Party {
                    last: false,
                    menu: false
                }
            )
        }),
        ("party_last", |s| {
            matches!(
                s,
                Sight::Party {
                    last: true,
                    menu: false
                }
            )
        }),
        ("party_menu", |s| {
            matches!(
                s,
                Sight::Party {
                    last: false,
                    menu: true
                }
            )
        }),
        (
            "summary",
            |s| matches!(s, Sight::Summary(n) if n == "洛奇亚"),
        ),
        ("notes", |s| *s == Sight::Other(Scene::Notes)),
    ] {
        let image =
            decode_image(&std::fs::read(shots.join(format!("{name}.jpg"))).unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080), (960, 540)] {
            let image = image.resize_box(width, height).unwrap();
            let frame = RawFrame {
                source_id: "catch".into(),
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
            let seen = recognize_sight(&frame, &ocr).unwrap();
            if !check(&seen) {
                failed.push(format!("{name} {width}×{height}：{seen:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
