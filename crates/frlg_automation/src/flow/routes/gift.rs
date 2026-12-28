//! 领取类定点（#10 附录 A.3）：化石、格斗道场、鲤鱼王、拉普拉斯、伊布和游戏厅兑奖。
//!
//! 没有战斗，领到后直接开菜单看能力页，因此只有能力页判闪。按键与等待取自 0.0.3 对照数据，
//! 由 `tests/flow/gift.rs` 逐键逐毫秒核对。
//! 游戏厅的奖品、等级和代币两个版本不同，其余相同。
use super::{FIRE_RED, Kind, NO_TITLE, Need, PartySlot, Route, Target, Tv, on_leaf_green};
use crate::flow::{Event, Flow, Key};

/// 触发后等领取提示放完的毫秒数。
const RECEIVED_MS: u64 = 3000;
/// 对昵称选否，回到地图。
const DECLINE_NAME: &[(Key, u64)] = &[(Key::B, 500)];
/// 拉普拉斯：对昵称选否之后职员还有几句话。
const LAPRAS_TALK: &[(Key, u64)] = &[
    (Key::Down, 500),
    (Key::A, 1500),
    (Key::A, 1500),
    (Key::A, 1500),
    (Key::A, 2000),
    (Key::B, 500),
];

type Approach = fn(&mut Flow<'_>) -> Result<(), String>;

// 领取类目标共用的部分。等级用来核对读到的确实是刚领到的那只。
const fn gift(
    category: &'static str,
    (species, level): (u16, u8),
    offset: i32,
    approach: Approach,
    needs: &'static [Need],
) -> Route {
    Route {
        game: FIRE_RED,
        target: Target::Static {
            category,
            species,
            level,
        },
        approach,
        trigger: Key::A,
        kind: Kind::Gift {
            after: DECLINE_NAME,
        },
        tv: Tv::Registered { offset: -5558 },
        offset,
        party: PartySlot::Last,
        needs,
        // 站位只差面向哪里，能照准备项摆好，留给实机验收确认。
        blocked: None,
    }
}

// 站位与准备事项之外，各目标都要有空位、糖和电视。
macro_rules! needs {
    ($place:expr, $ready:expr) => {
        &[
            Need::Facing($place),
            Need::Ready($ready),
            Need::FreePartySlot,
            // 能力页认不出物种，只靠等级区分刚领到的和原来的队员。
            Need::Ready("队伍末位不要放与目标同种、同等级的宝可梦"),
            Need::TeachyTvOnY,
            Need::RareCandyFirst,
        ]
    };
}

macro_rules! fossil {
    ($id:literal, $item:literal) => {
        gift(
            "Fossil",
            ($id, 5),
            162,
            |flow| flow.taps(&[(Key::A, 1000), (Key::A, 1500)]),
            needs!(
                "红莲岛宝可梦研究所里复原化石的研究员",
                concat!("已交出", $item, "并等到复原完成，下次对话就能领取")
            ),
        )
    };
}

macro_rules! dojo {
    ($id:literal, $name:literal) => {
        gift(
            "Gift",
            ($id, 25),
            166,
            |flow| flow.tap(Key::A, 1500),
            needs!(
                concat!("格斗道场里装着", $name, "的精灵球"),
                "已击败道场主，两只都还没有领取"
            ),
        )
    };
}

// 兑奖菜单从首行起按 $moves 移到奖品所在行。
macro_rules! prize {
    ($id:literal, $level:literal, $coins:literal, $moves:expr) => {
        gift(
            "GameCorner",
            ($id, $level),
            169,
            |flow| {
                flow.taps(&[(Key::A, 1500), (Key::A, 1500)])?;
                flow.taps($moves)?;
                flow.tap(Key::A, 1500)
            },
            needs!(
                "玉虹市游戏厅兑奖处的宝可梦柜台",
                concat!("带代币盒，至少有 ", $coins, " 枚代币")
            ),
        )
    };
}

/// 火红的领取类定点。
pub(super) const ROUTES: &[Route] = &[
    OMANYTE, KABUTO, AERODACTYL, HITMONLEE, HITMONCHAN, MAGIKARP, LAPRAS, EEVEE, ABRA, CLEFAIRY,
    DRATINI, SCYTHER, PORYGON,
];

const OMANYTE: Route = fossil!(138, "贝壳化石");
const KABUTO: Route = fossil!(140, "甲壳化石");
const AERODACTYL: Route = fossil!(142, "秘密琥珀");
const HITMONLEE: Route = dojo!(106, "飞腿郎");
const HITMONCHAN: Route = dojo!(107, "快拳郎");
const MAGIKARP: Route = gift(
    "Gift",
    (129, 5),
    161,
    |flow| flow.taps(&[(Key::A, 1500), (Key::A, 1500), (Key::A, 1000)]),
    needs!(
        "4 号道路宝可梦中心里卖鲤鱼王的人",
        "至少带 500 元，还没有买过"
    ),
);
const LAPRAS: Route = Route {
    kind: Kind::Gift { after: LAPRAS_TALK },
    ..gift(
        "Gift",
        (131, 25),
        162,
        |flow| flow.taps(&[(Key::A, 1300), (Key::A, 1000), (Key::A, 1000)]),
        needs!(
            "西尔佛公司 7 楼送拉普拉斯的职员",
            "已击败这一层的劲敌，还没有领取"
        ),
    )
};
const EEVEE: Route = gift(
    "Gift",
    (133, 25),
    169,
    // 对着精灵球按下的第一个 A 就是触发键。
    |_| Ok(()),
    needs!("玉虹公寓顶楼房间里的精灵球", "还没有领取"),
);
const ABRA: Route = prize!(63, 9, 180, &[]);
const CLEFAIRY: Route = prize!(35, 8, 500, &[(Key::Down, 500)]);
// 迷你龙与飞天螳螂的行号只适用于火红。
const DRATINI: Route = prize!(147, 18, 2800, &[(Key::Down, 500), (Key::Down, 500)]);
const SCYTHER: Route = prize!(
    123,
    25,
    5500,
    &[(Key::Down, 500), (Key::Down, 500), (Key::Down, 500)]
);
// 上移一行到末行的「不换」，再上移一行是多边兽。
const PORYGON: Route = prize!(137, 26, 9999, &[(Key::Up, 500), (Key::Up, 500)]);

/// 叶绿的领取类定点。没有飞天螳螂，换成凯罗斯，排在迷你龙之前，所以迷你龙要多下移一行。
pub(super) const LEAF_GREEN_ROUTES: &[Route] = &[
    on_leaf_green(OMANYTE, NO_TITLE),
    on_leaf_green(KABUTO, NO_TITLE),
    on_leaf_green(AERODACTYL, NO_TITLE),
    on_leaf_green(HITMONLEE, NO_TITLE),
    on_leaf_green(HITMONCHAN, NO_TITLE),
    on_leaf_green(MAGIKARP, NO_TITLE),
    on_leaf_green(LAPRAS, NO_TITLE),
    on_leaf_green(EEVEE, NO_TITLE),
    on_leaf_green(prize!(63, 7, 120, &[]), NO_TITLE),
    on_leaf_green(prize!(35, 12, 750, &[(Key::Down, 500)]), NO_TITLE),
    on_leaf_green(
        prize!(127, 18, 2500, &[(Key::Down, 500), (Key::Down, 500)]),
        NO_TITLE,
    ),
    on_leaf_green(
        prize!(
            147,
            24,
            4600,
            &[(Key::Down, 500), (Key::Down, 500), (Key::Down, 500)]
        ),
        NO_TITLE,
    ),
    on_leaf_green(
        prize!(137, 18, 6500, &[(Key::Up, 500), (Key::Up, 500)]),
        NO_TITLE,
    ),
];

impl Flow<'_> {
    pub(super) fn taps(&mut self, keys: &[(Key, u64)]) -> Result<(), String> {
        keys.iter()
            .try_for_each(|&(key, after)| self.tap(key, after))
    }

    /// 按下触发键之后等领取提示，关掉余下的对话回到地图。
    ///
    /// 这里不看画面：紧接着按 X 看到主菜单就是确认，对话没有关完时照常超时停机。
    pub(in crate::flow) fn receive(&mut self, after: &[(Key, u64)]) -> Result<(), String> {
        self.say("已领取，等待对话结束");
        self.wait(RECEIVED_MS)?;
        self.taps(after)
    }

    // #39：领取类目标只靠能力页判闪，判出后不再按任何键，截图键也不例外。
    // 玩家开了录像时写明没有录，避免以为已经保存。
    pub(in crate::flow) fn keep_gift(&mut self) {
        if self.job.record {
            self.port.log(Event::Warning(
                "领取类目标出闪后不再按任何键，没有自动录像，请自行保存",
            ));
        }
    }
}
