//! 说明六项能力为什么没读出来：是哪一项、哪一位、差多少分，或读成了多少。
use super::{Flaw, Header, Place, StatItems, Unread};
use frlg_rng::{data, stats::stat_value};
use std::cmp::Reverse;

const NAMES: [&str; 6] = ["HP", "攻击", "防御", "特攻", "特防", "速度"];

/// 第 `item` 项读成 `value` 是否超出该物种在此等级和性格下、不计努力值的取值范围，合法时返回 `None`。
pub fn outside(game: &str, species: u16, header: Header, item: usize, value: u16) -> Option<Flaw> {
    let base = data::personal(species, Some(game)).stats[item];
    let nature = Some(usize::from(header.nature));
    let legal = |iv| stat_value(item, base, iv, 0, header.level, nature);
    if (0..=31).any(|iv| legal(iv) == value) {
        return None;
    }
    let range = (legal(0), legal(31));
    Some(Flaw::Outside { value, range })
}

/// 5 秒期限内每一帧的读数，按可能的物种分开记，次序与 `species` 相同。只记录，不影响读数。
///
/// 看到进化画面后有两个可能物种，同一帧先后按两者核对。取值范围不同，读对的数对另一种会出界，
/// 混在一起记就会把读对的一项说成读错。
pub(super) struct Notes {
    game: &'static str,
    species: Vec<u16>,
    header: Header,
    records: Vec<Record>,
    /// 最近一次六项都合法的读数，不论属于哪个物种。
    last: Option<[u16; 6]>,
    /// 六项都合法的前后两帧里，每一项首次变化时的两个数。两个数可能各只对一个物种合法，所以不分物种记。
    changed: [Option<(u16, u16)>; 6],
    /// 最近一帧是不是能力页。
    on_page: bool,
}

/// 按一个物种核对的记录。
#[derive(Clone, Default)]
struct Record {
    /// 每一项最近一次没读出来的原因。同一位一直不过门槛时是其中最高的一次。
    flaws: [Option<Flaw>; 6],
    /// 每一项先卡住的帧数。
    stuck: [usize; 6],
    /// 因出界而没读出来的帧数。真正的物种只在读错时才会出界。
    outside: usize,
    /// 已按该物种核对过且六项全符的帧数。
    full: usize,
}

impl Record {
    fn add(&mut self, item: usize, flaw: Flaw) {
        self.outside += usize::from(matches!(flaw, Flaw::Outside { .. }));
        self.stuck[item] += 1;
        self.flaws[item] = Some(highest(self.flaws[item], flaw));
    }

    /// SPEC-FRLG：进化可能被取消，先选出界帧少的，再选六项全符帧多的，最后比较核对深度。
    fn unlikely(&self) -> (usize, Reverse<usize>, Reverse<Option<usize>>) {
        let deepest = self.stuck.iter().rposition(|&frames| frames > 0);
        (self.outside, Reverse(self.full), Reverse(deepest))
    }
}

impl Notes {
    /// `species` 是可能的物种。
    pub(super) fn new(game: &'static str, species: &[u16], header: Header) -> Self {
        Self {
            game,
            species: species.to_vec(),
            header,
            records: vec![Record::default(); species.len()],
            last: None,
            changed: [None; 6],
            on_page: false,
        }
    }

    /// 记下一帧按第 `index` 个可能物种核对的结果。
    pub(super) fn add(&mut self, index: usize, read: Result<[u16; 6], Unread>) {
        self.on_page = read != Err(Unread::OtherPage);
        match read {
            Ok(stats) => {
                self.records[index].full += 1;
                for (item, old) in self.last.into_iter().flatten().enumerate() {
                    if old != stats[item] {
                        self.changed[item].get_or_insert((old, stats[item]));
                    }
                }
                self.last = Some(stats);
            }
            Err(Unread::Item(item, flaw)) => self.records[index].add(item, flaw),
            Err(Unread::OtherPage) => {}
        }
    }

    // 期限内出过问题的各项，卡住的帧数最多的在前。
    fn before(&self, record: &Record) -> String {
        let mut order = [0, 1, 2, 3, 4, 5];
        order.sort_by_key(|&item| Reverse(record.stuck[item]));
        let rows = order.into_iter().flat_map(|item| {
            let changed = self.changed[item].map(|(old, new)| format!("先后读成 {old} 和 {new}"));
            let texts = record.flaws[item].map(describe).into_iter().chain(changed);
            texts.map(move |text| format!("{}{text}", NAMES[item]))
        });
        rows.collect::<Vec<_>>().join("；")
    }

