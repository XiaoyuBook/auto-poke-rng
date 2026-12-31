//! 翻图鉴过帧：打开图鉴，按需要的帧数翻若干遍，再用钓竿回到可以测种的对话。

use super::*;

/// 翻完一遍全国图鉴、神奥图鉴和翻一页各推进多少帧。参考主机实测约 7000～7400、2550 和 195，
/// 取偏大的数，宁可少翻，翻过头会错过目标。
const NATIONAL: u64 = 7_500;
const SINNOH: u64 = 2_600;
const PAGE: u64 = 200;
/// 每段只翻到目标的这个比例，差额由下一段补上。同一台主机上每遍也会相差约 5%。
const SHARE: f64 = 0.92;
/// 留给退出图鉴、使用钓竿和校正的帧数。
const RESERVE: u64 = 300;
/// 同一次打开的图鉴最多翻几遍。越翻越慢，重开后恢复。
const REOPEN: u32 = 50;
/// 滚动条多久不动就重推一次摇杆，单位毫秒。
const STALLED_MS: u64 = 3_000;
/// 翻页动画所需的时间，单位毫秒。
const PAGE_MS: u64 = 300;
/// 进出图鉴时画面会全黑，多久以后才当作按键没有生效，单位毫秒。
const ENTER_MS: u64 = 10_000;
/// 画面多久不变才认定可以走动，单位毫秒。
const CALM_MS: u64 = 1_000;

/// 图鉴列表页的滚动条。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bar {
    /// 正在看全国图鉴，否则为神奥图鉴。
    pub national: bool,
    /// 滑块底边的纵坐标，按 1280×720。
    pub at: u32,
}

impl Bar {
    /// 光标在最后一只上。
    fn end(self) -> bool {
        self.at >= 664
    }
}

/// 过帧途中看到的画面。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Page {
    /// X 菜单，附光标和“图鉴”各在第几项。
    Menu {
        at: Option<usize>,
        dex: Option<usize>,
    },
    Dex(Bar),
    Dialog,
    Other,
}

/// 摇杆的状态，翻页期间不松开。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lean {
    Off,
    /// 左右摇杆都推向右，比只用一边快。
    Right,
    /// 推着摇杆按一下“下”，从末尾回到开头。
    Wrap,
}

/// 能翻图鉴的主机。
pub(super) trait Reader: park::Stage {
    fn page(&mut self) -> Result<Page, WorkflowFailure>;
    /// 只看滚动条，不做文字识别。不在图鉴列表页时为 `None`。
    fn bar(&mut self) -> Result<Option<Bar>, WorkflowFailure>;
    fn lean(&mut self, lean: Lean) -> Result<(), WorkflowFailure>;
}

/// 从滚动条认出图鉴列表页，区域按 1280×720 标定。
pub(super) fn recognize_bar(frame: &RawFrame) -> Result<Option<Bar>, WorkflowFailure> {
    let track = Patch::new(frame, [1240, 90, 22, 590])?;
    // 滑槽左侧是列表后面的蓝底。
    let [r, g, b, _] = track.at(1246, 300);
    if b < 140 || r > 130 || b < r.saturating_add(60) || b < g.saturating_add(40) {
        return Ok(None);
    }
    // 滑槽里只有滑块是红的，其余是深色刻度。两者交界处各有几行过渡色。
    let odd = (104..660)
        .filter(|&y| {
            let [r, g, b, _] = track.at(1255, y);
            r > 110 && (g > 130 || b > 130)
        })
        .count();
    if odd > 8 {
        return Ok(None);
    }
    let red = |y: &u32| {
        let [r, g, b, _] = track.at(1255, *y);
        r > 170 && g < 130 && b < 130
    };
    let mut rows = (96..674).filter(red);
    let Some(top) = rows.next() else {
        return Ok(None);
    };
    let bottom = rows.next_back().unwrap_or(top);
    // 条目越少滑块越长：全国图鉴约 20，神奥图鉴约 40。
    if bottom - top < 8 {
        return Ok(None);
    }
    // 顶栏全国图鉴为黄色，神奥图鉴为蓝色。
    let [r, _, b, _] = Patch::new(frame, [436, 21, 8, 8])?.at(440, 25);
    Ok(Some(Bar {
        national: r > b,
        at: bottom,
    }))
}

