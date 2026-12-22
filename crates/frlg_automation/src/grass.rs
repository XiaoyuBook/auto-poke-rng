//! FRLG-01：英文火红草丛的单轮校准。输入为已选方案、设备实际用时和同一次捕获的能力。
//! 这里不解释 ECS，也不读取文件。时间以毫秒计，使用游戏与 2.0 相同的整数截断。
use crate::{
    initialization,
    project::{PlanSummary, RunOptions},
    scan::{self, Candidate, Encounter, Observation, Seed},
};
use frlg_rng::{
    data,
    pokemon::EncounterType,
    seed_mode::seed_mode_settings,
    stats::{EffortValues, StatObservation, iv_range_from_stats},
};

/// 单轮用到的启动表、槽表和匹配条件，由资格检查和启动共用。
pub struct Plan {
    rows: Vec<Seed>,
    target: usize,
    advances: i32,
    area: &'static data::Encounter,
    pub mode: u8,
    pub shoulder: Option<&'static str>,
    pub cover: &'static str,
}

/// 从按封面到读档，以及读档到甜甜香气确认前的实测固定耗时。单位毫秒。
#[derive(Clone, Copy, Debug)]
pub struct Measurement {
    pub f1_ms: i32,
    pub f2_ms: i32,
}

/// 每轮实际推帧拆分。TV 的单位为 60 Hz，F2 为 120 Hz，菜单开启时已扣除相应帧数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waits {
    pub tv: i32,
    pub f2: i32,
    pub menu: bool,
}

/// 一次正式启动的封面等待（毫秒）和推帧拆分。复测沿用本次设备的测量基准。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub seed_ms: i32,
    pub waits: Waits,
}

/// 捕获后同一只宝可梦的识图结果。性别 0 公、1 母、2 无性别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capture {
    pub species: u16,
    pub nature: u8,
    pub gender: u8,
    pub level: u8,
    pub stats: [u16; 6],
}

impl Plan {
    /// 复核物种、地点、Seed 表和肩键最短时长。失败时返回原因，设备尚未发键。
    pub fn new(summary: &PlanSummary, options: &RunOptions) -> Result<Self, String> {
        if !initialization::applies(summary, options)
            || data::location_to_en(&summary.location) != initialization::vision::MAP_LOCATION
        {
            return Err("原生单轮使用英文火红 Switch 2 华蓝洞窟 1F 草丛的地图模板".into());
        }
        if !matches!(
            summary.method.as_str(),
            "Wild" | "Wild 1" | "Wild 2" | "Wild 4" | "All Wild Methods"
        ) {
            return Err("请用普通野生方法搜索".into());
        }
        let area = data::encounter(&summary.location, &summary.category, &summary.game)
            .ok_or("找不到该地点的遭遇表")?;
        if !area
            .slots
            .iter()
            .any(|slot| slot.species == summary.species_id)
        {
            return Err("该地点没有所选物种".into());
        }
        let mode = summary.seed_mode;
        let settings = seed_mode_settings(mode).ok_or("无效的 Seed 模式")?;
        let shoulder = match settings.extra_button.as_str() {
            "blackout_l" => Some("L"),
            "blackout_r" => Some("R"),
            _ => None,
        };
        let cover = if settings.seed_button == "start" {
            "X"
        } else {
            "A"
        };
        let rows = scan::seed_rows(&summary.game, mode).ok_or("缺少启动表")?;
        let seed = u16::from_str_radix(&summary.seed, 16).map_err(|_| "Seed 格式错误")?;
        let target = rows
            .iter()
            .position(|r| r.value == seed)
            .ok_or("当前启动方式的表内没有该 Seed")?;
        if shoulder.is_some() && rows[target].ms + 33 < Self::RELEASE_MS {
            return Err("目标 Seed 时间不足以完成肩键启动".into());
        }
        let advances = i32::try_from(summary.advances).map_err(|_| "目标帧数越界")?;
        if advances < 100 {
            return Err("目标帧低于反查下界 100".into());
        }
        Ok(Self {
            rows,
            target,
            advances,
            area,
            mode,
            shoulder,
            cover,
        })
    }

    /// Switch 2 肩键松开时刻，相对恢复按键结束，单位毫秒。
    pub const RELEASE_MS: i32 = 29770;

    /// 普通草丛超过 14400 帧时通过登记的 TEACHY TV 推帧。
    pub fn tv(&self) -> bool {
        self.advances > 14400
    }

