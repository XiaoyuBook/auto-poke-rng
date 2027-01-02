//! 由连续的动作观测求出发生器状态。
//!
//! 设第 0 次观测之前的状态是 S（128 位），极性是 λ（1 位，A 类是物理动作时为 0）。
//! 第 p 次推进看到的类别 c（A 为 0，B 为 1）给出一条 GF(2) 线性方程：
//! `w · T^p · S ⊕ λ = c`，w 取出动作位，T 是步进。分不清的观测不产生方程，但 p 照常递增。
//!
//! 保证与不保证的范围见设计稿第 6.6 节。要点：求解器能发现类别看错，
//! 发现不了落在最后几次的漏记或多记，后者由观测闭环负责。

use std::sync::OnceLock;

use crate::{
    gf2::{
        Culprit, Elimination, Equation, MOTION_ROW, Matrix128, UNKNOWNS, from_bits, invert_rows,
        pull_back,
    },
    jump::jump,
    observe::{Motion, MotionClass, Sighting},
    prng::State,
};

/// 接受门槛。冗余是“可由其他方程推出、且取值相符”的方程数，即超出求解所需的验证次数。
///
/// 两个数是正确性参数，调低会直接放进错误的结果。单次误判最坏要到第 12 个冗余观测才暴露，
/// 所以门槛必须明显大于 12。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolverConfig {
    /// 观测之间没有矛盾时的门槛。
    pub accept_redundancy: u16,
    /// 剔除一次误判之后的门槛。剔除要在几百条方程里挑一条，相当于多看了几百个候选解，门槛更高。
    pub repair_redundancy: u16,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            accept_redundancy: 32,
            repair_redundancy: 44,
        }
    }
}

/// 求解的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Solved {
    /// 最后一次观测之后的状态。序列有代数保证，位置的可信程度取决于观测计数。
    pub current: State,
    /// 哪一类是物理动作。
    pub physical: MotionClass,
    pub redundancy: u16,
    /// 解所依据的观测数：窗口内已分类的观测，不含被剔除的那一次。
    pub used: u32,
    /// 被判为误判而剔除的那一次，是新建或断点之后的第几次推进（从 0 数）。
    pub corrected: Option<u32>,
    /// 因矛盾被舍弃的更早观测数，含分不清的。
    pub discarded: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveStatus {
    Collecting {
        /// 窗口内已分类的观测数。
        known: u32,
        /// 方程组的秩，满秩是 129。
        rank: u8,
        /// 冗余。有待定矛盾时按去掉一条之后计算。
        redundancy: u16,
        /// 窗口内有矛盾，还不能断定是哪一次看错了，或者断定了但冗余还不够。
        pending_conflict: bool,
    },
    Confirmed(Solved),
    /// 满足了接受条件，但解出的是全零状态。观测恒为同一类时就会这样，说明分类没有区分力，
    /// 不算确认。
    Degenerate,
}

/// 窗口内一条已分类的观测。
#[derive(Clone, Copy)]
struct Observed {
    /// 新建或断点之后的第几次推进。
    position: u32,
    equation: Equation,
}

/// 逐次喂入观测的求解器。
#[derive(Clone)]
pub struct SeedSolver {
    config: SolverConfig,
    /// 新建或断点以来的推进数，含分不清的和已舍弃的。
    advances: u32,
    /// 下一次观测的方程系数 `w · T^advances`。
    next_row: u128,
    /// 窗口内的已分类观测，顺序与 `elimination` 里的方程一致。
    window: Vec<Observed>,
    elimination: Elimination,
    discarded: u32,
}

impl SeedSolver {
    pub fn new(config: SolverConfig) -> Self {
        Self {
            config,
            advances: 0,
            next_row: MOTION_ROW,
            window: Vec::new(),
            elimination: Elimination::new(),
            discarded: 0,
        }
    }

    /// 上一次和下一次观测之间可能夹着未知次数的推进：丢弃已有观测，从头累积。
    pub fn break_here(&mut self) {
        *self = Self::new(self.config);
    }

    /// 追加紧接上一次之后的一次推进，返回对当前窗口重新判定的结果。
    /// 确认之后可以继续追加，结果随之更新。
    pub fn push(&mut self, sighting: Sighting) -> SolveStatus {
        if let Some(class) = sighting.class {
            let observed = Observed {
                position: self.advances,
                equation: Equation {
                    state: self.next_row,
                    polarity: true,
                    value: class == MotionClass::B,
                },
            };
            self.window.push(observed);
            self.elimination.push(observed.equation);
        }
        self.advances += 1;
        self.next_row = pull_back(self.next_row);
        self.judge()
    }