pub(super) fn recognize_page(
    frame: &RawFrame,
    ocr: &dyn OcrEngine,
) -> Result<Page, WorkflowFailure> {
    if let Some(bar) = recognize_bar(frame)? {
        return Ok(Page::Dex(bar));
    }
    Ok(match recognize(frame, ocr)? {
        Scene::Menu { .. } => {
            let (at, dex) = catch::menu_item(frame, ocr, "图鉴")?;
            Page::Menu { at, dex }
        }
        Scene::Dialog { .. } => Page::Dialog,
        _ => Page::Other,
    })
}

/// 一段过帧要翻多少。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    national: u32,
    sinnoh: u32,
    pages: u32,
}

impl Plan {
    /// 按“先粗后细”凑出不超过 `frames` 减去预留的量。
    fn new(frames: u64, scale: f64, national: bool) -> Self {
        let mut left = frames.saturating_sub(RESERVE) as f64 * SHARE;
        let mut take = |unit: u64, scale: f64| {
            let unit = unit as f64 * scale;
            let count = (left / unit).floor();
            left -= count * unit;
            count as u32
        };
        // 比例主要来自全国图鉴，比估计慢时不能据此多翻神奥图鉴和单页。
        let fine = scale.max(1.0);
        Self {
            national: if national { take(NATIONAL, scale) } else { 0 },
            sinnoh: take(SINNOH, fine),
            pages: take(PAGE, fine),
        }
    }

    /// 按估计值合计的帧数。
    fn frames(self) -> u64 {
        u64::from(self.national) * NATIONAL
            + u64::from(self.sinnoh) * SINNOH
            + u64::from(self.pages) * PAGE
    }
}

/// SPEC-43：推进 `frames` 帧够不够翻一页。不够时应原地等待。
pub(crate) fn worthwhile(frames: u64, scale: f64) -> bool {
    Plan::new(frames, scale, false).frames() > 0
}

/// SPEC-43：翻图鉴推进约 `frames` 帧，停在使用钓竿后的对话。开始前须已退出放大。
/// `scale` 为实测推进量与估计值之比。返回本段按估计值合计的帧数，未乘比例。
pub(super) fn flip(
    console: &mut impl Reader,
    rod: Key,
    frames: u64,
    scale: f64,
) -> Result<u64, WorkflowFailure> {
    open(console)?;
    // 用得上全国图鉴才切换，存档可能还没有它。
    let national = Plan::new(frames, scale, true).national > 0 && select(console, true)?;
    let plan = Plan::new(frames, scale, national);
    console.say(format!(
        "翻图鉴：全国 {} 遍，神奥 {} 遍，另翻 {} 页",
        plan.national, plan.sinnoh, plan.pages
    ));
    let mut turned = 0;
    sweep(console, true, plan.national, &mut turned)?;
    if plan.sinnoh > 0 {
        select(console, false)?;
        sweep(console, false, plan.sinnoh, &mut turned)?;
    }
    if plan.pages > 0 {
        // 从第一只开始，先向右再向左，不会翻出两头。
        leave_end(console, Key::Down)?;
        for page in 0..plan.pages {
            let right = page < plan.pages.div_ceil(2);
            console.press(if right { Key::Right } else { Key::Left })?;
            console.wait_ms(PAGE_MS)?;
        }
    }
    close(console)?;
    park::face_camera(console, rod, park::Step::Entered)?;
    Ok(plan.frames())
}

/// 同一画面不连按：画面变了就可以按，没有变化则等满 `retry` 毫秒再补按。
#[derive(Default)]
struct Pace(Option<(Page, u64)>);

