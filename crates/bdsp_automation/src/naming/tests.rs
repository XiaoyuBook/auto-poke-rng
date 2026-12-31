use std::{env, fs, path::PathBuf, sync::Mutex, thread};

use bdsp_actions::{
    video_hub::{PixelFormat, PlaneLayout},
    vision_ops::{
        ocr::{OcrBackend, OrtPaddleOcrEngine},
        pixel::decode_image,
    },
};

use super::*;

fn config(name: &str, pinyin: &str) -> TrainerConfig {
    TrainerConfig {
        look: 0,
        name: name.into(),
        pinyin: pinyin.into(),
    }
}

#[test]
fn spec35_trainer_needs_one_pinyin_per_character() {
    let plan = TrainerPlan::new(&config(" 小雨 ", "Xiao  yu")).unwrap();
    assert_eq!(plan.name, ['小', '雨']);
    assert_eq!(plan.pinyin, ["xiao", "yu"]);
    for (name, pinyin) in [
        ("", ""),
        ("小雨", "xiao"),
        ("小雨", "xiaoyu"),
        ("小雨", "xiao 雨"),
        ("小雨", "xiao yü"),
        ("abc", "a b c"),
        ("一二三四五六七", "yi er san si wu liu qi"),
    ] {
        assert!(
            TrainerPlan::new(&config(name, pinyin)).is_err(),
            "{name} {pinyin}"
        );
    }
}

