//! 喂糖期间物种可能变化时的候选缩小。
use super::{CandySession, InvalidReason, StatReading, StepOutcome, judge};
use crate::scan::Candidate;
use frlg_rng::{Ivs, data, pokemon::shiny};

/// 升级或亲密度进化的去向，只收火红叶绿能抓到或领到的物种。石头和交换进化不会由喂糖触发，
/// 伊布的昼夜进化在火红叶绿里不会发生。
#[rustfmt::skip]
const EVOLUTIONS: &[(u16, &[u16])] = &[
    (1, &[2]),
    (2, &[3]),
    (4, &[5]),
    (5, &[6]),
    (7, &[8]),
    (8, &[9]),
    (10, &[11]),
    (11, &[12]),
    (13, &[14]),
    (14, &[15]),
    (16, &[17]),
    (17, &[18]),
    (19, &[20]),
    (21, &[22]),
    (23, &[24]),
    (27, &[28]),
    (29, &[30]),
    (32, &[33]),
    (41, &[42]),
    (42, &[169]),
    (43, &[44]),
    (46, &[47]),
    (48, &[49]),
    (50, &[51]),
    (52, &[53]),
    (54, &[55]),
    (56, &[57]),
    (60, &[61]),
    (63, &[64]),
    (66, &[67]),
    (69, &[70]),
    (72, &[73]),
    (74, &[75]),
    (77, &[78]),
    (79, &[80]),
    (81, &[82]),
    (84, &[85]),
    (86, &[87]),
    (88, &[89]),
    (92, &[93]),
    (96, &[97]),
    (98, &[99]),
    (100, &[101]),
    (104, &[105]),
    (109, &[110]),
    (111, &[112]),
    (113, &[242]),
    (116, &[117]),
    (118, &[119]),
    (129, &[130]),
    (138, &[139]),
    (140, &[141]),
    (147, &[148]),
    (148, &[149]),
    (152, &[153]),
    (153, &[154]),
    (155, &[156]),
    (156, &[157]),
    (158, &[159]),
    (159, &[160]),
    (161, &[162]),
    (163, &[164]),
    (165, &[166]),
    (167, &[168]),
    (170, &[171]),
    (172, &[25]),
    (173, &[35]),
    (174, &[39]),
    (175, &[176]),
    (177, &[178]),
    (179, &[180]),
    (180, &[181]),
    (183, &[184]),
    (187, &[188]),
    (188, &[189]),
    (194, &[195]),
    (204, &[205]),
    (209, &[210]),
    (216, &[217]),
    (218, &[219]),
    (220, &[221]),
    (223, &[224]),
    (228, &[229]),
    (231, &[232]),
    (236, &[106, 107, 237]),
    (238, &[124]),
    (239, &[125]),
    (240, &[126]),
    (246, &[247]),
    (247, &[248]),
];

/// 喂糖升级后可能进化成的物种，没有则为空。
pub fn evolutions(species: u16) -> &'static [u16] {
    EVOLUTIONS
        .binary_search_by_key(&species, |&(from, _)| from)
        .map_or(&[], |index| EVOLUTIONS[index].1)
}

/// 喂糖期间按可能的物种分支缩小候选。
///
/// 能力页没有可用的物种识别。看到进化画面后，进化可能完成，也可能被 B 键取消，两种情况都保留，
/// 各自按该物种的种族值收紧，由读数淘汰不成立的分支，剩余候选取全部分支的并集。
///
/// 真实个体在首次反查的候选里时，不会因为猜错物种被排除。它若在更远的窗口里，正确物种的分支可能先被排空，
/// 而另一物种恰好还有说得通的候选，这时正确的分支会被丢掉。
#[derive(Clone, Debug)]
pub struct CandyBranches {
    game: &'static str,
    /// 表 ID 与里 ID 的异或，用于按候选 PID 复算闪光。
    tsv: u16,
    // 至少一个。只要有成立的分支，就不留失效的分支。
    branches: Vec<(u16, CandySession)>,
}

impl CandyBranches {
    /// 以捕获时的物种和能力读数开始。`candidates` 是首次反查首个有解窗口的完整候选。
    pub fn new(
        game: &'static str,
        species: u16,
        nature: u8,
        level: u8,
        stats: [u16; 6],
        candidates: Vec<Candidate>,
        tsv: u16,
    ) -> Self {
        let capture = reading(game, species, level, stats);
        let session = CandySession::new(candidates, true, nature, capture);
        Self {
            game,
            tsv,
            branches: vec![(species, session)],
        }
    }

    // 每个分支的下一步可能：保持原物种，刚看到进化画面时还可能已经进化。
    fn next(&self, evolving: bool) -> impl Iterator<Item = (u16, &CandySession)> {
        self.branches.iter().flat_map(move |(species, session)| {
            let evolved = if evolving { evolutions(*species) } else { &[] };
            std::iter::once(*species)
                .chain(evolved.iter().copied())
                .map(move |id| (id, session))
        })
    }

