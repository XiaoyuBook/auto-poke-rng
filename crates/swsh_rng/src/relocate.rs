//! 已知基准状态时，由少量观测找回当前位置。
//!
//! 把“从基准到第一次观测之前走了多少步”限定在一个范围内，找出与全部观测相符的步数。
//! 范围怎样定、没有候选时怎样放大，由调用方决定（设计稿第 6.7 节）。

use crate::{
    jump::offset,
    observe::{Motion, MotionClass, Sighting, motion_at},
    prng::State,
};

/// 相对基准状态的推进数范围，含两端。下界可以为负：发生器只往前走，
/// 但基准的位置可能多记了几次，真实位置因此在记账位置之前。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    lo: i64,
    hi: i64,
}

impl Window {
    /// 范围长度的上限。
    pub const MAX_LEN: u64 = 1 << 28;
    /// 两端绝对值的上限，留足加上观测次数时的余地。
    const MAX_OFFSET: i64 = 1 << 62;

    /// `lo > hi`、长度超过 [`Window::MAX_LEN`] 或端点绝对值超过 2^62 时返回 `None`。
    pub fn new(lo: i64, hi: i64) -> Option<Self> {
        let in_range = |value: i64| (-Self::MAX_OFFSET..=Self::MAX_OFFSET).contains(&value);
        // 端点检查在前，长度的减法不会溢出。
        (in_range(lo) && in_range(hi) && lo <= hi && ((hi - lo) as u64) < Self::MAX_LEN)
            .then_some(Self { lo, hi })
    }

    pub fn lo(self) -> i64 {
        self.lo
    }

    pub fn hi(self) -> i64 {
        self.hi
    }

    /// 范围内的步数个数，至少为 1。
    #[allow(clippy::len_without_is_empty)] // 范围不会为空。
    pub fn len(self) -> u64 {
        (self.hi - self.lo) as u64 + 1
    }

    pub fn contains(self, other: Self) -> bool {
        self.lo <= other.lo && other.hi <= self.hi
    }

