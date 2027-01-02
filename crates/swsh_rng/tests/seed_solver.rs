//! 求解器的性质测试。P1 到 P4 与各项统计对应设计稿第 6.8、9 节。
//!
//! 随机种子写死，统计数字每次运行相同。断言给的是理论值附近的区间，换种子也应当成立。

mod support;

use support::{Random, motion_of, step};
use swsh_rng::{
    observe::{Motion, MotionClass, Sighting, motion_at},
    prng::State,
    seed_solver::{SeedSolver, SolveStatus, Solved, SolverConfig, state_after_128},
};

/// 一段真实的动作序列，外加事先不知道的极性。
struct Animation {
    state: State,
    physical: MotionClass,
}

impl Animation {
    fn random(random: &mut Random) -> Self {
        let physical = if random.below(2) == 0 {
            MotionClass::A
        } else {
            MotionClass::B
        };
        Self {
            state: random.state(),
            physical,
        }
    }

    /// 推进一次，返回看到的类别。
    fn play(&mut self) -> MotionClass {
        let motion = motion_of(self.state);
        self.state = step(self.state);
        match motion {
            Motion::Physical => self.physical,
            Motion::Special => self.physical.other(),
        }
    }
}

fn solver() -> SeedSolver {
    SeedSolver::new(SolverConfig::default())
}

fn assert_truth(solved: &Solved, truth: &Animation) {
    assert_eq!(
        (solved.current, solved.physical),
        (truth.state, truth.physical)
    );
}

/// 每次观测都如实，只在 `flips` 列出的位置判反。返回确认过的次数。
/// 途中任何一次确认都必须等于真值。
fn run_with_flips(random: &mut Random, flips: &[usize], length: usize) -> usize {
    let mut truth = Animation::random(random);
    let mut solver = solver();
    let mut confirmed = 0;
    for position in 0..length {
        let class = truth.play();
        let seen = if flips.contains(&position) {
            class.other()
        } else {
            class
        };
        if let SolveStatus::Confirmed(solved) = solver.push(Sighting::of(seen)) {
            assert_truth(&solved, &truth);
            confirmed += 1;
        }
    }
    confirmed
}

/// 无干扰时每次都在第 161 次观测确认，之前的进度如实报告。
#[test]
fn clean_observations_confirm_at_exactly_161() {
    let mut random = Random(0x51);
    for _ in 0..100 {
        let mut truth = Animation::random(&mut random);
        let mut solver = solver();
        for count in 1..=160_u32 {
            let status = solver.push(Sighting::of(truth.play()));
            assert_eq!(
                status,
                SolveStatus::Collecting {
                    known: count,
                    rank: count.min(129) as u8,
                    redundancy: count.saturating_sub(129) as u16,
                    pending_conflict: false,
                }
            );
        }
        let status = solver.push(Sighting::of(truth.play()));
        assert_eq!(
            status,
            SolveStatus::Confirmed(Solved {
                current: truth.state,
                physical: truth.physical,
                redundancy: 32,
                used: 161,
                corrected: None,
                discarded: 0,
            })
        );
    }
}

/// P1：观测如实时，返回“已确认”就必等于真值，不论有多少次分不清。
#[test]
fn p1_truthful_observations_give_the_exact_state() {
    let mut random = Random(0x52);
    // 5% 分不清时，200 次观测足够确认，200 组无一例外。
    for _ in 0..200 {
        let mut truth = Animation::random(&mut random);
        let mut solver = solver();
        let mut last = None;
        for _ in 0..200 {
            let class = truth.play();
            let unclear = random.below(20) == 0;
            last = Some(solver.push(if unclear {
                Sighting::UNCLEAR
            } else {
                Sighting::of(class)
            }));
            if let Some(SolveStatus::Confirmed(solved)) = last {
                assert_truth(&solved, &truth);
            }
        }
        assert!(matches!(last, Some(SolveStatus::Confirmed(_))), "{last:?}");
    }
    for percent in [30, 60, 90] {
        for _ in 0..5 {
            let mut truth = Animation::random(&mut random);
            let mut solver = solver();
            let mut confirmed = false;
            for _ in 0..30_000 / (100 - percent) {
                let class = truth.play();
                let unclear = random.below(100) < percent;
                let sighting = if unclear {
                    Sighting::UNCLEAR
                } else {
                    Sighting::of(class)
                };
                if let SolveStatus::Confirmed(solved) = solver.push(sighting) {
                    assert_truth(&solved, &truth);
                    confirmed = true;
                }
            }
            assert!(confirmed);
        }
    }
}

