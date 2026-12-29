//! 火红叶绿的自动流程：进档、走到触发点、判闪抓捕、读能力、反查，再按校准结果重开。
//!
//! 流程只通过 [`Port`] 按键、看画面、听声音和取时间，因此能在虚拟时钟上完整测试。
//! 目标之间的差别都在路线表 [`ROUTES`] 里。首轮设置检查见 [`crate::initialization`]。
use crate::{
    candy::{CandyBranches, InvalidReason, StepOutcome},
    console::{Console, system_label},
    grass::{Calibration as Tracker, Capture, Measurement, Plan, Timing},
    locate::{self, Locator, Point},
    map_reference::{FallbackReason, LearnOutcome},
    scan::Candidate,
    sound::WindowEvaluation,
};
use frlg_rng::{data, pokemon::shiny};
use serde_json::{Value, json};
use std::time::Duration;

mod port;
mod routes;
mod steps;
mod unread;
pub use port::{
    Battle, Event, Flaw, Frame, Header, Key, Lag, Listening, Place, Port, Startup, StatItems,
    Unread,
};
pub use routes::{Encounter, Kind, Need, PartySlot, ROUTES, Route, Target, Tv};
use steps::{Fight, Page, Standing};
use unread::Notes;
pub use unread::outside;

/// 该路线在自己的主机上直接按标签识别的全部提示图：各路线共用的，加上它另列的。
/// R.5：设备在第一次按键之前据此载入，缺一张就不能启动，图库里没有的也要列出。
pub fn labels(route: &Route) -> impl Iterator<Item = &'static str> + use<> {
    let console = Console::for_game(route.game);
    LABELS
        .into_iter()
        .chain(route.labels().iter().copied())
        .map(move |name| system_label(console, name))
}

/// 各路线共用的提示图，名称是 Switch 2 的，其他主机由 [`labels`] 换算。
pub const LABELS: [&str; 20] = [
    "HOME_BUFFER正确退出_NS2",
    "错误退出_NS2",
    "抓捕就绪",
    "时差检测",
    "我方HP",
    "某一方死了",
    "野生逃跑",
    "抓获成功",
    "晃0下",
    "晃1下",
    "晃2下",
    "晃3下",
    "出闪",
    "神奇糖果",
    "学习招式",
    "想要学习招式",
    "正在进化",
    "引梦游戏厅",
    "钓鱼咬钩",
    "钓鱼没咬钩",
];

/// FRLG-01：重开策略只在本次运行中生效。连续校准允许保留相同参数再采一票，
/// 单次复测只在首轮确实有新的等待参数时执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Single,
    Verify,
    Continuous,
}

impl Mode {
    /// 日志与诊断里的名称。
    pub fn name(self) -> &'static str {
        match self {
            Self::Single => "单轮",
            Self::Verify => "复测一次",
            Self::Continuous => "连续校准",
        }
    }

    // SPEC-FRLG：没有得到唯一个体的轮次合并连计，`lack` 为 `None` 时清零。返回 `Ok` 表示可以接着下一轮。
    // 只有连续校准接着下一轮，连续三轮就停机。三种原因共用这一处计数，某种轮次不计数时在登记之前返回。
    // 调用前必须已经排除闪光：读数出错、疑似闪光和手动停止都不会走到这里登记。
    fn tally(self, lack: Option<Lack>, streak: &mut Vec<Lack>) -> Result<(), String> {
        let Some(lack) = lack else {
            streak.clear();
            return Ok(());
        };
        streak.push(lack);
        if self != Self::Continuous {
            return Err("已按原版范围扩窗，未找到对应的 Seed 和帧".into());
        }
        if streak.len() < 3 {
            return Ok(());
        }
        if streak.iter().all(|one| *one == Lack::NoMatch) {
            return Err("连续三轮反查无解，请核对能力值、画面和搜索范围".into());
        }
        let reasons: Vec<_> = streak.iter().map(|one| one.name()).collect();
        Err(format!(
            "连续三轮没有反查出唯一个体，依次为{}，请核对能力值、画面和道具页首行的神奇糖果",
            reasons.join("、")
        ))
    }

    // Issue #41、#43、#44 / SPEC-LOOP：没有读数的一轮作废。连续校准重来，不设次数上限，由玩家停止；
    // 单轮和复测一次按已有的轮次策略报告原因并结束，不自行多开一轮。
    fn check_void(self, reason: &str) -> Result<(), String> {
        match self {
            Self::Continuous => Ok(()),
            Self::Single | Self::Verify => Err(format!("{reason}，本轮作废")),
        }
    }

    fn restart(self, round: u64, changed: bool) -> bool {
        match self {
            Self::Single => false,
            Self::Verify => round == 1 && changed,
            Self::Continuous => true,
        }
    }
}

