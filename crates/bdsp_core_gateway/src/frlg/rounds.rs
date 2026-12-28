//! 火红叶绿运行的轮次记录。每轮结束时向珍钻共用的会话账本写一条，查询、清理和导出都走 `records.*`。
//!
//! 只旁听流程已有的事件和结果，不向流程返回任何东西：写不进去时只留一条日志，
//! 按键、时刻、停机与重开的判断都与不写记录时相同。
use super::{CoreGateway, RunGate};
use bdsp_ledger::{
    DelayStrategy, FrlgLag, FrlgRound, FrlgSound, RoundFrozen, RoundKey, RoundOutcome,
    RoundSummary, TaskKind,
};
use frlg_automation::{
    flow::{Event, Kind, Lag},
    grass::Plan,
    sound::SoundOutcome,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

/// 一轮进行中攒下的内容，结束时补上结论再写。
#[derive(Clone)]
struct Draft {
    round: u64,
    /// Unix epoch 毫秒。
    started_at: u64,
    candidates: u32,
    /// 本轮结果能否说明为什么重开。没有结果时缺省。
    verdict: Option<String>,
    body: FrlgRound,
}

struct Active {
    now: Draft,
    /// 已决定重开、下一轮还没有开始按键的一轮。在这段时间停下时，原因归这一轮，不另记空的一轮，
    /// 与按键记录的归属相同（`KeyLog::save`）。
    previous: Option<Draft>,
}

/// 一次运行的轮次记录。
pub(super) struct Rounds {
    /// 与 `frlg.run` 返回的运行编号相同，会话内不重复。
    run_id: String,
    species: u16,
    /// 孵蛋。唯一的战斗是核对 Seed 用的水面野生，不是目标。
    egg: bool,
    /// 结果文件路径以它为起点。
    root: PathBuf,
    /// 没有进行中内容的空白一轮，换轮时照此重置。
    blank: FrlgRound,
    active: RefCell<Active>,
}

impl Draft {
    fn new(round: u64, body: FrlgRound) -> Self {
        Self {
            round,
            started_at: crate::wall_ms(),
            candidates: 0,
            verdict: None,
            body,
        }
    }
}

// 结果文件里的结论说明为什么重开。读数合法而没有候选时结果里没有单独的字段。
fn verdict(result: &Value) -> String {
    if result["seedCheck"] == true {
        return "Seed 与目标不一致".into();
    }
    match result["inconclusive"].as_str() {
        Some(reason) => reason.into(),
        None if result["candidates"].as_array().is_some_and(Vec::is_empty) => "反查无解".into(),
        None => "普通个体".into(),
    }
}

// 反查定出的 Seed 与帧数。只剩一个候选，或由最近几轮的共同偏差定出一个时两项都有。
// 几个候选同属一个 Seed 时只有 Seed 是确定的，其余多解不挑一个充数。
// 孵蛋核对 Seed 时读的是水面的野生，它比蛋晚遇到，帧数不能和目标相比，只取 Seed。
fn found(result: &Value) -> (Option<String>, Option<u64>) {
    let hits = result["candidates"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let picked = match hits {
        [only] => Some(only),
        _ => result["located"]["candidate"]
            .as_u64()
            .and_then(|index| hits.get(index as usize)),
    };
    let seed = |hit: &Value| hit["seed"].as_str().map(str::to_owned);
    match (picked, hits) {
        (Some(hit), _) if result["seedCheck"] == true => (seed(hit), None),
        (Some(hit), _) => (seed(hit), hit["advances"].as_u64()),
        (None, [first, rest @ ..]) if rest.iter().all(|hit| hit["seed"] == first["seed"]) => {
            (seed(first), None)
        }
        _ => (None, None),
    }
}

impl Rounds {
    /// `root` 是火红叶绿数据目录。此时处于第 0 轮，即首轮检查与测量。
    pub(super) fn new(run_id: &str, plan: &Plan, root: PathBuf) -> Self {
        let route = plan.route();
        let (category, location) = route.target.place();
        let blank = FrlgRound {
            game: route.game.into(),
            category: category.into(),
            location: location.map(str::to_owned),
            target_seed: format!("{:04X}", plan.target_seed().value),
            target_advances: plan.target_advances() as u64,
            unverified: route.unverified,
            retries: 0,
            retry_reason: None,
            detail: String::new(),
            seed: None,
            advances: None,
            sound: None,
            lag: None,
            result_file: None,
        };
        Self {
            run_id: run_id.into(),
            species: plan.target_species,
            egg: route.kind == Kind::Egg,
            root,
            active: RefCell::new(Active {
                now: Draft::new(0, blank.clone()),
                previous: None,
            }),
            blank,
        }
    }

    /// 进入第 `round` 轮。编号不变表示本轮作废重来，`noted` 是流程最近写下的说明，即作废原因。
    fn enter(&self, round: u64, noted: Option<String>) {
        let mut active = self.active.borrow_mut();
        let mut next = Draft::new(round, self.blank.clone());
        let old = &active.now;
        if old.round == round {
            // 作废的一轮与重来的一轮同属一条记录，历时从头算起，判闪结论和读数只留最后一次的。
            next.started_at = old.started_at;
            next.body.retries = old.body.retries.saturating_add(1);
            next.body.retry_reason = noted;
            active.now = next;
        } else {
            let old = std::mem::replace(&mut active.now, next);
            // 第 0 轮只是测量，进入第 1 轮后不单独留记录。
            active.previous = (old.round > 0).then_some(old);
        }
    }

    fn listen(&self, event: Event<'_>) {
        let now = &mut self.active.borrow_mut().now;
        match event {
            // 随后的分数可能因停止或断流出不来，不能写成没有结论。
            Event::Heard => now.body.sound = Some(FrlgSound::Heard),
            Event::Sound(result) => {
                now.body.sound = Some(match result.outcome {
                    SoundOutcome::Heard => FrlgSound::Heard,
                    SoundOutcome::NotHeard => FrlgSound::NotHeard,
                    SoundOutcome::Inconclusive { .. } => FrlgSound::Unclear,
                });
            }
            Event::Lag(result) => {
                if result.is_none() {
                    now.body.sound = None;
                }
                now.body.lag = result.map(|lag| match lag {
                    Lag::Shiny => FrlgLag::Shiny,
                    Lag::Clear => FrlgLag::Clear,
                    Lag::Unused => FrlgLag::Unused,
                    Lag::Unreliable => FrlgLag::Unreliable,
                });
            }
            Event::State(_)
            | Event::Shiny(_)
            | Event::Warning(_)
            | Event::Seen { .. }
            | Event::Timing(_)
            | Event::Search(_) => {}
        }
    }

    fn result(&self, result: &Value) {
        let now = &mut self.active.borrow_mut().now;
        now.candidates = result["candidates"]
            .as_array()
            .map_or(0, |hits| hits.len() as u32);
        (now.body.seed, now.body.advances) = found(result);
        now.verdict = Some(verdict(result));
    }

    fn stored(&self, file: &Path) {
        // 路径只供查看，统一写成 `/`，与系统无关。
        let path = file.strip_prefix(&self.root).unwrap_or(file);
        let parts: Vec<_> = path.iter().map(|part| part.to_string_lossy()).collect();
        self.active.borrow_mut().now.body.result_file = Some(parts.join("/"));
    }

    fn summary(&self, mut draft: Draft, outcome: RoundOutcome, detail: String) -> RoundSummary {
        // 孵蛋时排除闪光的是那只野生，写在这一轮里会被当成蛋的结论。只有它自己判出闪光、
        // 流程因此停下时才留下。
        if self.egg {
            draft.body.sound = draft.body.sound.filter(|sound| *sound == FrlgSound::Heard);
            draft.body.lag = draft.body.lag.filter(|lag| *lag == FrlgLag::Shiny);
        }
        RoundSummary {
            key: RoundKey::new(&self.run_id, u32::try_from(draft.round).unwrap_or(u32::MAX)),
            started_at: draft.started_at,
            ended_at: Some(crate::wall_ms()),
            kind: TaskKind::Frlg,
            outcome,
            seed0: None,
            seed1: None,
            locked_adv: None,
            // 火红叶绿没有 Delay，只有物种有意义，界面据 `kind` 不显示其余各项。
            frozen: RoundFrozen {
                delay: 0,
                delay_revision: None,
                strategy: DelayStrategy::Fixed,
                species: self.species,
                target: None,
                script_wait_frames: 0,
                shiny_threshold_sec: None,
            },
            candidate_count: draft.candidates,
            snapshot_id: None,
            warnings: Vec::new(),
            actual_delay: None,
            research_count: 0,
            frlg: Some(FrlgRound {
                detail,
                ..draft.body
            }),
        }
    }
}

/// 运行怎样结束。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    /// 流程自己跑完，含判出闪光。
    Completed,
    Failed,
    Stopped,
}

impl RunGate<'_> {
    /// 转发流程事件。下一轮的时序在它第一次按键之前给出，此时上一轮确已重开，写下它的记录。
    pub(super) fn note_round(&self, gateway: &CoreGateway, event: Event<'_>) {
        let Some(rounds) = &self.rounds else { return };
        rounds.listen(event);
        if !matches!(event, Event::Timing(_)) {
            return;
        }
        let previous = rounds.active.borrow_mut().previous.take();
        if let Some(draft) = previous {
            let reason = draft.verdict.clone().unwrap_or_else(|| "普通个体".into());
            let detail = format!("{reason}，已重开下一轮");
            write(
                gateway,
                rounds.summary(draft, RoundOutcome::NotShiny, detail),
            );
        }
    }

    pub(super) fn enter_record(&self, round: u64) {
        if let Some(rounds) = &self.rounds {
            rounds.enter(round, self.outcome.text.borrow().clone());
        }
    }

    pub(super) fn record_result(&self, result: &Value) {
        if let Some(rounds) = &self.rounds {
            rounds.result(result);
        }
    }

    pub(super) fn record_file(&self, file: &Path) {
        if let Some(rounds) = &self.rounds {
            rounds.stored(file);
        }
    }

    /// 写下最后一轮，`ended` 是停机说明。须在手柄归中之后、发布终态之前调用。
    pub(super) fn record_end(&self, gateway: &CoreGateway, end: End, ended: &str) {
        let Some(rounds) = &self.rounds else { return };
        let draft = {
            let mut active = rounds.active.borrow_mut();
            active.previous.take().unwrap_or_else(|| active.now.clone())
        };
        // SPEC-FRLG / R.3：是否出闪只取运行的结论，与通知一致。之后的停止或故障已由收尾追加在 `ended` 里，不改写结论。
        let outcome = match end {
            _ if self.outcome.shiny.get() => RoundOutcome::Shiny,
            End::Completed => RoundOutcome::Stopped,
            End::Failed => RoundOutcome::Failed,
            End::Stopped => RoundOutcome::UserStopped,
        };
        write(gateway, rounds.summary(draft, outcome, ended.to_owned()));
    }
}

