//! 虚拟游戏里要走路的两种目标：游走三兽（#10 附录 A.7）和波克比（附录 A.8）。
//!
//! 走路按游戏的步速推算：每格 400/3 ms，换方向先花一格的时间转身，按住期间到点就再迈一步。
//! 流程按错次序时画面停在黑屏，之后会超时。
use super::{Encounter, Ending, Game, Scene};

/// 触发键之前的对话、触发键，以及出门到能打开菜单为止的按键。
const LEAVE: [&str; 29] = [
    "A", "B", "B", "B", "B", "B", "B", "B", "B", "B", "B", "B", "A", "LEFT", "LEFT", "LEFT",
    "LEFT", "LEFT", "LEFT", "DOWN", "DOWN", "DOWN", "LEFT", "LEFT", "LEFT", "B", "DOWN", "A", "A",
];
const FLY: [&str; 21] = [
    "RIGHT", "DOWN", "A", "DOWN", "A", "LEFT", "LEFT", "LEFT", "LEFT", "LEFT", "LEFT", "LEFT",
    "LEFT", "LEFT", "LEFT", "UP", "UP", "UP", "UP", "UP", "A",
];
const SPRAY: [&str; 8] = ["LEFT", "DOWN", "DOWN", "A", "A", "B", "B", "B"];
const SPRAY_AGAIN: [&str; 14] = [
    "LEFT", "LEFT", "UP", "UP", "DOWN", "DOWN", "A", "A", "B", "B", "B", "B", "B", "B",
];
/// 领蛋的对话、触发键和触发后的两句。
const RECEIVE: [&str; 9] = ["A", "B", "B", "B", "B", "B", "A", "B", "B"];
const BIKE: [&str; 6] = ["RIGHT", "DOWN", "DOWN", "DOWN", "A", "A"];

/// 要走路的目标。
#[derive(Clone, Debug)]
pub enum Trip {
    Beast(Beast),
    Egg(Egg),
}

#[derive(Clone, Debug)]
pub struct Beast {
    /// 第几次遭遇之前要走多远，用完后重复最后一个。逃跑之前按步数算，逃跑之后按走到头的次数算。
    pub meets: Vec<u32>,
    /// 遇到之后多久看清战斗文字。
    pub appear_ms: u64,
    /// 喷雾用完的提示认不出来。
    pub unread: bool,
    /// 逃跑之后第几次走到头时喷雾用完，从 1 起。
    pub repel_turn: Option<u32>,
    /// 向下走到头看到的是哪一种。
    pub edge: Scene,
}

#[derive(Clone, Debug)]
pub struct Egg {
    /// 按几次 A 之后才上水。
    pub surf: u32,
    /// 孵出来的个体。
    pub hatch: Encounter,
    /// 骑车走多少个单程后孵化。
    pub laps: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Start,
    Town,
    Flying,
    Field,
    Bag,
    /// 逃跑之后看画面走。
    Pacing,
    /// 离开水边之前。
    Shore,
    Surfing,
    Ashore,
    Riding,
    Hatched,
}

/// 本次读档后的进度。
#[derive(Debug, Default)]
pub(super) struct Progress {
    stage: Stage,
    count: usize,
    facing: Option<&'static str>,
    held: Option<(u64, &'static str)>,
    tilted: Option<(u64, u8)>,
    /// 喷雾剩下的步数。没喷过或用完时为 0。
    repel: u32,
    pub sprayed: u32,
    /// 上次遭遇以来走的步数或走到头的次数。
    walked: u32,
    turns: u32,
    laps: u32,
}

fn direction(key: &str) -> Option<&'static str> {
    ["UP", "DOWN", "LEFT", "RIGHT"]
        .into_iter()
        .find(|name| *name == key)
}

impl Game {
    /// 骑车孵出来的个体，没到时候为空。
    pub(super) fn hatchling(&self) -> Option<Encounter> {
        match &self.setup.trip {
            Some(Trip::Egg(egg)) if self.trip.stage == Stage::Hatched => Some(egg.hatch),
            _ => None,
        }
    }

    pub fn sprayed(&self) -> u32 {
        self.trip.sprayed
    }

    fn chain(&mut self, now: u64, key: &str, keys: &[&str]) -> bool {
        if keys[self.trip.count] != key {
            self.turn(now, &[(0, Scene::Black)]);
            return false;
        }
        self.trip.count += 1;
        let done = self.trip.count == keys.len();
        if done {
            self.trip.count = 0;
        }
        done
    }

    fn meet_now(&mut self, now: u64, after: u64) {
        self.seen += 1;
        self.trip.held = None;
        self.trip.walked = 0;
        self.trip.turns = 0;
        let mon = self.mon();
        let battle = Scene::Battle {
            species: mon.species,
            shiny: mon.ending == Ending::SpriteShiny,
        };
        self.turn(now, &[(10, Scene::Black), (after, battle)]);
    }

