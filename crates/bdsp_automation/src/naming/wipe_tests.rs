use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Game,
    Running(bool),
    /// 桌面软件一栏。
    Icons,
    Buttons,
    Nav,
    Pane,
    Titles,
    Saves,
    Confirm,
    Deleted,
}

const BUTTONS: [&str; 5] = ["NintendoeShop", "相册", "手柄", "设置", "休眠模式"];
const NAV: [&str; 5] = ["支持", "飞行模式", "互联网", DATA, "用户"];
const PANE: [&str; 5] = [
    "主机SD卡间的数据移动",
    "批量清理数据",
    "保管保存数据",
    "管理截图与视频",
    DELETE,
];

struct Host {
    random: u64,
    now: u64,
    lossy: bool,
    at: At,
    row: usize,
    busy: u64,
    titles: Vec<&'static str>,
    title: usize,
    /// 珍钻各用户的名字，读不出的符号已经去掉。
    users: Vec<&'static str>,
    user: usize,
    /// 实际删除的软件和用户序号。
    deleted: Option<(&'static str, usize)>,
}

impl Host {
    fn new(seed: u64) -> Self {
        Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            lossy: seed.is_multiple_of(2),
            at: At::Game,
            row: 0,
            busy: 0,
            titles: vec![
                "Splatoon3",
                "宝可梦晶灿钻石",
                "宝可梦剑",
                "宝可梦明亮珍珠",
                "马力欧",
            ],
            title: 0,
            users: vec!["abcde", "def", "abc", "jkl"],
            user: 0,
            deleted: None,
        }
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn go(&mut self, at: At, row: usize) {
        (self.at, self.row) = (at, row);
        self.busy = self.now + 200 + self.below(2_500);
    }

    fn saves(&self) -> Vec<String> {
        let mut rows: Vec<String> = self
            .users
            .iter()
            .map(|name| format!("删除{name}的保存数据"))
            .collect();
        rows.push(ALL.into());
        rows
    }
}

impl Console for Host {
    fn now_ms(&self) -> u64 {
        self.now
    }

    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        unreachable!("删档不看游戏画面")
    }

    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        let seen = self.now;
        self.now += 50 + self.below(500);
        Ok(match self.at {
            _ if seen < self.busy => Screen::Unknown,
            At::Running(_) => Screen::Running,
            At::Icons => Screen::Home("宝可梦明亮珍珠".into()),
            _ => Screen::Unknown,
        })
    }

    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        self.now += HOLD_MS;
        if self.now < self.busy || self.lossy && self.below(6) == 0 {
            return Ok(());
        }
        let len = match self.at {
            At::Buttons => BUTTONS.len(),
            At::Nav => NAV.len(),
            At::Pane => PANE.len(),
            At::Titles => self.titles.len(),
            At::Saves => self.users.len() + 1,
            At::Confirm => 2,
            _ => 1,
        };
        match (self.at, key) {
            (At::Game, Key::Home) => self.go(At::Running(false), 0),
            (At::Running(false), Key::X) => self.go(At::Running(true), 0),
            (At::Running(false), Key::A) => self.go(At::Game, 0),
            (At::Running(true), Key::A) => self.go(At::Icons, 0),
            (At::Icons, Key::A) => panic!("删档途中打开了软件"),
            (At::Icons, Key::Down) => (self.at, self.row) = (At::Buttons, 0),
            (At::Buttons, Key::A) => {
                assert_eq!(BUTTONS[self.row], "设置");
                self.go(At::Nav, 1);
            }
            (At::Nav, Key::Right) => {
                assert_eq!(NAV[self.row], DATA);
                (self.at, self.row) = (At::Pane, 0);
            }
            (At::Pane, Key::A) => {
                assert_eq!(PANE[self.row], DELETE);
                self.go(At::Titles, 0);
            }
            (At::Titles, Key::A) => {
                self.title = self.row;
                self.go(At::Saves, 0);
            }
            (At::Saves, Key::A) => {
                self.user = self.row;
                self.go(At::Confirm, 1);
                self.busy += 1_500;
            }
            (At::Confirm, Key::A) => {
                assert_eq!(self.row, 0, "在“退出”上按了 A");
                self.deleted = Some((self.titles[self.title], self.user));
                self.go(At::Deleted, 0);
            }
            (_, Key::Home) => self.go(At::Icons, 0),
            (At::Buttons, Key::Left) | (_, Key::Up) => self.row = self.row.saturating_sub(1),
            (At::Buttons, Key::Right) | (_, Key::Down) => {
                self.row = (self.row + 1).min(len - 1);
            }
            _ => {}
        }
        Ok(())
    }

    fn stride(&mut self, _: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        unreachable!("删档不走动")
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        unreachable!("删档不取名")
    }

    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.now += ms;
        Ok(())
    }

    fn say(&mut self, _: String) {}
}

