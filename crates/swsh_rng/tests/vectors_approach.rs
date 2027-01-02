//! 关菜单、雨点和飞入区域的消耗，逐行对照 owoow 实跑的结果。

mod support;

use support::{
    Random,
    vectors::{check_all, load, scenarios, state, state_of, words},
};
use swsh_rng::{
    encounter::Weather,
    environment::{self, Approach, Fly, Rain, RainTicks},
    jump::{advances_between, jump},
    menu_close::{MenuClose, npc_candidates},
    prng::{State, Xoroshiro128Plus},
};

#[test]
fn every_consumption_matches_upstream() {
    let tables = load("approach");
    let scenarios = scenarios();
    let timelines = scenarios["menu_timeline"].as_array().unwrap();
    let actual = tables.iter().map(|table| {
        let rows = match table.name.strip_prefix("timeline-") {
            Some(name) => {
                let case = timelines.iter().find(|case| case["name"] == name).unwrap();
                timeline(case, table.count)
            }
            None => table
                .rows
                .iter()
                .map(|row| {
                    let cells: Vec<_> = row.split('|').collect();
                    match table.name.as_str() {
                        "menu_close" => menu_close(&cells),
                        "environment" => environment(&cells),
                        "rain_ticks" => rain_ticks(&cells),
                        other => panic!("不认识的组 {other}"),
                    }
                })
                .collect(),
        };
        (table.name.clone(), rows)
    });
    check_all(&tables, actual.collect::<Vec<_>>());
}

fn menu_close(cells: &[&str]) -> String {
    let close = MenuClose {
        npcs: cells[4].parse().unwrap(),
        holding_direction: cells[3] == "1",
    };
    let weather = Weather::from_key(cells[2]).unwrap();
    let mut rng = Xoroshiro128Plus::new(state(cells[0], cells[1]));
    let consumed = close.apply(weather, &mut rng);
    format!("{}|{consumed}|{}", cells[..5].join("|"), words(rng.state()))
}

fn environment(cells: &[&str]) -> String {
    let mut rng = Xoroshiro128Plus::new(state(cells[1], cells[2]));
    let count = cells[3].parse().unwrap();
    let consumed = match cells[0] {
        "rain" => environment::rain(&mut rng, count),
        "map_memory" => environment::map_memory(&mut rng),
        "area_load" => environment::area_load(&mut rng, count),
        "area_npcs" => environment::area_npcs(&mut rng, count),
        other => panic!("不认识的步骤 {other}"),
    };
    format!("{}|{consumed}|{}", cells[..4].join("|"), words(rng.state()))
}

fn rain_ticks(cells: &[&str]) -> String {
    let ticks = RainTicks::of(Weather::from_key(cells[0]).unwrap(), cells[1] == "1");
    format!(
        "{}|{}|{}|{}|{}",
        cells[0], cells[1], ticks.summary, ticks.after_close_menu, ticks.hidden_step_fail
    )
}

/// 上游的时间线按推进数的终点截断，本项目按次数。多算一行，确认上游确实该停在那里。
fn timeline(case: &serde_json::Value, count: usize) -> Vec<String> {
    let number = |key: &str| case[key].as_str().unwrap().parse::<u64>().unwrap();
    let (start, end) = (number("start"), number("end"));
    let close = MenuClose {
        npcs: case["npcs"].as_u64().unwrap().try_into().unwrap(),
        holding_direction: case["holding"].as_bool().unwrap(),
    };
    let weather = Weather::from_key(case["weather"].as_str().unwrap()).unwrap();
    let from = jump(state_of(case), start);
    let mut steps = close.timeline(weather, from, count as u32 + 1);
    assert!(start + steps.pop().unwrap().advances >= end);
    assert!(start + steps.last().unwrap().advances < end);
    let rows = steps.iter().map(|step| {
        format!(
            "{}|{}|{}",
            start + step.advances,
            step.consumed,
            words(step.state)
        )
    });
    rows.collect()
}

/// 反推出的 NPC 数总包含真实值，而且每个候选都确实能解释观测到的消耗。
#[test]
fn npc_candidates_always_include_the_truth() {
    let mut random = Random(0x5E);
    let mut ambiguous = [0; 2];
    for _ in 0..20_000 {
        let before = random.state();
        let weather = Weather::ALL[random.below(9) as usize];
        let holding_direction = random.below(2) == 1;
        let npcs = random.below(31) as u8;
        let consumed_by = |npcs| {
            let mut rng = Xoroshiro128Plus::new(before);
            let close = MenuClose {
                npcs,
                holding_direction,
            };
            let consumed = close.apply(weather, &mut rng);
            assert_eq!(
                advances_between(before, rng.state(), 1000),
                Some(consumed.into())
            );
            consumed
        };
        let observed = consumed_by(npcs);
        let found = npc_candidates(before, observed, weather, holding_direction, 30);
        assert!(found.contains(&npcs));
        assert!(found.is_sorted());
        assert!(found.iter().all(|&npcs| consumed_by(npcs) == observed));
        ambiguous[usize::from(holding_direction)] += usize::from(found.len() > 1);
        // 上限以外的不报。
        let below = npc_candidates(before, observed, weather, holding_direction, npcs);
        assert_eq!(below.last(), Some(&npcs));
    }
    // 推住方向时每多一个 NPC 至少多消耗一次，候选唯一。不推时主角自己的取数也跟着错位，
    // 可能恰好少重抽一次，于是几个 NPC 数都说得通。
    assert_eq!(ambiguous[1], 0);
    assert!(ambiguous[0] > 100, "{ambiguous:?}");
}

/// 设计稿第 5.5 节样例帧的 `Jump`：各步的次序一换，数值就对不上。
#[test]
fn approach_order_matches_the_cross_checked_samples() {
    let origin = State::new(0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210).unwrap();
    let close = |npcs| {
        Some(MenuClose {
            npcs,
            holding_direction: false,
        })
    };
    let jumps = |approach: Approach, weather| {
        [0, 1, 2, 3, 4]
            .map(|frame| approach.apply(weather, &mut Xoroshiro128Plus::new(jump(origin, frame))))
    };
    let flying = Approach {
        menu_close: close(7),
        rain: Some(Rain { ticks: 2 }),
        fly: Some(Fly {
            area_load: 10,
            npcs: 4,
        }),
    };
    assert_eq!(jumps(flying, Weather::Raining), [61, 60, 59, 63, 62]);
    let walking = Approach {
        menu_close: close(3),
        rain: Some(Rain { ticks: 2 }),
        fly: None,
    };
    assert_eq!(jumps(walking, Weather::Thunderstorm), [44, 43, 42, 43, 45]);
    let menu_only = Approach {
        menu_close: close(5),
        ..Approach::default()
    };
    let [first, .., fourth, _] = jumps(menu_only, Weather::Overcast);
    assert_eq!((first, fourth), (8, 7));
    assert_eq!(jumps(Approach::default(), Weather::Raining), [0; 5]);
}
