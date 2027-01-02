//! 重定位的性质测试（设计稿第 6.7 节）。

mod support;

use support::{Random, motion_of, step};
use swsh_rng::{
    jump::{jump, jump_back},
    observe::{Motion, MotionClass, Sighting},
    prng::State,
    relocate::{RelocateStatus, Relocator, Window},
};

const MARGIN: u8 = 20;

fn window(lo: i64, hi: i64) -> Window {
    Window::new(lo, hi).unwrap()
}

fn at(base: State, offset: i64) -> State {
    if offset < 0 {
        jump_back(base, offset.unsigned_abs())
    } else {
        jump(base, offset as u64)
    }
}

/// 推进一次并返回看到的类别。
fn play(state: &mut State, physical: MotionClass) -> Sighting {
    let motion = motion_of(*state);
    *state = step(*state);
    Sighting::of(if motion == Motion::Physical {
        physical
    } else {
        physical.other()
    })
}

#[test]
fn window_rejects_reversed_oversized_and_overflowing_ranges() {
    let max = Window::MAX_LEN as i64;
    assert_eq!(Window::new(1, 0), None);
    assert_eq!(window(-16, 0).len(), 17);
    assert_eq!(window(-16, max - 17).len(), Window::MAX_LEN);
    assert_eq!(Window::new(-16, max - 16), None);
    assert_eq!(Window::new(i64::MIN, i64::MAX), None);
    assert_eq!(Window::new(i64::MAX, i64::MAX), None);
    assert_eq!(Window::new(i64::MIN, i64::MIN), None);
    assert!(Window::new(1 << 62, 1 << 62).is_some());
}

/// 真实位置在范围内时必定找到，偏移可以为负；门槛恰好是 `ceil(log2(长度)) + 余量`。
#[test]
fn finds_the_position_at_the_threshold() {
    let mut random = Random(0x61);
    for (lo, hi, bits) in [
        (-16, 0, 5),
        (-16, 15, 5),
        (-16, 16, 6),
        (100, 100, 0),
        (-16, 99_983, 17),
    ] {
        for truth in [lo, hi, lo + random.below((hi - lo) as u64 + 1) as i64] {
            for physical in [MotionClass::A, MotionClass::B] {
                let base = random.state();
                let mut state = at(base, truth);
                let mut relocator = Relocator::new(base, window(lo, hi), physical, MARGIN);
                let needed = bits + u32::from(MARGIN);
                for count in 1..needed {
                    let status = relocator.push(play(&mut state, physical));
                    let RelocateStatus::Collecting {
                        candidates,
                        known,
                        needed: shown,
                    } = status
                    else {
                        panic!("{status:?}")
                    };
                    assert_eq!((known, shown), (count, needed));
                    // 观测不够时不扫描，也就不下“没有候选”的结论。
                    assert_eq!(candidates.is_some(), count >= bits);
                    assert!(candidates.is_none_or(|count| count >= 1));
                }
                let offset_now = truth + i64::from(needed);
                let status = relocator.push(play(&mut state, physical));
                assert_eq!(
                    status,
                    RelocateStatus::Found {
                        offset_at_start: truth,
                        offset_now,
                        current: state
                    }
                );
                assert_eq!(at(base, offset_now), state);
            }
        }
    }
}

/// 分不清的观测不计入门槛，但占一步。
#[test]
fn unclear_observations_advance_without_counting() {
    let mut random = Random(0x62);
    let base = random.state();
    let mut state = at(base, 300);
    let mut relocator = Relocator::new(base, window(0, 1023), MotionClass::B, MARGIN);
    let mut pushes = 0;
    let status = loop {
        let seen = play(&mut state, MotionClass::B);
        pushes += 1;
        let status = relocator.push(if pushes % 3 == 0 {
            Sighting::UNCLEAR
        } else {
            seen
        });
        if matches!(status, RelocateStatus::Found { .. }) {
            break status;
        }
        assert!(pushes < 100);
    };
    // 30 次已分类观测要 44 次推进：第 3、6、…、42 次分不清。
    assert_eq!(pushes, 44);
    assert_eq!(
        status,
        RelocateStatus::Found {
            offset_at_start: 300,
            offset_now: 344,
            current: state
        }
    );
}

