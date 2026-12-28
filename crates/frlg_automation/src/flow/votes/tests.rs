//! 逐项表决的属性测试。每组给出一串逐帧读数和真实的六项，与只认整页读数的规则对比。
use super::*;

const GAME: &str = "fr_nx2";
/// 读能力页的期限。
const BUDGET_MS: u64 = 5000;
const DIM: Flaw = Flaw::Low {
    place: Place::Ones,
    best: 84,
};

// 固定种子的伪随机数，失败时按打印的组号即可重现（R.4）。
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % limit
    }

    fn percent(&mut self, chance: u64) -> bool {
        self.below(100) < chance
    }
}

/// 一只宝可梦，能力值由随机个体值算出。
struct Mon {
    species: [u16; 1],
    header: Header,
    stats: [u16; 6],
}

fn born(random: &mut Random, level: Option<u8>) -> Mon {
    let species = [[47], [42], [82], [97], [133], [7]][random.below(6) as usize];
    let header = Header {
        nature: random.below(25) as u8,
        level: level.unwrap_or([5, 9, 20, 25, 49, 58, 100][random.below(7) as usize]),
        gender: 0,
    };
    let stats = std::array::from_fn(|item| {
        let iv = random.below(32) as usize;
        values(GAME, species[0], header, item).nth(iv).unwrap()
    });
    Mon {
        species,
        header,
        stats,
    }
}

type Frames = Vec<(u64, Option<StatItems>)>;

/// 只认整页读数的规则：六项同帧合法，同一结果持续 100 ms。
fn whole(mon: &Mon, frames: &Frames) -> Option<[u16; 6]> {
    let mut run: Option<([u16; 6], u64)> = None;
    for &(at, items) in frames {
        let read = items.and_then(|items| {
            let mut stats = [0; 6];
            for (value, item) in stats.iter_mut().zip(items) {
                *value = item.ok()?;
            }
            fits(GAME, &mon.species, mon.header, stats).map(|read| read.1)
        });
        run = match (read, run) {
            (Some(new), Some((old, since))) if new == old => {
                if at - since >= HOLD_MS {
                    return Some(new);
                }
                run
            }
            (new, _) => new.map(|new| (new, at)),
        };
    }
    None
}

fn vote<'a>(mon: &'a Mon, frames: &Frames) -> Votes<'a> {
    let mut votes = Votes::new(GAME, &mon.species, mon.header);
    for &(at, items) in frames {
        votes.add(at, items);
    }
    votes
}

fn verdict(mon: &Mon, frames: &Frames) -> Option<[u16; 6]> {
    vote(mon, frames).verdict().map(|read| read.1)
}

/// 与流程相同：先认整页，到期限才看逐项表决。
fn read(mon: &Mon, frames: &Frames) -> Option<[u16; 6]> {
    whole(mon, frames).or_else(|| verdict(mon, frames))
}

/// 每 `step` 毫秒一帧，`edit` 按时刻修改六项读数。返回 `false` 表示不是能力页。
fn film(mon: &Mon, step: u64, mut edit: impl FnMut(u64, &mut StatItems) -> bool) -> Frames {
    (0..BUDGET_MS)
        .step_by(step as usize)
        .map(|at| {
            let mut items = mon.stats.map(Ok);
            let shown = edit(at, &mut items);
            (at, shown.then_some(items))
        })
        .collect()
}

// 一位读错，或首位没认出来。实测内置图片里 5、6、8、9 互相能到 91 分以上，其余数字也混进来。
fn misread(random: &mut Random, value: u16) -> u16 {
    if value >= 10 && random.percent(25) {
        let unit = if value >= 100 { 100 } else { 10 };
        // 去掉首位后又以 0 开头时读不出，换成读错个位。
        if value % unit >= (unit / 10).max(1) {
            return value % unit;
        }
    }
    let unit = [1, 1, 10][random.below(3) as usize];
    let unit = if value < unit { 1 } else { unit };
    let digit = value / unit % 10;
    let alike = [
        [0, 8],
        [1, 7],
        [2, 3],
        [3, 8],
        [4, 9],
        [5, 6],
        [6, 8],
        [7, 1],
        [8, 6],
        [9, 8],
    ];
    let new = alike[usize::from(digit)][random.below(2) as usize];
    let new = if new == digit { (digit + 1) % 10 } else { new };
    let new = value - digit * unit + new * unit;
    if new == 0 { value + 1 } else { new }
}

/// 一项在一段时间里的样子。
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Clear,
    Dim,
    Wrong(u16),
}