    /// `ceil(log2(长度))`：平均要这么多次观测才能把候选减到一两个。
    fn bits(self) -> u32 {
        self.len().next_power_of_two().trailing_zeros()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelocateStatus {
    Collecting {
        /// 相符的步数个数。已分类观测还不够、没有扫描当前范围时为 `None`。
        candidates: Option<u64>,
        /// 已分类的观测数。
        known: u32,
        /// 按当前范围算出的接受门槛：`known` 达到它且恰好剩一个候选才接受。
        needed: u32,
    },
    Found {
        /// 从基准到第一次观测之前的推进数。
        offset_at_start: i64,
        /// 从基准到最后一次观测之后的推进数。
        offset_now: i64,
        /// 最后一次观测之后的状态，等于基准走 `offset_now` 步。
        current: State,
    },
    /// 当前范围内没有相符的位置：真实位置在范围外，或者观测里有误判、漏记。
    NoCandidate,
}

/// 与全部观测相符的一个位置。
#[derive(Clone, Copy, Debug)]
struct Candidate {
    offset_at_start: i64,
    current: State,
}

/// 逐次喂入观测的重定位。
#[derive(Clone, Debug)]
pub struct Relocator {
    base: State,
    window: Window,
    physical: MotionClass,
    margin_bits: u8,
    /// 全部观测的动作。放大范围时要重新比对，所以都留着。
    motions: Vec<Option<Motion>>,
    known: u32,
    /// 还没有扫描当前范围时为 `None`。
    candidates: Option<Vec<Candidate>>,
}

impl Relocator {
    /// `window` 是“从 `base` 到本次第一次观测之前”可能的推进数。`margin_bits` 是门槛比范围的
    /// 位数多出的观测数：真实位置不在范围里却恰好剩一个候选的概率，不超过 2 的 `-margin_bits` 次方。
    pub fn new(base: State, window: Window, physical: MotionClass, margin_bits: u8) -> Self {
        Self {
            base,
            window,
            physical,
            margin_bits,
            motions: Vec::new(),
            known: 0,
            candidates: None,
        }
    }

    /// 追加紧接上一次之后的一次推进。
    pub fn push(&mut self, sighting: Sighting) -> RelocateStatus {
        let motion = sighting.class.map(|class| {
            if class == self.physical {
                Motion::Physical
            } else {
                Motion::Special
            }
        });
        self.motions.push(motion);
        self.known += u32::from(motion.is_some());
        match &mut self.candidates {
            Some(candidates) => candidates.retain_mut(|candidate| {
                let fits = motion.is_none_or(|motion| motion_at(candidate.current) == motion);
                candidate.current = candidate.current.stepped();
                fits
            }),
            None => self.scan_if_ready(),
        }
        self.status()
    }

    /// 换成更大的范围，用已有的全部观测重新筛选，门槛按新范围重算。
    /// 已分类观测还不够扫描新范围时，只换范围和门槛，等观测够了再扫。
    ///
    /// # Panics
    ///
    /// 新范围没有包含原范围时。缩小或平移范围会悄悄丢掉真实位置，属于调用方的错误。
    pub fn widen(&mut self, window: Window) -> RelocateStatus {
        assert!(
            window.contains(self.window),
            "新范围 {window:?} 必须包含原范围 {:?}",
            self.window
        );
        self.window = window;
        self.candidates = None;
        self.scan_if_ready();
        self.status()
    }

    /// 首次扫描推迟到观测数不少于范围的位数：这时幸存的候选期望只有一两个，
    /// 过早扫描会得到与范围同量级的候选。
    fn scan_if_ready(&mut self) {
        if self.known < self.window.bits() {
            return;
        }
        let pattern = Pattern::new(&self.motions);
        let first = offset(self.base, self.window.lo);
        let candidates = pattern
            .matches(first, self.window.len())
            .into_iter()
            .map(|distance| {
                let offset_at_start = self.window.lo + distance as i64;
                Candidate {
                    offset_at_start,
                    current: offset(self.base, offset_at_start + self.motions.len() as i64),
                }
            })
            .collect();
        self.candidates = Some(candidates);
    }

    fn status(&self) -> RelocateStatus {
        let needed = self.window.bits() + u32::from(self.margin_bits);
        match self.candidates.as_deref() {
            Some([]) => RelocateStatus::NoCandidate,
            Some([only]) if self.known >= needed => RelocateStatus::Found {
                offset_at_start: only.offset_at_start,
                offset_now: only.offset_at_start + self.motions.len() as i64,
                current: only.current,
            },
            candidates => RelocateStatus::Collecting {
                candidates: candidates.map(|found| found.len() as u64),
                known: self.known,
                needed,
            },
        }
    }
}

/// 一段观测，按 64 位一组存放期望值和“已分类”掩码。
struct Pattern {
    words: Vec<(u64, u64)>,
    len: usize,
}

impl Pattern {
    fn new(motions: &[Option<Motion>]) -> Self {
        let mut words = vec![(0, 0); motions.len().div_ceil(64)];
        for (index, motion) in motions.iter().enumerate() {
            let (value, mask) = &mut words[index / 64];
            *value |= u64::from(*motion == Some(Motion::Special)) << (index % 64);
            *mask |= u64::from(motion.is_some()) << (index % 64);
        }
        Self {
            words,
            len: motions.len(),
        }
    }

    /// 从 `first` 起的 `positions` 个起点中，与本段观测相符的（从 0 数，升序，含互相重叠的）。
    ///
    /// 动作位分块流式生成，内存与 `positions` 无关。
    fn matches(&self, first: State, positions: u64) -> Vec<u64> {
        const BLOCK: usize = 1 << 16;
        // 每块末尾多留一段，跨块的比对不用特殊处理。多一个字供未对齐读取。
        let overlap = self.len.div_ceil(64) + 1;
        let mut bits = vec![0_u64; BLOCK / 64 + overlap];
        let mut state = first;
        let mut fill = |words: &mut [u64]| {
            for word in words {
                *word = (0..64).fold(0, |bits, index| {
                    let motion = (state.s0() ^ state.s1()) & 1;
                    state = state.stepped();
                    bits | motion << index
                });
            }
        };
        fill(&mut bits);
        let mut found = Vec::new();
        let mut start = 0;
        loop {
            let count = (positions - start).min(BLOCK as u64) as usize;
            for index in 0..count {
                let (word, shift) = (index / 64, index % 64);
                let fits = self.words.iter().enumerate().all(|(nth, (value, mask))| {
                    let low = bits[word + nth] >> shift;
                    // 先左移一位再移 63 - shift 位，shift 为 0 时也不会溢出。
                    let high = bits[word + nth + 1] << 1 << (63 - shift);
                    ((low | high) ^ value) & mask == 0
                });
                if fits {
                    found.push(start + index as u64);
                }
            }
            start += count as u64;
            if start == positions {
                return found;
            }
            bits.copy_within(BLOCK / 64.., 0);
            fill(&mut bits[overlap..]);
        }
    }
}