/// P2：没有分不清和滑移时，判反不超过 3 次就不会确认错误的状态。
#[test]
fn p2_up_to_three_misreads_never_confirm_a_wrong_state() {
    let mut random = Random(0x53);
    for round in 0..240 {
        let flips: Vec<_> = (0..round % 3 + 1)
            .map(|_| random.below(200) as usize)
            .collect();
        run_with_flips(&mut random, &flips, 240);
    }
    // 最容易出错的图样：重量 4 的码字去掉一个位置。去掉的那一条正确观测会成为唯一的可疑方程，
    // 靠更高的修复门槛才不会被采信。
    for word in WEIGHT_FOUR {
        for omitted in word {
            let flips: Vec<_> = word
                .into_iter()
                .filter(|&position| position != omitted)
                .collect();
            run_with_flips(&mut random, &flips, 400);
        }
    }
}

/// 长度 161 的观测码里重量不超过 4 的全部码字。穷举证明在 `gf2` 的单元测试里。
const WEIGHT_FOUR: [[usize; 4]; 3] = [
    [10, 138, 151, 155],
    [11, 139, 152, 156],
    [12, 140, 153, 157],
];

/// P2 的边界：恰好判反一个重量 4 的码字时，规则 1 会确认错误的状态。
/// 这条钉住保证到哪里为止，不是期望的行为。
#[test]
fn p2_boundary_four_misreads_on_a_codeword_fool_the_solver() {
    let mut random = Random(0x54);
    for word in WEIGHT_FOUR {
        let mut truth = Animation::random(&mut random);
        let mut solver = solver();
        let mut status = None;
        for position in 0..161 {
            let class = truth.play();
            let seen = if word.contains(&position) {
                class.other()
            } else {
                class
            };
            status = Some(solver.push(Sighting::of(seen)));
        }
        let Some(SolveStatus::Confirmed(solved)) = status else {
            panic!("{status:?}")
        };
        assert_eq!(solved.corrected, None);
        assert_ne!(solved.current, truth.state);
    }
}

/// 单次判反总能纠正，并报告是哪一次。冗余到 44 才接受，即 174 次观测。
#[test]
fn a_single_misread_is_corrected_and_reported() {
    let mut random = Random(0x55);
    for wrong in (0..161).step_by(5).chain([127, 160]) {
        let mut truth = Animation::random(&mut random);
        let mut solver = solver();
        for position in 0..173 {
            let class = truth.play();
            let status = solver.push(Sighting::of(if position == wrong {
                class.other()
            } else {
                class
            }));
            assert!(
                matches!(status, SolveStatus::Collecting { .. }),
                "{wrong} {position} {status:?}"
            );
        }
        let status = solver.push(Sighting::of(truth.play()));
        assert_eq!(
            status,
            SolveStatus::Confirmed(Solved {
                current: truth.state,
                physical: truth.physical,
                redundancy: 44,
                used: 173,
                corrected: Some(wrong),
                discarded: 0,
            })
        );
    }
}

/// P3：观测恒为同一类，或只夹一次另一类时，唯一解是全零状态，只能返回 `Degenerate`。
#[test]
fn p3_constant_observations_are_degenerate() {
    for class in [MotionClass::A, MotionClass::B] {
        let mut constant = solver();
        for count in 1..=300 {
            let status = constant.push(Sighting::of(class));
            assert_eq!(
                status == SolveStatus::Degenerate,
                count >= 161,
                "{count} {status:?}"
            );
        }
        for odd in [0, 12, 60, 127, 150, 173] {
            let mut solver = solver();
            for position in 0..174 {
                let seen = if position == odd {
                    class.other()
                } else {
                    class
                };
                let status = solver.push(Sighting::of(seen));
                assert!(
                    !matches!(status, SolveStatus::Confirmed(_)),
                    "{odd} {position}"
                );
                if position == 173 {
                    assert_eq!(status, SolveStatus::Degenerate, "{odd}");
                }
            }
        }
    }
}

