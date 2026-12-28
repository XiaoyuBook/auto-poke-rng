//! Issue #96：能力页六项的读数。没读出来时写明原因，各项在不同帧各自稳定时照样读出。
use super::candy::said;
use super::{Random, case, presses, results};
use crate::device::{DIM, Flaw, Place, StatItems, Virtual, run};
use crate::game::{Case, Encounter, Ending};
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
        let reason = "攻击十位最高只有 79 分；特防读成 999，不是";
        assert_eq!(said(&device.world, &format!("{REASON}{reason}")), 1);
        let results = results(&device.world);
        if mode == "连续校准" {
            assert_eq!(result, Ok(()));
            assert_eq!(said(&device.world, "截图 stats-unread"), 1);
            let written = results[0]["unreadReason"].as_str().unwrap();
            assert!(written.starts_with(reason), "{written}");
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
    }
}

// 验收标准：各项在不同帧各自稳定时读得出来，仍在 5 秒期限内，重开前也用同样的读法核对。
#[test]
fn items_stable_in_different_frames_are_read() {
    let mut random = Random(96);
    for sample in 0..20 {
        let (span, first) = (150 + random.below(130), random.below(6));
        let edit = move |at: u64, items: &mut StatItems| {
            items[((first + at / span) % 6) as usize] = Err(DIM);
            true
        };
        let (result, device, seen) = play("连续校准", edit, |_| {});
        assert_eq!(result, Ok(()), "第 {sample} 组");
        let results = results(&device.world);
        let mon = case("single").setup.encounters[0];
        assert_eq!(results[0]["stats"], serde_json::json!(mon.stats));
        assert_eq!(said(&device.world, "没读出来"), 0);
        // 到了期限才有结论，不提前也不延后。画面第 17 ms 一帧，读一帧 3 ms。
        let took = at(&device, "能力值 [") - right(&device);
        assert!((5000..5020).contains(&took), "{took}");
        // 每一帧都有一项读不出来，整页规则不会接受其中任何一帧。
        assert!(
            seen.iter()
                .all(|row| row.1.unwrap().iter().any(Result::is_err))
        );
        // 核对之后才按 HOME 重开，读数和重开之间没有多余的键。
        let read = at(&device, "能力值 [");
        let rows = presses(&device.world);
        assert_eq!(rows.iter().find(|row| row.0 >= read).unwrap().1, "HOME");
    }
}

// 性质：随机画面下，结论、数值和时刻都与独立写出的规则一致。原来读得出来的，时刻仍是整页首次
// 持续 100 ms 的那一帧。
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
            None if !read => unread += 1,
            None => {}
        }
    }
    println!("60 组：{early} 组整页读出，{unread} 组没读出来");
    assert!(early > 15 && early < 60, "{early} {unread}");
}

// 其余五项都读得出，一项一直出界：整页和逐项都不接受，原因只写这一项。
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

// AUT.3：过了期限才识别完的一帧不参加表决，哪怕它在期限前采集。
#[test]
fn a_frame_finished_after_the_deadline_never_votes() {
    let mut late = 0;
    for judge in 0..=16 {
        // 速度从 `from` 起才读得出来，防御同时读不出来，因此整页始终不成立。
        let read = |from: u64| {
            let edit = move |at: u64, items: &mut StatItems| {
                items[if at >= from { 2 } else { 5 }] = Err(DIM);
                true
            };
            play("单轮", edit, |device| device.judge_ms = judge)
        };
        let (_, device, seen) = read(0);
        // 归中写出占 1 ms，之后才开始计时。
        let deadline = right(&device) + 1 + 5000;
        let base = seen[0].0;
        // 采集 6 ms 后可读，取一帧 3 ms，再识别 `judge` 毫秒。
        let mut done = 0;
        let mut last = 0;
        for &(at, _) in &seen {
            done = done.max(at + 6) + 3 + judge;
            if done < deadline {
                last = at;
            } else {
                late += 1;
            }
        }
        for back in 90..=125 {
            let from = last - base - back;
            let first = seen.iter().find(|row| row.0 - base >= from).unwrap().0;
            let (_, device, _) = read(from);
            let ok = said(&device.world, "能力值 [") == 1;
            assert_eq!(ok, last - first >= 100, "识别 {judge} ms，往前 {back} ms");
        }
    }
    assert!(late > 0, "没有抽到跨过期限的一帧");
}

// 重开前核对：六项里有一项读成别的数，或画面离开能力页，都不发 HOME。
#[test]
fn a_changed_page_is_not_confirmed() {
    let mon = case("single").setup.encounters[0];
    // 仍是合法的数值，只有核对时才显示。
    let mut other = mon.stats;
    other[3] += 1;
    for change in [0, 1, 2, 3] {
        let edit = move |at: u64, items: &mut StatItems| {
            items[(at / 200 % 6) as usize] = Err(DIM);
            // 能力页在 RIGHT 之后约 235 ms 才出现，核对从 4766 ms 左右开始，画面在满 100 ms 之前变化。
            if at > 4820 {
                match change {
                    0 => return false,
                    1 => items[3] = Err(DIM),
                    3 => {}
                    _ => items[3] = items[3].map(|value| value + 1),
                }
            }
            true
        };
        let (result, device, _) = play("连续校准", edit, |device| {
            device.stats_after_store = (change == 3).then_some(other);
        });
        let error = result.unwrap_err();
        assert!(error.contains("重开前未能重新确认"), "{change} {error}");
        assert_eq!(results(&device.world).len(), 1);
        assert_eq!(presses(&device.world).last().unwrap().1, "RIGHT");
    }
}
