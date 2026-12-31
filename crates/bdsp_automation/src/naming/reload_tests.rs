use super::*;

#[derive(Clone, Debug, PartialEq)]
enum At {
    /// 游戏在前台，战斗后的画面或任何别处。
    Game,
    Desk {
        running: bool,
        prompt: bool,
    },
    /// 启动、标题和读档，附还需按几下 A。
    Boot(u32),
    Field,
    Menu,
    Lake,
    Talk(usize),
}

/// 走进湖里之后依次出现的对话。末句之后不能再按 A。
const PAGES: [&str; 15] = [
    "到湖边了去找红色暴鲤龙吧",
    "怎么了",
    "博士那边没什么异常情况哦",
    "唔嗯这样啊说不定是我多心了",
    "但总觉得有些地方和以前不一样了",
    "也罢光是看到这湖",
    "小光我们回去吧",
    "博士您4年没来神奥地区了",
    "唔嗯我还是觉得神奥地区",
    "是个适合做研究的地方",
    "抱歉请让一下路",
    "对不起请让我们过一下",
    "怎么回事刚才那两人",
    "越过测种的一句",
    "越过测种的一句",
];
const STOP: usize = 12;

struct Host {
    random: u64,
    now: u64,
    lossy: bool,
    at: At,
    busy: u64,
    /// 对话从哪一刻开始逐字显示。
    since: u64,
    homes: Vec<u64>,
    title: &'static str,
}

impl Host {
    fn new(seed: u64, at: At) -> Self {
        Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            lossy: seed.is_multiple_of(2),
            at,
            busy: 0,
            since: 0,
            homes: Vec::new(),
            title: "宝可梦明亮珍珠",
        }
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn go(&mut self, at: At, busy: u64) {
        self.at = at;
        self.busy = self.now + busy;
        self.since = self.busy;
    }
}

impl Console for Host {
    fn now_ms(&self) -> u64 {
        self.now
    }

    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        // 画面取自识别之前，识别期间流程看不到变化。
        let seen = self.now;
        self.now += 50 + self.below(900);
        if seen < self.busy {
            return Ok(Scene::Other);
        }
        Ok(match self.at {
            At::Menu => Scene::Menu {
                settings: true,
                pokemon: false,
            },
            At::Talk(page) => Scene::Dialog {
                text: PAGES[page]
                    .chars()
                    .take(1 + ((seen - self.since) / 60) as usize)
                    .collect(),
                choice: None,
            },
            _ => Scene::Other,
        })
    }

    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        let seen = self.now;
        self.now += 50 + self.below(900);
        Ok(match self.at {
            _ if seen < self.busy => Screen::Unknown,
            At::Desk { running: true, .. } => Screen::Running,
            At::Desk { running: false, .. } => Screen::Home(self.title.into()),
            _ => Screen::Unknown,
        })
    }

    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        self.now += HOLD_MS;
        if key == Key::Home {
            self.homes.push(self.now);
        }
        // 测种的一句绝不能再按 A。
        assert!(
            !(key == Key::A && self.at == At::Talk(STOP)),
            "越过了测种的对话"
        );
        if self.now < self.busy || self.lossy && self.below(8) == 0 {
            return Ok(());
        }
        let load = 200 + self.below(3_000);
        match (self.at.clone(), key) {
            (At::Game, Key::Home) => self.go(
                At::Desk {
                    running: true,
                    prompt: false,
                },
                load,
            ),
            (
                At::Desk {
                    running: true,
                    prompt: false,
                },
                Key::X,
            ) => self.go(
                At::Desk {
                    running: true,
                    prompt: true,
                },
                300,
            ),
            (
                At::Desk {
                    running: true,
                    prompt: false,
                },
                Key::A,
            ) => self.go(At::Game, load),
            (
                At::Desk {
                    running: true,
                    prompt: true,
                },
                Key::A,
            ) => self.go(
                At::Desk {
                    running: false,
                    prompt: false,
                },
                load,
            ),
            (At::Desk { running: false, .. }, Key::A) => self.go(At::Boot(4), 1_000),
            (At::Boot(1), Key::A) => self.go(At::Field, 1_000 + load),
            (At::Boot(left), Key::A) => self.go(At::Boot(left - 1), load * 4),
            (At::Field, Key::X) => self.go(At::Menu, 200),
            (At::Menu, Key::B) => self.go(At::Field, 200),
            (At::Menu, Key::A) => panic!("菜单打开后不能按 A"),
            // 文字没显示完时按键无效。
            (At::Talk(page), Key::A)
                if self.now - self.since >= 60 * PAGES[page].chars().count() as u64 =>
            {
                let pause = self.below(1_500);
                self.go(At::Talk(page + 1), pause);
            }
            _ => {}
        }
        Ok(())
    }

    fn stride(&mut self, leg: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        self.now += 1_500;
        assert_eq!(leg.unwrap().0, Key::Up);
        if self.lossy && self.below(8) == 0 {
            return Ok(Stride::Still);
        }
        assert_eq!(self.at, At::Field, "只在读回存档后走动");
        self.at = At::Lake;
        self.go(At::Talk(0), 0);
        Ok(Stride::Dialog)
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        unreachable!("读档不取名")
    }

    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.now += ms;
        Ok(())
    }

    fn say(&mut self, _: String) {}
}

/// SPEC-37：从游戏内或桌面出发，丢键和加载快慢都不影响，最后停在测种的一句并放大画面。
#[test]
fn spec37_reloads_the_save_and_stops_where_the_seed_is_measured() {
    for seed in 1..=400 {
        let from = match seed % 3 {
            0 => At::Desk {
                running: false,
                prompt: false,
            },
            1 => At::Desk {
                running: true,
                prompt: false,
            },
            _ => At::Game,
        };
        let mut host = Host::new(seed, from);
        reload(&mut host)
            .unwrap_or_else(|error| panic!("{seed}: {error} {:?} {}", host.at, host.now));
        assert_eq!(host.at, At::Talk(STOP), "{seed}");
        let last = host.homes.len() - 2;
        assert_eq!(
            host.homes[last + 1] - host.homes[last],
            ZOOM_GAP_MS + HOLD_MS
        );
    }
}

/// SPEC-37：桌面光标不在珍钻上时停机，不打开别的软件。
#[test]
fn spec37_never_opens_another_game() {
    let mut host = Host::new(
        1,
        At::Desk {
            running: false,
            prompt: false,
        },
    );
    host.title = "别的游戏";
    let error = reload(&mut host).unwrap_err();
    assert!(error.message.contains("别的游戏"), "{error}");
}
