//! 取名之后的路程：从卧室走到湖口存档，进湖选宝可梦、打完第一场战斗，再读出 ID。
//!
//! 每段直路只按住一次方向键，时长决定格数，走完比对前后画面。按键丢失时整段都没走，
//! 原样再按一次即可，不会走偏。门、楼梯和剧情用画面确认。

use super::*;

/// 按一次方向键的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stride {
    /// 画面整体移动，走完了按住的格数或走到了头。
    Moved,
    /// 只转了身、被挡住，或按键没有生效。
    Still,
    /// 出现对话框。
    Dialog,
    /// 经过全黑的切换画面，新画面已经静止。
    Door,
}

/// 走一格的时长，单位毫秒。实机为 16 帧。
const STEP_MS: u64 = 267;
/// 走动后画面静止多久才算停下，单位毫秒。
const ARRIVED_MS: u64 = 100;
/// 按一下后看多久仍没有走动，才认为走不动，单位毫秒。走一格约 250 毫秒，另留出采集和串口的滞后。
const STRIDE_MS: u64 = 600;
/// 画面一直不静止时最多看多久，单位毫秒。
const STRIDE_MAX_MS: u64 = 2_500;
/// 第一场战斗最多打多久，单位毫秒。实机约 40 秒。
const BATTLE_MS: u64 = 600_000;
/// 战斗里多久没有文字就停止连按，单位毫秒。
const HANDS_OFF_MS: u64 = 4_000;
/// 战斗里多久没有文字才算打完，单位毫秒。战斗动画最长约 12 秒，停手后须再等够这么久。
const BLANK_MS: u64 = 20_000;
/// 选定宝可梦后多久仍没有进入战斗，就认为选了“否”，单位毫秒。选定后约 10 秒开始战斗。
const PICK_MS: u64 = 15_000;
/// 切换场景最多等多久，单位毫秒。
const DOOR_MS: u64 = 60_000;
/// 新场景静止多久后才继续按键，单位毫秒。
const SETTLED_MS: u64 = 800;
/// 往墙的方向连续多少次没有走动，就认为已经贴着墙。
const AT_WALL: u32 = 4;
/// 连续多少次没有走动就停机。
const BLOCKED: u32 = 20;
/// 存档后没有文字多久，才认为写入完成，单位毫秒。
const SCENE_QUIET_MS: u64 = 2_000;

/// 一段路。方向之后的数字是格数，取自实机走动记录。
#[derive(Clone, Copy, Debug)]
pub(super) enum Leg {
    /// 走指定格数。
    Go(Key, u32),
    /// 走到被墙挡住，多按两格。用墙重新对齐位置，可能本来就贴着墙。
    Wall(Key, u32),
    /// 走这么多格切换场景。
    Door(Key, u32),
    /// 走这么多格触发剧情，推进到可以走动为止。
    Event(Key, u32),
}

/// 按住多久走 `cells` 格，单位毫秒。实机走的格数是按住时长除以每格时长后向上取整，
/// 取中间偏后的值，前后各留约 100 毫秒给转身和按键误差。
pub(super) fn hold_ms(cells: u32) -> u64 {
    u64::from(cells) * STEP_MS - 100
}

/// 门或剧情没有触发时，最多重新对齐几次。
const REALIGNS: u32 = 6;

