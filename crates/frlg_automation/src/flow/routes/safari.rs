//! 狩猎地带（#10 附录 A.6）：入园、走到触发点，再用甜甜香气或三种钓竿遇敌，按顺序投球、丢诱饵和石头。
//!
//! 按键与等待取自 0.0.3 对照数据 `safari_*`，由 `tests/flow/safari.rs` 逐键逐毫秒核对。
//! 四个区的钓鱼遭遇表相同，对照脚本统一在中央区的水边钓，这里照做。冲浪不做。
//!
//! 现在都不能运行：园内主菜单的识图样本、存档站位和走路路线都没有实机记录。补齐后把 `blocked` 改为 `None`。
use super::{
    FIRE_RED, Kind, NO_SAFARI_MENU, NO_TITLE_SAFARI, Need, PartySlot, Route, Target, Tv,
    on_leaf_green, roaming::run_ms,
};
use crate::{
    flow::{Event, Flow, Frame, Key, steps::ms},
    map_reference::LearnOutcome,
};
use frlg_rng::pokemon::EncounterType;
use std::time::Duration;

/// 走路时发现战斗用。
pub(super) const LABELS: &[&str] = &["野生出现"];

/// 走完一段后的等待。
const LEG_MS: u64 = 350;
/// 按下 B 之后、松开 B 之后和上岸之后的等待。
const PACE_MS: u64 = 500;

/// 走到水边后先等这么久再认地图，余下的 [`PACE_MS`] 用来认。
const SETTLE_MS: u64 = 300;
/// 按 A 之前，确认没有战斗的那一帧最多早于此刻多少毫秒。
const FRESH_MS: u64 = 60;

/// 一段路：方向和格数。
type Leg = (Key, u64);