impl Pace {
    fn press(
        &mut self,
        console: &mut impl Reader,
        page: &Page,
        (key, retry): (Key, u64),
    ) -> Result<bool, WorkflowFailure> {
        let due = self.0.as_ref().is_none_or(|(before, at)| {
            before != page || console.now_ms().saturating_sub(*at) >= retry
        });
        if due {
            console.press(key)?;
            self.0 = Some((page.clone(), console.now_ms()));
        }
        Ok(due)
    }
}

/// 看画面并记录停留了多久，超过期限停机。
struct Watch {
    last: Option<Page>,
    moved_at: u64,
}

impl Watch {
    fn new(console: &impl Reader) -> Self {
        Self {
            last: None,
            moved_at: console.now_ms(),
        }
    }

    /// 返回画面和它已经保持的毫秒数。识别可能很慢，按取画面之前的时刻算。
    fn look(
        &mut self,
        console: &mut impl Reader,
        what: &str,
    ) -> Result<(Page, u64), WorkflowFailure> {
        let seen_at = console.now_ms();
        let page = console.page()?;
        if self.last.as_ref() != Some(&page) {
            self.last = Some(page.clone());
            self.moved_at = console.now_ms();
        }
        if console.now_ms().saturating_sub(self.moved_at) > STUCK_MS {
            return Err(halt(what));
        }
        Ok((page, seen_at.saturating_sub(self.moved_at)))
    }
}