// 写不进去时只留一条日志，流程照常。
fn write(gateway: &CoreGateway, summary: RoundSummary) {
    let RoundKey { run_id, round } = summary.key.clone();
    match gateway.ledger.record_round(summary) {
        Ok(()) => gateway.emit(json!({"type":"records.added", "runId":run_id, "round":round})),
        Err(cause) => {
            gateway.publish_frlg_warning(format!("第 {round} 轮的轮次记录没有写入，{cause}"));
        }
    }
}

// 游走一轮里会打几场。后一场还没有结论就停下时，不能把前一场的声音和时差写成它的。
#[test]
fn a_new_battle_drops_the_verdicts_of_the_last_one() {
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    let plan = Plan::new(&summary, &Default::default()).unwrap();
    let rounds = Rounds::new("1", &plan, PathBuf::new());
    let verdicts = || {
        let body = &rounds.active.borrow().now.body;
        (body.sound, body.lag)
    };
    let unclear = frlg_automation::sound::WindowEvaluation::unclear("录音设备已断开");
    rounds.listen(Event::Lag(None));
    rounds.listen(Event::Sound(&unclear));
    rounds.listen(Event::Lag(Some(Lag::Unreliable)));
    assert_eq!(
        verdicts(),
        (Some(FrlgSound::Unclear), Some(FrlgLag::Unreliable))
    );
    rounds.listen(Event::Lag(None));
    assert_eq!(verdicts(), (None, None));
    // 听到了但分数没出来就停下，仍写听到。
    rounds.listen(Event::Heard);
    assert_eq!(verdicts(), (Some(FrlgSound::Heard), None));
}