/// 从入园到触发点的一步。
enum Step {
    /// 按住 B 跑完各段。
    Run(&'static [Leg]),
    /// 面朝水面上水，算走了一格。
    Surf,
    /// 在水面上走完各段，随后上岸。
    Swim(&'static [Leg]),
    /// 站着等：换区时画面切换，或抛竿之前。
    Pause(u64),
}
use Step::{Pause, Run, Surf, Swim};

const CENTER: &[Step] = &[Run(&[(Key::Left, 2), (Key::Up, 3)])];
const EAST: &[Step] = &[
    Run(&[
        (Key::Up, 1),
        (Key::Right, 16),
        (Key::Up, 13),
        (Key::Right, 2),
    ]),
    Pause(1000),
    Run(&[(Key::Right, 9), (Key::Down, 1), (Key::Right, 12)]),
];
/// 中央区的水边，也是钓鱼的地方。
const POND: Step = Run(&[(Key::Up, 9), (Key::Right, 6), (Key::Up, 2)]);
const NORTH: &[Step] = &[
    POND,
    Surf,
    Swim(&[(Key::Up, 5), (Key::Left, 6), (Key::Up, 1)]),
    Run(&[(Key::Up, 8)]),
    Pause(1000),
    Run(&[(Key::Up, 2)]),
];
const WEST: &[Step] = &[
    POND,
    Surf,
    Swim(&[(Key::Left, 15)]),
    Run(&[(Key::Left, 10)]),
    Pause(1000),
    Run(&[
        (Key::Left, 10),
        (Key::Up, 5),
        (Key::Left, 5),
        (Key::Down, 2),
        (Key::Left, 10),
        (Key::Down, 3),
    ]),
];
const FISHING: &[Step] = &[POND, Pause(1500)];

/// 对狩猎地带的宝可梦做的一个动作。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Ball,
    Bait,
    Rock,
}

/// 按实际遇到的物种给出一整套动作：L 投球，T 诱饵，R 石头。每套都正好投 30 球。
fn turns(species: u16) -> impl ExactSizeIterator<Item = Turn> {
    let order: &[u8] = match species {
        // 吉利蛋、袋兽、飞天螳螂、凯罗斯、肯泰罗、哈克龙。
        113 | 115 | 123 | 127 | 128 | 148 => b"TTLLLTLLTLLLTLLTLLLTLLTLLLTLLTLLLTLLTLLLLRL",
        // 迷你龙。
        147 => b"TTLLTLLLTLLTLLTLLTLLLTLLTLLTLLTLLLTLLTLLLLRL",
        // 派拉斯特、摩鲁蛾、金鱼王。
        47 | 49 | 119 => b"TTLLTLLLTLLTLLTLLLTLLTLLTLLLTLLTLLTLLLTLLRLL",
        _ => &[b'L'; 30],
    };
    order.iter().map(|step| match step {
        b'L' => Turn::Ball,
        b'T' => Turn::Bait,
        _ => Turn::Rock,
    })
}

/// 入园时发给的球数。
const BALLS: usize = 30;

/// 作废的原因，接在“第 N 轮作废”之后。
const NOT_CAUGHT: &str = "球用完仍没有抓到";
const FLED: &str = "对方逃跑";

const PLACE: Need = Need::Facing("狩猎地带入口服务台");
const FEE: Need = Need::Ready("带够入园费");

/// 中央区和东区走得到的草丛。
const ON_FOOT: &[Need] = &[
    PLACE,
    FEE,
    Need::FreePartySlot,
    Need::SweetScentLead,
    Need::TeachyTvInBag,
    Need::RareCandyFirst,
];
/// 北区和西区途中要上水。
const ACROSS_WATER: &[Need] = &[
    PLACE,
    FEE,
    Need::Ready("队伍里有宝可梦会冲浪"),
    Need::FreePartySlot,
    Need::SweetScentLead,
    Need::TeachyTvInBag,
    Need::RareCandyFirst,
];

const fn grass(location: &'static str, needs: &'static [Need]) -> Route {
    Route {
        game: FIRE_RED,
        target: Target::Wild {
            location,
            category: "Grass",
            encounter: EncounterType::Grass,
            // H26：与普通草丛相同，方法 1、2、4 都可能遇到。
            method: 199,
        },
        approach: sweet_scent,
        trigger: Key::A,
        kind: Kind::Safari { rod: false },
        tv: Tv::Baseline { baseline: -4643 },
        offset: -303,
        party: PartySlot::Last,
        needs,
        blocked: Some(NO_SAFARI_MENU),
    }
}

macro_rules! rod {
    ($location:literal, $kind:ident, $category:literal, $name:literal) => {
        Route {
            target: Target::Wild {
                location: $location,
                category: $category,
                encounter: EncounterType::$kind,
                method: 199,
            },
            approach: cast,
            kind: Kind::Safari { rod: true },
            tv: Tv::Bag { offset: -5558 },
            offset: 152,
            needs: &[
                PLACE,
                FEE,
                Need::FreePartySlot,
                Need::RodOnY($name),
                Need::TeachyTvInBag,
                Need::RareCandyFirst,
            ],
            ..grass($location, ON_FOOT)
        }
    };
}

macro_rules! area {
    ($location:literal, $needs:ident) => {
        [
            grass($location, $needs),
            rod!($location, OldRod, "OldRod", "破旧钓竿"),
            rod!($location, GoodRod, "GoodRod", "好钓竿"),
            rod!($location, SuperRod, "SuperRod", "厉害钓竿"),
        ]
    };
}

const AREAS: [[Route; 4]; 4] = [
    area!("Safari Zone Center", ON_FOOT),
    area!("Safari Zone East", ON_FOOT),
    area!("Safari Zone North", ACROSS_WATER),
    area!("Safari Zone West", ACROSS_WATER),
];

/// 四个区各一行草丛和三行钓鱼。
pub(super) const ROUTES: &[Route] = AREAS.as_flattened();

/// 叶绿的同一批。按键沿用火红，没有单独的对照数据，物种由叶绿的遭遇表决定。
pub(super) const LEAF_GREEN_ROUTES: &[Route] = &{
    let mut rows = [ROUTES[0]; ROUTES.len()];
    let mut at = 0;
    while at < rows.len() {
        rows[at] = on_leaf_green(ROUTES[at], NO_TITLE_SAFARI);
        at += 1;
    }
    rows
};

impl Route {
    /// 从入园到触发点怎么走。不在狩猎地带的为空。
    fn walk(&self) -> &'static [Step] {
        let Target::Wild { location, .. } = self.target else {
            return &[];
        };
        match (self.kind, location) {
            (Kind::Safari { rod: true }, _) => FISHING,
            (Kind::Safari { rod: false }, "Safari Zone East") => EAST,
            (Kind::Safari { rod: false }, "Safari Zone North") => NORTH,
            (Kind::Safari { rod: false }, "Safari Zone West") => WEST,
            (Kind::Safari { rod: false }, _) => CENTER,
            _ => &[],
        }
    }