/// 从测种的对话或可以走动的画面进入图鉴。
fn open(console: &mut impl Reader) -> Result<(), WorkflowFailure> {
    let (mut watch, mut pace) = (Watch::new(console), Pace::default());
    let mut entered_at = None::<u64>;
    loop {
        let (page, still) = watch.look(console, "打不开图鉴")?;
        match &page {
            Page::Dex(_) => return Ok(()),
            // 石台前没有对话时按 A 会放上石板，因此一律用 B 关闭。
            Page::Dialog => {
                pace.press(console, &page, (Key::B, MOVE_RETRY_MS))?;
            }
            Page::Menu {
                at: Some(at),
                dex: Some(dex),
            } => match catch::toward(*at, *dex) {
                Some(key) => {
                    pace.press(console, &page, (key, MOVE_RETRY_MS))?;
                }
                None => {
                    if pace.press(console, &page, (Key::A, RETRY_MS))? {
                        entered_at = Some(console.now_ms());
                    }
                }
            },
            // 进入图鉴时先黑屏，此时按 X 会打开别的页面。
            Page::Other
                if still >= CALM_MS
                    && entered_at
                        .is_none_or(|at| console.now_ms().saturating_sub(at) >= ENTER_MS) =>
            {
                pace.press(console, &page, (Key::X, RETRY_MS))?;
            }
            _ => {}
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 从图鉴退回可以走动的画面。
fn close(console: &mut impl Reader) -> Result<(), WorkflowFailure> {
    let (mut watch, mut pace) = (Watch::new(console), Pace::default());
    let mut left_menu = false;
    loop {
        let (page, still) = watch.look(console, "关不掉图鉴或菜单")?;
        match &page {
            // SPEC-43：退出图鉴的黑屏也认不出来，关过菜单才算数。菜单或图鉴还开着时按 ＋ 另有用途。
            Page::Other if left_menu && still >= CALM_MS => return Ok(()),
            Page::Other => {}
            _ => {
                if pace.press(console, &page, (Key::B, RETRY_MS))? {
                    left_menu = matches!(page, Page::Menu { .. });
                }
            }
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 换到全国或神奥图鉴。没有全国图鉴的存档换不过去，返回 `false`。
fn select(console: &mut impl Reader, national: bool) -> Result<bool, WorkflowFailure> {
    let start = console.now_ms();
    let (mut tries, mut pressed_at) = (0, None::<u64>);
    loop {
        if let Some(bar) = console.bar()? {
            if bar.national == national {
                return Ok(true);
            }
            if pressed_at.is_none_or(|at| console.now_ms().saturating_sub(at) >= RETRY_MS) {
                // 神奥图鉴人人都有，换不过去只可能是按键没有生效。
                if national && tries == 3 {
                    return Ok(false);
                }
                console.press(Key::R)?;
                pressed_at = Some(console.now_ms());
                tries += 1;
            }
        }
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt("切换不了图鉴"));
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 从头到尾翻 `passes` 遍。`turned` 为这次打开图鉴以来翻过的遍数。
fn sweep(
    console: &mut impl Reader,
    national: bool,
    passes: u32,
    turned: &mut u32,
) -> Result<(), WorkflowFailure> {
    for _ in 0..passes {
        if *turned >= REOPEN {
            // SPEC-43：同一次打开的图鉴越翻越慢，隔一阵重开。
            console.lean(Lean::Off)?;
            back_to_menu(console)?;
            open(console)?;
            select(console, national)?;
            *turned = 0;
        }
        console.lean(Lean::Right)?;
        wrap(console)?;
        run_to_end(console)?;
        *turned += 1;
    }
    console.lean(Lean::Off)
}

fn back_to_menu(console: &mut impl Reader) -> Result<(), WorkflowFailure> {
    let (mut watch, mut pace) = (Watch::new(console), Pace::default());
    loop {
        let (page, _) = watch.look(console, "关不掉图鉴")?;
        match page {
            Page::Menu { .. } => return Ok(()),
            Page::Dex(_) => {
                pace.press(console, &page, (Key::B, RETRY_MS))?;
            }
            _ => {}
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 推着摇杆从末尾回到开头。不在末尾则什么都不做。
fn wrap(console: &mut impl Reader) -> Result<(), WorkflowFailure> {
    off_the_end(console, |console| console.lean(Lean::Wrap))
}

/// 松着摇杆从末尾回到开头。
fn leave_end(console: &mut impl Reader, key: Key) -> Result<(), WorkflowFailure> {
    off_the_end(console, |console| console.press(key))
}

fn off_the_end<C: Reader>(
    console: &mut C,
    mut act: impl FnMut(&mut C) -> Result<(), WorkflowFailure>,
) -> Result<(), WorkflowFailure> {
    let start = console.now_ms();
    let mut acted_at = None::<u64>;
    loop {
        if let Some(bar) = console.bar()? {
            if !bar.end() {
                return Ok(());
            }
            if acted_at.is_none_or(|at| console.now_ms().saturating_sub(at) >= PAGE_MS * 2) {
                act(console)?;
                acted_at = Some(console.now_ms());
            }
        }
        if console.now_ms().saturating_sub(start) > STUCK_MS {
            return Err(halt("图鉴翻到末尾后回不到开头"));
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

/// 推着摇杆等到翻到末尾。
fn run_to_end(console: &mut impl Reader) -> Result<(), WorkflowFailure> {
    let (mut last, mut moved_at) = (None, console.now_ms());
    let mut pushed_at = moved_at;
    loop {
        let bar = console.bar()?;
        // SPEC-43：看见到底才算一遍。翻完一遍要多久因主机而异。
        if bar.is_some_and(Bar::end) {
            return Ok(());
        }
        let now = console.now_ms();
        if bar.is_some() && bar != last {
            (last, moved_at) = (bar, now);
        }
        if now.saturating_sub(moved_at) > STUCK_MS {
            return Err(halt("图鉴没有翻动"));
        }
        if now.saturating_sub(moved_at.max(pushed_at)) >= STALLED_MS {
            console.lean(Lean::Off)?;
            console.wait_ms(GAP_MS)?;
            console.lean(Lean::Right)?;
            pushed_at = console.now_ms();
        }
        console.wait_ms(SETTLE_MS)?;
    }
}

#[cfg(test)]
#[path = "dex_tests.rs"]
mod tests;