/// 一次滑移。`before` 次观测之后，要么漏记一次推进，要么把上一次动作又记了一遍。
#[derive(Clone, Copy, PartialEq)]
enum Slip {
    Missed,
    Repeated,
}

/// 一直观测到第一次确认。返回结果、当时的真值，以及滑移之后的观测数（重复的那一条不算）。
fn first_confirmation(
    random: &mut Random,
    slip: Slip,
    before: usize,
) -> (Solved, Animation, usize) {
    let mut truth = Animation::random(random);
    let mut solver = solver();
    let mut last = MotionClass::A;
    for position in 0..1000 {
        let mut statuses = Vec::new();
        if position == before {
            match slip {
                Slip::Missed => drop(truth.play()),
                Slip::Repeated => statuses.push((solver.push(Sighting::of(last)), 0)),
            }
        }
        if let Some(&(SolveStatus::Confirmed(solved), after)) = statuses.first() {
            return (solved, truth, after);
        }
        last = truth.play();
        if let SolveStatus::Confirmed(solved) = solver.push(Sighting::of(last)) {
            return (solved, truth, (position + 1).saturating_sub(before));
        }
    }
    panic!("1000 次观测仍未确认");
}

fn wrong_confirmations(random: &mut Random, slip: Slip, before: usize, rounds: usize) -> usize {
    (0..rounds)
        .filter(|_| {
            let (solved, truth, _) = first_confirmation(random, slip, before);
            assert_eq!(solved.physical, truth.physical);
            if solved.current == truth.state {
                return false;
            }
            match slip {
                Slip::Missed => assert_eq!(step(solved.current), truth.state),
                Slip::Repeated => assert_eq!(solved.current, step(truth.state)),
            }
            true
        })
        .count()
}

/// 求解器发现不了落在末段的滑移：其后还有 r 次观测时，约 2^-r 的概率确认一个差一步的位置。
/// 位置的可靠性要由观测闭环负责，这条测试记下求解器保证不了的部分。
#[test]
fn a_slip_near_the_end_goes_unnoticed_with_halving_probability() {
    let mut random = Random(0x56);
    for after in [1, 2, 3, 6] {
        let wrong = wrong_confirmations(&mut random, Slip::Missed, 161 - after, 400);
        let expected = 400 >> after;
        println!("漏记，其后 {after} 次：{wrong}/400");
        assert!(wrong.abs_diff(expected) <= 40, "{after}: {wrong}");
    }
    for after in [11, 21, 32, 61, 121] {
        assert_eq!(
            wrong_confirmations(&mut random, Slip::Missed, 161 - after, 60),
            0,
            "{after}"
        );
    }
}

/// 同一次动作被记成两次。模拟方式：第 `160 - after` 次观测之后，把刚才那次的动作类别原样再推一条，
/// 真实状态不前进；之后 `after` 次照常一次推进记一条，第一次确认时比对位置。
///
/// 多出来的那一条占了下一次推进的位置，它自己也要碰巧与下一次的动作相同才不露馅，
/// 所以没被发现的概率约为 2^-(after+1)，比漏记多减半一次。随机数种子固定，
/// 这里的数字就是接入设计第 6.8 节表里的数字。
#[test]
fn a_repeated_record_near_the_end_goes_unnoticed_half_as_often_as_a_missed_one() {
    let mut random = Random(0x59);
    let wrong = [0, 2, 5].map(|after| {
        let wrong = wrong_confirmations(&mut random, Slip::Repeated, 160 - after, 400);
        assert!(wrong.abs_diff(200 >> after) <= 40, "{after}: {wrong}");
        wrong
    });
    assert_eq!(wrong, [207, 52, 5]);
    for after in [11, 21, 32, 61, 121] {
        assert_eq!(
            wrong_confirmations(&mut random, Slip::Repeated, 160 - after, 60),
            0,
            "{after}"
        );
    }
}