    /// 按键表里走路要用的毫秒数，从第一次按下 B 到最后一次松开 B。实际走路还要加上按键写入的耗时。
    pub(crate) fn walk_ms(&self) -> i32 {
        let mut facing = Key::Up;
        let mut walked = |legs: &[Leg]| -> u64 {
            legs.iter()
                .map(|&(key, steps)| {
                    run_ms(steps, key != std::mem::replace(&mut facing, key)) + LEG_MS
                })
                .sum()
        };
        let steps = self.walk().iter().map(|step| match step {
            Run(legs) => PACE_MS + walked(legs) + PACE_MS,
            Surf => 5 * (50 + 500) + 2000,
            Swim(legs) => walked(legs) + PACE_MS,
            Pause(wait) => *wait,
        });
        (steps.sum::<u64>().saturating_sub(PACE_MS)) as i32
    }
}

// 触发键之前最后一下 DOWN 选中甜甜香气，松开后直接开始目标等待。
fn sweet_scent(flow: &mut Flow<'_>) -> Result<(), String> {
    let row = flow.party_row();
    if flow.job.plan.tv() {
        // 刚从背包退出，光标停在 BAG，上移一行。
        flow.select_menu(row + 1, row)?;
        flow.tap(Key::A, 1200)?;
        flow.tap(Key::A, 500)?;
    } else {
        let seen = flow.menu_key(Key::X, 2300, 0, |_| true)?;
        // 光标在首行时与脚本的 `下,1000` `下,500` 相同。
        if seen + 1 < row {
            flow.menu_key(Key::Down, 1000, seen + 1, |at| at == seen + 1)?;
            flow.move_menu(seen + 1, row)?;
        } else {
            flow.move_menu(seen, row)?;
        }
        flow.tap(Key::A, 0)?;
        // 普通草丛打开队伍页只等 1500 ms，多出的 300 ms 可以用来扣回识图的耗时。
        flow.repay(1800, 1500)?;
        flow.tap(Key::A, 1200)?;
    }
    flow.tap(Key::Down, 0)
}

// 抛竿。余下的固定等待见 `REEL_MS`，由触发一步和看提示同时进行。
fn cast(flow: &mut Flow<'_>) -> Result<(), String> {
    if flow.job.plan.tv() {
        // 退出电视后只是空等，识图多花的时间都从这里扣回。
        flow.repay(2000, 0)?;
    }
    super::rods::cast(flow)
}

