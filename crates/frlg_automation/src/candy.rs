//! Issue #10 P9（附录 C.4）：喂神奇糖果后缩小反查候选的纯计算模块。
//!
//! 职责边界：仅根据首次反查候选列表、性格、捕获时读数及后续每颗糖的等级／能力／种族值
//! 收紧个体值交集并筛选候选，给出下一步判定。不触发按键、不看画面、不读时钟、不决定
//! 「仍有多只」之后的停机或重开策略。

use crate::scan::Candidate;
use frlg_rng::{
    Ivs,
    data::NATURES,
    stats::{EffortValues, StatObservation, iv_range_from_stats},
};

mod branches;
pub use branches::{CandyBranches, evolutions};

/// 宝可梦等级上限。到达 100 级后无法再喂神奇糖果。
const MAX_LEVEL: u8 = 100;

/// 努力值固定为 0（捕获后仅喂神奇糖果，不进行对战，不获得努力值）。
const ZERO_EFFORT: EffortValues = EffortValues::Constant([0; 6]);

/// 一次能力页读数：等级、六项能力值（HP / 攻击 / 防御 / 特攻 / 特防 / 速度）与当时物种的种族值。
///
/// 升级途中可能触发进化导致种族值变化，因此每次读数独立携带当时的种族值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatReading {
    pub level: u8,
    pub stats: [u16; 6],
    pub base_stats: [u8; 6],
}

/// 本轮读数不能用于校准的具体原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidReason {
    /// 性格编号超出 `0..=24`。
    InvalidNature(u8),
    /// 捕获时的初始等级超出 `1..=100`。
    InvalidInitialLevel(u8),
    /// 喂糖后等级没有正好加 1（或已到 100 级后仍收到读数）。
    LevelStepMismatch { previous: u8, actual: u8 },
    /// 单次读数或跨等级交集后，至少有一项个体值范围为空（前后读数矛盾）。
    EmptyIvRange,
    /// 按当前个体值范围筛选后，候选全部被排除。
    NoCandidates,
}

/// 每步（捕获初始读数、喂一颗糖、或调用方告知无糖）后的明确判定结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    /// 候选列表完整且只剩一只，停止喂糖，可用于校准。
    Unique(Candidate),
    /// 还有多只且个体值未全部重合、未到 100 级且仍有糖，继续喂一颗糖。
    FeedMore,
    /// 剩下的多只候选六项个体值完全相同，继续喂糖也无法区分；停止喂糖，但不算唯一。
    IdenticalIvs,
    /// 首次反查的候选列表不完整（例如被截断），不得判为唯一；停止喂糖。
    IncompleteCandidates,
    /// 调用方告知没有糖了，仍有多只；停止喂糖。
    NoCandy,
    /// 已到 100 级无法继续喂糖，仍有多只；停止喂糖。
    MaxLevel,
    /// 剩余候选里有按表里 ID 为闪光的，停止喂糖并保留现场。只由 [`CandyBranches`] 给出。
    PossiblyShiny,
    /// 等级没有正好加 1、个体值范围为空或候选全被排除，本轮读数不能用于校准。
    Invalid(InvalidReason),
}

/// 单轮捕获后的喂糖缩候选会话。
///
/// 仅保存主状态（性格、候选完整标记、当前等级、累积个体值范围、剩余候选、无糖标记与
/// 失效原因）；[`Self::outcome`] 每次按当前状态实时派生，不缓存结论（R.1）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandySession {
    nature: u8,
    complete: bool,
    level: u8,
    iv_min: Ivs,
    iv_max: Ivs,
    candidates: Vec<Candidate>,
    out_of_candy: bool,
    invalid: Option<InvalidReason>,
}