/// SPEC-35：末次 A 的时刻决定 TID，八种外观必须一致，且光标在它之前已经到位。
#[test]
fn spec35_every_look_confirms_at_the_same_moment() {
    for look in 0..8 {
        let reports = trainer_reports(look);
        assert!(reports.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(reports[reports.len() - 2], (644, button(SwitchButton::A)));
        assert_eq!(reports.last(), Some(&(694, SwitchReport::NEUTRAL)));
        let (mut col, mut row) = (0i32, 0i32);
        for (_, report) in &reports {
            col += (i32::from(report.left_stick.x) - 128).signum();
            row += (i32::from(report.left_stick.y) - 128).signum();
        }
        assert_eq!(
            (col.rem_euclid(4), row.rem_euclid(2)),
            (i32::from(look % 4), i32::from(look / 4))
        );
    }
}

fn dialog(text: &str, choice: Option<bool>) -> Scene {
    Scene::Dialog {
        text: text.into(),
        choice,
    }
}

/// 按实机规律运行的主机。每次按键在随机时间后才显示结果，也可能丢失。
struct Host {
    random: u64,
    now: u64,
    /// 尚未显示的按键及其生效时刻。
    queue: Vec<(u64, Key)>,
    lossy: bool,
    page: Page,
    text: String,
    composing: String,
    spot: (u8, u8),
    /// 候选栏内的位置。`None` 表示光标在键盘上。
    index: Option<usize>,
    suggesting: bool,
    /// 各设置行是否选了最右一项，以及已保存的值。
    right: [bool; 10],
    saved_right: [bool; 10],
    /// 设置页淡入完毕的时刻，此前没有说明文字，按键无效。
    shown_at: u64,
    /// 设置页打开过几次。
    opened: u32,
    logs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Page {
    Loading(u64, Box<Page>),
    Keyboard,
    Talk(usize),
    Rival(u8),
    Room,
    Menu(bool),
    Settings(usize),
    Ask,
    Changed,
}

const TALKS: [(&str, bool); 12] = [
    ("是小雨吗", true),
    ("嗯你叫小雨啊", false),
    ("真是个好名字", false),
    ("我记得这位少年是你的朋友吧", false),
    ("也告诉我一下他的名字吧", false),
    ("他叫久司啊是这个名字没错吗", true),
    ("小雨", false),
    ("接下来只属于你的故事就要开始了", false),
    ("那就出发前往宝可梦的世界吧", false),
    ("最终搜索队的努力全部化为了乌有", false),
    ("以上就是祝庆电视台为大家带来的全国联播的特别节目", false),
    ("全国联播的特别节目追踪红色暴鲤龙", false),
];
const ROWS: [&str; 10] = [
    "可以选择3种不同的消息显示速度",
    "可以更改窗口",
    "可以选择对战动画",
    "可以选择比赛规则",
    "可以选择同行",
    "可以选择取昵称",
    "可以选择陀螺仪",
    "可以选择是否自动记录",
    "可以选择显示昵称",
    "可以调节音乐的音量",
];

fn candidates(pinyin: &str) -> Vec<String> {
    let singles = match pinyin {
        "xiao" => "小笑校消销效削肖晓萧孝傚効咲哓哮嘯嘵嚣",
        "yu" => "与于月元约余远越鱼原圆云欲语雨预育",
        _ => "",
    };
    singles
        .chars()
        .map(String::from)
        .chain(["小说".into(), "消费".into(), pinyin.into()])
        .collect()
}

impl Host {
    fn new(seed: u64, lossy: bool) -> Self {
        Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            queue: vec![],
            lossy,
            page: Page::Loading(3_000, Box::new(Page::Keyboard)),
            text: String::new(),
            composing: String::new(),
            spot: (0, 0),
            index: None,
            suggesting: false,
            right: [false; 10],
            saved_right: [false; 10],
            shown_at: 0,
            opened: 0,
            logs: vec![],
        }
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn bar(&self) -> Vec<String> {
        if !self.composing.is_empty() {
            candidates(&self.composing)
        } else if self.suggesting {
            ["说", "学", "康"].map(String::from).to_vec()
        } else {
            vec![]
        }
    }

    fn settle(&mut self) {
        self.queue.sort_by_key(|(at, _)| *at);
        while self.queue.first().is_some_and(|(at, _)| *at <= self.now) {
            let (_, key) = self.queue.remove(0);
            self.apply(key);
        }
        if let Page::Loading(until, next) = &self.page
            && *until <= self.now
        {
            self.page = (**next).clone();
        }
    }

    fn load(&mut self, page: Page) {
        let wait = 500 + self.below(9_000);
        self.page = Page::Loading(self.now + wait, Box::new(page));
    }

    fn keyboard(&mut self, key: Key) {
        let bar = self.bar();
        match (key, self.index) {
            (Key::Up, None) if self.spot.0 > 0 => self.spot.0 -= 1,
            (Key::Up, None) if !bar.is_empty() => {
                self.index = Some(usize::from(self.spot.1).min(bar.len() - 1));
            }
            (Key::Down, None) if self.spot.0 < 3 => self.spot.0 += 1,
            (Key::Left, None) => self.spot.1 = (self.spot.1 + 10) % 11,
            (Key::Right, None) => self.spot.1 = (self.spot.1 + 1) % 11,
            (Key::Down, Some(_)) => {
                self.index = None;
                self.suggesting = false;
                self.spot = (0, 0);
            }
            (Key::Left, Some(at)) => self.index = Some((at + bar.len() - 1) % bar.len()),
            (Key::Right, Some(at)) => self.index = Some((at + 1) % bar.len()),
            (Key::A, Some(at)) => {
                self.text.push_str(&bar[at]);
                self.composing.clear();
                self.suggesting = true;
                self.index = Some(0);
            }
            (Key::A, None) => {
                let row = KEYS[usize::from(self.spot.0)];
                self.composing
                    .push(row.as_bytes()[usize::from(self.spot.1)] as char);
                self.suggesting = false;
            }
            (Key::B, _) => {
                if self.composing.pop().is_none() {
                    self.text.pop();
                }
                if self.bar().is_empty() {
                    self.index = None;
                }
            }
            (Key::Plus, _) if self.composing.is_empty() && !self.text.is_empty() => {
                self.load(Page::Talk(0));
            }
            _ => {}
        }
    }

    fn apply(&mut self, key: Key) {
        match (self.page.clone(), key) {
            (Page::Keyboard, _) => self.keyboard(key),
            (Page::Talk(4), Key::A) => self.load(Page::Rival(0)),
            (Page::Talk(11), Key::A) => self.load(Page::Room),
            (Page::Talk(at), Key::A) => self.load(Page::Talk(at + 1)),
            (Page::Rival(row), Key::Down) => self.page = Page::Rival((row + 1) % 5),
            (Page::Rival(row), Key::A) => {
                assert_eq!(row, 1, "劲敌必须用默认名");
                self.load(Page::Talk(5));
            }
            (Page::Room, Key::X) => self.page = Page::Menu(false),
            (Page::Menu(at), Key::Right) => self.page = Page::Menu(!at),
            (Page::Menu(at), Key::A) => {
                assert!(at, "不能打开包包");
                self.page = Page::Settings(0);
                self.shown_at = self.now + 500 + self.below(500);
                self.opened += 1;
            }
            (Page::Menu(_), Key::B) => self.page = Page::Room,
            (Page::Settings(_), _) if self.now < self.shown_at => {}
            (Page::Settings(row), Key::Down) => self.page = Page::Settings((row + 1) % ROWS.len()),
            (Page::Settings(row), Key::Right) => {
                self.right[row] = !self.right[row];
            }
            (Page::Settings(_), Key::B) => {
                self.page = if self.right == self.saved_right {
                    Page::Menu(true)
                } else {
                    Page::Ask
                };
            }
            (Page::Ask, Key::A) => {
                let wanted = std::array::from_fn(|row| [0, 2, 7].contains(&row));
                assert_eq!(self.right, wanted, "只能改语速、对战动画和自动记录");
                self.saved_right = self.right;
                self.page = Page::Changed;
            }
            (Page::Ask, Key::B) => {
                self.right = self.saved_right;
                self.page = Page::Menu(true);
            }
            (Page::Changed, Key::A) => self.page = Page::Menu(true),
            _ => {}
        }
    }

    fn scene(&self) -> Scene {
        match &self.page {
            Page::Loading(..) | Page::Room => Scene::Other,
            Page::Keyboard => Scene::Keyboard {
                text: format!("{}{}", self.text, self.composing),
                spot: match self.index {
                    None => Spot::Key(self.spot.0, self.spot.1),
                    Some(at) => Spot::Candidate {
                        left: 125 + 64 * (at % 15) as u32,
                        text: self.bar()[at].clone(),
                    },
                },
            },
            Page::Talk(9) => Scene::Caption(TALKS[9].0.into()),
            Page::Talk(at) => dialog(TALKS[*at].0, TALKS[*at].1.then_some(true)),
            Page::Rival(row) => Scene::Rival(Some(*row)),
            Page::Menu(settings) => Scene::Menu {
                settings: *settings,
                pokemon: false,
            },
            Page::Settings(row) => Scene::Settings {
                hint: if self.now < self.shown_at {
                    String::new()
                } else {
                    ROWS[*row].into()
                },
                choice: false,
                right: (row.saturating_sub(6)..)
                    .zip(0..7)
                    .filter(|(row, _)| self.right.get(*row) == Some(&true))
                    .fold(0, |rows, (_, at)| rows | 1 << at),
            },
            Page::Ask => Scene::Settings {
                hint: "要更改所选的设置吗".into(),
                choice: true,
                right: 0,
            },
            Page::Changed => Scene::Settings {
                hint: "设置已更改".into(),
                choice: false,
                right: 0,
            },
        }
    }
}

impl Console for Host {
    fn now_ms(&self) -> u64 {
        self.now
    }

    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        self.now += 30 + self.below(150);
        self.settle();
        let mut scene = self.scene();
        // 闪烁的光标常被读成 `l`，见实机记录。
        if let Scene::Keyboard { text, .. } = &mut scene
            && !text.is_empty()
            && self.below(3) == 0
        {
            text.push('l');
        }
        Ok(scene)
    }

    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        self.now += HOLD_MS;
        if !(self.lossy && self.below(8) == 0) {
            let delay = self.below(if self.lossy { 1_200 } else { 200 });
            // 反应有快慢，但按键不会颠倒次序。
            let last = self.queue.last().map_or(0, |(at, _)| *at);
            self.queue.push(((self.now + delay).max(last), key));
        }
        Ok(())
    }

    fn stride(&mut self, _: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        unreachable!("取名阶段不走路")
    }

    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        unreachable!("取名阶段不回桌面")
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        self.now += 100;
        self.settle();
        let page = self.index.map_or(0, |at| at / 15 * 15);
        let bar = self.bar().into_iter().skip(page).take(15).enumerate();
        Ok(bar
            .map(|(at, text)| Candidate {
                x: 149 + 64 * at as u32,
                text,
            })
            .collect())
    }

    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.now += ms;
        self.settle();
        Ok(())
    }

    fn say(&mut self, text: String) {
        self.logs.push(text);
    }
}

