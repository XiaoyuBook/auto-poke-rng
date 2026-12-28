//! 御三家（#42，#10 附录 A.3、C.5）：在大木研究所的桌上挑一只。
//!
//! 按键与等待取自 0.0.3 对照数据 `starter`、`parity_menu_starter`，由 `tests/flow/starter.rs`
//! 逐键逐毫秒核对。与其他领取类不同的地方：队伍原来是空的，领到的就在首位；不看电视；5 级而且没有糖，
//! 一轮反查分不清是哪一只，由 [`locate`](crate::locate) 用最近几轮的候选一起定位。
//!
//! 此时还没有图鉴，主菜单比平时少一行，领取之前连 POKéMON 也没有。没有录到这两种菜单，
//! 按平时菜单里的文字上移整行来认，见 [`Look::no_pokedex`](crate::initialization::Look::no_pokedex)。
use super::{FIRE_RED, Kind, Need, PartySlot, Route, Target, Tv, on_leaf_green};
use crate::flow::{Flow, Key};

/// 触发后等领取提示放完的毫秒数。
const RECEIVED_MS: u64 = 5000;
/// 对昵称选否，再看完劲敌挑宝可梦的对话，回到地图。
const AFTER: &[(Key, u64)] = &[(Key::B, 3000), (Key::A, 4000)];

macro_rules! starter {
    ($id:literal, $name:literal) => {
        Route {
            game: FIRE_RED,
            target: Target::Static {
                category: "Starter",
                species: $id,
                level: 5,
            },
            approach: |flow| flow.taps(&[(Key::A, 1500), (Key::A, 1500), (Key::A, 1000)]),
            trigger: Key::A,
            kind: Kind::Starter,
            tv: Tv::Never,
            offset: 162,
            party: PartySlot::First,
            needs: &[
                Need::Facing(concat!("大木研究所桌上装着", $name, "的精灵球")),
                Need::Ready("大木博士已经让你挑选，三只都还没有领取，队伍里没有宝可梦"),
            ],
            blocked: None,
            unverified: true,
        }
    };
}

/// 火红的御三家。
pub(super) const ROUTES: &[Route] = &[BULBASAUR, CHARMANDER, SQUIRTLE];

const BULBASAUR: Route = starter!(1, "妙蛙种子");
const CHARMANDER: Route = starter!(4, "小火龙");
const SQUIRTLE: Route = starter!(7, "杰尼龟");

/// 叶绿的御三家，与火红相同。
pub(super) const LEAF_GREEN_ROUTES: &[Route] = &[
    on_leaf_green(BULBASAUR),
    on_leaf_green(CHARMANDER),
    on_leaf_green(SQUIRTLE),
];

impl Flow<'_> {
    /// 按下触发键之后等领取提示，看完余下的对话回到地图。随后按 X 看到主菜单就是确认。
    pub(in crate::flow) fn receive_starter(&mut self) -> Result<(), String> {
        self.say("已领取，等待对话结束");
        self.wait(RECEIVED_MS)?;
        self.taps(AFTER)
    }
}
