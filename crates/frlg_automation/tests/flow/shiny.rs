//! Issue #93：判出闪光就是这一轮的结论。之后停止、断开、断流、存图或写盘失败，都只能追加说明。
use super::{case, gift, results, safari, togepi, unverified};
use crate::device::{Fault, Moment, STOPPED, Virtual, run_from_home, run_job};
use crate::game::{Case, Ending, Sound, World, hypno_case};
use frlg_automation::flow::{Job, Kind, Mode};
use std::collections::BTreeSet;

/// 每类目标一种判闪场景。第一项之外都会按截图键。
const SCENES: [&str; 10] = [
    "喂糖能力页",
    "领取",
    "定点精灵图",
    "定点能力页",
    "草丛精灵图",
    "草丛时差",
    "孵蛋核对用的野生",
    "孵蛋核对时的能力页",
    "孵出的个体",
    "狩猎地带",
];

/// 都用连续校准并开录像：结论一旦丢失就会重开游戏，用例能看到多出来的 HOME。
fn scene(name: &str) -> (Case, Job) {
    let grass = |ending| {
        let mut case = case("single");
        case.debug = false;
        case.setup.encounters[0].ending = ending;
        case
    };
    let (mut case, species) = match name {
        "领取" => {
            let mut case = gift::scene(7, false).0;
            case.setup.encounters[0].ending = Ending::SummaryShiny;
            (case.mode, case.record) = ("连续校准", true);
            let job = gift::job(&case, 7);
            return (case, job);
        }
        "狩猎地带" => return safari::ending_in(Ending::SpriteShiny),
        "定点精灵图" | "定点能力页" => {
            let mut case = hypno_case();
            case.debug = false;
            case.setup.encounters[0].ending = if name == "定点精灵图" {
                Ending::SpriteShiny
            } else {
                Ending::SummaryShiny
            };
            (case, Some(97))
        }
        "喂糖能力页" => (
            super::candy::Lookalikes::golbat().play(0, |_, grown| grown.shiny = true),
            None,
        ),
        "草丛精灵图" => (grass(Ending::SpriteShiny), None),
        "草丛时差" => (grass(Ending::LateShiny), None),
        "孵蛋核对用的野生" => {
            let case = togepi::ending_in(Ending::SpriteShiny, Ending::Caught);
            (case, Some(togepi::TOGEPI))
        }
        "孵蛋核对时的能力页" => {
            let case = togepi::ending_in(Ending::SummaryShiny, Ending::Caught);
            (case, Some(togepi::TOGEPI))
        }
        "孵出的个体" => {
            let case = togepi::ending_in(Ending::Caught, Ending::SummaryShiny);
            (case, Some(togepi::TOGEPI))
        }
        _ => unreachable!("{name}"),
    };
    (case.mode, case.record) = ("连续校准", true);
    let job = match species {
        Some(species) => super::roaming::job(&case, species),
        None => super::device::job(&case),
    };
    (case, job)
}

/// 重开不停时到这一刻强行停止，用例失败而不是卡住。
const LIMIT_MS: u64 = 20_000_000;

fn play(name: &str, edit: impl FnOnce(&mut Virtual)) -> (Result<(), String>, Virtual) {
    let (case, job) = scene(name);
    run_job(case, &job, |device| {
        device.world.stop_at = Some(LIMIT_MS);
        edit(device);
    })
}

/// 写下闪光结论的位置，恰好一次。
fn verdict(world: &World, context: &str) -> usize {
    let rows = world.trace.iter().enumerate();
    let found: Vec<_> = rows
        .filter(|(_, (_, text))| text.contains("检测到闪光，保留现场"))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(found.len(), 1, "{context}");
    found[0]
}