/// 会话层“最近一次可疑事件之后要有 32 次已分类观测”的依据：带上这一条，末段的漏记全部暴露。
#[test]
fn a_clean_tail_of_32_exposes_the_slip() {
    let mut random = Random(0x57);
    for after in [1, 3, 11] {
        let before = 161 - after;
        for _ in 0..100 {
            let mut truth = Animation::random(&mut random);
            let mut solver = solver();
            for position in 0..1000 {
                if position == before {
                    truth.play();
                }
                let status = solver.push(Sighting::of(truth.play()));
                if let SolveStatus::Confirmed(solved) = status
                    && position + 1 >= before + 32
                {
                    assert_truth(&solved, &truth);
                    break;
                }
                assert!(position < 999);
            }
        }
    }
}

/// P4：只有一次滑移时，确认的结果等于真值，或只差一步；差一步时滑移之后的观测少于 32 次。
///
/// 这条有约 2^-32 的理论例外（32 次观测碰巧都与差一步的解相符），测试的规模碰不到。
#[test]
fn p4_a_single_slip_is_off_by_at_most_one_step_near_the_end() {
    let mut random = Random(0x58);
    for round in 0..200 {
        let slip = if round % 2 == 0 {
            Slip::Missed
        } else {
            Slip::Repeated
        };
        let before = 1 + random.below(160) as usize;
        let (solved, truth, after) = first_confirmation(&mut random, slip, before);
        if solved.current == truth.state {
            continue;
        }
        let neighbour = match slip {
            Slip::Missed => step(solved.current) == truth.state,
            Slip::Repeated => solved.current == step(truth.state),
        };
        assert!(neighbour && after < 32, "{before} {after} {solved:?}");
    }
}

/// 滑移被发现后，窗口从不晚于出错点的位置重新开始：出错点之后的观测一条都不会白费。
#[test]
fn the_kept_suffix_never_starts_after_the_slip() {
    let mut random = Random(0x59);
    let mut earliest = 0;
    for _ in 0..100 {
        let before = 20 + random.below(100) as usize;
        let (solved, truth, _) = first_confirmation(&mut random, Slip::Missed, before);
        assert_truth(&solved, &truth);
        let discarded = solved.discarded as usize;
        assert!(0 < discarded && discarded <= before, "{discarded} {before}");
        earliest = earliest.max(before - discarded);
        // 滑移之前恰好剩下一条时，它会被当成一次误判剔除，状态仍是对的。
        assert!(
            solved
                .corrected
                .is_none_or(|position| (position as usize) < before)
        );
    }
    // 出错点之前有几条碰巧相符的会一起留下，每多一条概率减半。
    assert!(earliest <= 16, "{earliest}");
}

/// 位置和计数都从新建或断点算起，分不清的也占位置。
#[test]
fn reported_positions_count_unclear_and_discarded_observations() {
    let mut random = Random(0x5A);
    let mut truth = Animation::random(&mut random);
    let mut solver = solver();
    for _ in 0..90 {
        solver.push(Sighting::of(truth.play()));
    }
    // 断点：之间推进了几次不知道，之前的观测不再参与，位置重新计数。
    for _ in 0..7 {
        truth.play();
    }
    solver.break_here();
    let mut solved = None;
    for position in 0..400 {
        if position == 100 {
            truth.play(); // 漏记。
        }
        let class = truth.play();
        let sighting = match position {
            5 | 120 | 121 => Sighting::UNCLEAR,
            200 => Sighting::of(class.other()),
            _ => Sighting::of(class),
        };
        if let SolveStatus::Confirmed(result) = solver.push(sighting) {
            solved = Some((position, result));
            break;
        }
    }
    let (position, solved) = solved.unwrap();
    assert_truth(&solved, &truth);
    assert_eq!(solved.corrected, Some(200));
    // 漏记之外还有一次误判，窗口可以从漏记点之后开始，但不会越过两次分不清。
    assert!((1..=120).contains(&solved.discarded), "{solved:?}");
    // 窗口从 `discarded` 开始，减去两次分不清和被剔除的一次。
    assert_eq!(solved.used, position + 1 - solved.discarded - 3);
    assert_eq!(solved.redundancy, 44);
}

