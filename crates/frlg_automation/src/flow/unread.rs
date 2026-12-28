//! 说明六项能力为什么没读出来：是哪一项、哪一位、差多少分，或读成了多少。
use super::{Flaw, Header, Place, StatItems, Unread};
use frlg_rng::{data, stats::stat_value};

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

/// 5 秒期限内每一帧先卡在哪一项。只记录，不影响读数。
#[derive(Default)]
pub(super) struct Notes {
    /// 每一项最近一次的原因。同一位一直不过门槛时是其中最高的一次。
    flaws: [Option<Flaw>; 6],
}

impl Notes {
    pub(super) fn add(&mut self, unread: Unread) {
        if let Unread::Item(item, flaw) = unread {
            self.flaws[item] = Some(highest(self.flaws[item], flaw));
        }
    }

    /// 由期限后补读的 `items` 说明原因，`None` 表示已不在能力页。`species` 是可能的物种。
    ///
    /// 一直读不出来的项在补读的这一帧里必然也读不出来，因此以这一帧为准，再补上期限内的最高分。
    /// 这一帧恰好说不出原因时，才列期限内先卡住的几项。
    pub(super) fn explain(
        &self,
        game: &str,
        species: &[u16],
        header: Header,
        items: Option<StatItems>,
    ) -> String {
        let before = list(self.flaws);
        let Some(items) = items else {
            return match before.is_empty() {
                true => "画面不在能力页".into(),
                false => format!("画面最后不在能力页，之前{before}"),
            };
        };
        // 每个可能的物种各核对一遍，取不符的项最少的那一种来说明。
        let judged = species.iter().map(|&id| {
            let mut flaws = [None; 6];
            for (item, read) in items.into_iter().enumerate() {
                flaws[item] = match read {
                    Ok(value) => outside(game, id, header, item, value),
                    Err(flaw) => Some(highest(self.flaws[item], flaw)),
                };
            }
            flaws
        });
        let now = judged
            .min_by_key(|flaws| flaws.iter().flatten().count())
            .map(list)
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
        let mut notes = Notes::default();
        notes.add(Unread::Item(5, low(84)));
        let text = notes.explain(GAME, &[41, 42], header, Some(mixed.map(Ok)));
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
        let explain = |notes: &Notes, items| notes.explain(GAME, &[47], header, items);
        let mut notes = Notes::default();
        notes.add(Unread::OtherPage);
        assert_eq!(explain(&notes, None), "画面不在能力页");
        assert_eq!(
            explain(&notes, Some(stats.map(Ok))),
            "六项读数没有持续 100 毫秒"
        );
        // 同一位取最高的一次，先后次序无关。
        for scores in [[72, 60, 70], [60, 70, 72]] {
            let mut notes = Notes::default();
            for best in scores {
                notes.add(Unread::Item(1, low(best)));
            }
            let seen = "攻击十位最高只有 72 分";
            let left = format!("画面最后不在能力页，之前{seen}");
            assert_eq!(explain(&notes, None), left);
            let ok = Some(stats.map(Ok));
            assert_eq!(explain(&notes, ok), format!("时好时坏，{seen}"));
            let mut items = stats.map(Ok);
            items[1] = Err(low(50));
            items[4] = Err(Flaw::Tie {
                place: Place::Ones,
                score: 91,
            });
            let both = format!("{seen}；特防个位有两个数字并列 91 分");
            assert_eq!(explain(&notes, Some(items)), both);
        }
        let mut items = stats.map(Ok);
        items[0] = Err(Flaw::Zero { place: Place::Tens });
        assert_eq!(explain(&notes, Some(items)), "HP首位（十位）读成 0");
    }
}