    /// 目标行的表值。重复 Seed 按表内第一个物理位置计算。
    pub fn target_seed(&self) -> Seed {
        self.rows[self.target]
    }

    /// 首轮按目标启动表加 33 ms 基础补偿，再按本次恢复指令实测耗时校正。
    /// 观测之后的第一次索引修正按 2.0 冷启动规则限制在四行以内。
    pub fn seed_wait(&self, overhead_ms: i32, delta: i32) -> i32 {
        let adjusted = self
            .target
            .saturating_add_signed(delta.clamp(-4, 4) as isize)
            .min(self.rows.len() - 1);
        let nominal = self.target_seed().ms;
        nominal + 33 - overhead_ms - (self.rows[adjusted].ms - nominal)
    }

    /// 根据第 0 轮实际用时和实测消耗帧偏差，生成当前方案的菜单、电视和甜甜香气等待。
    /// 菜单占用 114 帧，不足时从 TV 借一圈。等待无法执行时停止。
    pub fn waits(&self, elapsed: Measurement, delta: i32) -> Result<Waits, String> {
        // FRLG-01：冷启动按 2.0 的整圈和剩余帧分别校正。单个相邻圈样本需要
        // 更多同向票，±1 帧视为抖动。无论 Seed 是否命中，另一轴仍独立计算。
        let error = i64::from(delta);
        let turns = if self.tv() {
            (error + 157 * error.signum()) / 314
        } else {
            0
        };
        let phase = error - 314 * turns;
        let adjust = |v: i64| if v.abs() <= 1 { 0 } else { v };
        self.allocate(elapsed, 314 * adjust(turns) + adjust(phase))
    }

    fn allocate(&self, elapsed: Measurement, correction: i64) -> Result<Waits, String> {
        // FRLG-01：F1 按 60 Hz，F2 按 120 Hz。普通草丛姿态补偿 303，电视转场 5558，
        // 冷启动先补 2 圈和 47 相位，和正式脚本的第一轮测量口径一致。
        let tv = self.tv();
        let fixed = i64::from(elapsed.f1_ms) * 3 / 50 + i64::from(elapsed.f2_ms) * 3 / 25;
        let available = i64::from(self.advances)
            - fixed
            - 303
            - correction
            - if tv { 5558 + 2 * 314 + 47 } else { 0 };
        let (mut cycles, mut f2) = if tv {
            (available / 314, available % 314)
        } else {
            (0, available)
        };
        let menu = f2 % 2 != 0;
        if menu {
            f2 -= 114;
            if f2 < 0 && cycles > 0 {
                cycles -= 1;
                f2 += 314;
            }
        }
        if elapsed.f1_ms < 0 || elapsed.f2_ms < 0 || cycles < 0 || f2 < 0 {
            return Err("当前设备实测固定耗时超过目标帧预算".into());
        }
        Ok(Waits {
            tv: i32::try_from(cycles).map_err(|_| "电视等待越界")?,
            f2: i32::try_from(f2).map_err(|_| "甜甜香气等待越界")?,
            menu,
        })
    }

    /// 根据实际测量和首轮反查偏差计算下一次计划。首次正式启动传入零偏差。
    /// 给出错误时必须在关闭当前游戏前停下。
    pub fn timing(
        &self,
        measured: Measurement,
        overhead_ms: i32,
        row: i32,
        frames: i32,
    ) -> Result<Timing, String> {
        let seed_ms = self.seed_wait(overhead_ms, row);
        if seed_ms <= 0 || (self.shoulder.is_some() && seed_ms < Self::RELEASE_MS) {
            return Err("校正后的启动时限不足".into());
        }
        Ok(Timing {
            seed_ms,
            waits: self.waits(measured, frames)?,
        })
    }

    /// FRLG-01：只有一个普通候选能确定两轴修正。多解、疑似闪光或目标已命中时保留现场。
    /// 任一候选的 PID 按表里 ID 复算为闪光时也不能重开。
    pub fn correction(
        &self,
        measured: Measurement,
        overhead_ms: i32,
        hits: &[Candidate],
        tsv: u16,
    ) -> Result<Option<Timing>, String> {
        let [hit] = hits else { return Ok(None) };
        let (_, row, frames) = self.offsets(hit).ok_or("反查超出启动表")?;
        if frlg_rng::pokemon::shiny(hit.pid, tsv) != 0 || (row == 0 && frames == 0) {
            return Ok(None);
        }
        let next = self.timing(measured, overhead_ms, row, frames)?;
        let previous = self.timing(measured, overhead_ms, 0, 0)?;
        Ok((next != previous).then_some(next))
    }