    /// 只凭期限内的记录说明原因，不再识图。每帧只知道先卡在哪一项，排在它后面的项读不读得出来不清楚。
    pub(super) fn window(&self) -> String {
        // 没有补读的一帧可核对，只能从记录里挑最像的物种。
        let record = self.records.iter().min_by_key(|record| record.unlikely());
        let before = record.map(|record| self.before(record)).unwrap_or_default();
        match (self.on_page, before.is_empty()) {
            // 读全过就说明到过能力页，只是没有出过问题的项可写。
            (false, true) if self.last.is_some() => "画面最后不在能力页".into(),
            (false, true) => "画面不在能力页".into(),
            (false, false) => format!("画面最后不在能力页，之前{before}"),
            (true, true) => "六项读数没有持续 100 毫秒".into(),
            (true, false) if self.last.is_some() => format!("时好时坏，{before}"),
            (true, false) => before,
        }
    }

    /// 由期限后补读的 `items` 说明原因，`None` 表示已不在能力页。
    ///
    /// 一直读不出来的项在补读的这一帧里必然也读不出来，因此以这一帧为准，再补上期限内的最高分。
    /// 这一帧说不出原因时，才列期限内的记录。两处都用同一物种的核对结果，
    /// 只有「先后读成」比较的是跨物种记录的六项全符帧。
    pub(super) fn explain(&mut self, items: Option<StatItems>) -> String {
        self.on_page = items.is_some();
        let Some(items) = items else {
            return self.window();
        };
        // 每个可能的物种各核对一遍，取不符的项最少的那一种来说明。
        let judged = self.species.iter().zip(&self.records).map(|(&id, record)| {
            let mut flaws = [None; 6];
            for (item, read) in items.into_iter().enumerate() {
                flaws[item] = match read {
                    Ok(value) => outside(self.game, id, self.header, item, value),
                    Err(flaw) => Some(highest(record.flaws[item], flaw)),
                };
            }
            (flaws, record)
        });
        let best = judged
            .min_by_key(|(flaws, record)| (flaws.iter().flatten().count(), record.unlikely()));
        let (now, before) = best
            .map(|(flaws, record)| (list(flaws), self.before(record)))
            .unwrap_or_default();
        if !now.is_empty() {
            now
        } else if !before.is_empty() {
            format!("时好时坏，{before}")
        } else {
            "六项读数没有持续 100 毫秒".into()
        }
    }
}

// 两次都是同一位不过门槛时取高的一次，便于判断差多少，否则取新的。
fn highest(old: Option<Flaw>, new: Flaw) -> Flaw {
    match (old, new) {
        (
            Some(Flaw::Low {
                place: at,
                best: old,
            }),
            Flaw::Low { place, best },
        ) if at == place => {
            let best = best.max(old);
            Flaw::Low { place, best }
        }
        _ => new,
    }
}

fn list(flaws: [Option<Flaw>; 6]) -> String {
    let rows = flaws.into_iter().zip(NAMES);
    let rows = rows.filter_map(|(flaw, name)| Some(format!("{name}{}", describe(flaw?))));
    rows.collect::<Vec<_>>().join("；")
}