/// 已排除闪光、但没有得到唯一个体的原因。这样的一轮不参与校准。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lack {
    /// 读数合法，全部搜索范围都没有候选。
    NoMatch,
    /// 停止喂糖时仍有多只，且都不是闪光。
    Ambiguous,
    /// 信息页已确认不是闪光，六项能力没读出来。
    Unread,
}

impl Lack {
    /// 日志与停机原因里的说法，前端按它识别。
    fn name(self) -> &'static str {
        match self {
            Self::NoMatch => "反查无解",
            Self::Ambiguous => "分不清是哪一只",
            Self::Unread => "能力没读出来",
        }
    }
}

/// 一次运行冻结的参数。
pub struct Job {
    pub plan: Plan,
    /// 表 ID 与里 ID 的异或，用于按候选 PID 复算闪光。
    pub tsv: u16,
    pub mode: Mode,
    /// 判出闪光后长按截图键录像。
    pub record: bool,
    /// 保存每个识别步骤的截图并记录开场细节。
    pub debug: bool,
}

// FR-76：反查只消耗已完成的普通试捕。两组时间分别为第零轮和当前轮的测量值与指令开销。
struct Trial {
    read: Page,
    baseline: (Measurement, i32),
    actual: (Measurement, i32),
    /// 触发到认出野生名称的毫秒数，没有战斗时为 `None`。
    encounter_ms: Option<u64>,
    previous_ms: Option<u64>,
}

/// 触发之后的结果。
enum Obtained {
    /// 个体已在队伍里，可以读能力。带物种，以及有战斗时的遭遇耗时。
    Mon(u16, Option<u64>),
    /// 保留现场，任务结束。
    Kept,
    /// 本轮作废，沿用同一组时序重来。
    Void(&'static str),
    /// 领蛋后核对出 Seed 不对，按新的时序重开。带能力页当前显示的读数。
    Reseed(Timing, Capture),
}

/// 一次运行中的流程状态。路线的走法函数通过它按键和确认画面。
pub struct Flow<'a> {
    port: &'a mut dyn Port,
    job: &'a Job,
    round: u64,
    /// 本次运行已经判出闪光。只由 [`Flow::shiny`] 写入，写入后不再改变。
    found_shiny: bool,
    buffer_ms: Option<u64>,
    /// 最近连续几轮没有得到唯一个体的原因。
    streak: Vec<Lack>,
    shoulder: Option<Value>,
    /// 读档站位的地图参照。
    loaded: LearnOutcome,
    /// 走到触发点后重新学的参照。`None` 表示这条路线不走路，触发点就是读档站位。
    spot: Option<LearnOutcome>,
    /// 本轮花在学参照上的时间，不计入固定耗时。
    learning: Duration,
    /// 本轮开关菜单花掉、要从目标等待里扣掉的时间。只有御三家这样扣，其余为 0。
    menu_spent: Duration,
    /// 御三家最近几轮的候选，用来一起定位。
    locator: Locator,
    /// 上次定出唯一个体以来，御三家有几轮分不清。
    undecided: usize,
    /// 正在连计的几轮无解之间，有没有夹着御三家分不清的轮次。只影响措辞，不影响计数。
    interleaved: bool,
    /// 最近一次能力没读出来时的记录，说明原因时取走。
    unread: Option<Notes>,
    /// 下一场战斗的声音从哪一刻听起，不听声音的战斗为 `None`。
    listen_from: Option<Duration>,
    /// 最近一场战斗声音判闪的结果。没有听时为 `None`。
    sound: Option<WindowEvaluation>,
    /// 正在读取核对 Seed 用的野生时，它所属的遭遇。平时为 `None`，读的是路线的目标。
    witness: Option<&'static Target>,
    /// 本轮识图超出固定等待的时间。只有狩猎地带的路线把它从后面的等待里扣回，其余路线不读。
    owed: Duration,
    /// 狩猎地带本轮实际走路的毫秒数，用电视时折算推帧要用。
    walk_ms: i32,
    /// 狩猎地带的球可能已用完。用完会被送回园外，主菜单的行数与园内不同。
    maybe_out: bool,
}

