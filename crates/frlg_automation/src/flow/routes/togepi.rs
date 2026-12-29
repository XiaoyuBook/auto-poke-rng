//! 波克比（#10 附录 A.8、C.6）：领到的是蛋，先抓一只水面上的野生核对 Seed，对上才骑车孵化。
//!
//! 按键与等待取自 0.0.3 对照数据 `togepi*`，由 `tests/flow/togepi.rs` 逐键逐毫秒核对。
//! 未经实机验证：领蛋的站位、走到水边和骑车往返的路线都没有实机记录。看电视时自行车从背包拿，
//! 脚本按到重要道具页第 4 格，说明文字却写第 2 项，也要实机确认。
use super::{FIRE_RED, Kind, Need, PartySlot, Route, Target, Tv, grass, stationary};
use crate::{
    candy::{CandyBranches, InvalidReason, StepOutcome},
    flow::{
        Event, Fight, Flow, Key, Obtained, Tracker, invalid,
        steps::{Page, ms},
    },
    grass::{Capture, Timing},
    scan::Candidate,
};
use frlg_rng::{data, pokemon::EncounterType};
use serde_json::{Value, json};

pub(super) const LABELS: &[&str] = &["冲浪"];

/// 附录 A.8：每 2500 ms 看一次有没有上水，没有就再按 A，最多看 20 次。
const SURF_LOOKS: u32 = 20;
/// 附录 C.6：核对 Seed 最多喂 20 颗糖。
const WITNESS_CANDIES: usize = 20;
/// 骑车往返次数：蛋要走 11 × 256 步，每个来回 14 步，另加一次。
const RIDES: u32 = (11 * 256 - 1_u32).div_ceil(14) + 1;

/// 核对 Seed 用的野生。
pub(in crate::flow) static WILD: Target = Target::Wild {
    location: "Five Island Water Labyrinth",
    category: "Surfing",
    encounter: EncounterType::Surfing,
    method: 199,
};

pub(super) const TOGEPI: Route = Route {
    game: FIRE_RED,
    target: Target::Static {
        category: "Gift",
        species: 175,
        level: 5,
    },
    approach: talk,
    trigger: Key::A,
    kind: Kind::Egg,
    tv: Tv::Registered { offset: -5558 },
    offset: 157,
    party: PartySlot::Fifth,
    needs: &[
        Need::Facing("水之迷宫送蛋的人"),
        Need::Ready("队伍正好 4 只：第 5 格留给蛋，第 6 格留给核对 Seed 的野生"),
        Need::SweetScentLead,
        Need::Ready("队伍里有宝可梦会冲浪"),
        Need::MasterBallFirst,
        Need::TeachyTvOnY,
        Need::Ready("重要道具页第 2 项放自行车，不看电视时登记到 Y"),
        Need::RareCandyFirst,
    ],
    blocked: None,
    unverified: true,
};

fn talk(flow: &mut Flow<'_>) -> Result<(), String> {
    flow.tap(Key::A, 1500)?;
    flow.taps(&[(Key::B, 1500); 5])
}

/// 核对 Seed 的结论。
enum Seed {
    /// 与目标一致。
    Right,
    /// 不一致，带下一轮的时序和能力页当前显示的读数。
    Wrong(Timing, Capture),
    /// 可能是闪光，已保留现场。
    Kept,
}

// 附录 C.6：候选仍指向多个 Seed 时能不能再喂一颗，不能时返回停机原因。`fed` 是已喂的颗数。
fn may_feed(outcome: StepOutcome, fed: usize) -> Result<(), String> {
    let reason = match outcome {
        StepOutcome::Invalid(reason) => return Err(invalid(reason)),
        StepOutcome::NoCandy => "道具页首行没有神奇糖果",
        StepOutcome::MaxLevel => "已到 100 级",
        StepOutcome::IdenticalIvs => "个体值完全相同，喂糖无法区分",
        _ if fed >= WITNESS_CANDIES => "已喂满 20 颗糖",
        _ => return Ok(()),
    };
    Err(format!("{reason}，仍不能确定本轮的 Seed"))
}

