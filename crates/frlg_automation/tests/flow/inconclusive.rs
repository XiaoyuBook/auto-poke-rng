//! Issue #86：已排除闪光、但没有得到唯一个体的轮次。连续校准不停机，与反查无解合并计数，连续三轮停机。
use super::candy::{Lookalikes, later, plain, said};
use super::{Random, case, device, presses, results};
use crate::device::{Moment, STOPPED, Virtual, run};
use crate::game::{Case, Encounter, Ending, Scene, UNREADABLE};
use frlg_automation::flow::Header;
use frlg_automation::grass::{Calibration, Capture, Measurement, Timing};
use frlg_automation::scan::Candidate;
use serde_json::{Value, json};

/// 一轮的结局。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Round {
    /// 一次反查就是唯一个体。
    Unique,
    /// 喂一颗糖后唯一。
    Fed,
    /// 糖用完仍有两只，停在背包。
    Bag,
    /// 两只的个体值完全相同，停在能力页。
    Same,
    NoMatch,
    Unread,
    /// 喂一颗糖后能力没读出来。
    FedUnread,
}

impl Round {
    /// 停机原因里的说法，得到唯一个体时为 `None`。
    fn lack(self) -> Option<&'static str> {
        match self {
            Self::Unique | Self::Fed => None,
            Self::Bag | Self::Same => Some("分不清是哪一只"),
            Self::NoMatch => Some("反查无解"),
            Self::Unread | Self::FedUnread => Some("能力没读出来"),
        }
    }

    /// 写完结果之后、按 HOME 之前为核对同一只宝可梦而按的键。
    fn keys_back(self) -> &'static [&'static str] {
        match self {
            Self::Unique | Self::Fed | Self::Same | Self::NoMatch => &[],
            Self::Bag => &["B", "UP", "A", "UP", "UP", "A", "A", "RIGHT"],
            Self::Unread | Self::FedUnread => &["LEFT"],
        }
    }
}

/// 各种结局的个体，都出自同一份方案。
struct Cast {
    golbat: Lookalikes,
    same: Lookalikes,
    unique: Encounter,
    unique_hit: Candidate,
    nowhere: Encounter,
}

impl Cast {
    fn new() -> Self {
        let single = case("single");
        let unique = single.setup.encounters[0];
        let read = Capture {
            species: unique.species,
            nature: unique.nature,
            gender: unique.gender,
            level: unique.level,
            stats: unique.stats,
        };
        let hits = device::job(&single).plan.search(read, || Ok(())).unwrap();
        assert_eq!(hits.len(), 1);
        let same = Lookalikes::new(case("single"), 82, 24, 2, 49, [120, 74, 99, 133, 81, 79]);
        assert_eq!((same.hits.len(), same.hits[0].ivs), (2, same.hits[1].ivs));
        Self {
            golbat: Lookalikes::golbat(),
            same,
            unique,
            unique_hit: hits[0],
            nowhere: case("no_match").setup.encounters[0],
        }
    }

    fn mon(&self, round: Round) -> Encounter {
        let fed = |unread| {
            let case = self.golbat.play(0, |_, step| {
                if unread {
                    step.stats = UNREADABLE;
                }
            });
            case.setup.encounters[0]
        };
        match round {
            Round::Unique => self.unique,
            Round::Fed | Round::Bag => fed(false),
            Round::FedUnread => fed(true),
            Round::Same => self.same.play(0, plain).setup.encounters[0],
            Round::NoMatch => self.nowhere,
            Round::Unread => Encounter {
                stats: UNREADABLE,
                ..self.unique
            },
        }
    }

    /// 依次遇到这些结局，之后遇到精灵图出闪而停机。
    fn play(&self, rounds: &[Round], candies: usize) -> Case {
        let mut case = case("single");
        (case.mode, case.debug) = ("连续校准", false);
        case.setup.candies = candies;
        case.setup.encounters = rounds.iter().map(|&round| self.mon(round)).collect();
        case.setup.encounters.push(Encounter {
            ending: Ending::SpriteShiny,
            ..self.unique
        });
        case
    }