impl CandySession {
    /// 以首次反查结果与捕获时的能力读数创建会话。
    ///
    /// - `candidates`：首次反查得到的候选列表（已按捕获时的物种、等级与遭遇槽位匹配）。
    /// - `complete`：候选列表是否完整；若被截断传 `false`，本会话永远不会判为 [`StepOutcome::Unique`]。
    /// - `nature`：性格编号（`0..=24`，对应 [`frlg_rng::data::NATURES`]）。
    /// - `capture`：捕获时的等级、六项能力值与捕获物种的种族值。
    ///
    /// 构造时立即按捕获读数计算初始个体值范围并筛选 `candidates`；调用 [`Self::outcome`]
    /// 获取初始判定（一开始就只有一只且列表完整时直接返回 `Unique`，不喂糖）。
    pub fn new(
        candidates: Vec<Candidate>,
        complete: bool,
        nature: u8,
        capture: StatReading,
    ) -> Self {
        let mut session = Self {
            nature,
            complete,
            level: capture.level,
            iv_min: [0; 6],
            iv_max: [31; 6],
            candidates,
            out_of_candy: false,
            invalid: None,
        };

        let Some(nature_name) = NATURES.get(usize::from(nature)) else {
            session.candidates.clear();
            session.invalid = Some(InvalidReason::InvalidNature(nature));
            return session;
        };
        if !(1..=MAX_LEVEL).contains(&capture.level) {
            session.candidates.clear();
            session.invalid = Some(InvalidReason::InvalidInitialLevel(capture.level));
            return session;
        }

        let Some((min, max)) = single_reading_iv_range(nature_name, capture) else {
            session.iv_min = [32; 6];
            session.iv_max = [0; 6];
            session.candidates.clear();
            session.invalid = Some(InvalidReason::EmptyIvRange);
            return session;
        };

        session.iv_min = min;
        session.iv_max = max;
        // 遭遇匹配始终沿用捕获时的物种和等级，这里只按个体值范围筛选候选。
        session.candidates.retain(|c| ivs_in_range(c.ivs, min, max));
        if session.candidates.is_empty() {
            session.invalid = Some(InvalidReason::NoCandidates);
        }
        session
    }

    /// 喂一颗神奇糖果后输入新的能力读数，更新个体值交集与剩余候选，并返回本步判定。
    ///
    /// 规则（附录 C.4）：
    /// - 新等级必须正好等于上一级加 1 且不超过 100；否则本轮标记为非法，不能用于校准。
    /// - 按本次读数各自的种族值调用 [`iv_range_from_stats`]（支持中途进化），与之前的
    ///   个体值范围逐项取交集，再筛选剩余候选。
    /// - 一旦本轮已失效（`Invalid`），后续调用保持原失效原因。只有候选被排空的一种
    ///   能由 [`Self::replace_candidates`] 恢复。
    pub fn apply_reading(&mut self, reading: StatReading) -> StepOutcome {
        if let Some(reason) = self.invalid {
            return StepOutcome::Invalid(reason);
        }

        // 附录 C.4：每颗糖后等级必须正好加 1；已到 100 级也不可能再升 1 级。
        let expected_level = self.level.checked_add(1).filter(|&lv| lv <= MAX_LEVEL);
        if expected_level != Some(reading.level) {
            let reason = InvalidReason::LevelStepMismatch {
                previous: self.level,
                actual: reading.level,
            };
            self.invalid = Some(reason);
            return StepOutcome::Invalid(reason);
        }

        let Some(nature_name) = NATURES.get(usize::from(self.nature)) else {
            let reason = InvalidReason::InvalidNature(self.nature);
            self.invalid = Some(reason);
            return StepOutcome::Invalid(reason);
        };

        let Some((step_min, step_max)) = single_reading_iv_range(nature_name, reading) else {
            self.level = reading.level;
            self.iv_min = [32; 6];
            self.iv_max = [0; 6];
            self.candidates.clear();
            self.invalid = Some(InvalidReason::EmptyIvRange);
            return StepOutcome::Invalid(InvalidReason::EmptyIvRange);
        };

        let (next_min, next_max) =
            intersect_iv_ranges(self.iv_min, self.iv_max, step_min, step_max);
        self.level = reading.level;
        self.iv_min = next_min;
        self.iv_max = next_max;

        if has_empty_range(next_min, next_max) {
            self.candidates.clear();
            self.invalid = Some(InvalidReason::EmptyIvRange);
            return StepOutcome::Invalid(InvalidReason::EmptyIvRange);
        }

        // 遭遇匹配始终使用捕获时的物种与等级，喂糖只收紧个体值范围。
        self.candidates
            .retain(|c| ivs_in_range(c.ivs, next_min, next_max));
        if self.candidates.is_empty() {
            self.invalid = Some(InvalidReason::NoCandidates);
            return StepOutcome::Invalid(InvalidReason::NoCandidates);
        }

        self.outcome()
    }

    /// 调用方告知背包已没有神奇糖果，并返回当前判定。
    ///
    /// 若已唯一、已失效、候选不完整、个体值已全部重合或已到 100 级，保持原判定不变。
    pub fn mark_no_candy(&mut self) -> StepOutcome {
        self.out_of_candy = true;
        self.outcome()
    }

    /// 返回当前状态的判定结果。
    pub fn outcome(&self) -> StepOutcome {
        if let Some(reason) = self.invalid {
            return StepOutcome::Invalid(reason);
        }
        judge(
            &self.candidates,
            self.complete,
            self.level,
            self.out_of_candy,
        )
    }