#[test]
fn spec35_names_the_trainer_and_changes_settings_on_any_host() {
    let plan = TrainerPlan::new(&config("小雨", "xiao yu")).unwrap();
    for seed in 1..=400 {
        let mut host = Host::new(seed, seed % 2 == 0);
        finish(&mut host, &plan).unwrap_or_else(|error| panic!("{seed}: {error} {:?}", host.logs));
        assert_eq!(host.text, "小雨", "{seed}");
        assert!(host.saved_right[7], "{seed}");
        // 不丢键时一次就能改对。
        assert!(host.lossy || host.opened == 1, "{seed}: {}", host.opened);
        assert_eq!(host.page, Page::Room, "{seed}");
    }
}

/// SPEC-35：候选翻到最后仍没有这个字，就停在键盘上，不选别的字，也不确认名字。
#[test]
fn spec35_a_missing_character_stops_without_choosing_another() {
    let plan = TrainerPlan::new(&config("小宇", "xiao yu")).unwrap();
    for seed in 1..=50 {
        let mut host = Host::new(seed, false);
        let error = finish(&mut host, &plan).unwrap_err();
        assert!(error.message.contains("没有找到“宇”"), "{}", error.message);
        assert_eq!(host.text, "小");
        assert_eq!(host.page, Page::Keyboard);
    }
}

