//! 战斗类定点：路线数据，以及从触发键到个体入队的按键表。
//!
//! 按键和等待与 0.0.3 对照数据（`tests/fixtures/flow/`）一致，补偿见 Issue #10 附录 A.4。
//! 站位和朝向没有实录，准备项只写按键能推出的要求。
use super::{Flow, Key, Kind, Need, PartySlot, Route, Target, Tv, steps::ms};

/// 触发键之后的一场固定遭遇。
#[derive(Debug, PartialEq, Eq)]
pub struct Encounter {
    /// 触发后、进入战斗前还要关掉的对话：距上一键松开的毫秒数和按键。
    pub(super) dialogue: &'static [(u64, Key)],
    /// 最后一键松开后，到让自己的宝可梦出场为止的毫秒数。识别名称与判闪在此期间进行。
    pub(super) named_ms: u64,
    /// 让自己的宝可梦出场的按键，及松开后的等待毫秒数。
    pub(super) send_out: (Key, u64),
    pub(super) ending: Ending,
}

/// 抓获之后怎样确认可以打开菜单。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ending {
    /// 回到触发前的画面，与地图参照比对。
    SameMap,
    /// 目标已从地图上消失，读档时学的参照不再可靠，固定连按 B 后由菜单确认。
    TargetGone,
    /// 剧情把玩家带到引梦游戏厅，那里与触发前不是同一处地图。
    GameCorner,
}

/// 甜甜香气引出的野生遭遇，与定点共用抓捕步骤。
pub(super) static SWEET_SCENT: Encounter = Encounter {
    dialogue: &[],
    named_ms: 10000,
    send_out: (Key::A, 3000),
    ending: Ending::SameMap,
};

const fn battle(named_ms: u64, after_ms: u64) -> Encounter {
    Encounter {
        dialogue: &[],
        named_ms,
        send_out: (Key::B, after_ms),
        ending: Ending::TargetGone,
    }
}

static HYPNO_BATTLE: Encounter = Encounter {
    ending: Ending::GameCorner,
    ..battle(7000, 4500)
};
static ELECTRODE_BATTLE: Encounter = battle(7000, 3500);
static SNORLAX_BATTLE: Encounter = battle(6500, 4500);
static BIRD_BATTLE: Encounter = Encounter {
    dialogue: &[(2500, Key::A)],
    ..battle(5000, 3000)
};
static MEWTWO_BATTLE: Encounter = Encounter {
    dialogue: &[(3000, Key::B)],
    ..battle(6000, 4500)
};
static NAVEL_ROCK_BATTLE: Encounter = battle(12000, 4500);
static DEOXYS_BATTLE: Encounter = battle(14000, 3200);

const fn route(
    category: &'static str,
    species: u16,
    level: u8,
    encounter: &'static Encounter,
    offset: i32,
    needs: &'static [Need],
) -> Route {
    Route {
        game: "fr_nx2",
        target: Target::Static {
            category,
            species,
            level,
        },
        approach: ready,
        trigger: Key::A,
        kind: Kind::Stationary(encounter),
        tv: Tv::Registered { offset: -5558 },
        offset,
        party: PartySlot::Last,
        needs,
    }
}

/// 存档时面朝目标，准备球、空位、糖和电视。
const NEEDS: &[Need] = &[
    Need::FacingTarget,
    Need::FreePartySlot,
    Need::MasterBallFirst,
    Need::TeachyTvOnY,
    Need::RareCandyFirst,
];

/// 活动目标另需特定存档，在实机确认读档画面之前不能运行。
const EVENT_NEEDS: &[Need] = &[
    Need::UnrecordedSave,
    Need::FacingTarget,
    Need::FreePartySlot,
    Need::MasterBallFirst,
    Need::TeachyTvOnY,
    Need::RareCandyFirst,
];

pub(super) const HYPNO: Route = Route {
    approach: hypno,
    ..route("Stationary", 97, 30, &HYPNO_BATTLE, 2, NEEDS)
};
pub(super) const ELECTRODE: Route = route("Stationary", 101, 34, &ELECTRODE_BATTLE, 165, NEEDS);
pub(super) const SNORLAX: Route = Route {
    approach: snorlax,
    ..route("Stationary", 143, 30, &SNORLAX_BATTLE, 169, NEEDS)
};
pub(super) const ARTICUNO: Route = route("Legend", 144, 50, &BIRD_BATTLE, 61, NEEDS);
pub(super) const ZAPDOS: Route = route("Legend", 145, 50, &BIRD_BATTLE, 61, NEEDS);
pub(super) const MOLTRES: Route = route("Legend", 146, 50, &BIRD_BATTLE, 61, NEEDS);
pub(super) const MEWTWO: Route = route("Legend", 150, 70, &MEWTWO_BATTLE, -201, NEEDS);
pub(super) const LUGIA: Route = route("Event", 249, 70, &NAVEL_ROCK_BATTLE, -384, EVENT_NEEDS);
/// R.5：图库里没有它的精灵图和名称里的连字符，`Plan::new` 按名称在第一次按键之前拒绝，补图前不能运行。
pub(super) const HO_OH: Route = Route {
    trigger: Key::Up,
    ..route(
        "Event",
        250,
        70,
        &NAVEL_ROCK_BATTLE,
        -587,
        &[
            Need::UnrecordedSave,
            Need::OneStepUp,
            Need::FreePartySlot,
            Need::MasterBallFirst,
            Need::TeachyTvOnY,
            Need::RareCandyFirst,
        ],
    )
};
pub(super) const DEOXYS: Route = Route {
    tv: Tv::Registered { offset: -6187 },
    ..route("Event", 386, 30, &DEOXYS_BATTLE, -837, EVENT_NEEDS)
};

// 触发键就是第一次按键，读档后原地等待。
fn ready(_: &mut Flow<'_>) -> Result<(), String> {
    Ok(())
}

// 引梦貘人：对话到最后一句，停在开战之前。
fn hypno(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.tap(Key::A, 1000)?;
    for after in [1500, 1000, 1500, 2000, 1000] {
        flow.tap(Key::B, after)?;
    }
    Ok(())
}

// 卡比兽：第二次 A 之后有 9 秒的演出，看完再关掉提示。
fn snorlax(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.tap(Key::A, 1000)?;
    flow.tap(Key::A, 9000)?;
    flow.tap(Key::B, 1000)
}

impl Flow<'_> {
    /// 抓获引梦貘人之后的剧情：看完对话并被带到引梦游戏厅，认到画面才返回。
    pub(super) fn leave_for_game_corner(&mut self) -> Result<(), String> {
        for after in [
            1000, 1000, 1500, 1500, 1000, 1500, 1000, 2500, 1500, 1500, 1500, 1500,
        ] {
            self.tap(Key::B, after)?;
        }
        // SPEC-FRLG：剧情长短随文字速度变化，认到游戏厅前继续按 B。0.0.3 脚本在这里没有上限，
        // 按键被吞或走错画面时会一直按下去，所以最多再按 20 次（约 31 秒）就停机。
        // AUT.3：只看每次等待的末尾，转场途中的画面不算。
        for _ in 0..20 {
            self.tap(Key::B, 0)?;
            let due = self.port.now() + ms(1500);
            self.port.wait_until(due - ms(300))?;
            let arrived = self.see("", 500, |port| {
                Ok((port.score("引梦游戏厅")? > 95).then_some(()))
            })?;
            self.port.wait_until(due)?;
            if arrived.is_some() {
                return Ok(());
            }
        }
        Err("抓获后的对话没有结束，未确认引梦游戏厅".into())
    }
}