/// 卧室到湖口存档点。每段是名称、路线，以及门或剧情没有触发时用来重新对齐的走法。
/// 刚切换完场景时按住方向键可能少走一两格，因此头一段先单走一格，走动了再走其余的。
#[allow(clippy::type_complexity)]
pub(super) const TO_LAKE: [(&str, &[Leg], &[Leg]); 8] = {
    use Key::{Down, Left, Right, Up};
    use Leg::{Door, Event, Go, Wall};
    [
        ("下楼", &[Go(Right, 5), Wall(Up, 2), Event(Right, 1)], &[]),
        ("出门", &[Wall(Down, 5), Event(Left, 5), Door(Down, 1)], &[]),
        // 久司一到门前就冲出来，低一行则不会触发。长路可能差一格，因此先走到窗下，
        // 往上顶到房子正面对齐，再横走到门前。
        (
            "前往久司家",
            &[
                Go(Down, 1),
                Go(Down, 1),
                Go(Left, 3),
                Go(Up, 12),
                Go(Left, 6),
                Wall(Up, 1),
                Event(Left, 2),
                Door(Up, 1),
            ],
            &[],
        ),
        // 停在楼梯右侧时，先顶到左上角，右边就是楼梯。
        (
            "上楼找久司",
            &[Go(Left, 1), Go(Left, 3), Wall(Up, 7), Event(Right, 1)],
            &[Wall(Up, 7), Wall(Left, 8), Wall(Up, 7)],
        ),
        ("离开久司的房间", &[Door(Left, 1)], &[]),
        // 已经贴着下墙，只可能停在门的左侧。再往下对齐会在门口直接走出去。
        (
            "离开久司家",
            &[Wall(Down, 7), Go(Right, 4), Door(Down, 1)],
            &[Go(Right, 1)],
        ),
        (
            "前往 201 号道路",
            &[Go(Down, 1), Go(Right, 6), Event(Up, 21)],
            &[],
        ),
        ("前往湖口", &[Go(Up, 1), Wall(Left, 29), Go(Up, 4)], &[]),
    ]
};

/// 存档点到湖口。入口右侧半格就是树，必须正对土坑。
pub(super) const INTO_LAKE: Leg = Leg::Go(Key::Left, 2);

fn blocked(what: &str) -> WorkflowFailure {
    halt(format!("{what}时一直走不动"))
}

pub(super) fn walk(
    console: &mut impl Console,
    place: &str,
    leg: Leg,
) -> Result<(), WorkflowFailure> {
    if attempt(console, place, leg, BLOCKED)? {
        return Ok(());
    }
    Err(blocked(place))
}

/// SPEC-36：走完一段路。门或剧情几次都没有触发，说明前面少走了格，按 `realign` 靠墙对齐后再试。
fn travel(
    console: &mut impl Console,
    (place, legs, realign): (&str, &[Leg], &[Leg]),
) -> Result<(), WorkflowFailure> {
    console.say(place.into());
    'legs: for &leg in legs {
        if realign.is_empty() || !matches!(leg, Leg::Door(..) | Leg::Event(..)) {
            walk(console, place, leg)?;
            continue;
        }
        for _ in 0..REALIGNS {
            if attempt(console, place, leg, AT_WALL)? {
                continue 'legs;
            }
            console.say(format!("{place}时少走了格，重新对齐"));
            for &step in realign {
                // 本来就对齐时走不动，不算失败。
                attempt(console, place, step, AT_WALL)?;
            }
        }
        return Err(blocked(place));
    }
    Ok(())
}

/// 走一段。接连 `tries` 次没有走动时返回 `false`。
fn attempt(
    console: &mut impl Console,
    place: &str,
    leg: Leg,
    tries: u32,
) -> Result<bool, WorkflowFailure> {
    let (key, mut cells) = match leg {
        Leg::Go(key, cells) | Leg::Door(key, cells) | Leg::Event(key, cells) => (key, cells),
        Leg::Wall(key, cells) => (key, cells + 2),
    };
    let (mut stuck, mut moves) = (0, 0);
    // 一直在走动却到不了，同样不能无限走下去。
    while stuck < tries && moves < tries {
        match (console.stride(Some((key, cells)))?, leg) {
            // 接连几次都不动说明已经贴着墙，按键不会连着丢这么多次。
            (Stride::Still, Leg::Wall(..)) if stuck + 1 >= AT_WALL => return Ok(true),
            // 没走动说明按键丢失或只转了身，原样再按。
            (Stride::Still, _) => stuck += 1,
            (Stride::Moved, Leg::Go(..) | Leg::Wall(..)) => return Ok(true),
            // 走近了但还没触发，之后一格一格走，免得进门后继续往前。
            (Stride::Moved, _) => (cells, stuck, moves) = (1, 0, moves + 1),
            (Stride::Door, Leg::Door(..)) => return Ok(true),
            (Stride::Dialog, Leg::Event(..)) => return scene(console).map(|()| true),
            // 上下楼后剧情自己开始，此时不能再按方向键。
            (Stride::Door, Leg::Event(..)) => {
                for _ in 0..BLOCKED {
                    if console.stride(None)? == Stride::Dialog {
                        return scene(console).map(|()| true);
                    }
                }
                return Err(halt(format!("{place}后没有等到剧情")));
            }
            (Stride::Door, _) => return Err(halt(format!("{place}时走进了别的地方"))),
            (Stride::Dialog, _) => return Err(halt(format!("{place}时出现了意料之外的对话"))),
        }
    }
    Ok(false)
}