/// 随机画面：每一项各自在读对、读不出、读错之间切换，偶尔离开能力页。
/// `stuck` 为真时另有一项从头到尾只会读成同一个错数或读不出。
fn storm(random: &mut Random, mon: &Mon, stuck: bool) -> Frames {
    let step = [16, 17, 33, 50][random.below(4) as usize];
    // 一半的组只有读不出，没有读错，用来核对逐项表决确实多读出了一些。
    let clean = random.percent(50);
    let rates: [(u64, u64); 6] = std::array::from_fn(|_| {
        let dim = [0, 20, 45, 60, 70][random.below(5) as usize];
        let wrong = [0, 0, 0, 5, 25][random.below(5) as usize];
        (dim, if clean { 0 } else { wrong })
    });
    let leaves = random.percent(20);
    let fixed = stuck.then(|| {
        let item = random.below(6) as usize;
        (item, misread(random, mon.stats[item]))
    });
    let mut looks = [(Look::Clear, 0); 6];
    let mut away = 0;
    film(mon, step, |at, items| {
        for item in 0..6 {
            if at >= looks[item].1 {
                let (dim, wrong) = rates[item];
                let look = match random.below(100) {
                    roll if roll < dim => Look::Dim,
                    roll if roll < dim + wrong => Look::Wrong(misread(random, mon.stats[item])),
                    _ => Look::Clear,
                };
                looks[item] = (look, at + 20 + random.below(500));
            }
            let wrong = fixed.filter(|&(at, _)| at == item).map(|(_, value)| value);
            items[item] = match looks[item].0 {
                Look::Dim => Err(DIM),
                Look::Clear => Ok(wrong.unwrap_or(mon.stats[item])),
                Look::Wrong(value) => Ok(wrong.unwrap_or(value)),
            };
        }
        if leaves && random.below(1000) == 0 {
            away = at + 100;
        }
        at >= away
    })
}

// SPEC-FRLG：不得因为逐项表决把读错的数当成读对。只要真实的数在这段能力页里读出过一次，
// 读错的次数就与只认整页时完全相同。原来读得出来的画面结果不变。
#[test]
fn voting_never_accepts_more_wrong_numbers() {
    let mut random = Random(96);
    // 依次为读出且正确、读出但有错的组数。
    let (mut before, mut after) = ([0; 2], [0; 2]);
    let total = 6000;
    for sample in 0..total {
        let mon = born(&mut random, None);
        let frames = storm(&mut random, &mon, false);
        let old = whole(&mon, &frames);
        let new = read(&mon, &frames);
        if old.is_some() {
            assert_eq!(new, old, "第 {sample} 组");
        }
        for (count, read) in [(&mut before, old), (&mut after, new)] {
            if let Some(read) = read {
                count[usize::from(read != mon.stats)] += 1;
            }
        }
    }
    println!("{total} 组：整页规则 [读对, 读错] = {before:?}，加上逐项表决 = {after:?}");
    assert_eq!(after[1], before[1]);
    // 两种画面都要抽到足够多，否则上面的比较没有意义。
    assert!(before[0] > 1000 && before[1] > 10, "{before:?}");
    assert!(after[0] > before[0] + 100, "{before:?} {after:?}");
}

// 已知的界限：一项从头到尾只读出同一个合法的错数时，画面上没有任何矛盾，两种规则都发现不了。
// 只要另外五项能与它同帧，整页规则也会接受。不合法的错数两种规则都不接受。
#[test]
fn a_constant_misread_is_beyond_both_rules() {
    let mut random = Random(7);
    let (mut before, mut after) = (0, 0);
    let total = 6000;
    for _ in 0..total {
        let mon = born(&mut random, None);
        let frames = storm(&mut random, &mon, true);
        let (old, new) = (whole(&mon, &frames), read(&mon, &frames));
        before += usize::from(old.is_some_and(|read| read != mon.stats));
        after += usize::from(new.is_some_and(|read| read != mon.stats));
        for read in [old, new].into_iter().flatten() {
            assert!(legal_stats(GAME, mon.species[0], mon.header, read));
        }
    }
    println!("一项一直读成同一个错数，{total} 组：整页规则接受 {before}，加上逐项表决 {after}");
    assert!(before > 0);
}

// 某一位长期不过门槛：无论别的项怎样，都仍是没读出来，原因写明是哪一项、哪一位和其中的最高分。
#[test]
fn a_digit_that_never_passes_stays_unread() {
    let mut random = Random(11);
    for sample in 0..600 {
        let mon = born(&mut random, None);
        let item = random.below(6) as usize;
        let place = [Place::Hundreds, Place::Tens, Place::Ones][random.below(3) as usize];
        let top = 40 + random.below(45) as i32;
        let mut peak = 0;
        let mut frames = storm(&mut random, &mon, false);
        // 离开过能力页时只保留回来之后的分数，这里固定停在能力页。
        for (_, items) in &mut frames {
            let best = top - random.below(30) as i32;
            peak = peak.max(best);
            items.get_or_insert(mon.stats.map(Ok))[item] = Err(Flaw::Low { place, best });
        }
        assert_eq!(read(&mon, &frames), None, "第 {sample} 组");
        let reason = vote(&mon, &frames).explain();
        let digit = ["百位", "十位", "个位"][place as usize];
        let text = format!("{}{digit}最高只有 {peak} 分", NAMES[item]);
        assert!(
            reason.contains(&text),
            "第 {sample} 组 {reason}，应有 {text}"
        );
    }
}