fn describe(flaw: Flaw) -> String {
    let name = |place| match place {
        Place::Hundreds => "百位",
        Place::Tens => "十位",
        Place::Ones => "个位",
    };
    match flaw {
        Flaw::Low { place, best } => format!("{}最高只有 {best} 分", name(place)),
        Flaw::Tie { place, score } => format!("{}有两个数字并列 {score} 分", name(place)),
        Flaw::Zero { place } => format!("首位（{}）读成 0", name(place)),
        Flaw::Outside { value, range } => {
            format!("读成 {value}，不是 {}～{} 内的合法值", range.0, range.1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = "fr_nx2";

    // 还原期限内逐帧核对：遇首项失败换物种，六项全符即结束本帧。
    fn evolving(rows: &[[u16; 3]]) -> Notes {
        let header = Header {
            nature: 0,
            level: 47,
            gender: 0,
        };
        let species = [42, 169];
        let mut notes = Notes::new(GAME, &species, header);
        for &[hp, defense, speed] in rows {
            let stats = [hp, 90, defense, 74, 84, speed];
            for (index, &id) in species.iter().enumerate() {
                let failure = stats.iter().enumerate().find_map(|(item, &value)| {
                    outside(GAME, id, header, item, value).map(|flaw| Unread::Item(item, flaw))
                });
                notes.add(index, failure.map_or(Ok(stats), Err));
                if failure.is_none() {
                    break;
                }
            }
        }
        notes
    }

    #[test]
    fn full_frame_breaks_an_outside_tie() {
        let text = evolving(&[[135, 82, 99], [143, 82, 99]]).window();
        assert!(
            text.contains("HP读成 143") && !text.contains("速度"),
            "{text}"
        );
    }

    #[test]
    fn final_read_ties_use_the_window_record() {
        let text = evolving(&[[143, 82, 130]]).explain(Some([135, 90, 82, 74, 84, 130].map(Ok)));
        assert!(
            text.contains("HP读成 135") && !text.contains("速度"),
            "{text}"
        );
    }

    #[test]
    fn deepest_check_not_the_first_breaks_a_tie() {
        let text = evolving(&[[135, 89, 99], [137, 89, 99]]).window();
        assert!(
            text.contains("速度读成 99") && !text.contains("防御"),
            "{text}"
        );
    }

    fn low(best: i32) -> Flaw {
        let place = Place::Tens;
        Flaw::Low { place, best }
    }

    fn most(species: u16, header: Header) -> [u16; 6] {
        std::array::from_fn(|item| match outside(GAME, species, header, item, 9999) {
            Some(Flaw::Outside { range, .. }) => range.1,
            other => panic!("{other:?}"),
        })
    }

    // 有两个可能物种时，进化前后的取值范围不同。只有速度读不出来，读对的 HP 不能因为对另一种出界而被写出来。
    #[test]
    fn a_correct_item_is_never_blamed_for_the_other_species() {
        let header = Header {
            nature: 0,
            level: 47,
            gender: 0,
        };
        let species = [42, 169];
        for (truth, &id) in species.iter().enumerate() {
            let mut stats = most(id, header);
            // 进化前取最低的 HP，进化后取最高的，对另一种都出界，前提才成立。
            if truth == 0 {
                stats[0] = 127;
            }
            assert!(outside(GAME, species[1 - truth], header, 0, stats[0]).is_some());
            let speed = Err(low(72));
            // 逐帧按两个物种核对，都停在第一项不符的地方。读全的一帧里，真正的物种先读出就不再核对后一种。
            let check = |id: u16, good: bool| {
                for (item, value) in stats.into_iter().enumerate() {
                    if item == 5 && !good {
                        return Err(Unread::Item(5, low(72)));
                    }
                    if let Some(flaw) = outside(GAME, id, header, item, value) {
                        return Err(Unread::Item(item, flaw));
                    }
                }
                Ok(stats)
            };
            let mut notes = Notes::new(GAME, &species, header);
            for frame in 0..60 {
                for (index, &id) in species.iter().enumerate() {
                    let read = check(id, frame % 3 == 0);
                    notes.add(index, read);
                    if read.is_ok() {
                        break;
                    }
                }
            }
            // 不补读时也只写同一个物种的。
            assert_eq!(notes.window(), "时好时坏，速度十位最高只有 72 分");
            let mut explain = |items| notes.explain(items);
            let seen = "速度十位最高只有 72 分";
            assert_eq!(explain(Some(stats.map(Ok))), format!("时好时坏，{seen}"));
            assert_eq!(explain(None), format!("画面最后不在能力页，之前{seen}"));
            let mut items = stats.map(Ok);
            items[5] = speed;
            assert_eq!(explain(Some(items)), seen);
        }
    }

    // 一项在两个合法数之间来回跳时没有哪一帧读不出来，仍要写出是哪一项、哪两个数。
    #[test]
    fn an_item_jumping_between_legal_values_is_named() {
        let header = Header {
            nature: 6,
            level: 49,
            gender: 1,
        };
        let stats = [118, 110, 96, 77, 97, 48];
        for item in 0..6 {
            let mut other = stats;
            other[item] += 1;
            let mut notes = Notes::new(GAME, &[47], header);
            for frame in 0..20 {
                notes.add(0, Ok(if frame / 3 % 2 == 0 { stats } else { other }));
            }
            let (old, new) = (stats[item], other[item]);
            let seen = format!("{}先后读成 {old} 和 {new}", NAMES[item]);
            assert_eq!(notes.window(), format!("时好时坏，{seen}"));
            let mut explain = |items| notes.explain(items);
            assert_eq!(explain(Some(stats.map(Ok))), format!("时好时坏，{seen}"));
            assert_eq!(explain(None), format!("画面最后不在能力页，之前{seen}"));
        }
    }

    // 合法范围的两端各由个体值 0 和 31 算出，两端本身合法。派拉斯特 HP 在 49 级为 117～132，
    // 100 级为 230～261，后者每一点个体值都对应不同的数。
    #[test]
    fn the_legal_range_includes_both_ends() {
        for (level, range) in [(49, (117, 132)), (100, (230, 261))] {
            let header = Header {
                nature: 6,
                level,
                gender: 1,
            };
            for value in 100..300 {
                let legal = (range.0..=range.1).contains(&value);
                let expected = (!legal).then_some(Flaw::Outside { value, range });
                let got = outside(GAME, 47, header, 0, value);
                assert_eq!(got, expected, "{level} 级 {value}");
            }
        }
    }

    // 期限内的零星读数不能盖过真正的原因：六项都读得出，只是不属于同一个物种。
    #[test]
    fn a_stray_low_score_never_hides_the_real_cause() {
        let header = Header {
            nature: 0,
            level: 50,
            gender: 0,
        };
        let (old, new) = (most(41, header), most(42, header));
        let mut mixed = new;
        mixed[0] = old[0];
        let mut notes = Notes::new(GAME, &[41, 42], header);
        for index in 0..2 {
            notes.add(index, Err(Unread::Item(5, low(84))));
        }
        let text = notes.explain(Some(mixed.map(Ok)));
        assert!(
            text.starts_with(&format!("HP读成 {}，不是", old[0])),
            "{text}"
        );
        assert!(!text.contains('；'), "{text}");
    }

    // 最后一帧已离开能力页时，之前一直读不出来的那一位仍要写出来。
    #[test]
    fn leaving_the_page_keeps_what_was_seen() {
        let header = Header {
            nature: 6,
            level: 49,
            gender: 1,
        };
        let stats = [118, 110, 96, 77, 97, 48];
        let explain = |notes: &mut Notes, items| notes.explain(items);
        let mut notes = Notes::new(GAME, &[47], header);
        notes.add(0, Err(Unread::OtherPage));
        assert_eq!(explain(&mut notes, None), "画面不在能力页");
        assert_eq!(
            explain(&mut notes, Some(stats.map(Ok))),
            "六项读数没有持续 100 毫秒"
        );
        // 同一位取最高的一次，先后次序无关。
        for scores in [[72, 60, 70], [60, 70, 72]] {
            let mut notes = Notes::new(GAME, &[47], header);
            for best in scores {
                notes.add(0, Err(Unread::Item(1, low(best))));
            }
            let seen = "攻击十位最高只有 72 分";
            let left = format!("画面最后不在能力页，之前{seen}");
            assert_eq!(explain(&mut notes, None), left);
            let ok = Some(stats.map(Ok));
            assert_eq!(explain(&mut notes, ok), format!("时好时坏，{seen}"));
            let mut items = stats.map(Ok);
            items[1] = Err(low(50));
            items[4] = Err(Flaw::Tie {
                place: Place::Ones,
                score: 91,
            });
            let both = format!("{seen}；特防个位有两个数字并列 91 分");
            assert_eq!(explain(&mut notes, Some(items)), both);
        }
        let mut items = stats.map(Ok);
        items[0] = Err(Flaw::Zero { place: Place::Tens });
        assert_eq!(explain(&mut notes, Some(items)), "HP首位（十位）读成 0");
    }

    // 不补读时按卡住的帧数从多到少列，一直读不出来的排在零星一两帧的前面，也不说成时好时坏。
    #[test]
    fn the_window_lists_the_most_frequent_item_first() {
        let header = Header {
            nature: 6,
            level: 49,
            gender: 1,
        };
        let mut notes = Notes::new(GAME, &[47], header);
        assert_eq!(notes.window(), "画面不在能力页");
        for frame in 0..50 {
            let (item, best) = if frame % 25 == 24 { (0, 84) } else { (5, 72) };
            notes.add(0, Err(Unread::Item(item, low(best))));
        }
        let seen = "速度十位最高只有 72 分；HP十位最高只有 84 分";
        assert_eq!(notes.window(), seen);
        notes.add(0, Err(Unread::OtherPage));
        assert_eq!(notes.window(), format!("画面最后不在能力页，之前{seen}"));
    }

    // 低等级进化时，跳动的两个数可能各只对一个物种合法，仍要写出是哪一项，离开能力页后也一样。
    #[test]
    fn a_jump_between_two_species_is_still_named() {
        let header = Header {
            nature: 0,
            level: 47,
            gender: 0,
        };
        let species = [42, 169];
        // 只有 HP 在变，两个数各是一个物种独有的。其余五项不参与核对。
        let (mut old, mut new) = (most(42, header), most(42, header));
        (old[0], new[0]) = (127, 151);
        let mut notes = Notes::new(GAME, &species, header);
        for frame in 0..40 {
            let stats = if frame / 3 % 2 == 0 { old } else { new };
            for (index, &id) in species.iter().enumerate() {
                let flaw = outside(GAME, id, header, 0, stats[0]);
                let read = flaw.map_or(Ok(stats), |flaw| Err(Unread::Item(0, flaw)));
                notes.add(index, read);
                if read.is_ok() {
                    break;
                }
            }
        }
        let seen = "HP先后读成 127 和 151";
        assert_eq!(notes.window(), format!("时好时坏，{seen}"));
        assert_eq!(
            notes.explain(None),
            format!("画面最后不在能力页，之前{seen}")
        );
        // 一直读全、只是没有满 100 ms 就离开时，也不能说成从没到过能力页。
        let mut notes = Notes::new(GAME, &species, header);
        notes.add(0, Ok(old));
        notes.add(0, Err(Unread::OtherPage));
        assert_eq!(notes.window(), "画面最后不在能力页");
    }
}