/// 先把整段动作存下来再逐个起点比对的朴素实现。
fn store_then_filter(base: State, window: Window, seen: &[Option<Motion>]) -> Vec<i64> {
    let mut state = at(base, window.lo());
    let motions: Vec<_> = (0..window.len() as usize + seen.len())
        .map(|_| {
            let motion = motion_of(state);
            state = step(state);
            motion
        })
        .collect();
    (0..window.len() as usize)
        .filter(|&start| {
            seen.iter()
                .zip(&motions[start..])
                .all(|(seen, motion)| seen.is_none_or(|seen| seen == *motion))
        })
        .map(|start| window.lo() + start as i64)
        .collect()
}

/// 候选数和最终位置与朴素实现逐次一致。真实位置放在扫描分块（65,536）的两侧和范围两端，
/// 观测里夹着分不清的，首次扫描时的观测串有长有短，会跨 64 位字。
#[test]
fn streaming_scan_matches_store_then_filter() {
    let mut random = Random(0x63);
    let lo = -40_i64;
    let hi = lo + 140_000;
    for (truth, unclear_percent) in [
        (lo, 0),
        (lo + 65_535, 20),
        (lo + 65_536, 75),
        (lo + 65_500, 80),
        (lo + 131_071, 50),
        (lo + 131_072, 0),
        (hi, 75),
        (hi + 1, 30),
    ] {
        let base = random.state();
        let mut state = at(base, truth);
        let range = window(lo, hi);
        let mut relocator = Relocator::new(base, range, MotionClass::A, 4);
        let mut seen = Vec::new();
        let mut scanned = 0;
        while scanned < 6 {
            let motion = motion_of(state);
            let sighting = play(&mut state, MotionClass::A);
            let unclear = random.below(100) < unclear_percent;
            seen.push((!unclear).then_some(motion));
            let status = relocator.push(if unclear { Sighting::UNCLEAR } else { sighting });
            if let RelocateStatus::Collecting {
                candidates: None, ..
            } = status
            {
                continue;
            }
            scanned += 1;
            let expected = store_then_filter(base, range, &seen);
            match status {
                RelocateStatus::NoCandidate => assert!(expected.is_empty()),
                RelocateStatus::Collecting { candidates, .. } => {
                    assert_eq!(candidates, Some(expected.len() as u64));
                }
                RelocateStatus::Found {
                    offset_at_start,
                    offset_now,
                    current,
                } => {
                    assert_eq!(expected, [offset_at_start]);
                    assert_eq!(offset_now, offset_at_start + seen.len() as i64);
                    assert_eq!(current, at(base, offset_now));
                }
            }
        }
    }
}

/// 放大范围之后门槛按新长度重算，观测不够新门槛的位数时先不扫描；够了之后的结果
/// 与一开始就用大范围相同。
#[test]
fn widening_recomputes_the_threshold_and_defers_the_scan() {
    let mut random = Random(0x64);
    for _ in 0..20 {
        let base = random.state();
        let mut state = at(base, 3_000);
        let mut relocator = Relocator::new(base, window(-16, 0), MotionClass::A, MARGIN);
        let mut direct = Relocator::new(base, window(-16, 4_079), MotionClass::A, MARGIN);
        let mut known = 0;
        // 小范围里没有真实位置，很快扫空。
        loop {
            let sighting = play(&mut state, MotionClass::A);
            direct.push(sighting);
            known += 1;
            if relocator.push(sighting) == RelocateStatus::NoCandidate {
                break;
            }
            assert!(known < 25, "范围外的真实位置不该被接受");
        }
        let mut status = relocator.widen(window(-16, 4_079));
        loop {
            match status {
                RelocateStatus::Collecting {
                    candidates,
                    known: shown,
                    needed,
                } => {
                    assert_eq!((shown, needed), (known, 32));
                    assert_eq!(candidates.is_some(), known >= 12);
                }
                RelocateStatus::Found {
                    offset_at_start,
                    current,
                    ..
                } => {
                    assert_eq!((offset_at_start, current, known), (3_000, state, 32));
                    break;
                }
                RelocateStatus::NoCandidate => panic!("真实位置在范围内"),
            }
            let sighting = play(&mut state, MotionClass::A);
            known += 1;
            status = relocator.push(sighting);
            assert_eq!(status, direct.push(sighting));
        }
    }
}