/// 连按推进剧情，直到能打开菜单，即可以走动。最后关上菜单。
fn scene(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    hurry(console, "剧情结束", |_| Some(Key::X), menu)?;
    close_menu(console)
}

pub(super) fn close_menu(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    press_until(console, (Key::B, RETRY_MS), "关闭菜单", menu, |scene| {
        *scene == Scene::Other
    })
    .map(|_| ())
}

pub(super) fn menu(scene: &Scene) -> bool {
    matches!(scene, Scene::Menu { .. })
}

fn open_menu(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    press_until(
        console,
        (Key::X, RETRY_MS),
        "打开菜单",
        |scene| matches!(scene, Scene::Other),
        menu,
    )
    .map(|_| ())
}

/// 打开存档确认，返回画面上是否已有存档时间。
fn open_save(console: &mut impl Console) -> Result<bool, WorkflowFailure> {
    open_menu(console)?;
    let page = |scene: &Scene| matches!(scene, Scene::Save { .. });
    press_until(console, (Key::R, RETRY_MS), "打开存档", menu, page)?;
    Ok(matches!(
        wait_for(console, "存档画面", page)?,
        Scene::Save { saved: true }
    ))
}

/// SPEC-36：在湖口存档，读到“写下了记录”才算成功。没读到就再打开一次，核对存档时间。
pub(super) fn save(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let page = |scene: &Scene| matches!(scene, Scene::Save { .. });
    // 新游戏从未存过档，第一次打开时没有存档时间。按键丢失时会再存一次。
    for _ in 0..3 {
        if open_save(console)? {
            press_until(console, (Key::B, RETRY_MS), "退出存档", page, menu)?;
            close_menu(console)?;
            console.say("已在湖口存档".into());
            return Ok(());
        }
        press_until(console, (Key::A, RETRY_MS), "存档", page, |scene| {
            !matches!(scene, Scene::Save { .. })
        })?;
        // 写入期间可能有提示，回到能走动的画面后再核对。
        let (mut quiet, mut wrote) = (None, false);
        talk(console, "存档完成", |scene, now| {
            if *scene != Scene::Other {
                wrote |= matches!(scene, Scene::Dialog { text, .. } if text.contains("写下了记录"));
                quiet = None;
                return false;
            }
            wrote || now - *quiet.get_or_insert(now) >= SCENE_QUIET_MS
        })?;
        // 游戏说已写下记录，就不必重新打开存档画面核对。
        if wrote {
            console.say("已在湖口存档".into());
            return Ok(());
        }
    }
    Err(halt("存档后没有看到存档时间"))
}

/// 选第一只宝可梦。确认框默认停在“否”，须先上移到“是”。
fn choose_starter(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let asked = |scene: &Scene, on: Option<bool>| matches!(scene, Scene::Dialog { text, choice } if text.contains("要选择") && choice.is_some() && (on.is_none() || *choice == on));
    // 选球画面写着宝可梦的分类和名字。
    let ball = |scene: &Scene| matches!(scene, Scene::Dialog { text, choice: None } if text.contains("嫩叶"));
    for _ in 0..MAX_TRIES {
        hurry(
            console,
            "选择宝可梦",
            |_| Some(Key::A),
            |scene| ball(scene) || asked(scene, None),
        )?;
        // 接着连按会一再选到默认的“否”，到了选球画面就一下一下按。
        press_until(
            console,
            (Key::A, MOVE_RETRY_MS),
            "询问是否选择",
            |scene| ball(scene) || *scene == Scene::Other,
            |scene| asked(scene, None),
        )?;
        // “上”丢失时会选“否”回到选球画面，重来一遍即可，不会选错。
        console.press(Key::Up)?;
        console.wait_ms(GAP_MS)?;
        console.press(Key::A)?;
        let start = console.now_ms();
        loop {
            match console.look()? {
                Scene::Battle { .. } => return Ok(()),
                // 选定后先出现野生宝可梦的文字，选“否”则回到没有文字的选球画面。
                Scene::Dialog { text, .. } if text.contains("出现") => return Ok(()),
                scene
                    if (asked(&scene, None) || scene == Scene::Other)
                        && console.now_ms().saturating_sub(start) > PICK_MS =>
                {
                    break;
                }
                _ => console.wait_ms(POLL_MS)?,
            }
        }
    }
    Err(halt("没有选定宝可梦"))
}