// 各项在不同帧各自稳定：任一时刻都有一两项读不出来，但每一项都有过持续 100 ms 的读数。
#[test]
fn items_stable_in_different_frames_are_read() {
    let mut random = Random(12);
    for sample in 0..600 {
        let mon = born(&mut random, None);
        let step = [16, 17, 33, 50][random.below(4) as usize];
        // 每段都比 100 ms 加两帧长，边界上丢掉的帧不影响结论。
        let span = 200 + random.below(400);
        let first = random.below(6) as usize;
        let pair = random.percent(50);
        let frames = film(&mon, step, |at, items| {
            let gone = first + (at / span) as usize;
            items[gone % 6] = Err(DIM);
            if pair {
                items[(gone + 3) % 6] = Err(DIM);
            }
            true
        });
        assert_eq!(whole(&mon, &frames), None, "第 {sample} 组");
        assert_eq!(read(&mon, &frames), Some(mon.stats), "第 {sample} 组");
    }
}

// 读错一位出界：一直出界、或只有首位没认出来，都不会当成读对，原因写明读成了多少和合法范围。
#[test]
fn a_misread_out_of_range_stays_unread() {
    let mut random = Random(13);
    let mut tried = 0;
    while tried < 600 {
        let level = [5, 9, 20][random.below(3) as usize];
        let mon = born(&mut random, Some(level));
        let item = random.below(6) as usize;
        let wrong = misread(&mut random, mon.stats[item]);
        let legal: Vec<_> = values(GAME, mon.species[0], mon.header, item).collect();
        if legal.contains(&wrong) {
            continue;
        }
        tried += 1;
        let frames = film(&mon, 17, |_, items| {
            items[item] = Ok(wrong);
            true
        });
        assert_eq!(read(&mon, &frames), None);
        let (low, high) = (legal.iter().min().unwrap(), legal.iter().max().unwrap());
        assert_eq!(
            vote(&mon, &frames).explain(),
            format!("{}读成 {wrong}，不是 {low}～{high} 内的合法值", NAMES[item])
        );
    }
}

/// 华蓝洞窟的一只派拉斯特，能力值有两位数和三位数。
fn parasect() -> Mon {
    Mon {
        species: [47],
        header: Header {
            nature: 6,
            level: 49,
            gender: 1,
        },
        stats: [118, 110, 96, 77, 97, 48],
    }
}

// 单项的稳定条件与整页相同：同一读数首末两帧至少相差 100 ms，差 1 ms 都不算，中间断一帧重新计时。
#[test]
fn every_item_needs_a_full_hold() {
    let mon = parasect();
    // 速度只在一段里读出，其余时间由防御轮空，所以整页规则始终不成立。
    for (first, last, broken, expected) in [
        (1000, 1099, None, false),
        (1000, 1100, None, true),
        (1000, 1150, Some(1050), false),
        (1000, 1151, Some(1050), true),
        (1000, 1000, None, false),
    ] {
        let frames = film(&mon, 1, |at, items| {
            if (first..=last).contains(&at) && Some(at) != broken {
                items[2] = Err(DIM);
            } else {
                items[5] = Err(DIM);
            }
            true
        });
        assert_eq!(whole(&mon, &frames), None);
        let expected = expected.then_some(mon.stats);
        assert_eq!(read(&mon, &frames), expected, "{first}～{last} {broken:?}");
    }
}