    /// 下一次能力页可能对应的物种，不重复。
    pub fn species(&self, evolving: bool) -> Vec<u16> {
        let mut all = Vec::new();
        for (id, _) in self.next(evolving) {
            if !all.contains(&id) {
                all.push(id);
            }
        }
        all
    }

    /// 输入喂一颗糖后的等级和六项能力，返回本步判定。`evolving` 为本次是否看到进化画面。
    /// 全部分支都不成立时返回失效原因。
    pub fn apply(&mut self, evolving: bool, level: u8, stats: [u16; 6]) -> StepOutcome {
        let next = self
            .next(evolving)
            .map(|(id, session)| {
                let mut session = session.clone();
                session.apply_reading(reading(self.game, id, level, stats));
                (id, session)
            })
            .collect();
        self.settle(next);
        self.outcome()
    }

    /// 候选全部被排除时，对读数自洽的分支用收紧后的个体值范围重新反查，返回新的判定。
    /// 搜索出错时原样返回错误，现有状态不变。
    pub fn search_again<E>(
        &mut self,
        mut search: impl FnMut(Ivs, Ivs) -> Result<Vec<Candidate>, E>,
    ) -> Result<StepOutcome, E> {
        let mut next = self.branches.clone();
        for (_, session) in &mut next {
            if session.outcome() == StepOutcome::Invalid(InvalidReason::NoCandidates) {
                let (min, max) = session.iv_range();
                session.replace_candidates(search(min, max)?);
            }
        }
        self.settle(next);
        Ok(self.outcome())
    }

    // 优先留下成立的分支，其次是读数自洽、只是候选被排空的分支，它们还能重新反查。
    fn settle(&mut self, next: Vec<(u16, CandySession)>) {
        let rank = |session: &CandySession| match session.outcome() {
            StepOutcome::Invalid(InvalidReason::NoCandidates) => 1,
            StepOutcome::Invalid(_) => 2,
            _ => 0,
        };
        let best = next.iter().map(|(_, s)| rank(s)).min();
        self.branches = next;
        self.branches.retain(|(_, s)| Some(rank(s)) == best);
    }

    /// 背包里没有糖了，返回当前判定。
    pub fn mark_no_candy(&mut self) -> StepOutcome {
        for (_, session) in &mut self.branches {
            session.mark_no_candy();
        }
        self.outcome()
    }

    /// 按全部分支的并集给出判定。
    pub fn outcome(&self) -> StepOutcome {
        let first = &self.branches[0].1;
        if let Some(reason) = first.invalid {
            return StepOutcome::Invalid(reason);
        }
        let candidates = self.candidates();
        // SPEC-FRLG：可能是闪光时保留现场，优先于其他判定。重新扩窗会换入新候选，
        // 放在这里才能保证每次喂糖之前都查过全部剩余候选。
        if candidates.iter().any(|c| shiny(c.pid, self.tsv) != 0) {
            return StepOutcome::PossiblyShiny;
        }
        judge(&candidates, first.complete, first.level, first.out_of_candy)
    }

    /// 全部分支剩余候选的并集，同一候选只列一次。
    pub fn candidates(&self) -> Vec<Candidate> {
        let mut all = Vec::new();
        for candidate in self.branches.iter().flat_map(|(_, s)| s.candidates()) {
            if !all.contains(candidate) {
                all.push(*candidate);
            }
        }
        all
    }
}