    fn judge(&mut self) -> SolveStatus {
        if self.elimination.is_consistent() {
            return self.accept(None, self.config.accept_redundancy);
        }
        match self.elimination.culprit() {
            // 可疑方程只在求解时按剔除处理，留在窗口里，每次都对完整窗口重新判定。
            // 已有两处误判时，冗余不多的早期可能恰好是某条正确的观测成为唯一候选；
            // 当场删掉它，矛盾随之消失，攒够冗余后确认的是错误状态。
            Culprit::Unique(index) => self.accept(Some(index), self.config.repair_redundancy),
            Culprit::Ambiguous => self.collecting(),
            Culprit::Impossible => {
                self.keep_longest_consistent_suffix();
                self.accept(None, self.config.accept_redundancy)
            }
        }
    }

    /// 满足门槛时给出结果。`culprit` 是要剔除的方程在窗口里的下标。
    fn accept(&self, culprit: Option<usize>, threshold: u16) -> SolveStatus {
        // 被剔除的方程必定落在某个校验组里，去掉它不影响秩，所以秩满就有唯一解。
        let redundancy = self.redundancy();
        if redundancy < threshold {
            return self.collecting();
        }
        let Some((start, polarity)) = self.elimination.solve(culprit) else {
            return self.collecting();
        };
        let Some(start) = from_bits(start) else {
            return SolveStatus::Degenerate;
        };
        SolveStatus::Confirmed(Solved {
            current: jump(start, u64::from(self.advances)),
            physical: if polarity {
                MotionClass::B
            } else {
                MotionClass::A
            },
            redundancy,
            used: (self.window.len() - usize::from(culprit.is_some())) as u32,
            corrected: culprit.map(|index| self.window[index].position),
            discarded: self.discarded,
        })
    }

    fn redundancy(&self) -> u16 {
        let removed = usize::from(!self.elimination.is_consistent());
        let count = self.elimination.equations() - self.elimination.rank() - removed;
        count.try_into().unwrap_or(u16::MAX)
    }

    fn collecting(&self) -> SolveStatus {
        SolveStatus::Collecting {
            known: self.window.len() as u32,
            rank: self.elimination.rank() as u8,
            redundancy: self.redundancy(),
            pending_conflict: !self.elimination.is_consistent(),
        }
    }

    /// 去掉任何一次都消不掉矛盾：可能多次误判，也可能中途漏记或多记。两种情形都从最新的观测
    /// 往回取，直到出现第一个矛盾。滑移点之后的观测彼此相符，所以会整段留下来。
    fn keep_longest_consistent_suffix(&mut self) {
        let mut backward = Elimination::new();
        let kept = self
            .window
            .iter()
            .rev()
            .take_while(|observed| backward.push(observed.equation))
            .count();
        let dropped = self.window.len() - kept;
        self.discarded = self.window[dropped - 1].position + 1;
        self.window.drain(..dropped);
        // 校验组按窗口下标记录，窗口变了就按新顺序重建。
        self.elimination = Elimination::new();
        for observed in &self.window {
            self.elimination.push(observed.equation);
        }
        debug_assert!(self.elimination.is_consistent() && self.elimination.rank() <= UNKNOWNS);
    }
}

/// 极性已知、128 次观测全部如实时，直接算出第 128 次观测之后的状态。
/// 与上游 `CalculateRetailSeed` 同义，只供对拍。全是物理动作时对应全零状态，返回 `None`。
pub fn state_after_128(motions: &[Motion; 128]) -> Option<State> {
    static INVERSE: OnceLock<Matrix128> = OnceLock::new();
    let inverse = INVERSE.get_or_init(|| {
        let mut rows = [MOTION_ROW; 128];
        for index in 1..rows.len() {
            rows[index] = pull_back(rows[index - 1]);
        }
        invert_rows(&rows).expect("连续 128 次观测的方程线性无关")
    });
    let observed = motions.iter().enumerate().fold(0, |bits, (index, motion)| {
        bits | u128::from(*motion == Motion::Special) << index
    });
    from_bits(inverse.apply(observed)).map(|start| jump(start, 128))
}