/// 按规则逐字重写的求解器，每次都对整个窗口从头消元，不用校验组。
struct Reference {
    window: Vec<(u32, u128, bool)>,
    advances: u32,
    row: u128,
    discarded: u32,
    /// 错误的做法：一旦只剩一条可疑方程就当场从窗口里删掉。
    eager: bool,
}

/// 消元结果：秩，以及无矛盾且秩满时的解（状态，极性）。有矛盾时返回 `None`。
fn reduce(equations: impl Iterator<Item = (u128, bool)>) -> Option<(usize, Option<(u128, bool)>)> {
    // 极性列总是 1，所以用第一条与其余各条相加消去它，剩下的只含状态。
    let mut equations = equations.peekable();
    let Some(&first) = equations.peek() else {
        return Some((0, None));
    };
    let mut rows = [(0_u128, false); 128];
    let mut rank = 1;
    for (mut row, mut value) in equations.skip(1) {
        row ^= first.0;
        value ^= first.1;
        while row != 0 {
            let pivot = row.ilog2() as usize;
            if rows[pivot].0 == 0 {
                rows[pivot] = (row, value);
                rank += 1;
                break;
            }
            row ^= rows[pivot].0;
            value ^= rows[pivot].1;
        }
        if row == 0 && value {
            return None;
        }
    }
    let solution = (rank == 129).then(|| {
        let state = rows
            .iter()
            .enumerate()
            .fold(0_u128, |state, (pivot, (row, value))| {
                let bit = value ^ ((row & state).count_ones() & 1 == 1);
                state | u128::from(bit) << pivot
            });
        (state, first.1 ^ ((first.0 & state).count_ones() & 1 == 1))
    });
    Some((rank, solution))
}

impl Reference {
    fn new(eager: bool) -> Self {
        Self {
            window: Vec::new(),
            advances: 0,
            row: 1 | 1 << 64,
            discarded: 0,
            eager,
        }
    }

    fn without(&self, skipped: Option<usize>) -> Option<(usize, Option<(u128, bool)>)> {
        let kept = self
            .window
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != skipped);
        reduce(kept.map(|(_, &(_, row, value))| (row, value)))
    }

    fn push(&mut self, sighting: Sighting) -> SolveStatus {
        if let Some(class) = sighting.class {
            self.window
                .push((self.advances, self.row, class == MotionClass::B));
        }
        self.advances += 1;
        self.row = transpose_step(self.row);

        let mut skipped = None;
        let mut threshold = 32;
        let mut ambiguous = false;
        if self.without(None).is_none() {
            let suspects: Vec<_> = (0..self.window.len())
                .filter(|&index| self.without(Some(index)).is_some())
                .collect();
            match suspects[..] {
                [] => {
                    while self.without(None).is_none() {
                        // 最长一致后缀：从前往后删到没有矛盾为止。
                        self.discarded = self.window.remove(0).0 + 1;
                    }
                }
                [only] if self.eager => drop(self.window.remove(only)),
                [only] => (skipped, threshold) = (Some(only), 44),
                _ => ambiguous = true,
            }
        }
        // 多条可疑时只报告进度。去掉其中任何一条，秩都相同。
        let pending = ambiguous || skipped.is_some();
        let shown = if ambiguous {
            (0..self.window.len()).find(|&index| self.without(Some(index)).is_some())
        } else {
            skipped
        };
        let (rank, solution) = self.without(shown).unwrap();
        let used = self.window.len() - usize::from(shown.is_some());
        let redundancy = used - rank;
        match solution {
            Some((state, polarity)) if !ambiguous && redundancy >= threshold => {
                let Some(mut state) = State::new(state as u64, (state >> 64) as u64) else {
                    return SolveStatus::Degenerate;
                };
                for _ in 0..self.advances {
                    state = step(state);
                }
                SolveStatus::Confirmed(Solved {
                    current: state,
                    physical: if polarity {
                        MotionClass::B
                    } else {
                        MotionClass::A
                    },
                    redundancy: redundancy as u16,
                    used: used as u32,
                    corrected: skipped.map(|index| self.window[index].0),
                    discarded: self.discarded,
                })
            }
            _ => SolveStatus::Collecting {
                known: self.window.len() as u32,
                rank: rank as u8,
                redundancy: redundancy as u16,
                pending_conflict: pending,
            },
        }
    }
}

