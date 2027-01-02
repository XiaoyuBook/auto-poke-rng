//! 给定发生器状态，算出这时触发遭遇会得到什么个体。
//!
//! 四类遭遇（定点、明雷、草丛暗雷、钓鱼）共用入场前的消耗、个体内层和证章，差别在中间的取数。
//! 取数的次序就是游戏的次序，换一步后面全错，由 `tests/vectors_overworld.rs` 对照 owoow 守住。

use std::{fmt, num::NonZeroU32};

use crate::{
    encounter::{
        self, Area, GenderRatio, SlotTable, Species, StaticEncounter, Type, Weather, WildKind,
    },
    environment::{Approach, RainTicks, rain},
    mark::{Mark, MarkRoller},
    observe::{Motion, motion_at},
    prng::{State, Xoroshiro128Plus},
    profile::Profile,
};

/// 性格的英文键，下标就是 `next_int(25)` 的取值。
pub const NATURES: [&str; 25] = [
    "Hardy", "Lonely", "Brave", "Adamant", "Naughty", "Bold", "Docile", "Relaxed", "Impish", "Lax",
    "Timid", "Hasty", "Serious", "Jolly", "Naive", "Modest", "Mild", "Quiet", "Bashful", "Rash",
    "Calm", "Gentle", "Sassy", "Careful", "Quirky",
];

/// 队首宝可梦的特性对旷野遭遇的影响。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeadAbility {
    #[default]
    NoEffect,
    IncreaseEncounterRate,
    DecreaseEncounterRate,
    Synchronize,
    CuteCharm,
    /// 吸引这一属性的宝可梦。
    TypePulling(Type),
    IncreaseItemRate,
}

impl LeadAbility {
    /// 有影响的全部特性，键与中文名表相同。
    pub const ABILITIES: [(&str, Self); 17] = [
        ("Illuminate", Self::IncreaseEncounterRate),
        ("Arena Trap", Self::IncreaseEncounterRate),
        ("No Guard", Self::IncreaseEncounterRate),
        ("Stench", Self::DecreaseEncounterRate),
        ("Quick Feet", Self::DecreaseEncounterRate),
        ("White Smoke", Self::DecreaseEncounterRate),
        ("Infiltrator", Self::DecreaseEncounterRate),
        ("Synchronize", Self::Synchronize),
        ("Cute Charm", Self::CuteCharm),
        ("Magnet Pull", Self::TypePulling(Type::Steel)),
        ("Lightning Rod", Self::TypePulling(Type::Electric)),
        ("Static", Self::TypePulling(Type::Electric)),
        ("Flash Fire", Self::TypePulling(Type::Fire)),
        ("Storm Drain", Self::TypePulling(Type::Water)),
        ("Harvest", Self::TypePulling(Type::Grass)),
        ("Super Luck", Self::IncreaseItemRate),
        ("Compound Eyes", Self::IncreaseItemRate),
    ];

    /// 特性没有影响，或者键写错了，都返回 `None`。
    pub fn from_ability(key: &str) -> Option<Self> {
        let found = Self::ABILITIES.iter().find(|(ability, _)| *ability == key);
        found.map(|(_, effect)| *effect)
    }

    /// 草丛暗雷已经失败 `failed_steps` 步之后，下一步的遭遇率（百分数）。
    pub fn hidden_encounter_rate(self, failed_steps: u32) -> u32 {
        let rate = failed_steps.saturating_add(1).saturating_mul(22).min(100);
        match self {
            Self::IncreaseEncounterRate => (rate << 1).min(100),
            Self::DecreaseEncounterRate => rate >> 3,
            _ => rate,
        }
    }
}

/// 同种宝可梦的累计击败数对气场的影响。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrilliantOdds {
    /// 出气场的概率，以千分之一计。
    pub per_mille: u32,
    /// 出了气场时多判定几次闪光。
    pub extra_shiny_rolls: u32,
}

impl BrilliantOdds {
    pub fn of(kos: u16) -> Self {
        let (per_mille, extra_shiny_rolls) = match kos {
            500.. => (30, 6),
            300.. => (30, 5),
            200.. => (30, 4),
            100.. => (30, 3),
            50.. => (25, 2),
            20.. => (20, 1),
            1.. => (15, 1),
            0 => (0, 0),
        };
        Self {
            per_mille,
            extra_shiny_rolls,
        }
    }
}

