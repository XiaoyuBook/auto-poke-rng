use super::*;

/// 实机地图的格子版：只摆出路线附近的墙、信箱、路牌和触发剧情的位置。
/// 向右为 x 正方向，向下为 y 正方向，每个地方以进入时的位置为原点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Bedroom,
    Home,
    Town,
    RivalHome,
    RivalRoom,
    Route,
    Lake,
}

#[derive(Clone, Debug, PartialEq)]
enum Page {
    Walk,
    /// 剧情的剩余各页。空页代表只有标点。
    Talk(Vec<&'static str>),
    Menu(usize),
    Save,
    Balls,
    Pick(bool),
    Battle(bool),
    Experience,
    Party(bool),
    Summary,
    Notes,
}

struct World {
    random: u64,
    now: u64,
    lossy: bool,
    place: Place,
    at: (i32, i32),
    facing: Key,
    /// 刚切换完场景，还没有走过。
    fresh: bool,
    /// 已经发生过的剧情数。
    told: u32,
    page: Page,
    /// 画面切换或动画的结束时刻，此前按键无效且读不出内容。
    busy: u64,
    saved_at: Option<(Place, (i32, i32))>,
    hits: u32,
}

impl World {
    fn new(seed: u64, lossy: bool) -> Self {
        Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            now: 0,
            lossy,
            place: Place::Bedroom,
            at: (0, 0),
            facing: Key::Right,
            fresh: false,
            told: 0,
            page: Page::Walk,
            busy: 0,
            saved_at: None,
            hits: 0,
        }
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % limit
    }

    fn free(&self, (x, y): (i32, i32)) -> bool {
        match self.place {
            Place::Bedroom => y == 0 && (-3..=6).contains(&x) || (x, y) == (5, -1),
            Place::Home => (0..=4).contains(&y) && (-9..=1).contains(&x),
            // 信箱、路牌和两栋房子。
            Place::Town => {
                y >= -40
                    && ![(-2, -1), (-7, -11), (-5, -8)].contains(&(x, y))
                    && !(y == -1 && (-1..=2).contains(&x))
                    && !(y == -11 && (-12..=-8).contains(&x))
                    && (y > -14 || (-5..=-3).contains(&x))
            }
            Place::RivalHome => (-7..=0).contains(&y) && (-5..=5).contains(&x),
            Place::RivalRoom => y == 0 && (0..=6).contains(&x),
            Place::Route => {
                y == 0 && (-29..=2).contains(&x)
                    || x == -29 && (-4..=0).contains(&y)
                    || y == 1 && (0..=2).contains(&x)
                    || y == -4 && (-31..=-29).contains(&x)
            }
            Place::Lake => unreachable!(),
        }
    }

