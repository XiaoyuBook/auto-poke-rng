//! 自动定点运行器。运行参数、视觉模板与脚本在准入时冻结，筛选和 Delay 在轮次边界冻结。

mod candidate;
mod capture;
mod eye;
mod frozen;
mod judgment;
pub(crate) mod park;
mod provider;
mod reverse;
mod round;
mod search;
mod timing;

#[cfg(test)]
mod tests;

use crate::ports::AutomationContext;
use bdsp_ledger::{
    Candidate, CandidateRef, EvidenceItem, Phase, RoundFrozen, RoundKey, RoundOutcome, StopCode,
    Suggestion, SyncSource,
};
use bdsp_rng::{
    SeedPair64,
    blink::{AdvAnchor, TRACKING_PERIOD_SEC},
};
use search::SearchBatch;

// SPEC-09：保留运行器的估算入口，样本状态与估算共用借用历史的适配层。
pub use crate::delay::estimate_delay;

pub use frozen::{HuntOcrRegions, HuntPreparation, HuntRecipe, HuntRunFrozen, HuntSeedTemplate};
pub use park::{
    builtin_advance, builtin_reverse as builtin_park_reverse, builtin_seed as builtin_park_seed,
};
pub use provider::{
    RoundConfigProvider, StoreRoundConfigProvider, delay_bucket, delay_bucket_for_species,
    delay_policy,
};

const OCR_MIN_CONFIDENCE: f64 = 0.6;

/// 同步驱动一次定点自动化。调用者为该运行提供独占准入令牌和设备代数。
pub struct HuntRunner<'a> {
    frozen: HuntRunFrozen,
    provider: &'a dyn RoundConfigProvider,
}

#[derive(Default)]
struct HuntGuard {
    consecutive_capture_failures: u32,
    same_seed_empty_streak: Option<(SeedPair64, u32)>,
    rescued_this_round: bool,
    // SPEC-21: 重开若测回同一 Seed 和筛选，复用上一张原表数据，轮次状态独立。
    batch: Option<SearchBatch>,
    /// SPEC-38：自动找到的眼睛在后续轮次继续使用。
    eyes: eye::Eyes,
    /// SPEC-43：实测的过帧速度在后续轮次继续使用。
    dex: DexSpeed,
}

/// 翻图鉴的实测速度。
#[derive(Clone, Copy, Debug)]
struct DexSpeed {
    /// 实际推进量与估计值之比。
    scale: f64,
    /// 刚翻完、尚未校正的一段。
    pending: Option<Flipped>,
}

impl DexSpeed {
    /// SPEC-43：校正得出实际推进了多少，按它修正下一段的估计。`npc` 为附近会动的人数。
    /// 返回扣除自然流逝后的实际推进量，没有待核对的一段时为 `None`。
    fn learn(&mut self, now: &AdvAnchor, npc: u8) -> Option<u64> {
        let run = self.pending.take()?;
        let ticks = (now.measured_at_sec - run.started_sec) / TRACKING_PERIOD_SEC;
        let idle = ticks.max(0.0) * (f64::from(npc) + 1.0);
        let moved = now.advances.checked_sub(run.from)? as f64 - idle;
        // 不足一遍全国图鉴时误差占比太大。偏离过多是认错了位置，不能采用。
        let scale = moved / run.frames as f64;
        if run.frames >= 7_500 && (0.2..=4.0).contains(&scale) {
            self.scale = scale;
        }
        Some(moved.max(0.0) as u64)
    }
}

impl Default for DexSpeed {
    fn default() -> Self {
        Self {
            scale: 1.0,
            pending: None,
        }
    }
}

/// 一段过帧开始时的帧数和时刻，以及按估计值合计的推进量。
#[derive(Clone, Copy, Debug)]
struct Flipped {
    from: u64,
    started_sec: f64,
    frames: u64,
}

struct HuntRound<'a, 'run, 'ctx> {
    runner: &'a HuntRunner<'run>,
    ctx: &'a AutomationContext<'ctx>,
    key: &'a RoundKey,
    frozen: &'a RoundFrozen,
    phase: Phase,
    search_count: u32,
    snapshot_id: Option<String>,
    parent_snapshot_id: Option<String>,
    sync_active: bool,
    locked_target: Option<(u64, SyncSource)>,
    /// 主机的放大可能还开着。测种和校正时会打开，等触发帧时确认退出后才为 `false`。
    zoomed: bool,
    eyes: eye::Eyes,
    dex: DexSpeed,
}

#[derive(Clone, Copy)]
struct Position {
    seed: SeedPair64,
    anchor: AdvAnchor,
}

struct Selection {
    candidate: Candidate,
    trigger: u64,
}

#[allow(clippy::large_enum_variant)]
enum RoundFlow {
    Next(Terminal),
    Stop(Terminal),
}

struct Terminal {
    code: StopCode,
    outcome: RoundOutcome,
    title: &'static str,
    detail: String,
    evidence: Vec<EvidenceItem>,
    candidate_ids: Vec<String>,
    candidate_refs: Vec<CandidateRef>,
    suggestions: Vec<Suggestion>,
    frame_preserved: Option<bool>,
}
