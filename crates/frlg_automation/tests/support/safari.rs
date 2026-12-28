//! 虚拟的狩猎地带：入园对话、按住时长折算的走路、园内主菜单和抓捕菜单。
use super::{Ending, Game, Scene};

/// 从入口出发的一趟。走到 `goal` 才有草丛或水面，走错一格就遇不到。
#[derive(Clone, Debug, Default)]
pub struct Safari {
    /// 触发点相对入园处的格数，向右、向下为正。
    pub goal: (i32, i32),
    /// 可以上水的位置和朝向，走到那里按 A 才会上水。
    pub shore: Option<((i32, i32), &'static str)>,
    /// 每次遭遇里第几个动作（从 0 起）之后的结果，其余动作之后菜单再次出现。用完后重复最后一项。
    /// `Caught` 抓到，`Fled` 逃跑，`Fainted` 表示画面停在黑屏，认不出结果。
    pub fates: Vec<(usize, Scene)>,
    /// 第几次入园（从 0 起，含测量轮）走满多少格时跳出野生宝可梦。
    pub ambush: Option<(usize, i32)>,
    /// 途中遇敌时，关掉文字的那次按键之后多久出现抓捕菜单。0 按 300 ms 算。
    pub menu_ms: u64,
    /// 途中遇敌时，投球后菜单还残留多少毫秒。`None` 按 100 ms 算，下一项相同。
    pub menu_linger_ms: Option<u64>,
    /// 途中误投后，按 B 关掉结果的文字还残留多少毫秒。
    pub text_linger_ms: Option<u64>,
    /// 途中误投后多久出现结果。0 按平常的 5200 ms 算。
    pub result_ms: u64,
    /// 途中误投抓到后，按几次 B 回到地图。0 与平常一样按 3 次。
    pub closes: u8,
    /// 一趟只在途中遇敌一次，战斗结束后能继续走完。
    pub once: bool,
    /// 出场后抓捕菜单一直不出现。
    pub no_menu: bool,
}

/// 本次读档后的进度。
#[derive(Default)]
pub struct Outing {
    /// 入园对话按过几次 A，`None` 表示还没有走到服务台前。
    pub talked: Option<usize>,
    pushed: Option<u64>,
    inside: bool,
    at: (i32, i32),
    facing: Option<&'static str>,
    held: Option<(u64, &'static str)>,
    running: bool,
    surfing: bool,
    surf_keys: usize,
    ambushed: bool,
    met: bool,
    steps: i32,
    /// 抓捕菜单的光标，右、下各为 1。
    cursor: (u8, u8),
    acts: usize,
    balls: usize,
    /// 已被送回园外。
    pub ejected: bool,
}

const DIRECTIONS: [&str; 4] = ["UP", "DOWN", "LEFT", "RIGHT"];

impl Game {
    /// 全部遭遇里实际做过的动作：L 投球，T 诱饵，R 石头，X 逃跑。每次遭遇以 `/` 开头。
    pub fn safari_acts(&self) -> &str {
        &self.log
    }

    /// 测量轮之后，正在园里走路。
    pub fn walks_again(&self, at: u64) -> bool {
        self.trips > 1 && self.outing.inside && matches!(self.scene(at), Scene::Map | Scene::Black)
    }

    pub(super) fn bag_tv(&self) -> bool {
        self.setup.safari.is_some() || !self.setup.bites.is_empty()
    }

    // 园内主菜单首行是 RETIRE，其余顺延一行。
    pub(super) fn party_row(&self) -> u8 {
        1 + u8::from(self.outing.inside && !self.outing.ejected)
    }

    // 每一格都是不同的画面。园外沿用读档站位，触发点用 `spot`。
    pub(super) fn safari_place(&self) -> Option<u64> {
        let safari = self.setup.safari.as_ref()?;
        let outing = &self.outing;
        Some(if outing.ejected {
            800
        } else if !outing.inside {
            self.setup.place
        } else if outing.at == safari.goal {
            self.setup.spot
        } else {
            (2000 + outing.at.0 * 100 + outing.at.1) as u64
        })
    }