/// 截图键的按下和归中时刻，没有按则为 `None`。
fn capture(world: &World) -> Option<(u64, u64)> {
    let mut rows = world.trace.iter();
    let down = rows.find(|(_, text)| text == "按下 CAPTURE")?.0;
    let up = rows
        .find(|(_, text)| text == "归中")
        .expect("截图键没有归中");
    Some((down, up.0))
}

/// 结论之后只写过截图键的按下和归中，没有别的键，HOME 也没有，所有键都已松开。
fn keeps_the_scene(world: &World, context: &str) -> usize {
    let found = verdict(world, context);
    for (_, text) in &world.trace[found..] {
        assert!(
            !text.contains("候选有多解") && !text.contains("复算候选含闪光"),
            "{context} {text}"
        );
    }
    let writes = ["按下 ", "松开 ", "摇杆 ", "归中"];
    let after = world.trace[found..].iter().map(|(_, text)| text.as_str());
    let after: Vec<_> = after
        .filter(|text| writes.iter().any(|write| text.starts_with(write)))
        .collect();
    assert!(
        after.is_empty() || after == ["按下 CAPTURE", "归中"],
        "{context} {after:?}"
    );
    found
}

/// 停止与三种故障。
const INTERRUPTS: [Option<Fault>; 4] = [
    None,
    Some(Fault::Cancelled),
    Some(Fault::Unplugged),
    Some(Fault::VideoLost),
];

fn interrupt(device: &mut Virtual, at: u64, fault: Option<Fault>) {
    match fault {
        None => device.world.stop_at = Some(at),
        Some(fault) => device.fault = Some((at, fault)),
    }
}

// SPEC-FRLG：判出闪光之后，截图键按下前、按住期间、松开前后任意一刻被打断，结果仍是遇闪。
// 截图键照常松开，没按完只多一句说明，结论本身和结论之前的记录都不变。
#[test]
fn nothing_after_the_verdict_can_change_the_ending() {
    for name in SCENES {
        let (result, whole) = play(name, |_| {});
        assert_eq!(result, Ok(()), "{name}");
        let found = keeps_the_scene(&whole.world, name);
        let from = whole.world.trace[found].0;
        let held = capture(&whole.world);
        // 领取类判出后不按任何键，其余都按满 1.5 秒。
        assert_eq!(held.is_none(), name == "领取");
        if let Some((down, up)) = held {
            assert_eq!(up - down, 1501, "{name}");
        }
        let end = held.map_or(from, |row| row.1);
        // 结论写下的同一毫秒里，打断先被识图之后的核对看到，还没有结论，见下一条性质。
        let mut moments = vec![from + 1, from + 2, end.max(from + 1)];
        if held.is_some() {
            moments.extend([from + 20, from + 750, end - 1, end + 1]);
        }
        for fault in INTERRUPTS {
            for &at in &moments {
                let context = format!("{name} {fault:?} 在结论后 {} ms", at - from);
                let (result, device) = play(name, |device| interrupt(device, at, fault));
                assert_eq!(result, Ok(()), "{context}");
                assert_eq!(keeps_the_scene(&device.world, &context), found, "{context}");
                assert_eq!(
                    device.world.trace[..=found],
                    whole.world.trace[..=found],
                    "{context}"
                );
                let notes = device.world.trace.iter();
                let notes: Vec<_> = notes
                    .filter(|(_, text)| text.contains("自动录像没有完成"))
                    .collect();
                // 只有没按完或没松开才说明，并写明原因。归中写出要 1 ms，这时断开也算没松开。
                let last = end + u64::from(fault == Some(Fault::Unplugged));
                let cut = held.is_some() && at <= last;
                assert_eq!(notes.len(), usize::from(cut), "{context}");
                if cut {
                    let reason = match fault {
                        None | Some(Fault::Cancelled) => STOPPED,
                        Some(Fault::Unplugged) => "归中失败",
                        Some(Fault::VideoLost) => "视频已断开",
                    };
                    assert!(notes[0].1.contains(reason), "{context} {notes:?}");
                }
            }
        }
    }
}