    /// 候选全部被排除后，换上按 [`Self::iv_range`] 重新扩窗反查的结果并返回判定。
    ///
    /// 首次反查只保留首个有解窗口。真实个体落在更远处时，窗口里的候选会先被逐一排除，
    /// 附录 C.4 要求用收紧后的范围再反查一次。读数本身矛盾时保持失效，不接受新候选。
    pub fn replace_candidates(&mut self, candidates: Vec<Candidate>) -> StepOutcome {
        if self.invalid == Some(InvalidReason::NoCandidates) {
            self.candidates = candidates;
            self.candidates
                .retain(|c| ivs_in_range(c.ivs, self.iv_min, self.iv_max));
            if !self.candidates.is_empty() {
                self.invalid = None;
            }
        }
        self.outcome()
    }

    /// 当前剩余候选列表。
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    /// 当前累积交集后的六项个体值闭区间 `(下限, 上限)`；范围为空时至少有一项满足 `下限 > 上限`。
    pub fn iv_range(&self) -> (Ivs, Ivs) {
        (self.iv_min, self.iv_max)
    }

    /// 最近一次已接受读数的等级。
    pub fn level(&self) -> u8 {
        self.level
    }

    /// 首次反查的候选列表是否完整。
    pub fn is_complete(&self) -> bool {
        self.complete
    }
}

// 单个会话与按物种分支的会话共用同一套停止条件（R.3）。候选非空。
fn judge(candidates: &[Candidate], complete: bool, level: u8, out_of_candy: bool) -> StepOutcome {
    // 候选列表被截断时无法确认是否遗漏其他匹配项，永不得判为唯一，也不应继续浪费糖果。
    if !complete {
        return StepOutcome::IncompleteCandidates;
    }
    if let [only] = candidates {
        return StepOutcome::Unique(*only);
    }
    if all_identical_ivs(candidates) {
        return StepOutcome::IdenticalIvs;
    }
    if level >= MAX_LEVEL {
        return StepOutcome::MaxLevel;
    }
    if out_of_candy {
        return StepOutcome::NoCandy;
    }
    StepOutcome::FeedMore
}

/// 复用 `frlg_rng::stats::iv_range_from_stats` 计算单次读数在 0 努力值下的个体值范围。
/// 任一项范围为空时返回 `None`。
fn single_reading_iv_range(nature_name: &str, reading: StatReading) -> Option<(Ivs, Ivs)> {
    let obs = StatObservation {
        nature: nature_name.to_owned(),
        level: reading.level,
        stats: reading.stats,
    };
    let (min, max) = iv_range_from_stats(&[obs], reading.base_stats, &ZERO_EFFORT).ok()?;
    (!has_empty_range(min, max)).then_some((min, max))
}

/// 逐项求两个个体值闭区间的交集。
fn intersect_iv_ranges(a_min: Ivs, a_max: Ivs, b_min: Ivs, b_max: Ivs) -> (Ivs, Ivs) {
    let mut min = [0u8; 6];
    let mut max = [0u8; 6];
    for i in 0..6 {
        min[i] = a_min[i].max(b_min[i]);
        max[i] = a_max[i].min(b_max[i]);
    }
    (min, max)
}

fn has_empty_range(min: Ivs, max: Ivs) -> bool {
    (0..6).any(|i| min[i] > max[i])
}

fn ivs_in_range(ivs: Ivs, min: Ivs, max: Ivs) -> bool {
    (0..6).all(|i| (min[i]..=max[i]).contains(&ivs[i]))
}