    /// 与这一轮信息页读数各差一项的几只：性格、等级、性别。
    fn others(&self, round: Round) -> [Header; 3] {
        let mon = self.mon(round);
        let header = Header {
            nature: mon.nature,
            level: mon.level + u8::from(round == Round::FedUnread),
            gender: mon.gender,
        };
        [
            Header {
                nature: (header.nature + 1) % 25,
                ..header
            },
            Header {
                level: header.level + 1,
                ..header
            },
            Header {
                gender: (header.gender + 1) % 2,
                ..header
            },
        ]
    }

    /// 能唯一确定时的候选。
    fn hit(&self, round: Round) -> Option<Candidate> {
        match round {
            Round::Unique => Some(self.unique_hit),
            Round::Fed => Some(self.golbat.hits[0]),
            _ => None,
        }
    }
}

/// 一直重来时到这一刻强行停止，用例才会失败而不是卡住。每轮约 200 秒。
const LIMIT: u64 = 4_000_000;

fn play(case: Case, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
    run(case, |device| {
        device.world.stop_at = Some(LIMIT);
        edit(device);
    })
}

/// 每轮写完结果的时刻。
fn stored(device: &Virtual) -> Vec<u64> {
    let rows = device.world.trace.iter();
    rows.filter(|(_, text)| text.starts_with("结果 "))
        .map(|row| row.0)
        .collect()
}

/// `from` 之后按的键，到下一次 HOME 为止（含 HOME）。
fn keys_after(device: &Virtual, from: u64) -> Vec<String> {
    let mut keys = Vec::new();
    for (_, key, _) in presses(&device.world).iter().filter(|row| row.0 >= from) {
        keys.push((*key).to_owned());
        if *key == "HOME" {
            break;
        }
    }
    keys
}

/// 一组随机轮次怎样结束。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Finish {
    /// 连续三轮，原因不全是无解。
    Mixed,
    /// 连续三轮都是无解。
    NoMatch,
    /// 没有连续三轮，跑到最后出闪。
    Completed,
}

// 跑第 `sample` 组随机轮次，逐轮核对计数、停机时机、修正量与按键。
fn check_sample(cast: &Cast, sample: u64) -> Finish {
    let mut random = Random(86 + sample * 7919);
    // 糖的数量每次读档后复原，因此同一次运行里要么每轮都能喂一颗，要么都不能。
    let candies = (sample % 2) as usize;
    let pool = if candies == 0 {
        vec![
            Round::Unique,
            Round::Bag,
            Round::Same,
            Round::NoMatch,
            Round::Unread,
        ]
    } else {
        vec![
            Round::Unique,
            Round::Fed,
            Round::Same,
            Round::NoMatch,
            Round::Unread,
            Round::FedUnread,
        ]
    };
    let rounds: Vec<_> = (0..1 + random.below(7))
        .map(|_| match random.below(5) {
            0 => Round::Unique,
            _ if sample % 8 < 2 => Round::NoMatch,
            _ => pool[random.below(pool.len() as u64) as usize],
        })
        .collect();
    let (result, device) = play(cast.play(&rounds, candies), |_| {});
    let tag = format!("第 {sample} 组 {rounds:?}：{result:?}");
    let results = results(&device.world);
    let ends = stored(&device);

    let job = device::job(&case("single"));
    let whole = |value: &Value| value.as_i64().unwrap() as i32;
    let measured = Measurement {
        f1_ms: whole(&results[0]["f1Ms"]),
        f2_ms: whole(&results[0]["f2Ms"]),
    };
    // 只喂入唯一个体的校正历史，就是每一轮应当执行的时序。
    let mut history = Calibration::new(&job.plan, measured, whole(&results[0]["overheadMs"]));
    let mut streak: Vec<&str> = Vec::new();
    let mut ran = 0;
    for &round in &rounds {
        let value = &results[ran];
        let timing = history.timing().unwrap();
        let params = |t: Timing| json!({"seedMs":t.seed_ms,"tv":t.waits.tv,"f2":t.waits.f2,"menu":t.waits.menu});
        assert_eq!(value["executed"], params(timing), "{tag}");
        let (rows, frames) = history.applied();
        assert_eq!(value["appliedRows"], rows, "{tag}");
        assert_eq!(value["appliedFrames"], frames, "{tag}");
        match (cast.hit(round), round.lack()) {
            (Some(hit), _) => {
                history.observe(&[hit], job.tsv).unwrap().expect("还有偏差");
                streak.clear();
            }
            (None, lack) => streak.push(lack.unwrap()),
        }
        assert_eq!(value["consecutiveMisses"], streak.len(), "{tag}");
        let shown = round.lack().filter(|lack| *lack != "反查无解");
        assert_eq!(value.get("inconclusive"), shown.map(|x| json!(x)).as_ref());
        let from = ends[ran];
        ran += 1;
        if streak.len() == 3 {
            assert_eq!(value["estimate"], Value::Null, "{tag}");
            assert!(keys_after(&device, from).is_empty(), "{tag}");
            break;
        }
        assert_eq!(
            value["estimate"],
            params(history.timing().unwrap()),
            "{tag}"
        );
        let mut keys = round.keys_back().to_vec();
        keys.push("HOME");
        assert_eq!(keys_after(&device, from), keys, "{tag}");
    }
    assert_eq!(results.len(), ran, "{tag}");
    if streak.len() == 3 {
        let error = result.unwrap_err();
        assert_eq!(results[ran - 1]["estimateError"], error);
        if streak.iter().all(|lack| *lack == "反查无解") {
            assert!(error.contains("连续三轮反查无解"), "{tag}");
            Finish::NoMatch
        } else {
            assert!(error.contains(&streak.join("、")), "{tag}");
            Finish::Mixed
        }
    } else {
        assert_eq!(result, Ok(()), "{tag}");
        assert_eq!(said(&device.world, "精灵图检测到闪光"), 1, "{tag}");
        Finish::Completed
    }
}

