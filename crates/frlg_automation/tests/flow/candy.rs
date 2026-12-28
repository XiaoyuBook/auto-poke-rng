//! Issue #33：流程里的喂糖。候选都来自真实方案的反查结果，喂糖后的能力由候选的个体值算出。
use super::{Random, device, fixture, presses, results};
use crate::device::{STOPPED, Virtual, run};
use crate::game::{Case, Encounter, Ending, Grown, Learn, World, candy_case};
use frlg_automation::{candy::evolutions, grass::Capture, scan::Candidate};
use frlg_rng::{Ivs, data, stats::stat_value};
use serde_json::{Value, json};

fn grown(species: u16, nature: u8, ivs: Ivs, level: u8) -> [u16; 6] {
    let base = data::personal(species, Some("fr_nx2")).stats;
    std::array::from_fn(|i| stat_value(i, base[i], ivs[i], 0, level, Some(nature.into())))
}

/// 捕获时分不清的几只，以及方案反查出的全部候选。
pub(super) struct Lookalikes {
    pub(super) case: Case,
    pub(super) hits: Vec<Candidate>,
}

impl Lookalikes {
    pub(super) fn new(
        mut case: Case,
        species: u16,
        nature: u8,
        gender: u8,
        level: u8,
        stats: [u16; 6],
    ) -> Self {
        let read = Capture {
            species,
            nature,
            gender,
            level,
            stats,
        };
        let hits = device::job(&case).plan.search(read, || Ok(())).unwrap();
        case.setup.candies = 99;
        case.setup.encounters = vec![Encounter {
            species,
            nature,
            gender,
            level,
            stats,
            ending: Ending::Caught,
            grown: &[],
        }];
        Self { case, hits }
    }

    /// 一颗糖就能分清的两只大嘴蝠。
    pub(super) fn golbat() -> Self {
        let mon = candy_case().setup.encounters[0];
        let found = Self::new(
            candy_case(),
            42,
            mon.nature,
            mon.gender,
            mon.level,
            mon.stats,
        );
        assert_eq!(found.hits.len(), 2);
        found
    }

    /// 50 级仍相同、51 级才分开的两只三合一磁怪。
    fn magneton() -> Self {
        let mut case = super::case("single_tv");
        case.debug = false;
        let found = Self::new(case, 82, 4, 2, 49, [110, 77, 107, 134, 72, 78]);
        assert_eq!(found.hits.len(), 2);
        found
    }

    /// 以第 `index` 个候选为真实个体，`shape` 改动每一级的样子。
    pub(super) fn play(&self, index: usize, shape: impl Fn(usize, &mut Grown)) -> Case {
        let mut case = Case {
            setup: self.case.setup.clone(),
            ..self.case
        };
        let mon = &mut case.setup.encounters[0];
        let levels = (0..8).map(|step| {
            let level = mon.level + 1 + step as u8;
            let mut grown = Grown {
                level,
                stats: grown(mon.species, mon.nature, self.hits[index].ivs, level),
                learn: None,
                evolves: false,
                other: None,
                shiny: false,
            };
            shape(step, &mut grown);
            grown
        });
        mon.grown = Vec::leak(levels.collect());
        case
    }

    fn json(&self, index: usize) -> Value {
        json!(self.hits[index].ivs)
    }
}

pub(super) fn plain(_: usize, _: &mut Grown) {}

/// 结果里剩余候选的个体值。
fn left(result: &Value) -> Vec<Value> {
    let rows = result["candidates"].as_array().unwrap();
    rows.iter().map(|row| row["ivs"].clone()).collect()
}

pub(super) fn said(world: &World, text: &str) -> usize {
    let rows = world.trace.iter();
    rows.filter(|(_, row)| row.contains(text)).count()
}