    /// 从实测能力反查同一轮的全部候选。按 2.0 的默认区间逐层扩窗，首个非空层完整返回。
    /// 遇停止或设备变化立即返回错误，禁止将多解记为唯一命中。
    pub fn search(
        &self,
        read: Capture,
        mut check: impl FnMut() -> Result<(), String>,
    ) -> Result<Vec<Candidate>, String> {
        let personal = data::personal(read.species, Some("fr_nx2"));
        let nature = data::NATURES
            .get(read.nature as usize)
            .ok_or("未能识别性格")?;
        let measurement = StatObservation {
            nature: nature.to_string(),
            level: read.level,
            stats: read.stats,
        };
        let (min, max) = iv_range_from_stats(
            &[measurement],
            personal.stats,
            &EffortValues::Constant([0; 6]),
        )?;
        if (0..6).any(|i| min[i] > max[i]) {
            return Err("能力值无法对应到合法个体值".into());
        }
        let observation = Observation {
            species: read.species,
            nature: read.nature,
            gender: Some(read.gender),
            gender_ratio: personal.gender_ratio,
            // H26：搜索条件筛目标；实机偏差产生的普通个体可落在另外两种方法。
            // 华蓝洞窟 1F 草丛在 2.0 目标组合表中统一为 199，依次核对 101、102、104。
            method: 199,
            pid_limit: 200,
            min,
            max,
            encounter: Some(Encounter {
                kind: EncounterType::Grass,
                slots: &self.area.slots,
                level: i32::from(read.level),
            }),
        };
        let radius = if self.tv() { 1000 } else { 100 };
        let center = self.advances as u32;
        let mut hits = Vec::new();
        for (width, half) in [
            (20, radius),
            (25, radius),
            (25, 5000),
            (30, 10000),
            (30, 30000),
        ] {
            let rows =
                self.target.saturating_sub(width)..=(self.target + width).min(self.rows.len() - 1);
            let frames = center.saturating_sub(half)..=center + half;
            let mut cursor = None;
            while let Some(hit) =
                observation.next(&self.rows, rows.clone(), frames.clone(), cursor, &mut check)?
            {
                cursor = Some(hit.position);
                hits.push(hit);
            }
            if !hits.is_empty() {
                break;
            }
        }
        check()?;
        Ok(hits)
    }

    /// 返回候选所在的启动表项、带符号的 Seed 索引差和实际消耗帧差。
    pub fn offsets(&self, hit: &Candidate) -> Option<(Seed, i32, i32)> {
        let row = hit.position.row;
        Some((
            *self.rows.get(row)?,
            row as i32 - self.target as i32,
            i32::try_from(hit.position.advances).ok()? - self.advances,
        ))
    }
}

// FRLG-01：取真实设备的计时和能力数字，结果同时与正式版和旧程序核对。
#[cfg(test)]
mod tests {
    use super::*;

    fn plan(mode: u8) -> Plan {
        plan_with_method(mode, "All Wild Methods")
    }

    fn plan_with_method(mode: u8, method: &str) -> Plan {
        let (seed, advances) = if mode == 0 {
            ("7422", 25296)
        } else {
            ("B744", 11985)
        };
        let summary = PlanSummary {
            game: "fr_nx2".into(),
            method: method.into(),
            category: "Grass".into(),
            location: "Cerulean Cave 1F".into(),
            species_id: 42,
            seed: seed.into(),
            advances,
            seed_mode: mode,
            can_start: true,
            route_summary: String::new(),
        };
        Plan::new(&summary, &RunOptions::default()).unwrap()
    }