    fn tell(&mut self, pages: &[&'static str]) {
        self.told += 1;
        self.page = Page::Talk(pages.to_vec());
        self.busy = self.now + 300 + self.below(1_500);
    }

    fn enter(&mut self, place: Place, at: (i32, i32), facing: Key) -> Stride {
        (self.place, self.at, self.facing) = (place, at, facing);
        self.fresh = true;
        self.now += 1_000 + self.below(4_000);
        Stride::Door
    }

    /// 走到这一格的边上再往 `key` 走时，触发的剧情或切换。
    fn trigger(&mut self, key: Key) -> Option<Stride> {
        match (self.place, self.at, key, self.told) {
            (Place::Bedroom, (5, -1), Key::Right, 0) => {
                self.enter(Place::Home, (0, 0), Key::Down);
                self.tell(&["小雨", "刚才久司来叫你了", "也不知道是有什么事但他说很紧急"]);
                Some(Stride::Door)
            }
            (Place::Home, (-4, 4), Key::Left, 1) => {
                self.at = (-5, 4);
                self.tell(&[
                    "对了小雨",
                    "那里会窜出野生的宝可梦",
                    "你要是有了自己的宝可梦那就不要紧了",
                ]);
                Some(Stride::Dialog)
            }
            (Place::Home, (-5, 4), Key::Down, 2) => {
                Some(self.enter(Place::Town, (0, 0), Key::Down))
            }
            (Place::Town, (-10, -10), Key::Left, 2) => {
                self.at = (-11, -10);
                self.tell(&["咚", "搞什么啊", "要是迟到就罚款100万", "忘东西了"]);
                Some(Stride::Dialog)
            }
            (Place::Town, (-11, -10), Key::Up, 3) => {
                Some(self.enter(Place::RivalHome, (0, 0), Key::Up))
            }
            (Place::RivalHome, (-4, -7), Key::Right, 3) => {
                self.enter(Place::RivalRoom, (0, 0), Key::Up);
                self.tell(&[
                    "带上包包和冒险笔记吧",
                    "",
                    "我在道路上等你要是迟到就罚款1000万",
                ]);
                Some(Stride::Door)
            }
            (Place::RivalRoom, (0, 0), Key::Left, 4) => {
                Some(self.enter(Place::RivalHome, (-4, -7), Key::Left))
            }
            (Place::RivalHome, (0, 0), Key::Down, 4) => {
                Some(self.enter(Place::Town, (-11, -10), Key::Down))
            }
            (Place::Town, (-5, -30), Key::Up, 4) => {
                (self.place, self.at) = (Place::Route, (0, 1));
                self.tell(&["喂喂刚才的节目你看了吧", "我们俩就去把它给找出来吧"]);
                Some(Stride::Dialog)
            }
            (Place::Route, (-31, -4), Key::Up, 5) => {
                assert_eq!(self.saved_at, Some((Place::Route, (-31, -4))));
                self.place = Place::Lake;
                self.tell(&["到湖边了", "", "是精灵球", "要选哪一只"]);
                Some(Stride::Dialog)
            }
            _ => None,
        }
    }

    /// 按一下方向键：朝向不同只转身，前面走得通就走一格。返回触发的剧情或切换。
    fn go(&mut self, key: Key) -> Option<Stride> {
        if self.facing != key {
            self.facing = key;
            return None;
        }
        let event = self.trigger(key);
        if event.is_none() {
            let (dx, dy) = match key {
                Key::Up => (0, -1),
                Key::Down => (0, 1),
                Key::Left => (-1, 0),
                Key::Right => (1, 0),
                _ => unreachable!(),
            };
            let next = (self.at.0 + dx, self.at.1 + dy);
            if self.free(next) {
                self.at = next;
            }
        }
        event
    }

    fn press_now(&mut self, key: Key) {
        match (self.page.clone(), key) {
            (Page::Talk(mut pages), Key::A) => {
                pages.remove(0);
                self.busy = self.now + 200 + self.below(3_000);
                self.page = if !pages.is_empty() {
                    Page::Talk(pages)
                } else if self.told == 6 && self.hits == 0 {
                    Page::Pick(false)
                } else {
                    Page::Walk
                };
            }
            (Page::Balls, Key::A) => self.page = Page::Pick(false),
            (Page::Pick(_), Key::Up | Key::Down) => self.page = Page::Pick(key == Key::Up),
            (Page::Pick(yes), Key::A) => {
                if !yes {
                    self.page = Page::Balls;
                    return;
                }
                self.busy = self.now + 9_000;
                self.page = Page::Battle(false);
            }
            (Page::Battle(false), Key::A) => self.page = Page::Battle(true),
            (Page::Battle(true), Key::A) => {
                self.hits += 1;
                self.busy = self.now + 6_000 + self.below(6_000);
                self.page = Page::Battle(false);
                if self.hits == 3 {
                    self.page = Page::Experience;
                }
            }
            (Page::Experience, Key::A) => {
                self.tell(&["你的草苗龟好厉害啊", "你先走吧", "这小家伙待一会儿"]);
            }
            (Page::Battle(_) | Page::Experience, Key::X) => panic!("战斗中不能按 X"),
            (Page::Walk, Key::Up | Key::Down | Key::Left | Key::Right) => {
                panic!("走路只能用 stride")
            }
            (Page::Walk, Key::X) => self.page = Page::Menu(if self.told > 6 { 2 } else { 1 }),
            (Page::Menu(_), Key::R) => self.page = Page::Save,
            (Page::Menu(_), Key::B) => self.page = Page::Walk,
            (Page::Menu(at), Key::Left) => self.page = Page::Menu(at.saturating_sub(1)),
            (Page::Menu(at), Key::A) => {
                assert_eq!((at, self.told), (0, 7), "只能打开宝可梦");
                self.page = Page::Party(false);
            }
            (Page::Save, Key::A) => {
                self.saved_at = Some((self.place, self.at));
                self.busy = self.now + 2_000;
                self.page = Page::Walk;
            }
            (Page::Save, Key::B) => self.page = Page::Menu(1),
            (Page::Party(false), Key::A) => self.page = Page::Party(true),
            (Page::Party(true), Key::A) => self.page = Page::Summary,
            (Page::Summary, Key::Right) => self.page = Page::Notes,
            (Page::Notes, Key::Right) => panic!("越过了训练家笔记"),
            _ => {}
        }
    }
}

impl Console for World {
    fn now_ms(&self) -> u64 {
        self.now
    }