/// 首次反查之后的按键。
pub(super) fn later(world: &World) -> Vec<(u64, &str, u64)> {
    let mut trace = world.trace.iter();
    let at = trace.rfind(|(_, row)| row.contains("原生反查")).unwrap().0;
    let mut rows = presses(world);
    rows.retain(|row| row.0 >= at);
    rows
}

// SPEC-FRLG：多只经喂糖变为唯一后照常校准。单轮只报告，连续模式按最后一次读数复核后重开。
#[test]
fn candies_single_out_the_true_individual_and_the_run_goes_on() {
    for (found, candies) in [(Lookalikes::golbat(), 1), (Lookalikes::magneton(), 2)] {
        for index in 0..2 {
            for mode in ["单轮", "连续校准"] {
                let mut case = found.play(index, plain);
                case.mode = mode;
                let end = Encounter {
                    ending: Ending::SpriteShiny,
                    ..case.setup.encounters[0]
                };
                case.setup.encounters.push(end);
                let mon = case.setup.encounters[0];
                let (result, device) = run(case, |_| {});
                assert_eq!(result, Ok(()));
                let results = results(&device.world);
                assert_eq!(results.len(), 1);
                assert_eq!(left(&results[0]), [found.json(index)]);
                // 遭遇仍按捕获时的读数记录，每颗糖后的读数另列。
                assert_eq!(results[0]["level"], mon.level);
                assert_eq!(results[0]["stats"], json!(mon.stats));
                let rows = results[0]["candies"].as_array().unwrap();
                assert_eq!(rows.len(), candies);
                for (row, grown) in rows.iter().zip(mon.grown) {
                    assert_eq!(row["level"], grown.level);
                    assert_eq!(row["stats"], json!(grown.stats));
                    assert_eq!(
                        said(&device.world, &format!("截图 stats-candy{}", row["candy"])),
                        1
                    );
                }
                assert!(results[0]["estimate"].is_object());
                assert_eq!(results[0]["estimateError"], Value::Null);
                let restarted = said(&device.world, "原生第 2 轮") == 1;
                assert_eq!(restarted, mode == "连续校准");
                assert_eq!(said(&device.world, "检测到闪光"), usize::from(restarted));
            }
        }
    }
}

// SPEC-FRLG：糖用完仍有多只时，单轮和复测一次按多解结束。连续校准按 #26 第 4 条不停机，
// 沿用原时序接着下一轮，连续三轮才停。停机时都留在背包，不对首行别的道具按 A。
#[test]
fn running_out_of_candies_stops_with_every_remaining_candidate() {
    let found = Lookalikes::magneton();
    for candies in [0, 1] {
        for mode in ["单轮", "复测一次", "连续校准"] {
            let mut case = found.play(1, plain);
            case.mode = mode;
            case.setup.candies = candies;
            let (result, device) = run(case, |_| {});
            let results = results(&device.world);
            let rounds = if mode == "连续校准" { 3 } else { 1 };
            assert_eq!(results.len(), rounds, "{mode} {candies}");
            for (index, one) in results.iter().enumerate() {
                assert_eq!(left(one), [found.json(0), found.json(1)]);
                assert_eq!(one["executed"], results[0]["executed"]);
                let next = if index + 1 < rounds {
                    &one["executed"]
                } else {
                    &Value::Null
                };
                assert_eq!(&one["estimate"], next, "{mode} {candies}");
            }
            if rounds == 1 {
                assert_eq!(result, Ok(()), "{mode} {candies}");
            } else {
                let error = result.unwrap_err();
                assert!(error.contains("连续三轮没有反查出唯一个体"), "{error}");
            }
            let ended = usize::from(rounds == 1);
            assert_eq!(said(&device.world, "候选有多解"), ended);
            assert_eq!(said(&device.world, "首行没有神奇糖果"), rounds);
            let keys = later(&device.world);
            assert_eq!(keys.last().unwrap().1, "UP", "{mode} {candies}");
            assert!(keys.iter().all(|row| row.1 != "HOME"));
        }
    }
}