/// 步进矩阵的转置作用在一行上，按“逐个基向量步进再取内积”的定义计算。
fn transpose_step(row: u128) -> u128 {
    (0..128).fold(0, |result, bit| {
        let basis = 1_u128 << bit;
        let next = step(State::new(basis as u64, (basis >> 64) as u64).unwrap());
        let next = u128::from(next.s0()) | u128::from(next.s1()) << 64;
        result | u128::from((row & next).count_ones() & 1) << bit
    })
}

/// 整个状态机与从头重算的参考实现逐次一致，包括各项计数。
#[test]
fn the_incremental_solver_matches_the_reference() {
    let mut random = Random(0x5B);
    // 判反位置；漏记位置（观测流长度之外表示没有）。
    for (flips, missed) in [
        (vec![12], 999),
        (vec![10, 138, 151], 999),
        (vec![30, 31, 90, 140], 999),
        (vec![], 120),
        (vec![70, 200], 40),
    ] {
        let mut truth = Animation::random(&mut random);
        let (mut solver, mut reference) = (solver(), Reference::new(false));
        for position in 0..230 {
            if position == missed {
                truth.play();
            }
            let class = truth.play();
            let sighting = if random.below(25) == 0 {
                Sighting::UNCLEAR
            } else if flips.contains(&position) {
                Sighting::of(class.other())
            } else {
                Sighting::of(class)
            };
            assert_eq!(
                solver.push(sighting),
                reference.push(sighting),
                "{flips:?} {missed} {position}"
            );
        }
    }
}

/// 规则 2 的反例：可疑方程当场删掉时，这两组判反会让一条正确的观测被删，随后确认错误的状态。
/// 正确的做法是攒够冗余之前把它留在窗口里。
#[test]
fn dropping_the_suspect_equation_early_would_confirm_a_wrong_state() {
    let mut random = Random(0x5C);
    for flips in [[10, 138, 151], [10, 145, 160]] {
        let mut truth = Animation::random(&mut random);
        let (mut solver, mut eager) = (solver(), Reference::new(true));
        let mut fooled = false;
        for position in 0..400 {
            let class = truth.play();
            let sighting = Sighting::of(if flips.contains(&position) {
                class.other()
            } else {
                class
            });
            if !fooled && let SolveStatus::Confirmed(solved) = eager.push(sighting) {
                assert_ne!(solved.current, truth.state, "{flips:?}：反例失效");
                fooled = true;
            }
            if let SolveStatus::Confirmed(solved) = solver.push(sighting) {
                assert_truth(&solved, &truth);
                assert!(fooled);
                break;
            }
            assert!(position < 399);
        }
    }
}

/// 极性已知的 128 次观测直接求解，与逐步推进的结果一致。
#[test]
fn state_after_128_inverts_the_motion_sequence() {
    let mut random = Random(0x5D);
    for _ in 0..200 {
        let mut state = random.state();
        let motions = std::array::from_fn(|_| {
            let motion = motion_at(state);
            state = step(state);
            motion
        });
        assert_eq!(state_after_128(&motions), Some(state));
    }
    assert_eq!(state_after_128(&[Motion::Physical; 128]), None);
    let mut special = State::new(0xE3B3_ABB4_B394_95B9, 0xE9D1_475C_E937_EDB8).unwrap();
    for _ in 0..128 {
        special = step(special);
    }
    assert_eq!(state_after_128(&[Motion::Special; 128]), Some(special));
}