    fn look(&mut self) -> Result<Scene, WorkflowFailure> {
        self.now += 30 + self.below(150);
        if self.now < self.busy {
            return Ok(Scene::Other);
        }
        Ok(match &self.page {
            Page::Walk | Page::Balls => Scene::Other,
            Page::Talk(pages) => Scene::Dialog {
                text: pages[0].into(),
                choice: None,
            },
            Page::Menu(at) => Scene::Menu {
                settings: *at == if self.told > 6 { 2 } else { 1 },
                pokemon: self.told > 6 && *at == 0,
            },
            Page::Save => Scene::Save {
                saved: self.saved_at.is_some(),
            },
            Page::Pick(yes) => Scene::Dialog {
                text: "要选择这只宝可梦吗".into(),
                choice: Some(*yes),
            },
            Page::Battle(moves) => Scene::Battle { moves: *moves },
            Page::Experience => Scene::Experience,
            Page::Party(menu) => Scene::Party { menu: *menu },
            Page::Summary => Scene::Summary { id: Some(481_871) },
            Page::Notes => Scene::Notes,
        })
    }

    fn press(&mut self, key: Key) -> Result<(), WorkflowFailure> {
        self.now += HOLD_MS;
        if self.now >= self.busy && !(self.lossy && self.below(8) == 0) {
            self.press_now(key);
        }
        Ok(())
    }

    fn stride(&mut self, leg: Option<(Key, u32)>) -> Result<Stride, WorkflowFailure> {
        let mut ms = leg.map_or(0, |(_, cells)| hold_ms(cells));
        self.now += ms + STRIDE_MS;
        if matches!(self.page, Page::Talk(_)) {
            return Ok(if self.now >= self.busy {
                Stride::Dialog
            } else {
                Stride::Still
            });
        }
        assert_eq!(self.page, Page::Walk);
        let Some((key, _)) = leg else {
            return Ok(Stride::Still);
        };
        if self.lossy && self.below(10) == 0 {
            return Ok(Stride::Still);
        }
        // 按下和松开的时刻有误差，转身也占去一点时间，实机规律是余下时长向上取整。
        ms = ms + self.below(80) - 40;
        if self.facing != key {
            self.facing = key;
            ms = ms.saturating_sub(40);
        }
        let mut cells = ms.div_ceil(267);
        // 电脑繁忙时按住的时长误差更大，实机上长路曾少走一格。
        if cells >= 8 && self.below(4) == 0 {
            cells -= 1;
        }
        // 刚换场景时游戏还没接受按键，实机上进门后的“左 4 格”只走了 2 格。
        if std::mem::take(&mut self.fresh) && self.below(3) == 0 {
            cells = cells.saturating_sub(1 + self.below(2));
        }
        let from = self.at;
        for left in (0..cells).rev() {
            match self.go(key) {
                Some(Stride::Door) => {
                    assert_eq!(left, 0, "进门后还按着方向键");
                    return Ok(Stride::Door);
                }
                // 剧情晚一点才弹出对话框时，只看得到走动。
                Some(_) if self.below(2) == 0 => return Ok(Stride::Moved),
                Some(event) => return Ok(event),
                None => {}
            }
        }
        Ok(if self.at == from {
            Stride::Still
        } else {
            Stride::Moved
        })
    }