// SPEC-FRLG / AUT.4：任意次序的轮次，计数、停机时机、修正量和按键都符合规则。
#[test]
fn any_order_of_rounds_follows_the_counting_rule() {
    let cast = Cast::new();
    // 各组互不相关，分到四个线程只为省时间，结论与次序无关。
    let ends: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|worker| {
                let cast = &cast;
                scope.spawn(move || -> Vec<_> {
                    let samples = (0..120).filter(|sample| sample / 8 % 4 == worker);
                    samples.map(|sample| check_sample(cast, sample)).collect()
                })
            })
            .collect();
        let joined = workers.into_iter().map(|worker| worker.join().unwrap());
        joined.flatten().collect()
    });
    // 三种结束方式都要抽到。
    let count = |finish| ends.iter().filter(|end| **end == finish).count();
    let counts = [Finish::Mixed, Finish::NoMatch, Finish::Completed].map(count);
    assert!(counts.iter().all(|&n| n > 10), "{counts:?}");
}

// 验收标准：分不清一轮、两轮后恢复正常，计数清零并继续。之后要重新连续三轮才停机。
#[test]
fn a_unique_round_clears_the_count() {
    let cast = Cast::new();
    use Round::*;
    for (lead, candies) in [
        (vec![Bag], 0),
        (vec![Same, Unread], 0),
        (vec![NoMatch, FedUnread], 1),
    ] {
        let mut rounds = lead.clone();
        rounds.extend([Unique, Unread, NoMatch, Same, Unique]);
        let (result, device) = play(cast.play(&rounds, candies), |_| {});
        let error = result.unwrap_err();
        assert!(
            error.contains("依次为能力没读出来、反查无解、分不清是哪一只"),
            "{error}"
        );
        assert_eq!(results(&device.world).len(), lead.len() + 4, "{lead:?}");
    }
}

// 能力没读出来的一轮也要留下现场：信息页读数、当时的截图，能力值为空而不是编造的数。
#[test]
fn an_unread_round_keeps_its_evidence() {
    let cast = Cast::new();
    let (result, device) = play(cast.play(&[Round::Unread], 0), |_| {});
    assert_eq!(result, Ok(()));
    let value = &results(&device.world)[0];
    assert_eq!(
        (&value["level"], &value["stats"]),
        (&json!(49), &Value::Null)
    );
    assert_eq!(value["candidates"], json!([]));
    assert_eq!(value["hitWindow"], Value::Null);
    assert_eq!(said(&device.world, "截图 stats-unread"), 1);
    assert_eq!(
        said(&device.world, "第 1 轮能力没读出来，连续 1 轮没有唯一个体"),
        1
    );
    let (_, device) = play(cast.play(&[Round::FedUnread], 1), |_| {});
    assert_eq!(said(&device.world, "截图 stats-unread-candy1"), 1);
}

