//! Issue #96：能力页六项没读出来时写明原因。只认整页读数，读法、期限和重开前的核对都不因此改变。
use super::candy::{Lookalikes, said};
use super::{Random, case, presses, results};
use crate::device::{DIM, Flaw, Place, StatItems, Virtual, run};
use crate::game::{Case, Encounter, Ending, UNREADABLE};
use serde_json::Value;
use std::{cell::RefCell, rc::Rc};

const REASON: &str = "能力没读出来的原因：";

/// 每次识别能力页时记下的采集毫秒和读数。
type Seen = Vec<(u64, Option<StatItems>)>;

/// 第一只按 `edit` 改过的读数显示，之后遇到精灵图出闪而停机。`edit` 的时刻从首次看到能力页起算，
/// 返回 `false` 表示不是能力页。
fn play(
    mode: &'static str,
    edit: impl Fn(u64, &mut StatItems) -> bool + 'static,
    set: impl FnOnce(&mut Virtual),
) -> (Result<(), String>, Virtual, Seen) {
    let mut case: Case = case("single");
    (case.mode, case.debug) = (mode, false);
    let mon = case.setup.encounters[0];
    case.setup.encounters.push(Encounter {
        ending: Ending::SpriteShiny,
        ..mon
    });
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let log = seen.clone();
    let (result, device) = run(case, |device| {
        // 一直重来时到这一刻强行停止，用例才会失败而不是卡住。
        device.world.stop_at = Some(4_000_000);
        device.stat_items = Some(Box::new(move |at, stats| {
            let from = log.borrow().first().map_or(at, |row| row.0);
            let mut items = stats.map(Ok);
            let items = edit(at - from, &mut items).then_some(items);
            log.borrow_mut().push((at, items));
            items
        }));
        set(device);
    });
    let seen = seen.borrow().clone();
    (result, device, seen)
}

fn at(device: &Virtual, text: &str) -> u64 {
    let mut rows = device.world.trace.iter();
    rows.find(|row| row.1.contains(text)).expect(text).0
}

/// 翻到能力页那一键之后，能力页的读数一直到期限才有结论。
fn right(device: &Virtual) -> u64 {
    let rows = presses(&device.world);
    rows.iter()
        .find(|row| row.1 == "RIGHT" && row.0 >= at(device, "级，性格"))
        .unwrap()
        .2
}

// 验收标准：没读出来时，日志写明是哪一项、哪一位和最高分，连续校准的结果里也有。
// 停机和重开照旧：单轮报错停机不写结果，连续校准按 LEFT 复核后重开。
#[test]
fn an_unread_page_names_the_item_and_the_digit() {
    let low = |place, best| Err(Flaw::Low { place, best });
    for mode in ["单轮", "复测一次", "连续校准"] {
        let (result, device, _) = play(
            mode,
            move |at, items| {
                items[1] = low(Place::Tens, if at == 0 { 79 } else { 72 });
                items[4] = Ok(999);
                true
            },
            |_| {},
        );
        // 之后还要重开的一轮不补读，只知道每帧先卡在哪一项。停机的一轮补读六项。
        let reason = match mode {
            "连续校准" => "攻击十位最高只有 79 分",
            _ => "攻击十位最高只有 79 分；特防读成 999，不是",
        };
        assert_eq!(said(&device.world, &format!("{REASON}{reason}")), 1);
        let results = results(&device.world);
        if mode == "连续校准" {
            assert_eq!(result, Ok(()));
            assert_eq!(said(&device.world, "截图 stats-unread"), 1);
            let written = results[0]["unreadReason"].as_str().unwrap();
            assert_eq!(written, reason);
            assert_eq!(results[0]["inconclusive"], "能力没读出来");
            let rows = presses(&device.world);
            assert!(rows.iter().any(|row| row.1 == "LEFT"));
        } else {
            assert_eq!(result, Err("六项能力未能完整识别，请检查能力页".into()));
            assert!(results.is_empty());
            assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
        }
    }
}

// 读对的一轮不多出任何日志和字段。
#[test]
fn a_readable_page_adds_nothing() {
    for mode in ["单轮", "连续校准"] {
        let (result, device, _) = play(mode, |_, _| true, |_| {});
        assert_eq!(result, Ok(()));
        assert_eq!(said(&device.world, "没读出来"), 0);
        let results: Vec<Value> = results(&device.world);
        assert!(results[0].get("unreadReason").is_none());
        assert!(results[0]["stats"].is_array());
        assert!(device.full_reads.borrow().is_empty());
    }
}

