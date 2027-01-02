//! ID 抽奖与机巧合成，逐帧对照 owoow 实跑的结果。

mod support;

use std::collections::BTreeSet;

use serde_json::Value;
use support::{
    setups::{menu_close_of, motion_letter, weather_of},
    vectors::{check_all, load, scenarios, state_of, words},
};
use swsh_rng::{
    encounter::Weather,
    item::{Apricorn, CramInput, LotoPrize, cram, loto},
    jump::jump,
    names::{self, Category},
    prng::{State, Xoroshiro128Plus},
};

/// 场景的每一帧各算一行。
fn rows(case: &Value, row: impl Fn(State) -> String) -> (String, Vec<String>) {
    let mut rng = Xoroshiro128Plus::new(state_of(case));
    let rows = (0..=case["last"].as_u64().unwrap()).map(|advances| {
        let state = rng.state();
        rng.next();
        format!("{advances}|{}", row(state))
    });
    (case["name"].as_str().unwrap().to_owned(), rows.collect())
}

fn input(name: &str) -> CramInput {
    CramInput::Apricorn(match name {
        "BlackApricorn" => Apricorn::Black,
        "BlueApricorn" => Apricorn::Blue,
        "GreenApricorn" => Apricorn::Green,
        "PinkApricorn" => Apricorn::Pink,
        "RedApricorn" => Apricorn::Red,
        "WhiteApricorn" => Apricorn::White,
        "YellowApricorn" => Apricorn::Yellow,
        "SweetIngredient" => return CramInput::SweetIngredient,
        other => panic!("不认识的投入 {other}"),
    })
}

#[test]
fn loto_and_cramomatic_match_upstream() {
    let scenarios = scenarios();
    let mut items = BTreeSet::new();
    let mut actual = Vec::new();
    for case in scenarios["loto"].as_array().unwrap() {
        let ids = case["ids"].as_array().unwrap().iter();
        // 场景里是补零到六位的字符串。
        let ids: Vec<_> = ids
            .map(|id| id.as_str().unwrap().parse().unwrap())
            .collect();
        actual.push(rows(case, |state| {
            let frame = loto(state, weather_of(case), menu_close_of(case), &ids);
            format!(
                "{}|{}|{}|{:05}|{}",
                frame.jump,
                words(frame.state),
                motion_letter(frame.motion()),
                frame.number,
                frame.prize.map_or("-", LotoPrize::key)
            )
        }));
    }
    for case in scenarios["cramomatic"].as_array().unwrap() {
        let inputs = case["inputs"].as_array().unwrap().iter();
        let inputs: Vec<_> = inputs.map(|name| input(name.as_str().unwrap())).collect();
        let inputs = inputs.try_into().unwrap();
        actual.push(rows(case, |state| {
            let frame = cram(state, weather_of(case), menu_close_of(case), inputs);
            format!(
                "{}|{}|{}|{}|{}",
                frame.jump,
                words(frame.state),
                motion_letter(frame.motion()),
                frame.item,
                u8::from(frame.bonus)
            )
        }));
    }
    for (name, rows) in &actual {
        let column = if name.starts_with("loto") { 6 } else { 5 };
        let column = rows.iter().map(|row| row.split('|').nth(column).unwrap());
        items.extend(column.filter(|item| *item != "-").map(str::to_owned));
    }
    check_all(&load("items"), actual);

    // 五种奖品、三种糖饰、两种通用球、两种特殊球和各颜色的 18 种球都出现过，且都有中文名。
    assert_eq!(items.len(), 30, "{items:?}");
    for item in &items {
        assert!(names::zh(Category::Item, item).is_some(), "{item}");
    }
}

/// 只比后五位：能力页上的六位 ID 直接传进来，与补零、截短的写法等价。
#[test]
fn ids_are_compared_by_their_last_five_digits() {
    let state = State::new(0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210).unwrap();
    let prize = |ids: &[u32]| loto(state, Weather::Normal, None, ids).prize;
    let number = loto(state, Weather::Normal, None, &[]).number;
    assert_eq!(prize(&[]), None);
    assert_eq!(prize(&[number]), Some(LotoPrize::MasterBall));
    assert_eq!(prize(&[900_000 + number]), Some(LotoPrize::MasterBall));
    // 中间断开之后，更高位相同也不算。
    let broken = number - number % 100 / 10 * 10 + (number / 10 + 1) % 10 * 10;
    assert_eq!(prize(&[broken]), Some(LotoPrize::MoomooMilk));
    // 与先后次序无关，取最好的一档。
    assert_eq!(prize(&[broken, number]), prize(&[number, broken]));
}

/// 球果球和狩猎球、竞赛球的加倍判定是千分之一，其余是百分之一。
///
/// 对拍数据里没有能区分球果球两种上界的帧，这四帧由按上游源码另写的 Python 脚本找出：
/// 前两帧按百分之一会误报加倍，后两帧确实加倍。
#[test]
fn rare_balls_double_once_in_a_thousand() {
    let origin = State::new(0x0123_4567_89AB_CDEF, 0xFEDC_BA98_7654_3210).unwrap();
    let inputs = [CramInput::Apricorn(Apricorn::Blue); 4];
    for (advances, item, bonus) in [
        (598, "Safari Ball", false),
        (3445, "Lure Ball", false),
        (23_681, "Lure Ball", true),
        (2_726_526, "Safari Ball", true),
    ] {
        let frame = cram(jump(origin, advances), Weather::Normal, None, inputs);
        assert_eq!((frame.item, frame.bonus), (item, bonus), "{advances}");
    }
}
