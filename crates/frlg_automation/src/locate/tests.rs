//! 附录 C.5：定位规则的属性与反例，并与一份独立写的穷举参考实现对拍。
use super::*;
use std::collections::BTreeSet;

// 固定种子的伪随机数，失败时按打印的组号即可重现（R.4）。
struct Random(u64);

impl Random {
    fn below(&mut self, limit: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as i64) % limit
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for at in (1..items.len()).rev() {
            items.swap(at, self.below(at as i64 + 1) as usize);
        }
    }
}

/// 每行 21 ms 的示意启动表，只为造点。真实的表由流程用例覆盖。
fn point(row: i32, frames: i64) -> Point {
    Point {
        ms: 60_000 + 21 * row,
        frames,
        row,
    }
}

fn located(rounds: &[Vec<Point>]) -> Locator {
    let mut locator = Locator::default();
    for points in rounds {
        locator.record(points);
    }
    locator
}

/// 对照用的结论：覆盖轮数、帧数跨度、Seed 跨度和四条边，唯一时才有。
type Answer = Option<(usize, i64, i64, i32, i32)>;

/// 只按附录 C.5 的文字写的穷举：枚举任意两个候选围成的矩形，逐轮数有没有候选在里面。
fn exhaustive(rounds: &[Vec<Point>]) -> Answer {
    let mut kept: Vec<BTreeSet<Point>> = Vec::new();
    for points in rounds {
        let set: BTreeSet<_> = points.iter().copied().collect();
        if (1..=200).contains(&set.len()) && !kept.contains(&set) {
            kept.push(set);
            if kept.len() > 12 {
                kept.remove(0);
            }
        }
    }
    let times: BTreeSet<i32> = kept.iter().flatten().map(|p| p.ms).collect();
    let frames: BTreeSet<i64> = kept.iter().flatten().map(|p| p.frames).collect();
    let mut all = Vec::new();
    for &left in &times {
        for &right in times
            .iter()
            .filter(|&&right| right >= left && right - left <= 100)
        {
            for &low in &frames {
                for &high in frames
                    .iter()
                    .filter(|&&high| high >= low && high - low <= 30)
                {
                    let inside = |p: &Point| {
                        p.ms >= left && p.ms <= right && p.frames >= low && p.frames <= high
                    };
                    let votes = kept.iter().filter(|round| round.iter().any(inside)).count();
                    if votes >= 3 && votes * 2 > kept.len() {
                        all.push((votes, low, high, left, right));
                    }
                }
            }
        }
    }
    let rank = |&(votes, low, high, left, right): &(usize, i64, i64, i32, i32)| {
        (std::cmp::Reverse(votes), high - low, right - left)
    };
    let best = all.iter().map(rank).min()?;
    let mut winners = all.iter().filter(|one| rank(one) == best);
    let only = *winners.next()?;
    winners.next().is_none().then_some(only)
}

fn answer(locator: &Locator) -> Answer {
    locator.region().map(|region| {
        (
            region.rounds,
            *region.frames.start(),
            *region.frames.end(),
            *region.ms.start(),
            *region.ms.end(),
        )
    })
}

// 与穷举参考实现对拍。候选挤在很小的范围里，平手、边界和重复都常见。
#[test]
fn regions_match_the_exhaustive_reference() {
    let mut random = Random(42);
    let (mut unique, mut none) = (0, 0);
    for sample in 0..1500 {
        let (rows, frames) = [(6, 12), (12, 50), (14, 90)][sample % 3];
        let rounds: Vec<Vec<_>> = (0..random.below(7))
            .map(|_| {
                (0..random.below(5))
                    .map(|_| point(random.below(rows) as i32, random.below(frames)))
                    .collect()
            })
            .collect();
        let expected = exhaustive(&rounds);
        let locator = located(&rounds);
        assert_eq!(answer(&locator), expected, "第 {sample} 组 {rounds:?}");
        for points in &rounds {
            let inside: BTreeSet<_> = points
                .iter()
                .filter(|p| {
                    expected.is_some_and(|(_, low, high, left, right)| {
                        (left..=right).contains(&p.ms) && (low..=high).contains(&p.frames)
                    })
                })
                .collect();
            let picked = locator.pick(points).map(|at| points[at]);
            let only = (inside.len() == 1).then(|| **inside.first().unwrap());
            assert_eq!(picked, only, "第 {sample} 组 {points:?}");
        }
        *(if expected.is_some() {
            &mut unique
        } else {
            &mut none
        }) += 1;
    }
    assert!(unique > 200 && none > 200, "{unique} {none}");
}

