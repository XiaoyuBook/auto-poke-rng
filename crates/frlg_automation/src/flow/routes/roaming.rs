//! 游走三兽（#10 附录 A.7）：触发后出门飞到 2 号道路，喷黄金喷雾来回走，遇到后抓捕。
//!
//! 按键与等待取自 0.0.3 对照数据 `roaming_*`，由 `tests/flow/roaming.rs` 逐键逐毫秒核对。
//! 波克比在 [`togepi`](super::togepi)，两者合成一张表接入路线表。
//!
//! 未经实机验证，走路路线没有实机记录。喷雾用完的提示在脚本里靠文字识别，图库里没有对应图片：
//! 认不到时脚本不补喷雾，直接作废重开，没有图片时每轮就照这一支走，见 [`Flow::roam`]。
//! 补图时在图库里加入名为 [`REPEL_OUT`] 的标签，流程随即改为补喷雾。
use super::{
    Encounter, FIRE_RED, Kind, Need, PartySlot, Route, Target, Tv, on_leaf_green,
    stationary::Ending, togepi,
};
use crate::flow::{Event, Fight, Flow, Key, Obtained, Port, steps::ms};
use crate::initialization::Screen;
use frlg_rng::pokemon::EncounterType;
use std::time::Duration;

/// 喷雾用完的提示（REPEL’s effect wore off）。
pub(super) const REPEL_OUT: &str = "喷雾用完";

pub(super) const LABELS: &[&str] = &["野生出现", "2号道路", "换区", "森林", REPEL_OUT];

/// 一瓶黄金喷雾管用的步数。
const REPEL_STEPS: u64 = 250;
/// 认 REPEL’s 的期限：最多 3 次，每次间隔 300 ms。
const REPEL_LOOK_MS: u64 = 900;
/// 认不到 REPEL’s 之后，再等战斗画面多久才去确认是否仍在地图上。
const BATTLE_LOOK_MS: u64 = 5000;
/// 走完一段后的等待，同时看有没有进战斗。
const LEG_MS: u64 = 350;

/// 遇到之后的战斗。等待从松开方向键算起，识别名称与判闪在此期间进行。
pub(super) static MET: Encounter = Encounter {
    dialogue: &[],
    named_ms: 50 + 1000,
    send_out: (Key::B, 5000),
    ending: Ending::Roamer,
};

/// 找遭遇的那片草丛，用来认出不是目标的宝可梦。
pub(super) static GRASS: Target = Target::Wild {
    location: "Route 2",
    category: "Grass",
    encounter: EncounterType::Grass,
    method: 199,
};

const fn beast(species: u16) -> Route {
    Route {
        game: FIRE_RED,
        target: Target::Static {
            category: "Roaming",
            species,
            level: 50,
        },
        approach: talk,
        trigger: Key::A,
        kind: Kind::Roaming,
        tv: Tv::Registered { offset: -5558 },
        offset: 166,
        party: PartySlot::Last,
        needs: &[
            Need::Ready("存档的御三家对应所选的游走兽"),
            Need::Ready("队首低于 50 级"),
            Need::Ready("队伍第 3 只会飞翔，且排在招式第一位"),
            Need::Ready("道具页第 3 格放黄金喷雾"),
            Need::FreePartySlot,
            Need::MasterBallFirst,
            Need::TeachyTvOnY,
            Need::RareCandyFirst,
        ],
        blocked: None,
        unverified: true,
    }
}

/// 游走三兽和波克比。
pub(super) const ROUTES: &[Route] = &[beast(243), beast(244), beast(245), togepi::TOGEPI];

/// 叶绿的同一批。按键沿用火红，没有单独的对照数据。草丛和水面的野生由叶绿的遭遇表决定。
pub(super) const LEAF_GREEN_ROUTES: &[Route] = &[
    on_leaf_green(beast(243)),
    on_leaf_green(beast(244)),
    on_leaf_green(beast(245)),
    on_leaf_green(togepi::TOGEPI),
];

// 触发键之前的对话，停在最后一句。
fn talk(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.tap(Key::A, 5000)?;
    for after in [
        1500, 1500, 1000, 1500, 2000, 5000, 1000, 1500, 1500, 1000, 2000,
    ] {
        flow.tap(Key::B, after)?;
    }
    Ok(())
}

/// 走一段：方向、格数，走完后除 [`LEG_MS`] 之外再等的毫秒数。
type Leg = (Key, u64, u64);