impl Shell for Host {
    fn system(&mut self) -> Result<System, WorkflowFailure> {
        // 画面取自识别之前，识别期间流程看不到变化。
        let seen = self.now;
        self.now += 50 + self.below(400);
        if seen < self.busy {
            return Ok(System::Other);
        }
        let list = |page: &str, item: &str, rows: String| System::List {
            page: page.into(),
            item: item.into(),
            rows,
        };
        Ok(match self.at {
            At::Buttons => System::Button(BUTTONS[self.row].into()),
            At::Nav => list("设置", NAV[self.row], String::new()),
            At::Pane => list("设置", PANE[self.row], String::new()),
            At::Titles => list(DELETE, self.titles[self.row], String::new()),
            At::Saves => {
                let rows = self.saves();
                list(self.titles[self.title], &rows[self.row], rows.concat())
            }
            At::Confirm => System::Confirm([DELETE, "退出"][self.row].into()),
            At::Deleted => System::Deleted,
            _ => System::Other,
        })
    }
}

fn owner(user: &str, title: &str) -> SaveOwner {
    SaveOwner {
        user: user.into(),
        title: title.into(),
    }
}

/// SPEC-36：丢键、画面快慢和列表次序都不影响，删掉的只能是本轮那个用户、那个版本的存档。
#[test]
fn spec36_wipes_only_the_save_this_round_created() {
    for seed in 1..=400 {
        for (index, user) in ["abcde", "def", "abc", "jkl"].into_iter().enumerate() {
            for title in ["宝可梦明亮珍珠", "宝可梦晶灿钻石"] {
                let mut host = Host::new(seed);
                wipe(&mut host, &owner(user, title))
                    .unwrap_or_else(|error| panic!("{seed} {user} {title}：{error}"));
                assert_eq!(host.deleted, Some((title, index)), "{seed}");
                assert_eq!(host.at, At::Icons, "{seed}");
            }
        }
    }
}

/// SPEC-36：用户名对不上、重名、版本不明或软件没有存档时停机，什么都不删。
#[test]
fn spec36_wipes_nothing_when_the_owner_is_uncertain() {
    for seed in 1..=60 {
        for (user, title, users) in [
            ("ab", "宝可梦明亮珍珠", vec!["abc", "def"]),
            ("abc", "宝可梦明亮珍珠", vec!["def"]),
            ("abc", "宝可梦明亮珍珠", vec!["abc", "def", "abc"]),
            ("", "宝可梦明亮珍珠", vec!["", "def"]),
            ("abc", "宝可梦", vec!["abc"]),
        ] {
            let mut host = Host::new(seed);
            host.users = users;
            assert!(
                wipe(&mut host, &owner(user, title)).is_err(),
                "{seed} {user}"
            );
            assert_eq!(host.deleted, None, "{seed} {user}");
        }
        let mut host = Host::new(seed);
        host.titles = vec!["宝可梦晶灿钻石", "宝可梦剑"];
        assert!(wipe(&mut host, &owner("abc", "宝可梦明亮珍珠")).is_err());
        assert_eq!(host.deleted, None);
    }
}

/// 截图取自实机，头像、用户名和其他软件已替换。
#[test]
#[ignore = "需要真实 OCR 模型：设置 VISION_TEST_MODEL_DIR"]
fn spec36_real_system_screens_are_recognized() {
    let models = std::path::PathBuf::from(std::env::var_os("VISION_TEST_MODEL_DIR").unwrap());
    let ocr = bdsp_actions::vision_ops::ocr::OrtPaddleOcrEngine::open(
        &models,
        models.join("onnxruntime.dll"),
        bdsp_actions::vision_ops::ocr::OcrBackend::Cpu,
    )
    .unwrap();
    let shots = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/system");
    let mut wrong = vec![];
    for (name, item) in [
        ("button", "设置"),
        ("nav", "飞行模式"),
        ("nav_data", DATA),
        ("pane", DELETE),
        ("titles", "宝可梦明亮珍珠"),
        ("saves", "删除abc的保存数据"),
        ("confirm_exit", "退出"),
        ("confirm", DELETE),
        ("deleted", ""),
    ] {
        let image = bdsp_actions::vision_ops::pixel::decode_image(
            &std::fs::read(shots.join(format!("{name}.jpg"))).unwrap(),
        )
        .unwrap();
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let frame = super::super::tests::frame(image.resize_box(width, height).unwrap());
            let seen = recognize_system(&frame, &ocr).unwrap();
            let same = match (&seen, name) {
                (System::Button(text), "button") => text == item,
                (System::Confirm(text), "confirm" | "confirm_exit") => text == item,
                (System::Deleted, "deleted") => true,
                (
                    System::List {
                        page, item: text, ..
                    },
                    "nav" | "nav_data" | "pane",
                ) => page.contains("设置") && text == item,
                (
                    System::List {
                        page, item: text, ..
                    },
                    "titles",
                ) => page.contains("保存数据") && edition(text) == Some(true),
                (
                    System::List {
                        page,
                        item: text,
                        rows,
                    },
                    "saves",
                ) => {
                    edition(page) == Some(true)
                        && text == item
                        && rows.matches(item).count() == 1
                        && rows.contains(ALL)
                }
                _ => false,
            };
            if !same {
                wrong.push(format!("{name} {height}：{seen:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