impl Flow<'_> {
    // AUT.1：固定等 `wait_ms`，把识图多花的时间扣回来，但至少等 `least_ms`。
    pub(super) fn repay(&mut self, wait_ms: u64, least_ms: u64) -> Result<(), String> {
        let part = self.owed.min(ms(wait_ms - least_ms));
        self.port.wait_until(self.port.now() + ms(wait_ms) - part)?;
        self.owed -= part;
        Ok(())
    }

    // SPEC-FRLG：走路途中也可能跳出野生宝可梦，它还没有判闪，后面的按键会对它投球或把它放走。
    // 固定等待期间一直看画面，看到战斗的文字或菜单就停机保留现场。只凭一帧就停，宁可误停。
    // 剩下的时间不够再认一帧时不再看，识图不能拖长等待。返回最后看过的那一帧的采集时刻。
    fn wait_on_map(&mut self, wait_ms: u64) -> Result<Duration, String> {
        let due = self.port.now() + ms(wait_ms);
        let mut frame = self.port.floor()?;
        let mut cost = ms(0);
        loop {
            let began = self.port.now();
            if began + cost >= due {
                break;
            }
            let Some(next) = self.port.next_frame(frame, due)? else {
                break;
            };
            frame = next;
            self.no_battle(frame)?;
            cost = cost.max(self.port.now().saturating_sub(began));
        }
        self.port.wait_until(due)?;
        self.owed += self.port.now().saturating_sub(due);
        Ok(ms(frame.captured_ms))
    }

    // 刚取到的这一帧上不能有战斗的文字或菜单。
    fn no_battle(&mut self, frame: Frame) -> Result<(), String> {
        let mut battle = false;
        for label in ["野生出现", "时差检测", "抓捕就绪"] {
            battle |= self.port.score(label)? > 95;
        }
        self.port.log(Event::Seen {
            stage: "",
            frame,
            matched: battle,
        });
        if battle {
            return Err("走路途中遇到了野生宝可梦，还没有判闪，已保留当前画面".into());
        }
        Ok(())
    }

    // SPEC-FRLG：上水要连按 A，遇敌时第一下关掉文字，之后的会投出球。文字关掉到菜单出现之间什么标志都没有，
    // 时长也没有实测过，所以“没看到战斗”不够，第一次按 A 之前要正面确认还在地图上。站着不动不会遇敌，
    // 走路时的遇敌到这里都已挡住。
    //
    // 走完最后一步 650 ms 后才开始认，遇敌的转场那时早已开始。有参照时只比画面，不多按键。
    // 没学到参照时每轮都打开主菜单确认，两轮用时相同，算进固定耗时；学到了却不相符时才临时打开，用时之后扣回。
    // 主菜单也打不开就停机保留现场。
    fn confirm_shore(&mut self) -> Result<(), String> {
        let owed = self.owed;
        let due = self.port.now() + ms(PACE_MS);
        self.wait_on_map(SETTLE_MS)?;
        let map = self.shore.as_ref().and_then(LearnOutcome::map_reference);
        if let Some(map) = map.copied()
            && self.see_map(&map, 2000)?.is_none()
        {
            self.confirm_by_menu()?;
        }
        // 以 `due` 为准重新记账：上面各步记过的都算在内，临时打开主菜单的用时也在内。
        self.port.wait_until(due)?;
        self.owed = owed + self.port.now().saturating_sub(due);
        if self.round == 0 {
            let outcome = self.learn_here()?;
            self.say(format!("水边：{outcome}"));
            self.shore = Some(outcome);
        }
        // 学到参照的前提就是刚打开过主菜单，或者上面已经比对过画面。
        let learned = self.shore.as_ref().and_then(LearnOutcome::map_reference);
        if learned.is_some() {
            return Ok(());
        }
        self.confirm_by_menu()
    }

    // 打开主菜单再关掉，证明还在地图上。
    fn confirm_by_menu(&mut self) -> Result<(), String> {
        // 关提示和打开主菜单各按 50 ms、等 500 ms。认菜单多花的时间之后扣回，各轮用时才相同。
        let due = self.port.now() + ms(2 * (50 + PACE_MS));
        self.menu_opens()?
            .ok_or("上水前没有确认仍在地图上，已保留当前画面")?;
        self.port.wait_until(due)?;
        self.owed += self.port.now().saturating_sub(due);
        self.tap(Key::B, PACE_MS)
    }

    // 每次按 A 之前再看一张新画面，是上水前确认之外的第二道。
    // `looked` 是固定等待里最后看过的时刻，识图快时已经够新，不多花时间；不够新就再取一帧，耗时留到后面扣回。
    fn surf_key(&mut self, looked: Duration) -> Result<(), String> {
        let began = self.port.now();
        if looked + ms(FRESH_MS) < began {
            let after = self.port.floor()?;
            let frame = self
                .port
                .next_frame(after, began + ms(5000))?
                .ok_or("上水前没有取到新画面")?;
            self.no_battle(frame)?;
            self.owed += self.port.now().saturating_sub(began);
        }
        self.tap(Key::A, 0)
    }

    // 依次走完各段。只能在 released 里用，同时按着的 B 不受影响。
    fn walk_legs(&mut self, facing: &mut Key, legs: &[Leg]) -> Result<(), String> {
        for &(key, steps) in legs {
            self.walk(key, run_ms(steps, key != *facing))?;
            *facing = key;
            self.wait_on_map(LEG_MS)?;
        }
        Ok(())
    }

    /// 从读档站位入园并走到触发点，第 0 轮在那里重新学一张地图参照。
    pub(in crate::flow) fn enter_safari(&mut self) -> Result<(), String> {
        self.say("前往狩猎地带的触发点");
        self.repay(1000, 0)?;
        self.tap(Key::B, 3000)?;
        self.released(|flow| {
            flow.port.check()?;
            flow.port.tilt(0)?;
            flow.port.wait_until(flow.port.now() + ms(500))
        })?;
        self.wait(1300)?;
        for _ in 0..9 {
            self.tap(Key::A, 1300)?;
        }
        self.wait(3800)?;
        // 入园后面朝上。
        let mut facing = Key::Up;
        let began = self.port.now();
        // 学参照和之后会扣回的识图耗时都不算在走路用时里。
        let aside = self.owed + self.learning;
        let mut walked = ms(0);
        let mut looked = ms(0);
        let mut steps = self.job.plan.route().walk().iter().peekable();
        while let Some(step) = steps.next() {
            match step {
                Run(legs) => {
                    self.released(|flow| {
                        flow.press(Key::B)?;
                        flow.wait(PACE_MS)?;
                        flow.walk_legs(&mut facing, legs)
                    })?;
                    let excluded = self.owed + self.learning - aside;
                    walked = self.port.now().saturating_sub(began + excluded);
                    if matches!(steps.peek(), Some(Surf)) {
                        self.confirm_shore()?;
                        looked = self.port.now();
                    } else {
                        looked = self.wait_on_map(PACE_MS)?;
                    }
                }
                Surf => {
                    for _ in 0..5 {
                        self.surf_key(looked)?;
                        looked = self.wait_on_map(500)?;
                    }
                    looked = self.wait_on_map(2000)?;
                }
                Swim(legs) => {
                    self.released(|flow| flow.walk_legs(&mut facing, legs))?;
                    looked = self.wait_on_map(PACE_MS)?;
                }
                Pause(wait) => looked = self.wait_on_map(*wait)?,
            }
        }
        self.walk_ms = walked.as_millis() as i32;
        self.learn_spot()
    }

    /// SPEC-FRLG：抛竿后认不出提示，可能是走路时就遇到了野生宝可梦，还没有判闪。
    /// 作废要按 HOME 重开，先要正面确认没有在战斗：之后认到任一种提示，或关掉提示后能打开主菜单。
    /// 两样都没有就停机保留现场。
    pub(in crate::flow) fn confirm_no_battle(&mut self) -> Result<(), String> {
        if self.see_bite(super::rods::BITE_MS)?.is_some() {
            return Ok(());
        }
        self.menu_opens()?
            .ok_or_else(|| "没有认出咬钩提示，也没有确认仍在地图上，已保留当前画面".into())
    }

    /// 从抓捕菜单开始，按顺序投球、丢诱饵和石头。抓获返回 `None`，否则返回本轮作废的原因。
    ///
    /// SPEC-FRLG：调用前必须已由精灵图和时差排除闪光。看不出结果时返回错误，停机保留现场，不能作废。
    pub(in crate::flow) fn safari_catch(
        &mut self,
        species: u16,
    ) -> Result<Option<&'static str>, String> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Shown {
            Caught,
            Fled,
            Ready,
            Broke,
        }
        // 判完闪之后重新取的一帧上仍要看到菜单，才能开始投球。
        if self.port.score("抓捕就绪")? <= 95 {
            return Err("请确认抓捕菜单".into());
        }
        let turns = turns(species);
        let total = turns.len();
        self.say(format!("确认普通遭遇，按顺序投球，共 {total} 步"));
        for (index, turn) in turns.enumerate() {
            // 先让光标回到左上的 BALL。BAIT 在右，ROCK 在下。
            self.tap(Key::Left, 500)?;
            self.tap(Key::Up, 500)?;
            match turn {
                Turn::Ball => {}
                Turn::Bait => self.tap(Key::Right, 500)?,
                Turn::Rock => self.tap(Key::Down, 500)?,
            }
            self.tap(Key::A, 1500)?;
            let last = index + 1 == total;
            let shown = self
                .see("ball", 30000, |port| {
                    if port.score("抓获成功")? > 95 {
                        return Ok(Some(Shown::Caught));
                    }
                    if port.score("野生逃跑")? > 95 {
                        return Ok(Some(Shown::Fled));
                    }
                    if port.score("抓捕就绪")? > 95 {
                        return Ok(Some(Shown::Ready));
                    }
                    // 球用完后不再出现菜单，最后一球靠挣脱的提示判断。
                    for label in ["晃0下", "晃1下", "晃2下", "晃3下"] {
                        if last && port.score(label)? > 95 {
                            return Ok(Some(Shown::Broke));
                        }
                    }
                    Ok(None)
                })?
                .ok_or("等待投球结果超时")?;
            match shown {
                Shown::Caught => {
                    // 每一步最多用掉一球，不到 30 步时一定还有球。
                    self.maybe_out = index + 1 >= BALLS;
                    return Ok(None);
                }
                Shown::Fled => {
                    self.wait(500)?;
                    self.tap(Key::B, 5000)?;
                    return Ok(Some(FLED));
                }
                Shown::Ready | Shown::Broke => {}
            }
        }
        Ok(Some(NOT_CAUGHT))
    }
}

// 附录 A.6：各种格数按住的时间，以及各条路线走路的总时长。
#[test]
fn holds_follow_the_appendix() {
    for (steps, turn, expected) in [
        (1, false, 80),
        (1, true, 213),
        (2, true, 347),
        (3, true, 480),
        (5, false, 613),
        (5, true, 747),
        (8, false, 1013),
        (9, false, 1147),
        (10, false, 1280),
        (10, true, 1413),
        (13, true, 1813),
        (15, true, 2080),
        (16, true, 2213),
    ] {
        assert_eq!(run_ms(steps, turn), expected, "{steps} {turn}");
    }
}

// 园里只给 30 个球，每套动作都正好用完。
#[test]
fn every_order_throws_all_the_balls() {
    for species in 1..=386 {
        let balls = turns(species).filter(|turn| *turn == Turn::Ball).count();
        assert_eq!(balls, BALLS, "{species}");
    }
}