// SPEC-FRLG：各项在不同帧各自稳定、却从未同帧读全时，仍是没读出来。拼起来的读数分不清是否混进了
// 一直读错的一项，领取和御三家会因此重开漏认标志的闪光。
#[test]
fn items_stable_in_different_frames_stay_unread() {
    let mut random = Random(96);
    for sample in 0..20 {
        let (span, first) = (150 + random.below(130), random.below(6));
        let edit = move |at: u64, items: &mut StatItems| {
            items[((first + at / span) % 6) as usize] = Err(DIM);
            true
        };
        // 之后还要重开的一轮不补读。
        let (_, device, _) = play("连续校准", edit, |_| {});
        assert_eq!(said(&device.world, "能力值 ["), 0, "第 {sample} 组");
        assert_eq!(said(&device.world, REASON), 1);
        assert!(device.full_reads.borrow().is_empty());
        let (_, device, seen) = play("单轮", edit, |_| {});
        assert_eq!(said(&device.world, "能力值 ["), 0, "第 {sample} 组");
        assert_eq!(said(&device.world, REASON), 1);
        // 停机的一轮只补读一次，在期限之后，用的是已经取到的那一帧。
        let deadline = right(&device) + 1 + 5000;
        let reads = device.full_reads.borrow();
        assert_eq!(reads.len(), 1);
        assert!((deadline..deadline + 20).contains(&reads[0]), "{reads:?}");
        assert_eq!(at(&device, REASON), reads[0]);
        assert_eq!(seen[seen.len() - 1].0, seen[seen.len() - 2].0);
    }
}

// SPEC-FRLG：说明原因不能推迟任何按键。补读六项耗时多少，每一轮的按键和归中时刻都相同：
// 要重开的轮次不补读，连续第三次停机的一轮在最后一键之后才补读一次，三轮都写明原因。
#[test]
fn explaining_never_delays_a_key() {
    let run = |full_ms: u64, unread: usize| {
        let mut case = case("single");
        (case.mode, case.debug) = ("连续校准", false);
        let mon = case.setup.encounters[0];
        let dim = Encounter {
            stats: UNREADABLE,
            ..mon
        };
        case.setup.encounters = vec![dim; unread];
        case.setup.encounters.push(Encounter {
            ending: Ending::SpriteShiny,
            ..mon
        });
        run(case, |device| {
            device.world.stop_at = Some(4_000_000);
            device.full_ms = full_ms;
        })
    };
    for unread in 1..=3 {
        let (_, plain) = run(0, unread);
        for full_ms in [12, 18, 36, 90, 400] {
            let (result, device) = run(full_ms, unread);
            assert_eq!(result.is_err(), unread == 3);
            assert_eq!(presses(&device.world), presses(&plain.world), "{full_ms}");
            let reads = device.full_reads.borrow();
            assert_eq!(reads.len(), usize::from(unread == 3));
            let last = presses(&device.world).last().unwrap().2;
            assert!(reads.iter().all(|&at| at > last));
            for (round, saved) in results(&device.world).iter().enumerate() {
                let reason = saved["unreadReason"].as_str().unwrap();
                let whole = "HP个位最高只有 84 分；攻击个位最高只有 84 分";
                let first = "HP个位最高只有 84 分";
                if round == 2 {
                    assert!(reason.starts_with(whole), "{reason}");
                } else {
                    assert_eq!(reason, first);
                }
            }
        }
    }
}

// 性质：随机画面下，当且仅当有一段持续 100 ms 的完整读数时读得出来，时刻就是满 100 ms 的那一帧。
#[test]
fn whole_pages_are_accepted_at_the_same_frame() {
    let mut random = Random(2026);
    let (mut early, mut unread) = (0, 0);
    for sample in 0..60 {
        let seed = random.below(1 << 30);
        let share = [60, 180, 330][random.below(3) as usize];
        let edit = move |at: u64, items: &mut StatItems| {
            for (item, read) in items.iter_mut().enumerate() {
                let slot = at / (90 + 37 * item as u64);
                let mut dice = Random(seed ^ (slot * 8 + item as u64).wrapping_mul(0x9E37_79B9));
                dice.below(2);
                if dice.below(600) < share {
                    *read = Err(DIM);
                }
            }
            true
        };
        let (_, device, seen) = play("单轮", edit, |_| {});
        // 首次出现持续 100 ms 的完整读数。
        let mut since = None;
        let expected = seen.iter().find_map(|&(at, items)| {
            if items.unwrap().iter().any(Result::is_err) {
                since = None;
                return None;
            }
            (at - *since.get_or_insert(at) >= 100).then_some(at)
        });
        let read = said(&device.world, "能力值 [") == 1;
        match expected.filter(|when| when - seen[0].0 < 4900) {
            Some(when) => {
                early += 1;
                assert!(read, "第 {sample} 组");
                // 采集 6 ms 后可读，识别 3 ms，随后没有别的耗时。
                let took = at(&device, "能力值 [") - when;
                assert!(took < 30, "第 {sample} 组 {took}");
            }
            None => {
                unread += 1;
                // 期限前最后 100 ms 内才满的不在此列，由期限的用例核对。
                assert!(expected.is_some() || !read, "第 {sample} 组");
            }
        }
    }
    println!("60 组：{early} 组整页读出，{unread} 组没读出来");
    assert!(early > 15 && early < 60, "{early} {unread}");
}