// SPEC-FRLG：孵蛋途中只对核对 Seed 的野生听声音，不能当成蛋的判闪结论。
#[cfg(test)]
fn egg_summary(sound: FrlgSound, outcome: RoundOutcome) -> RoundSummary {
    let mut summary = super::sample_summary();
    summary.game = "fr_nx2".into();
    summary.method = "Static 1".into();
    summary.location.clear();
    summary.category = "Gift".into();
    summary.species_id = 175;
    let plan = Plan::new(&summary, &Default::default()).unwrap();
    let rounds = Rounds::new("1", &plan, PathBuf::new());
    assert!(rounds.egg);
    let mut draft = rounds.active.borrow().now.clone();
    draft.body.sound = Some(sound);
    rounds.summary(draft, outcome, String::new())
}

#[test]
fn egg_omits_witness_sound_without_a_shiny() {
    for sound in [FrlgSound::NotHeard, FrlgSound::Unclear] {
        let summary = egg_summary(sound, RoundOutcome::NotShiny);
        assert!(summary.frlg.as_ref().unwrap().sound.is_none());
        assert!(
            serde_json::to_value(&summary).unwrap()["frlg"]
                .get("sound")
                .is_none()
        );
    }
}

#[test]
fn egg_keeps_the_shiny_witness_sound() {
    let summary = egg_summary(FrlgSound::Heard, RoundOutcome::Shiny);
    assert_eq!(summary.outcome, RoundOutcome::Shiny);
    assert_eq!(summary.frlg.as_ref().unwrap().sound, Some(FrlgSound::Heard));
    assert_eq!(
        serde_json::to_value(&summary).unwrap()["frlg"]["sound"],
        "heard"
    );
}