const DOWN: Leg = (Key::Down, 6, 0);
const UP: Leg = (Key::Up, 6, 0);
/// 来回一轮共 58 步。出门和进门各一步，等画面切换，不计入喷雾的步数。
const LAP: [Leg; 12] = [
    DOWN,
    UP,
    DOWN,
    UP,
    DOWN,
    UP,
    DOWN,
    (Key::Down, 5, 0),
    (Key::Down, 1, 2000),
    (Key::Up, 1, 2000),
    (Key::Up, 5, 0),
    UP,
];
const LAP_STEPS: u64 = 58;
const LAPS: u64 = 4;

// 用完一瓶喷雾的走法。`used` 是喷完之后已经走掉的步数。
fn bottle(used: u64) -> Vec<Leg> {
    let half = (REPEL_STEPS - used - LAPS * LAP_STEPS) / 2;
    let mut legs = LAP.repeat(LAPS as usize);
    legs.extend([(Key::Down, half, 0), (Key::Up, half, 0)]);
    legs
}

// 画面上是不是喷雾用完的提示。图库里没有这张图时一律当作不是。
fn shows_repel_out(port: &dyn Port) -> Result<bool, String> {
    Ok(port.knows(REPEL_OUT) && port.score(REPEL_OUT)? > 95)
}

// 跑 `steps` 格要按住的毫秒数，`turn` 表示先要转身。
pub(super) fn run_ms(steps: u64, turn: bool) -> u64 {
    (400 * steps - 160 + if turn { 400 } else { 0 } + 1) / 3
}

/// 看画面来回走时的发现。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sight {
    Battle,
    RepelOut,
    /// 走到头了，该掉头。
    Edge,
}