impl<'a> Flow<'a> {
    /// 从静止地图开始的新流程。首轮设置检查须已通过，`map` 是它学到的地图参照，
    /// 水面路线不采用，见 [`Route::usable_map`]。
    pub fn new(port: &'a mut dyn Port, job: &'a Job, map: LearnOutcome) -> Self {
        Self {
            port,
            job,
            round: 0,
            found_shiny: false,
            buffer_ms: None,
            streak: Vec::new(),
            shoulder: None,
            loaded: job.plan.route().usable_map(map),
            spot: None,
            learning: Duration::ZERO,
            menu_spent: Duration::ZERO,
            locator: Locator::default(),
            undecided: 0,
            unread: None,
            interleaved: false,
            listen_from: None,
            sound: None,
            witness: None,
            owed: Duration::ZERO,
            walk_ms: 0,
            maybe_out: false,
        }
    }
}

impl Flow<'_> {
    /// 跑完整个任务。正常结束和遇闪停机都返回 `Ok`，其余返回停下的原因。
    ///
    /// SPEC-FRLG：判出闪光就是结论。之后的步骤因停止、断开、断流或写盘失败而中断时，
    /// 原因只作为警告追加，仍返回 `Ok`，否则玩家看到的是停止或异常，不知道画面上有闪光。
    pub fn run(&mut self) -> Result<(), String> {
        let result = self.rounds();
        if !self.found_shiny {
            return result;
        }
        if let Err(reason) = result {
            self.port.log(Event::Warning(&format!(
                "已检测到闪光，之后的步骤没有完成，{reason}"
            )));
        }
        Ok(())
    }

    // FRLG-01 / AUT.4：固定测量基准和方案只属于本次任务。用实际执行的行数和帧数
    // 还原每次试捕的落点。遇闪或对齐时保留现场。没有得到唯一个体时按 SPEC-FRLG 处理。
    fn rounds(&mut self) -> Result<(), String> {
        let job = self.job;
        // 首轮检查可能刚写过“已学到地图参照”，不采用时要说明。
        if matches!(self.loaded, LearnOutcome::Fallback(FallbackReason::Afloat)) {
            self.say(self.loaded.to_string());
        }
        let (measured, cost) = self.start(None)?;
        let measurement_shoulder = self.shoulder.take();
        let mut history = Tracker::new(&job.plan, measured, cost).walked(self.walk_ms);
        let mut timing = history.timing()?;
        self.say(format!(
            "实测 F1 {} ms、F2 {} ms，指令开销 {cost} ms。正式轮 TV {}，F2 {}，菜单 {}",
            measured.f1_ms, measured.f2_ms, timing.waits.tv, timing.waits.f2, timing.waits.menu
        ));
        self.enter_round(1)?;
        let mut previous_ms = None;
        loop {
            self.port.log(Event::Timing(timing));
            let actual = self.start(Some(timing))?;
            if let Some(reason) = self.trigger(timing, actual.0)? {
                // Issue #41 / SPEC-FRLG：触发键没有按下，也就没有遇到宝可梦，不存在错过闪光的可能。
                self.retry(reason)?;
                continue;
            }
            let (next, standing) = match self.obtain(previous_ms, timing, &mut history)? {
                Obtained::Kept => break,
                // #44：读到的是核对用的野生，不属于没有唯一个体的轮次，不登记也不清零。
                Obtained::Reseed(next, shown) => (next, Standing::Stats(shown)),
                // #44：游走途中作废，此时还没有遇到目标。
                // #43 / SPEC-FRLG：狩猎地带没抓到或逃跑，此时精灵图，以及声音或时差都已排除闪光。
                Obtained::Void(reason) => {
                    self.retry(reason)?;
                    continue;
                }
                Obtained::Mon(id, encounter_ms) => {
                    let read = self.summary(id)?;
                    if read == Page::Shiny {
                        break;
                    }
                    let trial = Trial {
                        read,
                        baseline: (measured, cost),
                        actual,
                        encounter_ms,
                        previous_ms,
                    };
                    let Some(resolved) =
                        self.resolve(trial, timing, &mut history, measurement_shoulder.as_ref())?
                    else {
                        break;
                    };
                    previous_ms = encounter_ms;
                    resolved
                }
            };
            if !job.mode.restart(self.round, next != timing) {
                break;
            }
            self.port.check()?;
            // 这里的按键仍归刚结束的一轮，下一轮的记录从 HOME 开始。
            if !self.return_to_page(&standing)? {
                break;
            }
            self.enter_round(self.round + 1)?;
            self.confirm_page(&standing)?;
            let (rows, frames) = history.applied();
            self.say(format!(
                "第 {} 轮累计校正，Seed 索引 {rows:+}，消耗帧 {frames:+}",
                self.round
            ));
            timing = next;
        }
        Ok(())
    }

    // 本轮作废，沿用同一组时序重来。这一轮没有读数，不写结果，不动校正历史、没有唯一个体的连计和遭遇耗时。
    // 轮次编号不变：各轮目录只保留最近几份，作废的不能把有读数的挤掉。
    fn retry(&mut self, reason: &str) -> Result<(), String> {
        self.job.mode.check_void(reason)?;
        self.say(format!("第 {} 轮作废，{reason}", self.round));
        // 以同一编号重新进入，本轮的按键记录从头开始，不把几次重来混在一起。
        self.port.check()?;
        self.enter_round(self.round)
    }

    // 触发之后得到个体。遇闪时保留现场。
    fn obtain(
        &mut self,
        previous_ms: Option<u64>,
        timing: Timing,
        history: &mut Tracker<'_>,
    ) -> Result<Obtained, String> {
        let plan = &self.job.plan;
        let kind = plan.route().kind;
        match kind {
            Kind::Battle | Kind::Fishing | Kind::Stationary(_) | Kind::Safari { .. } => {
                let script = kind.encounter().ok_or("该目标没有战斗")?;
                Ok(match self.fight(script, previous_ms)? {
                    Fight::Caught(id, elapsed) => Obtained::Mon(id, Some(elapsed)),
                    Fight::Shiny => Obtained::Kept,
                    Fight::Missed(reason) => Obtained::Void(reason),
                    Fight::Fled => return Err("未捕获，对方已逃跑".into()),
                })
            }
            Kind::Gift { after } => {
                self.receive(after)?;
                Ok(Obtained::Mon(plan.target_species, None))
            }
            Kind::Starter => {
                self.receive_starter()?;
                Ok(Obtained::Mon(plan.target_species, None))
            }
            Kind::Roaming => self.roam(),
            Kind::Egg => self.raise_egg(timing, history),
        }
    }

    fn enter_round(&mut self, round: u64) -> Result<(), String> {
        self.round = round;
        self.port.enter_round(round)
    }

    // SPEC-FRLG：用已确认的六项能力反查并先保存现场，只有成功返回的时序可以进入重开复核。
    // 同时返回画面当前停在哪里。
    fn resolve(
        &mut self,
        trial: Trial,
        timing: Timing,
        history: &mut Tracker<'_>,
        measurement_shoulder: Option<&Value>,
    ) -> Result<Option<(Timing, Standing)>, String> {
        let Trial {
            read,
            baseline: (measured, cost),
            actual: (actual, overhead),
            encounter_ms,
            previous_ms,
        } = trial;
        let job = self.job;
        let plan = &job.plan;
        let starter = plan.route().kind == Kind::Starter;
        // 本轮实际生效的累计修正，校准之前先取出来。
        let (rows, frames) = history.applied();
        let (species, header, stats) = match read {
            Page::Read(c) => (c.species, c.header(), Some(c.stats)),
            Page::Unread(species, header) => (species, header, None),
            Page::Shiny => return Ok(None),
        };
        let start = self.port.now();
        let mut windows = Vec::new();
        // 输入在反查前单独登记，即使个体值非法、计算中断也能复查读数。
        self.port.log(Event::Search(
            &json!({"species":species,"level":header.level,"gender":header.gender,
            "nature":header.nature,"stats":stats}),
        ));
        let mut fed = Vec::new();
        let mut micros = 0;
        let (hits, narrowed) = if let Page::Read(read) = read {
            // #42 / 附录 C.5 第 5 条：御三家以预测落点为中心，其余目标以目标为中心。
            let shift = if starter {
                let (row, frame) = self.locator.expected();
                (row - rows, frame - frames)
            } else {
                (0, 0)
            };
            let mut hits = plan.search_from(
                read,
                shift,
                || self.port.check(),
                |rows, frames| {
                    windows.push(json!({"rows":rows,"frames":frames}));
                },
            )?;
            micros = self.port.now().saturating_sub(start).as_micros();
            self.say(format!(
                "原生反查 {} 个候选，耗时 {micros} 微秒",
                hits.len()
            ));
            // #42：御三家没有糖可喂，也还没有背包里的糖可认，不离开能力页。
            let narrowed = if starter {
                Ok(Standing::Stats(read))
            } else {
                self.narrow(read, &mut hits, &mut windows, &mut fed)
            };
            (hits, narrowed)
        } else {
            (Vec::new(), Ok(Standing::Unread(species, header)))
        };
        // SPEC-FRLG：重开会丢掉这只宝可梦，必须先排除闪光。能力页判出闪光、候选按表里 ID 含闪光、
        // 或喂糖中断没有结论时都不登记，也就不会重开。
        let possibly_shiny = hits.iter().any(|h| shiny(h.pid, job.tsv) != 0);
        // 附录 C.5：可能是闪光的一轮就此停机，不参与定位。
        let located = if starter && !possibly_shiny {
            self.locate(&hits, (rows, frames))
        } else {
            None
        };
        // 能用来校准的候选：定出来时只有那一只，否则是反查剩下的全部。
        let left = match located {
            Some(index) => std::slice::from_ref(&hits[index]),
            None => &hits[..],
        };
        let lack = match &narrowed {
            Err(_) | Ok(Standing::Shiny) => None,
            _ if possibly_shiny => None,
            Ok(Standing::Unread(..)) => Some(Lack::Unread),
            _ if hits.is_empty() => Some(Lack::NoMatch),
            // 单轮和复测一次遇到多解就此结束，不属于出错，也没有下一轮可计数。
            // 游走三兽只有两项个体值有效，多数轮次都分不清，重来多半还是一样，因此一轮就停机保留现场。
            _ if left.len() > 1
                && job.mode == Mode::Continuous
                && plan.route().kind != Kind::Roaming =>
            {
                Some(Lack::Ambiguous)
            }
            _ => None,
        };
        let status = if starter && lack == Some(Lack::Ambiguous) {
            // SPEC-FRLG / #26 第 4 条：御三家头几轮分不清是正常的，不计入连续失败，也不清零。
            self.undecided += 1;
            self.interleaved |= !self.streak.is_empty();
            check_undecided(self.undecided)
        } else {
            if lack.is_none() {
                self.undecided = 0;
                self.interleaved = false;
            }
            let status = job.mode.tally(lack, &mut self.streak);
            // 计数规则不变，但几轮无解并不相邻，不能说成连续。
            status.map_err(|reason| {
                if self.interleaved {
                    "累计三轮反查无解，中间夹着分不清的轮次，请核对能力值、画面和搜索范围".into()
                } else {
                    reason
                }
            })
        };
        let mut candidates = Vec::new();
        for hit in &hits {
            let (seed, row, frames) = plan.offsets(hit).ok_or("反查超出启动表")?;
            self.say(format!(
                "反查 Seed {:04X} / {}，索引偏差 {row:+}，帧偏差 {frames:+}，IV {:?}",
                seed.value, hit.position.advances, hit.ivs
            ));
            candidates.push(json!({
                "seed": format!("{:04X}", seed.value),
                "advances": hit.position.advances,
                "method": hit.position.method,
                "rowDelta": row,
                "frameDelta": frames,
                "ivs": hit.ivs,
            }));
        }
        let is_verification = job.mode == Mode::Verify && self.round > 1;
        // 当前捕获已完成。即使设备预算容不下校正后的时序，也先保留本轮实测值。
        // SPEC-FRLG / AUT.4：没有得到唯一个体的一轮不进入校正历史，下一轮沿用本轮冻结的时序。
        // 写完现场再报告错误或走能力页复核。
        // 附录 C.4：喂糖中断或读数对不上的一轮不用于校准。先写完本轮结果再报告原因，玩家停止时不写。
        let estimate = if let Err(reason) = &narrowed {
            Err(reason.clone())
        } else if matches!(narrowed, Ok(Standing::Shiny)) {
            // SPEC-FRLG：喂糖后已判闪，本轮只记录现场，不进入校准历史。
            Ok(None)
        } else if lack.is_some() {
            status.map(|()| Some(timing))
        } else if is_verification {
            Ok(None)
        } else {
            history.observe(left, job.tsv)
        };
        let next = estimate
            .as_ref()
            .ok()
            .copied()
            .flatten()
            .filter(|new| *new != timing || job.mode == Mode::Continuous);
        if let ([hit], Ok(Some(_))) = (left, &estimate)
            && starter
            && let Some(point) = plan.landing(hit, (rows, frames))
        {
            self.locator.settle(point);
        }
        let mut common = None;
        if let Some(index) = located.filter(|_| hits.len() > 1) {
            let (seed, row, frame) = plan.offsets(&hits[index]).ok_or("反查超出启动表")?;
            let advances = hits[index].position.advances;
            let recent = self.locator.rounds();
            self.say(format!(
                "最近 {recent} 轮的共同偏差定出 Seed {:04X} / {advances}，索引偏差 {row:+}，帧偏差 {frame:+}",
                seed.value
            ));
            common = Some(json!({
                "candidate": index,
                "rounds": recent,
                "agreed": self.locator.region().map(|region| region.rounds),
            }));
        }
        if narrowed.is_err() {
            // 原因随停机上报，不能先报成多解。
        } else if matches!(narrowed, Ok(Standing::Shiny)) {
            // SPEC-FRLG：能力页已经报告闪光，不把实测结论写成候选推断。
        } else if starter && lack == Some(Lack::Ambiguous) {
            self.say(format!(
                "第 {} 轮{}，已有 {} 轮定不出唯一个体",
                self.round,
                Lack::Ambiguous.name(),
                self.undecided
            ));
        } else if let Some(lack) = lack {
            // 夹着其他原因时，连续的轮数不能说成都是无解。
            let mixed = self.streak.iter().any(|one| *one != Lack::NoMatch);
            self.say(format!(
                "第 {} 轮{}，{} {} 轮{}",
                self.round,
                lack.name(),
                if self.interleaved { "累计" } else { "连续" },
                self.streak.len(),
                if mixed { "没有唯一个体" } else { "" }
            ));
        } else if possibly_shiny {
            self.say("按表里 ID 复算候选含闪光，保留现场");
        } else if left.len() > 1 {
            self.say("候选有多解，保留全部帧位");
        } else if matches!(plan.offsets(&left[0]), Some((_, 0, 0))) {
            if species == plan.target_species {
                self.say("Seed、消耗帧与目标物种一致，保留现场");
            } else {
                self.say("Seed 和消耗帧已对齐，实际物种与目标不同，保留现场");
            }
        } else if let Some(adjusted) = next {
            if adjusted == timing {
                self.say("本轮保留当前时序，继续采样");
            } else {
                self.say(format!(
                    "校正后预计等待 {} ms，TV {}，F2 {}，菜单 {}",
                    adjusted.seed_ms, adjusted.waits.tv, adjusted.waits.f2, adjusted.waits.menu
                ));
            }
        } else if !is_verification && estimate.is_ok() {
            self.say("实测偏差无需调整，保留现场");
        }
        // SPEC-FRLG：喂糖后判出闪光的一轮，停止或断流之后也要写下本轮结果。这里只写盘，不按键。
        if !self.found_shiny {
            self.port.check()?;
        }
        let params = |t: Timing| {
            json!({
                "seedMs": t.seed_ms,
                "tv": t.waits.tv,
                "f2": t.waits.f2,
                "menu": t.waits.menu,
            })
        };
        let mut result = json!({
            "round": self.round,
            "appliedRows": rows,
            "appliedFrames": frames,
            "homeBufferMs": self.buffer_ms,
            "encounterNameMs":encounter_ms,
            "previousOrdinaryMs":previous_ms,
            "species": species,
            "level": header.level,
            "gender": header.gender,
            "nature": data::NATURES[header.nature as usize],
            "stats": stats,
            "overheadMs": cost,
            "f1Ms": measured.f1_ms,
            "f2Ms": measured.f2_ms,
            "candidates": candidates,
            "hitWindow": (!hits.is_empty()).then_some(windows.len()),
            "searchWindows": windows,
            "consecutiveMisses": self.streak.len(),
            "shoulder": self.shoulder,
            "measurementShoulder": measurement_shoulder,
            "estimate": next.map(params),
            "estimateError": estimate.as_ref().err(),
            "executed": params(timing),
            "actualOverheadMs": overhead,
            "actualF1Ms": actual.f1_ms,
            "actualF2Ms": actual.f2_ms,
            "searchUs": micros,
        });
        if !fed.is_empty() {
            result["candies"] = fed.into();
        }
        if let Some(common) = common {
            result["located"] = common;
        }
        if let Some(sound) = &self.sound {
            result["sound"] = sound.to_json();
        }
        // #104：可选字段，只有未经实机验证的路线才写，已验证路线的结果和旧文件一样没有这一项。
        if plan.route().unverified {
            result["unverified"] = true.into();
        }
        if let Some(lack) = lack.filter(|one| *one != Lack::NoMatch) {
            result["inconclusive"] = lack.name().into();
        }
        // `next` 为空时不会重开，这一轮之后没有按键。
        if let Some(reason) = self.explain_unread(next.is_none())? {
            result["unreadReason"] = reason.into();
        }
        let stage = if is_verification {
            "自动复测".to_owned()
        } else if self.round == 1 {
            "首轮校准".to_owned()
        } else {
            format!("第 {} 轮校准", self.round)
        };
        let file = self.port.store_round(&result)?;
        self.say(format!("{stage}完成，结果已写入 {file}"));
        // SPEC-FRLG：已判出闪光，画面留在原处，不再复核，也没有下一轮。
        if self.found_shiny {
            return Ok(None);
        }
        estimate?;
        self.port.check()?;
        Ok(next.zip(narrowed.ok()))
    }

    // #42 / 附录 C.5：记下御三家本轮的候选，返回能用来校准的那一只的序号。`applied` 是本轮生效的累计修正。
    // 调用前必须已经排除闪光。
    fn locate(&mut self, hits: &[Candidate], applied: (i32, i64)) -> Option<usize> {
        let plan = &self.job.plan;
        let points: Option<Vec<Point>> =
            hits.iter().map(|hit| plan.landing(hit, applied)).collect();
        // C.5 第 2 条：少一个候选就可能少掉真正的那一只，换算不全或超出上限的一轮整轮不参与。
        let points = points.filter(|points| self.locator.record(points));
        match hits {
            [] => None,
            // C.5 第 4 条：只有一个候选时直接用它，不需要等 3 轮。
            [_] => Some(0),
            _ if points.is_none() => {
                self.say(format!("本轮 {} 个候选，不参与定位", hits.len()));
                None
            }
            _ => self.locator.pick(&points?),
        }
    }

    // SPEC-FRLG / 附录 C.4：候选多于一只时逐颗喂神奇糖果，用每一级的能力收紧个体值，直到只剩一只。
    // 停下时仍有多只就是分不清是哪一只。`hits` 换成剩余候选，`windows` 是得到它们的搜索范围，
    // `fed` 记录每颗糖后的读数。返回画面当前停在哪里，出错时 `hits` 仍是上一步的候选。
    fn narrow(
        &mut self,
        read: Capture,
        hits: &mut Vec<Candidate>,
        windows: &mut Vec<Value>,
        fed: &mut Vec<Value>,
    ) -> Result<Standing, String> {
        let job = self.job;
        if hits.len() < 2 {
            return Ok(Standing::Stats(read));
        }
        let game = job.plan.route().game;
        let mut session = CandyBranches::new(
            game,
            read.species,
            read.nature,
            read.level,
            read.stats,
            hits.clone(),
            job.tsv,
        );
        let mut shown = read;
        loop {
            let reason = match session.outcome() {
                StepOutcome::FeedMore => None,
                // 任一候选可能是闪光时保留现场，不动这只宝可梦，由反查结果说明原因。
                StepOutcome::Unique(_) | StepOutcome::PossiblyShiny => {
                    return Ok(Standing::Stats(shown));
                }
                StepOutcome::IdenticalIvs => Some("个体值完全相同，喂糖无法区分"),
                StepOutcome::NoCandy => Some("道具页首行没有神奇糖果"),
                StepOutcome::MaxLevel => Some("已到 100 级"),
                // 缺了哪些候选无从得知，不能断定其中没有闪光，停机保留现场。
                StepOutcome::IncompleteCandidates => {
                    return Err("候选列表不完整，无法排除闪光".into());
                }
                StepOutcome::Invalid(reason) => return Err(invalid(reason)),
            };
            if let Some(reason) = reason {
                self.say(format!("停止喂糖，{reason}"));
                return Ok(match session.outcome() {
                    StepOutcome::NoCandy => Standing::Bag(shown),
                    _ => Standing::Stats(shown),
                });
            }
            let count = fed.len() + 1;
            self.say(format!(
                "喂第 {count} 颗神奇糖果，区分 {} 个候选",
                hits.len()
            ));
            let Some(evolving) = self.feed_candy()? else {
                session.mark_no_candy();
                continue;
            };
            let suffix = format!("candy{count}");
            let species = session.species(evolving);
            let page = match self.read_page(&species, Some(&suffix))? {
                Page::Read(page) => page,
                Page::Shiny => return Ok(Standing::Shiny),
                Page::Unread(species, header) => {
                    // 没读到能力也要核对等级、性格和性别，不符说明打开的不是同一只，不能据此重开。
                    if header.level != shown.level + 1 {
                        return Err(invalid(InvalidReason::LevelStepMismatch {
                            previous: shown.level,
                            actual: header.level,
                        }));
                    }
                    same_individual(header, read)?;
                    return Ok(Standing::Unread(species, header));
                }
            };
            same_individual(page.header(), read)?;
            shown = page;
            let entry = json!({"candy":count,"species":page.species,"level":page.level,
                "stats":page.stats,"evolving":evolving});
            self.port.log(Event::Search(&entry));
            fed.push(entry);
            let mut outcome = session.apply(evolving, page.level, page.stats);
            if outcome == StepOutcome::Invalid(InvalidReason::NoCandidates) {
                // 首个有解窗口里的候选都不是它，按收紧后的范围重新逐层扩窗。
                windows.clear();
                outcome = session.search_again(|min, max| {
                    job.plan.search_in_range(
                        read,
                        (min, max),
                        || self.port.check(),
                        |rows, frames| windows.push(json!({"rows":rows,"frames":frames})),
                    )
                })?;
                // 读数合法而全部窗口无解，与首次反查无解同样处理。
                if outcome == StepOutcome::Invalid(InvalidReason::NoCandidates) {
                    hits.clear();
                    return Ok(Standing::Stats(shown));
                }
            }
            if let StepOutcome::Invalid(reason) = outcome {
                return Err(invalid(reason));
            }
            *hits = session.candidates();
            self.say(format!("喂糖后剩 {} 个候选", hits.len()));
        }
    }
}