/// 图鉴推荐的四个格子，空格为 `None`。物种不在当前遭遇表里也要照实填：只要有一格不空，
/// 游戏就会多取一次随机数。
pub type DexRecommendation = [Option<&'static Species>; 4];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Static {
        /// 定点表里的物种键。同一张表里不重复。
        species: String,
    },
    Symbol {
        recommended: DexRecommendation,
        /// 目标物种的累计击败数。
        kos: u16,
    },
    Hidden {
        recommended: DexRecommendation,
    },
    Fishing {
        recommended: DexRecommendation,
        kos: u16,
    },
}

/// 一次计算或搜索的全部前提。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub profile: Profile,
    pub lead: LeadAbility,
    /// 遭遇表里的区域键。
    pub area: String,
    pub weather: Weather,
    pub approach: Approach,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// 这个版本的该类遭遇表里没有这个区域。
    UnknownArea,
    /// 该区域不会出现这种天气，或这种天气下没有这类遭遇。
    NoEncounters,
    /// 定点表里没有这个物种。
    SpeciesNotHere,
}

impl fmt::Display for SetupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnknownArea => "没有这个区域",
            Self::NoEncounters => "该区域在这种天气下没有这类遭遇",
            Self::SpeciesNotHere => "该区域在这种天气下没有这只定点宝可梦",
        })
    }
}

impl std::error::Error for SetupError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shiny {
    None,
    Star,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gender {
    Genderless,
    Male,
    Female,
    /// 迷人之躯生效，与队首的性别相反。
    OppositeOfLead,
}

/// 算出来的一只宝可梦。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// 计算的起点，即关菜单之前的状态。
    pub state: State,
    /// 入场前消耗的推进数。暗雷走步消耗的不算在内。
    pub jump: u32,
    /// 草丛暗雷走到第几步遇敌，从 1 起。其他类型为 `None`。
    pub step: Option<u32>,
    pub species: &'static Species,
    pub level: u8,
    pub shiny: Shiny,
    pub gender: Gender,
    /// [`NATURES`] 的下标。队首是同步时与队首相同，为 `None`。
    pub nature: Option<u8>,
    /// [`Species::abilities`] 的下标。
    pub ability: u8,
    /// 定点不判定持有物，恒为 `None`。
    pub item: Option<&'static str>,
    pub ec: u32,
    pub pid: u32,
    /// 依次为 HP、攻击、防御、特攻、特防、速度。
    pub ivs: [u8; 6],
    /// 体型，0 到 255。
    pub height: u8,
    pub mark: Option<Mark>,
    /// 是否有气场。定点和暗雷没有这项判定，为 `None`。
    pub brilliant: Option<bool>,
    /// 气场附带的蛋招式，[`Species::egg_moves`] 的下标。
    pub egg_move: Option<u8>,
}

impl Frame {
    /// 从这个状态再推进一次时看到的动作。
    pub fn motion(&self) -> Motion {
        motion_at(self.state)
    }
}

/// 校验过的 [`Setup`]，查表的结果已经备好。
#[derive(Clone, Debug)]
pub struct Generator {
    weather: Weather,
    approach: Approach,
    lead: LeadAbility,
    tsv: u16,
    shiny_rolls: u32,
    marks: MarkRoller,
    encounter: Encounter,
}

