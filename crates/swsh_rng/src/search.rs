//! 在一段推进数里找符合条件的帧。
//!
//! 每一帧只取决于它自己的起始状态，所以按块并行，再按推进数合并，结果与线程数无关。

use std::ops::RangeInclusive;

use rayon::prelude::*;

use crate::{
    filter::Filter,
    generate::{Frame, Generator},
    jump::jump,
    prng::{State, Xoroshiro128Plus},
};

/// 每块的帧数。取消在一块之内生效。
pub const CHUNK_FRAMES: u64 = 8192;

/// 结果行数上限的缺省值。
pub const DEFAULT_LIMIT: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// 相对搜索起点的推进数。
    pub advances: u64,
    pub frame: Frame,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOutput {
    /// 按推进数升序。取消或截断时是完整结果的开头一段，中间不缺。
    pub hits: Vec<Hit>,
    /// 符合条件的帧多于上限，后面的没有给出。
    pub truncated: bool,
    /// 搜完之前被取消。
    pub cancelled: bool,
}

/// 搜索从 `origin` 前进 `advances` 次（含两端）之间的每一帧。
///
/// `cancel` 由各工作线程在每块开始时调用，返回 `true` 就不再开始新的块。`progress` 在调用线程上
/// 每搜完一批块调用一次，参数是已经搜过的帧数，只增不减。
pub fn search(
    generator: &Generator,
    filter: &Filter,
    origin: State,
    advances: RangeInclusive<u64>,
    limit: usize,
    cancel: &(dyn Fn() -> bool + Sync),
    progress: &dyn Fn(u64),
) -> SearchOutput {
    let (first, last) = advances.into_inner();
    let mut output = SearchOutput::default();
    // 一批够所有线程忙上一阵就行。批太大时，不筛选的搜索会先算出远多于上限的行再丢掉。
    let batch = 2 * rayon::current_num_threads();
    let mut next = Some(first);
    while let Some(from) = next.filter(|from| *from <= last) {
        let starts: Vec<_> =
            std::iter::successors(Some(from), |start| start.checked_add(CHUNK_FRAMES))
                .take_while(|start| *start <= last)
                .take(batch)
                .collect();
        let end = chunk_end(starts[starts.len() - 1], last);
        next = end.checked_add(1);
        let chunks: Vec<_> = starts
            .into_par_iter()
            .map(|start| (!cancel()).then(|| scan(generator, filter, origin, start, last)))
            .collect();
        for chunk in chunks {
            let Some(hits) = chunk else {
                output.cancelled = true;
                return output;
            };
            output.hits.extend(hits);
            if output.hits.len() > limit {
                output.hits.truncate(limit);
                output.truncated = true;
                return output;
            }
        }
        progress((end - first).saturating_add(1));
    }
    output
}

fn chunk_end(start: u64, last: u64) -> u64 {
    start.saturating_add(CHUNK_FRAMES - 1).min(last)
}

fn scan(generator: &Generator, filter: &Filter, origin: State, start: u64, last: u64) -> Vec<Hit> {
    let mut rng = Xoroshiro128Plus::new(jump(origin, start));
    let mut hits = Vec::new();
    for advances in start..=chunk_end(start, last) {
        let frame = generator.generate(rng.state());
        rng.next();
        if filter.accepts(&frame) {
            hits.push(Hit { advances, frame });
        }
    }
    hits
}