// 离开能力页、或出现不足四项的一帧之后，之前的读数全部作废，不能与之后的拼在一起。
#[test]
fn readings_never_join_across_a_page_change() {
    let mon = parasect();
    // 前半段读不出速度，后半段读不出防御。`readable` 是中间那一帧读得出的项数，`None` 表示不是能力页。
    for (readable, joined) in [
        (None, false),
        (Some(0), false),
        (Some(3), false),
        (Some(4), true),
        (Some(5), true),
    ] {
        let frames = film(&mon, 20, |at, items| {
            items[if at < 2500 { 5 } else { 2 }] = Err(DIM);
            if at == 2500 {
                let Some(readable) = readable else {
                    return false;
                };
                *items = std::array::from_fn(|item| {
                    if item < readable {
                        Ok(mon.stats[item])
                    } else {
                        Err(DIM)
                    }
                });
            }
            true
        });
        let expected = joined.then_some(mon.stats);
        assert_eq!(read(&mon, &frames), expected, "{readable:?}");
    }
    // 中途换成另一只，页面标志一直成立，也不能拼出一只不存在的宝可梦。
    let mut random = Random(14);
    for sample in 0..400 {
        let (one, two) = (born(&mut random, Some(49)), born(&mut random, Some(49)));
        let two = Mon {
            stats: std::array::from_fn(|item| {
                let iv = random.below(32) as usize;
                values(GAME, one.species[0], one.header, item)
                    .nth(iv)
                    .unwrap()
            }),
            ..two
        };
        let gone = [random.below(6) as usize, random.below(6) as usize];
        let frames = film(&one, 20, |at, items| {
            let late = usize::from(at >= 2500);
            if late == 1 {
                *items = two.stats.map(Ok);
            }
            items[gone[late]] = Err(DIM);
            true
        });
        let got = read(&one, &frames);
        assert!(
            got.is_none_or(|got| got == one.stats || got == two.stats),
            "第 {sample} 组 {got:?}"
        );
    }
}

// 同一项读出过两个数就不再可信。只有不合法、且正好少了首位的读数除外，先后次序不影响结论。
#[test]
fn contradicting_numbers_are_never_resolved() {
    let mon = parasect();
    for (item, other, kept) in [
        (0, 116, false),
        (0, 18, true),
        (0, 8, true),
        (0, 19, false),
        (3, 7, true),
        (3, 71, false),
        (5, 46, false),
        // 合法的 48 前面多认出一个百位，不知道哪个才对。
        (5, 148, false),
    ] {
        for from in [100, 4000] {
            let frames = film(&mon, 20, |at, items| {
                items[if at / 500 % 2 == 0 { 2 } else { 4 }] = Err(DIM);
                if (from..from + 40).contains(&at) {
                    items[item] = Ok(other);
                }
                true
            });
            let got = verdict(&mon, &frames);
            assert_eq!(got, kept.then_some(mon.stats), "{item} {other} {from}");
            if !kept {
                let reason = vote(&mon, &frames).explain();
                let (value, name) = (mon.stats[item], NAMES[item]);
                let text = match other {
                    148 => format!("{name}读成 148，不是"),
                    _ => format!("{name}先后读成 {value} 和 {other}"),
                };
                assert!(reason.contains(&text), "{reason}");
            }
        }
    }
}

// 各项单看都合法，但分属进化前后两个物种时，合起来不成立。
#[test]
fn six_items_must_belong_to_one_species() {
    let header = Header {
        nature: 0,
        level: 50,
        gender: 0,
    };
    let species = [41, 42];
    let most = |id, item| values(GAME, id, header, item).max().unwrap();
    let old: [u16; 6] = std::array::from_fn(|item| most(41, item));
    let new: [u16; 6] = std::array::from_fn(|item| most(42, item));
    let mut mixed = new;
    mixed[0] = old[0];
    for (stats, expected) in [(old, Some(41)), (new, Some(42)), (mixed, None)] {
        let mut votes = Votes::new(GAME, &species, header);
        for at in (0..1000).step_by(20) {
            let mut items = stats.map(Ok);
            items[if at < 500 { 2 } else { 4 }] = Err(DIM);
            votes.add(at, Some(items));
        }
        assert_eq!(votes.verdict(), expected.map(|id| (id, stats)));
    }
}

// 没有读数可说时也要给出原因，不留空。
#[test]
fn every_failure_has_a_reason() {
    let mon = parasect();
    let mut votes = Votes::new(GAME, &mon.species, mon.header);
    assert_eq!(votes.explain(), "画面不在能力页");
    votes.add(0, Some(mon.stats.map(Ok)));
    assert_eq!(votes.verdict(), None);
    assert!(votes.explain().contains("没有持续 100 毫秒"));
    let place = Place::Tens;
    for (flaw, text) in [
        (Flaw::Tie { place, score: 91 }, "HP十位有两个数字并列 91 分"),
        (Flaw::Zero { place }, "HP首位（十位）读成 0"),
    ] {
        let mut items = mon.stats.map(Ok);
        items[0] = Err(flaw);
        votes.add(20, Some(items));
        assert_eq!(votes.explain(), text);
    }
    votes.add(40, None);
    assert_eq!(votes.explain(), "画面不在能力页");
    let mut random = Random(15);
    for _ in 0..500 {
        let mon = born(&mut random, None);
        let frames = storm(&mut random, &mon, false);
        assert!(!vote(&mon, &frames).explain().is_empty());
    }
}
