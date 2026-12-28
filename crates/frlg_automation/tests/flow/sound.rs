//! Issue #34：声音判闪接入流程。声音按时间表给出，结论比声音晚 `sound_lag` 毫秒。
//! 没有选声音来源时与基线逐毫秒相同，由其余用例核对，这里都选了声音来源。
use super::candy::{Lookalikes, plain};
use super::{Random, case, gift, grass, presses, results, roaming, rods, stationary, surf};
use crate::device::{self, STOPPED, Virtual, run, run_job};
use crate::game::{Case, Ending, Scene, Sound, UNREADABLE, World, egg_case};
use frlg_automation::flow::{Job, Kind, Lag, Listening, Mode, Port, ROUTES};
use std::time::Duration;

/// 附录 B.2：音效在认出名字后约 0.4 秒开始，长 0.77 秒。
const STARTS: u64 = 400;
const LASTS: u64 = 770;
/// 认出名字后继续听的毫秒数。
const LISTEN: u64 = 2200;
/// 采集和打分落后的毫秒数，0 之外与 AUT.1 的用例要求相同，另加一个比监听余量还长的。
const LAGS: [u64; 5] = [0, 60, 150, 300, 1600];

/// 有战斗的每类目标、每个版本各一个场景。同类的其他地点只有遭遇表不同。
pub(super) fn battles() -> Vec<(String, Case, Job)> {
    let mut all = Vec::new();
    for category in ["Grass", "Surfing"] {
        for game in grass::GAMES {
            let mut case = match category {
                "Grass" => case("single"),
                _ => surf::afloat("single", 700),
            };
            case.debug = false;
            grass::use_version(&mut case, game);
            let place = grass::wild_routes(category)
                .into_iter()
                .find(|(route, place)| route.game == game && *place == "Cerulean Cave 1F")
                .unwrap();
            let seed = u16::from_str_radix(case.seed, 16).unwrap();
            let mon = grass::wild(place, seed, case.advances as u32 + 12, 1);
            case.setup.encounters = vec![mon.encounter()];
            case.setup.candies = 100;
            let job = grass::job_at(&case, place.0, mon.species);
            all.push((format!("{game} {category}"), case, job));
        }
    }
    all.extend(rods::scenes());
    all.extend(stationary::scenes());
    all
}

/// 选了声音来源跑一次。到足够晚的时刻强行停止，一直等待的错误会成为失败而不是卡住。
fn play(
    case: &Case,
    job: &Job,
    lag: u64,
    edit: impl FnOnce(&mut Virtual),
) -> (Result<(), String>, Virtual) {
    let case = Case {
        setup: case.setup.clone(),
        ..*case
    };
    run_job(case, job, |device| {
        device.sound_lag = Some(lag);
        device.world.stop_at = Some(20_000_000);
        edit(device);
    })
}

/// 按基准场景听到的窗口，在认出名字后 `after` 毫秒放一段音效。
fn chime(window: (u64, u64), after: u64) -> (u64, u64, Sound) {
    let start = window.1 - LISTEN + after;
    (start, start + LASTS, Sound::Shiny)
}

fn sound_notes(world: &World) -> Vec<&str> {
    let notes = world.trace.iter().map(|(_, text)| text.as_str());
    notes
        .filter_map(|text| text.strip_prefix("日志 声音判闪，"))
        .collect()
}

/// 判出闪光的结论写了几次。
fn kept(world: &World, place: &str) -> usize {
    let line = format!("日志 原生校准在{place}检测到闪光，保留现场");
    let rows = world.trace.iter().filter(|(_, text)| *text == line);
    rows.count()
}

fn keys_after(world: &World, at: u64) -> Vec<(u64, &str, u64)> {
    let mut rows = presses(world);
    rows.retain(|row| row.0 > at);
    rows
}

/// 各类有战斗的目标，含游走三兽。草丛和冲浪的名字按附录 B.2 的实测时刻出现。
fn measured_battles() -> Vec<(String, Case, Job)> {
    let mut scenes = battles();
    for (_, case, job) in &mut scenes {
        if matches!(job.plan.route().kind, Kind::Battle) {
            case.setup.scent_ms = 9400;
        }
    }
    let beast = roaming_scene(&[Ending::Caught]);
    let job = roaming::job(&beast, 243);
    scenes.push(("fr_nx2 游走".into(), beast, job));
    scenes
}

/// 没有选声音来源时按出场键的时刻，也就是原定的出场时刻。
fn usual_send_out(plain: &World, quiet: &Virtual) -> u64 {
    let sent = downs(&quiet.world).partition_point(|at| *at < quiet.window.unwrap().1);
    downs(plain)[sent]
}

/// 每次按下的时刻。游走途中会不归中就换方向，不能用 `presses`。
fn downs(world: &World) -> Vec<u64> {
    let rows = world.trace.iter();
    rows.filter(|(_, text)| text.starts_with("按下 "))
        .map(|row| row.0)
        .collect()
}

/// 除声音那一行日志和结果里的 `sound` 外的全部记录。
fn without_sound(world: &World) -> (Vec<(u64, String)>, Vec<serde_json::Value>) {
    let mut trace = world.trace.clone();
    trace.retain(|(_, text)| !text.starts_with("日志 声音判闪，") && !text.starts_with("结果 "));
    let mut stored = results(world);
    for result in &mut stored {
        result.as_object_mut().unwrap().remove("sound");
    }
    (trace, stored)
}

/// 出场键在按键表里的位置：监听的窗口从触发键算起，出场键是窗口结束后的第一键。
fn send_out(rows: &[(u64, &str, u64)], window: (u64, u64)) -> usize {
    rows.iter().position(|row| row.0 >= window.1).unwrap()
}