/// 一组模拟轮次：真实个体带固定偏差和抖动，每轮另有至多 15 个散开的假候选。
/// `apart` 时假候选都离固定偏差 60 帧以上，不会混进来。返回各轮候选和真实落点。
fn simulated(
    random: &mut Random,
    count: usize,
    offset: (i32, i64),
    apart: bool,
) -> (Vec<Vec<Point>>, Vec<Point>) {
    let mut truths = Vec::new();
    let rounds = (0..count)
        .map(|_| {
            // 附录 C.7：Seed 抖动 ±2 行，帧数抖动 ±10 帧，都在跨度上限之内。
            let truth = point(
                offset.0 + random.below(5) as i32 - 2,
                offset.1 + random.below(21) - 10,
            );
            truths.push(truth);
            let mut points = vec![truth];
            for _ in 0..random.below(16) {
                let fake = point(random.below(41) as i32 - 20, random.below(1001) - 500);
                if !apart || (fake.frames - offset.1).abs() > 60 {
                    points.push(fake);
                }
            }
            random.shuffle(&mut points);
            points
        })
        .collect();
    (rounds, truths)
}

// 验收标准：带固定偏差的模拟轮次能定出唯一的共同偏差，并认出每一轮真正的那一只。
#[test]
fn a_fixed_offset_is_found_and_every_true_individual_recognised() {
    let mut random = Random(4242);
    for sample in 0..300 {
        let offset = (random.below(21) as i32 - 10, random.below(401) - 200);
        let count = 3 + random.below(10) as usize;
        let (rounds, truths) = simulated(&mut random, count, offset, true);
        let distinct: BTreeSet<_> = rounds.iter().cloned().map(BTreeSet::from_iter).collect();
        if distinct.len() < 3 {
            continue;
        }
        let locator = located(&rounds);
        let region = locator
            .region()
            .unwrap_or_else(|| panic!("第 {sample} 组没有定出 {offset:?}"));
        assert_eq!(region.rounds, distinct.len(), "第 {sample} 组");
        for (points, truth) in rounds.iter().zip(&truths) {
            let at = locator.pick(points).expect("只有真实的那一只在里面");
            assert_eq!(points[at], *truth, "第 {sample} 组");
        }
        let (row, frames) = locator.expected();
        assert!(
            (row - offset.0).abs() <= 2 && (frames - offset.1).abs() <= 10,
            "第 {sample} 组"
        );
    }
}

// 假候选可能恰好落在真实落点旁边，按 C.5 的规则仍有机会认错。这里按逐轮到达的次序数一遍，
// 约束它只能是少数：认错的一轮会按错误的落点校准，之后的轮次再把它拉回来。
#[test]
fn a_nearby_fake_is_rarely_mistaken_for_the_true_one() {
    let mut random = Random(4243);
    let (mut right, mut wrong) = (0, 0);
    for _ in 0..200 {
        let (rounds, truths) = simulated(&mut random, 12, (3, 80), false);
        let mut locator = Locator::default();
        for (points, truth) in rounds.iter().zip(&truths) {
            locator.record(points);
            if let Some(at) = locator.pick(points) {
                *(if points[at] == *truth {
                    &mut right
                } else {
                    &mut wrong
                }) += 1;
            }
        }
    }
    println!("认对 {right} 轮，认错 {wrong} 轮，共 2400 轮");
    assert!(right > 1200 && wrong * 20 < right, "{right} {wrong}");
}

// 验收标准：轮次不足时不校准，第三轮起才可能定出。
#[test]
fn fewer_than_three_rounds_never_settle() {
    let mut random = Random(3);
    for sample in 0..200 {
        let (rounds, truths) = simulated(&mut random, 3, (2, 40), true);
        // 三个互不相同的落点才是三轮证据。
        if truths[0] == truths[1] || truths[1] == truths[2] || truths[0] == truths[2] {
            continue;
        }
        let bare: Vec<_> = truths.iter().map(|&truth| vec![truth]).collect();
        for count in 0..3 {
            assert_eq!(
                located(&rounds[..count]).region(),
                None,
                "第 {sample} 组 {count}"
            );
            assert_eq!(
                located(&bare[..count]).region(),
                None,
                "第 {sample} 组 {count}"
            );
        }
        assert_eq!(located(&bare).region().unwrap().rounds, 3, "第 {sample} 组");
    }
}