    pub(super) fn safari_tilt(&mut self, now: u64, y: u8) {
        if self.setup.safari.is_none() {
            return;
        }
        let outing = &mut self.outing;
        if y == 0 {
            outing.pushed = Some(now);
        } else if let Some(since) = outing.pushed.take()
            && !outing.inside
            && now - since >= 450
        {
            outing.talked = Some(0);
            self.turn(now, &[(1200, Scene::Dialog)]);
        }
    }

    /// 松开方向键，按住的时长折算成走了几格。附录 A.6 的按住时长是反推的：转身 400，每格 400，再除以 3。
    pub(super) fn safari_release(&mut self, now: u64, key: &str) {
        if key == "B" {
            self.outing.running = false;
        }
        let Some((since, held)) = self.outing.held.filter(|(_, held)| *held == key) else {
            return;
        };
        self.outing.held = None;
        let turned = self.outing.facing != Some(held);
        self.outing.facing = Some(held);
        // 没有按住 B 在陆地上只是走，格数减半。
        let pace = if self.outing.running || self.outing.surfing {
            1
        } else {
            2
        };
        let moved = (now - since) as i32 * 3 / pace - if turned { 400 } else { 0 };
        let steps = ((moved + 160 + 200) / 400).max(0);
        let (x, y) = &mut self.outing.at;
        match held {
            "UP" => *y -= steps,
            "DOWN" => *y += steps,
            "LEFT" => *x -= steps,
            _ => *x += steps,
        }
        self.outing.steps += steps;
        let ambush = self.setup.safari.as_ref().and_then(|safari| safari.ambush);
        let trip = self.trips - 1;
        let again = self
            .setup
            .safari
            .as_ref()
            .is_some_and(|safari| !safari.once);
        if ambush.is_some_and(|(wanted, at)| wanted == trip && self.outing.steps >= at)
            && (again || !self.outing.met)
            && self.scene(now) == Scene::Map
        {
            self.outing.running = false;
            self.outing.ambushed = true;
            self.outing.met = true;
            self.meet(now, 2600);
        }
    }

    // 狩猎地带自己的按键，不属于这里的返回 false。
    pub(super) fn safari_key(&mut self, now: u64, key: &str) -> bool {
        let Some(safari) = self.setup.safari.clone() else {
            return false;
        };
        match (self.scene(now), key) {
            // 走到服务台前：说完 9 句话就入园。
            (Scene::Dialog, "A") if !self.outing.inside => {
                let talked = self.outing.talked.get_or_insert(0);
                *talked += 1;
                if *talked == 9 {
                    self.trips += 1;
                    self.outing = Outing {
                        inside: true,
                        facing: Some("UP"),
                        ..Outing::default()
                    };
                    self.turn(now, &[(100, Scene::Black), (4600, Scene::Map)]);
                } else {
                    self.turn(now, &[(100, Scene::Black), (1200, Scene::Dialog)]);
                }
                true
            }
            (Scene::Map, "B") => {
                self.outing.running = true;
                true
            }
            (Scene::Map, _) if DIRECTIONS.contains(&key) => {
                if self.outing.inside {
                    let held = DIRECTIONS.into_iter().find(|name| *name == key);
                    self.outing.held = held.map(|name| (now, name));
                }
                true
            }
            (Scene::Map, "A") => {
                let facing = self.outing.facing.unwrap_or("UP");
                if safari.shore == Some((self.outing.at, facing)) && !self.outing.surfing {
                    self.outing.surf_keys += 1;
                    if self.outing.surf_keys == 3 {
                        self.outing.surfing = true;
                        // 上水本身走了一格。
                        match facing {
                            "UP" => self.outing.at.1 -= 1,
                            _ => self.outing.at.0 -= 1,
                        }
                    }
                }
                true
            }
            // 站错地方时没有鱼可钓。
            (Scene::Map, "Y") if self.outing.at != safari.goal => true,
            // 文字关掉后只停留 30 ms，慢的识图不能靠它的残留发现战斗。
            (Scene::Battle { .. }, "A" | "B") => {
                self.outing.cursor = (0, 0);
                self.outing.acts = 0;
                self.log.push('/');
                let next = match self.mon().ending {
                    Ending::LateShiny => Scene::LateReady,
                    // 还没轮到玩家行动，战斗就结束了。
                    Ending::Fainted => Scene::Fled,
                    _ => Scene::ReadyWithoutHp,
                };
                // 途中遇到时菜单出得快，后面盲按的 A 会真的投出球。
                let (gone, ready) = if self.outing.ambushed {
                    (
                        30,
                        if safari.menu_ms == 0 {
                            300
                        } else {
                            safari.menu_ms
                        },
                    )
                } else {
                    (100, 2800)
                };
                let next = if safari.no_menu { Scene::Black } else { next };
                self.turn(now, &[(gone, Scene::Black), (ready, next)]);
                true
            }
            (Scene::ReadyWithoutHp, _) => {
                let cursor = &mut self.outing.cursor;
                match key {
                    "LEFT" => cursor.0 = 0,
                    "RIGHT" => cursor.0 = 1,
                    "UP" => cursor.1 = 0,
                    "DOWN" => cursor.1 = 1,
                    "A" => self.act(now, &safari),
                    _ => {}
                }
                true
            }
            // 逃跑和球用完的提示按 B 关掉。
            (Scene::Fled | Scene::OutOfBalls, "B") => {
                let gone = self.text_linger();
                self.turn(now, &[(gone, Scene::Black), (1500, Scene::Map)]);
                true
            }
            (Scene::Fled | Scene::OutOfBalls, _) => true,
            _ => false,
        }
    }