// SPEC-FRLG：从按下触发键听到认出名字后 2.2 秒，然后才出场。出场之前的按键与只用画面判闪时逐毫秒相同，
// 之后的整体顺延，次序和间隔不变（回到地图靠看画面，间隔随采集节拍有出入，只比投球）。
#[test]
fn only_the_send_out_waits_for_the_sound() {
    for (name, case, job) in battles() {
        let (result, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
        assert_eq!(result, Ok(()), "{name}");
        assert!(plain.window.is_none());
        assert_eq!(sound_notes(&plain.world), [""; 0], "{name}");
        assert_eq!(results(&plain.world)[0].get("sound"), None, "{name}");
        let (result, device) = play(&case, &job, 0, |_| {});
        assert_eq!(result, Ok(()), "{name}");
        let (before, rows) = (presses(&plain.world), presses(&device.world));
        let window = device.window.unwrap();
        let sent = send_out(&rows, window);
        assert_eq!(rows[..sent], before[..sent], "{name}");
        assert!(rows[..sent].iter().any(|row| row.0 == window.0), "{name}");
        let trigger = job.plan.route().trigger.to_string();
        let pressed = rows.iter().find(|row| row.0 == window.0).unwrap();
        assert_eq!(pressed.1, trigger, "{name}");
        assert_eq!(rows[sent].0, before[sent].0.max(window.1), "{name}");
        let gaps = |rows: &[(u64, &str, u64)]| {
            let ball = &rows[sent + 1..sent + 8];
            let keys = ball.iter().map(|row| row.1.to_owned());
            let shift = ball
                .iter()
                .map(|row| (row.0 - ball[0].0, row.2 - ball[0].0));
            keys.zip(shift).collect::<Vec<_>>()
        };
        assert_eq!(gaps(&rows), gaps(&before), "{name}");
        // 出场后仍等满原来的固定时间再看抓捕菜单，差别只在画面采集的节拍。
        let settle = |rows: &[(u64, &str, u64)]| rows[sent + 1].0 - rows[sent].2;
        assert!(settle(&rows).abs_diff(settle(&before)) <= 17, "{name}");
        let result = &results(&device.world)[0]["sound"];
        assert_eq!(result["result"], "notHeard", "{name}");
        assert_eq!(
            (&result["enhanced"], &result["original"]),
            (&0.11.into(), &0.63.into())
        );
        assert_eq!(sound_notes(&device.world).len(), 1, "{name}");
    }
}

// 附录 B.2：草丛的实测时刻。名字约 9.4 秒出现，原来 10 秒按 A 会切断音效，现在等到约 11.6 秒。
#[test]
fn the_measured_grass_battle_is_sent_out_after_the_chime() {
    let mut case = case("single");
    case.setup.scent_ms = 9400;
    let job = device::job(&case);
    let (_, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
    let (result, device) = play(&case, &job, 0, |_| {});
    assert_eq!(result, Ok(()));
    let window = device.window.unwrap();
    let at = |world: &World| {
        let rows = presses(world);
        let ball = rows
            .windows(2)
            .position(|p| (p[0].1, p[1].1) == ("RIGHT", "UP"))
            .unwrap();
        // 从按下触发键算起。
        rows[ball - 1].0 - rows[ball - 2].0
    };
    let (before, after) = (at(&plain.world), at(&device.world));
    // 按住 50 ms、松开后等 10 秒，写出各占 1 ms。
    assert_eq!(before, 10_052);
    assert!((11_600..11_640).contains(&after), "{after}");
    let chime = chime(window, STARTS);
    assert!(window.0 + before < chime.1 && chime.1 < window.1);
}

// AUT.1：采集和打分再慢，任何一键的时刻都不变，记录的顺序除声音那一行外也不变。
#[test]
fn slow_scoring_never_moves_a_key() {
    for (name, case, job) in battles() {
        for lost in [false, true] {
            let timeline = |lag| {
                let (result, device) = play(&case, &job, lag, |device| {
                    if lost {
                        device.world.sounds = vec![(0, u64::MAX, Sound::Lost)];
                    }
                });
                assert_eq!(result, Ok(()), "{name} {lag}");
                let mut trace = device.world.trace;
                trace.retain(|(_, text)| !text.starts_with("日志 声音判闪，"));
                trace
            };
            let usual = timeline(0);
            for lag in LAGS {
                assert_eq!(timeline(lag), usual, "{name} 落后 {lag} ms");
            }
        }
    }
}

// SPEC-FRLG：画面判成普通、声音听到闪光时停机，听到之后零按键，连出场键也不按。
// 打分比监听的余量还慢时出场键已经按下，但绝不会投球。
#[test]
fn a_heard_shiny_stops_without_another_key() {
    for (name, case, job) in battles() {
        let (_, usual) = play(&case, &job, 0, |_| {});
        let window = usual.window.unwrap();
        let rows = presses(&usual.world);
        let sent = rows[send_out(&rows, window)].0;
        for lag in LAGS {
            for start in [0, STARTS, 900] {
                let sound = chime(window, start);
                let (result, device) =
                    play(&case, &job, lag, |device| device.world.sounds = vec![sound]);
                assert_eq!(result, Ok(()), "{name} {lag} {start}");
                let late = sound.1 + lag > sent;
                let extra = keys_after(&device.world, sound.0);
                assert_eq!(
                    extra.len(),
                    usize::from(late),
                    "{name} {lag} {start}：{extra:?}"
                );
                assert!(results(&device.world).is_empty(), "{name}");
                let notes = sound_notes(&device.world);
                assert_eq!(notes.len(), 1, "{name}");
                assert!(
                    notes[0].starts_with("听到闪光音效，分数 0.3600"),
                    "{notes:?}"
                );
                assert_eq!(kept(&device.world, "战斗声音中"), 1);
                let (at, _) = device.world.trace.last().unwrap();
                assert!(*at <= sent.max(window.1 + lag) + 70, "{name} {lag} {start}");
            }
        }
    }
}

// SPEC-FRLG：没听清不当作没有出闪，也不当作出闪。照常往下走，原因写进日志和结果。
// 到原定的出场时刻已经断过的，按键与没有选声音来源时相同；之后才断的，与没听到时相同。
#[test]
fn an_unclear_sound_goes_on_and_gives_its_reason() {
    for (name, case, job) in battles() {
        let (_, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
        let (_, usual) = play(&case, &job, 0, |_| {});
        let window = usual.window.unwrap();
        for lost in [
            (window.0, window.1),
            (window.0, window.0 + 1),
            (window.1 - 1, window.1),
        ] {
            let (result, device) = play(&case, &job, 150, |device| {
                device.world.sounds = vec![(lost.0, lost.1, Sound::Lost)];
            });
            assert_eq!(result, Ok(()), "{name}");
            let early = lost.0 < usual_send_out(&plain.world, &usual);
            let expected = if early { &plain } else { &usual };
            assert_eq!(presses(&device.world), presses(&expected.world), "{name}");
            assert_eq!(sound_notes(&device.world), ["没听清：采集中断"], "{name}");
            let sound = &results(&device.world)[0]["sound"];
            assert_eq!(sound["result"], "unclear");
            assert_eq!(sound["reason"], "采集中断");
        }
    }
}

// SPEC-FRLG：没听清时能力页照常判闪，声音没有结论不会放过闪光。
#[test]
fn the_stats_page_still_stops_an_unheard_shiny() {
    for (name, mut case, job) in battles() {
        case.setup.encounters[0].ending = Ending::SummaryShiny;
        for sounds in [vec![], vec![(0, u64::MAX, Sound::Lost)]] {
            let (result, device) = play(&case, &job, 60, |device| {
                device.world.sounds = sounds.clone()
            });
            assert_eq!(result, Ok(()), "{name}");
            let (_, last) = device.world.trace.last().unwrap();
            assert!(last.contains("在能力页检测到闪光"), "{name}：{last}");
            assert_eq!(presses(&device.world).last().unwrap().1, "A", "{name}");
            assert!(results(&device.world).is_empty(), "{name}");
        }
    }
}

// SPEC-FRLG（#26 第 3 条）：精灵图没认出、出场键被出闪动画吞掉或推迟时，时差是没有声音结论的兜底。
// 没选来源、没听清、到时还没有结论都照常用它，投球前停机。只有听清且没听到时才不用。听到则不出场。
#[test]
fn the_timing_check_backs_up_a_missing_verdict() {
    let mut scenes = battles();
    let beast = roaming_scene(&[Ending::Caught]);
    let beast_job = roaming::job(&beast, 243);
    scenes.push(("fr_nx2 游走".into(), beast, beast_job));
    for (name, mut case, job) in scenes {
        for ending in [Ending::LateShiny, Ending::Delayed] {
            case.setup.encounters[0].ending = ending;
            let (result, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
            assert_eq!(result, Ok(()), "{name}");
            assert_eq!(kept(&plain.world, "战斗时差"), 1, "{name}");
            let (result, quiet) = play(&case, &job, 60, |_| {});
            let window = quiet.window.unwrap();
            // 从原定的出场时刻算起的按下。停在投球之前就只有出场键一次。
            let usual = usual_send_out(&plain.world, &quiet);
            let pressed = |world: &World| {
                let rows = world.trace.iter();
                rows.filter(|(at, text)| *at >= usual && text.starts_with("按下 "))
                    .count()
            };
            // 听清且没听到：不用时差。被吞掉时等满期限并提醒，被推迟时照常抓捕。
            let context = format!("{name} {ending:?}");
            assert_eq!(kept(&quiet.world, "战斗时差"), 0, "{context}");
            if ending == Ending::LateShiny {
                assert!(result.unwrap_err().contains("可能是出闪动画"), "{context}");
                assert_eq!(pressed(&quiet.world), 1, "{context}");
            } else {
                assert!(pressed(&quiet.world) > 7, "{context}");
            }
            // 没听清，或结论来得太晚：时差照常判断，投球前停机。
            let lost = (window.0, window.1, Sound::Lost);
            for (lag, sounds) in [(60, vec![lost]), (300, vec![lost]), (12_000, vec![])] {
                let (result, device) = play(&case, &job, lag, |device| {
                    device.world.sounds = sounds.clone()
                });
                let context = format!("{context} {lag}");
                assert_eq!(result, Ok(()), "{context}");
                assert_eq!(kept(&device.world, "战斗时差"), 1, "{context}");
                assert_eq!(pressed(&device.world), 1, "{context}");
                assert!(results(&device.world).is_empty(), "{context}");
                assert_eq!(sound_notes(&device.world).len(), 1, "{context}");
            }
            // 听到：不出场，也轮不到时差。
            let (result, device) = play(&case, &job, 60, |device| {
                device.world.sounds = vec![chime(window, STARTS)];
            });
            assert_eq!(result, Ok(()), "{context}");
            assert_eq!(kept(&device.world, "战斗声音中"), 1, "{context}");
            assert_eq!(kept(&device.world, "战斗时差"), 0, "{context}");
            assert_eq!(pressed(&device.world), 0, "{context}");
        }
    }
}

/// 从看清名称起放出闪动画的三种可能时段。附录 B.2 的音效在 0.4 到 1.17 秒。
const ANIMATIONS: [(u64, u64); 3] = [(400, 1170), (0, 1170), (0, 2000)];

// SPEC-FRLG（#26 第 3 条）：时差靠出场键撞上出闪动画。到原定的出场时刻录音已经不可能得出“没听到”时，
// 出场键不推迟，全部按键、时刻和结局都与没有选声音来源时相同，时差照常兜底。
#[test]
fn a_recording_already_broken_keeps_the_usual_keys_and_the_timing_check() {
    let mut caught = Vec::new();
    for (name, mut case, job) in measured_battles() {
        for (from, until) in ANIMATIONS {
            for (swallowed, star) in [(false, false), (false, true), (true, false), (true, true)] {
                case.setup.encounters[0].ending = Ending::Animated {
                    from,
                    until,
                    swallowed,
                    star,
                };
                let (expected, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
                let (_, quiet) = play(&case, &job, 60, |_| {});
                let window = quiet.window.unwrap();
                let usual = usual_send_out(&plain.world, &quiet);
                // 动画从名称出现算起。游走时流程要走完一步才看到，比它晚一些。
                let battle = |at: &u64| matches!(plain.world.game.scene(*at), Scene::Battle { .. });
                let named = (0..usual).rev().take_while(battle).last().unwrap();
                let context = format!("{name} {from}..{until} {swallowed} {star}");
                // 出场键撞上动画才有时差可看。
                let late = (from..until).contains(&(usual - named));
                assert_eq!(
                    kept(&plain.world, "战斗时差"),
                    usize::from(late),
                    "{context}"
                );
                if late {
                    caught.push((job.plan.route().kind, (from, until)));
                }
                let (cut, mute) = (Sound::Lost, Sound::Silent);
                for (start, end, what, lag) in [
                    // 整次没有接通。
                    (0, u64::MAX, cut, 60),
                    (0, u64::MAX, cut, 300),
                    // 原定的出场时刻之前断过，已经重连，或刚刚断开。
                    (window.0 + 1, window.0 + 2, cut, 60),
                    (usual - 1, usual + 500, cut, 150),
                    // 整段静音，或到原定的出场时刻一直静音，刚过那一刻就恢复。
                    (0, u64::MAX, mute, 60),
                    (0, u64::MAX, mute, 300),
                    (0, usual, mute, 60),
                ] {
                    let (result, device) = play(&case, &job, lag, |device| {
                        device.world.sounds = vec![(start, end, what)];
                    });
                    let context = format!("{context} {start}..{end} {what:?}");
                    assert_eq!(result, expected, "{context}");
                    assert!(
                        without_sound(&device.world) == without_sound(&plain.world),
                        "{context}"
                    );
                    let reason = match what {
                        Sound::Silent => "没听清：音频静音或音量过低",
                        _ => "没听清：采集中断",
                    };
                    assert_eq!(sound_notes(&device.world), [reason], "{context}");
                }
            }
        }
    }
    // 每种时段下时差能兜住哪几类目标。游走要走完一步才看到名称，出场键落在三种时段之后。
    for (index, window) in ANIMATIONS.into_iter().enumerate() {
        let has =
            |kind: fn(&Kind) -> bool| caught.iter().any(|row| row.1 == window && kind(&row.0));
        let kinds = [
            has(|kind| matches!(kind, Kind::Battle)),
            has(|kind| matches!(kind, Kind::Stationary(_))),
            has(|kind| matches!(kind, Kind::Fishing)),
            has(|kind| matches!(kind, Kind::Roaming)),
        ];
        assert_eq!(kinds, [true, index > 0, index > 1, false], "{window:?}");
    }
}

// SPEC-FRLG：出场键推迟之后才没听清（录音才断），动画已经放完，时差看不出来，
// 精灵图没认出时只剩能力页一道判断：有星标时投球后停机，没有时照常往下走。
// 整段静音在原定的出场时刻就能认定，不属于这种：出场键不推迟，结局与没有选声音来源时相同。
#[test]
fn an_unclear_verdict_after_the_usual_moment_leaves_only_the_stats_page() {
    for (name, mut case, job) in measured_battles() {
        for (from, until) in ANIMATIONS {
            for (swallowed, star) in [(false, false), (false, true), (true, false), (true, true)] {
                case.setup.encounters[0].ending = Ending::Animated {
                    from,
                    until,
                    swallowed,
                    star,
                };
                let (_, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
                let (_, quiet) = play(&case, &job, 60, |_| {});
                let window = quiet.window.unwrap();
                let usual = usual_send_out(&plain.world, &quiet);
                // 每类目标在原定的出场时刻都还没有听完，出场键因此推迟。
                assert!(usual + 100 < window.1, "{name}");
                for (start, end, what, reason) in [
                    (usual + 20, usual + 40, Sound::Lost, "采集中断"),
                    (window.1 - 20, u64::MAX, Sound::Lost, "采集中断"),
                    (0, u64::MAX, Sound::Silent, "音频静音或音量过低"),
                ] {
                    let (_, device) = play(&case, &job, 60, |device| {
                        device.world.sounds = vec![(start, end, what)];
                    });
                    let context =
                        format!("{name} {from}..{until} {swallowed} {star} {start} {what:?}");
                    let sent = downs(&device.world).into_iter().find(|at| *at >= usual);
                    if what == Sound::Silent {
                        assert_eq!(sent, Some(usual), "{context}");
                        assert!(
                            without_sound(&device.world) == without_sound(&plain.world),
                            "{context}"
                        );
                        // 时差停机时要把声音听完，结论照样写明原因。
                        let note = format!("没听清：{reason}");
                        assert_eq!(sound_notes(&device.world), [note], "{context}");
                        continue;
                    }
                    assert_eq!(sent, Some(window.1), "{context}");
                    assert_eq!(kept(&device.world, "战斗时差"), 0, "{context}");
                    assert_eq!(
                        kept(&device.world, "能力页"),
                        usize::from(star),
                        "{context}"
                    );
                    assert_eq!(
                        results(&device.world).len(),
                        usize::from(!star),
                        "{context}"
                    );
                    assert_eq!(
                        sound_notes(&device.world),
                        [format!("没听清：{reason}")],
                        "{context}"
                    );
                }
            }
        }
    }
}

// Issue #108：报给轮次记录的时差结论与实际用法一致。每场战斗先作废上一场的结论，再报一次自己的。
// 听清且没听到时没有用时差；出场推迟之后才没听清的看不准，不能写成“没有时差”。
#[test]
fn the_reported_lag_says_whether_it_can_be_relied_on() {
    for (name, mut case, job) in measured_battles() {
        let (_, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
        assert_eq!(plain.lags, [None, Some(Lag::Clear)], "{name}");
        let (_, quiet) = play(&case, &job, 60, |_| {});
        assert_eq!(quiet.lags, [None, Some(Lag::Unused)], "{name}");
        let usual = usual_send_out(&plain.world, &quiet);
        for (start, what, lag) in [
            (usual + 20, Sound::Lost, Lag::Unreliable),
            (0, Sound::Silent, Lag::Clear),
        ] {
            let (_, device) = play(&case, &job, 60, |device| {
                device.world.sounds = vec![(start, u64::MAX, what)];
            });
            assert_eq!(device.lags, [None, Some(lag)], "{name} {what:?}");
        }
        case.setup.encounters[0].ending = Ending::LateShiny;
        let (_, late) = play(&case, &job, 0, |device| device.sound_lag = None);
        assert_eq!(late.lags, [None, Some(Lag::Shiny)], "{name}");
        // 精灵图先判出闪光，没有走到时差。
        case.setup.encounters[0].ending = Ending::SpriteShiny;
        let (_, sprite) = play(&case, &job, 0, |device| device.sound_lag = None);
        assert_eq!(sprite.lags, [None], "{name}");
    }
}

// SPEC-FRLG：到原定的出场时刻一直静音才算已坏。那一刻之前已经有过声音的，按键、日志和结果与录音正常时相同。
// 认定之后才出现的声音不能再得出“没听到”，出闪音效照样停在投球之前。
#[test]
fn silence_counts_only_when_it_lasts_to_the_usual_moment() {
    for (name, case, job) in measured_battles() {
        let (expected, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
        let (_, normal) = play(&case, &job, 60, |_| {});
        let window = normal.window.unwrap();
        let usual = usual_send_out(&plain.world, &normal);
        for end in [window.0 + 1, usual - 100, usual - 1] {
            let (result, device) = play(&case, &job, 60, |device| {
                device.world.sounds = vec![(0, end, Sound::Silent)];
            });
            assert_eq!(result, expected, "{name} {end}");
            assert!(device.world.trace == normal.world.trace, "{name} {end}");
        }
        for lag in LAGS {
            let sound = (usual + 10, usual + 10 + LASTS, Sound::Shiny);
            let (result, device) = play(&case, &job, lag, |device| {
                device.world.sounds = vec![(0, usual, Sound::Silent), sound];
            });
            let context = format!("{name} {lag}");
            assert_eq!(result, Ok(()), "{context}");
            assert_eq!(kept(&device.world, "战斗声音中"), 1, "{context}");
            let pressed = downs(&device.world);
            assert_eq!(pressed.iter().filter(|at| **at >= usual).count(), 1);
            assert!(results(&device.world).is_empty(), "{context}");
        }
    }
}

// SPEC-FRLG：分不清或能力没读出来的一轮会重开，丢掉这只宝可梦。声音、时差的停机规则在这样的一轮里
// 同样成立：听到、或没有声音结论而出场键被推迟，都在投球前停机，不写结果也不按 HOME。
#[test]
fn inconclusive_rounds_never_restart_past_a_shiny_verdict() {
    let mut unread = case("single");
    unread.setup.encounters[0].stats = UNREADABLE;
    let mut bag = Lookalikes::golbat().play(0, plain);
    bag.setup.candies = 0;
    for (lack, mut case) in [("能力没读出来", unread), ("分不清是哪一只", bag)] {
        (case.mode, case.debug) = ("单轮", false);
        // 首轮的监听窗口与模式无关，用单轮取得。
        let (_, first) = play(&case, &device::job(&case), 60, |_| {});
        let window = first.window.unwrap();
        case.mode = "连续校准";
        let last = crate::game::Encounter {
            ending: Ending::SpriteShiny,
            ..case.setup.encounters[0]
        };
        case.setup.encounters.push(last);
        let job = device::job(&case);
        let lost = (window.0, window.1, Sound::Lost);
        let heard = chime(window, STARTS);
        // 声音来源、声音时间表、停在哪里。空表示首轮照常重开，第二轮精灵图出闪才停。
        for (ending, lag, sounds, place, result) in [
            (Ending::Caught, None, vec![], "", None),
            (Ending::Caught, Some(60), vec![], "", Some("notHeard")),
            (Ending::Caught, Some(60), vec![lost], "", Some("unclear")),
            (Ending::Caught, Some(60), vec![heard], "战斗声音中", None),
            (Ending::Delayed, None, vec![], "战斗时差", None),
            (Ending::Delayed, Some(60), vec![lost], "战斗时差", None),
            (Ending::Delayed, Some(60), vec![heard], "战斗声音中", None),
        ] {
            case.setup.encounters[0].ending = ending;
            let context = format!("{lack} {ending:?} {lag:?} {sounds:?}");
            let (end, device) = play(&case, &job, 0, |device| {
                device.sound_lag = lag;
                device.world.sounds = sounds;
            });
            assert_eq!(end, Ok(()), "{context}");
            let stored = results(&device.world);
            let restarted = presses(&device.world)
                .iter()
                .any(|row| row.0 > window.0 && row.1 == "HOME");
            if place.is_empty() {
                assert!(restarted, "{context}");
                assert_eq!(stored.len(), 1, "{context}");
                assert_eq!(stored[0]["inconclusive"], lack, "{context}");
                let sound = stored[0].get("sound").map(|sound| &sound["result"]);
                assert_eq!(sound.and_then(|v| v.as_str()), result, "{context}");
                let sprite = device.world.trace.iter();
                let sprite = sprite.filter(|(_, text)| text.contains("精灵图检测到闪光"));
                assert_eq!(sprite.count(), 1, "{context}");
            } else {
                assert!(!restarted, "{context}");
                assert!(stored.is_empty(), "{context}");
                assert_eq!(kept(&device.world, place), 1, "{context}");
            }
        }
    }
}

// SPEC-FRLG：画面先判出闪光也把声音听完并记分，期间不按键。截图键仍在画面判出的那一刻按下。
#[test]
fn a_shiny_sprite_still_records_the_score() {
    for (name, mut case, mut job) in battles() {
        case.setup.encounters[0].ending = Ending::SpriteShiny;
        for record in [false, true] {
            job.record = record;
            let (_, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
            for heard in [false, true] {
                for lag in LAGS {
                    let (result, device) = play(&case, &job, lag, |device| {
                        let now = plain.world.trace.last().unwrap().0;
                        if heard {
                            device.world.sounds = vec![(now, now + 100, Sound::Shiny)];
                        }
                    });
                    assert_eq!(result, Ok(()), "{name}");
                    assert_eq!(presses(&device.world), presses(&plain.world), "{name}");
                    assert_eq!(sound_notes(&device.world).len(), 1, "{name}");
                    let end = device.window.unwrap().1 + lag;
                    assert!((end..=end + 20).contains(&device.world.now), "{name}");
                }
            }
        }
    }
}

// SPEC-FRLG：判出闪光之后还在等声音的分数时停止，出闪的结论不能丢，仍按遇闪结束且归中。
#[test]
fn a_stop_after_the_verdict_keeps_it() {
    for (name, mut case, job) in battles() {
        case.setup.encounters[0].ending = Ending::SpriteShiny;
        let (_, plain) = play(&case, &job, 0, |device| device.sound_lag = None);
        let found = plain.world.now;
        for after in [1, 100, 1500, 60_000] {
            let (result, device) = play(&case, &job, 0, |device| {
                device.sound_stuck = true;
                device.world.stop_at = Some(found + after);
            });
            assert_eq!(result, Ok(()), "{name} {after}");
            assert_eq!(device.world.trace, plain.world.trace, "{name} {after}");
            // 画面判出的闪光，声音没有结论就停下，不能报成听到。
            assert!(device.heard_at.is_empty(), "{name} {after}");
            assert!(device.world.now <= found + after + 10, "{name} {after}");
        }
    }
}

// SPEC-FRLG：声音先判出闪光时，结论当时就写下。最终分数出来之前停止，仍按遇闪结束。
#[test]
fn a_heard_shiny_is_written_before_the_score() {
    for (name, case, job) in battles() {
        let (_, usual) = play(&case, &job, 0, |_| {});
        let window = usual.window.unwrap();
        let sound = chime(window, STARTS);
        let known = sound.1 + 60;
        for stop in [known + 40, known + 500, window.1 - 1] {
            let (result, device) = play(&case, &job, 60, |device| {
                device.world.sounds = vec![sound];
                device.world.stop_at = Some(stop);
            });
            assert_eq!(result, Ok(()), "{name} {stop}");
            assert_eq!(kept(&device.world, "战斗声音中"), 1, "{name} {stop}");
            assert!(sound_notes(&device.world).is_empty(), "{name} {stop}");
            assert!(keys_after(&device.world, sound.0).is_empty(), "{name}");
            // Issue #108：分数没有出来，也已先报过听到，轮次记录才不会写成没有结论。
            let rows = &device.world.trace;
            let told = rows.iter().position(|(_, text)| text.contains("检测到闪光，保留现场"));
            assert_eq!(device.heard_at, [told.unwrap()], "{name} {stop}");
        }
    }
}

// SPEC-FRLG：打分慢到出场后的固定等待和抓捕菜单都过了才有结论，也要先等到它，听到就不投球。
// 上一轮的结论不能当成这一轮的，第二轮才出闪时同样要等。
#[test]
fn a_very_late_verdict_still_comes_before_the_ball() {
    const LATE: u64 = 5000;
    let stops_before_the_ball = |device: &Virtual, sound: (u64, u64, Sound), context: &str| {
        // 出场键之后没有投球的按键。
        let extra = keys_after(&device.world, sound.0);
        assert_eq!(extra.len(), 1, "{context}：{extra:?}");
        assert_eq!(kept(&device.world, "战斗声音中"), 1, "{context}");
    };
    for (name, case, job) in battles() {
        let (_, usual) = play(&case, &job, 0, |_| {});
        let sound = chime(usual.window.unwrap(), STARTS);
        let (result, device) = play(&case, &job, LATE, |device| {
            device.world.sounds = vec![sound]
        });
        assert_eq!(result, Ok(()), "{name}");
        stops_before_the_ball(&device, sound, &name);
        assert!(results(&device.world).is_empty(), "{name}");
    }
    let play = |sounds: Vec<(u64, u64, Sound)>| {
        run(case("three_misses"), |device| {
            device.sound_lag = Some(LATE);
            device.world.sounds = sounds;
        })
    };
    let (_, usual) = play(Vec::new());
    let at = meetings(&usual.world)[1];
    let sound = (at + 8000, at + 8000 + LASTS, Sound::Shiny);
    let (result, device) = play(vec![sound]);
    assert_eq!(result, Ok(()));
    stops_before_the_ball(&device, sound, "第二轮");
    assert_eq!(results(&device.world).len(), 1);
}

// SPEC-FRLG：声音设备中途断开，本轮记“没听清”，重连后下一轮恢复，按键不受影响。
#[test]
fn a_reconnected_device_is_heard_again_next_round() {
    let play = |sounds: Vec<(u64, u64, Sound)>| {
        run(case("three_misses"), |device| {
            device.sound_lag = Some(60);
            device.world.sounds = sounds;
        })
    };
    let (_, usual) = play(Vec::new());
    let starts: Vec<_> = usual
        .world
        .trace
        .iter()
        .filter(|(_, text)| text.contains("正在核对野生精灵与名称"))
        .map(|row| row.0)
        .collect();
    assert_eq!(starts.len(), 3);
    let (error, device) = play(vec![(starts[1] + 3000, starts[1] + 4000, Sound::Lost)]);
    assert!(error.unwrap_err().contains("连续三轮反查无解"));
    let heard: Vec<_> = results(&device.world)
        .iter()
        .map(|result| result["sound"]["result"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(heard, ["notHeard", "unclear", "notHeard"]);
    assert_eq!(presses(&device.world), presses(&usual.world));
    // 断开过的那一轮之后，下一轮照样能听到。
    let sound = (starts[2] + 8000, starts[2] + 8770, Sound::Shiny);
    let lost = (starts[1] + 3000, starts[1] + 4000, Sound::Lost);
    let (result, device) = play(vec![lost, sound]);
    assert_eq!(result, Ok(()));
    assert!(keys_after(&device.world, sound.0).is_empty());
    assert_eq!(results(&device.world).len(), 2);
}

// SPEC-LOCK：从触发键到投球之间任意时刻停止，都归中并且不再按键。声音一直没有结论时同样立即停下。
#[test]
fn stopping_while_listening_releases_everything() {
    let mut random = Random(34);
    for (name, case, job) in battles() {
        let (_, usual) = play(&case, &job, 0, |_| {});
        let window = usual.window.unwrap();
        let ball = presses(&usual.world)[send_out(&presses(&usual.world), window) + 1].0;
        for stuck in [false, true] {
            for shiny in [false, true] {
                for _ in 0..12 {
                    let stop = window.0 + random.below(ball - window.0);
                    let (result, device) = play(&case, &job, 300, |device| {
                        device.world.stop_at = Some(stop);
                        device.sound_stuck = stuck;
                        if shiny {
                            device.world.sounds = vec![chime(window, STARTS)];
                        }
                    });
                    let context = format!("{name} {stuck} {shiny} 停在 {stop}");
                    // 听到闪光、写下结论之后才停止的，仍算遇闪结束，只是可能少了分数。
                    if kept(&device.world, "战斗声音中") == 1 {
                        assert!(shiny && !stuck, "{context}");
                        assert_eq!(result, Ok(()), "{context}");
                    } else {
                        assert_eq!(result, Err(STOPPED.into()), "{context}");
                        assert!(device.world.now <= stop + 10, "{context}");
                    }
                    assert!(keys_after(&device.world, stop).is_empty(), "{context}");
                }
            }
        }
    }
}

// SPEC-FRLG：没有声音的结论就不投球。等待只能由结论或停止结束。
#[test]
fn the_ball_waits_for_a_verdict() {
    for (name, case, job) in battles() {
        let (_, usual) = play(&case, &job, 0, |_| {});
        let rows = presses(&usual.world);
        let sent = send_out(&rows, usual.window.unwrap());
        let stop = usual.window.unwrap().1 + 60_000;
        let (result, device) = play(&case, &job, 0, |device| {
            device.sound_stuck = true;
            device.world.stop_at = Some(stop);
        });
        assert_eq!(result, Err(STOPPED.into()), "{name}");
        assert_eq!(presses(&device.world), rows[..=sent], "{name}");
        assert!(sound_notes(&device.world).is_empty(), "{name}");
    }
}

// SPEC-FRLG：认不出名字时把已经录到的声音判完。听到按出闪停机，否则照旧报告原因，两种都不再按键。
#[test]
fn an_unread_name_still_lets_the_sound_decide() {
    for shiny in [false, true] {
        let play = |sounds: Vec<(u64, u64, Sound)>| {
            run(case("single"), |device| {
                device.sound_lag = Some(60);
                device.unreadable = true;
                device.world.sounds = sounds;
            })
        };
        let (_, usual) = play(Vec::new());
        let window = usual.window.unwrap();
        let sound = (window.0 + 9800, window.0 + 10570, Sound::Shiny);
        let (result, device) = play(if shiny { vec![sound] } else { Vec::new() });
        assert_eq!(result.is_ok(), shiny);
        if let Err(reason) = result {
            assert!(reason.contains("未能同时确认野生名称和精灵图"), "{reason}");
        }
        assert_eq!(sound_notes(&device.world).len(), 1);
        assert!(keys_after(&device.world, window.0).is_empty());
    }
}

// SPEC-FRLG：任意的声音时间表下，丢过数据就不会得出“没听到”，听到之后不再投球。
#[test]
fn any_sound_schedule_keeps_the_rules() {
    let mut random = Random(340);
    let scenes = battles();
    let mut seen = [0; 3];
    for turn in 0..400 {
        let (name, case, job) = &scenes[turn % scenes.len()];
        let (_, usual) = play(case, job, 0, |_| {});
        let (_, plain) = play(case, job, 0, |device| device.sound_lag = None);
        let at = usual_send_out(&plain.world, &usual);
        let (from, until) = usual.window.unwrap();
        let sounds: Vec<_> = (0..random.below(3))
            .map(|_| {
                let start = from - 1000 + random.below(until - from + 2000);
                match random.below(2) {
                    0 => (start, start + LASTS, Sound::Shiny),
                    _ => (start, start + 1 + random.below(3000), Sound::Lost),
                }
            })
            .collect();
        let lag = random.below(400);
        let (result, device) = play(case, job, lag, |device| {
            device.world.sounds = sounds.clone()
        });
        assert_eq!(result, Ok(()), "{name} {sounds:?}");
        let context = format!("{name} {lag} {sounds:?}");
        let touches = |&(start, end, what): &(u64, u64, Sound)| {
            what == Sound::Lost && start < until && end > from
        };
        let note = sound_notes(&device.world)[0].to_owned();
        if note.starts_with("听到") {
            seen[0] += 1;
            assert!(results(&device.world).is_empty(), "{context}");
            assert!(keys_after(&device.world, until).len() <= 1, "{context}");
        } else {
            let unclear = sounds.iter().any(touches);
            seen[1 + usize::from(unclear)] += 1;
            assert_eq!(note.starts_with("没听清："), unclear, "{context}：{note}");
            // 到原定的出场时刻已经断过的，按键与没有选声音来源时相同。
            let early = sounds.iter().any(|part| touches(part) && part.0 < at);
            let expected = if early { &plain } else { &usual };
            assert_eq!(
                presses(&device.world),
                presses(&expected.world),
                "{context}"
            );
        }
    }
    assert!(seen.iter().all(|count| *count > 40), "{seen:?}");
}

// SPEC-FRLG：领取没有战斗，不听声音，选了声音来源也不改变任何按键。
#[test]
fn gifts_never_listen() {
    for index in 0..gift::TARGETS.len() {
        let play = |lag| {
            let (case, _) = gift::scene(index, false);
            let (result, device) = gift::play(case, index, |device| device.sound_lag = lag);
            assert_eq!(result, Ok(()), "{index}");
            device
        };
        let (silent, device) = (play(None), play(Some(300)));
        assert!(device.window.is_none(), "{index}");
        assert_eq!(device.world.trace, silent.world.trace, "{index}");
    }
    // 路线表里不听的只有领取类、两个版本的波克比和御三家，两种主机相同。
    for route in ROUTES {
        let silent = matches!(route.kind, Kind::Gift { .. } | Kind::Starter | Kind::Egg);
        assert_eq!(route.listens(), !silent);
    }
    let silent = ROUTES.iter().filter(|route| !route.listens());
    assert_eq!(silent.count(), 2 * (gift::TARGETS.len() + 2 + 6));
}

/// 一只游走目标，逃跑几次后抓到。每次都在走路途中遇到。
fn roaming_scene(endings: &[Ending]) -> Case {
    let mut scene = roaming::scene(243, false, endings);
    // 游走遇到后画面过 400 ms 才出现文字，进入战斗与认出文字因此不是同一刻。
    let beast = roaming::beast(&mut scene);
    beast.appear_ms = 400;
    beast.meets = vec![roaming::FIRST_LEG - 1, 2];
    scene
}

fn roam(
    endings: &[Ending],
    lag: Option<u64>,
    sounds: &[(u64, u64, Sound)],
) -> (Result<(), String>, Virtual) {
    roaming::play(roaming_scene(endings), 243, |device| {
        device.sound_lag = lag;
        device.world.sounds = sounds.to_vec();
    })
}

/// 正在核对野生的各个时刻，每次遇到一个。
fn meetings(world: &World) -> Vec<u64> {
    let rows = world.trace.iter();
    rows.filter(|(_, text)| text.contains("正在核对野生精灵与名称"))
        .map(|row| row.0)
        .collect()
}

// 附录 B.6：游走从进入战斗听起，不从触发键算起。起点不晚于进入战斗，也不会拖进之前的整段路。
// 每次遇到各听一段，打分再慢也不改变任何一键。
#[test]
fn roaming_battles_are_heard_from_the_moment_they_start() {
    let endings = [Ending::Fled, Ending::Caught];
    let (_, plain) = roam(&endings, None, &[]);
    assert!(plain.window.is_none() && sound_notes(&plain.world).is_empty());
    let (expected, usual) = roam(&endings, Some(0), &[]);
    assert_eq!(sound_notes(&usual.world).len(), 2);
    let met = meetings(&usual.world);
    assert_eq!(met.len(), 2);
    let (from, until) = usual.window.unwrap();
    // 第二次遇到前按下方向键 700 ms 内进入战斗，起点要在它之前。
    assert!(from < met[1] && met[1] - from < 3000, "{from} {met:?}");
    assert!((met[1] + LISTEN..met[1] + LISTEN + 60).contains(&until));
    // 第一次遇到之前的按键与不听时逐条相同。
    let before = |world: &World| {
        let rows = roaming::edges(world);
        let end = rows.partition_point(|row| row.0 <= met[0]);
        rows[..end].to_vec()
    };
    assert_eq!(before(&usual.world), before(&plain.world));
    for lag in LAGS {
        let (result, device) = roam(&endings, Some(lag), &[]);
        assert_eq!(result, expected, "{lag}");
        let keys = roaming::edges(&device.world);
        assert_eq!(keys, roaming::edges(&usual.world), "{lag}");
    }
}

// 附录 B.6：进入战斗后要过几秒才出现文字，其间可能正好在进出门的等待里，不看画面。
// 扫过一整圈的步数，文字出现后 0.4 秒开始的音效都要完整落在监听里。
#[test]
fn a_chime_is_never_missed_wherever_the_battle_starts() {
    for appear_ms in [20, 2000, 3000, 4000, 4300] {
        for step in 18..18 + 4 + 58 {
            let play = |sounds: Vec<(u64, u64, Sound)>| {
                let mut scene = roaming_scene(&[Ending::Caught]);
                let beast = roaming::beast(&mut scene);
                (beast.appear_ms, beast.meets) = (appear_ms, vec![step]);
                roaming::play(scene, 243, |device| {
                    device.sound_lag = Some(60);
                    device.world.sounds = sounds;
                })
            };
            let (_, usual) = play(Vec::new());
            let met = meetings(&usual.world)[0];
            let battle = |at: &u64| matches!(usual.world.game.scene(*at), Scene::Battle { .. });
            let shown = (0..=met).rev().take_while(battle).last().unwrap();
            let sound = (shown + STARTS, shown + STARTS + LASTS, Sound::Shiny);
            let (result, device) = play(vec![sound]);
            let context = format!("{appear_ms} ms，第 {step} 步");
            assert_eq!(result, Ok(()), "{context}");
            assert_eq!(kept(&device.world, "战斗声音中"), 1, "{context}");
            assert!(device.window.unwrap().0 <= shown, "{context}");
        }
    }
}

// SPEC-FRLG：游走途中听到闪光就停机，再次遇到时同样有效，不再按键，也不继续寻找。
#[test]
fn a_heard_shiny_beast_stops_the_search() {
    let endings = [Ending::Fled, Ending::Caught];
    let (_, usual) = roam(&endings, Some(0), &[]);
    for at in meetings(&usual.world) {
        // 音效可能在流程认到战斗之前就已经开始。
        for early in [0, 300] {
            let sound = (at - early, at - early + LASTS, Sound::Shiny);
            for lag in LAGS {
                let (result, device) = roam(&endings, Some(lag), &[sound]);
                assert_eq!(result, Ok(()), "{at} {early} {lag}");
                let keys = roaming::edges(&device.world);
                let extra = keys.iter().filter(|row| row.0 > at).count();
                // 打分比监听余量还慢时出场键已经按下，按下和松开各一条。
                let late = sound.1 + lag > at + LISTEN;
                assert_eq!(extra, if late { 2 } else { 0 }, "{at} {early} {lag}");
                assert!(results(&device.world).is_empty());
                assert_eq!(kept(&device.world, "战斗声音中"), 1);
            }
        }
    }
}

// SPEC-FRLG：遇到别的宝可梦要停在出场之前，它出闪时按出闪说明，不写成“不是游走目标”。
#[test]
fn another_shiny_species_is_named_as_shiny() {
    for shiny in [false, true] {
        let play = |sounds: Vec<(u64, u64, Sound)>| {
            let mut scene = roaming_scene(&[Ending::Caught]);
            scene.setup.encounters[0].species = 16;
            roaming::play(scene, 243, |device| {
                device.sound_lag = Some(150);
                device.world.sounds = sounds;
            })
        };
        let (_, usual) = play(Vec::new());
        let at = meetings(&usual.world)[0];
        let sounds = Vec::from_iter(shiny.then_some((at + 100, at + 100 + LASTS, Sound::Shiny)));
        let (result, device) = play(sounds);
        assert_eq!(result.is_ok(), shiny, "{result:?}");
        let keys = roaming::edges(&device.world);
        assert!(keys.iter().all(|row| row.0 <= at));
        assert_eq!(sound_notes(&device.world).len(), 1);
    }
}

// SPEC-LOCK：游走遇到之后的监听期间任意时刻停止，都归中且不再按键。
#[test]
fn stopping_a_roaming_battle_releases_everything() {
    let endings = [Ending::Fled, Ending::Caught];
    let (_, usual) = roam(&endings, Some(0), &[]);
    let mut random = Random(44);
    for at in meetings(&usual.world) {
        for stuck in [false, true] {
            for _ in 0..20 {
                let stop = at + random.below(7000);
                let (result, device) = roaming::play(roaming_scene(&endings), 243, |device| {
                    device.sound_lag = Some(300);
                    device.sound_stuck = stuck;
                    device.world.stop_at = Some(stop);
                });
                assert_eq!(result, Err(STOPPED.into()), "{stop} {stuck}");
                // edges 同时核对结束时全部松开。
                let keys = roaming::edges(&device.world);
                assert!(keys.iter().all(|row| row.0 <= stop + 1), "{stop}");
            }
        }
    }
}

// 附录 B.6 没有写核对 Seed 的野生从哪里听起，波克比因此不听，选了声音来源也不改变任何一条记录。
#[test]
fn the_seed_check_of_an_egg_never_listens() {
    let play = |lag| {
        let (result, device) = roaming::play(egg_case(), 175, |device| device.sound_lag = lag);
        (result, device.world.trace, device.window)
    };
    let silent = play(None);
    assert!(silent.1.iter().any(|(_, text)| text.contains("开始孵蛋")));
    assert_eq!(play(Some(300)), silent);
}

// 虚拟设备的声音按时间表给出。没听清与没有出闪必须分开，停止时立即返回。
#[test]
fn listening_follows_the_sound_schedule() {
    let ms = Duration::from_millis;
    let listen = |sounds: &[(u64, u64, Sound)], stop| {
        let mut world = World::new(case("single").setup, 1000);
        world.sounds = sounds.to_vec();
        world.stop_at = stop;
        let mut device = Virtual::new(world, Mode::Single);
        device.sound_lag = Some(0);
        assert!(device.listen(ms(2000), ms(4000)));
        let heard = loop {
            if let Listening::Done(result) = device.heard() {
                break Ok(result.to_json()["result"].as_str().unwrap().to_owned());
            }
            let next = device.now() + ms(1);
            if let Err(reason) = device.wait_until(next) {
                break Err(reason);
            }
        };
        (heard, device.world.now)
    };
    let done = |text: &str| (Ok(text.to_owned()), 4000);
    let shiny = (3000, 3600, Sound::Shiny);
    let lost = (2500, 2600, Sound::Lost);
    assert_eq!(listen(&[], None), done("notHeard"));
    assert_eq!(listen(&[shiny], None), done("heard"));
    assert_eq!(listen(&[lost, shiny], None), done("heard"));
    assert_eq!(listen(&[lost], None), done("unclear"));
    let outside = [(1000, 2000, Sound::Shiny), (4000, 4500, Sound::Lost)];
    assert_eq!(listen(&outside, None), done("notHeard"));
    for stop in [1500, 3200] {
        assert_eq!(listen(&[shiny], Some(stop)), (Err(STOPPED.into()), stop));
    }
    // 没有选声音来源时不监听。
    let mut device = Virtual::new(World::new(case("single").setup, 1000), Mode::Single);
    assert!(!device.listen(ms(2000), ms(4000)));
}
