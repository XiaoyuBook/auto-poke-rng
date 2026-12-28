//! FRLG-01：英文火红草丛与领取类定点的设备校准。输入为已选方案、设备实际用时和同一次捕获的能力。
//! 这里不解释 ECS，也不读取文件。时间以毫秒计，使用游戏与 2.0 相同的整数截断。
use crate::{
    console::{self, Console},
    flow::{Key, Kind, Route, Target, Tv},
    locate::Point,
    project::{PlanSummary, RunOptions},
    scan::{self, Candidate, Encounter, Observation, Seed},
};
use frlg_rng::{
    Ivs, data,
    seed_mode::seed_mode_settings,
    stats::{EffortValues, StatObservation, iv_range_from_stats},
};

mod calibration;
pub use calibration::Calibration;

/// 电视冷启动用两圈和 47 帧补偿。分配等待和还原绝对落点共用同一个基准。
const TV_INITIAL: i64 = 2 * 314 + 47;

/// FRLG-01：开关一次菜单的实测额外消耗帧数（199 对相邻轮次与固定段实测差约 1100 ms ≈ 132 帧，
/// 奇偶翻转取奇数 131；附录 C.7 292 轮离线重放将 ±4 帧命中率由 45.5% 提升至 83.9%）。
const MENU_COST: i64 = 131;

/// 从背包打开电视后固定等的 1000 ms，电视每 1/60 秒走一圈，合 60 圈。
const BAG_TV_CYCLES: i64 = 60;

/// AUT.1：按基线折算时给目标等待至少留 60 帧（500 ms），开菜单识图多花的时间从里面扣回。
const BASELINE_SPARE: i64 = 60;

/// #10 附录 A.3：御三家调奇偶时开关一次菜单的固定时长，按 F2 的 120 Hz 折合成帧（X、B 各 50 + 500 ms）。
/// 实际花掉的毫秒由流程从目标等待里扣掉，等待比它还短就做不到。
const MENU_FRAMES: i64 = 1100 * 3 / 25;

// FRLG-01：只限制第一次靠近的幅度。后续按累计行数反查真实等待。
fn first_step(row: i32) -> i32 {
    row.clamp(-4, 4)
}