#[derive(Clone, Debug)]
enum Encounter {
    Static(&'static StaticEncounter),
    Wild(Wild),
}

#[derive(Clone, Debug)]
struct Wild {
    kind: WildKind,
    table: &'static SlotTable,
    /// 表里属性与队首特性相符的条目，每个条目一项，不按槽位宽度加权。没有吸引特性时为空。
    pulled: Vec<&'static Species>,
    /// 四个推荐位在表里对应的物种，空位和不在表里的为 `None`。四格全空时整个为 `None`。
    recommended: Option<DexRecommendation>,
    /// 暗雷没有气场判定。
    brilliant: Option<BrilliantOdds>,
}

/// 外层取数定下来的部分，其余由内层发生器决定。
struct Outline {
    step: Option<u32>,
    species: &'static Species,
    level: u8,
    shiny: bool,
    gender: Gender,
    nature: Option<u8>,
    ability: u8,
    item: Option<&'static str>,
    guaranteed_ivs: u8,
    brilliant: Option<bool>,
    egg_move: Option<u8>,
}

impl Generator {
    pub fn new(setup: &Setup) -> Result<Self, SetupError> {
        let Setup {
            profile,
            lead,
            weather,
            approach,
            ..
        } = *setup;
        let wild = |kind, recommended: &DexRecommendation, kos: Option<u16>| {
            let areas = encounter::wild_areas(profile.version, kind);
            let table = find_table(areas, setup)?;
            Ok(Encounter::Wild(Wild {
                kind,
                table,
                pulled: match lead {
                    LeadAbility::TypePulling(pulled) => table
                        .slots
                        .iter()
                        .map(|slot| slot.species)
                        .filter(|species| species.types.contains(&pulled))
                        .collect(),
                    _ => Vec::new(),
                },
                recommended: recommended.iter().any(Option::is_some).then(|| {
                    recommended.map(|wanted| {
                        let mut present = table.slots.iter().map(|slot| slot.species);
                        present.find(|species| Some(species.dev_id) == wanted.map(|w| w.dev_id))
                    })
                }),
                brilliant: kos.map(BrilliantOdds::of),
            }))
        };
        let encounter = match &setup.target {
            Target::Static { species } => {
                let table = find_table(encounter::static_areas(profile.version), setup)?;
                let found = table.iter().find(|entry| entry.species.key == species);
                Encounter::Static(found.ok_or(SetupError::SpeciesNotHere)?)
            }
            Target::Symbol { recommended, kos } => wild(WildKind::Symbol, recommended, Some(*kos))?,
            Target::Hidden { recommended } => wild(WildKind::Hidden, recommended, None)?,
            Target::Fishing { recommended, kos } => {
                wild(WildKind::Fishing, recommended, Some(*kos))?
            }
        };
        let fishing = matches!(setup.target, Target::Fishing { .. });
        Ok(Self {
            weather,
            approach,
            lead,
            tsv: profile.tsv(),
            shiny_rolls: if profile.shiny_charm { 3 } else { 1 },
            marks: MarkRoller::new(profile.mark_charm, weather, fishing),
            encounter,
        })
    }

    /// 在 `state` 上走完入场前的步骤并触发遭遇，得到的个体。不做筛选。
    pub fn generate(&self, state: State) -> Frame {
        let mut rng = Xoroshiro128Plus::new(state);
        let jump = self.approach.apply(self.weather, &mut rng);
        let outline = match &self.encounter {
            Encounter::Static(entry) => self.static_outline(entry, &mut rng),
            Encounter::Wild(wild) => self.wild_outline(wild, &mut rng),
        };
        let inner = Individual::from_seed(rng.next() as u32, outline.guaranteed_ivs);
        let pid = inner.adjusted_pid(outline.shiny, self.tsv);
        let mark = self.marks.roll(&mut rng);
        Frame {
            state,
            jump,
            step: outline.step,
            species: outline.species,
            level: outline.level,
            shiny: match shiny_xor(pid, self.tsv) {
                0 => Shiny::Square,
                1..16 => Shiny::Star,
                _ => Shiny::None,
            },
            gender: outline.gender,
            nature: outline.nature,
            ability: outline.ability,
            item: outline.item,
            ec: inner.ec,
            pid,
            ivs: inner.ivs,
            height: inner.height,
            mark,
            brilliant: outline.brilliant,
            egg_move: outline.egg_move,
        }
    }

    fn static_outline(&self, entry: &StaticEncounter, rng: &mut Xoroshiro128Plus) -> Outline {
        let lead_roll = rng.roll::<100>();
        // 各字段按取数的次序求值。
        let shiny = !entry.shiny_locked && self.roll_shiny(self.shiny_rolls, rng);
        let gender = self.roll_gender(entry.species, entry.gender_locked, lead_roll, rng);
        let nature = self.roll_nature(rng);
        let ability = entry.locked_ability.unwrap_or_else(|| roll_ability(rng));
        Outline {
            step: None,
            species: entry.species,
            level: entry.level,
            shiny,
            gender,
            nature,
            ability,
            item: None,
            guaranteed_ivs: entry.guaranteed_ivs,
            brilliant: None,
            egg_move: None,
        }
    }