/// 从已经打开的菜单进入。此时菜单里还没有训练家卡片，改看刚得到的宝可梦能力页上的 ID No.。
pub(super) fn view_id(console: &mut impl Console) -> Result<u32, WorkflowFailure> {
    let on = |scene: &Scene| matches!(scene, Scene::Menu { pokemon: true, .. });
    press_until(
        console,
        (Key::Left, MOVE_RETRY_MS),
        "选择宝可梦菜单",
        |scene| matches!(scene, Scene::Menu { pokemon: false, .. }),
        on,
    )?;
    let party = |scene: &Scene| matches!(scene, Scene::Party { .. });
    press_until(console, (Key::A, RETRY_MS), "打开宝可梦菜单", on, party)?;
    press_until(
        console,
        (Key::A, RETRY_MS),
        "选择宝可梦",
        |scene| *scene == Scene::Party { menu: false },
        |scene| *scene == Scene::Party { menu: true },
    )?;
    press_until(
        console,
        (Key::A, RETRY_MS),
        "查看能力",
        |scene| *scene == Scene::Party { menu: true },
        |scene| matches!(scene, Scene::Summary { .. }),
    )?;
    // 连续两帧读到相同的六位数字才采用。
    let start = console.now_ms();
    let mut last = None;
    loop {
        if let Scene::Summary { id: Some(id) } = console.look()? {
            if last == Some(id) {
                return Ok(id);
            }
            last = Some(id);
        }
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt("读不出能力页上的 ID"));
        }
        console.wait_ms(POLL_MS)?;
    }
}

/// SPEC-36：从卧室推进到湖口存档，再打完第一场战斗，返回能力页上的六位 ID。
pub(super) fn run(console: &mut impl Console) -> Result<u32, WorkflowFailure> {
    for part in TO_LAKE {
        travel(console, part)?;
    }
    lake(console)
}

/// 从湖口存档点开始：存档、进湖、打完第一场战斗，读出 ID。
fn lake(console: &mut impl Console) -> Result<u32, WorkflowFailure> {
    // 御三家每轮从这份存档直接往上走进湖里，因此先对准入口再存。
    walk(console, "对准湖口", INTO_LAKE)?;
    save(console)?;
    console.say("进入湖畔".into());
    enter_lake(console)?;
    choose_starter(console)?;
    battle(console)?;
    let id = view_id(console)?;
    console.say(format!("游戏显示的 ID：{id:06}"));
    Ok(id)
}

/// 打完第一场战斗，直到能打开菜单。返回时菜单开着。
pub(super) fn battle(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    console.say("第一场战斗".into());
    // 战斗中按 X 会打开精灵球，看到战斗之后的画面才开始试开菜单。
    let after = ["手提箱", "博士", "先走", "受伤", "待一会"];
    let over = |scene: &Scene| match scene {
        Scene::Dialog { text, .. } => after.iter().any(|word| text.contains(word)),
        scene => *scene == Scene::Experience,
    };
    // 只有一个招式可用，回合数不定，不论画面一直按 A 都能打完。
    let start = console.now_ms();
    let mut words_at = start;
    loop {
        let scene = console.look()?;
        if scene != Scene::Other {
            words_at = console.now_ms();
        }
        let blank = console.now_ms().saturating_sub(words_at);
        // 连按可能把战后的话整段翻过去，停手后没有文字的时间超过战斗动画也说明打完了。
        if over(&scene) || blank >= BLANK_MS {
            break;
        }
        if console.now_ms().saturating_sub(start) > BATTLE_MS {
            return Err(halt("战斗一直没有结束"));
        }
        // 一阵连按就能翻过整个回合而没看到文字，因此久无文字时停手，等战斗菜单自己出现。
        if blank >= HANDS_OFF_MS {
            console.wait_ms(POLL_MS)?;
            continue;
        }
        for _ in 0..HURRY {
            console.press(Key::A)?;
            console.wait_ms(GAP_MS)?;
        }
    }
    hurry(console, "战斗结束", |_| Some(Key::X), menu).map(|_| ())
}