// SPEC-FRLG：性质，任意时刻被打断，写下了闪光结论的就按遇闪结束，没有写下的就报告原因，不会两样都有。
#[test]
fn an_interrupted_run_ends_as_shiny_exactly_when_the_verdict_was_written() {
    let mut random = super::Random(20261228);
    for name in SCENES {
        let (_, whole) = play(name, |_| {});
        let from = whole.world.trace[verdict(&whole.world, name)].0;
        for fault in INTERRUPTS {
            for _ in 0..6 {
                let at = from - 400 + random.below(1000);
                let context = format!("{name} {fault:?} {at}");
                let (result, device) = play(name, |device| interrupt(device, at, fault));
                let rows = device.world.trace.iter();
                let found = rows.filter(|(_, text)| text.contains("检测到闪光")).count();
                assert_eq!(result.is_ok(), found == 1, "{context} {result:?}");
            }
        }
    }
}

// SPEC-FRLG：截图键写失败、归中失败时手柄状态不明，也只追加说明，不再按键。
#[test]
fn a_failed_capture_write_only_adds_a_note() {
    for name in [
        "定点精灵图",
        "定点能力页",
        "草丛时差",
        "狩猎地带",
        "孵出的个体",
    ] {
        let (_, whole) = play(name, |_| {});
        let from = whole.world.trace[verdict(&whole.world, name)].0;
        let writes = |world: &World| {
            let keys = ["按下 ", "松开 ", "摇杆 ", "归中"];
            let rows = world.trace.iter().take_while(|row| row.0 < from);
            rows.filter(|(_, text)| keys.iter().any(|key| text.starts_with(key)))
                .count()
        };
        // 首轮检查和重开游戏的按下不经过计数，只数归中，因此逐次试到恰好落在截图键上。
        let total = writes(&whole.world);
        let mut hit = [0; 2];
        for write in 0..=total + 1 {
            let (result, device) = play(name, |device| device.fail_write = Some(write));
            let rows = device.world.trace.iter();
            let found = rows.filter(|(_, text)| text.contains("检测到闪光")).count();
            assert_eq!(result.is_ok(), found == 1, "{name} {write} {result:?}");
            let noted =
                device.world.trace.iter().any(|(_, text)| {
                    text.contains("自动录像没有完成") && text.contains("写入失败")
                });
            if noted {
                keeps_the_scene(&device.world, name);
                hit[0] += 1;
            } else if found == 1 {
                hit[1] += 1;
            }
        }
        // 截图键的按下和归中各错一次。
        assert_eq!(hit[0], 2, "{name} {hit:?}");
    }
}

// SPEC-FRLG：调试截图在认定之后才存，存不下来不能让已经认出的闪光变成异常结束。
// 没有认出闪光时照旧报告。
#[test]
fn an_unsaved_screenshot_never_hides_the_shiny() {
    for (name, shot) in [
        ("草丛精灵图", "battle"),
        ("定点精灵图", "battle"),
        ("狩猎地带", "battle"),
        ("草丛时差", "ready"),
        ("定点能力页", "summary"),
        ("领取", "summary"),
        ("孵出的个体", "summary"),
    ] {
        let play = |shiny: bool| {
            let (mut case, mut job) = scene(name);
            job.debug = true;
            if !shiny {
                case.setup.encounters[0].ending = Ending::Caught;
            }
            run_job(case, &job, |device| {
                device.world.stop_at = Some(LIMIT_MS);
                device.unsaved = Some(shot);
            })
        };
        let (result, device) = play(true);
        if job_kind(name) == Kind::Egg {
            // 核对用的野生先读一次能力页，那一次不是闪光，照旧停机。
            assert_eq!(result, Err("磁盘已满".into()), "{name}");
            continue;
        }
        assert_eq!(result, Ok(()), "{name}");
        keeps_the_scene(&device.world, name);
        let noted = device.world.trace.iter();
        let noted = noted.filter(|(_, text)| text.contains("磁盘已满")).count();
        assert_eq!(noted, 1, "{name}");
        let (result, _) = play(false);
        assert_eq!(result, Err("磁盘已满".into()), "{name}");
    }
}

