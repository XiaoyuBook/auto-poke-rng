//! 各路线共用的步骤：按键与观察、进档与封面、看电视、菜单、判闪抓捕和读能力。
use super::{
    Battle, Event, Flow, Header, Key, Kind, Lag, Listening, Mode, PartySlot, Port, Startup, Tv,
    routes::{Encounter, Ending, NO_BITE},
    unread::Notes,
};
use crate::{
    console,
    grass::{Capture, Measurement, Timing, Waits},
    initialization::{LEARN_MARGIN_MS, Loading, Screen},
    map_reference::{LearnOutcome, MapReference, MenuCheck},
    sound::{SoundOutcome, WindowEvaluation},
};
use frlg_rng::data;
use serde_json::json;
use std::{cell::RefCell, time::Duration};

pub(super) const fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// 一场战斗的结局。一方倒下、认不出结果等其他情况都以错误停机。
pub(super) enum Fight {
    /// 物种，以及触发到认出名称的毫秒数。
    Caught(u16, u64),
    /// 判出闪光，已保留现场。
    Shiny,
    /// 对方逃跑，只有游走目标会返回。
    Fled,
    /// 已排除闪光，但没抓到或逃跑，只有狩猎地带会返回，附原因。
    Missed(&'static str),
}

/// 按键被吞时数出来的球数不准，菜单行又因园内园外而异，选错行会打开背包并用掉道具。
/// 所以球可能用完时，只有认到触发点的地图才继续，否则停机。
const MAYBE_OUT: &str = "球可能已用完，不能确定是否还在园内，已保留当前画面";

/// 在触发点学参照时，等画面站定的毫秒数。
const LEARN_MS: u64 = 10_000;

/// 名字认出来之后再听这么久才让自己的宝可梦出场。附录 B.2：闪光音效约在认出名字后 0.4 秒开始，
/// 长 0.77 秒；在自己的宝可梦出场之前听完，也不会把它的闪光当成对方的（附录 B.6）。
const LISTEN_MS: u64 = 2200;

const UNCONFIRMED: &str = "重开前未能重新确认本次捕获的能力页，已保留现场";

// 两个时刻相差的整毫秒，先后颠倒时为 0。
fn between(from: Duration, to: Duration) -> i32 {
    to.saturating_sub(from).as_millis() as i32
}

/// 读一次刚得到的个体的结果。读到 `Read` 或 `Unread` 时，信息页都已确认没有出闪标志。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    /// 信息页有出闪标志，已保留现场。
    Shiny,
    Read(Capture),
    /// 物种和信息页读数齐全，六项能力没读出来。只在连续校准中、目标在战斗里判过闪时返回。
    Unread(u16, Header),
}

/// 反查结束时画面停在哪里，决定重开前怎样回到可核对的页面。
#[derive(Clone, Copy, Debug)]
pub(super) enum Standing {
    /// 喂糖后判出闪光，已保留现场，不能重开。
    Shiny,
    /// 能力页，显示这组读数。
    Stats(Capture),
    /// 背包的道具页，没有糖可喂。最后一次读数是这一组。
    Bag(Capture),
    /// 六项能力没读出来，信息页读数是这一组。
    Unread(u16, Header),
}

impl Capture {
    pub(super) fn header(&self) -> Header {
        Header {
            nature: self.nature,
            level: self.level,
            gender: self.gender,
        }
    }
}

enum Hold {
    /// 从写出确认起保持的毫秒数。
    Pulse(u64),
    /// 松开的绝对时刻。
    Until(Duration),
}

// FRLG-01：沿用 2.0 的 HOME_BUFFER 间隔。首次命中后跨测量、正式和复测轮
// 沿用同一设备的间隔，连续三次明确落在普通退出时才解除锁定。计数从零开始。
fn buffer_delay(locked: Option<u64>, misses: u64) -> Option<u64> {
    if misses >= 20 {
        return None;
    }
    let steps = if locked.is_some() {
        misses.saturating_sub(2)
    } else {
        misses
    };
    locked
        .unwrap_or(1200)
        .checked_sub(steps * 50)
        .filter(|&ms| (100..=3000).contains(&ms))
}