// 验收标准：要过半数，正好一半不算。
#[test]
fn exactly_half_is_not_a_majority() {
    for agreeing in 3..=6 {
        for others in 0..=6 {
            let mut rounds: Vec<_> = (0..agreeing)
                .map(|i| vec![point(0, i64::from(i))])
                .collect();
            // 互相也对不上的几轮，各差 1000 帧。
            rounds.extend((0..others).map(|i| vec![point(0, 1000 * (i64::from(i) + 1))]));
            let region = located(&rounds).region();
            assert_eq!(
                region.is_some(),
                agreeing > others,
                "{agreeing} 对 {others}"
            );
        }
    }
}

// 验收标准：两个总跨度都含边界，多 1 就不算对上。
#[test]
fn spans_are_totals_and_inclusive() {
    let at = |ms, frames| vec![Point { ms, frames, row: 0 }];
    for span in 90..=110 {
        let rounds = [at(5000, 0), at(5000 + span / 2, 1), at(5000 + span, 2)];
        assert_eq!(
            located(&rounds).region().is_some(),
            span <= 100,
            "{span} ms"
        );
    }
    for span in 20..=40 {
        let rounds = [at(5000, -7), at(5001, span / 2 - 7), at(5002, span - 7)];
        assert_eq!(located(&rounds).region().is_some(), span <= 30, "{span} 帧");
    }
}

// 验收标准：超过 200 个候选的一轮整轮不参与，既不计票，也不进分母，更不能截断后参与。
#[test]
fn an_oversized_round_takes_no_part() {
    let crowd = |count: i64| -> Vec<_> {
        // 第一个就是能对上的那一只，截断到 200 个也还留着它。
        (0..count).map(|i| point(0, 5000 * i)).collect()
    };
    let two = [vec![point(0, 1)], vec![point(0, 2)]];
    for count in [199, 200, 201, 202, 1000] {
        let mut locator = located(&two);
        let points = crowd(count);
        assert_eq!(locator.record(&points), count <= 200, "{count}");
        assert_eq!(locator.rounds(), if count <= 200 { 3 } else { 2 });
        assert_eq!(locator.region().is_some(), count <= 200, "{count}");
        assert_eq!(locator.pick(&points).is_some(), count <= 200, "{count}");
    }
    // 已经定出的共同偏差不受影响，也不被挤出去。
    let mut locator = located(&[two.to_vec(), vec![vec![point(0, 3)]]].concat());
    let before = locator.region();
    for extra in 0..30 {
        assert!(!locator.record(&crowd(201 + extra)));
    }
    assert!(before.is_some() && locator.region() == before);
    // 重复的不算数，去重之后不超过 200 个照常参与。
    let doubled = [crowd(150), crowd(150)].concat();
    assert!(locator.record(&doubled));
}

// 候选的次序和重复、完全相同的一轮再来一次，都不改变结论。
#[test]
fn order_and_repeats_change_nothing() {
    let mut random = Random(77);
    for sample in 0..200 {
        let count = 3 + random.below(8) as usize;
        let (rounds, _) = simulated(&mut random, count, (-3, 120), false);
        let plain = located(&rounds);
        let mut messy = Locator::default();
        for points in &rounds {
            let mut points = points.clone();
            for _ in 0..random.below(4) {
                points.push(points[random.below(points.len() as i64) as usize]);
            }
            random.shuffle(&mut points);
            messy.record(&points);
            // 此前任意一轮原样重来，也不多一票。
            messy.record(&rounds[..messy.rounds()][random.below(messy.rounds() as i64) as usize]);
        }
        assert_eq!(messy.rounds(), plain.rounds(), "第 {sample} 组");
        assert_eq!(messy.region(), plain.region(), "第 {sample} 组");
        assert_eq!(messy.expected(), plain.expected(), "第 {sample} 组");
        // 各轮的先后也不影响。
        let mut order = rounds.clone();
        random.shuffle(&mut order);
        assert_eq!(located(&order).region(), plain.region(), "第 {sample} 组");
    }
}

// 仍过半数时，插入与谁都对不上的轮次不改变结论，插在哪里都一样。
#[test]
fn unrelated_rounds_change_nothing_while_the_majority_holds() {
    let mut random = Random(909);
    for sample in 0..300 {
        let agreeing = 4 + random.below(3) as usize;
        let (mut rounds, _) = simulated(&mut random, agreeing, (1, -60), true);
        let plain = located(&rounds);
        let before = plain.region();
        // 抽到两轮完全相同时只算一轮，过半数要按实际计票的轮数算。
        let agreeing = plain.rounds();
        assert_eq!(before.as_ref().unwrap().rounds, agreeing);
        for extra in 0..random.below(agreeing as i64) {
            let far = (0..1 + random.below(20))
                .map(|i| point(random.below(40) as i32, 100_000 * (extra + 1) + 1000 * i))
                .collect();
            rounds.insert(random.below(rounds.len() as i64 + 1) as usize, far);
        }
        assert_eq!(located(&rounds).region(), before, "第 {sample} 组");
    }
}

