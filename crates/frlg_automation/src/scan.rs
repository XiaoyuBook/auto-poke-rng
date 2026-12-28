//! FRLG-01：从能力页观测反查实际启动位置。按原始 Seed 表、消耗帧、方法依次返回候选。
//! 不持有设备或脚本上下文，首轮、扩窗及吃糖后的复查都以本次传入的范围为准。
use frlg_rng::{
    EncounterSlot, Ivs, lcrng,
    pokemon::{self, EncounterType},
    seed_mode::{Console, contiguous_seed_list, frame_to_ms, seed_mode_settings},
    seed_table::SeedTable,
};
use std::ops::RangeInclusive;

/// 启动表的一个位置。时间为从恢复游戏到按封面键的毫秒数，包含机型补偿。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seed {
    pub value: u16,
    pub ms: i32,
}

/// 返回英文 Switch 设置对应的连续 Seed 表。空模式返回空表，未知版本或模式返回 None。
/// 启动表以十六分之一帧计时，2.0 在换算为毫秒后向下取整。
pub fn seed_rows(game: &str, mode: u8) -> Option<Vec<Seed>> {
    let table = SeedTable::bundled(game)?;
    let settings = seed_mode_settings(mode)?;
    let console = Console::for_game(game);
    let entries = contiguous_seed_list(
        table,
        &settings.setting_key(),
        game,
        &settings.extra_button,
        None,
    );
    Some(
        entries
            .into_iter()
            .map(|(value, ticks)| Seed {
                value,
                ms: frame_to_ms(f64::from(ticks) / 16., console).floor() as i32,
            })
            .collect(),
    )
}

/// 原始遭遇等级和该地点的槽表。喂糖后只收紧 IV 范围，仍用捕获时的等级。
pub struct Encounter<'a> {
    pub kind: EncounterType,
    pub slots: &'a [EncounterSlot],
    pub level: i32,
}

impl Encounter<'_> {
    fn matches(&self, species: u16, slot_rand: u16, level_rand: u16) -> bool {
        let index = pokemon::encounter_slot(u32::from(slot_rand), self.kind);
        let Some(slot) = self.slots.get(index) else {
            return false;
        };
        if slot.species != species {
            return false;
        }
        // 2.0 兼容：早期槽表中最低等级为 0 表示只提供物种。
        if slot.min_level == 0 {
            return true;
        }
        let span = i32::from(slot.max_level) - i32::from(slot.min_level) + 1;
        span > 0 && self.level == i32::from(slot.min_level) + i32::from(level_rand) % span
    }
}

/// 2.0 方法 1、2、4 为定点，101、102、104 为野生，199 为依次尝试全部野生方法。
/// 性别未知时传 None。IV 范围包含两端，顺序为 HP、攻击、防御、特攻、特防和速度。
pub struct Observation<'a> {
    pub method: u8,
    pub species: u16,
    pub nature: u8,
    pub gender: Option<u8>,
    pub gender_ratio: u8,
    pub min: Ivs,
    pub max: Ivs,
    pub pid_limit: u32,
    pub encounter: Option<Encounter<'a>>,
}

/// 物理表行从零开始。不同方法可能在同一行同一帧都命中，续查必须保留方法编号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub row: usize,
    pub advances: u32,
    pub method: u8,
}

/// 一次完整命中。野生记录从 1 起的 PID 尝试次数，定点为 0。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub position: Position,
    pub pid: u32,
    pub attempts: u32,
    pub gender: u8,
    pub ivs: Ivs,
}

impl Observation<'_> {
    /// 在闭区间内按顺序返回严格晚于 after 的第一个候选，全部排除时返回 None。
    /// check 用于停止、换源和租约检查，任一次失败都直接返回错误。
    pub fn next<E>(
        &self,
        seeds: &[Seed],
        rows: RangeInclusive<usize>,
        frames: RangeInclusive<u32>,
        after: Option<Position>,
        mut check: impl FnMut() -> Result<(), E>,
    ) -> Result<Option<Candidate>, E> {
        check()?;
        let start = (*rows.start()).max(after.map_or(0, |p| p.row));
        for row in start..=*rows.end() {
            let Some(seed) = seeds.get(row) else { break };
            let resume = after.filter(|p| p.row == row);
            let first = (*frames.start()).max(resume.map_or(0, |p| p.advances));
            let mut state = lcrng::jump(u32::from(seed.value), first);
            for advances in first..=*frames.end() {
                // SPEC-LOCK：大窗口不能长期占用工作线程。短窗口在每行首帧也要检查。
                if (advances - first).is_multiple_of(128) {
                    check()?;
                }
                let skip = resume
                    .filter(|p| p.advances == advances)
                    .map_or(0, |p| p.method);
                if let Some(hit) = self.at_frame(state, row, advances, skip, &mut check)? {
                    check()?;
                    return Ok(Some(hit));
                }
                state = lcrng::next(state);
            }
        }
        check()?;
        Ok(None)
    }

    fn at_frame<E>(
        &self,
        mut state: u32,
        row: usize,
        advances: u32,
        skip: u8,
        check: &mut impl FnMut() -> Result<(), E>,
    ) -> Result<Option<Candidate>, E> {
        let wild = self.method >= 101;
        if wild {
            let slot = lcrng::next_u16(&mut state);
            let level = lcrng::next_u16(&mut state);
            if lcrng::next_u16(&mut state) % 25 != u16::from(self.nature)
                || self
                    .encounter
                    .as_ref()
                    .is_some_and(|area| !area.matches(self.species, slot, level))
            {
                return Ok(None);
            }
        }
        let limit = if wild { self.pid_limit } else { 1 };
        for attempt in 1..=limit {
            if attempt % 64 == 0 {
                check()?;
            }
            let lo = u32::from(lcrng::next_u16(&mut state));
            let hi = u32::from(lcrng::next_u16(&mut state));
            let pid = hi << 16 | lo;
            if pid % 25 != u32::from(self.nature) {
                continue;
            }
            // FRLG-01：性格锁定的第一次成功就决定 PID。性别或 IV 不符不能继续抽取。
            let gender = pokemon::gender(pid, self.gender_ratio);
            if self.gender.is_some_and(|expected| gender != expected) {
                return Ok(None);
            }
            let a = lcrng::next_u16(&mut state);
            let b = lcrng::next_u16(&mut state);
            let c = lcrng::next_u16(&mut state);
            let base = if wild { 100 } else { 0 };
            for (id, mut first, mut second) in [(1, a, b), (2, b, c), (4, a, c)] {
                let method = base + id;
                if method <= skip || (self.method != 199 && self.method != method) {
                    continue;
                }
                // 游走三兽的首个 IV 字只保留低 8 位，第二个字为零。
                if matches!(self.species, 243..=245) {
                    first &= 255;
                    second = 0;
                }
                let ivs = [
                    first,
                    first >> 5,
                    first >> 10,
                    second >> 5,
                    second >> 10,
                    second,
                ]
                .map(|v| (v & 31) as u8);
                if (0..6).all(|i| (self.min[i]..=self.max[i]).contains(&ivs[i])) {
                    return Ok(Some(Candidate {
                        position: Position {
                            row,
                            advances,
                            method,
                        },
                        pid,
                        attempts: if wild { attempt } else { 0 },
                        gender,
                        ivs,
                    }));
                }
            }
            return Ok(None);
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