// 其余五项都读得出，一项一直出界：不接受，原因只写这一项。
#[test]
fn one_item_out_of_range_is_named() {
    for item in 0..6 {
        let (result, device, _) = play(
            "单轮",
            move |_, items| {
                items[item] = Ok(7);
                true
            },
            |_| {},
        );
        assert_eq!(result, Err("六项能力未能完整识别，请检查能力页".into()));
        let name = ["HP", "攻击", "防御", "特攻", "特防", "速度"][item];
        assert_eq!(
            said(&device.world, &format!("{REASON}{name}读成 7，不是 ")),
            1
        );
        assert_eq!(said(&device.world, "；"), 0);
    }
}

// 重开前的核对只有 2 秒，而且只认整页：到期限还差一帧满 100 ms 就停机，不发 HOME。
#[test]
fn confirming_before_a_restart_keeps_its_own_deadline() {
    // 首轮很快读出，写完结果后画面有一项读不出来，`wait` 毫秒后恢复。
    let run = |wait: Option<u64>| {
        let clear = Rc::new(std::cell::Cell::new(None));
        let from = clear.clone();
        let edit = move |at: u64, items: &mut StatItems| {
            // 读数满 100 ms 就采用，150 ms 之后的帧都属于核对。
            if at > 150 {
                let start = from.get().unwrap_or(at);
                from.set(Some(start));
                if wait.is_none_or(|wait| at < start + wait) {
                    items[(at / 200 % 6) as usize] = Err(DIM);
                }
            }
            true
        };
        play("连续校准", edit, |_| {})
    };
    let homes = |device: &Virtual| {
        let stored = at(device, "首轮校准完成");
        let rows = presses(&device.world);
        rows.into_iter()
            .any(|row| row.0 >= stored && row.1 == "HOME")
    };
    let mut kept = Vec::new();
    for wait in (0..2600).step_by(100) {
        let (result, device, _) = run(Some(wait));
        assert_eq!(result.is_ok(), homes(&device), "{wait}");
        if let Err(error) = result {
            assert!(error.contains("重开前未能重新确认"), "{wait} {error}");
            kept.push(wait);
        }
    }
    // 画面恢复后还要稳定 100 ms，因此界限在 1.9 秒附近，之后全部停机。
    let first = kept[0];
    assert!((1700..=1900).contains(&first), "{kept:?}");
    assert_eq!(kept, (first..2600).step_by(100).collect::<Vec<_>>());
    // 各项轮流读不出来，每一项都各自稳定过，也不能算核对通过。
    let (result, device, _) = run(None);
    assert!(result.unwrap_err().contains("重开前未能重新确认"));
    assert!(!homes(&device));
    assert_eq!(results(&device.world).len(), 1);
}

// 其余五项一直读对，一项在两个相邻的合法值之间来回跳：5 秒内没读出来，原因写出这一项和两个数。
#[test]
fn an_item_jumping_between_legal_values_is_named() {
    let mon = case("single").setup.encounters[0];
    for item in 0..6 {
        let edit = move |at: u64, items: &mut StatItems| {
            if at / 60 % 2 == 1 {
                items[item] = items[item].map(|value| value + 1);
            }
            true
        };
        let (result, device, _) = play("单轮", edit, |_| {});
        assert_eq!(result, Err("六项能力未能完整识别，请检查能力页".into()));
        let name = ["HP", "攻击", "防御", "特攻", "特防", "速度"][item];
        let (old, new) = (mon.stats[item], mon.stats[item] + 1);
        let reason = format!("{REASON}时好时坏，{name}先后读成 {old} 和 {new}");
        assert_eq!(said(&device.world, &reason), 1, "{name}");
        assert_eq!(said(&device.world, "；"), 0);
    }
}

/// 喂一颗糖后看到进化画面的大嘴蝠，47 级。HP 为 135 时进化被取消，为 143 时已进化成叉字蝠：
/// 大嘴蝠的 HP 是 127～142，叉字蝠是 136～151，两个数都对另一种出界。
fn evolving(hp: u16) -> Case {
    let found = Lookalikes::golbat();
    let nature = found.play(0, |_, _| {}).setup.encounters[0].nature;
    let base = frlg_rng::data::personal(169, Some("fr_nx2")).stats;
    // 个体值都是 15。
    let evolved: [u16; 6] = std::array::from_fn(|i| {
        frlg_rng::stats::stat_value(i, base[i], 15, 0, 47, Some(nature.into()))
    });
    found.play(0, |_, step| {
        step.evolves = true;
        if hp == 143 {
            step.stats = evolved;
        }
        // 只喂一颗，用不到 48 级的那一档。
        assert!(step.level != 47 || step.stats[0] == hp);
    })
}

