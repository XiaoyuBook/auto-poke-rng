//! FRLG-01：一次运行独享的校正记录。每轮输入为相对原始目标的偏差，
//! 把已经执行的修正加回来才是可跨轮比较的落点。只接收反查唯一的普通个体。
use super::{Candidate, Measurement, Plan, Timing};

// 与 2.0 一样，距离正负半圈相同时向远离零的一侧取整。
fn nearest(value: i64, divisor: i64) -> i64 {
    (value + value.signum() * (divisor / 2)) / divisor
}

fn remember(samples: &mut Vec<i64>, value: i64, limit: usize) {
    if samples.len() == limit {
        samples.remove(0);
    }
    samples.push(value);
}

// 最近六次中，以落点最多的一簇估计设备抖动范围。并列时取离零近的中心，
// 再保留先出现的中心。半径沿用上一轮窗口，避免孤立的远端样本拉宽整组。
fn cluster(samples: &[i64], radius: i64) -> (i64, i64) {
    if samples.len() < 2 {
        return (0, 2);
    }
    let local = &samples[samples.len().saturating_sub(6)..];
    let neighbors = |center: i64| {
        local
            .iter()
            .copied()
            .filter(move |x| (x - center).abs() <= radius)
    };
    let center = local
        .iter()
        .copied()
        .min_by_key(|&x| (std::cmp::Reverse(neighbors(x).count()), x.abs()))
        .expect("至少两个落点");
    let mean = nearest(neighbors(center).sum(), neighbors(center).count() as i64);
    let spread = neighbors(center)
        .map(|x| (x - mean).abs())
        .max()
        .unwrap_or(0);
    (mean, spread.clamp(2, 10))
}

#[derive(Clone, Default)]
struct SeedAxis {
    applied: i32,
    samples: Vec<i64>,
    radius: i64,
    previous_mode: i64,
}

impl SeedAxis {
    // 2.0 原始众数：首轮最多四行，第 2 轮只动残差的一半，以后每轮向
    // 最近十二个绝对落点的众数靠近至多两行。平票按簇中心、上次众数和零取舍。
    fn record(&mut self, error: i32, plan: &Plan) {
        let current = i64::from(self.applied);
        remember(&mut self.samples, current + i64::from(error), 12);
        let (center, radius) = cluster(&self.samples, self.radius.max(2));
        self.radius = radius;
        let mode = self
            .samples
            .iter()
            .copied()
            .min_by_key(|&x| {
                let votes = self.samples.iter().filter(|&&other| other == x).count();
                (
                    std::cmp::Reverse(votes),
                    (x - center).abs(),
                    (x - self.previous_mode).abs(),
                    x.abs(),
                )
            })
            .expect("本轮已经投票");
        self.previous_mode = mode;
        let step = match self.samples.len() {
            1 => super::first_step(error),
            2 => (error / 2).clamp(-2, 2),
            _ => (mode - current).clamp(-2, 2) as i32,
        };
        // 表首和表尾只能记录实际可执行的行数，不能把被截掉的修正计到下一轮。
        self.applied = (self.applied + step).clamp(
            -(plan.target as i32),
            (plan.rows.len() - 1 - plan.target) as i32,
        );
    }
}

#[derive(Clone, Default)]
struct FrameAxis {
    samples: Vec<i64>,
    radius: i64,
    remainder: i64,
}

impl FrameAxis {
    fn record(&mut self, absolute: i64, error: i64, minimum_radius: i64, slow: bool) -> i64 {
        let first = self.samples.is_empty();
        remember(&mut self.samples, absolute, 6);
        self.radius = cluster(&self.samples, self.radius.max(minimum_radius)).1;
        // H23：单个相邻圈或相邻帧不足以改变时序。重复同向偏差可越过死区。
        if error.abs() == 1 {
            self.remainder = 0;
            return if slow { error } else { 0 };
        }
        if first || error.abs() > self.radius {
            self.remainder = 0;
            return error;
        }
        self.remainder += error;
        let step = self.remainder / 2;
        self.remainder -= step * 2;
        step
    }
}

#[derive(Clone, Default)]
pub(super) struct Frames {
    applied: i64,
    phase: FrameAxis,
    turns: FrameAxis,
    target_phases: Vec<i64>,
    same_wait_turns: Vec<i64>,
    seen_zero: bool,
    seen_adjacent: bool,
}