// 单轮和复测一次保持原来的结束方式：能力没读出来就停机，不写结果，不多按键。
#[test]
fn other_modes_still_stop_when_stats_cannot_be_read() {
    let cast = Cast::new();
    for mode in ["单轮", "复测一次"] {
        for (round, candies, written) in [(Round::Unread, 0, 0), (Round::FedUnread, 1, 1)] {
            let mut case = cast.play(&[round], candies);
            case.mode = mode;
            let (result, device) = play(case, |_| {});
            assert_eq!(result, Err("六项能力未能完整识别，请检查能力页".into()));
            assert_eq!(results(&device.world).len(), written, "{mode} {round:?}");
            let last = presses(&device.world).last().unwrap().1.to_owned();
            assert_eq!(last, "RIGHT", "{mode} {round:?}");
        }
    }
}

// SPEC-FRLG：战斗名称或信息页认不出来时无法排除闪光。停机保留现场，之后零按键，不写结果也不重开。
#[test]
fn an_unknown_name_is_never_abandoned() {
    let cast = Cast::new();
    for (species, nature, reason, last) in [
        (0, 7, "未能同时确认野生名称", "A"),
        (47, 255, "未能一致识别", "A"),
    ] {
        for before in [
            vec![],
            vec![Round::Unread],
            vec![Round::Same, Round::NoMatch],
        ] {
            let mut case = cast.play(&before, 0);
            let mon = case.setup.encounters.last_mut().unwrap();
            (mon.species, mon.nature, mon.ending) = (species, nature, Ending::Caught);
            let (result, device) = play(case, |_| {});
            let error = result.unwrap_err();
            assert!(error.contains(reason), "{error}");
            assert_eq!(results(&device.world).len(), before.len());
            let rows = presses(&device.world);
            assert_eq!(rows.last().unwrap().1, last);
            // 停机前一直在等画面，最后一键之后至少过了整个识别期限。
            assert!(device.world.now >= rows.last().unwrap().2 + 6000);
        }
    }
}

// SPEC-FRLG：候选按表里 ID 可能是闪光时停机，无论停在哪一步、之前有几轮没有唯一个体，都不重开。
#[test]
fn a_possibly_shiny_candidate_is_never_abandoned() {
    let cast = Cast::new();
    for (round, hits) in [
        (Round::Same, &cast.same.hits),
        (Round::Bag, &cast.golbat.hits),
    ] {
        for hit in hits {
            for before in [vec![], vec![Round::Unread, Round::NoMatch]] {
                let mut rounds = before.clone();
                rounds.push(round);
                let mut case = cast.play(&rounds, 0);
                case.tsv = (hit.pid >> 16) as u16 ^ hit.pid as u16;
                let (result, device) = play(case, |_| {});
                assert_eq!(result, Ok(()));
                assert_eq!(results(&device.world).len(), rounds.len());
                assert_eq!(said(&device.world, "候选含闪光，保留现场"), 1);
                assert!(later(&device.world).is_empty(), "{round:?} {before:?}");
            }
        }
    }
}

// 重开前回到能力页时再判一次闪，这时才看到出闪标志也要停机保留现场，按选项录像，不发 HOME。
#[test]
fn a_shiny_mark_seen_before_restarting_keeps_the_scene() {
    let cast = Cast::new();
    for (round, candies) in [(Round::Bag, 0), (Round::Unread, 0), (Round::FedUnread, 1)] {
        for record in [false, true] {
            let mut case = cast.play(&[round], candies);
            case.record = record;
            let (result, device) = play(case, |device| device.mark_from = Some(Moment::Stored));
            assert_eq!(result, Ok(()));
            assert_eq!(said(&device.world, "在能力页检测到闪光，保留现场"), 1);
            assert_eq!(said(&device.world, "原生第 2 轮"), 0);
            let keys = keys_after(&device, stored(&device)[0]);
            assert!(!keys.contains(&"HOME".to_owned()), "{round:?} {keys:?}");
            assert_eq!(keys.last().unwrap() == "CAPTURE", record, "{round:?}");
        }
    }
}