fn reading(game: &str, species: u16, level: u8, stats: [u16; 6]) -> StatReading {
    StatReading {
        level,
        stats,
        base_stats: data::personal(species, Some(game)).stats,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Position;
    use frlg_rng::stats::stat_value;

    const GAME: &str = "fr_nx2";
    // 测试候选的 PID 都很小，与它异或后不会是闪光。
    const TSV: u16 = 0x8000;

    fn grown(species: u16, ivs: Ivs, level: u8, nature: u8) -> [u16; 6] {
        let base = data::personal(species, Some(GAME)).stats;
        std::array::from_fn(|i| stat_value(i, base[i], ivs[i], 0, level, Some(nature.into())))
    }

    fn candidate(advances: u32, ivs: Ivs) -> Candidate {
        Candidate {
            position: Position {
                row: 0,
                advances,
                method: 101,
            },
            pid: advances,
            attempts: 1,
            gender: 0,
            ivs,
        }
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % limit
        }

        fn ivs(&mut self) -> Ivs {
            std::array::from_fn(|_| self.below(32) as u8)
        }
    }

    // 进化表用种族值数据核对：编号有序不重复，进化后总种族值更高，性别比例不变。
    #[test]
    fn evolutions_are_sorted_and_raise_the_base_stats() {
        assert!(EVOLUTIONS.is_sorted_by(|a, b| a.0 < b.0));
        let total = |id: u16| -> u32 {
            let stats = data::personal(id, Some(GAME)).stats;
            stats.iter().map(|&v| u32::from(v)).sum()
        };
        for &(from, targets) in EVOLUTIONS {
            assert_eq!(evolutions(from), targets);
            for &to in targets {
                assert!(total(to) > total(from), "{from} -> {to}");
                let ratio = |id| data::personal(id, Some(GAME)).gender_ratio;
                assert!(ratio(to) == ratio(from) || from == 236, "{from} -> {to}");
            }
        }
        assert!(evolutions(47).is_empty() && evolutions(151).is_empty());
    }

    // SPEC-FRLG：看到进化画面后，无论进化完成还是被取消，真实个体都不会被排除。
    // 判为唯一时，留下的必须是真实个体。
    #[test]
    fn the_true_individual_survives_any_mix_of_cancelled_and_finished_evolutions() {
        let mut random = Random(33);
        let (mut unique, mut finished, mut cancelled) = (0, 0, 0);
        for round in 0..600 {
            let mut species = EVOLUTIONS[random.below(EVOLUTIONS.len() as u64) as usize].0;
            let nature = random.below(25) as u8;
            let start = 2 + random.below(60) as u8;
            let ivs = random.ivs();
            let truth = candidate(0, ivs);
            let read = grown(species, ivs, start, nature);
            // 其他候选同样要符合捕获时的读数，才会进入喂糖。
            let mut all = vec![truth];
            for n in 1..400 {
                let other = random.ivs();
                if grown(species, other, start, nature) == read {
                    all.push(candidate(n, other));
                }
            }
            let mut near = ivs;
            near[random.below(6) as usize] ^= 1;
            if grown(species, near, start, nature) == read {
                all.push(candidate(1000, near));
            }
            let mut fed = CandyBranches::new(GAME, species, nature, start, read, all, TSV);
            for level in start + 1..=(start + 25).min(100) {
                if fed.outcome() != StepOutcome::FeedMore {
                    break;
                }
                let next = evolutions(species);
                let evolving = !next.is_empty() && random.below(3) == 0;
                if evolving && random.below(2) == 0 {
                    species = next[random.below(next.len() as u64) as usize];
                    finished += 1;
                } else if evolving {
                    cancelled += 1;
                }
                assert!(fed.species(evolving).contains(&species), "第 {round} 组");
                fed.apply(evolving, level, grown(species, ivs, level, nature));
                assert!(
                    fed.candidates().contains(&truth),
                    "第 {round} 组 {level} 级"
                );
                assert!(fed.species(false).contains(&species), "第 {round} 组");
            }
            if let StepOutcome::Unique(only) = fed.outcome() {
                assert_eq!(only, truth, "第 {round} 组");
                unique += 1;
            }
        }
        assert!(unique > 100 && finished > 100 && cancelled > 100);
    }

    // 低等级时一次读数两种物种都说得通：进化后的一只与没进化的另一只前后两级都相同。
    // 两只都要留着，由之后的读数分清。
    #[test]
    fn both_species_are_kept_while_the_readings_fit_either() {
        let mut tried = 0;
        for &(from, targets) in EVOLUTIONS {
            for (&to, start) in targets.iter().flat_map(|to| (2..8).map(move |l| (to, l))) {
                // 每项能力各自找一对个体值，六项都找到才算说得通。
                let pair = |i: usize| {
                    let same = |x, y| {
                        grown(from, [x; 6], start, 0)[i] == grown(from, [y; 6], start, 0)[i]
                            && grown(to, [x; 6], start + 1, 0)[i]
                                == grown(from, [y; 6], start + 1, 0)[i]
                    };
                    (0..32).find_map(|x| (0..32).find(|&y| same(x, y)).map(|y| (x, y)))
                };
                let pairs: Vec<_> = (0..6).filter_map(pair).collect();
                if pairs.len() < 6 {
                    continue;
                }
                let evolved = candidate(1, std::array::from_fn(|i| pairs[i].0));
                let kept = candidate(2, std::array::from_fn(|i| pairs[i].1));
                let read = grown(from, kept.ivs, start, 0);
                let mut fed =
                    CandyBranches::new(GAME, from, 0, start, read, vec![kept, evolved], TSV);
                fed.apply(true, start + 1, grown(to, evolved.ivs, start + 1, 0));
                assert!(fed.species(false).contains(&to), "{from} {start}");
                assert!(fed.candidates().contains(&kept), "{from} {start}");
                assert!(fed.candidates().contains(&evolved), "{from} {start}");
                tried += 1;
            }
        }
        assert!(tried > 0);
    }

    // 附录 C.4：等级没有正好加 1 时本轮失效，重新反查也不能恢复。
    #[test]
    fn a_wrong_level_is_final() {
        let (a, b) = ([10; 6], [11; 6]);
        let read = grown(16, a, 5, 0);
        assert_eq!(read, grown(16, b, 5, 0));
        for level in [5, 7, 4] {
            let all = vec![candidate(1, a), candidate(2, b)];
            let mut fed = CandyBranches::new(GAME, 16, 0, 5, read, all, TSV);
            assert_eq!(fed.outcome(), StepOutcome::FeedMore);
            let wrong = StepOutcome::Invalid(InvalidReason::LevelStepMismatch {
                previous: 5,
                actual: level,
            });
            assert_eq!(fed.apply(true, level, grown(16, a, level, 0)), wrong);
            let again = fed.search_again(|_, _| -> Result<_, ()> { panic!("不能重新反查") });
            assert_eq!(again, Ok(wrong));
        }
    }

    // 附录 C.4：首个窗口里的候选都被排除后，用收紧的个体值范围再反查，找回更远处的真实个体。
    #[test]
    fn an_emptied_window_is_searched_again_with_the_narrowed_range() {
        let truth = candidate(9000, [20; 6]);
        let near = [
            candidate(1, [20, 19, 20, 20, 20, 20]),
            candidate(2, [20, 21, 20, 20, 20, 20]),
        ];
        let nature = 0;
        let same = |level| {
            let read = grown(16, truth.ivs, level, nature);
            near.iter().all(|c| grown(16, c.ivs, level, nature) == read)
        };
        let start = (2..50).find(|&level| same(level)).unwrap();
        let read = grown(16, truth.ivs, start, nature);
        let mut fed = CandyBranches::new(GAME, 16, nature, start, read, near.to_vec(), TSV);
        let mut level = start;
        while fed.outcome() == StepOutcome::FeedMore
            || matches!(fed.outcome(), StepOutcome::Unique(_))
        {
            level += 1;
            fed.apply(false, level, grown(16, truth.ivs, level, nature));
        }
        let empty = StepOutcome::Invalid(InvalidReason::NoCandidates);
        assert_eq!(fed.outcome(), empty);
        assert_eq!(fed.search_again(|_, _| Err("停止")), Err("停止"));
        assert_eq!(fed.outcome(), empty);
        assert_eq!(fed.search_again(|_, _| Ok::<_, ()>(vec![])), Ok(empty));
        let found = fed.search_again(|min, max| {
            assert!((0..6).all(|i| (min[i]..=max[i]).contains(&truth.ivs[i])));
            // 范围外的结果不能混进来。
            Ok::<_, ()>(vec![near[0], truth])
        });
        assert_eq!(found, Ok(StepOutcome::Unique(truth)));
    }

    // SPEC-FRLG：重新扩窗换入的候选也要查闪光。真实个体与闪光候选还分不开时停下，不能再喂。
    #[test]
    fn a_possibly_shiny_candidate_found_by_the_wider_search_stops_feeding() {
        let nature = 0;
        let near = [
            candidate(1, [20, 19, 20, 20, 20, 20]),
            candidate(2, [20, 18, 20, 20, 20, 20]),
        ];
        let truth = candidate(9000, [20; 6]);
        let level = |ivs: Ivs, level| grown(16, ivs, level, nature);
        let mut checked = 0;
        for start in 2..60 {
            // 近处两只到下一级都被排除，远处两只这时仍分不开。
            let far = (21..32).map(|iv| candidate(9001, [20, iv, 20, 20, 20, 20]));
            let same = |c: &Candidate, at| level(c.ivs, at) == level(truth.ivs, at);
            let Some(twin) = far
                .into_iter()
                .find(|c| same(c, start) && same(c, start + 1))
            else {
                continue;
            };
            if !near.iter().all(|c| same(c, start) && !same(c, start + 1)) {
                continue;
            }
            for twin_shiny in [false, true] {
                let pid = if twin_shiny { u32::from(TSV) } else { twin.pid };
                let twin = Candidate { pid, ..twin };
                let read = level(truth.ivs, start);
                let mut fed = CandyBranches::new(GAME, 16, nature, start, read, near.to_vec(), TSV);
                assert_eq!(fed.outcome(), StepOutcome::FeedMore);
                fed.apply(false, start + 1, level(truth.ivs, start + 1));
                let found = fed.search_again(|_, _| Ok::<_, ()>(vec![truth, twin]));
                let expected = if twin_shiny {
                    StepOutcome::PossiblyShiny
                } else {
                    StepOutcome::FeedMore
                };
                assert_eq!(found, Ok(expected), "{start}");
                assert_eq!(fed.candidates(), [truth, twin]);
                checked += 1;
            }
        }
        assert!(checked > 0);
    }
}
