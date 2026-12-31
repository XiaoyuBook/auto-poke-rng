//! 石台宝可梦未出闪时的反查准备：用大师球捉住，打开它的训练家笔记。

use super::*;
use crate::opening::alike;

/// 从开始到捉完能走动，最多多久，单位毫秒。
const CATCH_MS: u64 = 600_000;
/// 画面没有文字多久后开始试开菜单，单位毫秒。
const WORDLESS_MS: u64 = 3_000;
/// 试开菜单后只看画面多久，单位毫秒。期间按 B 会把晚出来的菜单关掉。
const OPENING_MS: u64 = 2_500;
/// 画面多久不变才采用读到的光标和名字，单位毫秒。淡入途中会认错。
const FADED_MS: u64 = 500;
/// 菜单每行几项。
const COLUMNS: usize = 4;

/// 捕捉和打开笔记时看到的画面。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Sight {
    /// 战斗中的精灵球列表，附当前这种球的名字。
    Ball(String),
    /// X 菜单，附光标和“宝可梦”各在第几项。玩家可以调换各项的位置。
    Menu {
        at: Option<usize>,
        party: Option<usize>,
    },
    /// 宝可梦列表，附光标是否在最后一只上、“查看能力”菜单是否弹出。
    Party { last: bool, menu: bool },
    /// 能力首页，附宝可梦的种类名。
    Summary(String),
    /// 其余归类与内置开局相同。
    Other(Scene),
}

/// 能看捕捉画面的主机。
pub(super) trait Arena: Console {
    fn sight(&mut self) -> Result<Sight, WorkflowFailure>;
    /// 提醒玩家，不影响流程。
    fn caution(&mut self, text: String);
}

/// X 菜单里光标和名为 `word` 的一项各在第几项。玩家可以调换各项的位置。
pub(super) fn menu_item(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
    word: &str,
) -> Result<(Option<usize>, Option<usize>), WorkflowFailure> {
    let patch = Patch::new(frame, [300, 80, 680, 200])?;
    let (mut at, mut found) = (None, None);
    for item in 0..2 * COLUMNS {
        let (x, row) = (318 + 214 * (item % COLUMNS) as u32, item / COLUMNS);
        // 各项底色不同，选中时都变得发白。
        let [r, g, b, _] = patch.at(x, [92, 270][row]);
        if r.min(g).min(b) > 137 {
            at = Some(item);
        }
        if found.is_none()
            && read_line(frame, ocr, [x - 80, [222, 400][row], 160, 36])?.contains(word)
        {
            found = Some(item);
        }
    }
    Ok((at, found))
}

/// 从第 `at` 项移到第 `to` 项的下一个方向键，已经到了则为 `None`。
pub(super) fn toward(at: usize, to: usize) -> Option<Key> {
    if at == to {
        None
    } else if at / COLUMNS != to / COLUMNS {
        Some(Key::Down)
    } else if at < to {
        Some(Key::Right)
    } else {
        Some(Key::Left)
    }
}

/// 归类一帧，区域按 1280×720 标定。
pub(super) fn recognize_sight(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
) -> Result<Sight, WorkflowFailure> {
    let line = |area| read_line(frame, ocr, area);
    let ball = line([830, 470, 190, 44])?;
    if ball.contains('球') && line([930, 640, 140, 50])?.contains("使用") {
        return Ok(Sight::Ball(ball));
    }
    Ok(match recognize(frame, ocr)? {
        Scene::Menu { .. } => {
            let (at, party) = menu_item(frame, ocr, "宝可梦")?;
            Sight::Menu { at, party }
        }
        Scene::Party { menu } => {
            let patch = Patch::new(frame, [280, 60, 40, 540])?;
            let row = |row: u32| patch.at(300, 86 + 98 * row);
            // 空格是灰蓝色。刚捉到的一只没有受伤，总是蓝底，选中时变亮。
            let last = (0..6).rev().map(row).find(|&[r, g, b, _]| {
                r.abs_diff(144) > 12 || g.abs_diff(186) > 12 || b.abs_diff(202) > 12
            });
            Sight::Party {
                last: last.is_some_and(|[_, g, b, _]| g >= 184 && b >= 225),
                menu,
            }
        }
        Scene::Summary { .. } => Sight::Summary(line([280, 140, 200, 36])?),
        scene => Sight::Other(scene),
    })
}