    fn next_meet(&self, beast: &Beast) -> u32 {
        beast.meets[self.seen.min(beast.meets.len() - 1)]
    }

    /// 走路和专用画面上的按键。返回 false 表示按普通规则处理。
    pub(super) fn trip_key(&mut self, now: u64, key: &str) -> bool {
        let Some(trip) = self.setup.trip.clone() else {
            return false;
        };
        let shown = self.scene(now);
        match trip {
            // 抓获之后开菜单、看能力和喂糖都与别的目标相同。
            Trip::Beast(_) if self.caught => false,
            Trip::Beast(beast) => self.beast_key(now, key, shown, &beast),
            Trip::Egg(egg) => self.egg_key(now, key, shown, &egg),
        }
    }

    fn beast_key(&mut self, now: u64, key: &str, shown: Scene, beast: &Beast) -> bool {
        use Scene::*;
        match (self.trip.stage, shown, key) {
            (Stage::Start, Map, _) if self.trip.count == 0 && key != "A" => return false,
            (Stage::Start, Map | Dialog, _) => {
                self.turn(now, &[(0, Dialog)]);
                if self.chain(now, key, &LEAVE) {
                    self.trip.stage = Stage::Town;
                }
            }
            // 出门后的最后一句话关掉，才能打开菜单。
            (Stage::Town, Dialog, "A") => self.turn(now, &[(100, Black), (5000, Map)]),
            (Stage::Town, Menu(1), "A") => {
                self.trip.stage = Stage::Flying;
                self.turn(now, &[(100, Black), (900, Party)]);
            }
            (Stage::Flying, Party, _) => {
                if self.chain(now, key, &FLY) {
                    self.trip.stage = Stage::Field;
                    self.trip.facing = Some("DOWN");
                    self.turn(now, &[(100, Black), (7000, Map)]);
                }
            }
            (Stage::Field | Stage::Pacing, Menu(2), "A") => {
                self.trip.stage = Stage::Bag;
                self.turn(now, &[(100, Black), (900, Pocket(0, 0))]);
            }
            (Stage::Bag, Pocket(..), _) => {
                let first = self.trip.sprayed == 0;
                let keys: &[&str] = if first { &SPRAY } else { &SPRAY_AGAIN };
                if self.chain(now, key, keys) {
                    self.trip.sprayed += 1;
                    self.trip.repel = 250;
                    self.trip.stage = if self.trip.turns > 0 {
                        Stage::Pacing
                    } else {
                        Stage::Field
                    };
                    self.turn(now, &[(0, Map)]);
                }
            }
            (Stage::Field | Stage::Pacing, RepelOut | Dialog, "B") => {
                self.turn(now, &[(100, Map)]);
            }
            // 战斗文字出现时可能还在按方向键，对文字没有作用。
            (Stage::Field | Stage::Pacing, Battle { .. }, _) if direction(key).is_some() => {}
            (Stage::Field | Stage::Pacing, Battle { .. }, _) => {
                if key != "B" {
                    self.turn(now, &[(0, Black)]);
                    return true;
                }
                let ending = self.mon().ending.at_send_out(self.named_for(now));
                let next = match ending {
                    Ending::LateShiny | Ending::Delayed => LateReady,
                    Ending::Fainted => Fainted,
                    Ending::Fled => Fled,
                    _ => Ready,
                };
                let delayed = ending == Ending::Delayed;
                self.turn(now, &[(100, Black), (4800, next)]);
                if delayed {
                    self.timeline.push((now + 4800 + 3500, Ready));
                }
            }
            (_, Fled, "B") => {
                self.trip.stage = Stage::Pacing;
                self.trip.held = None;
                self.turn(now, &[(100, Black), (4500, Map)]);
            }
            (Stage::Field, Map, _) if direction(key).is_some() => {
                self.trip.held = direction(key).map(|key| (now, key));
            }
            (Stage::Field, Map, "B") => {}
            (Stage::Pacing, Map | Route2 | Zone | Forest, "UP" | "DOWN") => {
                self.trip.turns += 1;
                self.trip.held = direction(key).map(|key| (now, key));
                if beast.repel_turn == Some(self.trip.turns) {
                    let shown = if beast.unread { Dialog } else { RepelOut };
                    self.turn(now, &[(400, shown)]);
                } else if self.trip.turns > self.next_meet(beast) {
                    self.meet_now(now, 700);
                } else {
                    let edge = if key == "UP" { Route2 } else { beast.edge };
                    self.turn(now, &[(900, edge)]);
                }
            }
            (Stage::Pacing, Route2 | Zone | Forest, "X") => {
                self.turn(now, &[(self.setup.menu_ms, Menu(self.cursor))]);
            }
            _ => return false,
        }
        true
    }