impl Flow<'_> {
    /// SPEC-LOCK：同时按着几个键或推着摇杆的一段。不论走完、出错还是中途停止，离开时都全部归中。
    /// 归中失败优先上报，不能被正常的停止覆盖。
    pub(super) fn released<T>(
        &mut self,
        act: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let done = act(self);
        self.port.neutral()?;
        done
    }

    // 按下不松，只能在 released 里用。
    pub(super) fn press(&mut self, key: Key) -> Result<(), String> {
        self.port.check()?;
        self.port.down(key)
    }

    // 按住一个方向再单独松开，同时按着的 B 不受影响。只能在 released 里用。
    pub(super) fn walk(&mut self, key: Key, hold_ms: u64) -> Result<(), String> {
        self.press(key)?;
        self.port.wait_until(self.port.now() + ms(hold_ms))?;
        self.port.up(key)
    }

    // 附录 B.6：游走从进入战斗听起。进入的那一刻看不到，能确定的只有某次观察没看到战斗文字，
    // 而闪光音效在文字出现之后才响，所以从最近一次没看到文字的那次观察的开头听起。
    // 两次观察之间可能只等不看，不能在下一段开始时改记，否则音效可能已经放完。
    fn no_battle_since(&mut self, looked: Duration) {
        self.listen_from = Some(looked);
    }

    /// 按住 B 依次跑完各段，途中遇到战斗就停下，返回是否遇到。`facing` 是当前朝向。
    fn sprint(&mut self, facing: &mut Key, legs: &[Leg]) -> Result<bool, String> {
        let met = self.released(|flow| {
            flow.press(Key::B)?;
            flow.wait(500)?;
            for &(key, steps, after) in legs {
                flow.walk(key, run_ms(steps, key != *facing))?;
                *facing = key;
                // 识图与固定等待同时进行，不改变下一段的时刻。先确认没有进战斗，这一段才算走满。
                let looked = flow.port.now();
                let due = looked + ms(LEG_MS);
                let met = flow.see("", LEG_MS, |port| {
                    Ok((port.score("野生出现")? > 90).then_some(()))
                })?;
                flow.port.wait_until(due)?;
                if met.is_some() {
                    return Ok(true);
                }
                flow.no_battle_since(looked);
                flow.wait(after)?;
            }
            Ok(false)
        })?;
        self.wait(500)?;
        Ok(met)
    }

    /// 从触发之后到抓获。对方逃跑就继续找。
    pub(in crate::flow) fn roam(&mut self) -> Result<Obtained, String> {
        self.wait(500)?;
        self.fly_to_grass()?;
        let mut met = self.search_by_steps()?;
        loop {
            if !met {
                return Ok(Obtained::Void(if self.port.knows(REPEL_OUT) {
                    "喷雾步数走完，没有认到喷雾用完的提示"
                } else {
                    "喷雾步数走完，没有遇到目标"
                }));
            }
            match self.fight(&MET, None)? {
                Fight::Caught(id, _) => return Ok(Obtained::Mon(id, None)),
                Fight::Shiny => return Ok(Obtained::Kept),
                Fight::Fled => {}
                Fight::Missed(reason) => return Err(reason.into()),
            }
            // #44：游走三兽逃跑后继续找，附录 A.7 没有写次数上限，由玩家停止。
            // 个体在触发键按下时已定，再次遇到的仍是同一只。
            self.say("对方逃跑，继续寻找");
            if !self.port.knows(REPEL_OUT) {
                // #104：认不出用完的提示就不能补喷雾，提示会一直挡在画面上，要告诉玩家怎么办。
                self.port.log(Event::Warning(
                    "认不出喷雾用完的提示，用完后不会自动补。画面停在提示上时请手动停止",
                ));
            }
            self.wait(500)?;
            self.tap(Key::B, 5000)?;
            self.search_by_sight()?;
            met = true;
        }
    }

    // 出门，用第 3 只宝可梦飞到 2 号道路旁。
    fn fly_to_grass(&mut self) -> Result<(), String> {
        self.say("前往草丛寻找游走的宝可梦");
        self.taps(&[(Key::Left, 500); 6])?;
        self.released(|flow| flow.walk(Key::Down, 1500))?;
        self.wait(2500)?;
        self.taps(&[(Key::Down, 500); 2])?;
        self.taps(&[(Key::Left, 500); 3])?;
        self.released(|flow| {
            flow.press(Key::B)?;
            flow.wait(50)?;
            flow.walk(Key::Down, 3500)?;
            flow.wait(50)
        })?;
        self.wait(50)?;
        self.taps(&[(Key::A, 1500), (Key::A, 1500), (Key::A, 5500)])?;
        self.select_menu(0, 1)?;
        self.taps(&[
            (Key::A, 1500),
            (Key::Right, 500),
            (Key::Down, 500),
            (Key::A, 500),
            (Key::Down, 500),
            (Key::A, 1500),
        ])?;
        // 飞行地图的光标先推到左上角，再确认。
        self.taps(&[(Key::Left, 100); 10])?;
        self.taps(&[(Key::Up, 100); 5])?;
        self.tap(Key::A, 7500)
    }

    // 第一次找：按喷雾的步数来回跑，走完一瓶补一瓶。返回是否遇到，没遇到时本轮作废。
    fn search_by_steps(&mut self) -> Result<bool, String> {
        let mut facing = Key::Down;
        self.no_battle_since(self.port.now());
        if self.sprint(
            &mut facing,
            &[(Key::Down, 9, 0), (Key::Right, 3, 0), (Key::Down, 6, 0)],
        )? {
            return Ok(true);
        }
        self.select_menu(1, 2)?;
        self.taps(&[
            (Key::A, 1500),
            (Key::Left, 1500),
            (Key::Down, 500),
            (Key::Down, 500),
            (Key::A, 500),
            (Key::A, 1500),
            (Key::B, 500),
            (Key::B, 1500),
            (Key::B, 500),
        ])?;
        // 走进草丛的 4 步也算在第一瓶里。
        let mut legs = vec![(Key::Down, 1, 0), (Key::Left, 3, 0)];
        legs.extend(bottle(4));
        // 附录 A.7 没有写最多补几瓶，一直找到遇见、认不到提示或玩家停止。
        loop {
            if self.sprint(&mut facing, &legs)? {
                return Ok(true);
            }
            let looked = self.port.now();
            let seen = self.see("", REPEL_LOOK_MS, |port| {
                if port.score("野生出现")? > 90 {
                    return Ok(Some(Sight::Battle));
                }
                Ok(shows_repel_out(port)?.then_some(Sight::RepelOut))
            })?;
            if seen != Some(Sight::Battle) {
                self.no_battle_since(looked);
            }
            match seen {
                Some(Sight::Battle) => return Ok(true),
                // #44：确认喷雾用完才补，提前补会浪费一瓶，还会让按键落在错误的画面上。
                Some(_) => self.spray_again()?,
                None => {
                    // 最后一段可能刚进战斗，转场时两种提示都看不到。作废要按 HOME 重开，
                    // 先等战斗画面出现，不能把刚遇到、还没判闪的目标关掉。
                    let met = self.see("", BATTLE_LOOK_MS, |port| {
                        Ok((port.score("野生出现")? > 90).then_some(()))
                    })?;
                    if met.is_none() {
                        self.confirm_on_map()?;
                    }
                    return Ok(met.is_some());
                }
            }
            legs = bottle(0);
        }
    }

    // SPEC-FRLG：重开前须排除闪光。没认出战斗文字不等于没有遇到，文字可能认不出或出现得晚。
    // 关掉可能留着的提示，再按 X 看到主菜单，才能证明还在地图上，可以作废重开；
    // 看不到就停机保留现场，不能把没判过闪的目标关掉。
    fn confirm_on_map(&mut self) -> Result<(), String> {
        self.menu_opens()?
            .ok_or_else(|| "没有认到喷雾用完的提示，也没有确认仍在地图上，已保留当前画面".into())
    }

    // 按 B 关掉可能留着的提示，再按 X，看有没有出现主菜单。只有在地图上才打得开。
    pub(super) fn menu_opens(&mut self) -> Result<Option<()>, String> {
        self.tap(Key::B, 500)?;
        self.tap(Key::X, 0)?;
        self.see("", 2000, |port| {
            Ok(matches!(port.screen()?.in_flow(), Screen::Menu(_)).then_some(()))
        })
    }

    // 关掉用完的提示，再用一瓶黄金喷雾。
    fn spray_again(&mut self) -> Result<(), String> {
        self.say("喷雾用完，补一瓶");
        self.tap(Key::B, 500)?;
        // 上一次用菜单就是进背包，光标通常还在那一行。
        self.select_menu(2, 2)?;
        self.taps(&[
            (Key::A, 1500),
            (Key::Left, 500),
            (Key::Left, 500),
            (Key::Up, 500),
            (Key::Up, 500),
            (Key::Down, 500),
            (Key::Down, 500),
            (Key::A, 500),
            (Key::A, 500),
        ])?;
        self.taps(&[(Key::B, 500); 6])
    }

    // 逃跑之后：不数步，看画面来回走，直到再次遇到。喷雾用完就地补。
    // 附录 A.7 没有写次数和时间上限，只由遇到、出错或玩家停止结束。
    fn search_by_sight(&mut self) -> Result<(), String> {
        self.released(|flow| {
            let mut heading = Key::Up;
            flow.no_battle_since(flow.port.now());
            flow.press(heading)?;
            loop {
                let looked = flow.port.now();
                // AUT.3：各种提示都要在不同的新帧上持续 100 ms。没有发现就保持方向接着看。
                let seen = flow.see("", 1000, |port| {
                    if port.score("野生出现")? > 90 {
                        return Ok(Some(Sight::Battle));
                    }
                    if shows_repel_out(port)? {
                        return Ok(Some(Sight::RepelOut));
                    }
                    let edge = match heading {
                        Key::Up => port.score("2号道路")? > 95,
                        _ => port.score("换区")? > 95 || port.score("森林")? > 95,
                    };
                    Ok(edge.then_some(Sight::Edge))
                })?;
                if seen != Some(Sight::Battle) {
                    flow.no_battle_since(looked);
                }
                let next = match (seen, heading) {
                    (None, _) => continue,
                    (Some(Sight::Battle), _) => return Ok(()),
                    (Some(Sight::RepelOut), _) => {
                        flow.port.up(heading)?;
                        flow.wait(50)?;
                        flow.spray_again()?;
                        heading = Key::Up;
                        flow.press(heading)?;
                        continue;
                    }
                    (Some(Sight::Edge), Key::Up) => Key::Down,
                    (Some(Sight::Edge), _) => Key::Up,
                };
                flow.port.up(heading)?;
                flow.wait(50)?;
                heading = next;
                flow.press(heading)?;
            }
        })
    }
}

// 附录 A.7：一瓶喷雾正好 250 步，出门和进门的两步不计。对照数据里各种格数的按住时间也在这里核对。
#[test]
fn a_bottle_is_exactly_used_up() {
    for used in [0, 4] {
        let legs = bottle(used);
        let steps: u64 = legs.iter().filter(|leg| leg.2 == 0).map(|leg| leg.1).sum();
        assert_eq!(steps + used, REPEL_STEPS);
        // 上下相抵，走完一瓶回到原处，下一瓶才能照样走。
        let net: i64 = legs
            .iter()
            .map(|&(key, steps, _)| steps as i64 * if key == Key::Down { 1 } else { -1 })
            .sum();
        assert_eq!(net, 0);
    }
    for (steps, turn, expected) in [
        (1, false, 80),
        (1, true, 213),
        (3, true, 480),
        (5, false, 613),
        (6, false, 747),
        (6, true, 880),
        (9, false, 1147),
        (9, true, 1280),
    ] {
        assert_eq!(run_ms(steps, turn), expected, "{steps} {turn}");
    }
}
