//! #10 附录 C.5：御三家 5 级、没有糖可喂，一轮反查会剩下很多只。把最近几轮的候选放在一起，
//! 找出一组能让多数轮次都对上的「Seed 偏差 + 帧数偏差」，据此认出本轮真正的那一只。
//!
//! 这里只做计算，不碰设备，也不知道闪光。调用方只能送进已经排除闪光的轮次。
use std::{collections::VecDeque, ops::RangeInclusive};

/// 附录 C.5 第 2 条：保留最近 12 轮。
pub const ROUNDS: usize = 12;
/// 附录 C.5 第 2 条：每轮最多 200 个候选，超过的一轮整轮不参与，不截断。
pub const CANDIDATES: usize = 200;
/// 附录 C.5 第 3 条：共同偏差至少要有 3 轮对上，并且过半数。
pub const MIN_ROUNDS: usize = 3;
/// 附录 C.5 第 3 条：对上的候选之间，Seed 时刻最多相差 100 ms。是总跨度，不是中心两侧各 100。
pub const SEED_SPAN_MS: i32 = 100;
/// 附录 C.5 第 3 条：对上的候选之间，帧数最多相差 30。同样是总跨度。
pub const FRAME_SPAN: i64 = 30;

/// 附录 C.5 第 1 条：换算后的一个候选，已加回当轮生效的累计修正，各轮可以直接比较。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    /// 启动表里该行的毫秒数，查表得到，不能用固定毫秒数乘行数。
    pub ms: i32,
    /// 与目标相差的帧数。
    pub frames: i64,
    /// 与目标相差的启动表行数。
    pub row: i32,
}

/// 唯一的一组共同偏差：对上的候选都落在这个闭区间里。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub ms: RangeInclusive<i32>,
    pub frames: RangeInclusive<i64>,
    /// 有候选落在里面的轮数。
    pub rounds: usize,
}

impl Region {
    pub fn contains(&self, point: &Point) -> bool {
        self.ms.contains(&point.ms) && self.frames.contains(&point.frames)
    }
}

/// 一次运行里最近几轮的候选。重新运行时从空的开始。
#[derive(Clone, Debug, Default)]
pub struct Locator {
    /// 每轮的候选已排序去重，各轮互不相同。
    rounds: VecDeque<Vec<Point>>,
    /// 最近一次用来校准的落点。
    settled: Option<Point>,
}

impl Locator {
    /// 记下一轮的全部候选，次序和重复都不影响结果。返回这一轮能否参与定位。
    ///
    /// 没有候选或超过 [`CANDIDATES`] 的一轮不参与。与留着的某一轮完全相同时照常可以定位，
    /// 但不重复计票：同一个读数再来一次，不是新的证据。
    pub fn record(&mut self, points: &[Point]) -> bool {
        let mut points = points.to_vec();
        points.sort_unstable();
        points.dedup();
        // C.5 第 2 条：截断会丢掉真正的那一只，还会让剩下的看起来唯一。
        if points.is_empty() || points.len() > CANDIDATES {
            return false;
        }
        if !self.rounds.contains(&points) {
            if self.rounds.len() == ROUNDS {
                self.rounds.pop_front();
            }
            self.rounds.push_back(points);
        }
        true
    }

    /// 参与定位的轮数。
    pub fn rounds(&self) -> usize {
        self.rounds.len()
    }

    /// 附录 C.5 第 3 条：唯一的共同偏差。轮次不足、不过半数，或有两组不相上下时返回 `None`。
    ///
    /// 先比对上的轮数，再比帧数跨度，最后比 Seed 跨度。每一轮无论有几个候选落在里面都只算一轮。
    pub fn region(&self) -> Option<Region> {
        let mut points: Vec<_> = self
            .rounds
            .iter()
            .enumerate()
            .flat_map(|(round, points)| {
                points
                    .iter()
                    .map(move |point| (point.frames, round, point.ms))
            })
            .collect();
        points.sort_unstable();
        let mut times: Vec<_> = points.iter().map(|point| point.2).collect();
        times.sort_unstable();
        times.dedup();

        let most = times
            .iter()
            .map(|&from| {
                Window::new(
                    &points,
                    from..=from.saturating_add(SEED_SPAN_MS),
                    self.rounds.len(),
                )
                .most_rounds()
            })
            .max()?;
        if most < MIN_ROUNDS || 2 * most <= self.rounds.len() {
            return None;
        }

        let mut best: Option<(i64, i32)> = None;
        let mut found = Vec::new();
        for (index, &from) in times.iter().enumerate() {
            for &to in times[index..]
                .iter()
                .take_while(|&&to| to - from <= SEED_SPAN_MS)
            {
                let window = Window::new(&points, from..=to, self.rounds.len());
                for frames in window.tightest(most) {
                    let rank = (frames.end() - frames.start(), to - from);
                    if best.is_none_or(|old| rank < old) {
                        best = Some(rank);
                        found.clear();
                    }
                    if best == Some(rank) {
                        found.push(Region {
                            ms: from..=to,
                            frames,
                            rounds: most,
                        });
                    }
                }
            }
        }
        // C.5 第 4 条要求唯一。两组不相上下时任取一组就是猜。
        let region = found.pop()?;
        found.is_empty().then_some(region)
    }