// 只看最近 12 轮：更早的一轮挤出去之后不再计票。
#[test]
fn only_the_latest_twelve_rounds_count() {
    let mut locator = Locator::default();
    for i in 0..7 {
        locator.record(&[point(0, i)]);
    }
    assert_eq!(locator.region().unwrap().rounds, 7);
    // 7 对 5 仍过半，满 12 轮。再来一轮挤掉最早的一轮，6 对 6 就不算。
    for i in 0..5 {
        locator.record(&[point(0, 1000 * (i + 1))]);
    }
    assert_eq!(
        (locator.rounds(), locator.region().unwrap().rounds),
        (12, 7)
    );
    locator.record(&[point(0, 9000)]);
    assert_eq!((locator.rounds(), locator.region()), (12, None));
}

// 两组不相上下时不猜。对上的轮数、帧数跨度、Seed 跨度依次分出高下。
#[test]
fn equal_groups_are_ambiguous_and_ranks_apply_in_order() {
    let group = |second: fn(i64) -> Point| -> Vec<Vec<Point>> {
        (0..4).map(|i| vec![point(0, i), second(i)]).collect()
    };
    // 完全一样的两组，远近都不行。
    assert_eq!(located(&group(|i| point(10, 200 + i))).region(), None);
    assert_eq!(located(&group(|i| point(0, 200 + i))).region(), None);
    // 帧数更紧的一组胜出，哪怕它的 Seed 更散。
    let rounds = group(|i| point(10 + i as i32, 200 + i / 2));
    let locator = located(&rounds);
    assert_eq!(locator.region().unwrap().frames, 200..=201);
    assert_eq!(locator.pick(&rounds[3]), Some(1));
    // 帧数跨度相同再看 Seed。
    let rounds = group(|i| point(10 + i as i32, 200 + i));
    assert_eq!(located(&rounds).region().unwrap().frames, 0..=3);
    // 多对上一轮的优先于更紧的。
    let mut rounds = group(|_| point(10, 200));
    rounds
        .iter_mut()
        .enumerate()
        .for_each(|(i, points)| points[1].frames += i as i64 / 3);
    rounds.push(vec![point(0, 25)]);
    assert_eq!(located(&rounds).region().unwrap().frames, 0..=25);
}

// 本轮有两个候选落在共同偏差里，仍然分不清，不取更近的那个。
#[test]
fn two_of_this_round_inside_are_not_told_apart() {
    let mut locator = located(&[vec![point(0, 0)], vec![point(1, 8)]]);
    let both = [point(0, 2), point(0, 6), point(9, 300)];
    assert!(locator.record(&both));
    assert!(locator.region().is_some());
    assert_eq!(locator.pick(&both), None);
    // 不在共同偏差里的一轮也认不出来。
    let far = [point(9, 300), point(9, 400)];
    assert!(locator.record(&far));
    assert!(locator.region().is_some());
    assert_eq!(locator.pick(&far), None);
}

// 预计落点：没有依据时是目标，校准过一次取那次的落点，定出共同偏差后取它的中心。
#[test]
fn the_expected_landing_follows_the_best_evidence() {
    let mut locator = Locator::default();
    assert_eq!(locator.expected(), (0, 0));
    locator.settle(point(5, 90));
    assert_eq!(locator.expected(), (5, 90));
    for i in 0..3 {
        locator.record(&[
            point(2 * i, 40 + 10 * i64::from(i)),
            point(20, 5000 * i64::from(i + 1)),
        ]);
    }
    assert_eq!(locator.expected(), (2, 50));
}

// C.5 第 2 条只说完全相同的一轮不重复计票。它自己仍可定位：设备稳定时落点本来就会重复。
#[test]
fn a_repeated_round_can_still_be_located() {
    let rounds = [0, 1, 2].map(|i| vec![point(0, i), point(9, 500 * (i + 1))]);
    let mut locator = located(&rounds);
    let before = locator.region();
    for points in &rounds {
        assert!(locator.record(points));
        assert_eq!(locator.pick(points), Some(0));
    }
    assert_eq!((locator.rounds(), locator.region()), (3, before));
}