impl Frames {
    pub(super) fn record(&mut self, tv: bool, row: i32, frames: i32) -> i64 {
        let split = |value| {
            let turns = if tv { nearest(value, 314) } else { 0 };
            (turns, value - 314 * turns)
        };
        let error = i64::from(frames);
        let (turns, phase) = split(error);
        let absolute = self.applied + error + if tv { super::TV_INITIAL } else { 0 };
        let (absolute_turns, absolute_phase) = split(absolute);
        // 只有目标 Seed 的小偏差能投慢修正票，其他 Seed 的一帧抖动不进窗口。
        if row == 0 {
            remember(&mut self.target_phases, absolute_phase, 5);
        }
        let phase_step = if row != 0 && phase.abs() == 1 {
            0
        } else {
            let slow = self
                .target_phases
                .iter()
                .filter(|&&x| x == absolute_phase)
                .count()
                >= 3;
            self.phase.record(absolute_phase, phase, 3, slow)
        };
        let mut turn_step = 0;
        if tv {
            // 电视等待相同却能到达相邻两圈时保留零圈分支，避免来回改动。
            if row == 0 && turns.abs() <= 1 && phase.abs() <= 8 {
                self.seen_zero |= turns == 0;
                self.seen_adjacent |= turns.abs() == 1;
            }
            remember(&mut self.same_wait_turns, turns, 10);
            let slow = !(self.seen_zero && self.seen_adjacent)
                && self.same_wait_turns.iter().filter(|&&x| x == turns).count() >= 5;
            turn_step = self.turns.record(absolute_turns, turns, 2, slow);
        }
        let step = turn_step * 314 + phase_step;
        if step != 0 {
            self.same_wait_turns.clear();
            self.seen_zero = false;
            self.seen_adjacent = false;
        }
        self.applied += step;
        self.applied
    }
}

/// 同一次设备测量和同一份方案的累计校正。重新运行时从空样本开始。
#[derive(Clone)]
pub struct Calibration<'a> {
    plan: &'a Plan,
    measured: Measurement,
    overhead_ms: i32,
    seed: SeedAxis,
    frames: Frames,
    walk_ms: i32,
}

impl<'a> Calibration<'a> {
    /// 使用第 0 轮实测固定段和指令开销（毫秒），尚未试捕。
    pub fn new(plan: &'a Plan, measured: Measurement, overhead_ms: i32) -> Self {
        Self {
            plan,
            measured,
            overhead_ms,
            seed: SeedAxis::default(),
            frames: Frames::default(),
            walk_ms: plan.route.walk_ms(),
        }
    }

    /// 换成第 0 轮实测的走路毫秒数，默认按按键表计算。只有按基线折算电视推帧的路线用得到，见 [`Plan`]。
    pub fn walked(self, walk_ms: i32) -> Self {
        Self { walk_ms, ..self }
    }

    /// 本轮实际执行的累计 Seed 表行数和消耗帧修正，不含电视初始补偿。
    pub fn applied(&self) -> (i32, i64) {
        (self.seed.applied, self.frames.applied)
    }

    /// 按当前修正计算封面等待（毫秒）和推帧。预算不足时禁止重开。
    pub fn timing(&self) -> Result<Timing, String> {
        self.plan.adjusted_timing(
            self.measured,
            self.overhead_ms,
            self.seed.applied,
            self.frames.applied,
            self.walk_ms,
        )
    }

    /// 只核对出 Seed 时用：记录实际 Seed 与目标相差的行数，给出下一轮时序，推帧修正不变。
    /// 预算不可执行时返回错误，历史仍对应上一轮。
    pub fn observe_seed(&mut self, row: i32) -> Result<Timing, String> {
        let mut next = self.clone();
        next.seed.record(row, self.plan);
        let timing = next.timing()?;
        *self = next;
        Ok(timing)
    }

    /// 记录当前轮的唯一普通候选，给出下一轮时序。多解、疑似闪光、两轴对齐返回 None。
    /// 若预算不可执行则返回错误，历史仍对应上一轮。tsv 为本次表里 ID 异或值。
    pub fn observe(&mut self, hits: &[Candidate], tsv: u16) -> Result<Option<Timing>, String> {
        let [hit] = hits else { return Ok(None) };
        let (_, row, frames) = self.plan.offsets(hit).ok_or("反查超出启动表")?;
        if frlg_rng::pokemon::shiny(hit.pid, tsv) != 0 || (row == 0 && frames == 0) {
            return Ok(None);
        }
        let mut next = self.clone();
        next.seed.record(row, self.plan);
        next.frames.record(self.plan.tv(), row, frames);
        let timing = next.timing()?;
        *self = next;
        Ok(Some(timing))
    }
}