// 附录 C.4：六项个体值全都相同的候选喂糖也分不清，不浪费糖。
#[test]
fn identical_individuals_are_never_fed() {
    let case = super::case("single");
    let found = Lookalikes::new(case, 82, 24, 2, 49, [120, 74, 99, 133, 81, 79]);
    assert_eq!(found.hits.len(), 2);
    assert_eq!(found.hits[0].ivs, found.hits[1].ivs);
    let (result, device) = run(found.play(0, plain), |_| {});
    assert_eq!(result, Ok(()));
    assert!(later(&device.world).is_empty());
    let results = results(&device.world);
    assert_eq!(left(&results[0]).len(), 2);
    assert_eq!(results[0].get("candies"), None);
    assert_eq!(said(&device.world, "候选有多解"), 1);
}

// SPEC-FRLG：候选按表里 ID 可能是闪光时保留现场，不喂糖。
#[test]
fn a_possibly_shiny_candidate_is_never_fed() {
    let found = Lookalikes::golbat();
    let mut case = found.play(0, plain);
    let pid = found.hits[1].pid;
    case.tsv = (pid >> 16) as u16 ^ pid as u16;
    case.mode = "连续校准";
    let (result, device) = run(case, |_| {});
    assert_eq!(result, Ok(()));
    assert!(later(&device.world).is_empty());
    assert_eq!(said(&device.world, "候选含闪光"), 1);
}

// 升级时学招式、进化或两者都有，都能回到能力页。进化完成和被 B 取消时，物种由能力值认出。
#[test]
fn learning_moves_and_evolving_are_handled() {
    let found = Lookalikes::golbat();
    let evolved = evolutions(42)[0];
    for index in 0..2 {
        for learn in [None, Some(Learn::Learned), Some(Learn::Wants)] {
            for (evolves, species) in [(false, 42), (true, 42), (true, evolved)] {
                let mut case = found.play(index, |_, step| {
                    step.stats = grown(species, 1, found.hits[index].ivs, step.level);
                    step.learn = learn;
                    step.evolves = evolves;
                });
                case.mode = "连续校准";
                let shiny = Encounter {
                    ending: Ending::SpriteShiny,
                    ..case.setup.encounters[0]
                };
                case.setup.encounters.push(shiny);
                let (result, device) = run(case, |_| {});
                assert_eq!(result, Ok(()), "{learn:?} {evolves} {species}");
                let results = results(&device.world);
                assert_eq!(left(&results[0]), [found.json(index)]);
                assert_eq!(results[0]["species"], 42);
                let fed = &results[0]["candies"][0];
                assert_eq!(
                    (&fed["species"], &fed["evolving"]),
                    (&json!(species), &json!(evolves))
                );
                // 重开前按进化后的物种复核能力页。
                assert_eq!(said(&device.world, "原生第 2 轮"), 1);
            }
        }
    }
}

// 附录 C.4：等级没有正好加 1、个体对不上的读数都不用于校准。写完本轮结果后停机，不重开。
#[test]
fn mismatched_readings_stop_without_calibrating() {
    let found = Lookalikes::golbat();
    let wrong = |level: u8| {
        let mut case = found.play(0, |_, step| {
            step.level = level;
            step.stats = grown(42, 1, found.hits[0].ivs, level);
        });
        case.mode = "连续校准";
        (case, format!("喂糖后等级应为 47，实际读到 {level}"))
    };
    // HP 读数要求的个体值与捕获时矛盾。
    let mut contradiction = found.play(0, |_, step| {
        step.stats[0] = grown(42, 1, [0; 6], step.level)[0];
    });
    contradiction.mode = "连续校准";
    let cases = [
        wrong(46),
        wrong(48),
        wrong(45),
        (contradiction, "互相矛盾".into()),
    ];
    for (case, reason) in cases {
        let (result, device) = run(case, |_| {});
        let error = result.unwrap_err();
        assert!(error.contains(&reason), "{error}");
        let results = results(&device.world);
        assert_eq!(results.len(), 1);
        assert_eq!(left(&results[0]).len(), 2);
        assert_eq!(results[0]["estimate"], Value::Null);
        assert_eq!(results[0]["estimateError"], error);
        assert_eq!(said(&device.world, "候选有多解"), 0);
        assert!(later(&device.world).iter().all(|row| row.1 != "HOME"));
    }
}

