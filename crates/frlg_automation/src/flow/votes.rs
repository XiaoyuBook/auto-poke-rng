//! 能力页六项读数的逐项表决：每一项各自取稳定读数，最后一起核对取值范围。
use super::{Flaw, Header, Place, port::StatItems};
use frlg_rng::{data, stats::stat_value};

const NAMES: [&str; 6] = ["HP", "攻击", "防御", "特攻", "特防", "速度"];

/// 同一读数至少持续的毫秒数，与整页读数相同。
const HOLD_MS: u64 = 100;

/// 每一帧至少要读出的项数。任意两帧因此至少有两项同时读出，可以互相核对。
const QUORUM: usize = 4;

// 这一项在这个等级和性格下全部合法值，按个体值 0～31 排列，允许重复。
fn values(game: &str, species: u16, header: Header, item: usize) -> impl Iterator<Item = u16> {
    let base = data::personal(species, Some(game)).stats[item];
    let nature = Some(usize::from(header.nature));
    (0..=31).map(move |iv| stat_value(item, base, iv, 0, header.level, nature))
}

/// 六项能力是否都在该物种在此等级和性格下、不计努力值的取值范围内。
pub fn legal_stats(game: &str, species: u16, header: Header, stats: [u16; 6]) -> bool {
    (0..6).all(|item| values(game, species, header, item).any(|value| value == stats[item]))
}

/// 六项都合法的首个物种。
pub(super) fn fits(
    game: &str,
    species: &[u16],
    header: Header,
    stats: [u16; 6],
) -> Option<(u16, [u16; 6])> {
    let mut species = species.iter().copied();
    let id = species.find(|&id| legal_stats(game, id, header, stats))?;
    Some((id, stats))
}

// `short` 是 `long` 去掉一位或几位首位后的样子。首位没过门槛时会读成这样，例如 118 读成 18。
fn tail(short: u16, long: u16) -> bool {
    [10, 100]
        .iter()
        .any(|&unit| short < unit && long >= unit && long % unit == short)
}

/// 一项连续多帧的读数。
#[derive(Clone, Copy, Default)]
struct Track {
    /// 上一帧的读数和它开始出现的采集毫秒。
    run: Option<(u16, u64)>,
    /// 最近一个持续够 [`HOLD_MS`] 的读数。
    stable: Option<u16>,
}

impl Track {
    // 中间有一帧没读出来或读成别的数，就要重新计时。
    fn add(&mut self, at: u64, value: Option<u16>) {
        let Some(value) = value else {
            self.run = None;
            return;
        };
        match self.run {
            Some((last, since)) if last == value => {
                if at - since >= HOLD_MS {
                    self.stable = Some(value);
                }
            }
            _ => self.run = Some((value, at)),
        }
    }
}

/// SPEC-FRLG：一次读能力页的逐项表决。六项不必在同一帧读出，下面几条全部成立才算读出：
///
/// 1. 每一项都有一段连续的帧读成同一个合法值，首末两帧的采集时刻至少相差 100 ms。中间有一帧
///    没读出来或读成别的数就重新计时。单项的条件与整页读数相同。
/// 2. 这些帧都在同一段能力页里。有一帧不是能力页，之前的读数全部作废。
/// 3. 这些帧之间每一帧都至少读出四项。任意两帧至少有两项同时读出，配合第 4 条，不会把两只宝可梦
///    的读数拼在一起。不足四项的一帧可能是翻页或动画，之前够不够稳定都重新计时。
/// 4. 这一段能力页里，每一项从头到尾没有读出过第二个数。唯一的例外是首位没认出来的读数，
///    它必须不合法，且正好是另一读数去掉首位的样子，此时只认完整的那个数。
/// 5. 六项一起属于同一个物种在此等级和性格下的取值范围。
///
/// 任何一条不成立都仍是没读出来。
pub(super) struct Votes<'a> {
    game: &'a str,
    species: &'a [u16],
    header: Header,
    /// 参加表决的读数。
    solid: [Track; 6],
    /// 同一段能力页里的全部读数，只用来说明原因。
    all: [Track; 6],
    /// 每一项读到过的最完整的数，含不合法的。
    seen: [Option<u16>; 6],
    /// 每一项先后读出的两个互相矛盾的数。
    clash: [Option<(u16, u16)>; 6],
    /// 每一项最近一次没读出来的原因。
    flaws: [Option<Flaw>; 6],
    /// 最近一帧是不是能力页。
    on_page: bool,
}

