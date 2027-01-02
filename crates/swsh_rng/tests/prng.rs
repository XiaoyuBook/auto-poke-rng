//! 发生器与跳步的自洽性质，以及设计稿里的字面量向量。

mod support;

use std::num::NonZeroU32;

use support::Random;
use swsh_rng::{
    jump::{advances_between, jump, jump_back},
    prng::{State, Xoroshiro128Plus},
};

fn bound(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

/// 按定义逐位重写的步进，独立于生产实现。
fn reference_next(s0: &mut u64, s1: &mut u64) -> u64 {
    let output = s0.wrapping_add(*s1);
    let mixed = *s0 ^ *s1;
    *s0 = s0.rotate_left(24) ^ mixed ^ mixed << 16;
    *s1 = mixed.rotate_left(37);
    output
}

#[test]
fn zero_state_cannot_be_constructed() {
    assert_eq!(State::new(0, 0), None);
    assert!(State::new(0, 1).is_some());
    assert!(State::new(1, 0).is_some());
}

#[test]
fn next_matches_the_definition_and_prev_undoes_it() {
    let mut random = Random(1);
    for _ in 0..1000 {
        let start = random.state();
        let (mut s0, mut s1) = (start.s0(), start.s1());
        let mut rng = Xoroshiro128Plus::new(start);
        let mut outputs = Vec::new();
        for _ in 0..8 {
            let output = rng.next();
            assert_eq!(output, reference_next(&mut s0, &mut s1));
            assert_eq!(rng.state(), State::new(s0, s1).unwrap());
            outputs.push(output);
        }
        for output in outputs.into_iter().rev() {
            assert_eq!(rng.prev(), output);
        }
        assert_eq!(rng.state(), start);
    }
}

#[test]
fn fixed_seed_fills_the_second_word_with_the_game_constant() {
    for seed in [0, 1, 0xDEAD_BEEF, u32::MAX] {
        let state = Xoroshiro128Plus::from_fixed_seed(seed).state();
        assert_eq!(
            (state.s0(), state.s1()),
            (u64::from(seed), 0x82A2_B175_229D_6A5B)
        );
    }
}

/// 设计稿第 3.1 节的字面量：首个输出低 32 位全 1，正好覆盖上界 `0xFFFF_FFFF` 的重抽分支。
#[test]
fn next_int_matches_the_literal_vectors() {
    let start = State::new(0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210).unwrap();
    assert_eq!(Xoroshiro128Plus::new(start).next(), u64::MAX);
    for (limit, expected) in [
        (1, (0, 1)),
        (2, (1, 1)),
        (0x8000_0000, (0x7FFF_FFFF, 1)),
        (0xFFFF_FFFF, (0xEF01_DCB9, 2)),
    ] {
        assert_eq!(
            Xoroshiro128Plus::new(start).next_int(bound(limit)),
            expected
        );
    }
}

#[test]
fn next_int_stays_in_range_and_reports_every_advance() {
    let mut random = Random(2);
    // 上游用到的全部上界。
    let bounds = [
        1,
        2,
        4,
        6,
        10,
        20,
        25,
        28,
        32,
        50,
        61,
        91,
        100,
        128,
        129,
        361,
        1000,
        20001,
        0xFFFF_FFFF,
    ];
    for limit in bounds {
        let mut rejected = 0;
        for _ in 0..2000 {
            let start = random.state();
            let mut rng = Xoroshiro128Plus::new(start);
            let (value, advances) = rng.next_int(bound(limit));
            assert!(value < limit);
            assert_eq!(jump(start, u64::from(advances)), rng.state());
            // 逐次核对：前面几次都该被拒绝，最后一次给出返回值。
            let mask = (0..=32)
                .map(|bits| (1_u64 << bits) - 1)
                .find(|mask| *mask >= u64::from(limit - 1))
                .unwrap();
            let mut replay = Xoroshiro128Plus::new(start);
            for _ in 1..advances {
                assert!(replay.next() & mask >= u64::from(limit));
            }
            assert_eq!(replay.next() & mask, u64::from(value));
            rejected += u32::from(advances > 1);
        }
        // 上界是 2 的幂时从不重抽；0xFFFF_FFFF 的重抽概率是 2^-32，由字面量用例覆盖。
        if limit.is_power_of_two() || limit == 0xFFFF_FFFF {
            assert_eq!(rejected, 0, "上界 {limit}");
        } else {
            assert!(rejected > 0, "上界 {limit} 的样本没有覆盖重抽");
        }
    }
}

#[test]
fn jump_equals_stepping_and_jump_back_is_its_inverse() {
    let mut random = Random(3);
    let fixed = [0, 1, 2, 127, 128, 129, 1000];
    let drawn: Vec<u64> = (0..60).map(|_| random.below(5000)).collect();
    for advances in fixed.into_iter().chain(drawn) {
        let start = random.state();
        let mut forward = Xoroshiro128Plus::new(start);
        let mut backward = Xoroshiro128Plus::new(start);
        for _ in 0..advances {
            forward.next();
            backward.prev();
        }
        assert_eq!(jump(start, advances), forward.state(), "前进 {advances}");
        assert_eq!(
            jump_back(start, advances),
            backward.state(),
            "后退 {advances}"
        );
    }
    for advances in [1 << 20, 1 << 40, (1 << 63) + 5, u64::MAX] {
        let start = random.state();
        assert_eq!(jump_back(jump(start, advances), advances), start);
        assert_eq!(jump(jump_back(start, advances), advances), start);
    }
    let start = random.state();
    assert_eq!(jump(jump(start, 1 << 40), 1 << 40), jump(start, 1 << 41));
    assert_eq!(
        jump(jump(start, 12_345_678), 987_654_321),
        jump(start, 999_999_999)
    );
}

#[test]
fn advances_between_counts_steps_up_to_and_including_the_limit() {
    let start = Random(4).state();
    for distance in [0, 1, 50, 300] {
        let target = jump(start, distance);
        assert_eq!(advances_between(start, target, distance), Some(distance));
        assert_eq!(advances_between(start, target, u64::MAX), Some(distance));
        if distance > 0 {
            assert_eq!(advances_between(start, target, distance - 1), None);
        }
    }
    // 方向相反时在上限内找不到。
    assert_eq!(advances_between(jump(start, 5), start, 1000), None);
}