// 附录 C.4：首个窗口的候选都被排除时重新扩窗。全部窗口无解按反查无解计数，仅连续模式重开，三轮停机。
#[test]
fn excluding_every_candidate_searches_wider_and_counts_as_a_miss() {
    let found = Lookalikes::golbat();
    // 防御个体值 17、18 在 46 级相同，换上 46 级同样合法的攻击个体值，窗口里就没有这只。
    let base = found.hits[0].ivs;
    let other = (0..32)
        .map(|iv| [base[0], iv, base[2], base[3], base[4], base[5]])
        .find(|&ivs| {
            let same = |level| grown(42, 1, ivs, level) == grown(42, 1, base, level);
            same(46) && !same(47)
        })
        .expect("攻击个体值有相同取值");
    for mode in ["单轮", "连续校准"] {
        let mut case = found.play(0, |_, step| {
            step.stats = grown(42, 1, other, step.level);
        });
        case.mode = mode;
        let (result, device) = run(case, |_| {});
        let error = result.unwrap_err();
        let results = results(&device.world);
        let rounds = if mode == "单轮" { 1 } else { 3 };
        assert_eq!(results.len(), rounds, "{error}");
        assert_eq!(error.contains("连续三轮反查无解"), rounds == 3);
        for (index, result) in results.iter().enumerate() {
            assert!(left(result).is_empty());
            assert_eq!(result["searchWindows"].as_array().unwrap().len(), 5);
            assert_eq!(result["consecutiveMisses"], index + 1);
            assert_eq!(result["executed"], results[0]["executed"]);
        }
    }
}

// 附录 C.4：真实个体在首个有解窗口之外。近处两只喂一颗后都被排除，重新扩窗找回它并照常校准。
#[test]
fn the_wider_search_recovers_an_individual_outside_the_first_window() {
    let mut case = super::case("single");
    (case.seed, case.seed_mode, case.advances) = ("486F", 8, 47218);
    let mut found = Lookalikes::new(case, 42, 3, 0, 46, [128, 100, 78, 67, 86, 101]);
    let near: Vec<_> = found.hits.iter().map(|hit| hit.ivs).collect();
    assert_eq!(near, [[7, 29, 20, 24, 28, 30], [7, 27, 20, 24, 27, 29]]);
    let truth = [8, 28, 20, 24, 27, 30];
    found.hits[0].ivs = truth;
    let (result, device) = run(found.play(0, plain), |_| {});
    assert_eq!(result, Ok(()));
    let results = results(&device.world);
    assert_eq!(left(&results[0]), [json!(truth)]);
    let hit = &results[0]["candidates"][0];
    assert_eq!(
        (&hit["seed"], &hit["advances"]),
        (&json!("F957"), &json!(48737))
    );
    assert_eq!(
        (&hit["rowDelta"], &hit["frameDelta"]),
        (&json!(26), &json!(1519))
    );
    assert_eq!(results[0]["candies"].as_array().unwrap().len(), 1);
    // 命中层级按重新扩窗后的搜索计算。
    assert_eq!(results[0]["hitWindow"], 4);
    assert_eq!(results[0]["searchWindows"].as_array().unwrap().len(), 4);
    assert!(results[0]["estimate"].is_object());
}