    fn desktop(&mut self) -> Result<Screen, WorkflowFailure> {
        unreachable!("路上不回桌面")
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, WorkflowFailure> {
        unreachable!("路上不取名")
    }

    fn wait_ms(&mut self, ms: u64) -> Result<(), WorkflowFailure> {
        self.now += ms;
        Ok(())
    }

    fn say(&mut self, _: String) {}
}

/// SPEC-36：丢键、转身、按键误差和加载快慢都不影响路线，存档点固定，最后读出 ID。
#[test]
fn spec36_walks_saves_fights_and_reads_the_id_on_any_host() {
    for seed in 1..=300 {
        let mut world = World::new(seed, seed % 2 == 0);
        let id = run(&mut world).unwrap_or_else(|error| {
            panic!(
                "{seed}: {error} {:?} {:?} {:?}",
                world.place, world.at, world.page
            )
        });
        assert_eq!(id, 481_871, "{seed}");
        assert_eq!(world.saved_at, Some((Place::Route, (-31, -4))), "{seed}");
    }
}

/// SPEC-36：久司家里前面少走几格都能靠墙对齐，再上楼或出门。原反例：停在楼梯右侧，对着墙按到停机。
#[test]
fn spec36_realigns_on_the_walls_when_a_door_does_not_open() {
    for (name, told, next, top) in [
        ("上楼找久司", 3, Place::RivalRoom, -7),
        ("离开久司家", 4, Place::Town, 0),
    ] {
        let (_, legs, realign) = TO_LAKE.into_iter().find(|part| part.0 == name).unwrap();
        for (x, y, seed) in
            (-5..=0).flat_map(|x| (top..=0).flat_map(move |y| (1..=10).map(move |s| (x, y, s))))
        {
            let mut world = World::new(seed, seed % 2 == 0);
            (world.place, world.at, world.told) = (Place::RivalHome, (x, y), told);
            travel(&mut world, (name, &legs[legs.len() - 1..], realign))
                .unwrap_or_else(|error| panic!("{name} {x},{y} {seed}: {error}"));
            assert_eq!(world.place, next, "{name} {x},{y} {seed}");
        }
    }
}

/// SPEC-37：选定后打完战斗，停在训练家笔记，不多翻一页。
#[test]
fn spec37_finishes_the_battle_and_stops_on_the_trainer_notes() {
    for seed in 1..=300 {
        let mut world = World::new(seed, seed % 2 == 0);
        (world.told, world.page) = (6, Page::Battle(false));
        super::super::reload::open_notes(&mut world)
            .unwrap_or_else(|error| panic!("{seed}: {error} {:?}", world.page));
        assert_eq!(world.page, Page::Notes, "{seed}");
    }
}

/// 逐帧给出画面，检查走一格、没走动、切换场景和对话框的判断。
#[test]
fn spec36_a_step_counts_only_when_the_whole_picture_moved() {
    let still: Vec<u8> = (0..1_000u32).map(|i| (i * 37 % 200 + 30) as u8).collect();
    let shifted: Vec<u8> = still.iter().skip(1).chain([&30]).copied().collect();
    // 路人或水面只改变一小部分。
    let mut passer = still.clone();
    passer[..30].fill(250);
    let dark = vec![0u8; 1_000];
    let play = |frames: &dyn Fn(u64) -> (Vec<u8>, bool)| {
        let mut now = 1_000;
        judge(&still, 1_000, || {
            now += 33;
            let (grid, dialog) = frames(now - 1_000);
            Ok((now, grid, dialog))
        })
        .unwrap()
    };
    assert_eq!(play(&|_| (still.clone(), false)), Stride::Still);
    assert_eq!(play(&|_| (passer.clone(), false)), Stride::Still);
    // 采集滞后 300 毫秒才看到移动。
    let moved = |at: u64| {
        if at < 300 {
            still.clone()
        } else {
            shifted.clone()
        }
    };
    assert_eq!(play(&|at| (moved(at), false)), Stride::Moved);
    assert_eq!(play(&|at| (still.clone(), at > 400)), Stride::Dialog);
    let door = |at: u64| match at {
        0..=400 => still.clone(),
        401..=900 => dark.clone(),
        _ => shifted.clone(),
    };
    assert_eq!(play(&|at| (door(at), false)), Stride::Door);
}