impl Flow<'_> {
    /// 从触发之后到波克比孵出来。Seed 不对时不孵，直接修正下一轮。
    pub(in crate::flow) fn raise_egg(
        &mut self,
        timing: Timing,
        history: &mut Tracker<'_>,
    ) -> Result<Obtained, String> {
        self.say("已领取，等待对话结束");
        self.wait(3000)?;
        self.taps(&[(Key::B, 1500), (Key::B, 1000)])?;
        self.get_on_water()?;
        grass::sweet_scent(self)?;
        self.tap(Key::A, 0)?;
        match self.fight(&stationary::SWEET_SCENT, None)? {
            Fight::Caught(id, _) => {
                // 读取期间按野生的格子和等级核对。中途出错任务即结束，不必复原。
                self.witness = Some(&WILD);
                let seed = self.check_seed(id, timing, history)?;
                self.witness = None;
                match seed {
                    Seed::Right => {}
                    Seed::Wrong(next, shown) => return Ok(Obtained::Reseed(next, shown)),
                    Seed::Kept => return Ok(Obtained::Kept),
                }
            }
            Fight::Shiny => return Ok(Obtained::Kept),
            Fight::Fled => return Err("未捕获，对方已逃跑".into()),
            Fight::Missed(reason) => return Err(reason.into()),
        }
        self.hatch()?;
        Ok(Obtained::Mon(self.job.plan.target_species, None))
    }

    // 推住左摇杆一段时间再回中。只能在 released 里用。
    fn push(&mut self, y: u8, hold_ms: u64) -> Result<(), String> {
        self.port.check()?;
        self.port.tilt(y)?;
        self.port.wait_until(self.port.now() + ms(hold_ms))?;
        self.port.tilt(128)
    }

    // 从送蛋的人面前走到水边上水。
    fn get_on_water(&mut self) -> Result<(), String> {
        self.released(|flow| flow.push(255, 1500))?;
        self.wait(300)?;
        self.taps(&[(Key::A, 1200), (Key::A, 2000)])?;
        for _ in 0..SURF_LOOKS {
            self.tap(Key::A, 0)?;
            // AUT.3：只看每次等待的末尾，更早的画面还在对话或转场。
            let due = self.port.now() + ms(2500);
            self.port.wait_until(due - ms(300))?;
            // 识图慢的机器一帧就要几百毫秒，留够时间看到两张不同的新帧。
            let afloat = self.see(
                "",
                1300,
                |port| Ok((port.score("冲浪")? > 95).then_some(())),
            )?;
            self.port.wait_until(due)?;
            if afloat.is_some() {
                return Ok(());
            }
        }
        Err("未确认已在水面上，请检查站位和冲浪".into())
    }

    // 附录 C.6：读末位的野生并反查，候选都指向同一个 Seed 就算确认，不要求帧数唯一。
    // 不够就喂糖重读。没有候选或喂满 20 颗仍指向多个 Seed 时停机。
    fn check_seed(
        &mut self,
        id: u16,
        timing: Timing,
        history: &mut Tracker<'_>,
    ) -> Result<Seed, String> {
        self.say("正在读取野生，核对本轮的 Seed");
        self.select_menu(1, 1)?;
        // 读野生时能力没读出来由 `read_page` 报错停机，这里只会是读到或出闪。
        let Page::Read(read) = self.read_page(&[id], None)? else {
            return Ok(Seed::Kept);
        };
        let plan = &self.job.plan;
        self.port.log(Event::Search(&json!({"seedCheck":true,
            "species":read.species,"level":read.level,"gender":read.gender,
            "nature":read.nature,"stats":read.stats})));
        let mut hits = plan.search_witness(&WILD, read, || self.port.check())?;
        let mut fed = Vec::new();
        let narrowed = self.agree_on_seed(read, &mut hits, &mut fed);
        let row = hits
            .iter()
            .filter_map(|hit| plan.offsets(hit))
            .map(|(_, row, _)| row)
            .min_by_key(|row| row.abs());
        let seeds = self.seeds(&hits);
        self.say(format!(
            "核对 Seed，{} 个候选指向 {} 个 Seed",
            hits.len(),
            seeds.len()
        ));
        // SPEC-FRLG：先写完本轮的读数和结论，再停机或重开。Seed 对上时由孵出后的结果记录。
        let verdict = match (&narrowed, row) {
            (Err(reason), _) => Err(reason.clone()),
            (Ok(None), _) => Ok(None),
            (Ok(Some(_)), Some(0)) => {
                self.say("Seed 与目标一致，开始孵蛋");
                return Ok(Seed::Right);
            }
            (Ok(Some(_)), Some(row)) => {
                self.say(format!("Seed 索引偏差 {row:+}，这颗蛋不是目标，不孵化"));
                history.observe_seed(row).map(Some)
            }
            (Ok(Some(_)), None) => Err("核对 Seed 的野生反查无解".into()),
        };
        self.store_seed_check(read, &hits, fed, timing, &verdict)?;
        // SPEC-FRLG：喂糖后能力页已判闪，写完核对结果即保留现场，录像中断不改变结论。
        if self.found_shiny {
            return Ok(Seed::Kept);
        }
        self.port.check()?;
        match (verdict?, narrowed?) {
            (Some(next), Some(shown)) => Ok(Seed::Wrong(next, shown)),
            _ => {
                self.say("按表里 ID 复算候选含闪光，保留现场");
                Ok(Seed::Kept)
            }
        }
    }

    // 候选涉及的 Seed，不重复。
    fn seeds(&self, hits: &[Candidate]) -> Vec<u16> {
        let plan = &self.job.plan;
        let mut all: Vec<_> = hits
            .iter()
            .filter_map(|hit| plan.offsets(hit))
            .map(|(seed, _, _)| seed.value)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    // 逐颗喂糖，直到候选只剩一个 Seed，返回能力页当前显示的读数。候选可能是闪光时返回 None。
    // `hits` 换成剩余候选，`fed` 记录每颗糖后的读数。
    fn agree_on_seed(
        &mut self,
        read: Capture,
        hits: &mut Vec<Candidate>,
        fed: &mut Vec<Value>,
    ) -> Result<Option<Capture>, String> {
        let job = self.job;
        let mut session = CandyBranches::new(
            job.plan.route().game,
            read.species,
            read.nature,
            read.level,
            read.stats,
            hits.clone(),
            job.tsv,
        );
        let mut shown = read;
        loop {
            if hits.is_empty() {
                return Err("核对 Seed 的野生反查无解".into());
            }
            let outcome = session.outcome();
            // SPEC-FRLG：可能是闪光时保留现场，不喂糖也不重开。
            if outcome == StepOutcome::PossiblyShiny {
                return Ok(None);
            }
            if self.seeds(hits).len() == 1 {
                return Ok(Some(shown));
            }
            may_feed(outcome, fed.len())?;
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
            let Page::Read(page) = self.read_page(&species, Some(&suffix))? else {
                return Ok(None);
            };
            if (page.nature, page.gender) != (read.nature, read.gender) {
                return Err("喂糖后的性格或性别与捕获时不同，请核对队伍".into());
            }
            shown = page;
            fed.push(
                json!({"candy":count,"species":page.species,"level":page.level,
                "stats":page.stats,"evolving":evolving}),
            );
            // 附录 C.6：搜索范围不再扩大，候选排空就是无解。
            match session.apply(evolving, page.level, page.stats) {
                StepOutcome::Invalid(InvalidReason::NoCandidates) => hits.clear(),
                StepOutcome::Invalid(reason) => return Err(invalid(reason)),
                _ => *hits = session.candidates(),
            }
            self.say(format!("喂糖后剩 {} 个候选", hits.len()));
        }
    }

    // 字段与正常一轮的结果同名，另以 seedCheck 标明读的是核对用的野生。
    fn store_seed_check(
        &mut self,
        read: Capture,
        hits: &[Candidate],
        fed: Vec<Value>,
        timing: Timing,
        verdict: &Result<Option<Timing>, String>,
    ) -> Result<(), String> {
        let plan = &self.job.plan;
        let candidates: Vec<_> = hits
            .iter()
            .filter_map(|hit| Some((hit, plan.offsets(hit)?)))
            .map(|(hit, (seed, row, frames))| {
                json!({
                    "seed": format!("{:04X}", seed.value),
                    "advances": hit.position.advances,
                    "method": hit.position.method,
                    "rowDelta": row,
                    "frameDelta": frames,
                    "ivs": hit.ivs,
                })
            })
            .collect();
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
            "seedCheck": true,
            "species": read.species,
            "level": read.level,
            "gender": read.gender,
            "nature": data::NATURES[read.nature as usize],
            "stats": read.stats,
            "candidates": candidates,
            "candies": fed,
            "executed": params(timing),
            "estimate": verdict.as_ref().ok().copied().flatten().map(params),
            "estimateError": verdict.as_ref().err(),
        });
        if plan.route().unverified {
            result["unverified"] = true.into();
        }
        let file = self.port.store_round(&result)?;
        self.say(format!("核对 Seed 完成，结果已写入 {file}"));
        Ok(())
    }

    // 从能力页退回地图，上岸骑车来回走，直到蛋孵出来。约十分钟，途中可随时停止。
    fn hatch(&mut self) -> Result<(), String> {
        self.taps(&[(Key::B, 1500); 5])?;
        self.released(|flow| flow.push(0, 200))?;
        self.wait(850)?;
        if self.job.plan.tv() {
            // 快捷键给了电视，自行车从重要道具页拿。
            self.select_menu(1, 2)?;
            self.taps(&[
                (Key::A, 1500),
                (Key::Right, 1500),
                (Key::Down, 500),
                (Key::Down, 500),
                (Key::Down, 500),
                (Key::A, 500),
                (Key::A, 1500),
            ])?;
        } else {
            self.tap(Key::Y, 1000)?;
        }
        self.released(|flow| {
            for _ in 0..RIDES {
                flow.push(0, 1300)?;
                flow.wait(300)?;
                flow.push(255, 1300)?;
            }
            Ok(())
        })?;
        self.wait(500)?;
        self.taps(&[(Key::B, 12000), (Key::B, 1500), (Key::B, 1500)])
    }
}

// 附录 A.8、C.6：骑车 203 个来回，核对 Seed 最多喂 20 颗糖。
#[test]
fn rides_and_candies_follow_the_appendix() {
    assert_eq!(RIDES, 203);
    for fed in 0..30 {
        let more = may_feed(StepOutcome::FeedMore, fed);
        assert_eq!(more.is_ok(), fed < 20, "{fed}");
        for outcome in [
            StepOutcome::NoCandy,
            StepOutcome::MaxLevel,
            StepOutcome::IdenticalIvs,
            StepOutcome::Invalid(InvalidReason::NoCandidates),
        ] {
            assert!(may_feed(outcome, fed).is_err());
        }
    }
}