// 没学到地图参照时，抓获后改用固定连按返回。喂糖只看菜单和标签，按键、结果和重开都不受影响。
#[test]
fn feeding_works_without_a_map_reference() {
    for found in [Lookalikes::golbat(), Lookalikes::magneton()] {
        let play = || {
            let mut case = found.play(1, |_, step| {
                step.learn = Some(Learn::Learned);
                step.evolves = true;
            });
            case.mode = "连续校准";
            let end = Encounter {
                ending: Ending::SpriteShiny,
                ..case.setup.encounters[0]
            };
            case.setup.encounters.push(end);
            case
        };
        let (_, usual) = run(play(), |_| {});
        let mut case = play();
        case.setup.afloat = true;
        let (result, device) = run(case, |device| device.map = super::unstable());
        assert_eq!(result, Ok(()));
        assert_eq!(said(&device.world, "原生第 2 轮"), 1);
        let (usual_results, results) = (results(&usual.world), results(&device.world));
        for field in ["candidates", "candies", "estimate"] {
            assert_eq!(results[0][field], usual_results[0][field], "{field}");
        }
        assert_eq!(left(&results[0]), [found.json(1)]);
        let keys = |world| -> Vec<String> {
            let rows = later(world);
            rows.iter().map(|row| row.1.to_owned()).collect()
        };
        assert_eq!(keys(&device.world), keys(&usual.world));
    }
}

// 喂糖后读到的性格或性别变了，说明打开的不是同一只，不能用它的读数。
#[test]
fn a_different_individual_after_feeding_stops_the_run() {
    let found = Lookalikes::golbat();
    // 换成的性格对防御和速度的影响不同，但这组能力值仍然合法，只能靠核对性格发现。
    let ivs = found.hits[0].ivs;
    let valid = |nature: u8| {
        let stats = grown(42, 1, ivs, 47);
        (0..6).all(|i| (0..32).any(|iv| grown(42, nature, [iv; 6], 47)[i] == stats[i]))
    };
    let nature = (0..25)
        .find(|&nature| nature != 1 && valid(nature))
        .unwrap();
    for other in [(nature, 0), (1, 1)] {
        let mut case = found.play(0, |_, step| step.other = Some(other));
        case.mode = "连续校准";
        let (result, device) = run(case, |_| {});
        let error = result.unwrap_err();
        assert!(
            error.contains("性格或性别与捕获时不同"),
            "{other:?}：{error}"
        );
        let results = results(&device.world);
        assert_eq!(results[0]["estimate"], Value::Null);
        assert_eq!(results[0].get("candies"), None);
        assert!(later(&device.world).iter().all(|row| row.1 != "HOME"));
    }
}