/// 同次运行的启动表、槽表和匹配条件，由资格检查和启动共用。
pub struct Plan {
    route: &'static Route,
    rows: Vec<Seed>,
    target: usize,
    advances: i32,
    /// 野生目标的遭遇表，定点没有。
    area: Option<&'static data::Encounter>,
    /// 选定的全国图鉴编号，仅用于核对反查结果。
    pub target_species: u16,
    pub mode: u8,
    pub shoulder: Option<Key>,
    pub cover: Key,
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
        // R.5 / Issue #10 P2：拒绝名称字符没有内置图片的物种（凤王的连字符），确保在首个控制器输入前报错。
        crate::builtin_images::is_supported_species(summary.species_id)?;
        Self::for_route(Route::find(summary, options)?, summary)
    }

    /// 同 [`new`](Self::new)，路线由调用方给出，不查路线表，也不检查物种名称能否识别。
    pub fn for_route(route: &'static Route, summary: &PlanSummary) -> Result<Self, String> {
        let area = match route.target {
            Target::Wild { .. } => {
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
                Some(area)
            }
            Target::Static { species, .. } => {
                // 反查定点只枚举方法 1，按其他方法搜到的目标对不上反查结果。
                if !matches!(summary.method.as_str(), "Static" | "Static 1") {
                    return Err("定点目标请用 Static 1 搜索".into());
                }
                if species != summary.species_id {
                    return Err("路线与所选物种不符".into());
                }
                None
            }
        };
        let mode = summary.seed_mode;
        let settings = seed_mode_settings(mode).ok_or("无效的 Seed 模式")?;
        let shoulder = match settings.extra_button.as_str() {
            "blackout_l" => Some(Key::L),
            "blackout_r" => Some(Key::R),
            _ => None,
        };
        let cover = if settings.seed_button == "start" {
            Key::X
        } else {
            Key::A
        };
        let rows = scan::seed_rows(&summary.game, mode).ok_or("缺少启动表")?;
        let release = console::shoulder(Console::for_game(route.game)).release_ms;
        let seed = u16::from_str_radix(&summary.seed, 16).map_err(|_| "Seed 格式错误")?;
        let target = rows
            .iter()
            .position(|r| r.value == seed)
            .ok_or("当前启动方式的表内没有该 Seed")?;
        if shoulder.is_some() && rows[target].ms + 33 < release {
            return Err("目标 Seed 时间不足以完成肩键启动".into());
        }
        let advances = i32::try_from(summary.advances).map_err(|_| "目标帧数越界")?;
        if advances < 100 {
            return Err("目标帧低于反查下界 100".into());
        }
        let plan = Self {
            route,
            rows,
            target,
            advances,
            area,
            target_species: summary.species_id,
            mode,
            shoulder,
            cover,
        };
        // R.5：按基线折算时只有走路用时要实测，它不会比按键表更短，预算不足可以在按键之前就说明。
        if let (Tv::Baseline { baseline }, true) = (route.tv, plan.tv()) {
            plan.allocate_from_baseline(baseline, route.walk_ms(), 0)?;
        }
        Ok(plan)
    }

    /// 方案所用的主机，由路线的版本名决定。
    pub fn console(&self) -> Console {
        Console::for_game(self.route.game)
    }

    /// 方案对应的路线。
    pub fn route(&self) -> &'static Route {
        self.route
    }

    /// 超过 14400 帧时通过 TEACHY TV 推帧。
    pub fn tv(&self) -> bool {
        match self.route.tv {
            Tv::Registered { .. } | Tv::Bag { .. } | Tv::Baseline { .. } => self.advances > 14400,
            // #10 附录 A.0：御三家还没有电视。
            Tv::Never => false,
        }
    }

    /// 首轮设置检查要核对登记的重要道具在第几行，0 表示不核对。
    ///
    /// 只有登记在首行的 TEACHY TV 有实录画面。钓鱼登记的是第三行的钓竿，按电视的标准核对会被误拒，
    /// 所以不核对：放错时看不到电视首屏会停机，看不到咬钩提示则本轮作废。
    pub fn shortcut(&self) -> u8 {
        u8::from(self.tv() && matches!(self.route.tv, Tv::Registered { .. }))
    }

    /// 方案的目标消耗帧数，供诊断还原反查中心。
    pub fn target_advances(&self) -> i32 {
        self.advances
    }

    /// 目标行的表值。重复 Seed 按表内第一个物理位置计算。
    pub fn target_seed(&self) -> Seed {
        self.rows[self.target]
    }

    /// 首轮按目标启动表加 33 ms 基础补偿，再按本次恢复指令实测耗时校正。
    /// 观测之后的第一次索引修正按 2.0 冷启动规则限制在四行以内。
    pub fn seed_wait(&self, overhead_ms: i32, delta: i32) -> i32 {
        self.shifted_seed_wait(overhead_ms, first_step(delta))
    }

    fn shifted_seed_wait(&self, overhead_ms: i32, applied: i32) -> i32 {
        let adjusted = self
            .target
            .saturating_add_signed(applied as isize)
            .min(self.rows.len() - 1);
        let nominal = self.target_seed().ms;
        nominal + 33 - overhead_ms - (self.rows[adjusted].ms - nominal)
    }

    /// 根据第 0 轮实际用时和实测消耗帧偏差，生成当前方案的菜单、电视和甜甜香气等待。
    /// 菜单占用 131 帧，不足时从 TV 借一圈，御三家的菜单不在这里扣。等待无法执行时停止。
    pub fn waits(&self, elapsed: Measurement, delta: i32) -> Result<Waits, String> {
        let correction = calibration::Frames::default().record(self.tv(), 0, delta);
        self.allocate(elapsed, correction)
    }

    fn allocate(&self, elapsed: Measurement, correction: i64) -> Result<Waits, String> {
        self.allocate_with_menu_cost(elapsed, correction, MENU_COST)
    }

    fn allocate_with_menu_cost(
        &self,
        elapsed: Measurement,
        correction: i64,
        menu_cost: i64,
    ) -> Result<Waits, String> {
        // FRLG-01：F1 按 60 Hz，F2 按 120 Hz。姿态和电视转场的固定补偿由路线表给出，
        // 冷启动先补 2 圈和 47 相位，和正式脚本的第一轮测量口径一致。
        // 先拦截负测量并用 checked_sub 链在除法/取模前拦截溢出与负预算，防止负余数或算术 panic。
        if elapsed.f1_ms < 0 || elapsed.f2_ms < 0 {
            return Err("当前设备实测固定耗时超过目标帧预算".into());
        }
        let tv = self.tv();
        let tv_offset = if tv {
            i64::from(self.route.tv.offset()) - TV_INITIAL
        } else {
            0
        };
        let fixed = i64::from(elapsed.f1_ms) * 3 / 50 + i64::from(elapsed.f2_ms) * 3 / 25;
        let available = i64::from(self.advances)
            .checked_sub(fixed)
            .and_then(|v| v.checked_add(i64::from(self.route.offset)))
            .and_then(|v| v.checked_sub(correction))
            .and_then(|v| v.checked_add(tv_offset))
            .ok_or_else(|| "当前设备实测固定耗时超过目标帧预算".to_owned())?;
        if available < 0 {
            return Err("当前设备实测固定耗时超过目标帧预算".into());
        }
        self.split(available, tv, menu_cost)
    }

    // #10 附录 A.6：狩猎地带草丛用电视时，可用帧数 = 目标帧 − 校准修正 − 路线基线，
    // 路线基线 = `baseline` + (本次走路毫秒 − 2200) × 3 ÷ 25，已含全部固定推进，不再减固定耗时。
    // 基线只在中央区实测过一次。它把打开电视后的全部等待都算作推帧，含固定的 1000 ms，
    // 流程另外等这 1000 ms，所以扣掉 60 圈。
    fn allocate_from_baseline(
        &self,
        baseline: i32,
        walk_ms: i32,
        correction: i64,
    ) -> Result<Waits, String> {
        let short = || "当前设备实测固定耗时超过目标帧预算".to_owned();
        let route = i64::from(baseline) + (i64::from(walk_ms) - 2200) * 3 / 25;
        let available = (i64::from(self.advances) - route)
            .checked_sub(correction)
            .filter(|&frames| frames >= 0)
            .ok_or_else(short)?;
        let mut waits = self.split(available, true, MENU_COST)?;
        if i64::from(waits.f2) < BASELINE_SPARE {
            // 一圈和 314 帧推帧相等，换成目标等待后落点不变。
            waits.tv -= 1;
            waits.f2 += 314;
        }
        waits.tv -= BAG_TV_CYCLES as i32;
        if waits.tv < 0 {
            return Err(short());
        }
        Ok(waits)
    }

    // 把可用帧数分给电视和目标等待，奇数时开关一次菜单。
    fn split(&self, available: i64, tv: bool, menu_cost: i64) -> Result<Waits, String> {
        let (mut cycles, mut f2) = if tv {
            (available / 314, available % 314)
        } else {
            (0, available)
        };
        let menu = f2 % 2 != 0;
        if menu && self.route.kind == Kind::Starter {
            // #42 / 附录 A.3：不扣固定帧数，由流程按实耗毫秒扣。这里只拦住连固定时长都不够的。
            if f2 < MENU_FRAMES {
                return Err("当前设备实测固定耗时超过目标帧预算".into());
            }
        } else if menu {
            f2 = f2
                .checked_sub(menu_cost)
                .ok_or_else(|| "当前设备实测固定耗时超过目标帧预算".to_owned())?;
            if f2 < 0 && cycles > 0 {
                cycles -= 1;
                f2 = f2
                    .checked_add(314)
                    .ok_or_else(|| "当前设备实测固定耗时超过目标帧预算".to_owned())?;
            }
        }
        if cycles < 0 || f2 < 0 {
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
        let correction = calibration::Frames::default().record(self.tv(), row, frames);
        let walk_ms = self.route.walk_ms();
        self.adjusted_timing(measured, overhead_ms, first_step(row), correction, walk_ms)
    }

    // AUT.4：首次试捕和每次重开前都用完整的累计修正复核肩键及推帧预算。
    fn adjusted_timing(
        &self,
        measured: Measurement,
        overhead_ms: i32,
        row: i32,
        frames: i64,
        walk_ms: i32,
    ) -> Result<Timing, String> {
        let seed_ms = self.shifted_seed_wait(overhead_ms, row);
        let release = console::shoulder(self.console()).release_ms;
        if seed_ms <= 0 || (self.shoulder.is_some() && seed_ms < release) {
            return Err("校正后的启动时限不足".into());
        }
        let waits = match self.route.tv {
            Tv::Baseline { baseline } if self.tv() => {
                self.allocate_from_baseline(baseline, walk_ms, frames)?
            }
            _ => self.allocate(measured, frames)?,
        };
        Ok(Timing { seed_ms, waits })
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
        let mut run = Calibration::new(self, measured, overhead_ms);
        let Some(next) = run.observe(hits, tsv)? else {
            return Ok(None);
        };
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
        self.search_with_windows(read, &mut check, |_, _| {})
    }

    /// FR-76：每次实际扩窗前报告启动表行和消耗帧的闭区间。取消和非法读数均按错误上报。
    pub fn search_with_windows(
        &self,
        read: Capture,
        check: impl FnMut() -> Result<(), String>,
        observe: impl FnMut([usize; 2], [u32; 2]),
    ) -> Result<Vec<Candidate>, String> {
        self.search_in_range(read, self.iv_range(read)?, check, observe)
    }

    // 六项能力对应的个体值闭区间，努力值按 0 计。
    fn iv_range(&self, read: Capture) -> Result<(Ivs, Ivs), String> {
        let personal = data::personal(read.species, Some(self.route.game));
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
        Ok((min, max))
    }

    /// 附录 C.6：用触发之后抓到的一只野生核对本轮实际的 Seed。`witness` 是它所属的遭遇。
    /// 只查目标 ±20 行、±5000 帧，不再扩大，返回全部候选。
    pub fn search_witness(
        &self,
        witness: &Target,
        read: Capture,
        mut check: impl FnMut() -> Result<(), String>,
    ) -> Result<Vec<Candidate>, String> {
        let Target::Wild {
            location,
            category,
            encounter,
            method,
        } = *witness
        else {
            return Err("只能用野生核对 Seed".into());
        };
        let area =
            data::encounter(location, category, self.route.game).ok_or("找不到核对用的遭遇表")?;
        let (min, max) = self.iv_range(read)?;
        let observation = Observation {
            species: read.species,
            nature: read.nature,
            gender: Some(read.gender),
            gender_ratio: data::personal(read.species, Some(self.route.game)).gender_ratio,
            method,
            pid_limit: 200,
            min,
            max,
            encounter: Some(Encounter {
                kind: encounter,
                slots: &area.slots,
                level: i32::from(read.level),
            }),
        };
        let rows = self.target.saturating_sub(20)..=(self.target + 20).min(self.rows.len() - 1);
        let center = self.advances as u32;
        let frames = center.saturating_sub(5000)..=center + 5000;
        let mut hits = Vec::new();
        let mut cursor = None;
        while let Some(hit) =
            observation.next(&self.rows, rows.clone(), frames.clone(), cursor, &mut check)?
        {
            cursor = Some(hit.position);
            hits.push(hit);
        }
        Ok(hits)
    }

    /// #42 / 附录 C.5 第 5 条：以预测落点为中心反查，`shift` 是它离目标的行数和帧数。
    /// 其余同 [`search_with_windows`](Self::search_with_windows)。中心超出启动表或帧数为负时取边界。
    pub fn search_from(
        &self,
        read: Capture,
        shift: (i32, i64),
        check: impl FnMut() -> Result<(), String>,
        observe: impl FnMut([usize; 2], [u32; 2]),
    ) -> Result<Vec<Candidate>, String> {
        self.sweep(read, self.iv_range(read)?, shift, check, observe)
    }

    /// 附录 C.5 第 1 条：把候选换算成各轮可比的落点，`applied` 是当轮生效的累计修正（行、帧）。
    ///
    /// Seed 时刻按「实际行数加累计修正」查启动表，不能用固定毫秒数乘行数。
    /// 加上修正后超出启动表的没有时刻可查，返回 `None`。
    pub fn landing(&self, hit: &Candidate, applied: (i32, i64)) -> Option<Point> {
        let (_, row, frames) = self.offsets(hit)?;
        let row = row + applied.0;
        let index = self.target.checked_add_signed(row as isize)?;
        Some(Point {
            ms: self.rows.get(index)?.ms,
            frames: i64::from(frames) + applied.1,
            row,
        })
    }

    // 逐层扩窗的次序：离中心多少行、多少帧。
    fn windows(&self) -> &'static [(usize, u32)] {
        match self.route.kind {
            // #42 / 附录 C.5 第 5 条：御三家只放宽到 ±500 帧。候选本来就多，再扩只会混进更多假的。
            Kind::Starter => &[(20, 100), (25, 100), (25, 500)],
            _ if self.tv() => &[(20, 1000), (25, 1000), (25, 5000), (30, 10000), (30, 30000)],
            _ => &[(20, 100), (25, 100), (25, 5000), (30, 10000), (30, 30000)],
        }
    }

    /// 按给定的个体值闭区间反查，物种、性格、性别和等级仍以捕获时的读数为准。
    /// 喂糖后的能力只收紧个体值，不改变遭遇匹配。
    pub fn search_in_range(
        &self,
        read: Capture,
        ivs: (Ivs, Ivs),
        check: impl FnMut() -> Result<(), String>,
        observe: impl FnMut([usize; 2], [u32; 2]),
    ) -> Result<Vec<Candidate>, String> {
        self.sweep(read, ivs, (0, 0), check, observe)
    }

    fn sweep(
        &self,
        read: Capture,
        (min, max): (Ivs, Ivs),
        shift: (i32, i64),
        mut check: impl FnMut() -> Result<(), String>,
        mut observe: impl FnMut([usize; 2], [u32; 2]),
    ) -> Result<Vec<Candidate>, String> {
        let personal = data::personal(read.species, Some(self.route.game));
        // H26：搜索条件筛目标；实机偏差产生的普通个体可落在另外两种方法。定点只有方法 1。
        let (method, encounter) = match (&self.route.target, self.area) {
            (
                Target::Wild {
                    encounter, method, ..
                },
                Some(area),
            ) => (
                *method,
                Some(Encounter {
                    kind: *encounter,
                    slots: &area.slots,
                    level: i32::from(read.level),
                }),
            ),
            _ => (1, None),
        };
        let observation = Observation {
            species: read.species,
            nature: read.nature,
            gender: Some(read.gender),
            gender_ratio: personal.gender_ratio,
            method,
            pid_limit: 200,
            min,
            max,
            encounter,
        };
        let middle = self
            .target
            .saturating_add_signed(shift.0 as isize)
            .min(self.rows.len() - 1);
        let center = u32::try_from((i64::from(self.advances) + shift.1).max(0))
            .map_err(|_| "预测落点越界")?;
        let mut hits = Vec::new();
        for &(width, half) in self.windows() {
            let rows = middle.saturating_sub(width)..=(middle + width).min(self.rows.len() - 1);
            let frames = center.saturating_sub(half)..=center.saturating_add(half);
            observe(
                [*rows.start(), *rows.end()],
                [*frames.start(), *frames.end()],
            );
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
                    f2: 154,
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
                    f2: 10344,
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
                    f2: 10344,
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

    // 实机模式 8 连续读到两只派拉斯特。首轮 +5 行按四行靠近，次轮 +2 行
    // 再修一行。累计值要使用表的物理时刻，不能再套一次首轮上限或丢失已经对齐的帧。
    #[test]
    fn continuous_reuses_the_actual_r_samples_and_the_measured_clock() {
        let plan = plan(8);
        let measured = Measurement {
            f1_ms: 3500,
            f2_ms: 8308,
        };
        let mut run = Calibration::new(&plan, measured, 50);
        let first = run.timing().unwrap();
        assert_eq!((first.seed_ms, first.waits.f2), (64271, 10476));
        for (nature, gender, stats, seed, row, frames, ivs, applied, wait) in [
            (
                7,
                1,
                [121, 105, 100, 74, 95, 36],
                0x31A1,
                5,
                12,
                [8, 15, 17, 22, 25, 12],
                4,
                64203,
            ),
            (
                15,
                0,
                [128, 97, 90, 70, 84, 43],
                0x47C0,
                2,
                0,
                [21, 22, 14, 2, 2, 18],
                5,
                64187,
            ),
        ] {
            let read = Capture {
                species: 47,
                level: 49,
                nature,
                gender,
                stats,
            };
            let hits = plan.search(read, || Ok(())).unwrap();
            assert_eq!(hits.len(), 1);
            let (entry, line, diff) = plan.offsets(&hits[0]).unwrap();
            assert_eq!(
                (entry.value, line, diff, hits[0].ivs),
                (seed, row, frames, ivs)
            );
            let next = run.observe(&hits, 38448).unwrap().unwrap();
            assert_eq!(run.applied(), (applied, 12));
            assert_eq!((next.seed_ms, next.waits.f2), (wait, 10464));
        }
        assert_eq!(
            Calibration::new(&plan, measured, 50).timing().unwrap(),
            first
        );
    }

    // 在已知能执行的所有设备偏移上，模拟一次反查再按下一轮实际修正产生读数。
    // 校正的目标是物理行和原始帧，非零偏差不能在换轮时被重复扣减。
    #[test]
    fn steady_device_offsets_converge_and_ambiguous_or_shiny_samples_stop() {
        use crate::scan::Position;
        for mode in [0, 8, 9] {
            let plan = plan(mode);
            let measured = Measurement {
                f1_ms: 3500,
                f2_ms: if mode == 0 { 10908 } else { 8308 },
            };
            for bias in -18i32..=18 {
                for drift in [-633, -314, -157, -12, -2, -1, 0, 1, 2, 12, 157, 314, 633] {
                    let mut run = Calibration::new(&plan, measured, 50);
                    let mut reached = false;
                    for round in 1..=22 {
                        let (applied, frames) = run.applied();
                        let residual = bias - applied;
                        let frame_delta = drift - frames as i32;
                        let mut hit = Candidate {
                            position: Position {
                                row: plan.target.saturating_add_signed(residual as isize),
                                advances: (plan.advances + frame_delta) as u32,
                                method: 101,
                            },
                            pid: 0,
                            attempts: 1,
                            gender: 0,
                            ivs: [0; 6],
                        };
                        let before = run.timing().unwrap();
                        for blocked in [&[][..], &[hit, hit][..], &[hit][..]] {
                            assert!(run.observe(blocked, 0).unwrap().is_none());
                            assert_eq!(run.timing().unwrap(), before);
                        }
                        hit.pid = 8;
                        let result = run.observe(&[hit], 0).unwrap();
                        if result.is_none() {
                            assert_eq!((residual, frame_delta), (0, 0));
                            reached = true;
                            break;
                        }
                        let (rows, _) = run.applied();
                        assert!((rows - applied).abs() <= if round == 1 { 4 } else { 2 });
                        assert_eq!(Some(run.timing().unwrap()), result);
                    }
                    assert!(
                        reached,
                        "模式 {mode}，设备偏差 {bias}/{drift}，修正 {:?}",
                        run.applied()
                    );
                }
            }
        }
    }

    // FRLG-01：非目标 Seed 的一帧抖动只用于排查，不参与目标 Seed 的小步校正。
    // 同一电视等待已经能落在相邻两圈时，不能因相邻圈反复出现而移走零圈分支。
    #[test]
    fn adjacent_votes_use_the_right_seed_and_wait() {
        for sign in [-1, 1] {
            for tv in [false, true] {
                let mut phase = calibration::Frames::default();
                for _ in 0..2 {
                    assert_eq!(phase.record(tv, 0, sign), 0);
                    for row in [-3, -1, 1, 3] {
                        assert_eq!(phase.record(tv, row, sign), 0);
                    }
                }
                assert_eq!(phase.record(tv, 0, sign), i64::from(sign));
            }
            let turn = sign * 314;
            let mut one_branch = calibration::Frames::default();
            // 前四票过期后必须重新累计，不能拿窗口外的样本凑足第五票。
            for _ in 0..4 {
                assert_eq!(one_branch.record(true, 0, turn), 0);
            }
            for _ in 0..10 {
                assert_eq!(one_branch.record(true, 1, 0), 0);
            }
            for _ in 0..4 {
                assert_eq!(one_branch.record(true, 0, turn), 0);
            }
            assert_eq!(one_branch.record(true, 0, turn), i64::from(turn));

            let mut both = calibration::Frames::default();
            assert_eq!(both.record(true, 0, sign), 0);
            for _ in 0..12 {
                assert_eq!(both.record(true, 0, turn), 0);
            }
        }
    }

    // 校正后时间不够时，不提交候选历史。重试同一份样本必须得到同一错误。
    #[test]
    fn invalid_next_budget_keeps_the_previous_timing() {
        use crate::scan::Position;
        let plan = plan(8);
        let mut run = Calibration::new(
            &plan,
            Measurement {
                f1_ms: 3500,
                f2_ms: 8308,
            },
            50,
        );
        let hit = Candidate {
            position: Position {
                row: plan.target + 3,
                advances: 25000,
                method: 101,
            },
            pid: 8,
            attempts: 1,
            gender: 0,
            ivs: [0; 6],
        };
        let first = run.timing().unwrap();
        for _ in 0..2 {
            assert!(run.observe(&[hit], 0).is_err());
            assert_eq!(run.applied(), (0, 0));
            assert_eq!(run.timing().unwrap(), first);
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
                        let reserve = if budget % 2 != 0 { 131 } else { 0 };
                        let waits = plan.allocate(time, i64::from(correction));
                        assert_eq!(waits.is_ok(), budget >= reserve);
                        if let Ok(w) = waits {
                            assert_eq!(w.tv * 314 + w.f2 + if w.menu { 131 } else { 0 }, budget);
                            assert_eq!(w.f2 % 2, 0);
                            assert_eq!(w.menu, budget % 2 != 0);
                            assert!(w.f2 >= 0 && w.tv >= 0 && (!plan.tv() || w.f2 < 314));
                        }
                    }
                }
            }
        }
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct C7Fixture {
        source: String,
        warmup_rounds_per_run: usize,
        runs: Vec<C7Run>,
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct C7Run {
        run_id: usize,
        initial_odd: bool,
        rounds: Vec<[i32; 2]>,
    }

    #[derive(Debug)]
    struct C7Summary {
        total: usize,
        within4: usize,
        exact: usize,
        per_run: Vec<(usize, usize, usize, usize)>,
    }

    /// 逐场独立重放附录 C.7 的 11 场真实数据，并每轮实际调用 `Plan::allocate` / `allocate_with_menu_cost`。
    fn replay_c7(menu_cost: i64, use_production_allocate: bool) -> C7Summary {
        let fixture: C7Fixture =
            serde_json::from_str(include_str!("../tests/fixtures/grass/c7-runs.json"))
                .expect("c7-runs.json 必须是合法夹具");
        assert_eq!(fixture.source, "GitHub Issue #10 Appendix C.7");
        assert_eq!(fixture.warmup_rounds_per_run, 3);
        assert_eq!(fixture.runs.len(), 11);

        let measured = Measurement { f1_ms: 0, f2_ms: 0 };
        let mut total = 0usize;
        let mut within4 = 0usize;
        let mut exact = 0usize;
        let mut per_run = Vec::with_capacity(fixture.runs.len());

        for run in &fixture.runs {
            // 每场独立构造非 TV Plan（advances 10304 扣 303 后余 10001 为奇，10303 余 10000 为偶），
            // 严禁跨场复用 calibration::Frames 或 applied。
            let base_advances = if run.initial_odd { 10_304 } else { 10_303 };
            let summary = PlanSummary {
                game: "fr_nx2".into(),
                method: "All Wild Methods".into(),
                category: "Grass".into(),
                location: "Cerulean Cave 1F".into(),
                species_id: 42,
                seed: "B744".into(),
                advances: base_advances,
                seed_mode: 8,
                can_start: true,
                route_summary: String::new(),
            };
            let run_plan = Plan::new(&summary, &RunOptions::default()).unwrap();
            assert!(!run_plan.tv());
            let base_avail = i64::try_from(base_advances).unwrap() - 303;
            let mut frames = calibration::Frames::default();
            let mut applied = 0i64;
            let mut run_total = 0usize;
            let mut run_within4 = 0usize;
            let mut run_exact = 0usize;

            for (round_idx, &[natural_err, seed_delta]) in run.rounds.iter().enumerate() {
                let waits = if use_production_allocate {
                    run_plan.allocate(measured, applied)
                } else {
                    run_plan.allocate_with_menu_cost(measured, applied, menu_cost)
                }
                .unwrap_or_else(|e| {
                    panic!(
                        "run={} round={} odd={} applied={} 分配失败：{e}",
                        run.run_id,
                        round_idx + 1,
                        run.initial_odd,
                        applied
                    )
                });
                let expected_avail = base_avail - applied;
                assert_eq!(waits.tv, 0);
                assert!(waits.f2 >= 0);
                assert_eq!(waits.menu, expected_avail % 2 != 0);
                let effective_cost = if use_production_allocate {
                    MENU_COST
                } else {
                    menu_cost
                };
                assert_eq!(
                    i64::from(waits.f2) + if waits.menu { effective_cost } else { 0 },
                    expected_avail,
                    "run={} round={} odd={} applied={} waits={waits:?} 帧数不守恒",
                    run.run_id,
                    round_idx + 1,
                    run.initial_odd,
                    applied
                );
                if effective_cost % 2 != 0 {
                    assert_eq!(
                        waits.f2 % 2,
                        0,
                        "run={} round={} waits={waits:?} 扣菜单后剩余等待必须为偶数",
                        run.run_id,
                        round_idx + 1
                    );
                }

                // C.7 口径：前 3 轮预热与后续统计轮按同一误差公式喂给 Frames::record。
                let observed_err = natural_err - i32::try_from(applied).unwrap()
                    + if waits.menu {
                        i32::try_from(131 - effective_cost).unwrap()
                    } else {
                        0
                    };
                if round_idx >= fixture.warmup_rounds_per_run {
                    run_total += 1;
                    total += 1;
                    if observed_err.abs() <= 4 {
                        run_within4 += 1;
                        within4 += 1;
                    }
                    if observed_err == 0 {
                        run_exact += 1;
                        exact += 1;
                    }
                }
                applied = frames.record(false, seed_delta, observed_err);
            }
            per_run.push((run.run_id, run_total, run_within4, run_exact));
        }

        C7Summary {
            total,
            within4,
            exact,
            per_run,
        }
    }

    // FRLG-01 / Issue #10 P3：附录 C.7 真实 11 场（325 轮、去每场前 3 轮共 292 轮）先红后绿重放。
    // 114 帧旧代价在 ±4 帧内仅 133/292（45.55% < 80%），131 帧修正后达到 245/292（83.90% ≥ 80%，精确 31/292）。
    #[test]
    fn appendix_c7_replay_calls_allocate_and_proves_131_fixes_114() {
        let old_114 = replay_c7(114, false);
        assert_eq!(old_114.per_run.len(), 11, "{old_114:?}");
        assert_eq!(old_114.total, 292, "{old_114:?}");
        assert_eq!(
            old_114.within4, 133,
            "旧 114 反例命中数偏离预期：{old_114:?}"
        );
        assert_eq!(
            old_114.exact, 13,
            "旧 114 反例精确命中数偏离预期：{old_114:?}"
        );
        assert!(old_114.within4 * 100 < old_114.total * 80, "{old_114:?}");

        let prod = replay_c7(MENU_COST, true);
        assert_eq!(prod.per_run.len(), 11, "{prod:?}");
        assert_eq!(prod.total, 292, "{prod:?}");
        assert_eq!(
            prod.within4, 245,
            "生产 Plan::allocate 命中数未达预期：{prod:?}"
        );
        assert_eq!(
            prod.exact, 31,
            "生产 Plan::allocate 精确命中数未达预期：{prod:?}"
        );
        assert!(prod.within4 * 100 >= prod.total * 80, "{prod:?}");
    }

    // 属性测试：在非 TV 与 TV 模式下遍历全部奇偶/借圈边界与确定性伪随机组合，
    // 验证帧数守恒、剩余等待恒为偶数、TV 范围约束，以及负测量/负预算/i64 极值安全拒绝。
    #[test]
    fn allocate_properties_hold_across_boundaries_tv_and_overflow() {
        let boundary_avails: [i64; 16] = [
            0, 1, 2, 129, 130, 131, 132, 133, 312, 313, 314, 315, 443, 444, 445, 446,
        ];
        let assert_invariants =
            |p: &Plan, elapsed: Measurement, correction: i64, available: i64| {
                let result = p.allocate(elapsed, correction);
                let min_required = if available % 2 != 0 { MENU_COST } else { 0 };
                let should_ok =
                    elapsed.f1_ms >= 0 && elapsed.f2_ms >= 0 && available >= min_required;
                assert_eq!(
                    result.is_ok(),
                    should_ok,
                    "tv={} elapsed={elapsed:?} corr={correction} avail={available} got={result:?}",
                    p.tv()
                );
                if let Ok(w) = result {
                    assert_eq!(
                        i64::from(w.tv) * 314 + i64::from(w.f2) + if w.menu { 131 } else { 0 },
                        available,
                        "帧数守恒违反：tv={} avail={available} waits={w:?}",
                        p.tv()
                    );
                    assert!(w.tv >= 0 && w.f2 >= 0, "等待为负：{w:?}");
                    assert_eq!(
                        w.f2 % 2,
                        0,
                        "扣菜单代价后剩余等待必须恒为偶数：tv={} avail={available} waits={w:?}",
                        p.tv()
                    );
                    if p.tv() {
                        assert!(w.f2 < 314, "TV 模式剩余等待应小于一圈 314：{w:?}");
                    } else {
                        assert_eq!(w.tv, 0, "非 TV 模式 tv 圈数必须为 0：{w:?}");
                    }
                    assert_eq!(w.menu, available % 2 != 0, "菜单开关必须与奇偶一致：{w:?}");
                }
            };

        // 1. 精确边界集合（覆盖非 TV 与 TV 模式，含 -1/-131/-314 负预算）
        for mode in [0u8, 8u8] {
            let p = plan(mode);
            let zero_time = Measurement { f1_ms: 0, f2_ms: 0 };
            let base = i64::from(p.advances) - 303 - if p.tv() { 5558 + TV_INITIAL } else { 0 };
            for avail in boundary_avails
                .into_iter()
                .chain([-10_000, -314, -131, -2, -1])
            {
                let correction = base - avail;
                assert_invariants(&p, zero_time, correction, avail);
            }
        }

        // 2. 确定性伪随机组合（覆盖非 TV 与 TV 模式、不同 advances 与实测耗时）
        let mut seed = 0x05EE_DC0D_E131u64;
        let mut next_u64 = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            seed
        };
        for _ in 0..2_000 {
            let mode = if next_u64() & 1 == 0 { 0 } else { 8 };
            let advances = if mode == 0 {
                14_401 + (next_u64() % 40_000) as i32
            } else {
                100 + (next_u64() % 14_300) as i32
            };
            let summary = PlanSummary {
                game: "fr_nx2".into(),
                method: "All Wild Methods".into(),
                category: "Grass".into(),
                location: "Cerulean Cave 1F".into(),
                species_id: 42,
                seed: if mode == 0 { "7422" } else { "B744" }.into(),
                advances: u64::try_from(advances).unwrap(),
                seed_mode: mode,
                can_start: true,
                route_summary: String::new(),
            };
            let p = Plan::new(&summary, &RunOptions::default()).unwrap();
            let f1_ms = (next_u64() % 8_000) as i32;
            let f2_ms = (next_u64() % 20_000) as i32;
            let correction = ((next_u64() % 20_000) as i64) - 10_000;
            let elapsed = Measurement { f1_ms, f2_ms };
            let fixed = i64::from(f1_ms) * 3 / 50 + i64::from(f2_ms) * 3 / 25;
            let avail = i64::from(advances)
                - fixed
                - 303
                - correction
                - if p.tv() { 5558 + TV_INITIAL } else { 0 };
            assert_invariants(&p, elapsed, correction, avail);
        }

        // 3. 负测量、极端 i64 溢出边界安全拒绝且不污染 Calibration 状态
        for mode in [0u8, 8u8] {
            let p = plan(mode);
            for bad_elapsed in [
                Measurement {
                    f1_ms: -1,
                    f2_ms: 0,
                },
                Measurement {
                    f1_ms: 0,
                    f2_ms: -1,
                },
                Measurement {
                    f1_ms: i32::MIN,
                    f2_ms: 0,
                },
                Measurement {
                    f1_ms: 0,
                    f2_ms: i32::MIN,
                },
            ] {
                assert!(p.allocate(bad_elapsed, 0).is_err(), "{bad_elapsed:?}");
            }
            for extreme in [i64::MIN, i64::MIN + 1, i64::MAX - 1, i64::MAX] {
                assert!(
                    p.allocate(
                        Measurement {
                            f1_ms: 3500,
                            f2_ms: 8308
                        },
                        extreme
                    )
                    .is_err(),
                    "mode={mode} extreme={extreme}"
                );
            }
            let valid = Measurement {
                f1_ms: 3500,
                f2_ms: if mode == 0 { 10908 } else { 8308 },
            };
            let mut cal = Calibration::new(&p, valid, 50);
            let before_applied = cal.applied();
            let before_timing = cal.timing().unwrap();
            let overflow_hit = Candidate {
                position: crate::scan::Position {
                    row: p.target,
                    advances: u32::MAX,
                    method: 101,
                },
                pid: 8,
                attempts: 1,
                gender: 0,
                ivs: [0; 6],
            };
            assert!(cal.observe(&[overflow_hit], 0).is_err());
            assert_eq!(cal.applied(), before_applied);
            assert_eq!(cal.timing().unwrap(), before_timing);
        }
    }
}