    fn egg_key(&mut self, now: u64, key: &str, shown: Scene, egg: &Egg) -> bool {
        use Scene::*;
        match (self.trip.stage, shown, key) {
            (Stage::Start, Map, _) if self.trip.count == 0 && key != "A" => return false,
            (Stage::Start, Map | Dialog, _) => {
                self.turn(now, &[(0, Dialog)]);
                if self.chain(now, key, &RECEIVE) {
                    self.turn(now, &[(800, Map)]);
                }
            }
            (Stage::Shore, Map | Dialog, "A") => {
                self.trip.count += 1;
                if self.trip.count as u32 >= 2 + egg.surf {
                    self.trip.stage = Stage::Surfing;
                    self.turn(now, &[(100, Black), (1900, Surfing)]);
                } else {
                    self.turn(now, &[(300, Dialog)]);
                }
            }
            (Stage::Surfing, Surfing, "X") => {
                self.turn(now, &[(self.setup.menu_ms, Menu(self.cursor))]);
            }
            (Stage::Ashore, Map, "Y") => {
                self.trip.stage = Stage::Riding;
                self.turn(now, &[(500, Map)]);
            }
            (Stage::Ashore, Menu(2), "A") => {
                self.trip.stage = Stage::Bag;
                self.trip.count = 0;
                self.turn(now, &[(100, Black), (900, Pocket(0, 0))]);
            }
            (Stage::Bag, Pocket(..), _) => {
                if self.chain(now, key, &BIKE) {
                    self.trip.stage = Stage::Riding;
                    self.turn(now, &[(1000, Map)]);
                }
            }
            (Stage::Hatched, Dialog, "B") => {
                self.trip.count += 1;
                let after = if self.trip.count == 1 { 11500 } else { 300 };
                let next = if self.trip.count == 2 { Map } else { Dialog };
                self.turn(now, &[(after, next)]);
            }
            _ => return false,
        }
        true
    }

    /// 松开一个键。走路的步数在这一刻结算。
    pub fn release(&mut self, now: u64, key: &str) {
        let Some((since, held)) = self.trip.held.filter(|(_, held)| *held == key) else {
            return;
        };
        self.trip.held = None;
        let Some(Trip::Beast(beast)) = self.setup.trip.clone() else {
            return;
        };
        if self.trip.stage == Stage::Pacing {
            // 还没走到头就松开，之后的画面不会出现。遭遇一旦触发就不受影响。
            if !matches!(self.timeline.last(), Some((_, Scene::Battle { .. }))) {
                self.timeline.retain(|(time, _)| *time <= now);
            }
            return;
        }
        let turned = self.trip.facing != Some(held);
        self.trip.facing = Some(held);
        // 每 400/3 ms 一格，转身也占一格，到点仍按着就再走一步。
        let slots = ((now - since) * 3).div_ceil(400) as u32;
        for _ in 0..slots - u32::from(turned).min(slots) {
            self.trip.walked += 1;
            if self.trip.walked > self.next_meet(&beast) {
                self.meet_now(now, beast.appear_ms);
                return;
            }
            // 出门和进门的两步在草丛外，仍算步数，但喷雾只在草丛里消耗：流程同样不计。
            if self.trip.repel > 0 && !self.doorstep(now - since, held) {
                self.trip.repel -= 1;
                if self.trip.repel == 0 {
                    let shown = if beast.unread {
                        Scene::Dialog
                    } else {
                        Scene::RepelOut
                    };
                    self.turn(now, &[(20, shown)]);
                    return;
                }
            }
        }
    }

    // 只走一格的两种情况是进出门；喷完之后的第一步也只有一格，但那时喷雾还是满的。
    fn doorstep(&self, held_ms: u64, key: &str) -> bool {
        matches!((held_ms, key), (80..=90, "DOWN") | (213..=223, "UP")) && self.trip.repel < 250
    }

    /// 推动左摇杆。
    pub fn tilt(&mut self, now: u64, y: u8) {
        let Some(Trip::Egg(egg)) = self.setup.trip.clone() else {
            return;
        };
        let last = self.trip.tilted.take();
        if y != 128 {
            self.trip.tilted = Some((now, y));
        }
        let Some((since, from)) = last else { return };
        let held = now - since;
        match self.trip.stage {
            Stage::Start if self.scene(now) == Scene::Map && from == 255 && held >= 1400 => {
                self.trip.stage = Stage::Shore;
                self.trip.count = 0;
            }
            Stage::Surfing if self.caught && from == 0 && held >= 200 => {
                self.trip.stage = Stage::Ashore;
            }
            Stage::Riding if held >= 1300 => {
                self.trip.laps += 1;
                if self.trip.laps == egg.laps {
                    self.trip.stage = Stage::Hatched;
                    self.trip.count = 0;
                    self.fed = 0;
                    self.turn(now, &[(0, Scene::Dialog)]);
                }
            }
            _ => {}
        }
    }
}