// SPEC-FRLG：喂糖后重开能力页仍要判闪，看到就保留现场，按选项录像，不再喂糖也不重开。
#[test]
fn a_shiny_mark_seen_after_feeding_keeps_the_scene() {
    let found = Lookalikes::magneton();
    let mut case = found.play(0, |_, step| step.shiny = true);
    (case.mode, case.record) = ("连续校准", true);
    let (result, device) = run(case, |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(said(&device.world, "原生校准在能力页检测到闪光"), 1);
    assert_eq!(said(&device.world, "颗神奇糖果，"), 1);
    assert_eq!(later(&device.world).last().unwrap().1, "CAPTURE");
    assert_eq!(results(&device.world)[0]["estimate"], Value::Null);
}

// SPEC-LOCK：喂糖途中任何时刻停止都立即归中，不再按键，也不写成一轮结果。
#[test]
fn stopping_while_feeding_sends_no_more_keys() {
    let found = Lookalikes::golbat();
    let play = || {
        found.play(1, |_, step| {
            step.learn = Some(Learn::Wants);
            step.evolves = true;
        })
    };
    let (result, whole) = run(play(), |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(said(&whole.world, "喂糖后剩 1 个候选"), 1);
    let keys = later(&whole.world);
    let (first, last) = (keys[0].0, whole.world.now);
    let mut random = Random(33);
    let mut stops: Vec<_> = (0..80)
        .map(|_| first + random.below(last - first))
        .collect();
    for (down, _, up) in keys {
        stops.extend([down, down + 1, up, up + 1]);
    }
    for stop in stops.into_iter().filter(|stop| *stop < last) {
        let (result, device) = run(play(), |device| device.world.stop_at = Some(stop));
        assert!(result.unwrap_err().contains(STOPPED), "{stop}");
        assert!(device.world.now <= stop + 10, "{stop}");
        assert!(
            presses(&device.world).iter().all(|row| row.0 < stop),
            "{stop}"
        );
        assert!(results(&device.world).is_empty(), "{stop}");
    }
}

// 任一键被吞都不能用掉别的道具（虚拟游戏会报错），也不能认错个体：要么仍得到真实个体，要么停下。
#[test]
fn a_swallowed_key_never_leads_to_a_wrong_individual() {
    let found = Lookalikes::golbat();
    for learn in [None, Some(Learn::Learned), Some(Learn::Wants)] {
        for evolves in [false, true] {
            let play = || {
                found.play(1, |_, step| {
                    step.learn = learn;
                    step.evolves = evolves;
                })
            };
            let (_, whole) = run(play(), |_| {});
            let all = presses(&whole.world).len();
            let fed = later(&whole.world).len();
            let mut finished = 0;
            for lost in all - fed..all {
                let mut case = play();
                case.setup.swallowed = vec![lost];
                let (result, device) = run(case, |_| {});
                let homes = later(&device.world)
                    .iter()
                    .filter(|row| row.1 == "HOME")
                    .count();
                assert_eq!(homes, 0, "第 {lost} 键");
                let results = results(&device.world);
                assert_eq!(results.len(), 1, "第 {lost} 键");
                if results[0]["estimate"].is_object() {
                    assert_eq!(result, Ok(()));
                    assert_eq!(left(&results[0]), [found.json(1)], "第 {lost} 键");
                    finished += 1;
                } else {
                    assert!(left(&results[0]).contains(&found.json(1)), "第 {lost} 键");
                }
            }
            // 多按或少按一次 B 可以走完，吞掉选人或确认的一键必须停下。
            assert!(0 < finished && finished < fed, "{finished}/{fed}");
        }
    }
}

// 设备不耗时的情况下与 0.0.3 脚本的喂糖数据逐键对照，含三种学招式结果和进化。
#[test]
fn feeding_matches_the_script_reference() {
    let found = Lookalikes::golbat();
    for (name, learn, evolves) in [
        ("normal", None, false),
        ("learn_move", Some(Learn::Learned), false),
        ("replace_move", Some(Learn::Wants), false),
        ("evolution", None, true),
    ] {
        let text = fixture(&format!("flow/rare_candy_{name}.fr.subflow.no_tv.json"));
        let value: Value = serde_json::from_str(&text).unwrap();
        let expected: Vec<_> = value["events"]
            .as_array()
            .unwrap()
            .chunks(2)
            .map(|pair| {
                let at = |index: usize| pair[index]["at_ms"].as_u64().unwrap();
                (at(0), pair[0]["key"].as_str().unwrap(), at(1))
            })
            .collect();
        let case = found.play(0, |_, step| {
            step.learn = learn;
            step.evolves = evolves;
        });
        let (result, device) = run(case, |device: &mut Virtual| {
            device.world.write_ms = 0;
            device.world.read_ms = 0;
        });
        assert_eq!(result, Ok(()), "{name}");
        let rows = later(&device.world);
        let start = rows[0].0;
        let mut actual: Vec<_> = rows
            .iter()
            .map(|&(down, key, up)| (down - start, key, up - start))
            .collect();
        // 脚本数据到打开概览页为止，其后是翻到能力值的一键。
        assert_eq!(actual.pop().unwrap().1, "RIGHT", "{name}");
        assert_eq!(actual, expected, "{name}");
    }
}