// #42：C.5 没有写一直定不出来时怎样结束。定位只看最近 12 轮，这么多轮都没有结论时，
// 说明读数、目标或设备有问题，再开下去只会用新的一轮换掉旧的一轮，因此停机保留现场，由玩家核对。
// `undecided` 是上次定出唯一个体以来分不清的轮数。
fn check_undecided(undecided: usize) -> Result<(), String> {
    if undecided < locate::ROUNDS {
        return Ok(());
    }
    Err(format!(
        "已有 {undecided} 轮分不清是哪一只，仍定不出唯一的共同偏差，请核对能力值、画面和所选方案"
    ))
}

// 喂糖后打开的须是刚捕获的那一只。
fn same_individual(header: Header, read: Capture) -> Result<(), String> {
    if (header.nature, header.gender) != (read.nature, read.gender) {
        return Err("喂糖后的性格或性别与捕获时不同，请核对队伍".into());
    }
    Ok(())
}

// 附录 C.4：读数对不上时的停机原因。
fn invalid(reason: InvalidReason) -> String {
    match reason {
        InvalidReason::LevelStepMismatch { previous, actual } => {
            format!(
                "喂糖后等级应为 {}，实际读到 {actual}，本轮不用于校准",
                previous + 1
            )
        }
        _ => "喂糖前后的能力值互相矛盾，本轮不用于校准".into(),
    }
}