    /// 附录 C.5 第 4 条：本轮正好只有一个候选落在共同偏差里时，返回它在 `points` 里的位置。
    /// `points` 须是刚记下的那一轮。
    pub fn pick(&self, points: &[Point]) -> Option<usize> {
        let region = self.region()?;
        let mut inside = points
            .iter()
            .enumerate()
            .filter(|(_, point)| region.contains(point));
        let (index, chosen) = inside.next()?;
        inside.all(|(_, point)| point == chosen).then_some(index)
    }

    /// 登记用来校准的落点，供 [`expected`](Self::expected) 在定出共同偏差之前使用。
    pub fn settle(&mut self, point: Point) {
        self.settled = Some(point);
    }

    /// 没有任何修正时预计落在离目标几行、几帧处。
    ///
    /// 有共同偏差时取它的中心，否则取最近一次用来校准的落点，都没有时就是目标本身。
    pub fn expected(&self) -> (i32, i64) {
        let Some(region) = self.region() else {
            return self
                .settled
                .map_or((0, 0), |point| (point.row, point.frames));
        };
        let rows = || {
            let points = self.rounds.iter().flatten();
            points
                .filter(|point| region.contains(point))
                .map(|point| point.row)
        };
        let (first, last) = (rows().min().unwrap_or(0), rows().max().unwrap_or(0));
        (
            first.midpoint(last),
            region.frames.start().midpoint(*region.frames.end()),
        )
    }
}

/// 某一段 Seed 时刻里的候选，按帧数排好。每项是帧数和所属轮次。
struct Window {
    points: Vec<(i64, usize)>,
    rounds: usize,
}

impl Window {
    fn new(points: &[(i64, usize, i32)], ms: RangeInclusive<i32>, rounds: usize) -> Self {
        Self {
            points: points
                .iter()
                .filter(|point| ms.contains(&point.2))
                .map(|point| (point.0, point.1))
                .collect(),
            rounds,
        }
    }

    // 帧数跨度不超过上限时，最多有几轮对上。
    fn most_rounds(&self) -> usize {
        let mut votes = vec![0; self.rounds];
        let (mut first, mut covered, mut most) = (0, 0, 0);
        for &(frames, round) in &self.points {
            covered += usize::from(votes[round] == 0);
            votes[round] += 1;
            while frames - self.points[first].0 > FRAME_SPAN {
                let round = self.points[first].1;
                votes[round] -= 1;
                covered -= usize::from(votes[round] == 0);
                first += 1;
            }
            most = most.max(covered);
        }
        most
    }

    // 对上 `needed` 轮的帧数区间。同一个终点只取最窄的一个，各区间互不相同。
    fn tightest(&self, needed: usize) -> Vec<RangeInclusive<i64>> {
        let mut votes = vec![0; self.rounds];
        let (mut first, mut covered) = (0, 0);
        let mut all = Vec::new();
        for (index, &(frames, round)) in self.points.iter().enumerate() {
            covered += usize::from(votes[round] == 0);
            votes[round] += 1;
            // 帧数相同的一起看完再收窄，否则会漏掉其中某一轮。
            if self
                .points
                .get(index + 1)
                .is_some_and(|next| next.0 == frames)
            {
                continue;
            }
            while covered > needed || votes[self.points[first].1] > 1 {
                let round = self.points[first].1;
                votes[round] -= 1;
                covered -= usize::from(votes[round] == 0);
                first += 1;
            }
            let from = self.points[first].0;
            if covered == needed && frames - from <= FRAME_SPAN {
                all.push(from..=frames);
            }
        }
        all
    }
}

#[cfg(test)]
mod tests;