/// 往上走到剧情开始。剧情随即接到选宝可梦，不在这里推进。
pub(super) fn enter_lake(console: &mut impl Console) -> Result<(), WorkflowFailure> {
    let mut cells = 6;
    for _ in 0..BLOCKED {
        match console.stride(Some((Key::Up, cells)))? {
            Stride::Dialog => return Ok(()),
            Stride::Moved => cells = 1,
            _ => {}
        }
    }
    Err(blocked("进入湖畔"))
}

/// 隔 16 列、12 行取一个亮度。避开始终居中的主角和底部对话框。
pub(super) fn luma_grid(frame: &RawFrame) -> Result<Vec<u8>, WorkflowFailure> {
    let patch = Patch::new(frame, [0, 100, 1280, 420])?;
    let mut grid = Vec::with_capacity(2_800);
    for y in (100..520).step_by(12) {
        for x in (10..1280).step_by(16) {
            if (520..760).contains(&x) && (220..480).contains(&y) {
                continue;
            }
            let [r, g, b, _] = patch.at(x, y).map(u32::from);
            grid.push(((r + 2 * g + b) / 4) as u8);
        }
    }
    Ok(grid)
}

/// 实机上走动后有 34% 以上的取样点明显变化，静止、转身和路人走动不超过 3%。
fn differs(a: &[u8], b: &[u8]) -> bool {
    let changed = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 16);
    changed.count() * 100 > a.len() * 12
}

fn is_dark(grid: &[u8]) -> bool {
    grid.iter().filter(|&&luma| luma > 16).count() * 100 <= grid.len()
}

/// 按一下并看结果。`next` 取下一张新画面，返回亮度取样和是否有对话框。时刻均为毫秒。
pub(super) fn judge(
    before: &[u8],
    pressed_at: u64,
    mut next: impl FnMut() -> Result<(u64, Vec<u8>, bool), WorkflowFailure>,
) -> Result<Stride, WorkflowFailure> {
    let mut door = is_dark(before);
    let (mut last, mut last_at): (Vec<u8>, u64) = (before.to_vec(), pressed_at);
    // 从哪一刻起画面不再变化。
    let mut steady_from = pressed_at;
    loop {
        let (now, grid, dialog) = next()?;
        door |= is_dark(&grid);
        // 相邻两帧几乎相同才算静止，缓慢移动时改与 60 毫秒前相比，不会误判。
        if now.saturating_sub(last_at) >= 60 {
            let changed = last.iter().zip(&grid).filter(|(a, b)| a.abs_diff(**b) > 16);
            if changed.count() * 100 > grid.len() * 5 || is_dark(&grid) {
                steady_from = now;
            }
            (last, last_at) = (grid.clone(), now);
        }
        let spent = now.saturating_sub(pressed_at);
        if dialog && spent >= STRIDE_MS {
            return Ok(Stride::Dialog);
        }
        let steady = now.saturating_sub(steady_from);
        if door {
            if steady >= SETTLED_MS && !is_dark(&grid) {
                return Ok(Stride::Door);
            }
            if spent > DOOR_MS {
                return Err(halt("切换场景后画面一直是黑的"));
            }
        } else if steady >= ARRIVED_MS && !dialog && differs(before, &grid) {
            // 已经走完一格，不必等满。
            return Ok(Stride::Moved);
        } else if spent >= STRIDE_MS && (steady >= 200 || spent >= STRIDE_MAX_MS) {
            return Ok(if differs(before, &grid) {
                Stride::Moved
            } else {
                Stride::Still
            });
        }
    }
}

#[cfg(test)]
#[path = "story_tests.rs"]
mod tests;