impl Flow<'_> {
    pub(super) fn say(&mut self, text: impl AsRef<str>) {
        self.port.log(Event::State(text.as_ref()));
    }

    pub(super) fn wait(&mut self, value: u64) -> Result<(), String> {
        self.port.wait_until(self.port.now() + ms(value))
    }

    // SPEC-LOCK：按下后等待被打断也要发归中。归中失败优先上报，不能被正常的停止覆盖。
    fn hold(&mut self, key: Key, hold: Hold) -> Result<(), String> {
        self.port.check()?;
        if let Err(reason) = self.port.down(key) {
            // 写入报错时这一键可能已经生效，同样要归中。
            self.port.neutral()?;
            return Err(reason);
        }
        // H27：串口确认之前的排队时间不能挤掉短按的有效脉宽。肩键等绝对
        // 时刻则保留整段时钟，避免把写入耗时累积到正式 Seed 与推帧上。
        let until = match hold {
            Hold::Pulse(value) => self.port.now() + ms(value),
            Hold::Until(at) => at,
        };
        let waited = self.port.wait_until(until);
        self.port.neutral()?;
        waited
    }

    /// 短按一下，松开后再等 `after_ms` 毫秒。HOME 按 100 ms，其余 50 ms。
    pub fn tap(&mut self, key: Key, after_ms: u64) -> Result<(), String> {
        self.hold(key, Hold::Pulse(if key == Key::Home { 100 } else { 50 }))?;
        self.wait(after_ms)
    }

    /// 在 `budget_ms` 毫秒内等到同一个识别结果持续 100 ms，返回结果和稳定区间首帧的采集毫秒。
    /// `name` 非空时按需保存确认所用的那一帧。
    ///
    /// AUT.3：只统计调用后到达的不同帧。识别在截止时刻之后完成的结果必须丢弃。
    /// FR-81：返回的是采集时刻，识图与保存图片的耗时不计入遭遇延迟。
    pub fn observe<T: Eq + Copy>(
        &mut self,
        name: &str,
        budget_ms: u64,
        read: impl Fn(&dyn Port) -> Result<Option<T>, String>,
    ) -> Result<Option<(T, u64)>, String> {
        self.observe_judging(name, budget_ms, |_| false, read)
    }

    // 同 `observe`，`shiny` 说明哪种识别结果是闪光。
    // SPEC-FRLG：截图在认定之后才存。认定的是闪光时，存不下来只警告，不能丢掉这个结论。
    fn observe_judging<T: Eq + Copy>(
        &mut self,
        name: &str,
        budget_ms: u64,
        shiny: impl Fn(&T) -> bool,
        read: impl Fn(&dyn Port) -> Result<Option<T>, String>,
    ) -> Result<Option<(T, u64)>, String> {
        let deadline = self.port.now() + ms(budget_ms);
        let mut frame = self.port.floor()?;
        let mut previous = None;
        let mut since = 0;
        loop {
            let Some(next) = self.port.next_frame(frame, deadline)? else {
                return Ok(None);
            };
            frame = next;
            let result = read(&*self.port);
            self.port.log(Event::Seen {
                stage: name,
                frame,
                matched: matches!(result, Ok(Some(_))),
            });
            let current = result?;
            self.port.check()?;
            if self.port.now() >= deadline {
                return Ok(None);
            }
            if current != previous {
                since = frame.captured_ms;
                previous = current;
            } else if let Some(value) = current
                && frame.captured_ms - since >= 100
            {
                // SPEC-FRLG：反查时已经离开读数步骤，保留授权本轮反查的原帧。
                if !name.is_empty()
                    && (self.job.debug || name.starts_with("stats"))
                    && let Err(reason) = self.port.save_frame(name)
                {
                    if !shiny(&value) {
                        return Err(reason);
                    }
                    self.port
                        .log(Event::Warning(&format!("截图没有保存，{reason}")));
                }
                return Ok(Some((value, since)));
            }
        }
    }

    pub(super) fn see<T: Eq + Copy>(
        &mut self,
        name: &str,
        budget_ms: u64,
        read: impl Fn(&dyn Port) -> Result<Option<T>, String>,
    ) -> Result<Option<T>, String> {
        Ok(self.observe(name, budget_ms, read)?.map(|(value, _)| value))
    }

    fn see_map(&mut self, map: &MapReference, budget_ms: u64) -> Result<Option<()>, String> {
        self.see("", budget_ms, |port| {
            Ok(map.is_map(&port.luma()?).then_some(()))
        })
    }

    /// 走路的路线在到达触发点后调用。第 0 轮重新学一张参照，之后抓完返回时与它比对。
    /// 正式轮不按键也不等待。第 0 轮学习的用时从固定耗时里扣除，两边的触发时刻才一致。
    pub fn learn_spot(&mut self) -> Result<(), String> {
        if self.round > 0 {
            return Ok(());
        }
        let started = self.port.now();
        let outcome = self.learn()?;
        self.say(format!("触发点：{outcome}"));
        self.spot = Some(outcome);
        self.learning += self.port.now().saturating_sub(started);
        Ok(())
    }

    // 站定满 1 秒、按 X 看到菜单、按 B 后画面不变，三项都满足才采用。
    // 学不到不是错误：之后按 X 仍会核对菜单，按键被吞照常超时停机。
    fn learn(&mut self) -> Result<LearnOutcome, String> {
        let deadline = self.port.now() + ms(LEARN_MS);
        let mut frame = self.port.floor()?;
        let mut loading = Loading::default();
        let candidate = loop {
            let Some(next) = self.port.next_frame(frame, deadline)? else {
                return Ok(loading.tracker.into_fallback());
            };
            frame = next;
            let luma = self.port.luma()?;
            self.port.check()?;
            // 换区的黑屏不算站定，地名牌期间按 X 可能被吞，都由 Loading 排除。
            let last = ms(frame.captured_ms + LEARN_MARGIN_MS) >= deadline;
            if let Some(map) = loading.push(frame.captured_ms, luma, last)? {
                break map;
            }
        };
        self.tap(Key::X, 0)?;
        let menu = self.see("", 2000, |port| {
            Ok(matches!(port.screen()?.in_flow(), Screen::Menu(_)).then_some(()))
        })?;
        if menu.is_none() {
            return Ok(candidate.confirm_menu_roundtrip(MenuCheck::MenuDidNotOpen));
        }
        self.tap(Key::B, 0)?;
        self.see("", 4000, |port| {
            Ok(candidate
                .grid()
                .compare(&port.luma()?)
                .is_map()
                .then_some(()))
        })?;
        // 等到相符或超时，最后看到的那一帧都是关闭菜单后的画面，由核验决定是否采用。
        let after_close = self.port.luma()?;
        self.wait(500)?;
        Ok(candidate.confirm_menu_roundtrip(MenuCheck::Closed { after_close }))
    }

    // 每一键之后先确认光标，再按下一键。识别和 `after_ms` 固定等待共用同一段时间，
    // 正常识图开销不叠加到推帧上：触发键之前每多花 8 ms，落点就晚 1 帧。
    pub(super) fn menu_key(
        &mut self,
        key: Key,
        after_ms: u64,
        expected: u8,
        accepts: impl Fn(u8) -> bool,
    ) -> Result<u8, String> {
        self.tap(key, 0)?;
        let due = self.port.now() + ms(after_ms);
        let row = self
            .see("", 2000, |port| {
                Ok(match port.screen()?.in_flow() {
                    Screen::Menu(row) if accepts(row) => Some(row),
                    _ => None,
                })
            })?
            .ok_or_else(|| format!("菜单光标未到第 {} 行", expected + 1))?;
        self.port.wait_until(due)?;
        self.owed += self.port.now().saturating_sub(due);
        Ok(row)
    }

    /// 按 X 打开主菜单，返回光标实际所在行。`usual` 是游戏通常记住的行，只用于说明。
    pub(super) fn open_menu(&mut self, usual: u8) -> Result<u8, String> {
        let row = self.menu_key(Key::X, 500, usual, |_| true)?;
        if row != usual {
            self.say(format!(
                "菜单光标在第 {} 行，不在通常的第 {} 行",
                row + 1,
                usual + 1
            ));
        }
        Ok(row)
    }

    /// 主菜单里 POKéMON 在哪一行，从 0 起，见 [`Kind::party_row`]。
    pub(super) fn party_row(&self) -> u8 {
        self.job.plan.route().kind.party_row()
    }

    /// 主菜单里 BAG 在哪一行，从 0 起。
    pub(super) fn bag_row(&self) -> u8 {
        self.party_row() + 1
    }

    /// 打开主菜单并把光标移到 `target` 行，行号从 0 起。
    pub(super) fn select_menu(&mut self, usual: u8, target: u8) -> Result<(), String> {
        let row = self.open_menu(usual)?;
        self.move_menu(row, target)
    }

    /// 菜单已打开且光标在 `row` 行，逐行移到 `target` 行，每行都确认到位。
    /// 途中只按方向键，经过 SAVE 也不会误确认。
    pub(super) fn move_menu(&mut self, mut row: u8, target: u8) -> Result<(), String> {
        while row != target {
            let (key, next) = if row < target {
                (Key::Down, row + 1)
            } else {
                (Key::Up, row - 1)
            };
            row = self.menu_key(key, 500, next, |seen| seen == next)?;
        }
        Ok(())
    }

    // FR-82：按下、松开相对开场 A 松开计毫秒，观测与固定时刻必须可以区分。
    fn record_shoulder(&mut self, (key, observed, down, up): (Key, bool, i32, i32)) {
        if !observed {
            self.port.log(Event::Warning(&format!(
                "未确认版权页暗转，按固定时刻触发 {key}，按下 {down} ms，松开 {up} ms"
            )));
        }
        self.shoulder =
            Some(json!({"key":key.to_string(), "observed":observed, "downMs":down, "upMs":up}));
    }

    // H12 / H16：肩键由版权页退场触发，晚到时间从保持段扣除。
    // 第 0 轮只测命令开销和固定段，正式轮保留目标表的封面时刻。
    fn cover(&mut self, measure: bool, request: i32) -> Result<(i32, Duration), String> {
        let plan = &self.job.plan;
        let timing = console::shoulder(plan.console());
        if request <= 0 || (plan.shoulder.is_some() && request < timing.release_ms) {
            return Err("校正后的启动时限不足".into());
        }
        let started = self.port.now();
        self.tap(Key::A, 0)?;
        let origin = self.port.now();
        let deadline = origin + ms(request as u64);
        let mut edge = None;
        if let Some(key) = plan.shoulder {
            let fallback = if key == Key::R {
                timing.r_down_ms
            } else {
                timing.l_down_ms
            };
            let seen = self.port.startup(Startup::Copyright, ms(fallback - 16))?;
            if !seen {
                self.port.wait_until(origin + ms(fallback))?;
            }
            let down = between(origin, self.port.now());
            self.hold(key, Hold::Until(origin + ms(timing.release_ms as u64)))?;
            edge = Some((key, seen, down, between(origin, self.port.now())));
        }
        let mut skipped = 0;
        let remain = between(self.port.now(), deadline) as u64;
        // SPEC-FRLG：叶绿没有标题样本，测量轮也必须等满，不能借火红的标志提前跳过。
        if measure
            && remain > 100
            && plan.route().look().knows_title()
            && self.port.startup(Startup::Title, ms(remain - 100))?
        {
            skipped = between(self.port.now(), deadline);
        } else {
            self.port.wait_until(deadline)?;
        }
        let cost = between(started, self.port.now()) - (request - skipped);
        let pressed = self.port.now();
        self.hold(plan.cover, Hold::Until(pressed + ms(3000)))?;
        self.shoulder = None;
        if let Some(edge) = edge {
            self.record_shoulder(edge);
        }
        if self.job.debug {
            if let Some((key, seen, down, up)) = edge {
                self.say(format!(
                    "原生开场 {key}，暗转 {seen}，按下 {down} ms，松开 {up} ms"
                ));
            }
            self.say(format!(
                "原生封面 {}，请求 {request} ms，节省 {skipped} ms，指令开销 {cost} ms",
                plan.cover
            ));
        }
        self.port.wait_until(pressed + ms(3500))?;
        Ok((cost, pressed))
    }

    // H20：读档动画、采集和串口延迟都会影响电视可操作时刻。识图跟计划等待并行，
    // 第 0 轮里超出原固定段的时间从 F2 扣回。确认回到地图后才允许 X。
    fn television(&mut self, ticks: i32) -> Result<i32, String> {
        let route = self.job.plan.route();
        let safari = route.kind.in_safari();
        // 退出时每次按 B 之后的等待。从背包打开的要逐层退回地图，多按的几次在地图上无效。
        let exits: &[u64] = match route.tv {
            Tv::Registered { .. } => {
                self.tap(Key::Y, 0)?;
                &[1500]
            }
            Tv::Bag { .. } | Tv::Baseline { .. } => {
                self.open_tv_from_bag()?;
                if safari {
                    &[1000, 1000, 1000, 500, 500]
                } else {
                    &[1000; 6]
                }
            }
            Tv::Never => return Err("该目标不看电视".into()),
        };
        let fixed = self.port.now() + ms(1000);
        let planned = fixed + ms(ticks as u64 * 100 / 6);
        self.see("", 4000, |port| Ok(port.teachy_tv()?.then_some(())))?
            .ok_or("未确认 TEACHY TV 首屏")?;
        self.port.wait_until(planned)?;
        let variable = between(fixed, self.port.now());
        let (&settle, earlier) = exits.split_last().ok_or("没有退出电视的按键")?;
        for &after in earlier {
            self.tap(Key::B, after)?;
        }
        self.tap(Key::B, 0)?;
        let exit = self.port.now() + ms(settle);
        // SPEC-FRLG：没有参照时只等固定时间，紧接着的开菜单就是确认，钓鱼则由咬钩提示确认。
        // 两种情况用时相同。
        // 狩猎地带走到触发点才看电视，退出时与那里的参照比对，不能拿园外读档站位的参照。
        let place = if safari {
            self.spot.as_ref()
        } else {
            Some(&self.loaded)
        };
        if let Some(map) = place.and_then(LearnOutcome::map_reference).copied() {
            self.see_map(&map, 4000)?
                .ok_or("TEACHY TV 退出后未确认地图")?;
        }
        self.port.wait_until(exit)?;
        self.owed += self.port.now().saturating_sub(exit);
        Ok(variable)
    }

    // FRLG-01：只有捕捉到稳定的普通 HOME 且正处于游玩状态，才允许按提前
    // 50 ms 的策略重试。未知画面或弹窗停留原处，关闭游戏仍由初始化逐页确认。
    fn home_buffer(&mut self, from_map: bool) -> Result<(), String> {
        if !from_map {
            self.tap(Key::Home, 0)?;
        }
        // #46：两种主机的退出标志不同，只认方案所用主机的那一组。
        let console = self.job.plan.console();
        let buffered = console::system_label(console, "HOME_BUFFER正确退出_NS2");
        let wrong = console::system_label(console, "错误退出_NS2");
        let mut misses = 0;
        while let Some(delay) = buffer_delay(self.buffer_ms, misses) {
            self.port
                .launch((from_map && misses == 0).then_some(&self.loaded))?;
            self.wait(delay)?;
            self.tap(Key::Home, 0)?;
            let confirmed = self
                .see("", 6000, |port| {
                    let score = port.score(buffered)?;
                    if port.score(wrong)? >= 90 {
                        return Ok(None);
                    }
                    if score >= 95 {
                        return Ok(Some(true));
                    }
                    if score < 90 && port.screen()?.in_flow() == Screen::Playing {
                        return Ok(Some(false));
                    }
                    Ok(None)
                })?
                .ok_or("没有确认 HOME_BUFFER 或普通游玩标志，已停在系统界面")?;
            if self.job.debug {
                self.say(format!(
                    "HOME_BUFFER 等待 {delay} ms，尝试 {}，窗口命中 {confirmed}",
                    misses + 1
                ));
            }
            if confirmed {
                self.buffer_ms = Some(delay);
                return Ok(());
            }
            misses += 1;
        }
        Err("HOME_BUFFER 只有普通退出，已达尝试次数或延迟下限".into())
    }

    // 进档并走到触发点，停在触发键之前。没有给出时序的是测量轮，此后按 HOME 重开。
    pub(super) fn start(&mut self, timing: Option<Timing>) -> Result<(Measurement, i32), String> {
        let plan = &self.job.plan;
        let route = plan.route();
        let measure = timing.is_none();
        let request = timing.map_or_else(|| plan.seed_wait(0, 0), |t| t.seed_ms);
        let round = self.round;
        self.say(format!(
            "原生第 {round} 轮，模式 {}，Seed {:04X}，请求 {request} ms",
            plan.mode,
            plan.target_seed().value
        ));
        // 测量轮停在触发键之前。此时按 HOME 重开，不确认技能。
        self.home_buffer(measure)?;
        let (cost, cover) = self.cover(measure, request)?;
        let f1 = self.port.now();
        let f1_ms = between(cover, f1);
        self.hold(Key::A, Hold::Until(f1 + ms(1000)))?;
        self.wait(500)?;
        self.tap(Key::B, 2500)?;
        self.learning = Duration::ZERO;
        self.owed = Duration::ZERO;
        self.maybe_out = false;
        let wait = timing.map(|t| t.waits).unwrap_or(Waits {
            tv: 0,
            f2: 0,
            menu: false,
        });
        self.menu_spent = Duration::ZERO;
        if wait.menu {
            let opened = self.port.now();
            self.open_menu(0)?;
            self.tap(Key::B, 500)?;
            // #42 / 附录 A.3：御三家不从推帧数里扣固定的菜单帧数，改从目标等待里扣掉实际花掉的毫秒，
            // 触发时刻因此与不开菜单时相同，菜单出得慢也不变。
            if route.kind == Kind::Starter {
                self.menu_spent = self.port.now().saturating_sub(opened);
            }
        }
        if route.kind.in_safari() {
            self.enter_safari()?;
        }
        let variable = if plan.tv() {
            self.television(wait.tv)?
        } else {
            0
        };
        (route.approach)(self)?;
        let lead = route.kind.lead_ms() as i32;
        // AUT.1：狩猎地带把识图多花的时间留到目标等待里扣，两轮的固定段才一样长。
        let owed = if route.kind.in_safari() {
            self.owed
        } else {
            Duration::ZERO
        };
        let f2_ms = between(f1 + self.learning + owed, self.port.now()) + lead - variable;
        if measure && plan.tv() {
            self.say(format!(
                "已确认电视首屏并返回地图，扣除 {variable} ms 电视等待"
            ));
        }
        // SPEC-FRLG：测量轮抛竿后也要按 HOME 重开，走路时可能已经遇到还没判闪的宝可梦。
        if measure && route.kind.in_safari() && route.kind.casts() {
            self.confirm_no_battle()?;
        }
        Ok((Measurement { f1_ms, f2_ms }, cost))
    }

    // 紧接正式轮的 `start`，等到目标帧按下触发键。钓鱼没有上钩时不按键，返回本轮作废的原因。
    pub(super) fn trigger(
        &mut self,
        timing: Timing,
        measured: Measurement,
    ) -> Result<Option<&'static str>, String> {
        let route = self.job.plan.route();
        let f2 = timing.waits.f2;
        // R.5 / #42：菜单花掉的比目标等待还多时，触发时刻已经过去，按下去必然偏掉。停在触发键之前。
        let wait = ms(f2 as u64 * 100 / 12)
            .checked_sub(self.menu_spent)
            .ok_or("开关菜单的用时超过了目标等待，没有按触发键")?;
        let mut target = self.port.now() + ms(route.kind.lead_ms()) + wait;
        let f2_ms = measured.f2_ms;
        self.say(match route.kind {
            Kind::Battle | Kind::Safari { rod: false } => {
                format!("甜甜香气推帧 {f2}，固定段实耗 {f2_ms} ms")
            }
            Kind::Fishing | Kind::Safari { rod: true } => {
                format!("收竿推帧 {f2}，固定段实耗 {f2_ms} ms")
            }
            Kind::Stationary(_) | Kind::Roaming => format!("定点推帧 {f2}，固定段实耗 {f2_ms} ms"),
            Kind::Gift { .. } | Kind::Starter | Kind::Egg => {
                format!("领取前推帧 {f2}，固定段实耗 {f2_ms} ms")
            }
        });
        if route.kind.in_safari() {
            target = target.saturating_sub(self.owed);
            // AUT.1：已经来不及就不触发，否则会把识图的耗时当成落点偏差记进校正历史。
            if target < self.port.now() {
                // SPEC-FRLG：草丛走完路后认到过主菜单，钓鱼没有，可能正在和没判过闪的宝可梦战斗。
                if route.kind.casts() {
                    self.confirm_no_battle()?;
                }
                return Ok(Some("识图太慢，错过了目标时刻"));
            }
        }
        if route.kind.casts()
            && let Some(reason) = self.await_bite(target)?
        {
            // SPEC-FRLG：狩猎地带途中可能已经遇到没判过闪的宝可梦，作废重开前先确认没有。
            if route.kind.in_safari() && reason != NO_BITE {
                self.confirm_no_battle()?;
            }
            return Ok(Some(reason));
        }
        self.port.wait_until(target)?;
        // 附录 B.6：从按下触发键听起。游走从进入战斗算起，由走路的步骤另设。
        let pressed = self.port.now();
        self.listen_from = (route.listens() && route.kind != Kind::Roaming).then_some(pressed);
        self.tap(route.trigger, 0)?;
        Ok(None)
    }

    /// 写下判出闪光的结论，再按路线和选项按住截图键录像。
    ///
    /// SPEC-FRLG：结论先于之后的一切步骤落定，因此不返回错误。截图键没按完（停止、断开、断流、写失败）
    /// 只追加说明，按键照常归中。调用方随后只能结束任务，不得再按游戏键，也不得重开。
    pub fn shiny(&mut self, where_seen: &str) {
        self.found_shiny = true;
        self.port.log(Event::Shiny(&format!(
            "原生校准在{where_seen}检测到闪光，保留现场"
        )));
        match self.job.plan.route().kind {
            Kind::Battle
            | Kind::Fishing
            | Kind::Stationary(_)
            | Kind::Safari { .. }
            | Kind::Roaming
            | Kind::Egg
                if self.job.record =>
            {
                if let Err(reason) = self.hold(Key::Capture, Hold::Pulse(1500)) {
                    self.port.log(Event::Warning(&format!(
                        "自动录像没有完成，请自行保存，{reason}"
                    )));
                }
            }
            Kind::Battle
            | Kind::Fishing
            | Kind::Stationary(_)
            | Kind::Safari { .. }
            | Kind::Roaming
            | Kind::Egg => {}
            Kind::Gift { .. } | Kind::Starter => self.keep_gift(),
        }
    }

    // 在后台听到 `until` 为止。没有选声音来源，或这场战斗不听声音时返回 false。
    fn listen(&mut self, until: Duration) -> bool {
        self.listen_from
            .is_some_and(|from| self.port.listen(from, until))
    }

    // 写下声音判闪的结论和分数，返回是否听到闪光。
    fn record_sound(&mut self, result: WindowEvaluation) -> bool {
        self.port.log(Event::Sound(&result));
        let shiny = result.outcome == SoundOutcome::Heard;
        self.sound = Some(result);
        shiny
    }

    // SPEC-FRLG：等到知道有没有听到闪光。`until` 之前没有结论就先返回 false。
    // 等待随时可被停止打断，之后照常归中。
    fn hear(&mut self, until: Option<Duration>) -> Result<bool, String> {
        loop {
            match self.port.heard() {
                Listening::Done(result) => return Ok(self.record_sound(result)),
                Listening::Shiny => return Ok(true),
                Listening::Pending | Listening::Lost => {}
            }
            let now = self.port.now();
            if until.is_some_and(|until| now >= until) {
                return Ok(false);
            }
            let next = now + ms(16);
            self.port
                .wait_until(until.map_or(next, |until| next.min(until)))?;
        }
    }

    // 等到 `until`，一听到闪光就返回 true。SPEC-FRLG：结论要当时写下，
    // 等到出场时刻才看的话，其间停止或断流会把已经听到的闪光丢掉。
    fn heard_before(&mut self, until: Duration) -> Result<bool, String> {
        loop {
            let shiny = match self.port.heard() {
                Listening::Shiny => true,
                Listening::Done(result) => result.outcome == SoundOutcome::Heard,
                Listening::Pending | Listening::Lost => false,
            };
            let now = self.port.now();
            if shiny || now >= until {
                return Ok(shiny);
            }
            self.port.wait_until((now + ms(16)).min(until))?;
        }
    }

    // 附录 B.6：已经判出闪光之后把声音听完，留下分数供复核阈值。
    // SPEC-FRLG：结论已经写下，这期间停止或设备出故障只是少一份分数，不能改写成异常结束。
    fn finish_sound(&mut self) {
        while self.sound.is_none() {
            if let Listening::Done(result) = self.port.heard() {
                self.record_sound(result);
            } else if self.wait(16).is_err() {
                return;
            }
        }
    }

    // 声音判出闪光：先写下结论，再等分数。
    fn keep_heard(&mut self) -> Fight {
        self.port.log(Event::Heard);
        self.shiny("战斗声音中");
        self.finish_sound();
        Fight::Shiny
    }

    /// 从触发或遇到对方起，认名字、判闪、出场并投球，直到可以打开菜单。
    /// `previous_ms` 是上一轮的遭遇耗时，只用来在日志里比较。
    pub(super) fn fight(
        &mut self,
        script: &Encounter,
        previous_ms: Option<u64>,
    ) -> Result<Fight, String> {
        let kind = self.job.plan.route().kind;
        let roams = script.ending == Ending::Roamer;
        let encounter = self.port.now();
        self.sound = None;
        self.port.log(Event::Lag(None));
        self.say("正在核对野生精灵与名称");
        // 三神鸟和超梦触发后先叫一声，关掉那句话才进入战斗。个体在触发键按下时已定，
        // 这里的用时不影响落点。
        let mut closed = encounter;
        for &(wait, key) in script.dialogue {
            self.port.wait_until(closed + ms(wait))?;
            self.tap(key, 0)?;
            closed = self.port.now();
        }
        let Some((battle, named_ms)) = self.observe_judging(
            "battle",
            script.named_ms + 10000,
            |battle| matches!(battle, Battle::Shiny(_)),
            |port| port.battle(),
        )?
        else {
            // SPEC-FRLG：认不出名字就没有监听的终点，把到此刻为止的声音判完。听到仍按出闪停机。
            let now = self.port.now();
            if self.listen(now) && self.hear(None)? {
                return Ok(self.keep_heard());
            }
            return Err("未能同时确认野生名称和精灵图，请检查当前画面".into());
        };
        // 终点按名字出现的采集时刻算，识图耗时不把它推迟（AUT.3）。没有选声音来源时返回 false，
        // 之后的按键和时刻与只用画面判闪时相同。
        let heard_by = ms(named_ms + LISTEN_MS);
        let listening = self.listen(heard_by);
        // FR-81：以完整名称和精灵同帧出现为可重复测量的时点，和同任务上一轮普通个体比较。
        // 录像尚不足以确定判闪阈值，差值仅用于复核，精灵图、声音、时差和能力页各自判闪。
        let elapsed = named_ms.saturating_sub(encounter.as_millis() as u64);
        let delta = previous_ms
            .map(|ms| {
                format!(
                    "，比上轮普通遭遇 {:+} ms",
                    i128::from(elapsed) - i128::from(ms)
                )
            })
            .unwrap_or_default();
        self.say(match kind {
            Kind::Battle | Kind::Safari { rod: false } | Kind::Egg => {
                format!("甜甜香气到野生名称出现 {elapsed} ms{delta}")
            }
            Kind::Fishing | Kind::Safari { rod: true } => {
                format!("收竿到野生名称出现 {elapsed} ms{delta}")
            }
            Kind::Stationary(_) | Kind::Roaming | Kind::Gift { .. } | Kind::Starter => {
                format!("定点到野生名称出现 {elapsed} ms{delta}")
            }
        });
        let id = match battle {
            Battle::Shiny(id) => {
                self.shiny(&format!("{} 精灵图", data::species_name(id)));
                // 附录 B.6：画面先判出闪光时也把声音听完，留下分数供复核阈值。
                if listening {
                    self.finish_sound();
                }
                return Ok(Fight::Shiny);
            }
            Battle::Ordinary(id) => id,
        };
        self.say(format!(
            "精灵和名称一致，{}（{id}）",
            data::species_name(id)
        ));
        // #44：草丛里原有的宝可梦也会跳出来。附录 A.7 没有写怎样离开这种战斗，不能对它投球，
        // 也不能拿它反查，所以停在出场之前，由玩家处理。
        if roams && id != self.job.plan.target_species {
            // SPEC-FRLG：反正要停在这里，先把声音听完。它出闪时按出闪停机，说明才不会写错。
            if listening && self.hear(None)? {
                return Ok(self.keep_heard());
            }
            return Err(format!(
                "遇到的是{}，不是游走目标，已保留当前战斗",
                data::species_name(id)
            ));
        }
        // #10 附录 A.4：认清名称并排除闪光之后才让自己的宝可梦出场。
        let planned = closed + ms(script.named_ms);
        let mut send_out = planned;
        // AUT.1：等到出场时刻，途中只看已有的结论，不等打分，也不写分数。音效在监听结束前约 1 秒就放完，
        // 正常情况下出场之前已经听到。还没有结论就照常按键，最迟在投球之前补判。
        if listening && self.heard_before(send_out)? {
            return Ok(self.keep_heard());
        }
        // SPEC-FRLG：听完才出场，否则这一键会切断闪光音效。不早于原来的固定等待。
        // 时差判断靠出场键撞上出闪动画，推迟之后动画多半已经放完。所以到了原来的时刻，录音已经
        // 不可能得出“没听到”时（含一直静音）不再推迟，在原时刻按键，时差才能照常兜底。只看这一刻已有的录音。
        if listening && !self.port.sound_lost() {
            send_out = send_out.max(heard_by);
            if self.heard_before(send_out)? {
                return Ok(self.keep_heard());
            }
        }
        let postponed = send_out > planned;
        self.port.wait_until(send_out)?;
        let (key, after) = script.send_out;
        self.tap(key, 0)?;
        let settled = self.port.now() + ms(after);
        // AUT.1：等结论和写日志都占用出场后的固定等待，不推迟之后的步骤。
        if listening && self.hear(Some(settled))? {
            return Ok(self.keep_heard());
        }
        self.port.wait_until(settled)?;
        // SPEC-FRLG（#26 第 3 条）：时差是没有声音结论时的兜底。只有本轮听清且没听到才不用它，
        // 没有听、没听清，或到这一刻还没有结论，都照常判断，不能因为等结论而漏掉。
        // 出场键推迟之后才没听清的（录音才断或停止给数据，或到原来的时刻录音还太短、看不出是静音），
        // 多半已经撞不上动画，这时实际只剩精灵图和能力页两道判断。
        let timed = self
            .sound
            .as_ref()
            .is_none_or(|sound| sound.outcome != SoundOutcome::NotHeard);
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Turn {
            Ready,
            Late,
            Fled,
            Over,
        }
        let ready_deadline = self.port.now() + ms(15000);
        let late = |turn: &Turn| *turn == Turn::Late;
        let (ready, _) = self
            .observe_judging("ready", 15000, late, |port| {
                if port.score("抓捕就绪")? > 95 {
                    return Ok(Some(Turn::Ready));
                }
                if timed && port.score("时差检测")? > 95 {
                    return Ok(Some(Turn::Late));
                }
                // #44：游走目标逃跑不是失败，调用方继续找。其他目标照旧停机。
                if roams && port.score("野生逃跑")? > 95 {
                    return Ok(Some(Turn::Fled));
                }
                if port.score("某一方死了")? > 95 || port.score("野生逃跑")? > 95 {
                    if kind.in_safari() {
                        return Ok(Some(Turn::Over));
                    }
                    return Err("未捕获，战斗已结束，请确认球袋首位是大师球".into());
                }
                Ok(None)
            })?
            // SPEC-FRLG：不用时差时，被出闪动画吞掉的出场键只表现为见不到抓捕菜单，所以提醒核对。
            .ok_or(if timed {
                "等待抓捕菜单超时"
            } else {
                "等待抓捕菜单超时，可能是出闪动画，请先核对当前画面"
            })?;
        if ready == Turn::Late {
            self.port.log(Event::Lag(Some(Lag::Shiny)));
            self.shiny("战斗时差");
            if listening {
                self.finish_sound();
            }
            return Ok(Fight::Shiny);
        }
        // 投球或继续寻找之前必须已经有声音的结论。打分慢到这里还没完成时才会等待。
        if listening && self.sound.is_none() && self.hear(None)? {
            return Ok(self.keep_heard());
        }
        if ready == Turn::Fled {
            return Ok(Fight::Fled);
        }
        // SPEC-FRLG：还没有看到菜单，判闪没有做完，狩猎地带也不能作废重开。声音听到闪光的上面已按出闪停机。
        if ready == Turn::Over {
            return Err("判闪还没有完成，战斗已结束，已保留当前画面".into());
        }
        // SPEC-FRLG（#26 第 3 条）：出场键推迟之后才没听清，时差多半撞不上出闪动画，声音也没有结论。
        let unclear = self
            .sound
            .as_ref()
            .is_some_and(|sound| matches!(sound.outcome, SoundOutcome::Inconclusive { .. }));
        let blurred = postponed && unclear;
        self.port.log(Event::Lag(Some(match (timed, blurred) {
            (false, _) => Lag::Unused,
            (true, true) => Lag::Unreliable,
            (true, false) => Lag::Clear,
        })));
        self.port
            .current_frame(ready_deadline)?
            .ok_or("等待可解码的新画面超时")?;
        if kind.in_safari() {
            // SPEC-FRLG（#26 第 3 条）：作废重开会把对方丢掉，精灵图之外还要有声音或时差排除过闪光。
            // 两样都没有结论时不能作废。
            if let Some(reason) = self.safari_catch(id, !blurred)? {
                return Ok(Fight::Missed(reason));
            }
            return self.leave_battle(id, elapsed, script);
        }
        if self.port.score("抓捕就绪")? <= 95 || self.port.score("我方HP")? < 95 {
            return Err("请确认抓捕菜单和队首 HP".into());
        }
        self.say("确认普通遭遇，使用球袋第一位");
        for (key, delay) in [
            (Key::Right, 500),
            (Key::Up, 500),
            (Key::A, 1500),
            (Key::Right, 500),
            (Key::Right, 500),
            (Key::A, 500),
            (Key::A, 0),
        ] {
            self.tap(key, delay)?;
        }
        let caught = self
            .see("ball", 30000, |port| {
                if port.score("抓获成功")? > 95 {
                    return Ok(Some(Some(true)));
                }
                if roams && port.score("野生逃跑")? > 95 {
                    return Ok(Some(None));
                }
                for label in ["晃0下", "晃1下", "晃2下", "晃3下", "野生逃跑", "某一方死了"]
                {
                    if port.score(label)? > 95 {
                        return Ok(Some(Some(false)));
                    }
                }
                Ok(None)
            })?
            .ok_or("等待投球结果超时")?;
        let Some(caught) = caught else {
            return Ok(Fight::Fled);
        };
        if !caught {
            return Err("未捕获，请确认球袋首位是大师球，已保留当前画面".into());
        }
        self.leave_battle(id, elapsed, script)
    }

    // 抓获之后关掉余下的对话，回到可以打开菜单的地图。
    fn leave_battle(&mut self, id: u16, elapsed: u64, script: &Encounter) -> Result<Fight, String> {
        self.say("抓获成功，等待返回地图");
        let map = match script.ending {
            // 核对 Seed 的那场在水面上，参照只代表起伏中的一刻，同冲浪路线。
            Ending::SameMap if self.job.plan.route().kind == Kind::Egg => None,
            Ending::SameMap => self.spot.as_ref().unwrap_or(&self.loaded).map_reference(),
            // 参照里还站着目标，抓走之后那几格必然不符。体型大的目标可能超过允许的不符格数，
            // 抓到了却认不出地图，所以不拿它比对，按没有参照处理。
            Ending::TargetGone | Ending::GameCorner | Ending::Roamer => None,
        };
        let Some(map) = map.copied() else {
            // SPEC-FRLG：没有参照时按 0.0.3 脚本固定连按 22 次 B，随后打开菜单读能力即为确认。
            // 对话没有关完就看不到菜单，照常超时停机。
            for _ in 0..22 {
                self.tap(Key::B, 500)?;
            }
            if self.maybe_out {
                return Err(MAYBE_OUT.into());
            }
            if script.ending == Ending::GameCorner {
                self.leave_for_game_corner()?;
            }
            return Ok(Fight::Caught(id, elapsed));
        };
        // 试捕后从收到的地图帧立即结束对话，避免固定连按把等待读档时间算入捕获。
        for _ in 0..22 {
            self.tap(Key::B, 0)?;
            if self.see_map(&map, 500)?.is_some() {
                return Ok(Fight::Caught(id, elapsed));
            }
        }
        if self.maybe_out {
            return Err(MAYBE_OUT.into());
        }
        Err("捕获后未确认静止地图".into())
    }

    pub(super) fn summary(&mut self, id: u16) -> Result<Page, String> {
        let plan = &self.job.plan;
        let (kind, tv) = (plan.route().kind, plan.tv());
        self.say(match kind {
            Kind::Battle
            | Kind::Fishing
            | Kind::Stationary(_)
            | Kind::Safari { .. }
            | Kind::Roaming => "已回到地图，正在读取捕获个体",
            Kind::Egg => "已回到地图，正在读取孵出的个体",
            Kind::Gift { .. } | Kind::Starter => "对话结束，正在读取领到的个体",
        });
        self.select_menu(kind.usual_row(tv), self.party_row())?;
        self.read_page(&[id], None)
    }

    /// 菜单光标已在 POKéMON 行，打开刚得到的个体，读信息页和能力页。遇闪时保留现场。
    ///
    /// `species` 是可能的物种，首个为捕获时的物种，返回值里是能力值与之相符的那一种。
    /// `suffix` 是再次打开时截图名的后缀，捕获后第一次读为 `None`。
    pub(super) fn read_page(
        &mut self,
        species: &[u16],
        suffix: Option<&str>,
    ) -> Result<Page, String> {
        // 再次打开的两页分开保存，不覆盖捕获时的读数截图。
        let page = |name: &str| suffix.map_or(name.to_owned(), |end| format!("{name}-{end}"));
        self.tap(Key::A, 1500)?;
        self.pick_party()?;
        self.tap(Key::A, 500)?;
        self.tap(Key::A, 0)?;
        let route = self.job.plan.route();
        // 核对 Seed 时读的是野生，等级按它自己的遭遇表核对。
        let target = self.witness.unwrap_or(&route.target);
        let (header, _) = self
            .observe_judging(&page("summary"), 6500, Option::is_none, |port| {
                let Some(header) = port.header(species[0])? else {
                    return Ok(None);
                };
                // #39：领取没有战斗画面可核对，没领到或送进电脑时末位是别的队员，
                // 靠等级拦住，不能拿它反查、喂糖或重开。喂糖后的等级由喂糖步骤核对正好加 1。
                if suffix.is_none() && !target.allows(route.game, species[0], header.level) {
                    return Ok(None);
                }
                Ok(Some((port.score("出闪")? < 85).then_some(header)))
            })?
            .ok_or(match route.kind {
                Kind::Battle
                | Kind::Fishing
                | Kind::Stationary(_)
                | Kind::Safari { .. }
                | Kind::Roaming
                | Kind::Egg => "性格、等级或性别未能一致识别",
                Kind::Gift { .. } | Kind::Starter => {
                    "性格、等级或性别未能一致识别，请确认已领到宝可梦且领取前队伍有空位"
                }
            })?;
        let Some(header) = header else {
            self.shiny("能力页");
            return Ok(Page::Shiny);
        };
        self.say(format!(
            "{} 级，性格 {}，性别 {}",
            header.level,
            data::NATURES[header.nature as usize],
            ["公", "母", "无性别"][header.gender as usize]
        ));
        self.tap(Key::Right, 0)?;
        let notes = RefCell::new(Notes::new(route.game, species, header));
        let read = self.see(&page("stats"), 5000, |port| {
            for (index, &id) in species.iter().enumerate() {
                let read = port.stats(id, header)?;
                notes.borrow_mut().add(index, read);
                if let Ok(stats) = read {
                    return Ok(Some((id, stats)));
                }
            }
            Ok(None)
        })?;
        let Some((species, stats)) = read else {
            self.unread = Some(notes.into_inner());
            // SPEC-FRLG：信息页已确认不是闪光，连续校准不因一次读数问题停机。
            // 领取和孵蛋没有战斗画面能正面认出普通，读不到能力也就无法按候选复算闪光。末位还可能是
            // 同等级的别的队员，领到的那只在电脑里没有看过。两种情况都不能排除闪光，停机保留现场。
            // #44：核对 Seed 的野生读不出来仍停机，它不是这一轮的目标，不能按目标的规则重来。
            if self.job.mode != Mode::Continuous
                || self.witness.is_some()
                || !route.kind.judged_in_battle()
            {
                self.explain_unread(true)?;
                return Err("六项能力未能完整识别，请检查能力页".into());
            }
            self.say("六项能力未能完整识别");
            // 没有授权反查的帧，存下此刻的画面供复查。
            let deadline = self.port.now() + ms(2000);
            if self.port.current_frame(deadline)?.is_none() {
                self.explain_unread(true)?;
                return Err("等待可解码的新画面超时".into());
            }
            self.port.save_frame(&page("stats-unread"))?;
            return Ok(Page::Unread(species[0], header));
        };
        self.say(format!("能力值 {stats:?}"));
        Ok(Page::Read(Capture {
            species,
            gender: header.gender,
            level: header.level,
            nature: header.nature,
            stats,
        }))
    }

    /// 说明最近一次能力为什么没读出来，写进日志并返回。没有待说明的记录时返回 `None`。
    ///
    /// SPEC-FRLG：`stopping` 表示这一轮之后不再按键，此时才在当前帧上补读其余各项，只用来说明原因，
    /// 读出什么都不采用。之后还要重开的轮次只凭期限内的记录说明：补读要几十毫秒，
    /// 会推迟 LEFT 和 HOME。
    pub(super) fn explain_unread(&mut self, stopping: bool) -> Result<Option<String>, String> {
        let Some(mut notes) = self.unread.take() else {
            return Ok(None);
        };
        let reason = if stopping {
            notes.explain(self.port.stat_items()?)
        } else {
            notes.window()
        };
        self.say(format!("能力没读出来的原因：{reason}"));
        Ok(Some(reason))
    }

    /// 重开之前把画面带回能核对这只宝可梦的页面。返回 `false` 表示途中判出闪光，已保留现场，不能重开。
    ///
    /// SPEC-FRLG：糖用完时停在背包，看不到能力页，要重新打开它。能力没读出来时没有六项数值可比，
    /// 退回信息页核对。这些按键只在确定要重开时发出，停机时画面留在原处。
    pub(super) fn return_to_page(&mut self, standing: &Standing) -> Result<bool, String> {
        match *standing {
            Standing::Shiny => Ok(false),
            Standing::Stats(_) => Ok(true),
            Standing::Bag(shown) => {
                self.say("从背包回到能力页核对");
                let row = self.back_to_menu()?;
                self.move_menu(row, self.party_row())?;
                match self.read_page(&[shown.species], Some("restart"))? {
                    Page::Shiny => Ok(false),
                    // 性格、等级和性别只有这里核对，`confirm_page` 只比六项能力。
                    Page::Read(page) if page == shown => Ok(true),
                    _ => {
                        self.explain_unread(true)?;
                        Err(UNCONFIRMED.into())
                    }
                }
            }
            Standing::Unread(species, header) => {
                // 上一次向右翻页可能被吞，此时仍在信息页，再按 LEFT 也停在这一页。
                self.tap(Key::Left, 0)?;
                let marked = self
                    .see("", 5000, |port| {
                        if port.header(species)? != Some(header) {
                            return Ok(None);
                        }
                        Ok(Some(port.score("出闪")? >= 85))
                    })?
                    .ok_or(UNCONFIRMED)?;
                if marked {
                    self.shiny("能力页");
                }
                Ok(!marked)
            }
        }
    }

    /// AUT.3：写盘和反查期间画面可能切换。每次重开前重新取样，确认仍是刚才那一只。
    /// 能力读到过的核对六项能力，没读出来的核对信息页并再次确认没有出闪标志。
    pub(super) fn confirm_page(&mut self, standing: &Standing) -> Result<(), String> {
        self.see("", 2000, |port| {
            let same = match *standing {
                Standing::Shiny => false,
                // 喂过糖时核对的是最后一次读数。
                Standing::Stats(shown) | Standing::Bag(shown) => {
                    port.stats(shown.species, shown.header())? == Ok(shown.stats)
                }
                Standing::Unread(species, header) => {
                    port.header(species)? == Some(header) && port.score("出闪")? < 85
                }
            };
            Ok(same.then_some(()))
        })?
        .ok_or_else(|| UNCONFIRMED.into())
    }

    // 队伍页光标在首位，移到刚得到的个体。
    fn pick_party(&mut self) -> Result<(), String> {
        // 核对 Seed 的野生总在末位，与目标所在的格子不同。
        let slot = match self.witness {
            Some(_) => PartySlot::Last,
            None => self.job.plan.route().party,
        };
        for &key in slot.keys() {
            self.tap(key, 500)?;
        }
        Ok(())
    }

    // 上一键之后固定等 `after_ms`，在等待的最后 300 ms 里看画面，看清且等满才返回。
    // 更早的画面可能还没切换。到点仍看不清时最多再等 2 秒，后续按键随之顺延。
    fn glance<T: Eq + Copy>(
        &mut self,
        after_ms: u64,
        name: &str,
        read: impl Fn(&dyn Port) -> Result<Option<T>, String>,
    ) -> Result<Option<T>, String> {
        let due = self.port.now() + ms(after_ms);
        self.port.wait_until(due.saturating_sub(ms(300)))?;
        let seen = self.see(name, 2300, read)?;
        self.port.wait_until(due)?;
        Ok(seen)
    }

    // 按 B 退回主菜单，返回光标所在行。
    fn back_to_menu(&mut self) -> Result<u8, String> {
        self.tap(Key::B, 0)?;
        self.glance(1500, "", |port| {
            Ok(match port.screen()?.in_flow() {
                Screen::Menu(row) => Some(row),
                _ => None,
            })
        })?
        .ok_or_else(|| "喂糖途中未能回到主菜单".into())
    }

    /// 从能力页退出，给刚得到的个体喂一颗神奇糖果，处理学招式和进化，停在主菜单的 POKéMON 行。
    /// 返回是否看到进化画面，没有糖时返回 `None` 并停在背包。按键与等待见 0.0.3 对照数据 `rare_candy_*`。
    pub(super) fn feed_candy(&mut self) -> Result<Option<bool>, String> {
        self.tap(Key::B, 1500)?;
        self.tap(Key::B, 500)?;
        let row = self.back_to_menu()?;
        self.move_menu(row, self.bag_row())?;
        self.tap(Key::A, 1500)?;
        // 左移到底是道具页，上移到底是首行。
        for (key, delay) in [
            (Key::Left, 500),
            (Key::Left, 500),
            (Key::Up, 500),
            (Key::Up, 0),
        ] {
            self.tap(key, delay)?;
        }
        // AUT.3：标签包含光标箭头，认到才说明按 A 用的是首行的糖。认不到时不能按 A，否则会用掉别的道具。
        let candy = self.glance(500, "candy", |port| {
            Ok((port.score("神奇糖果")? > 95).then_some(()))
        })?;
        if candy.is_none() {
            return Ok(None);
        }
        self.tap(Key::A, 500)?;
        self.tap(Key::A, 1500)?;
        self.pick_party()?;
        self.tap(Key::A, 500)?;
        for delay in [2500, 500, 500, 0] {
            self.tap(Key::B, delay)?;
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Move {
            None,
            Learned,
            Wanted,
        }
        let learning = self
            .glance(2000, "learn", |port| {
                Ok(Some(if port.score("学习招式")? > 95 {
                    Move::Learned
                } else if port.score("想要学习招式")? > 95 {
                    Move::Wanted
                } else {
                    Move::None
                }))
            })?
            .ok_or("喂糖后画面未稳定")?;
        match learning {
            Move::None => {}
            Move::Learned => {
                self.say("升级学会了新招式");
                self.tap(Key::B, 1500)?;
            }
            // 招式已满时不替换：看完提示，对遗忘旧招式选否，再确认放弃。
            Move::Wanted => {
                self.say("招式已满，放弃新招式");
                for (key, delay) in [
                    (Key::B, 1500),
                    (Key::B, 1500),
                    (Key::B, 1500),
                    (Key::A, 2000),
                    (Key::B, 1500),
                ] {
                    self.tap(key, delay)?;
                }
            }
        }
        let evolving = self
            .glance(500, "evolve", |port| Ok(Some(port.score("正在进化")? > 95)))?
            .ok_or("喂糖后画面未稳定")?;
        if evolving {
            // 进化可能完成，也可能被这里的 B 取消，物种由之后的能力值判断。
            self.say("升级触发进化，等待画面结束");
            self.wait(7500)?;
            self.tap(Key::B, 3000)?;
            self.tap(Key::B, 2000)?;
        }
        let row = self.back_to_menu()?;
        self.move_menu(row, self.party_row())?;
        Ok(Some(evolving))
    }
}

// FRLG-01：模拟选人后不同设备的命中窗口。既不能连按穿过系统菜单，
// 也不能因一次抖动抛弃本次已经测出的缓冲延迟。
#[test]
fn home_buffer_follows_device_window_and_reuses_confirmed_delay() {
    for limit in (100..=1300).step_by(25) {
        let found = (0..=20)
            .filter_map(|n| buffer_delay(None, n))
            .find(|&ms| ms <= limit);
        let expected = (limit >= 250).then_some((limit / 50 * 50).min(1200));
        assert_eq!(found, expected, "{limit} ms");
        if let Some(ms) = found {
            for n in 0..=2 {
                assert_eq!(buffer_delay(found, n), Some(ms))
            }
            assert_eq!(buffer_delay(found, 3), Some(ms - 50));
        }
    }
    assert_eq!(buffer_delay(Some(100), 3), None);
    assert_eq!(buffer_delay(Some(150), 3), Some(100));
    assert_eq!(buffer_delay(Some(150), 4), None);
    for locked in [None, Some(100), Some(1200)] {
        assert_eq!(buffer_delay(locked, 20), None);
    }
}