    #[test]
    fn measured_cycles_confirm_both_timing_axes() {
        for (mode, time, read, expected, seed, offset, frames) in [
            (
                0,
                Measurement {
                    f1_ms: 3500,
                    f2_ms: 10912,
                },
                Capture {
                    species: 101,
                    nature: 21,
                    gender: 2,
                    level: 58,
                    stats: [147, 79, 92, 103, 110, 180],
                },
                Waits {
                    tv: 54,
                    f2: 171,
                    menu: true,
                },
                0xED95,
                5,
                vec![25930],
            ),
            (
                9,
                Measurement {
                    f1_ms: 3502,
                    f2_ms: 8311,
                },
                Capture {
                    species: 42,
                    nature: 13,
                    gender: 1,
                    level: 46,
                    stats: [128, 87, 74, 60, 86, 100],
                },
                Waits {
                    tv: 0,
                    f2: 10361,
                    menu: true,
                },
                0x7F1B,
                6,
                vec![12006],
            ),
            (
                8,
                Measurement {
                    f1_ms: 3502,
                    f2_ms: 8311,
                },
                Capture {
                    species: 82,
                    nature: 24,
                    gender: 2,
                    level: 49,
                    stats: [120, 74, 99, 133, 81, 79],
                },
                Waits {
                    tv: 0,
                    f2: 10361,
                    menu: true,
                },
                0x9304,
                3,
                vec![11936, 12010],
            ),
        ] {
            let plan = plan(mode);
            assert_eq!(plan.waits(time, 0).unwrap(), expected);
            let hits = plan.search(read, || Ok(())).unwrap();
            assert_eq!(
                frames,
                hits.iter()
                    .map(|hit| hit.position.advances)
                    .collect::<Vec<_>>()
            );
            for hit in &hits {
                let (entry, row, delta) = plan.offsets(hit).unwrap();
                assert_eq!((entry.value, row), (seed, offset));
                assert_eq!(plan.advances + delta, hit.position.advances as i32);
            }
            assert_eq!(
                plan.search(read, || Err("停止".into())).unwrap_err(),
                "停止"
            );
        }
        assert_eq!(plan(0).seed_wait(51, 0), 66735);
        assert_eq!(plan(0).seed_wait(51, 5), 66649);
        assert_eq!(plan(9).seed_wait(52, 6), 64201);
        assert_eq!(plan(8).seed_wait(51, 3), 64220);
    }

    // H26：按 Wild 1 搜目标，实机误差仍可能落到 Wild 4。华蓝洞窟 1F 的
    // 反查方法由遭遇表给定，所有可选野生搜索条件都必须找回同一只普通样本。
    #[test]
    fn planning_method_does_not_filter_the_observed_encounter() {
        let read = Capture {
            species: 82,
            nature: 8,
            gender: 2,
            level: 49,
            stats: [116, 63, 110, 113, 82, 82],
        };
        for method in ["Wild 1", "Wild 2", "Wild 4", "All Wild Methods", "Wild"] {
            let plan = plan_with_method(0, method);
            let hits = plan.search(read, || Ok(())).unwrap();
            assert_eq!(hits.len(), 1, "{method}");
            let (seed, line, delta) = plan.offsets(&hits[0]).unwrap();
            assert_eq!(
                (seed.value, line, delta, hits[0].position.method),
                (0x9748, 4, 310, 104),
                "{method}"
            );
        }
    }

    // H23：两轮实机都读到了三合一磁怪。根据完整能力重新定位，再把首轮唯一
    // 普通样本交给校正，第二轮偏差必须仍相对原始目标计算。
    #[test]
    fn tv_calibration_replays_both_captured_individuals() {
        let plan = plan(0);
        let measured = Measurement {
            f1_ms: 3500,
            f2_ms: 10908,
        };
        let first = Timing {
            seed_ms: 66737,
            waits: Waits {
                tv: 54,
                f2: 286,
                menu: false,
            },
        };
        let second = Timing {
            seed_ms: 66651,
            waits: Waits {
                tv: 54,
                f2: 290,
                menu: false,
            },
        };
        assert_eq!(plan.timing(measured, 49, 0, 0).unwrap(), first);
        for (nature, stats, seed, row, frames, method, ivs) in [
            (
                8,
                [116, 63, 110, 113, 82, 82],
                0x9748,
                4,
                310,
                104,
                [17, 0, 4, 7, 18, 18],
            ),
            (
                2,
                [122, 72, 101, 137, 75, 74],
                0xBD96,
                1,
                -1,
                101,
                [30, 6, 7, 30, 3, 20],
            ),
        ] {
            let read = Capture {
                species: 82,
                level: 49,
                gender: 2,
                nature,
                stats,
            };
            let hits = plan.search(read, || Ok(())).unwrap();
            let [hit] = hits.as_slice() else {
                panic!("应当唯一命中 {seed:04X}")
            };
            let (entry, line, delta) = plan.offsets(hit).unwrap();
            assert_eq!((entry.value, line, delta), (seed, row, frames));
            assert_eq!((hit.position.method, hit.ivs), (method, ivs));
            if nature == 8 {
                assert_eq!(
                    plan.correction(measured, 49, &hits, 38448).unwrap(),
                    Some(second)
                );
            }
        }
    }