    fn act(&mut self, now: u64, safari: &Safari) {
        let act = match self.outing.cursor {
            (0, 0) => 'L',
            (_, 0) => 'T',
            (0, _) => 'R',
            _ => 'X',
        };
        self.log.push(act);
        let index = self.outing.acts;
        self.outing.acts += 1;
        self.outing.balls += usize::from(act == 'L');
        let last = safari.fates.len() - 1;
        let (at, fate) = safari.fates[(self.seen - 1).min(last)];
        let next = match fate {
            _ if act == 'X' => Scene::Fled,
            Scene::Fainted if index == at => Scene::Black,
            fate if index == at => fate,
            _ if self.outing.balls == 30 => {
                self.turn(
                    now,
                    &[
                        (100, Scene::Bag),
                        (5200, Scene::Broke),
                        (7000, Scene::OutOfBalls),
                    ],
                );
                return;
            }
            _ => Scene::ReadyWithoutHp,
        };
        if next == Scene::Caught && self.outing.balls == 30 {
            self.outing.ejected = true;
        }
        let shown = if act == 'L' { 5200 } else { 3000 };
        let shown = if self.outing.ambushed && safari.result_ms > 0 {
            safari.result_ms
        } else {
            shown
        };
        let gone = safari.menu_linger_ms.filter(|_| self.outing.ambushed);
        let gone = gone.unwrap_or(100);
        // 没抓到时先出现挣脱的提示，再回到菜单。
        if self.outing.ambushed && safari.result_ms > 0 && next == Scene::ReadyWithoutHp {
            let broke = (shown, Scene::Broke);
            self.turn(now, &[(gone, Scene::Bag), broke, (shown + 1500, next)]);
            return;
        }
        self.turn(now, &[(gone, Scene::Bag), (shown, next)]);
    }

    /// 按 B 关掉抓到或逃跑的文字之后，它还停留多久。
    pub(super) fn text_linger(&self) -> u64 {
        let safari = self.setup.safari.as_ref();
        let given = safari.and_then(|safari| safari.text_linger_ms);
        given.filter(|_| self.outing.ambushed).unwrap_or(100)
    }

    /// 抓到后按几次 B 才回到地图。
    pub(super) fn closes(&self) -> u8 {
        let safari = self.setup.safari.as_ref();
        let given = safari.map_or(0, |safari| safari.closes);
        if self.outing.ambushed && given > 0 {
            given
        } else {
            3
        }
    }
}