fn job_kind(name: &str) -> Kind {
    scene(name).1.plan.route().kind
}

// SPEC-FRLG：喂糖后才判出闪光时，反查、写结果都在结论之后。中途被打断也要写完本轮结果，按遇闪结束。
#[test]
fn a_shiny_found_after_a_candy_still_records_the_round() {
    let play = |edit: &dyn Fn(&mut Virtual)| play("喂糖能力页", edit);
    let (result, whole) = play(&|_| {});
    assert_eq!(result, Ok(()));
    let verdict = keeps_the_scene(&whole.world, "喂糖");
    let from = whole.world.trace[verdict].0;
    assert_eq!(results(&whole.world).len(), 1);
    for fault in INTERRUPTS {
        for at in [
            from + 1,
            from + 2,
            from + 700,
            from + 1500,
            from + 1501,
            from + 1502,
            whole.world.now,
        ] {
            let context = format!("{fault:?} {}", at - from);
            let (result, device) = play(&|device| interrupt(device, at, fault));
            assert_eq!(result, Ok(()), "{context}");
            keeps_the_scene(&device.world, &context);
            assert_eq!(results(&device.world), results(&whole.world), "{context}");
            // 写完结果就没有后续步骤了，不能再说有步骤没完成。
            let mut rows = device.world.trace.iter();
            let unfinished = rows.any(|(_, text)| text.contains("之后的步骤没有完成"));
            assert!(!unfinished, "{context}");
        }
    }
    // 结果存不下来只追加一句说明。
    let (result, device) = play(&|device| device.unsaved = Some("result.json"));
    assert_eq!(result, Ok(()));
    keeps_the_scene(&device.world, "存不下结果");
    let mut rows = device.world.trace.iter();
    assert!(rows.any(|(_, text)| text.contains("之后的步骤没有完成，磁盘已满")));
}

// SPEC-FRLG：结果写完、退回信息页时才看到出闪标志，之后同样不受打断影响，也不重开。
#[test]
fn a_mark_seen_before_restarting_survives_an_interruption() {
    let play = |edit: &dyn Fn(&mut Virtual)| {
        let mut case = case("single");
        (case.mode, case.record, case.debug) = ("连续校准", true, false);
        case.setup.encounters[0].stats = crate::game::UNREADABLE;
        let job = super::device::job(&case);
        run_job(case, &job, |device| {
            device.world.stop_at = Some(LIMIT_MS);
            device.mark_from = Some(Moment::Stored);
            edit(device);
        })
    };
    let (result, whole) = play(&|_| {});
    assert_eq!(result, Ok(()));
    let from = whole.world.trace[keeps_the_scene(&whole.world, "信息页")].0;
    for fault in INTERRUPTS {
        for after in [1, 700, 1501] {
            let context = format!("{fault:?} {after}");
            let (result, device) = play(&|device| interrupt(device, from + after, fault));
            assert_eq!(result, Ok(()), "{context}");
            keeps_the_scene(&device.world, &context);
        }
    }
}