/// 决定要不要按键：画面与上次按键前不同就可以按，没有变化则等满 `retry` 毫秒再补按。
#[derive(Default)]
struct Pace(Option<(Sight, u64)>);

impl Pace {
    fn press(
        &mut self,
        console: &mut impl Arena,
        sight: &Sight,
        (key, retry): (Key, u64),
    ) -> Result<(), WorkflowFailure> {
        let due = self.0.as_ref().is_none_or(|(before, at)| {
            before != sight || console.now_ms().saturating_sub(*at) >= retry
        });
        if due {
            console.press(key)?;
            self.0 = Some((sight.clone(), console.now_ms()));
        }
        Ok(())
    }
}

/// SPEC-42：用大师球捉住面前的宝可梦，停在它的训练家笔记。`species` 为它的简体中文名。
/// 返回 `false` 表示这一轮不能反查，已提醒玩家。
pub(super) fn run(console: &mut impl Arena, species: &str) -> Result<bool, WorkflowFailure> {
    Ok(throw(console)? && open_notes(console, species)?)
}

/// 扔出大师球并关掉之后的提示，直到能打开菜单。返回 `true` 时菜单开着。
fn throw(console: &mut impl Arena) -> Result<bool, WorkflowFailure> {
    console.say("用大师球捕捉".into());
    let start = console.now_ms();
    let mut pace = Pace::default();
    let (mut last, mut moved_at) = (None, start);
    let mut thrown = false;
    // 最先看到的球和换过几次球，用来判断有没有翻完一圈。
    let (mut first, mut shown, mut turns) = (None::<String>, String::new(), 0);
    // 上次看到文字、试开菜单、关掉认不出的页面的时刻。
    let (mut words_at, mut tried_at, mut closed_at) = (start, None, None);
    loop {
        let sight = console.sight()?;
        let now = console.now_ms();
        let steady = last.as_ref() == Some(&sight);
        if !steady {
            moved_at = now;
        }
        match &sight {
            Sight::Ball(name) => {
                thrown = false;
                // 连续两次读到同一个名字才算数，翻页途中的字不可靠。只有大师球的名字里有“大”。
                if steady && name.contains('大') {
                    pace.press(console, &sight, (Key::A, RETRY_MS))?;
                    thrown = true;
                    words_at = console.now_ms();
                } else if steady {
                    if *name != shown {
                        turns += u32::from(!shown.is_empty());
                        shown.clone_from(name);
                    }
                    let full = first.get_or_insert_with(|| name.clone()) == name && turns > 1;
                    if full || now.saturating_sub(moved_at) > 6 * MOVE_RETRY_MS {
                        console.caution("战斗中找不到大师球，本轮不反查".into());
                        return Ok(false);
                    }
                    pace.press(console, &sight, (Key::Right, MOVE_RETRY_MS))?;
                }
            }
            // SPEC-42：看见战斗菜单才打开精灵球，不按固定时间。
            Sight::Other(Scene::Battle { moves: false }) => {
                pace.press(console, &sight, (Key::X, RETRY_MS))?;
            }
            Sight::Other(Scene::Battle { moves: true }) => {
                pace.press(console, &sight, (Key::B, RETRY_MS))?;
            }
            Sight::Menu { .. } if thrown => return Ok(true),
            Sight::Other(Scene::Dialog { text, .. })
                if thrown && (text.contains("盒子") || text.contains("发送到")) =>
            {
                console.caution(
                    "队伍已满，捉到的宝可梦进了盒子，本轮不反查。请在存档里空出一个位置".into(),
                );
                return Ok(false);
            }
            // 没有文字多半是在换页或放动画，等够了才动手。
            Sight::Other(Scene::Other) if thrown => {
                let since = |at: Option<u64>| at.map_or(u64::MAX, |at| now.saturating_sub(at));
                if now.saturating_sub(words_at) < WORDLESS_MS || since(tried_at) < OPENING_MS {
                    // 继续等。
                } else if since(tried_at) >= 2 * OPENING_MS {
                    // 过场动画里按 X 没有反应，能打开菜单就说明已经可以走动。
                    console.press(Key::X)?;
                    tried_at = Some(console.now_ms());
                } else if since(closed_at) >= MOVE_RETRY_MS {
                    // 图鉴登记等页面认不出来，按 B 关掉。隔开按，免得把后面的提示一起关掉。
                    console.press(Key::B)?;
                    closed_at = Some(console.now_ms());
                }
            }
            // 捉到之后的提示一律按 B：取名选“否”，其余翻页。
            Sight::Other(_) if thrown => {
                words_at = now;
                // 同一页不连按，否则会把下一页也关掉，看不到宝可梦去了哪里。
                pace.press(console, &sight, (Key::B, MOVE_RETRY_MS))?;
            }
            _ => {}
        }
        let now = console.now_ms();
        if now.saturating_sub(moved_at) > STUCK_MS || now.saturating_sub(start) > CATCH_MS {
            return Err(halt(if thrown {
                "捉到之后一直没有回到可以走动的画面"
            } else {
                "等不到战斗菜单，或打不开精灵球列表"
            }));
        }
        last = Some(sight);
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 从已经打开的菜单进入，看队伍最后一只的训练家笔记。
fn open_notes(console: &mut impl Arena, species: &str) -> Result<bool, WorkflowFailure> {
    console.say("查看训练家笔记".into());
    let mut pace = Pace::default();
    let (mut last, mut moved_at) = (None, console.now_ms());
    loop {
        // 识别可能很慢，按取画面之前的时刻算停留了多久。
        let seen_at = console.now_ms();
        let sight = console.sight()?;
        let steady = last.as_ref() == Some(&sight);
        if !steady {
            moved_at = console.now_ms();
        }
        let settled = steady && seen_at.saturating_sub(moved_at) >= FADED_MS;
        match &sight {
            Sight::Menu {
                at: Some(at),
                party: Some(party),
            } => {
                let next =
                    toward(*at, *party).map_or((Key::A, RETRY_MS), |key| (key, MOVE_RETRY_MS));
                pace.press(console, &sight, next)?;
            }
            Sight::Party { .. } if !settled => {}
            // 刚捉到的排在最后，从第一只往上翻就到。
            Sight::Party {
                last: false,
                menu: false,
            } => {
                pace.press(console, &sight, (Key::Up, MOVE_RETRY_MS))?;
            }
            Sight::Party { last: true, .. } => pace.press(console, &sight, (Key::A, RETRY_MS))?,
            Sight::Party { menu: true, .. } => pace.press(console, &sight, (Key::B, RETRY_MS))?,
            // SPEC-42：看错宝可梦会算出错误的 delay，种类对得上才翻页。
            Sight::Summary(name) if settled && !name.is_empty() => {
                if !alike(name, species) {
                    console.caution(format!(
                        "队伍最后一只是「{name}」，不是刚捉到的{species}，本轮不反查"
                    ));
                    return Ok(false);
                }
                pace.press(console, &sight, (Key::Right, MOVE_RETRY_MS))?;
            }
            Sight::Other(Scene::Notes) => return Ok(true),
            _ => {}
        }
        if console.now_ms().saturating_sub(moved_at) > STUCK_MS {
            return Err(halt("打不开刚捉到的宝可梦的训练家笔记"));
        }
        last = Some(sight);
        console.wait_ms(SETTLE_MS)?;
    }
}

#[cfg(test)]
#[path = "catch_tests.rs"]
mod tests;