    fn wild_outline(&self, wild: &Wild, rng: &mut Xoroshiro128Plus) -> Outline {
        if wild.kind == WildKind::Symbol {
            // 出现的朝向与位置。
            rng.roll::<361>();
            rng.next();
        }
        let (lead_roll, step) = match wild.kind {
            WildKind::Hidden => {
                let (lead_roll, step) = self.walk_until_encounter(rng);
                (lead_roll, Some(step))
            }
            WildKind::Symbol | WildKind::Fishing => (rng.roll::<100>(), None),
        };
        let species = wild.pick_species(lead_roll, rng);
        let SlotTable {
            min_level,
            max_level,
            ..
        } = *wild.table;
        let mut level = min_level;
        // 等级固定时不取数；`next_int(1)` 会白白推进一次，不能拿来代替。
        if max_level > min_level {
            let span = NonZeroU32::MIN.saturating_add(u32::from(max_level - min_level));
            level += rng.next_int(span).0 as u8;
        }
        // 游戏在这里判定过一次证章又丢掉了。它消耗几次取决于结果，要完整走一遍。
        self.marks.roll(rng);

        let brilliant = wild
            .brilliant
            .map(|odds| (rng.roll::<1000>() < odds.per_mille).then_some(odds));
        let extra = brilliant.flatten().map_or(0, |odds| odds.extra_shiny_rolls);
        let shiny = self.roll_shiny(self.shiny_rolls + extra, rng);
        let gender = self.roll_gender(species, false, lead_roll, rng);
        let nature = self.roll_nature(rng);
        let ability = roll_ability(rng);
        let item = self.roll_item(species, rng);
        let (mut guaranteed_ivs, mut egg_move) = (0, None);
        if brilliant.flatten().is_some() {
            level = max_level;
            guaranteed_ivs = 2 + rng.roll::<2>() as u8;
            // 恰好一个蛋招式时 owoow 既不取数也不给招式，这里照做。真机行为没有依据。
            if species.egg_moves.len() > 1 {
                let count = NonZeroU32::new(species.egg_moves.len() as u32).unwrap();
                egg_move = Some(rng.next_int(count).0 as u8);
            }
        }
        Outline {
            step,
            species,
            level,
            shiny,
            gender,
            nature,
            ability,
            item,
            guaranteed_ivs,
            brilliant: brilliant.map(|odds| odds.is_some()),
            egg_move,
        }
    }

    /// 在草丛里逐步判定，直到遇敌。返回最后一步的队首判定值和步数。
    fn walk_until_encounter(&self, rng: &mut Xoroshiro128Plus) -> (u32, u32) {
        let mut failed_steps = 0;
        loop {
            let lead_roll = rng.roll::<100>();
            if rng.roll::<100>() < self.lead.hidden_encounter_rate(failed_steps) {
                return (lead_roll, failed_steps + 1);
            }
            failed_steps += 1;
            if self.approach.rain.is_some() {
                let ticks = RainTicks::of(self.weather, self.approach.fly.is_some());
                rain(rng, ticks.hidden_step_fail);
            }
        }
    }

    fn roll_shiny(&self, rolls: u32, rng: &mut Xoroshiro128Plus) -> bool {
        // 命中即停，后面的次数不再取数。
        (0..rolls).any(|_| shiny_xor(rng.next() as u32, self.tsv) < 16)
    }

    fn roll_gender(
        &self,
        species: &Species,
        locked: bool,
        lead_roll: u32,
        rng: &mut Xoroshiro128Plus,
    ) -> Gender {
        let charmed = self.lead == LeadAbility::CuteCharm && lead_roll < 66;
        let mixed = if locked {
            Gender::Male
        } else if charmed {
            Gender::OppositeOfLead
        } else if rng.roll::<2>() == 0 {
            Gender::Female
        } else {
            Gender::Male
        };
        // 性别固定的物种照样取数，只是不看结果。
        match species.gender_ratio {
            GenderRatio::Genderless => Gender::Genderless,
            GenderRatio::MaleOnly => Gender::Male,
            GenderRatio::FemaleOnly => Gender::Female,
            GenderRatio::Mixed => mixed,
        }
    }