// 进入下一轮之后、按 HOME 之前还要再核对一次。这时才看到出闪标志，或信息页已换成另一只，都不发 HOME。
#[test]
fn the_last_check_before_home_still_guards_an_unread_round() {
    let cast = Cast::new();
    for (round, candies) in [(Round::Unread, 0), (Round::FedUnread, 1)] {
        let refused = |at: Moment, edit: &dyn Fn(&mut Virtual)| {
            let (result, device) = play(cast.play(&[round], candies), |device| edit(device));
            let error = result.unwrap_err();
            assert!(error.contains("重开前未能重新确认"), "{round:?}：{error}");
            let keys = keys_after(&device, stored(&device)[0]);
            assert_eq!(keys, ["LEFT"], "{round:?}");
            // 退回信息页时就对不上的，不进入下一轮。
            assert_eq!(device.round, if at == Moment::Stored { 1 } else { 2 });
        };
        refused(Moment::Entered, &|device| {
            device.mark_from = Some(Moment::Entered)
        });
        for at in [Moment::Stored, Moment::Entered] {
            for header in cast.others(round) {
                refused(at, &|device| device.header_from = Some((at, header)));
            }
        }
    }
}

// 从背包回到能力页，六项能力恰好相同而性别不同，也不是刚才那一只。
#[test]
fn reopening_from_the_bag_compares_more_than_the_stats() {
    let cast = Cast::new();
    let mon = cast.mon(Round::Bag);
    let header = Header {
        nature: mon.nature,
        level: mon.level,
        gender: 1 - mon.gender,
    };
    let (result, device) = play(cast.play(&[Round::Bag], 0), |device| {
        device.header_from = Some((Moment::Stored, header));
    });
    assert!(result.unwrap_err().contains("重开前未能重新确认"));
    let keys = keys_after(&device, stored(&device)[0]);
    assert_eq!(keys, Round::Bag.keys_back());
}

// #96：从背包回到能力页后六项读不出来，核对不过而停机，日志写明读不出来的原因。
#[test]
fn an_unread_page_after_the_bag_is_explained() {
    let cast = Cast::new();
    let (result, device) = play(cast.play(&[Round::Bag], 0), |device| {
        device.stats_after_store = Some(UNREADABLE);
    });
    assert!(result.unwrap_err().contains("重开前未能重新确认"));
    let text = "能力没读出来的原因：HP个位最高只有 84 分；攻击个位最高只有 84 分";
    assert_eq!(said(&device.world, text), 1);
    let keys = keys_after(&device, stored(&device)[0]);
    assert_eq!(keys, Round::Bag.keys_back());
}