pub(super) fn frame(image: RgbaImage) -> RawFrame {
    let (width, height) = (image.width(), image.height());
    RawFrame {
        source_id: "naming".into(),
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

/// 截图为 1280×720 实机画面。测试模型目录与内置开局的截图用例相同。
#[test]
#[ignore = "需要真实 OCR 模型：设置 VISION_TEST_MODEL_DIR"]
fn spec35_real_screens_are_recognized() {
    let models = PathBuf::from(env::var_os("VISION_TEST_MODEL_DIR").expect("模型目录"));
    let open = || {
        OrtPaddleOcrEngine::open(&models, models.join("onnxruntime.dll"), OcrBackend::Cpu)
            .expect("加载 OCR 模型")
    };
    let shots = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/naming");
    let key = |text: &str, row, col| Scene::Keyboard {
        text: text.into(),
        spot: Spot::Key(row, col),
    };
    let spot_on = |text: &str, left, word: &str| Scene::Keyboard {
        text: text.into(),
        spot: Spot::Candidate {
            left,
            text: word.into(),
        },
    };
    let settings = |hint: &str, choice, right| Scene::Settings {
        hint: hint.into(),
        choice,
        right,
    };
    let row = |x: &[u32], texts: &[&str]| -> Vec<Candidate> {
        let text = texts.iter().map(|text| (*text).to_owned());
        x.iter()
            .zip(text)
            .map(|(&x, text)| Candidate { x, text })
            .collect()
    };
    let expected = [
        ("photo", dialog("请选择你的照片", None)),
        ("empty", key("", 0, 0)),
        ("xiao", key("xiao", 1, 8)),
        ("first_candidate", spot_on("xiao", 126, "小")),
        ("rare_candidate", spot_on("xiao", 510, "潇")),
        ("last_page", spot_on("xiao", 522, "小龙")),
        ("suggestions", spot_on("小", 126, "说")),
        ("typed", key("小雨", 2, 4)),
        ("name_asked", dialog("是小雨吗", Some(true))),
        ("rival", Scene::Rival(Some(0))),
        ("rival_default", Scene::Rival(Some(1))),
        ("rival_asked", dialog("他叫久司啊是这个名字没错吗", Some(true))),
        (
            "caption",
            Scene::Caption(
                "最终搜索队的努力全部化为了乌有稀有的异色宝可梦红色暴鲤龙的身影他们连看都没看到一眼"
                    .into(),
            ),
        ),
        (
            "show",
            dialog("以上就是祝庆电视台为大家带来的全国联播的特别节目", None),
        ),
        ("room", Scene::Other),
        ("notes", Scene::Notes),
        ("menu", Scene::Menu { settings: false, pokemon: false }),
        ("menu_settings", Scene::Menu { settings: true, pokemon: false }),
        ("settings", settings("可以选择3种不同的消息显示速度", false, 0)),
        ("autosave_off", settings("可以选择是否自动记录", false, 0b100_0000)),
        ("save_asked", settings("要更改所选的设置吗", true, 0b100_0000)),
        ("saved", settings("设置已更改", false, 0b100_0000)),
        // 能走动的画面不能误认成对话或字幕。
        ("town_house", Scene::Other),
        ("town_door", Scene::Other),
        ("rival_door", Scene::Other),
        ("route", Scene::Other),
        ("save_new", Scene::Save { saved: false }),
        ("save_done", Scene::Save { saved: true }),
        ("dots", dialog("", None)),
        ("starter_no", dialog("嫩叶宝可梦草苗龟要选择这只宝可梦吗", Some(false))),
        ("starter_yes", dialog("嫩叶宝可梦草苗龟要选择这只宝可梦吗", Some(true))),
        ("battle", Scene::Battle { moves: false }),
        ("battle_moves", Scene::Battle { moves: true }),
        ("battle_exp", Scene::Experience),
        ("battle_text", dialog("草苗龟使出了撞击", None)),
        ("menu_three", Scene::Menu { settings: true, pokemon: false }),
        ("menu_bag", Scene::Menu { settings: false, pokemon: false }),
        ("menu_pokemon", Scene::Menu { settings: false, pokemon: true }),
        ("party", Scene::Party { menu: false }),
        ("party_menu", Scene::Party { menu: true }),
        ("summary", Scene::Summary { id: Some(481871) }),
    ];
    // 整页候选一次读出，位置为文字左缘。
    let bars = [
        (
            "xiao",
            row(
                &[
                    149, 213, 277, 341, 405, 469, 533, 597, 661, 725, 789, 853, 917, 981, 1045,
                ],
                &[
                    "小", "笑", "校", "消", "销", "效", "削", "肖", "晓", "萧", "孝", "傚", "効",
                    "咲", "哓",
                ],
            ),
        ),
        (
            "last_page",
            row(
                &[149, 269, 361, 453, 545, 637, 757],
                &["小学生", "校长", "消毒", "小儿", "小龙", "小朋友", "xiao"],
            ),
        ),
    ];
    let ocr = open();
    for (name, expected) in bars {
        let image = decode_image(&fs::read(shots.join(format!("{name}.jpg"))).unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let seen =
                super::candidates(&frame(image.resize_box(width, height).unwrap()), &ocr).unwrap();
            println!("{name} {height} {seen:?}");
            assert_eq!(seen.len(), expected.len(), "{name} {height}");
            for (seen, expected) in seen.iter().zip(&expected) {
                assert!(
                    seen.x.abs_diff(expected.x) <= 4,
                    "{name} {height} {seen:?} {expected:?}"
                );
                // 生僻字可能读错，常用字必须读对。
                assert!(
                    seen.text == expected.text || "傚効咲哓".contains(&expected.text),
                    "{name} {height} {seen:?} {expected:?}"
                );
            }
        }
    }
    drop(ocr);
    let wrong = Mutex::new(vec![]);
    let check = |(name, expected): &(&str, Scene), ocr: &dyn OcrEngine| {
        let image = decode_image(&fs::read(shots.join(format!("{name}.jpg"))).unwrap()).unwrap();
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let seen = recognize(&frame(image.resize_box(width, height).unwrap()), ocr).unwrap();
            let same = match (&seen, &expected) {
                (
                    Scene::Keyboard {
                        text: a,
                        spot: Spot::Candidate { left: x, text: v },
                    },
                    Scene::Keyboard {
                        text: b,
                        spot: Spot::Candidate { left: y, text: w },
                    },
                ) => a == b && x.abs_diff(*y) <= 6 && v == w,
                _ => seen == *expected,
            };
            if !same {
                wrong
                    .lock()
                    .unwrap()
                    .push(format!("{name} {height}：{seen:?}，应为 {expected:?}"));
            }
        }
    };
    // 调试构建逐张识别要一分多钟，分给几个线程。引擎同时只接受一个请求，忙时读不出文字，须各用各的。
    thread::scope(|scope| {
        for part in expected.chunks(expected.len().div_ceil(3)) {
            scope.spawn(|| {
                let ocr = open();
                part.iter().for_each(|screen| check(screen, &ocr));
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
