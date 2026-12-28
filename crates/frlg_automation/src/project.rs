//! 火红／叶绿原生流程的方案摘要、路线支持判定与运行选项。

use frlg_rng::{data, planner::PlanResult};

/// 火红／叶绿运行选项。JSON 字段为驼峰命名，缺省项取 [`RunOptions::default`]。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RunOptions {
    /// 0 = 精简，1 = 完整调试。
    pub debug_log_output: i64,
    /// 当前存档已开启神秘礼物；待后续批次确认继续菜单自动识别后再移除。
    pub mystery_gift_enabled: bool,
    /// 判出闪光后长按 Switch 截图键录像。
    pub record_shiny_video: bool,
    /// 听声音判闪用的录音设备编号，取自 `frlg.soundDevices`。空白表示没有选，只用画面判闪。
    pub sound_device: String,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            debug_log_output: 1,
            mystery_gift_enabled: false,
            record_shiny_video: false,
            sound_device: String::new(),
        }
    }
}

impl RunOptions {
    /// 与方案无关的取值范围检查，保存设置与运行准入共用（R.3）。
    pub fn validate(&self) -> Result<(), String> {
        if !(0..=1).contains(&self.debug_log_output) {
            return Err("输出日志模式只能是0（精简）或1（完整调试）".into());
        }
        Ok(())
    }
}

/// 运行所需的方案要点，可由 [`PlanResult`] 构造。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanSummary {
    pub game: String,
    pub method: String,
    pub category: String,
    pub location: String,
    pub species_id: u16,
    /// 四位十六进制初始 Seed。
    pub seed: String,
    pub advances: u64,
    pub seed_mode: u8,
    pub can_start: bool,
    pub route_summary: String,
}

impl PlanSummary {
    pub fn from_plan(plan: &PlanResult) -> Result<Self, String> {
        let species = data::species_id(&plan.request.pokemon)?;
        Ok(Self {
            game: plan.request.game.clone(),
            method: if plan.request.method.is_empty() {
                plan.target.method.clone()
            } else {
                plan.request.method.clone()
            },
            category: plan.request.category.clone(),
            location: plan.request.location.clone(),
            species_id: u16::try_from(species).map_err(|_| "图鉴编号超出范围".to_owned())?,
            seed: plan.initial_seed.seed.clone(),
            advances: plan.initial_seed.advances,
            seed_mode: plan
                .seed_mode()
                .ok_or("选中的初始 Seed 设置无法映射到支持的 Seed 模式")?,
            can_start: plan.route_support.can_start,
            route_summary: plan.route_support.summary.to_owned(),
        })
    }

    pub fn is_wild(&self) -> bool {
        self.method.to_lowercase().contains("wild")
    }
}

/// 某个方案能否自动运行及原因（FR-11）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSupport {
    pub can_run: bool,
    /// 不能运行的原因。
    pub reason: Option<String>,
}

/// 按方案判断能否运行。日版暂只开放搜索，不接入自动运行。
pub fn run_support(plan: &PlanSummary) -> RunSupport {
    // FR-70：对已持有的方案也检查物种与方法支持，防止经其他入口下发。
    let reason = if let Some(reason) = frlg_rng::planner::species_issue(plan.species_id) {
        Some(reason.to_owned())
    } else if plan.game.contains("_jpn_") {
        Some("日版目前只支持搜索方案，自动运行暂未接入".to_owned())
    } else if !plan.can_start {
        Some(plan.route_summary.clone())
    } else {
        None
    };
    RunSupport {
        can_run: reason.is_none(),
        reason,
    }
}