    fn roll_nature(&self, rng: &mut Xoroshiro128Plus) -> Option<u8> {
        let nature = rng.roll::<25>() as u8;
        (self.lead != LeadAbility::Synchronize).then_some(nature)
    }

    fn roll_item(&self, species: &Species, rng: &mut Xoroshiro128Plus) -> Option<&'static str> {
        let [common, rare] = species.held_items;
        // 两槽相同（包括都空）时不取数。
        if common == rare {
            return common;
        }
        let boosted = self.lead == LeadAbility::IncreaseItemRate;
        let (common_below, rare_below) = if boosted { (60, 80) } else { (50, 55) };
        match rng.roll::<100>() {
            roll if roll < common_below => common,
            roll if roll < rare_below => rare,
            _ => None,
        }
    }
}

impl Wild {
    fn pick_species(&self, lead_roll: u32, rng: &mut Xoroshiro128Plus) -> &'static Species {
        if lead_roll >= 49
            && let Some(count) = NonZeroU32::new(self.pulled.len() as u32)
        {
            // 只有一个候选时不取数。
            let index = if count == NonZeroU32::MIN {
                0
            } else {
                rng.next_int(count).0
            };
            return self.pulled[index as usize];
        }
        // 没设推荐也要取这一次。
        if rng.roll::<100>() < 50
            && let Some(recommended) = &self.recommended
            && let Some(species) = recommended[rng.roll::<4>() as usize]
        {
            return species;
        }
        self.table.species_at(rng.roll::<100>() as u8)
    }
}

fn roll_ability(rng: &mut Xoroshiro128Plus) -> u8 {
    // 取到 0 是特性二，取到 1 是特性一。
    1 - rng.roll::<2>() as u8
}

fn find_table<T>(areas: &'static [Area<T>], setup: &Setup) -> Result<&'static T, SetupError> {
    let area = areas.iter().find(|area| area.key == setup.area);
    let area = area.ok_or(SetupError::UnknownArea)?;
    area.table(setup.weather).ok_or(SetupError::NoEncounters)
}

/// 小于 16 为闪光，其中 0 是方块。
fn shiny_xor(pid: u32, tsv: u16) -> u16 {
    (pid >> 16) as u16 ^ pid as u16 ^ tsv
}

/// 由固定种子决定的部分，用另一个发生器计算，不影响外层状态。
struct Individual {
    ec: u32,
    /// 还没有按闪光判定的结果修正。
    raw_pid: u32,
    ivs: [u8; 6],
    height: u8,
}

impl Individual {
    fn from_seed(seed: u32, guaranteed_ivs: u8) -> Self {
        let mut rng = Xoroshiro128Plus::from_fixed_seed(seed);
        let ec = rng.next() as u32;
        let raw_pid = rng.next() as u32;
        let mut ivs = [None; 6];
        for _ in 0..guaranteed_ivs {
            // 抽到已经保底的项就重抽。
            while ivs[rng.roll::<6>() as usize].replace(31).is_some() {}
        }
        let ivs = ivs.map(|iv| iv.unwrap_or_else(|| rng.roll::<32>() as u8));
        let height = (rng.roll::<129>() + rng.roll::<128>()) as u8;
        Self {
            ec,
            raw_pid,
            ivs,
            height,
        }
    }

    /// 内层算出的 PID 与外层的闪光判定不一致时，以判定为准改 PID。
    fn adjusted_pid(&self, shiny: bool, tsv: u16) -> u32 {
        let pid = self.raw_pid;
        match (shiny, shiny_xor(pid, tsv) < 16) {
            (true, false) => {
                let low = pid as u16;
                u32::from(tsv ^ low) << 16 | u32::from(low)
            }
            (false, true) => pid ^ 0x1000_0000,
            _ => pid,
        }
    }
}