// 喂糖后看到进化画面，速度一直读成出界的数，其余五项一直读对：无论进化完成还是被取消、之后是否重开、
// 最后是否离开能力页，都只写速度。两个物种每帧都有一项出界，不能取排在前面的那一种。
#[test]
fn a_constant_misread_after_evolving_is_blamed_on_itself() {
    for mode in ["单轮", "连续校准"] {
        for (hp, leaves) in [(135, false), (135, true), (143, false), (143, true)] {
            let mut case = evolving(hp);
            case.mode = mode;
            let shiny = Encounter {
                ending: Ending::SpriteShiny,
                ..case.setup.encounters[0]
            };
            case.setup.encounters.push(shiny);
            let first = Rc::new(std::cell::Cell::new(None));
            let (_, device) = run(case, |device| {
                device.world.stop_at = Some(4_000_000);
                device.stat_items = Some(Box::new(move |at, stats| {
                    let mut items = stats.map(Ok);
                    if stats[0] == hp {
                        let from = first.get().unwrap_or(at);
                        first.set(Some(from));
                        if leaves && at - from > 4000 {
                            return None;
                        }
                        items[5] = Ok(7);
                    }
                    Some(items)
                }));
            });
            let tag = format!("{mode} {hp} {leaves}");
            let start = if leaves {
                "画面最后不在能力页，之前"
            } else {
                ""
            };
            let text = format!("{REASON}{start}速度读成 7，不是 ");
            assert_eq!(said(&device.world, &text), 1, "{tag}");
            assert_eq!(said(&device.world, "HP读成"), 0, "{tag}");
            if mode == "连续校准" {
                let saved = &results(&device.world)[0]["unreadReason"];
                let start = format!("{start}速度读成 7，不是 ");
                assert!(saved.as_str().unwrap().starts_with(&start), "{tag} {saved}");
            }
        }
    }
}

// 没读出来之后又取不到新画面而停机，日志里仍要先写明没读出来的原因。
#[test]
fn losing_the_picture_keeps_the_reason() {
    let edit = |_: u64, items: &mut StatItems| {
        items[1] = Err(DIM);
        true
    };
    let (result, device, _) = play("连续校准", edit, |device| device.stats_freeze = true);
    assert_eq!(result, Err("等待可解码的新画面超时".into()));
    let text = format!("{REASON}攻击个位最高只有 84 分");
    assert_eq!(said(&device.world, &text), 1);
    assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
}

// 喂糖后看到进化画面，只有速度时好时坏：无论进化完成还是被取消，都只写速度，不能把读对的 HP 写成出界。
#[test]
fn an_evolving_individual_is_judged_as_one_species() {
    for hp in [135, 143] {
        for leaves in [false, true] {
            let mut case = evolving(hp);
            case.mode = "单轮";
            let first = Rc::new(std::cell::Cell::new(None));
            let (result, device) = run(case, |device| {
                device.world.stop_at = Some(4_000_000);
                device.stat_items = Some(Box::new(move |at, stats| {
                    let mut items = stats.map(Ok);
                    if stats[0] != hp {
                        return Some(items);
                    }
                    let from = first.get().unwrap_or(at);
                    first.set(Some(from));
                    if leaves && at - from > 4000 {
                        return None;
                    }
                    // 最后一帧恰好读得出来，原因要从期限内的记录里取。
                    if (at - from) / 40 % 2 == 0 && at - from < 4700 {
                        items[5] = Err(DIM);
                    }
                    Some(items)
                }));
            });
            let reason = said(&device.world, REASON);
            assert_eq!(reason, 1, "{hp} {leaves} {result:?}");
            let start = if leaves {
                "画面最后不在能力页，之前"
            } else {
                "时好时坏，"
            };
            let text = format!("{REASON}{start}速度个位最高只有 84 分");
            assert_eq!(said(&device.world, &text), 1, "{hp} {leaves}");
            assert_eq!(said(&device.world, "HP读成"), 0);
        }
    }
}

// SPEC-FRLG：取不到新画面即停机，补读应列出被第一项遮住的第二处失败。
#[test]
fn frozen_picture_reports_both_unread_items() {
    let (result, device, _) = play(
        "连续校准",
        |_, items| {
            items[1] = Err(DIM);
            items[4] = Err(DIM);
            true
        },
        |device| device.stats_freeze = true,
    );
    assert_eq!(result, Err("等待可解码的新画面超时".into()));
    assert_eq!(
        said(
            &device.world,
            &format!("{REASON}攻击个位最高只有 84 分；特防个位最高只有 84 分")
        ),
        1
    );
    assert_eq!(device.full_reads.borrow().len(), 1);
    assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
}