// SPEC-FRLG：声音判出的闪光也先写结论。按住截图键时被打断只少一份分数，不改结论。
#[test]
fn a_heard_shiny_survives_an_interrupted_capture() {
    let mut case = case("single");
    (case.mode, case.record, case.debug) = ("连续校准", true, false);
    let job = super::device::job(&case);
    let play = |edit: &dyn Fn(&mut Virtual)| {
        let case = Case {
            setup: case.setup.clone(),
            ..case
        };
        run_job(case, &job, |device| {
            device.sound_lag = Some(60);
            device.world.stop_at = Some(LIMIT_MS);
            edit(device);
        })
    };
    // 精灵图先判出闪光的同一场只听这一次，由它得到监听的一段，再在里面放出闪音效。
    let (_, usual) = {
        let mut shiny = Case {
            setup: case.setup.clone(),
            ..case
        };
        shiny.setup.encounters[0].ending = Ending::SpriteShiny;
        run_job(shiny, &job, |device| device.sound_lag = Some(60))
    };
    let (from, _) = usual.window.expect("判出闪光之前已经开始听");
    let sounds = vec![(from + 7_500, from + 8_270, Sound::Shiny)];
    let (result, whole) = play(&|device| device.world.sounds = sounds.clone());
    assert_eq!(result, Ok(()));
    let at = whole.world.trace[keeps_the_scene(&whole.world, "声音")].0;
    assert!(capture(&whole.world).is_some());
    for fault in INTERRUPTS {
        for after in [1, 700, 1500] {
            let context = format!("{fault:?} {after}");
            let (result, device) = play(&|device| {
                device.world.sounds = sounds.clone();
                interrupt(device, at + after, fault);
            });
            assert_eq!(result, Ok(()), "{context}");
            keeps_the_scene(&device.world, &context);
        }
    }
}

// SPEC-FRLG / #104：未经实机验证的路线，四个版本每类目标各取一个，从 HOME 起跑到判出闪光，
// 再在截图键按住期间（领取类在写下结论之后）打断，结果同样是遇闪。
#[test]
fn unverified_routes_keep_the_shiny_when_interrupted() {
    let mut seen = BTreeSet::new();
    for (mut case, job) in unverified::scenes() {
        let route = job.plan.route();
        let safari = matches!(route.kind, Kind::Safari { .. });
        let kind = (route.target.place().0, safari, route.kind == Kind::Egg);
        if !route.unverified || !seen.insert((route.game, kind)) {
            continue;
        }
        let name = unverified::name(&job);
        let gift = matches!(route.kind, Kind::Gift { .. } | Kind::Starter);
        case.setup.encounters.truncate(1);
        case.setup.encounters[0].ending = if gift {
            Ending::SummaryShiny
        } else {
            Ending::SpriteShiny
        };
        let job = Job {
            record: true,
            ..unverified::in_mode(&job, Mode::Continuous)
        };
        let play = |edit: &dyn Fn(&mut Virtual)| {
            run_from_home(unverified::copy(&case), &job, |device| {
                device.world.stop_at = Some(LIMIT_MS);
                device.lacks = Some("喷雾用完");
                edit(device);
            })
        };
        let (result, whole) = play(&|_| {});
        assert_eq!(result, Ok(()), "{name}");
        let found = keeps_the_scene(&whole.world, &name);
        let from = whole.world.trace[found].0;
        assert_eq!(capture(&whole.world).is_none(), gift, "{name}");
        for fault in INTERRUPTS {
            for after in [1, 750] {
                let context = format!("{name} {fault:?} 在结论后 {after} ms");
                let (result, device) = play(&|device| interrupt(device, from + after, fault));
                assert_eq!(result, Ok(()), "{context}");
                assert_eq!(keeps_the_scene(&device.world, &context), found, "{context}");
                assert_eq!(device.world.game.lost, 0, "{context}");
            }
        }
    }
    // 每个版本：13 类，另有狩猎地带的草丛和三种钓竿，波克比与领取同类但走法不同。
    // 火红 Switch 2 的普通草丛场景就是有实机记录的那一处，不在这里，由 `SCENES` 的草丛覆盖。
    for game in ["fr_nx2", "lg_nx2", "fr_nx", "lg_nx"] {
        let count = seen.iter().filter(|(own, _)| *own == game).count();
        let expected = if game == "fr_nx2" { 17 } else { 18 };
        assert_eq!(count, expected, "{game} {seen:?}");
    }
}