// FRLG-01：只有选择连续校准后，才会在第二轮之后或收集相邻帧票数时重开。
#[test]
fn repetition_requires_the_selected_policy() {
    for round in [1, 2, 3, 12, 40] {
        for changed in [false, true] {
            assert!(!Mode::Single.restart(round, changed));
            assert_eq!(Mode::Verify.restart(round, changed), round == 1 && changed);
            assert!(Mode::Continuous.restart(round, changed));
        }
    }
}

#[test]
fn fr76_only_consecutive_inconclusive_rounds_in_continuous_mode_can_restart() {
    // 穷举五轮内唯一解、无解、分不清、没读出来的组合，含两次无解后有解再无解的原始反例。
    const KINDS: [Option<Lack>; 4] = [
        None,
        Some(Lack::NoMatch),
        Some(Lack::Ambiguous),
        Some(Lack::Unread),
    ];
    for mode in [Mode::Single, Mode::Verify, Mode::Continuous] {
        for mut code in 0..KINDS.len().pow(5) {
            let mut streak = Vec::new();
            let mut expected = Vec::new();
            for _ in 0..5 {
                let lack = KINDS[code % KINDS.len()];
                code /= KINDS.len();
                match lack {
                    Some(lack) => expected.push(lack),
                    None => expected.clear(),
                }
                let result = mode.tally(lack, &mut streak);
                assert_eq!(streak, expected);
                if lack.is_some() && (mode != Mode::Continuous || expected.len() == 3) {
                    let error = result.unwrap_err();
                    if mode == Mode::Continuous {
                        let pure = expected.iter().all(|one| *one == Lack::NoMatch);
                        assert_eq!(error.contains("连续三轮反查无解"), pure, "{error}");
                        // 停机原因要逐一写明，不能把分不清说成无解。
                        for lack in &expected {
                            assert!(error.contains(lack.name()), "{error}");
                        }
                    }
                    break;
                }
                result.unwrap();
            }
        }
    }
}