/// 观测已经足够时，放大范围当场用已有观测给出结论，不用再按。
#[test]
fn widening_reuses_the_observations_already_made() {
    let mut random = Random(0x65);
    let base = random.state();
    let mut state = at(base, 3_000);
    let mut relocator = Relocator::new(base, window(0, 15), MotionClass::A, MARGIN);
    for _ in 0..40 {
        relocator.push(play(&mut state, MotionClass::A));
    }
    assert_eq!(
        relocator.widen(window(-16, 4_079)),
        RelocateStatus::Found {
            offset_at_start: 3_000,
            offset_now: 3_040,
            current: state
        }
    );
}

/// 按第 6.7 节的扩窗公式一路放大：下界夹在 -16，长度逐次乘 8，真实位置终会落进来。
#[test]
fn repeated_widening_reaches_a_distant_position() {
    let mut random = Random(0x66);
    for (lo, hi, truth) in [(-16, 0, 200_000), (50_000, 50_100, -9), (500, 2_000, 9_000)] {
        let base = random.state();
        let mut state = at(base, truth);
        let mut range = window(lo, hi);
        let mut relocator = Relocator::new(base, range, MotionClass::A, MARGIN);
        let mut pushes = 0;
        let found = loop {
            let mut status = relocator.push(play(&mut state, MotionClass::A));
            pushes += 1;
            while status == RelocateStatus::NoCandidate {
                let len = range.len() as i64;
                let grow = (8 * len).min(Window::MAX_LEN as i64) - len;
                assert!(grow > 0);
                let lo = (range.lo() - grow / 2).max(-16);
                range = window(lo, lo + len + grow - 1);
                status = relocator.widen(range);
            }
            if let RelocateStatus::Found {
                offset_at_start,
                current,
                ..
            } = status
            {
                break (offset_at_start, current);
            }
            assert!(pushes < 80);
        };
        assert_eq!(found, (truth, state));
    }
}

#[test]
#[should_panic(expected = "必须包含原范围")]
fn widening_to_a_range_without_the_old_one_is_a_caller_error() {
    let mut relocator = Relocator::new(Random(1).state(), window(0, 100), MotionClass::A, MARGIN);
    relocator.widen(window(1, 5_000));
}

/// 一次误判把真实位置筛掉，表现为没有候选，不会接受别的位置。
#[test]
fn a_misread_leaves_no_candidate() {
    let mut random = Random(0x67);
    for _ in 0..50 {
        let base = random.state();
        let mut state = at(base, 77);
        let mut relocator = Relocator::new(base, window(-16, 1_000), MotionClass::A, MARGIN);
        let mut last = None;
        for position in 0..30 {
            let sighting = play(&mut state, MotionClass::A);
            let class = sighting.class.unwrap();
            last = Some(relocator.push(if position == 5 {
                Sighting::of(class.other())
            } else {
                sighting
            }));
        }
        assert_eq!(last, Some(RelocateStatus::NoCandidate));
    }
}

/// 余量取 20 的依据：真实位置不在范围里时，误接受的概率每多一位余量减半。
#[test]
fn false_positives_halve_with_every_margin_bit() {
    let mut random = Random(0x68);
    for (margin, allowed) in [(0, 90..=190), (4, 8..=45), (8, 0..=8), (16, 0..=1)] {
        let wrong = (0..400)
            .filter(|_| {
                let base = random.state();
                let mut state = random.state();
                let mut relocator = Relocator::new(base, window(0, 4_095), MotionClass::A, margin);
                (0..12 + margin)
                    .map(|_| relocator.push(play(&mut state, MotionClass::A)))
                    .any(|status| matches!(status, RelocateStatus::Found { .. }))
            })
            .count();
        println!("余量 {margin}：{wrong}/400");
        assert!(allowed.contains(&wrong), "余量 {margin}：{wrong}");
    }
}