// 喂糖后判出闪光，此时仍有多只候选，也不能当作分不清而重开。
#[test]
fn a_shiny_mark_after_a_candy_is_not_an_ambiguous_round() {
    let cast = Cast::new();
    let mut case = cast.play(&[Round::NoMatch, Round::Unread], 1);
    let shiny = cast.golbat.play(0, |_, step| step.shiny = true);
    case.setup.encounters[1] = shiny.setup.encounters[0];
    let (result, device) = play(case, |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(said(&device.world, "在能力页检测到闪光"), 1);
    assert_eq!(said(&device.world, "原生第 3 轮"), 0);
    // 不登记为分不清，也不给出下一轮时序。
    let last = &results(&device.world)[1];
    assert_eq!(last.get("inconclusive"), None);
    assert_eq!(last["estimate"], Value::Null);
    assert!(later(&device.world).iter().all(|row| row.1 != "HOME"));
}

// 喂糖后能力没读出来，但等级、性格或性别已经对不上：打开的不是同一只，停机，不能当作没读出来。
#[test]
fn an_unread_page_of_another_individual_stops_the_run() {
    let cast = Cast::new();
    for (level, other, reason) in [
        (48, None, "喂糖后等级应为 47"),
        (46, None, "喂糖后等级应为 47"),
        (47, Some((2, 0)), "性格或性别与捕获时不同"),
        (47, Some((1, 1)), "性格或性别与捕获时不同"),
    ] {
        let mut case = cast.play(&[Round::FedUnread], 1);
        let wrong = cast.golbat.play(0, |_, step| {
            (step.level, step.stats, step.other) = (level, UNREADABLE, other);
        });
        case.setup.encounters[0] = wrong.setup.encounters[0];
        let (result, device) = play(case, |_| {});
        let error = result.unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert!(later(&device.world).iter().all(|row| row.1 != "HOME"));
    }
}

// AUT.3：写结果期间画面变了，或读数与刚才不同，就不能确认仍是这一只，停机而不发 HOME。
#[test]
fn restarting_needs_the_same_individual_on_screen() {
    let cast = Cast::new();
    for (round, candies) in [
        (Round::Bag, 0),
        (Round::Same, 0),
        (Round::Unread, 0),
        (Round::FedUnread, 1),
    ] {
        let (result, device) = play(cast.play(&[round], candies), |device| {
            device.after_store = Some(Scene::Dialog);
        });
        assert!(result.is_err(), "{round:?}");
        let keys = keys_after(&device, stored(&device)[0]);
        assert!(!keys.contains(&"HOME".to_owned()), "{round:?} {keys:?}");
    }
    let mut stats = cast.golbat.case.setup.encounters[0].stats;
    stats[5] += 1;
    let (result, device) = play(cast.play(&[Round::Bag], 0), |device| {
        device.stats_after_store = Some(stats);
    });
    assert!(result.unwrap_err().contains("重开前未能重新确认"));
    assert_eq!(
        keys_after(&device, stored(&device)[0]).last().unwrap(),
        "RIGHT"
    );
}

// 回到能力页途中任一键被吞：要么仍确认到同一只再重开，要么停机。HOME 只会在能力页或信息页上按下。
#[test]
fn a_swallowed_key_on_the_way_back_never_restarts_blindly() {
    let cast = Cast::new();
    for (round, candies) in [(Round::Bag, 0), (Round::Unread, 0), (Round::FedUnread, 1)] {
        let (_, whole) = play(cast.play(&[round], candies), |_| {});
        let end = stored(&whole)[0];
        let first = presses(&whole.world)
            .iter()
            .position(|row| row.0 >= end)
            .unwrap();
        // 从写完结果前的最后一键算起：能力没读出来最常见的原因就是翻页的 RIGHT 被吞。
        for lost in first - 1..first + round.keys_back().len() {
            let mut case = cast.play(&[round], candies);
            case.setup.swallowed = vec![lost];
            let (_, device) = play(case, |_| {});
            let end = stored(&device)[0];
            let keys = keys_after(&device, end);
            if let Some((_, scene)) = device.homes.iter().find(|home| home.0 >= end) {
                assert!(
                    matches!(scene, Scene::Info | Scene::Stats),
                    "{round:?} 第 {lost} 键：{scene:?}"
                );
            } else {
                assert!(keys.len() <= round.keys_back().len() + 1, "{keys:?}");
            }
        }
    }
}

// SPEC-LOCK：回到能力页途中任意时刻停止，都立即归中，不再按键，也不发 HOME。
#[test]
fn stopping_on_the_way_back_sends_no_more_keys() {
    let cast = Cast::new();
    let mut random = Random(860);
    for round in [Round::Bag, Round::Unread] {
        let (_, whole) = play(cast.play(&[round], 0), |_| {});
        let from = stored(&whole)[0];
        let home = whole.homes.iter().find(|home| home.0 >= from).unwrap().0;
        let mut stops: Vec<_> = (0..40)
            .map(|_| from + 1 + random.below(home - from))
            .collect();
        for (down, _, up) in presses(&whole.world) {
            if (from..=home).contains(&down) {
                stops.extend([down, down + 1, up, up + 1]);
            }
        }
        for stop in stops {
            let (result, device) = play(cast.play(&[round], 0), |device| {
                device.world.stop_at = Some(stop);
            });
            assert_eq!(result, Err(STOPPED.into()), "{round:?} {stop}");
            assert!(device.world.now <= stop + 10, "{round:?} {stop}");
            assert!(presses(&device.world).iter().all(|row| row.0 < stop));
        }
    }
}