    // H22：实测偏差对应真实的复测时间。按目标 ID 模拟普通、星闪和方闪，
    // 不允许多解、疑似闪光或无修正的情形触发额外一次 HOME。
    #[test]
    fn verification_uses_a_unique_ordinary_observation() {
        let plan = plan(9);
        let measured = Measurement {
            f1_ms: 3500,
            f2_ms: 8306,
        };
        let read = Capture {
            species: 47,
            nature: 10,
            gender: 0,
            level: 49,
            stats: [124, 94, 84, 73, 83, 46],
        };
        let hits = plan.search(read, || Ok(())).unwrap();
        assert_eq!(hits.len(), 1);
        let mut hit = hits[0];
        let (seed, row, frames) = plan.offsets(&hit).unwrap();
        assert_eq!((seed.value, row, frames), (0x31A1, 5, 14));
        assert_eq!(hit.ivs, [13, 15, 2, 19, 0, 16]);
        let next = Timing {
            seed_ms: 64203,
            waits: Waits {
                tv: 0,
                f2: 10462,
                menu: false,
            },
        };
        assert_eq!(
            plan.correction(measured, 50, &hits, 38448).unwrap(),
            Some(next)
        );
        let psv = (hit.pid >> 16) as u16 ^ hit.pid as u16;
        for xor in 0..=16 {
            for count in 0..=3 {
                let got = plan
                    .correction(measured, 50, &vec![hit; count], psv ^ xor)
                    .unwrap();
                assert_eq!(got, (count == 1 && xor >= 8).then_some(next));
            }
        }
        hit.position.row = plan.target;
        for delta in -1..=1 {
            hit.position.advances = (plan.advances + delta) as u32;
            assert!(
                plan.correction(measured, 50, &[hit], 38448)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(plan.timing(measured, 64000, 0, 0).is_err());
        assert!(plan.timing(measured, 50, 0, 30000).is_err());
    }

    // H23：首次样本的整圈和剩余帧独立判断。±1 圈须等更多票，±1 帧按抖动保留。
    #[test]
    fn first_sample_excludes_isolated_tv_turn_and_phase_jitter() {
        let elapsed = Measurement {
            f1_ms: 3500,
            f2_ms: 10909,
        };
        for mode in [0, 9] {
            let plan = plan(mode);
            for delta in [-157i32, 157, -471, 471] {
                let expected = if mode == 0 && delta.abs() == 157 {
                    -delta
                } else {
                    delta
                };
                assert_eq!(
                    plan.waits(elapsed, delta),
                    plan.allocate(elapsed, i64::from(expected))
                );
            }
            for turns in -4i32..=4 {
                for phase in -156i32..=156 {
                    let delta = 314 * turns + phase;
                    let corrected = if plan.tv() {
                        (if turns.abs() > 1 { turns * 314 } else { 0 })
                            + if phase.abs() > 1 { phase } else { 0 }
                    } else if delta.abs() > 1 {
                        delta
                    } else {
                        0
                    };
                    assert_eq!(
                        plan.waits(elapsed, delta),
                        plan.allocate(elapsed, i64::from(corrected)),
                        "模式 {mode}，偏差 {delta}"
                    );
                }
            }
        }
    }

    #[test]
    fn device_cost_and_menu_parity_conserve_frames() {
        for mode in [0, 8, 9] {
            let plan = plan(mode);
            for f1_ms in [3495, 3500, 3517, 3610] {
                for f2_ms in [8100, 8311, 10912, 12000, 130000] {
                    for correction in -650..=650 {
                        let time = Measurement { f1_ms, f2_ms };
                        let budget = plan.advances
                            - f1_ms * 3 / 50
                            - f2_ms * 3 / 25
                            - correction
                            - 303
                            - if plan.tv() { 5558 + 675 } else { 0 };
                        let reserve = if budget % 2 != 0 { 114 } else { 0 };
                        let waits = plan.allocate(time, i64::from(correction));
                        assert_eq!(waits.is_ok(), budget >= reserve);
                        if let Ok(w) = waits {
                            assert_eq!(w.tv * 314 + w.f2 + if w.menu { 114 } else { 0 }, budget);
                            assert!(w.f2 >= 0 && w.tv >= 0 && (!plan.tv() || w.f2 < 314));
                        }
                    }
                }
            }
        }
    }
}