fn all_identical_ivs(candidates: &[Candidate]) -> bool {
    let Some(first) = candidates.first() else {
        return false;
    };
    candidates.iter().skip(1).all(|c| c.ivs == first.ivs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Position;
    use frlg_rng::{data::personal, stats::stat_value};

    /// 构造测试用候选，便于指定位置与六项个体值。
    fn make_candidate(row: usize, advances: u32, method: u8, ivs: Ivs) -> Candidate {
        Candidate {
            position: Position {
                row,
                advances,
                method,
            },
            pid: (row as u32) << 16 | (advances & 0xffff),
            attempts: 1,
            gender: 0,
            ivs,
        }
    }

    /// 复用 `frlg_rng::stats::stat_value` 生成真实能力值（努力值为 0）。
    fn stats_for(base_stats: [u8; 6], ivs: Ivs, level: u8, nature: u8) -> StatReading {
        let mut stats = [0u16; 6];
        for stat in 0..6 {
            stats[stat] = stat_value(
                stat,
                base_stats[stat],
                ivs[stat],
                0,
                level,
                Some(usize::from(nature)),
            );
        }
        StatReading {
            level,
            stats,
            base_stats,
        }
    }

    /// 独立实现的第三世代 0 努力值能力公式（整数运算），用于与 `iv_range_from_stats` 对照。
    fn independent_gen3_stat(stat: usize, base: u8, iv: u8, level: u8, nature: u8) -> u16 {
        let core = ((2u32 * u32::from(base) + u32::from(iv)) * u32::from(level)) / 100;
        if stat == 0 {
            return (core + u32::from(level) + 10) as u16;
        }
        let raw = core + 5;
        let plus = usize::from(nature / 5) + 1;
        let minus = usize::from(nature % 5) + 1;
        // 性格索引按 5×5 排列（攻、防、速、特攻、特防），映射到本库六项顺序（攻=1, 防=2, 特攻=3, 特防=4, 速=5）。
        const ORDER: [usize; 5] = [1, 2, 5, 3, 4];
        let boost = ORDER[plus - 1];
        let reduce = ORDER[minus - 1];
        if boost == reduce {
            raw as u16
        } else if stat == boost {
            (raw * 110 / 100) as u16
        } else if stat == reduce {
            (raw * 90 / 100) as u16
        } else {
            raw as u16
        }
    }

    /// 独立穷举 0..=31，返回与全部读数一致的精确个体值位掩码。
    fn oracle_possible_iv_masks(readings: &[StatReading], nature: u8) -> [u32; 6] {
        let mut masks = [u32::MAX; 6];
        for reading in readings {
            for (stat, mask) in masks.iter_mut().enumerate() {
                let mut step_mask = 0u32;
                for iv in 0..32u8 {
                    if independent_gen3_stat(
                        stat,
                        reading.base_stats[stat],
                        iv,
                        reading.level,
                        nature,
                    ) == reading.stats[stat]
                    {
                        step_mask |= 1u32 << iv;
                    }
                }
                *mask &= step_mask;
            }
        }
        masks
    }

    /// 确定性伪随机数生成器（SplitMix64），免引入额外测试依赖。
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn gen_range(&mut self, upper: u64) -> u64 {
            self.next_u64() % upper
        }

        fn gen_ivs(&mut self) -> Ivs {
            let mut ivs = [0u8; 6];
            for iv in &mut ivs {
                *iv = self.gen_range(32) as u8;
            }
            ivs
        }
    }

    #[test]
    fn single_initial_candidate_is_unique_without_candy() {
        let base = personal(1, None).stats; // 妙蛙种子
        let ivs = [12, 25, 8, 31, 17, 4];
        let nature = 15; // Modest
        let c = make_candidate(10, 500, 101, ivs);
        let reading = stats_for(base, ivs, 5, nature);

        let mut session = CandySession::new(vec![c], true, nature, reading);
        assert_eq!(session.outcome(), StepOutcome::Unique(c));
        // 即使没有糖，初始唯一也不应变成 NoCandy。
        assert_eq!(session.mark_no_candy(), StepOutcome::Unique(c));

        // 100 级初始唯一也应直接返回 Unique。
        let reading_100 = stats_for(base, ivs, 100, nature);
        let session_100 = CandySession::new(vec![c], true, nature, reading_100);
        assert_eq!(session_100.outcome(), StepOutcome::Unique(c));
    }

    #[test]
    fn multiple_candidates_narrow_to_unique_including_mid_evolution() {
        // 绿毛虫 (10) 6 级捕获 -> 7 级进化成铁甲蛹 (11) -> 10 级进化成巴大蝶 (12)
        let caterpie = personal(10, None).stats;
        let metapod = personal(11, None).stats;
        let butterfree = personal(12, None).stats;
        let nature = 10; // Timid

        let true_ivs = [21, 14, 28, 31, 9, 27];
        let decoy_ivs = [22, 15, 29, 30, 8, 28];
        // 在 6 级时两者能力值相同，确保首次反查无法区分。
        let cap_true = stats_for(caterpie, true_ivs, 6, nature);
        let cap_decoy = stats_for(caterpie, decoy_ivs, 6, nature);
        assert_eq!(cap_true.stats, cap_decoy.stats);

        let c_true = make_candidate(5, 1000, 101, true_ivs);
        let c_decoy = make_candidate(5, 1001, 101, decoy_ivs);

        let mut session = CandySession::new(vec![c_true, c_decoy], true, nature, cap_true);
        assert_eq!(session.outcome(), StepOutcome::FeedMore);

        // 依次喂糖，7 级和 10 级更换进化后的种族值，直到收紧为唯一候选。
        let mut outcome = session.outcome();
        let mut lv = 6u8;
        while outcome == StepOutcome::FeedMore && lv < 30 {
            lv += 1;
            let base = if lv < 7 {
                caterpie
            } else if lv < 10 {
                metapod
            } else {
                butterfree
            };
            outcome = session.apply_reading(stats_for(base, true_ivs, lv, nature));
        }
        assert_eq!(outcome, StepOutcome::Unique(c_true));
        assert_eq!(session.candidates(), &[c_true]);
    }

    #[test]
    fn identical_ivs_with_different_seed_or_advances_stops_as_not_unique() {
        let base = personal(25, None).stats; // 皮卡丘
        let ivs = [31, 31, 31, 31, 31, 31];
        let nature = 13; // Jolly
        let reading = stats_for(base, ivs, 10, nature);

        // 不同 Seed 行
        let c1 = make_candidate(1, 500, 101, ivs);
        let c2 = make_candidate(2, 500, 101, ivs);
        let s1 = CandySession::new(vec![c1, c2], true, nature, reading);
        assert_eq!(s1.outcome(), StepOutcome::IdenticalIvs);

        // 相同 Seed 行，不同帧数
        let c3 = make_candidate(1, 501, 101, ivs);
        let s2 = CandySession::new(vec![c1, c3], true, nature, reading);
        assert_eq!(s2.outcome(), StepOutcome::IdenticalIvs);

        // 喂糖后淘汰了不同个体值的干扰项，剩下两只个体值相同但帧数不同 -> IdenticalIvs
        let other_ivs = [30, 31, 31, 31, 31, 31];
        let cap_other = stats_for(base, other_ivs, 5, nature);
        let cap_same = stats_for(base, ivs, 5, nature);
        assert_eq!(cap_other.stats, cap_same.stats);

        let c_other = make_candidate(1, 502, 101, other_ivs);
        let mut s3 = CandySession::new(vec![c1, c3, c_other], true, nature, cap_same);
        assert_eq!(s3.outcome(), StepOutcome::FeedMore);

        let mut outcome = s3.outcome();
        let mut lv = 5u8;
        while outcome == StepOutcome::FeedMore && lv < 100 {
            lv += 1;
            outcome = s3.apply_reading(stats_for(base, ivs, lv, nature));
        }
        assert_eq!(outcome, StepOutcome::IdenticalIvs);
        assert_eq!(s3.candidates(), &[c1, c3]);
    }

    #[test]
    fn out_of_candy_stops_when_multiple_candidates_remain() {
        let base = personal(4, None).stats; // 小火龙
        let nature = 3; // Adamant
        let ivs_a = [10, 10, 10, 10, 10, 10];
        let ivs_b = [11, 11, 11, 11, 11, 11];
        let cap = stats_for(base, ivs_a, 5, nature);
        assert_eq!(cap.stats, stats_for(base, ivs_b, 5, nature).stats);

        let c_a = make_candidate(0, 100, 1, ivs_a);
        let c_b = make_candidate(0, 101, 1, ivs_b);

        let mut session = CandySession::new(vec![c_a, c_b], true, nature, cap);
        assert_eq!(session.outcome(), StepOutcome::FeedMore);
        assert_eq!(session.mark_no_candy(), StepOutcome::NoCandy);
        assert_eq!(session.outcome(), StepOutcome::NoCandy);
    }

    #[test]
    fn level_99_to_100_handles_unique_identical_and_max_level() {
        // 性格 Modest (15): 攻击 ×0.9。
        // 攻击种族值 50 时，99 级 IV=7 与 IV=8 的攻击同为 99（raw=110/111 -> floor(*0.9)=99）：
        // - 若 100 级未进化（种族值仍 50），raw=112/113 -> 100/101，刚好在 100 级分开（Unique）；
        // - 若 100 级进化到攻击种族值 64，raw=140/141 -> 同为 126，100 级仍重合（MaxLevel）。
        let base_99 = [50, 50, 50, 50, 50, 50];
        let base_100_evolved = [64, 64, 64, 64, 64, 64];
        let nature = 15; // Modest (-Atk)

        let ivs_a = [15, 7, 15, 15, 15, 15];
        let ivs_b = [15, 8, 15, 15, 15, 15];
        assert_eq!(
            stats_for(base_99, ivs_a, 99, nature).stats,
            stats_for(base_99, ivs_b, 99, nature).stats
        );
        assert_eq!(
            stats_for(base_100_evolved, ivs_a, 100, nature).stats,
            stats_for(base_100_evolved, ivs_b, 100, nature).stats
        );
        assert_ne!(
            stats_for(base_99, ivs_a, 100, nature).stats,
            stats_for(base_99, ivs_b, 100, nature).stats
        );

        let c_a = make_candidate(0, 10, 101, ivs_a);
        let c_b = make_candidate(0, 11, 101, ivs_b);

        // 1) 99 升 100 仍有多只且个体值不同 -> MaxLevel
        let mut s_max = CandySession::new(
            vec![c_a, c_b],
            true,
            nature,
            stats_for(base_99, ivs_a, 99, nature),
        );
        assert_eq!(s_max.outcome(), StepOutcome::FeedMore);
        assert_eq!(
            s_max.apply_reading(stats_for(base_100_evolved, ivs_a, 100, nature)),
            StepOutcome::MaxLevel
        );
        // 到 100 级后再喂糖（传 100 或 101）必须报等级不合法。
        assert_eq!(
            s_max.apply_reading(stats_for(base_100_evolved, ivs_a, 100, nature)),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 100,
                actual: 100,
            })
        );

        // 2) 99 升 100 刚好只剩一只 -> Unique
        let mut s_uniq = CandySession::new(
            vec![c_a, c_b],
            true,
            nature,
            stats_for(base_99, ivs_a, 99, nature),
        );
        assert_eq!(s_uniq.outcome(), StepOutcome::FeedMore);
        assert_eq!(
            s_uniq.apply_reading(stats_for(base_99, ivs_a, 100, nature)),
            StepOutcome::Unique(c_a)
        );

        // 3) 99 升 100 淘汰干扰项后剩两只个体值相同 -> IdenticalIvs（优先于 MaxLevel）
        let c_a_dup = make_candidate(1, 10, 101, ivs_a);
        let mut s_ident = CandySession::new(
            vec![c_a, c_a_dup, c_b],
            true,
            nature,
            stats_for(base_99, ivs_a, 99, nature),
        );
        assert_eq!(s_ident.outcome(), StepOutcome::FeedMore);
        assert_eq!(
            s_ident.apply_reading(stats_for(base_99, ivs_a, 100, nature)),
            StepOutcome::IdenticalIvs
        );

        // 4) 初始就是 100 级且有多只不同个体值 -> MaxLevel
        let s_init_100 = CandySession::new(
            vec![c_a, c_b],
            true,
            nature,
            stats_for(base_100_evolved, ivs_a, 100, nature),
        );
        assert_eq!(s_init_100.outcome(), StepOutcome::MaxLevel);
    }

    #[test]
    fn level_unchanged_jumped_or_decreased_is_invalid() {
        let base = personal(7, None).stats; // 杰尼龟
        let nature = 0; // Hardy
        let ivs_a = [10, 10, 10, 10, 10, 10];
        let ivs_b = [11, 11, 11, 11, 11, 11];
        let cap = stats_for(base, ivs_a, 5, nature);
        let c_a = make_candidate(0, 1, 1, ivs_a);
        let c_b = make_candidate(0, 2, 1, ivs_b);

        // 等级没变（5 -> 5）
        let mut s_same = CandySession::new(vec![c_a, c_b], true, nature, cap);
        assert_eq!(
            s_same.apply_reading(stats_for(base, ivs_a, 5, nature)),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: 5,
            })
        );
        // 失效后保持粘滞，不能因后续调用恢复。
        assert_eq!(
            s_same.apply_reading(stats_for(base, ivs_a, 6, nature)),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: 5,
            })
        );
        assert_eq!(
            s_same.mark_no_candy(),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: 5,
            })
        );

        // 跳了 2 级（5 -> 7）
        let mut s_jump = CandySession::new(vec![c_a, c_b], true, nature, cap);
        assert_eq!(
            s_jump.apply_reading(stats_for(base, ivs_a, 7, nature)),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: 7,
            })
        );

        // 等级倒退（5 -> 4）
        let mut s_back = CandySession::new(vec![c_a, c_b], true, nature, cap);
        assert_eq!(
            s_back.apply_reading(stats_for(base, ivs_a, 4, nature)),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: 4,
            })
        );
    }

    #[test]
    fn contradictory_readings_and_empty_candidates_are_invalid() {
        let base = personal(133, None).stats; // 伊布
        let nature = 1; // Lonely
        let ivs_low = [0, 0, 0, 0, 0, 0];
        let ivs_high = [31, 31, 31, 31, 31, 31];
        let c_low = make_candidate(0, 1, 1, ivs_low);
        let c_mid = make_candidate(0, 2, 1, [1, 1, 1, 1, 1, 1]);

        // 1) 首轮读数合法，下一级读数对应完全不相交的个体值 -> EmptyIvRange
        let mut s_contradict = CandySession::new(
            vec![c_low, c_mid],
            true,
            nature,
            stats_for(base, ivs_low, 25, nature),
        );
        assert_eq!(s_contradict.outcome(), StepOutcome::FeedMore);
        assert_eq!(
            s_contradict.apply_reading(stats_for(base, ivs_high, 26, nature)),
            StepOutcome::Invalid(InvalidReason::EmptyIvRange)
        );
        assert!(s_contradict.candidates().is_empty());

        // 2) 单次读数本身不可能（HP = 999）-> EmptyIvRange
        let mut impossible = stats_for(base, ivs_low, 25, nature);
        impossible.stats[0] = 999;
        let s_impossible = CandySession::new(vec![c_low], true, nature, impossible);
        assert_eq!(
            s_impossible.outcome(),
            StepOutcome::Invalid(InvalidReason::EmptyIvRange)
        );

        // 3) 交集非空，但所有候选都被排除 -> NoCandidates
        let ivs_true = [2, 2, 2, 2, 2, 2];
        let cap_25 = stats_for(base, ivs_true, 25, nature);
        // 25 级时 [0;6]、[1;6]、[2;6] 可能部分落在区间内；用 5 级确保三者都在初始区间内
        let cap_5 = stats_for(base, ivs_true, 5, nature);
        let mut s_excluded = CandySession::new(vec![c_low, c_mid], true, nature, cap_5);
        assert_eq!(s_excluded.outcome(), StepOutcome::FeedMore);
        // 一直用 ivs_true 喂糖，直到 c_low 和 c_mid 全部被排除，但 iv_range 依然包含 ivs_true 非空
        let mut outcome = s_excluded.outcome();
        let mut lv = 5u8;
        while outcome == StepOutcome::FeedMore && lv < 100 {
            lv += 1;
            outcome = s_excluded.apply_reading(stats_for(base, ivs_true, lv, nature));
        }
        assert_eq!(outcome, StepOutcome::Invalid(InvalidReason::NoCandidates));
        assert!(s_excluded.candidates().is_empty());
        let (min, max) = s_excluded.iv_range();
        assert!((0..6).all(|i| min[i] <= ivs_true[i] && ivs_true[i] <= max[i]));
        let _ = cap_25;
    }

    #[test]
    fn incomplete_candidate_list_is_never_judged_unique() {
        let base = personal(1, None).stats;
        let nature = 15; // Modest
        let ivs_a = [20, 10, 15, 31, 12, 25];
        let ivs_b = [21, 11, 16, 30, 13, 24];
        let cap = stats_for(base, ivs_a, 5, nature);
        assert_eq!(cap.stats, stats_for(base, ivs_b, 5, nature).stats);

        let c_a = make_candidate(0, 1, 1, ivs_a);
        let c_b = make_candidate(0, 2, 1, ivs_b);

        // 1) 初始就只有一只，但列表不完整 -> 不得判为 Unique
        let s_one = CandySession::new(vec![c_a], false, nature, cap);
        assert_eq!(s_one.outcome(), StepOutcome::IncompleteCandidates);

        // 2) 初始多只且列表不完整 -> 即使继续喂糖缩到只剩一只，也不得判为 Unique
        let mut s_many = CandySession::new(vec![c_a, c_b], false, nature, cap);
        assert_eq!(s_many.outcome(), StepOutcome::IncompleteCandidates);
        for lv in 6..=30u8 {
            let outcome = s_many.apply_reading(stats_for(base, ivs_a, lv, nature));
            assert_eq!(outcome, StepOutcome::IncompleteCandidates);
        }
        assert_eq!(s_many.candidates(), &[c_a]);
        assert_eq!(s_many.outcome(), StepOutcome::IncompleteCandidates);

        // 3) 列表不完整但读数非法时，仍返回 Invalid
        let mut s_bad = CandySession::new(vec![c_a], false, nature, cap);
        assert_eq!(
            s_bad.apply_reading(stats_for(base, ivs_a, 7, nature)),
            StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: 7,
            })
        );
    }

    #[test]
    fn invalid_initial_nature_or_level_is_rejected() {
        let base = personal(1, None).stats;
        let ivs = [10; 6];
        let c = make_candidate(0, 1, 1, ivs);

        let s_nature = CandySession::new(vec![c], true, 25, stats_for(base, ivs, 5, 0));
        assert_eq!(
            s_nature.outcome(),
            StepOutcome::Invalid(InvalidReason::InvalidNature(25))
        );

        let s_lv0 = CandySession::new(vec![c], true, 0, stats_for(base, ivs, 0, 0));
        assert_eq!(
            s_lv0.outcome(),
            StepOutcome::Invalid(InvalidReason::InvalidInitialLevel(0))
        );

        let s_lv101 = CandySession::new(vec![c], true, 0, stats_for(base, ivs, 101, 0));
        assert_eq!(
            s_lv101.outcome(),
            StepOutcome::Invalid(InvalidReason::InvalidInitialLevel(101))
        );
    }

    /// 属性测试：随机个体、性格、起始等级、连续升级与中途进化，真实个体始终不会被排除；
    /// 同时与独立 0..=31 穷举对照，确认交集范围不漏掉任何可能值，也不多出范围外的值。
    #[test]
    fn property_true_candidate_never_excluded_and_matches_oracle_across_evolutions() {
        let mut rng = Rng(0x2026_1227_cafe_babe);
        // 包含典型三段进化、两段进化与高低种族值剧变（鲤鱼王 -> 暴鲤龙）
        let chains: [&[u16]; 6] = [
            &[1, 2, 3],       // 妙蛙种子 -> 妙蛙草 -> 妙蛙花
            &[4, 5, 6],       // 小火龙 -> 火恐龙 -> 喷火龙
            &[10, 11, 12],    // 绿毛虫 -> 铁甲蛹 -> 巴大蝶
            &[129, 130],      // 鲤鱼王 -> 暴鲤龙
            &[133, 134],      // 伊布 -> 水伊布
            &[147, 148, 149], // 迷你龙 -> 哈克龙 -> 快龙
        ];

        for trial in 0..400usize {
            let nature = rng.gen_range(25) as u8;
            let true_ivs = rng.gen_ivs();
            let start_level = (rng.gen_range(95) + 1) as u8; // 1..=95
            let max_steps = (100 - start_level).min(20);
            let steps = (rng.gen_range(u64::from(max_steps) + 1)) as u8;

            // 一半使用真实进化链，一半使用随机合成种族值序列（含中途突变）
            let chain_bases: Vec<[u8; 6]> = if trial % 2 == 0 {
                chains[trial % chains.len()]
                    .iter()
                    .map(|&sp| personal(sp, None).stats)
                    .collect()
            } else {
                (0..3)
                    .map(|_| {
                        let mut b = [0u8; 6];
                        for v in &mut b {
                            *v = (rng.gen_range(200) + 10) as u8;
                        }
                        b
                    })
                    .collect()
            };

            let evo_step_1 = if steps >= 2 {
                (rng.gen_range(u64::from(steps)) + 1) as u8
            } else {
                u8::MAX
            };
            let evo_step_2 = if steps >= 4 && evo_step_1 < steps {
                evo_step_1 + (rng.gen_range(u64::from(steps - evo_step_1)) + 1) as u8
            } else {
                u8::MAX
            };

            let base_at = |step: u8| -> [u8; 6] {
                let stage = if step >= evo_step_2 {
                    2
                } else if step >= evo_step_1 {
                    1
                } else {
                    0
                };
                chain_bases[stage.min(chain_bases.len() - 1)]
            };

            let true_cand = make_candidate(0, 100, 101, true_ivs);
            let mut candidates = vec![true_cand];
            for k in 0..8usize {
                candidates.push(make_candidate(k + 1, 200 + k as u32, 101, rng.gen_ivs()));
            }

            let initial_reading = stats_for(base_at(0), true_ivs, start_level, nature);
            let mut readings = vec![initial_reading];
            let mut session = CandySession::new(candidates, true, nature, initial_reading);

            for step in 0..=steps {
                if step > 0 {
                    let reading = stats_for(base_at(step), true_ivs, start_level + step, nature);
                    readings.push(reading);
                    let outcome = session.apply_reading(reading);
                    assert!(
                        !matches!(outcome, StepOutcome::Invalid(_)),
                        "trial={trial} step={step} unexpected invalid: {outcome:?}"
                    );
                }

                // 性质 1：真实候选始终不被排除。
                assert!(
                    session.candidates().contains(&true_cand),
                    "trial={trial} step={step} true candidate excluded"
                );

                // 性质 2：个体值范围与独立 0..=31 穷举完全一致（无漏值、无越界）。
                let (min, max) = session.iv_range();
                let oracle_masks = oracle_possible_iv_masks(&readings, nature);
                for stat in 0..6 {
                    assert_ne!(oracle_masks[stat], 0, "oracle mask empty for true IVs");
                    let mut reconstructed = 0u32;
                    for iv in min[stat]..=max[stat] {
                        reconstructed |= 1u32 << iv;
                    }
                    assert_eq!(
                        reconstructed, oracle_masks[stat],
                        "trial={trial} step={step} stat={stat} nature={nature} range={}..={}",
                        min[stat], max[stat]
                    );
                }
            }
        }
    }
}