impl<'a> Votes<'a> {
    /// `species` 是可能的物种。
    pub(super) fn new(game: &'a str, species: &'a [u16], header: Header) -> Self {
        Self {
            game,
            species,
            header,
            solid: Default::default(),
            all: Default::default(),
            seen: [None; 6],
            clash: [None; 6],
            flaws: [None; 6],
            on_page: false,
        }
    }

    /// 记下 `at` 毫秒采集的一帧，`items` 为 `None` 表示不是能力页。帧要按采集时刻递增。
    pub(super) fn add(&mut self, at: u64, items: Option<StatItems>) {
        let Some(items) = items else {
            *self = Self::new(self.game, self.species, self.header);
            return;
        };
        self.on_page = true;
        let items: [_; 6] = std::array::from_fn(|item| {
            let value = items[item]?;
            self.remember(item, value);
            match self.range(item, value) {
                Some(range) => Err(Flaw::Outside { value, range }),
                None => Ok(value),
            }
        });
        if items.iter().flatten().count() < QUORUM {
            self.solid = Default::default();
        }
        for (item, read) in items.into_iter().enumerate() {
            self.solid[item].add(at, read.ok());
            self.all[item].add(at, read.ok());
            if let Err(flaw) = read {
                self.flaws[item] = Some(match (self.flaws[item], flaw) {
                    // 一直不过门槛时报告其中最高的一次，便于判断差多少。
                    (
                        Some(Flaw::Low { place, best }),
                        Flaw::Low {
                            place: now,
                            best: new,
                        },
                    ) if place == now => Flaw::Low {
                        place,
                        best: best.max(new),
                    },
                    _ => flaw,
                });
            }
        }
    }

    fn remember(&mut self, item: usize, value: u16) {
        match self.seen[item] {
            Some(old) if old == value || tail(value, old) => {}
            Some(old) if !tail(old, value) => {
                self.clash[item].get_or_insert((old, value));
            }
            _ => self.seen[item] = Some(value),
        }
    }

    // 不合任何一个可能物种时，返回合法值的下限和上限。
    fn range(&self, item: usize, value: u16) -> Option<(u16, u16)> {
        let mut range = (u16::MAX, 0);
        for &id in self.species {
            for legal in values(self.game, id, self.header, item) {
                if legal == value {
                    return None;
                }
                range = (range.0.min(legal), range.1.max(legal));
            }
        }
        Some(range)
    }

    /// 到期限时的结论，返回相符的物种和六项数值。
    pub(super) fn verdict(&self) -> Option<(u16, [u16; 6])> {
        let mut stats = [0; 6];
        for (item, value) in stats.iter_mut().enumerate() {
            let stable = self.solid[item].stable;
            if self.clash[item].is_some() || stable != self.seen[item] {
                return None;
            }
            *value = stable?;
        }
        fits(self.game, self.species, self.header, stats)
    }

    /// 说明没有结论的原因，写明是哪一项、哪一位。
    pub(super) fn explain(&self) -> String {
        if !self.on_page {
            return "画面不在能力页".into();
        }
        let list = |pick: &dyn Fn(usize) -> Option<String>| {
            let rows = (0..6).filter_map(|item| Some(format!("{}{}", NAMES[item], pick(item)?)));
            rows.collect::<Vec<_>>().join("；")
        };
        let why = |item: usize| self.flaws[item].map(describe);
        // 先列矛盾的和一直没有稳定读数的，时好时坏的几项只在没有别的原因时才列。
        let mut text = list(&|item| match self.clash[item] {
            Some((old, new)) => Some(format!("先后读成 {old} 和 {new}")),
            None if self.all[item].stable.is_none() => why(item),
            None => None,
        });
        if text.is_empty() {
            text = list(&why);
        }
        if text.is_empty() {
            text = format!("读数没有持续 {HOLD_MS} 毫秒，或六项不属于同一物种");
        }
        text
    }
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
mod tests;
