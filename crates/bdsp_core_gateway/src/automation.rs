//! 定点及 TID 网关入口。自动化执行、时钟复核与硬件租约由运行器负责。

use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, OnceLock},
};

use arbiter::{ReadinessCheckItem, ReadinessCheckStatus, ReadinessDecision, RunPermit, StopPlan};
use bdsp_actions::{
    blink::{BlinkCaptureConfig, BlinkEntryMode, BlinkSample},
    controller_port::HatDir,
    ocr_panels::{NotesRegions, SummaryRegions, TextInk, TextRegion},
};
use bdsp_automation::{
    hunt::{
        HuntOcrRegions, HuntPreparation, HuntRecipe, HuntRunFrozen, HuntRunner, HuntSeedTemplate,
        StoreRoundConfigProvider, builtin_advance, builtin_park_reverse, builtin_park_seed,
        delay_bucket_for_species, delay_policy, estimate_delay,
    },
    naming::TrainerPlan,
    ports::{
        AutomationContext, AutomationLogLevel, AutomationSink, CaptureWireMode, NamingStatus,
        RunInfo, SearchSnapshotKind, WorkflowEvent, WorkflowFailure,
    },
    preflight::{
        self, DeviceGeneration, HuntPreflight, PreflightDevices, PreflightRequest, PreflightResult,
        TemplateReadiness, TidPreflight,
    },
    scripts::{FrozenScript, FrozenScripts},
    starter::ManagedRecipe,
    tid::{Naming, TidHit, TidRunFrozen, TidRunner},
};
use bdsp_config_store::{
    configs::{
        ConfigStore, DraftDelays, FullAutoMode, HUNT_REQUEST_REJECTED, HuntConfig, HuntDelay,
        HuntDelayUpdate, PendingFullAuto, PendingHunt, SaveLayoutDirection, StartPoint, TidConfig,
        TrainerSave, TrainerSaves, validate_hunt_species,
    },
    delay_store::DelayStore,
    seed_config::SeedKind,
};
use bdsp_ledger::{Phase, RoundKey, RoundOutcome, StopCode, StopReport, TaskKind};
use bdsp_rng::{
    SeedPair64, blink::TimelineConfig, generator::TrainerProfile, species::GameVersion,
};
use controller_port::ControllerPort;
use serde::Deserialize;
use serde_json::{Value, json};
use table_and_logs::{LogLevel, LogMessage};
use video_hub::{FrameHub, RectPx};
use vision_ops::pixel::Rect;

use crate::data::{
    candidate_wire, progress_wire, round_summary_wire, stop_report_wire, timeline_wire,
};
use crate::{CoreGateway, GatewayError, decode, encode, runs::RunKind, wall_ms};

#[derive(Default)]
pub(crate) struct AutomationState {
    edit: Mutex<()>,
    delay: OnceLock<Mutex<DelayStore>>,
    delay_init: Mutex<()>,
    /// SPEC-39：最近一次由全自动页启动或接续的运行编号与跑法，供页面认出属于自己的任务。
    full_auto_run: Mutex<Option<(String, FullAutoMode)>>,
}

/// 御三家与定点共用一条启动路径，配置来自哪一页决定写回哪个文件、后续轮次重读哪份设置。
enum HuntSource {
    /// 定点乱数页，写回 `hunt.json`。
    Page(PendingHunt),
    /// SPEC-39：全自动页。`pending` 是随启动提交的全自动设置，命中后接续时没有新设置要写。
    FullAuto {
        config: Box<HuntConfig>,
        mode: FullAutoMode,
        pending: Option<PendingFullAuto>,
    },
}

impl HuntSource {
    fn config(&self) -> &HuntConfig {
        match self {
            Self::Page(pending) => pending.config(),
            Self::FullAuto { config, .. } => config,
        }
    }

    fn full_auto(&self) -> Option<FullAutoMode> {
        match self {
            Self::Page(_) => None,
            Self::FullAuto { mode, .. } => Some(*mode),
        }
    }

    /// 启动回执里附带的已提交配置。
    fn receipt(&self) -> Result<Option<Value>, GatewayError> {
        match self {
            Self::Page(pending) => encode(pending.config()).map(Some),
            Self::FullAuto { pending, .. } => pending
                .as_ref()
                .map(|pending| encode(pending.config()))
                .transpose(),
        }
    }

    fn commit(self) -> Result<(), GatewayError> {
        match self {
            Self::Page(pending) => pending.commit().map(drop).map_err(error),
            Self::FullAuto { pending, .. } => pending
                .map_or(Ok(()), |pending| pending.commit().map(drop))
                .map_err(error),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Correlation {
    request_id: Option<String>,
    config_revision: Option<u64>,
    device_generation: Option<GenerationWire>,
}

#[derive(Deserialize)]
struct GenerationWire {
    video: u64,
    controller: u64,
}

impl Correlation {
    fn request(&self, current: DeviceGeneration) -> PreflightRequest {
        PreflightRequest {
            request_id: self.request_id.clone(),
            config_revision: self.config_revision,
            device_generation: Some(
                self.device_generation
                    .as_ref()
                    .map_or(current, |requested| DeviceGeneration {
                        video: requested.video,
                        controller: requested.controller,
                    }),
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HuntRequest {
    /// SPEC-32/9C：保留原始 JSON，由配置仓库在补默认值之前核对必填结构。缺省视为 `null` 并拒绝。
    #[serde(default)]
    config: Value,
    #[serde(default)]
    starter_delay_updates: Option<BTreeMap<u32, HuntDelay>>,
    #[serde(default)]
    delay_updates: Option<Vec<HuntDelayUpdate>>,
    #[serde(flatten)]
    correlation: Correlation,
}

#[derive(Deserialize)]
struct TidRequest {
    // SPEC-22/24：保留原始字段，防止空配置先被 Serde 补成默认目标池和脚本。
    #[serde(default)]
    config: Value,
    #[serde(flatten)]
    correlation: Correlation,
}

#[derive(Deserialize)]
struct DelayPageRequest {
    species: u32,
    #[serde(default)]
    starter: bool,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
    delay: Option<HuntDelay>,
}

#[derive(Deserialize)]
struct DelayExclusionRequest {
    species: u32,
    round: u64,
    excluded: bool,
    starter: Option<bool>,
}

#[derive(Deserialize)]
struct DelayClearRequest {
    species: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveTrainerSavesRequest {
    saves: TrainerSaves,
}

/// 本次任务收尾后接着做的事。
type NextRun = Box<dyn FnOnce(&CoreGateway) + Send>;

struct HuntAssets {
    scripts: FrozenScripts,
    script_errors: BTreeMap<String, String>,
    seed: Option<(SeedKind, HuntSeedTemplate)>,
    transition: Option<(SeedKind, HuntSeedTemplate)>,
    delay: Option<HuntDelay>,
    regions: HuntOcrRegions,
    existing_seed: Option<(SeedPair64, u64)>,
}

/// 自动测种超时预算（毫秒）：40 眨玩家/宝可梦通常 2–4 分钟，取 10 分钟兜底；
/// 小卡比兽 64 眨（每眨 100–370 帧 @30fps）可达 13 分钟以上，取 20 分钟避免正常测种被误判超时。
const AUTOMATED_CAPTURE_TIMEOUT_MS: u64 = 600_000;
const AUTOMATED_TID_CAPTURE_TIMEOUT_MS: u64 = 1_200_000;

fn automated_capture_timeout_ms(kind: SeedKind) -> u64 {
    if matches!(kind, SeedKind::Tid) {
        AUTOMATED_TID_CAPTURE_TIMEOUT_MS
    } else {
        AUTOMATED_CAPTURE_TIMEOUT_MS
    }
}

impl CoreGateway {
    pub(crate) fn request_automation(
        &self,
        command: &str,
        payload: Value,
    ) -> Result<Value, GatewayError> {
        match command {
            "saves.get" => {
                let _edit = self.automation.edit.lock().unwrap();
                if !payload.as_object().is_some_and(|object| object.is_empty()) {
                    return Err(GatewayError::coded(
                        "CONFIG_INVALID",
                        "saves.get 不接受请求参数。",
                    ));
                }
                self.config
                    .trainer_saves()
                    .map_err(|error| {
                        GatewayError::coded("CONFIG_INVALID", format!("读取玩家存档失败：{error}"))
                    })
                    .and_then(encode)
            }
            "saves.save" => {
                let _edit = self.automation.edit.lock().unwrap();
                validate_trainer_save_layout_request(&payload).map_err(|error| {
                    GatewayError::coded(
                        "CONFIG_INVALID",
                        format!("玩家存档未能保存，原有内容未作改动。{error}"),
                    )
                })?;
                let request: SaveTrainerSavesRequest = decode(payload).map_err(|error| {
                    GatewayError::coded(
                        "CONFIG_INVALID",
                        format!("玩家存档未能保存，原有内容未作改动。{error}"),
                    )
                })?;
                self.config
                    .save_trainer_saves(request.saves)
                    .map_err(|error| {
                        GatewayError::coded(
                            "CONFIG_INVALID",
                            format!("玩家存档未能保存，原有内容未作改动。{error}"),
                        )
                    })
                    .and_then(encode)
            }
            // SPEC-9C: 配置文件拒绝时透出备份与重配提示，前端不得看到裸 Serde 错误。
            "hunt.getConfig" => {
                let _edit = self.automation.edit.lock().unwrap();
                let mut pending = self.config.prepare_hunt(None, []).map_err(config_error)?;
                let store = self.delay_store()?.lock().unwrap();
                Self::resolve_estimates(&mut pending, &store)?;
                encode(pending.config())
            }
            "hunt.saveConfig" => {
                let _edit = self.automation.edit.lock().unwrap();
                let mut pending = if let Some(seconds) = payload.get("calibrationThresholdSec") {
                    // SPEC-26/9C：读取模式与应用阈值共用编辑锁。跨页校准只提交秒数，不能重放旧脚本或旧物种。
                    if [
                        "config",
                        "delayUpdate",
                        "delayUpdates",
                        "starterDelayUpdates",
                    ]
                    .iter()
                    .any(|key| payload.get(key).is_some())
                    {
                        return Err(GatewayError::coded(
                            "CONFIG_INVALID",
                            "校准阈值不能与其他配置更新混用",
                        ));
                    }
                    let seconds = seconds
                        .as_f64()
                        .ok_or_else(|| GatewayError::coded("CONFIG_INVALID", "校准阈值须为秒数"))?;
                    self.config
                        .prepare_hunt(None, [])
                        .and_then(|pending| pending.apply_calibration(seconds))
                        .map_err(config_error)?
                } else if let Some(single) = payload.get("delayUpdate") {
                    if ["config", "delayUpdates", "starterDelayUpdates"]
                        .iter()
                        .any(|k| payload.get(k).is_some())
                    {
                        return Err(config_payload_error(GatewayError::new(
                            "单项 delay 更新不能混用全量或批量请求",
                        )));
                    }
                    // SPEC-09/9C：物种、模式与策略须按名称提交，不能按数组下标推断要修改的桶。
                    if !single.is_object() {
                        return Err(config_payload_error(GatewayError::new(
                            "定点 delay 更新格式无效",
                        )));
                    }
                    let update: HuntDelayUpdate =
                        decode(single.clone()).map_err(config_payload_error)?;
                    self.config
                        .prepare_hunt(None, [update])
                        .map_err(config_error)?
                } else {
                    self.hunt_draft(decode_hunt(payload)?)?
                };
                let mut store = self.delay_store()?.lock().unwrap();
                // SPEC-9C/09：先完成所有可能失败的操作，再原子保存。保存与分配估算修订号
                // 不可越过冻结的仓库锁边界；广播本身可在锁外，接收端按修订号识别迟到事件。
                Self::resolve_estimates(&mut pending, &store)?;
                let response = encode(pending.config())?;
                let events = Self::strategy_events(&pending, &store)?;
                pending.commit().map_err(error)?;
                let revision = if events.is_empty() {
                    store.revision()
                } else {
                    store.note_strategy_commit()
                };
                drop(store);
                for mut event in events {
                    event["delayRevision"] = json!(revision);
                    self.emit(event);
                }
                Ok(response)
            }
            "hunt.delaySamples" => self.delay_samples(decode(payload)?),
            "hunt.setDelaySampleExcluded" => self.set_delay_excluded(decode(payload)?),
            "hunt.clearDelaySamples" => self.clear_delay_samples(decode(payload)?),
            "hunt.preflight" => self.hunt_preflight_route(decode_hunt(payload)?, false),
            "hunt.start" => self.hunt_preflight_route(decode_hunt(payload)?, true),
            "tid.getConfig" => encode(self.config.tid().map_err(error)?),
            "tid.saveConfig" | "tid.preflight" | "tid.start" => {
                // SPEC-22/24：在同一编辑锁内判断是否首次建档，三个入口共用全量草稿检查。
                let _edit = self.automation.edit.lock().unwrap();
                let request: TidRequest = decode(payload)?;
                let config = self
                    .config
                    .tid_from_request(request.config)
                    .map_err(|err| {
                        GatewayError::coded(
                            "CONFIG_INVALID",
                            format!("TID 任务配置未能保存，原有内容未作改动。{err}"),
                        )
                    })?;
                if command == "tid.saveConfig" {
                    ConfigStore::new(&self.config_dir)
                        .save_tid(config)
                        .map_err(error)?;
                    Ok(Value::Null)
                } else {
                    self.tid_preflight_route(
                        config,
                        None,
                        request.correlation,
                        command == "tid.start",
                    )
                }
            }
            "auto.getConfig" => {
                let _edit = self.automation.edit.lock().unwrap();
                encode(self.config.full_auto().map_err(full_auto_error)?)
            }
            "auto.saveConfig" | "auto.preflight" | "auto.start" => {
                // SPEC-39/9C：三个入口在同一编辑锁内按同一规则核对整份草稿，只有保存和启动写盘。
                let _edit = self.automation.edit.lock().unwrap();
                let request: TidRequest = decode(payload)?;
                let pending = self
                    .config
                    .prepare_full_auto(request.config)
                    .map_err(full_auto_error)?;
                match command {
                    "auto.saveConfig" => encode(pending.commit().map_err(full_auto_error)?),
                    _ => {
                        self.full_auto_route(pending, request.correlation, command == "auto.start")
                    }
                }
            }
            "task.stop" => {
                let id = payload
                    .get("runId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| GatewayError::new("缺少运行编号"))?;
                self.stop_run_id(id);
                Ok(Value::Null)
            }
            _ => Err(GatewayError::coded("UNKNOWN_COMMAND", command)),
        }
    }

    fn delay_store(&self) -> Result<&Mutex<DelayStore>, GatewayError> {
        if let Some(store) = self.automation.delay.get() {
            store.lock().unwrap().refresh().map_err(config_error)?;
            return Ok(store);
        }
        let _init = self.automation.delay_init.lock().unwrap();
        if let Some(store) = self.automation.delay.get() {
            store.lock().unwrap().refresh().map_err(config_error)?;
            return Ok(store);
        }
        let store = DelayStore::open(&self.config_dir).map_err(config_error)?;
        Ok(self.automation.delay.get_or_init(|| Mutex::new(store)))
    }

    fn hunt_draft(&self, request: HuntRequest) -> Result<PendingHunt, GatewayError> {
        // SPEC-09/9C：只要带 delayUpdates（含校准阈值时的空列表）就仅使用该列表，
        // 避免同传的旧表覆盖玩家已保存的策略。仅有旧表时仍可首次填入普通空槽。
        let (delays, updates) = match (request.delay_updates, request.starter_delay_updates) {
            (Some(updates), _) => (DraftDelays::Explicit, updates),
            (None, Some(table)) => (
                DraftDelays::LegacyOrdinary,
                table
                    .into_iter()
                    .map(|(species, delay)| HuntDelayUpdate {
                        species,
                        delay,
                        starter: true,
                    })
                    .collect(),
            ),
            (None, None) => (DraftDelays::Legacy, Vec::new()),
        };
        self.config
            .prepare_hunt(Some((request.config, delays)), updates)
            .map_err(config_error)
    }

    fn resolve_estimates(
        pending: &mut PendingHunt,
        store: &DelayStore,
    ) -> Result<(), GatewayError> {
        HuntRecipe::resolve(pending.config()).map_err(error)?;
        pending.refresh_estimates(|species, starter, policy| {
            estimate_delay(store, policy, species, starter).map_err(error)
        })?;
        // 刷新后的 nextEstimate 已是各物种托管桶的真实估算，与预检单独估算的结果一致。
        match Self::starter_update_issue(pending, |_, policy| Ok(policy.next_estimate))? {
            Some(issue) => Err(GatewayError::new(issue)),
            None => Ok(()),
        }
    }

    /// SPEC-08：预检、保存与启动共用的显式托管 Delay 校验，返回首个问题的中文说明。
    /// 只核对玩家本次主动提交的托管槽，按该物种托管桶的真实估算判断 200 帧窗口，
    /// 不信任客户端回显的 nextEstimate。普通策略（包括显式 100）照常保存，
    /// 当前托管目标能否启动由预检的 Delay 检查项另行判断。历史值或普通回退只在启动时拦截。
    fn starter_update_issue(
        pending: &PendingHunt,
        estimate: impl Fn(u32, &HuntDelay) -> Result<u32, GatewayError>,
    ) -> Result<Option<String>, GatewayError> {
        for &(species, starter) in &pending.updated {
            if !starter {
                continue;
            }
            let policy = &pending.config().starter_delays_by_species[&species];
            let recipe = ManagedRecipe::from_species(species)
                .ok_or_else(|| GatewayError::new("此宝可梦不支持全自动流程"))?;
            if let Err(failure) = recipe.validate_delay(i64::from(estimate(species, policy)?)) {
                return Ok(Some(format!(
                    "编号 {species} 的御三家 delay 设定无效：{}",
                    failure.message
                )));
            }
        }
        Ok(None)
    }

    fn strategy_events(
        pending: &PendingHunt,
        store: &DelayStore,
    ) -> Result<Vec<Value>, GatewayError> {
        let config = pending.config();
        let mut events = Vec::new();
        // SPEC-09：运行物种可能不同于编辑窗口。普通策略还影响没有专属槽的同物种托管任务，
        // 但估算只能读托管桶，不能复制普通样本的结果或把回退写回配置。
        for &(species, starter) in &pending.updated {
            let table = if starter {
                &config.starter_delays_by_species
            } else {
                &config.delays_by_species
            };
            let policy = &table[&species];
            events.push(json!({"type":"delay.estimate","species":species,"starter":starter,"nextEstimate":policy.next_estimate,"reason":"strategy"}));
            if !starter
                && ManagedRecipe::from_species(species).is_some()
                && !config.starter_delays_by_species.contains_key(&species)
            {
                let estimate = estimate_delay(store, policy, species, true).map_err(error)?;
                events.push(json!({"type":"delay.estimate","species":species,"starter":true,"nextEstimate":estimate,"reason":"strategy"}));
            }
        }
        Ok(events)
    }

    fn delay_samples(&self, request: DelayPageRequest) -> Result<Value, GatewayError> {
        validate_hunt_species(request.species, request.starter).map_err(error)?;
        let config = self.config.hunt().map_err(config_error)?;
        let mut delay = request
            .delay
            .unwrap_or_else(|| delay_policy(&config, request.species, request.starter));
        let store = self.delay_store()?.lock().unwrap();
        // SPEC-09：估算和分页观察同一快照。跨页也必须扣除前页用过的有效轮次。
        delay.next_estimate =
            estimate_delay(&store, &delay, request.species, request.starter).map_err(error)?;
        let (total, samples) =
            bdsp_automation::delay::delay_samples(&store, &delay, request.species, request.starter);
        let rows: Vec<_> = samples.skip(request.offset).take(request.limit.unwrap_or(100).clamp(1, 500))
            .map(|(sample,status)| json!({"round":sample.round_number,"observedAt":sample.observed_at.as_deref().unwrap_or_default(),"candidates":sample.candidates,"excluded":sample.excluded,"status":status})).collect();
        Ok(json!({"rows":rows,"total":total,"delay":delay}))
    }

    fn set_delay_excluded(&self, request: DelayExclusionRequest) -> Result<Value, GatewayError> {
        let _edit = self.automation.edit.lock().unwrap();
        let config = self.config.hunt().map_err(config_error)?;
        let active_mode = config.target.species == request.species && config.starter_auto;
        let starter = {
            let mut store = self.delay_store()?.lock().unwrap();
            // 早期前端只有物种和轮号。两桶都有该轮时使用已保存的配方，
            // 若仅一桶存在该轮则使用该桶。新调用方可明确指定模式。
            let starter = request.starter.unwrap_or_else(|| {
                let contains = |starter| {
                    store
                        .mode_samples(
                            request.species,
                            delay_bucket_for_species(request.species, starter),
                        )
                        .iter()
                        .any(|sample| sample.round_number == request.round)
                };
                match (contains(false), contains(true)) {
                    (true, false) => false,
                    (false, true) => true,
                    _ => active_mode,
                }
            });
            if !store
                .set_sample_excluded(
                    request.species,
                    delay_bucket_for_species(request.species, starter),
                    request.round,
                    request.excluded,
                )
                .map_err(error)?
            {
                return Err(GatewayError::coded(
                    "DELAY_SAMPLE_NOT_EDITABLE",
                    "此轮样本已清除，或属于只读的旧版数据",
                ));
            }
            starter
        };
        self.emit_current_delay(&config, request.species, starter, "excluded");
        Ok(json!({"ok": true}))
    }

    fn clear_delay_samples(&self, request: DelayClearRequest) -> Result<Value, GatewayError> {
        let _edit = self.automation.edit.lock().unwrap();
        let config = self.config.hunt().map_err(config_error)?;
        self.delay_store()?
            .lock()
            .unwrap()
            .clear_species_samples(request.species)
            .map_err(error)?;
        // SPEC-09：按物种清空会同时影响普通和托管两个桶。
        self.emit_current_delay(&config, request.species, false, "cleared");
        if ManagedRecipe::from_species(request.species).is_some() {
            self.emit_current_delay(&config, request.species, true, "cleared");
        }
        Ok(json!({"ok": true}))
    }

    fn emit_current_delay(&self, config: &HuntConfig, species: u32, starter: bool, reason: &str) {
        // SPEC-9C：排除或清空已原子提交，旁路通知失败只能记日志，不能诱导玩家重复提交。
        let result = self.delay_store().and_then(|store| {
            let store = store.lock().unwrap();
            let next = estimate_delay(
                &store,
                &delay_policy(config, species, starter),
                species,
                starter,
            )
            .map_err(error)?;
            Ok((next, store.revision()))
        });
        match result {
            Ok((next, revision))=>self.emit(json!({"type":"delay.estimate","species":species,"starter":starter,"nextEstimate":next,"reason":reason,"delayRevision":revision})),
            Err(e)=>{self.logs.publish(LogMessage::new(wall_ms(),LogLevel::Warn,"app",format!("样本已保存，但 delay 估算未能更新：{e}")));}
        }
    }

    fn automation_devices(&self) -> PreflightDevices {
        let video = self.frames.generation();
        let controller = self.controller.output();
        PreflightDevices {
            generation: DeviceGeneration {
                video,
                controller: controller.connection_generation,
            },
            video_size: self
                .frames
                .latest(video)
                .ok()
                .map(|frame| (frame.width, frame.height)),
            controller_ready: controller.baud_rate.is_some(),
            ocr_ready: self.ocr.is_some(),
        }
    }

    fn freeze_scripts(
        &self,
        paths: &BTreeMap<String, Option<String>>,
    ) -> (FrozenScripts, BTreeMap<String, String>) {
        let _labels = self.labels.lock_files();
        let repo = self.script_repository();
        let mut scripts = FrozenScripts::new();
        let mut errors = BTreeMap::new();
        let mut layout = None;
        for (slot, path) in paths.iter().filter_map(|(slot, path)| {
            path.as_deref()
                .filter(|path| !path.is_empty())
                .map(|path| (slot, path))
        }) {
            // SPEC-14/31：按实际用途校验，同一文件也可由测种、取名和撞闪分别引用。
            match repo
                .bundle(path)
                .map_err(|err| {
                    // SPEC-05: 跨平台统一缺失脚本提示，避免裸露各系统不同语种的 os error 文案。
                    if err.kind() == std::io::ErrorKind::NotFound {
                        let detail = err.to_string();
                        if detail.contains("找不到") && !detail.contains("os error") {
                            GatewayError::new(detail)
                        } else {
                            GatewayError::new(format!("脚本文件不存在：{path}"))
                        }
                    } else {
                        error(err)
                    }
                })
                .and_then(|bundle| FrozenScript::compile_for_slot(&bundle, slot).map_err(error))
            {
                Ok(script) => {
                    if script.uses_save_layout() {
                        let values = layout.get_or_insert_with(|| {
                            self.active_save_layout()
                                .map_err(|error| error.message.clone())
                        });
                        match values {
                            Ok(values) => {
                                scripts.insert(slot.clone(), script.with_save_layout(values));
                            }
                            Err(reason) => {
                                errors.insert(slot.clone(), reason.clone());
                            }
                        }
                    } else {
                        scripts.insert(slot.clone(), script);
                    }
                }
                Err(reason) => {
                    errors.insert(slot.clone(), reason.message);
                }
            }
        }
        (scripts, errors)
    }

    /// 读取当前活动玩家存档并映射为脚本入口整数。读取在脚本冻结时完成。
    /// SPEC-05：存档损坏只影响声明布局参数的脚本，未声明参数的脚本继续冻结。
    pub(crate) fn active_save_layout(&self) -> Result<Vec<(&'static str, i32)>, GatewayError> {
        let saves = self
            .config
            .trainer_saves()
            .map_err(|error| GatewayError::new(format!("读取玩家存档失败：{error}")))?;
        let active = saves
            .saves
            .iter()
            .find(|save| save.id == saves.active)
            .ok_or_else(|| GatewayError::new("读取玩家存档失败：当前存档不存在。"))?;
        let mut values = Vec::new();
        let direction = |value: SaveLayoutDirection| match value {
            SaveLayoutDirection::Up => 1,
            SaveLayoutDirection::Right => 2,
            SaveLayoutDirection::Down => 3,
            SaveLayoutDirection::Left => 4,
        };
        if let Some(value) = active.layout.rod {
            values.push(("_钓竿方向", direction(value)));
        }
        if let Some(value) = active.layout.bike {
            values.push(("_单车方向", direction(value)));
        }
        if let Some(value) = active.layout.master_ball {
            values.push(("_大师球位置", i32::from(value)));
        }
        Ok(values)
    }

    fn freeze_hunt_scripts(
        &self,
        config: &HuntConfig,
    ) -> (FrozenScripts, BTreeMap<String, String>) {
        let mut paths = config.scripts.clone();
        // SPEC-09: 同步复用过帧和撞闪槽。已删除的历史路径仍可随配置读取，跳过冻结。
        // SPEC-02: 预留为零时不进过场，即使保存过过场脚本也不读取。
        paths.retain(|slot, _| match slot.as_str() {
            "seed" | "advance" | "shiny" | "reverse" | "escape" => true,
            "transition" => config.transition_reserve > 0,
            _ => false,
        });
        self.freeze_scripts(&paths)
    }

    fn freeze_seed(&self, id: &str) -> Result<(SeedKind, HuntSeedTemplate), GatewayError> {
        // SPEC-38：还没有截取模板的配置也能启动，眼睛由测种前的自动寻找补上。模板损坏仍要报告。
        let (config, template) = match self.resolve_seed(id, false) {
            Ok(resolved) => (resolved.config, Some(resolved.template)),
            Err(error) => {
                let config = self.saved_seed_config(id)?;
                if config.template_url.is_some() {
                    return Err(error);
                }
                (config, None)
            }
        };
        let region = Rect {
            x: config.roi.x,
            y: config.roi.y,
            width: config.roi.w,
            height: config.roi.h,
        };
        let npc = u8::try_from(config.npc).map_err(error)?;
        let advanced = config.advanced;
        // SPEC-03: 过场后按启动时保存的完整 Timeline 等待，不能重读编辑中的模板。
        // 历史托管的 -1 哨兵只表示禁用固定 NPC 事件，托管走独立时钟。
        let timeline = TimelineConfig {
            npc: u8::try_from(advanced.timeline_npc.max(0)).map_err(error)?,
            pokemon_npc: u8::try_from(advanced.pokemon_npc.max(0)).map_err(error)?,
            white_delay_sec: advanced.time_delay,
            advance_delay: u64::try_from(advanced.advance_delay.max(0)).map_err(error)?,
            advance_delay_2: u64::try_from(advanced.advance_delay2.max(0)).map_err(error)?,
        };
        Ok((
            config.kind,
            HuntSeedTemplate {
                template,
                capture: BlinkCaptureConfig {
                    region,
                    threshold: config.threshold,
                    entry: BlinkEntryMode::Automated,
                    timeout_ms: automated_capture_timeout_ms(config.kind),
                },
                npc,
                one_pk_npc: config.one_pk_npc,
                timeline,
            },
        ))
    }

    fn hunt_preflight_route(
        &self,
        payload: HuntRequest,
        start: bool,
    ) -> Result<Value, GatewayError> {
        let _edit = self.automation.edit.lock().unwrap();
        self.hunt_route_locked(payload, start)
    }

    /// 调用方须持有编辑锁。
    fn hunt_route_locked(
        &self,
        mut payload: HuntRequest,
        start: bool,
    ) -> Result<Value, GatewayError> {
        let correlation = std::mem::take(&mut payload.correlation);
        let source = HuntSource::Page(self.hunt_draft(payload)?);
        self.hunt_source_route(source, &correlation, start)
    }

    /// 预检或启动定点、御三家。调用方须持有编辑锁。
    fn hunt_source_route(
        &self,
        mut source: HuntSource,
        correlation: &Correlation,
        start: bool,
    ) -> Result<Value, GatewayError> {
        let devices = self.automation_devices();
        let request = correlation.request(devices.generation);
        let full_auto = source.full_auto();
        // SPEC-08：预检、资产冻结与实际运行使用一致的配方，不能静默降级。
        let recipe = HuntRecipe::resolve(source.config()).map_err(error)?;
        let mut effective = source.config().clone();
        if let Some(managed) = recipe.managed() {
            managed.configure(&mut effective);
        }
        let config = &effective;
        let managed = recipe.is_managed();
        let seed_id = recipe
            .managed()
            .map_or(config.seed_config_id.as_str(), |r| r.spec().seed.0);
        // SPEC-02: 预留为零时走普通过帧，残留过场脚本和模板不读取也不校验。
        let transition_id = (!managed
            && config.transition_reserve > 0
            && config
                .scripts
                .get("transition")
                .and_then(Option::as_deref)
                .is_some_and(|path| !path.trim().is_empty()))
        .then(|| {
            config
                .extra
                .get("transitionConfigId")
                .and_then(Value::as_str)
        })
        .flatten()
        .filter(|id| !id.is_empty());
        // SPEC-37：托管全程由程序操作，不冻结任何脚本。
        let (scripts, script_errors) = if managed {
            Default::default()
        } else {
            self.freeze_hunt_scripts(config)
        };
        let (delay, delay_update_issue) = {
            let store = self.delay_store()?.lock().unwrap();
            // SPEC-08：启动与保存同样拒绝非法显式更新；预检只估算本次提交的托管槽，
            // 用同一判断标记 Delay 检查项，不刷新无关物种，也不产生任何写入。
            let issue = match &mut source {
                HuntSource::Page(pending) if start => {
                    Self::resolve_estimates(pending, &store)?;
                    None
                }
                HuntSource::Page(pending) => {
                    Self::starter_update_issue(pending, |species, policy| {
                        estimate_delay(&store, policy, species, true).map_err(error)
                    })?
                }
                // SPEC-39：全自动的 delay 是固定值，没有策略更新，是否可用由 Delay 检查项判断。
                HuntSource::FullAuto { .. } => None,
            };
            let mut delay = delay_policy(config, config.target.species, managed);
            delay.next_estimate =
                estimate_delay(&store, &delay, config.target.species, managed).map_err(error)?;
            (delay, issue)
        };
        let assets = HuntAssets {
            scripts,
            script_errors,
            seed: if full_auto == Some(FullAutoMode::Park) {
                Some(park_seed())
            } else {
                self.freeze_seed(seed_id).ok()
            },
            transition: transition_id.and_then(|id| self.freeze_seed(id).ok()),
            delay: Some(delay),
            regions: self.hunt_regions(devices.video_size)?,
            existing_seed: existing_seed(config),
        };
        // SPEC-32: 用同一份提交档案校验独占目标并冻结本次运行，后续保存设置不改本轮候选。
        let profile = TrainerProfile {
            version: match config.profile.version.as_str() {
                "BD" => GameVersion::Bd,
                "SP" => GameVersion::Sp,
                _ => return Err(GatewayError::new("玩家存档的版本须为 BD 或 SP。")),
            },
            tid: config.profile.tid,
            sid: config.profile.sid,
        };
        let context = HuntPreflight {
            request: &request,
            devices,
            config,
            version: profile.version,
            template: assets.seed.as_ref().map(template_readiness),
            transition_template: assets.transition.as_ref().map(template_readiness),
            scripts: &assets.scripts,
            estimated_delay: assets
                .delay
                .as_ref()
                .map(|delay| i64::from(delay.next_estimate)),
            delay_update_issue,
            existing_seed: assets.existing_seed,
        };
        let mut result = preflight::hunt_preflight(&context);
        if (assets.scripts.contains_key("reverse")
            || builtin_park_reverse(config)
            || recipe.managed().is_some_and(|r| r.spec().requires_summary))
            && assets.regions.summary.is_none()
        {
            result.items.push(ReadinessCheckItem {
                id: "reverseOcr".into(),
                label: "反查所需区域".into(),
                required: true,
                status: ReadinessCheckStatus::Missing,
                why: "请框选性格、个性与六项能力值所在的区域".into(),
                fix: Some("openOcr".into()),
            });
        }
        match full_auto {
            Some(FullAutoMode::Park) => {
                full_auto_park_items(&mut result.items, config.shiny_threshold_sec);
            }
            Some(_) => full_auto_starter_items(&mut result.items, assets.seed.is_some()),
            None => {}
        }
        let wire = preflight_wire(
            &result,
            Some(config),
            None,
            assets.delay.as_ref(),
            &assets.script_errors,
        );
        if !start {
            return Ok(wire);
        }
        require_ready(&result, &assets.script_errors)?;
        self.require_idle_automation()?;
        // SPEC-9C：点击启动只提交一次。回执与保存复用同一候选配置，前端无需先写盘再发起准入。
        let response = source.receipt()?;
        // SPEC-LOCK: 在准入前封住手动串口入口，配置冻结等准备步骤也属于控制器独占窗口。
        let controller = self.reserve_automation_controller(devices.generation.controller)?;
        let permit = admission(preflight::prepare_hunt(
            &context,
            &self.arbiter,
            StopPlan::default(),
        ))?;
        let info = RunInfo {
            kind: recipe.kind(),
            start_point: config.start,
            loop_mode: config.loop_mode,
            started_at: wall_ms(),
        };
        let prepared = (|| {
            let rounds = self.round_provider(full_auto)?;
            let first_round = rounds.freeze_first_round(config).map_err(error)?;
            // SPEC-41/43：钓竿方向取自当前玩家存档，没有设置时与脚本默认值一致。
            let reopens = builtin_park_seed(config) && seed_ready(&result);
            let rod = if reopens || builtin_advance(config) {
                let layout = self.active_save_layout()?;
                let rod = layout.iter().find(|(name, _)| *name == "_钓竿方向");
                Some(match rod.map_or(2, |&(_, value)| value) {
                    1 => HatDir::Up,
                    3 => HatDir::Down,
                    4 => HatDir::Left,
                    _ => HatDir::Right,
                })
            } else {
                None
            };
            let prepared = HuntPreparation {
                park_rod: rod.filter(|_| reopens),
                advance_rod: rod.filter(|_| builtin_advance(config)),
                scripts: admitted_scripts(assets.scripts, &result),
                seed: assets
                    .seed
                    .ok_or_else(|| GatewayError::new("尚无眼睛模板"))?
                    .1,
                transition: assets.transition.map(|(_, template)| template),
                profile,
                first_round,
                existing_seed: assets.existing_seed,
                video_generation: devices.generation.video,
                controller_generation: devices.generation.controller,
                ocr_regions: assets.regions,
            };
            HuntRunFrozen::new(config, prepared).map_err(error)
        })();
        match prepared {
            Ok(frozen) => self.launch_automation(
                self.tag_full_auto(permit, full_auto),
                devices.generation,
                controller,
                info,
                move || source.commit().map(|()| response),
                move |gateway, context| {
                    let provider = gateway
                        .round_provider(full_auto)
                        .map_err(WorkflowFailure::script)?;
                    // SPEC-06：准备阶段失败也交给 automation_failed，保护和报告只结算一次。
                    HuntRunner::new(frozen, &provider).run_admitted(context)?;
                    Ok(None)
                },
            ),
            Err(err) => {
                self.drain_run(&permit);
                Err(err)
            }
        }
    }

    /// 每轮重读参数的来源与启动时一致：全自动读全自动的设置，其余读定点乱数页的设置。
    fn round_provider(
        &self,
        full_auto: Option<FullAutoMode>,
    ) -> Result<StoreRoundConfigProvider<'_>, GatewayError> {
        let store = self.delay_store()?;
        Ok(match full_auto {
            Some(FullAutoMode::Park) => {
                StoreRoundConfigProvider::park(&self.config, store, &self.automation.edit)
            }
            Some(_) => StoreRoundConfigProvider::full_auto(&self.config, store),
            None => StoreRoundConfigProvider::new(&self.config, store),
        })
    }

    /// SPEC-39：登记本次运行由全自动页启动。须在发布 `run.preparing` 之前完成。
    fn tag_full_auto(&self, permit: RunPermit, mode: Option<FullAutoMode>) -> RunPermit {
        if let Some(mode) = mode {
            *self.automation.full_auto_run.lock().unwrap() =
                Some((permit.run_id().to_owned(), mode));
        }
        permit
    }

    /// 给运行事件补上全自动标记，重连回放的也是带标记的同一份事件。
    fn mark_full_auto(&self, run_id: &str, mut wire: Value) -> Value {
        if let Some((id, mode)) = &*self.automation.full_auto_run.lock().unwrap()
            && id == run_id
        {
            wire["fullAuto"] = json!(mode);
        }
        wire
    }

    /// SPEC-39：按跑法预检或启动。刷号码走自动 TID 的内置流程，只刷御三家走托管流程，
    /// 玫瑰公园走不带脚本的定点流程。
    fn full_auto_route(
        &self,
        pending: PendingFullAuto,
        correlation: Correlation,
        start: bool,
    ) -> Result<Value, GatewayError> {
        let mode = pending.config().mode;
        if mode.wants_tid() {
            let config = pending.config().tid();
            return self.tid_preflight_route(config, Some(pending), correlation, start);
        }
        let config = if mode == FullAutoMode::Park {
            self.config.park_of(pending.config())
        } else {
            self.config.starter_of(pending.config())
        }
        .map_err(full_auto_error)?;
        self.hunt_source_route(
            HuntSource::FullAuto {
                config: Box::new(config),
                mode,
                pending: Some(pending),
            },
            &correlation,
            start,
        )
    }

    /// SPEC-37/39：刷完号码后要接着刷御三家时，提前核对御三家的条件。
    /// 与号码共用的视频源、伊机控和文字识别已在前面列出，这里不再重复。
    fn full_auto_starter_checks(&self, pending: &PendingFullAuto) -> Vec<ReadinessCheckItem> {
        let checks = self
            .config
            .starter_of(pending.config())
            .map_err(error)
            .and_then(|config| {
                let source = HuntSource::FullAuto {
                    config: Box::new(config),
                    mode: FullAutoMode::Both,
                    pending: None,
                };
                self.hunt_source_route(source, &Correlation::default(), false)
            });
        let checks = match checks {
            Ok(checks) => checks,
            Err(error) => {
                return vec![ReadinessCheckItem {
                    id: "starter".into(),
                    label: "御三家".into(),
                    required: true,
                    status: ReadinessCheckStatus::Missing,
                    why: error.message,
                    fix: None,
                }];
            }
        };
        let text = |item: &Value, key: &str| item[key].as_str().unwrap_or_default().to_owned();
        checks["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| !matches!(item["id"].as_str(), Some("video" | "easycon" | "ocr")))
            .map(|item| ReadinessCheckItem {
                id: format!("starter.{}", text(item, "id")),
                label: text(item, "label"),
                required: item["required"] == true,
                status: match item["status"].as_str() {
                    Some("ok") => ReadinessCheckStatus::Ok,
                    Some("warn") => ReadinessCheckStatus::Warn,
                    _ => ReadinessCheckStatus::Missing,
                },
                why: text(item, "why"),
                fix: None,
            })
            .collect()
    }

    /// SPEC-39：全自动刷到号码并收尾之后，把该号码设为当前玩家存档，按跑法接着刷御三家。
    /// 御三家的目标、delay 与轮数取自已保存的全自动设置。
    fn continue_full_auto(&self, name: &str, ids: TidHit, mode: FullAutoMode) {
        let _edit = self.automation.edit.lock().unwrap();
        // 闪光由表里 ID 决定，只刷号码时也要记下，之后改刷御三家才会用到这个号码。
        let result = self.remember_trainer(name, ids).and_then(|()| {
            if !mode.wants_starter() {
                return Ok(());
            }
            let config = self.config.full_auto_starter().map_err(full_auto_error)?;
            let source = HuntSource::FullAuto {
                config: Box::new(config),
                mode,
                pending: None,
            };
            self.hunt_source_route(source, &Correlation::default(), true)
                .map(drop)
        });
        if let Err(error) = result {
            let what = if mode.wants_starter() {
                "未能接着刷御三家"
            } else {
                "未能设为当前玩家存档"
            };
            let text = format!("号码已命中，但{what}：{}", error.message);
            self.logs.publish(LogMessage::new(
                wall_ms(),
                LogLevel::Error,
                "app",
                text.clone(),
            ));
            // 玩家多半不在电脑前，回来时只看得到停在号码命中的画面，须说明为什么没有继续。
            // 带上跑法，全自动页据此把原因写在命中画面上，不再显示正在接续。
            self.emit(json!({"type":"notice", "tone":"error", "text":text, "fullAuto":mode}));
        }
    }

    /// SPEC-37：接着刷御三家所用的请求：已保存的定点设置，从重开游戏开始。`ids` 为命中的表里 ID。
    fn starter_after_request(&self, ids: Option<TidHit>) -> Result<HuntRequest, GatewayError> {
        let pending = self.config.prepare_hunt(None, []).map_err(config_error)?;
        let mut config = pending.config().clone();
        if !HuntRecipe::resolve(&config).is_ok_and(HuntRecipe::is_managed) {
            return Err(GatewayError::new(
                "请先在自动定点选定御三家，并打开「御三家全自动」",
            ));
        }
        config.start = StartPoint::Script;
        if let Some(ids) = ids {
            (config.profile.tid, config.profile.sid) = (ids.tid, ids.sid);
        }
        Ok(HuntRequest {
            config: encode(&config)?,
            starter_delay_updates: None,
            delay_updates: Some(Vec::new()),
            correlation: Correlation::default(),
        })
    }

    /// SPEC-37：御三家此刻能否启动。返回第一项缺失的原因。调用方须持有编辑锁。
    fn starter_after_issue(&self) -> Option<String> {
        let checks = match self
            .starter_after_request(None)
            .and_then(|request| self.hunt_route_locked(request, false))
        {
            Ok(checks) => checks,
            Err(error) => return Some(error.message),
        };
        checks["items"].as_array()?.iter().find_map(|item| {
            (item["required"] == true && item["status"] == "missing").then(|| {
                format!(
                    "{}：{}",
                    item["label"].as_str().unwrap_or_default(),
                    item["why"].as_str().unwrap_or_default()
                )
            })
        })
    }

    /// SPEC-37：号码命中且 TID 任务收尾之后启动御三家。表里 ID 决定闪光，因此先记为当前玩家存档。
    fn start_starter_after(&self, name: &str, ids: TidHit) {
        let _edit = self.automation.edit.lock().unwrap();
        let started = self.remember_trainer(name, ids).and_then(|()| {
            self.starter_after_request(Some(ids))
                .and_then(|request| self.hunt_route_locked(request, true))
        });
        if let Err(error) = started {
            self.logs.publish(LogMessage::new(
                wall_ms(),
                LogLevel::Error,
                "app",
                format!("号码已命中，但未能接着刷御三家：{}", error.message),
            ));
        }
    }

    /// 把命中的号码加入玩家存档并设为当前存档。已有相同号码时直接选用。
    fn remember_trainer(&self, name: &str, ids: TidHit) -> Result<(), GatewayError> {
        let mut saves = self.config.trainer_saves().map_err(error)?;
        let version = saves
            .saves
            .iter()
            .find(|save| save.id == saves.active)
            .map_or("BD".into(), |save| save.version.clone());
        let known = saves
            .saves
            .iter()
            .find(|save| (save.tid, save.sid) == (ids.tid, ids.sid) && save.version == version);
        saves.active = match known {
            Some(save) => save.id.clone(),
            None => {
                let id = (1..)
                    .map(|n| n.to_string())
                    .find(|id| saves.saves.iter().all(|save| save.id != *id))
                    .expect("编号不会用尽");
                saves.saves.push(TrainerSave {
                    id: id.clone(),
                    name: format!(
                        "{name} {:06}",
                        (u32::from(ids.sid) << 16 | u32::from(ids.tid)) % 1_000_000
                    ),
                    version,
                    tid: ids.tid,
                    sid: ids.sid,
                    layout: Default::default(),
                });
                id
            }
        };
        self.config
            .save_trainer_saves(saves)
            .map(|_| ())
            .map_err(error)
    }

    // SPEC-22：调用方在预检和启动落盘期间持有编辑锁，配置已经完成结构校验。
    fn tid_preflight_route(
        &self,
        config: TidConfig,
        full_auto: Option<PendingFullAuto>,
        correlation: Correlation,
        start: bool,
    ) -> Result<Value, GatewayError> {
        let devices = self.automation_devices();
        let request = correlation.request(devices.generation);
        let seed = self.freeze_seed(&config.seed_config_id).ok();
        let (scripts, failures) = self.freeze_scripts(&config.scripts);
        // SPEC-24: 启动时只冻结 64 眨测种与取名资产，结果由玩家核对。
        let context = TidPreflight {
            request: &request,
            devices,
            config: &config,
            template: seed.as_ref().map(template_readiness),
            scripts: &scripts,
        };
        let mut result = preflight::tid_preflight(&context);
        if let Some(pending) = &full_auto {
            let template = seed
                .as_ref()
                .is_some_and(|(_, seed)| seed.template.is_some());
            full_auto_tid_items(&mut result.items, template);
            if pending.config().mode.wants_starter() {
                result.items.extend(self.full_auto_starter_checks(pending));
            }
        }
        // SPEC-37：玩家离开后才会轮到御三家，缺少的条件须在启动 TID 之前指出。
        let starter_after = config.starter_after && !scripts.contains_key("naming");
        if starter_after {
            let issue = self.starter_after_issue();
            result.items.push(ReadinessCheckItem {
                id: "starterAfter".into(),
                label: "接着刷御三家".into(),
                required: true,
                status: if issue.is_some() {
                    ReadinessCheckStatus::Missing
                } else {
                    ReadinessCheckStatus::Ok
                },
                why: issue.unwrap_or_default(),
                fix: None,
            });
        }
        if !start {
            return Ok(preflight_wire(
                &result,
                None,
                Some(&config),
                None,
                &failures,
            ));
        }
        require_ready(&result, &failures)?;
        self.require_idle_automation()?;
        // SPEC-LOCK: 在准入前封住手动串口入口，配置冻结等准备步骤也属于控制器独占窗口。
        let controller = self.reserve_automation_controller(devices.generation.controller)?;
        let permit = admission(preflight::prepare_tid(
            &context,
            &self.arbiter,
            StopPlan::default(),
        ))?;
        let full_auto_mode = full_auto.as_ref().map(|pending| pending.config().mode);
        let info = RunInfo {
            kind: TaskKind::Tid,
            start_point: config.start,
            loop_mode: config.loop_mode,
            started_at: wall_ms(),
        };
        let prepared = (|| {
            // SPEC-22：冻结和写盘共用去重后的目标池与规范化脚本槽，接管失败时丢弃候选。
            let pending = self.config.prepare_tid(config).map_err(error)?;
            let (_, seed) = seed.ok_or_else(|| GatewayError::new("尚无眼睛模板"))?;
            let name = pending.config().trainer.name.clone();
            let mut scripts = admitted_scripts(scripts, &result);
            // SPEC-35：没有可用脚本即采用内置取名。所选脚本无法编译时已由启动检查拦下。
            let naming = match scripts.remove("naming") {
                Some(script) => Naming::from(script),
                None => TrainerPlan::new(&pending.config().trainer)
                    .map(Naming::from)
                    .map_err(GatewayError::new)?,
            };
            let frozen = TidRunFrozen::new(
                pending.config().clone(),
                seed.template
                    .ok_or_else(|| GatewayError::new("尚无眼睛模板"))?,
                seed.capture,
                scripts.remove("seed"),
                naming,
            )
            .map_err(error)?;
            Ok((pending, frozen, name))
        })();
        match prepared {
            Ok((pending, frozen, name)) => self.launch_automation(
                self.tag_full_auto(permit, full_auto_mode),
                devices.generation,
                controller,
                info,
                // SPEC-22/9C：与主动保存共用规范化和原子替换，TID 启动回执仍只含 runId。
                // SPEC-39：全自动只写自己的设置，不改 TID 乱数页的号码与脚本。
                move || match full_auto {
                    Some(full) => {
                        let config = full.commit().map_err(full_auto_error)?;
                        encode(config).map(Some)
                    }
                    None => pending.commit().map(|_| None).map_err(error),
                },
                move |_, context| {
                    let hit = TidRunner.run_for_hit(context, &frozen)?;
                    if let Some(mode) = full_auto_mode {
                        return Ok(hit.map(|ids| -> NextRun {
                            Box::new(move |gateway| gateway.continue_full_auto(&name, ids, mode))
                        }));
                    }
                    Ok(hit.filter(|_| starter_after).map(|ids| -> NextRun {
                        Box::new(move |gateway| gateway.start_starter_after(&name, ids))
                    }))
                },
            ),
            Err(err) => {
                self.drain_run(&permit);
                Err(err)
            }
        }
    }

    fn ocr_pixels(
        &self,
        size: Option<(u32, u32)>,
    ) -> Result<BTreeMap<String, RectPx>, GatewayError> {
        let Some((width, height)) = size else {
            return Ok(BTreeMap::new());
        };
        Ok(self
            .config
            .ocr_regions(Some((width, height)))
            .map_err(error)?
            .into_iter()
            .filter_map(|(name, region)| {
                let r = region.rect;
                (r.w > 0 && r.h > 0).then_some((
                    name,
                    RectPx {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                    },
                ))
            })
            .collect())
    }

    fn hunt_regions(&self, size: Option<(u32, u32)>) -> Result<HuntOcrRegions, GatewayError> {
        let pixels = self.ocr_pixels(size)?;
        let summary = (|| {
            let line = |name| {
                pixels.get(name).copied().map(|region| TextRegion {
                    region,
                    ink: TextInk::Red,
                })
            };
            let notes = NotesRegions {
                panel: None,
                nature: Some(line("nature")?),
                characteristic: Some(line("characteristic")?),
            };
            Some(SummaryRegions {
                notes,
                stats: [
                    *pixels.get("hp")?,
                    *pixels.get("atk")?,
                    *pixels.get("def")?,
                    *pixels.get("spa")?,
                    *pixels.get("spd")?,
                    *pixels.get("spe")?,
                ],
                ability: None,
                gender: None,
                shiny_mark: None,
            })
        })();
        Ok(HuntOcrRegions {
            dialog: pixels.get("shinyDialog").copied(),
            starter_battle: pixels.get("starterBattle").copied(),
            summary,
        })
    }

    fn require_idle_automation(&self) -> Result<(), GatewayError> {
        if self.run_active() || self.stopping() {
            return Err(GatewayError::coded("RUN_BUSY", "自动任务仍在运行或收尾"));
        }
        Ok(())
    }

    fn launch_automation(
        &self,
        permit: RunPermit,
        generation: DeviceGeneration,
        controller: ControllerPort,
        info: RunInfo,
        commit: impl FnOnce() -> Result<Option<Value>, GatewayError>,
        run: impl FnOnce(
            &CoreGateway,
            &AutomationContext<'_>,
        ) -> Result<Option<NextRun>, WorkflowFailure>
        + Send
        + 'static,
    ) -> Result<Value, GatewayError> {
        if let Err(err) = self.takeover() {
            self.drain_run(&permit);
            return Err(err);
        }
        let id = permit.run_id().to_owned();
        let gateway = self.clone();
        let worker_permit = permit.clone();
        let (begin, starting) = std::sync::mpsc::sync_channel(1);
        if let Err(err) = self.spawn("automation-run", move || {
            // SPEC-LOCK：提交后才移交控制器，写盘失败时线程不持有预留，也不能发键。
            let Ok(worker_controller) = starting.recv() else {
                return;
            };
            let generation_now = || gateway.frames.generation();
            let frames: Arc<dyn FrameHub> = gateway.frames.clone();
            let context = AutomationContext {
                permit: &worker_permit,
                slot: &gateway.arbiter,
                clock: &gateway.clock,
                wall_now_ms: &wall_ms,
                frame_hub: &frames,
                video_generation: &generation_now,
                expected_video_gen: generation.video,
                controller: &worker_controller,
                expected_controller_gen: generation.controller,
                ocr: gateway.ocr.as_ref(),
                ledger: &gateway.ledger,
                sink: &gateway,
                // SPEC-03: 回放需在业务建立等待期限后推进虚拟时钟。正式宿主保留原可取消等待。
                sleeper: gateway.automation_sleeper.as_deref(),
            };
            let mut next = None;
            match catch_unwind(AssertUnwindSafe(|| run(&gateway, &context))) {
                Ok(Ok(follow)) => next = follow,
                Ok(Err(err)) => gateway.automation_failed(&context, err),
                Err(_) => gateway.automation_failed(
                    &context,
                    WorkflowFailure::script("自动任务的工作线程异常终止"),
                ),
            }
            gateway.drain_run(&worker_permit);
            // SPEC-LOCK: 保活、保护和停机排空均已完成，才能允许玩家重新接管。
            drop(worker_controller);
            // SPEC-LOCK：正常停机已在发布 run.stopped 时交还登记，此处兜底终态未能发布的异常路径。
            // 只清理本次运行，期间启动的下一次任务不受旧线程影响。
            gateway.runs.unregister(worker_permit.run_id());
            gateway.sync_activity();
            // SPEC-37：本次任务完全收尾、手柄已交还之后才接下一个。
            if let Some(next) = next
                && !gateway.closing()
            {
                next(&gateway);
            }
        }) {
            self.drain_run(&permit);
            // SPEC-LOCK：由 request 在本函数返回、局部控制器预留释放后统一广播空闲状态。
            return Err(err);
        }
        // SPEC-LOCK/22/9C：接管期间可能紧停、关窗或更换设备。与紧停共用提交边界，
        // 在此之前取消则保留原件，此后紧停按已获准的任务处理，不能撤回已保存的设置。
        let boundary = self.runs.boundary();
        // SPEC-06：这里只拦截设备换代和控制器断线。同代采集卡硬故障必须由运行器
        // 在准备阶段执行归中、退 HOME 和通知，不能把取不到新帧当成普通预检失败。
        let output = controller.output();
        let result = if self.closing() {
            Err(GatewayError::coded(
                "SHUTTING_DOWN",
                "程序正在关闭，不再接受新的任务",
            ))
        } else if permit.cancel_token().is_cancelled() {
            // SPEC-LOCK：接管期间到达的停止请求在提交前生效，不写盘也不发键。
            Err(GatewayError::new("启动已取消，原有配置未作改动"))
        } else if self.frames.generation() != generation.video
            || output.connection_generation != generation.controller
            || output.baud_rate.is_none()
        {
            Err(GatewayError::coded(
                "PREFLIGHT_BLOCKED",
                "启动时设备已断开或更换，原有配置未作改动",
            ))
        } else {
            commit()
        };
        let mut receipt = json!({"runId":id});
        match result {
            Ok(Some(config)) => receipt["config"] = config,
            Ok(None) => {}
            Err(err) => {
                drop(boundary);
                drop(begin);
                self.drain_run(&permit);
                return Err(err);
            }
        }
        self.runs.register(permit, RunKind::Task(info.kind));
        self.on_event(WorkflowEvent::RunPreparing {
            run_id: id,
            kind: info.kind,
            start_point: info.start_point,
            loop_mode: info.loop_mode,
            started_at: info.started_at,
            video_gen: generation.video,
            controller_gen: generation.controller,
        });
        drop(boundary);
        let _ = begin.send(controller);
        Ok(receipt)
    }

    fn automation_failed(&self, context: &AutomationContext<'_>, failure: WorkflowFailure) {
        let run_id = context.permit.run_id();
        let snapshot = self.ledger.snapshot();
        if snapshot
            .last_terminal()
            .is_some_and(|event| event.report.key.run_id == run_id)
        {
            return;
        }
        let stopped = matches!(failure.code, StopCode::User | StopCode::UserStopped);
        if !stopped {
            self.logs.publish(LogMessage::new(
                wall_ms(),
                LogLevel::Error,
                "app",
                failure.to_string(),
            ));
            self.emit(json!({"type":"notice", "tone":"error", "text":failure.to_string()}));
        }
        let active = snapshot
            .active()
            .filter(|round| round.summary.key.run_id == run_id);
        let key = active.map_or_else(
            || RoundKey::new(run_id, 0),
            |round| round.summary.key.clone(),
        );
        let mut report = StopReport {
            key: key.clone(),
            phase: active.map_or(Phase::Idle, |round| round.phase),
            code: failure.code,
            title: if stopped {
                "运行已停止"
            } else {
                "运行异常结束"
            }
            .into(),
            detail: failure.message,
            evidence: Vec::new(),
            candidate_ids: Vec::new(),
            suggestions: Vec::new(),
            outcome: None,
            inputs_stopped: None,
            controller_neutral: None,
            candidate_refs: Vec::new(),
            frame_preserved: None,
            frame_path: None,
        };
        if active.is_some() {
            let outcome = match failure.code {
                StopCode::User | StopCode::UserStopped => RoundOutcome::UserStopped,
                StopCode::DeviceLost => RoundOutcome::DeviceLost,
                _ => RoundOutcome::ScriptError,
            };
            if context.finish_run(&key, outcome, report.clone()).is_ok() {
                return;
            }
        }
        // SPEC-06：第 0 轮没有账本终态。先完成一次保护，再由同一份报告生成通知和弹窗。
        context.abort_with_report(&mut report);
        if report.code == StopCode::DeviceLost {
            self.publish_preparation_device_fault(&report);
        }
        self.on_event(WorkflowEvent::RunStopped {
            report: Arc::new(report),
        });
    }
}

fn validate_trainer_save_layout_request(payload: &Value) -> Result<(), GatewayError> {
    let Some(saves) = payload.get("saves").and_then(Value::as_object) else {
        return Ok(());
    };
    let Some(entries) = saves.get("saves").and_then(Value::as_array) else {
        return Ok(());
    };
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        match entry.get("layout") {
            Some(Value::Object(_)) => {}
            Some(_) => return Err(GatewayError::new("每个玩家存档的 layout 必须是对象。")),
            None => return Err(GatewayError::new("每个玩家存档都必须提供 layout。")),
        }
    }
    Ok(())
}

fn decode_hunt(payload: Value) -> Result<HuntRequest, GatewayError> {
    // SPEC-9C：显式空数组表示没有编辑，null 和混用的单项载荷均不能当成缺省兼容请求。
    if payload.get("delayUpdate").is_some()
        // SPEC-09：批量列表中任一更新形状错误，整次请求都在冻结和修订号分配之前拒绝。
        || payload.get("delayUpdates").is_some_and(|u| {
            !u.as_array().is_some_and(|items| items.iter().all(Value::is_object))
        })
        || payload
            .get("starterDelayUpdates")
            .is_some_and(|u| !u.is_object())
    {
        return Err(config_payload_error(GatewayError::new(
            "定点 delay 更新格式无效",
        )));
    }
    decode(payload).map_err(config_payload_error)
}

fn error(cause: impl std::fmt::Display) -> GatewayError {
    GatewayError::from_error(cause)
}

fn config_error(cause: impl std::fmt::Display) -> GatewayError {
    let message = cause.to_string();
    // SPEC-9C：残缺或类型错误的请求草稿与磁盘文件无关，不能提示玩家备份并重建原配置。
    if message.contains(HUNT_REQUEST_REJECTED) {
        return GatewayError {
            message,
            code: Some("CONFIG_INVALID".into()),
            limit: None,
            view_total: None,
            guidance: Some("请重新打开定点页面读取当前配置后再提交。".into()),
        };
    }
    GatewayError {
        message: if message.contains("备份") && message.contains("重新配置") {
            message
        } else {
            format!("定点配置读取失败，请先备份原文件后重新配置：{message}")
        },
        code: Some("CONFIG_INVALID".into()),
        limit: None,
        view_total: None,
        guidance: None,
    }
}

/// SPEC-39/9C：全自动设置读写失败时文件保持原样。
fn full_auto_error(cause: impl std::fmt::Display) -> GatewayError {
    GatewayError::coded(
        "CONFIG_INVALID",
        format!("全自动设置无效，原有内容未作改动。{cause}"),
    )
}

fn lacks(items: &[ReadinessCheckItem], id: &str) -> bool {
    items
        .iter()
        .any(|item| item.id == id && item.status == ReadinessCheckStatus::Missing)
}

/// SPEC-39：全自动页没有测种配置和脚本两项设置。号码这一段的开局和取名都由程序完成，不列脚本。
/// 没有画面时无从核对眼睛范围，只报告视频源；确实没有模板时直接写明缺少模板。
fn full_auto_tid_items(items: &mut Vec<ReadinessCheckItem>, template: bool) {
    let no_video = lacks(items, "video");
    items.retain_mut(|item| match item.id.as_str() {
        "tidSeed" => false,
        "seedConfig" => {
            item.label = "小卡比兽眼睛".into();
            if !template {
                item.why = "缺少眼睛模板，请在「TID 乱数」的测种配置中截取".into();
            }
            !template || !no_video
        }
        _ => true,
    });
}

/// SPEC-39：御三家测种前会自动寻找眼睛（SPEC-38），只有随附的测种配置缺失时才需要玩家处理。
fn full_auto_starter_items(items: &mut Vec<ReadinessCheckItem>, seed: bool) {
    items.retain_mut(|item| {
        item.label = match item.id.as_str() {
            "target" => "御三家条件",
            "parameters" => "御三家轮数",
            "delay" => "御三家 delay",
            "seedConfig" if seed => return false,
            "seedConfig" => {
                item.why = "缺少随程序附带的 config_starter.json".into();
                "御三家测种"
            }
            _ => return true,
        }
        .into();
        true
    });
}

/// SPEC-39：石台前没有别的角色会眨眼，时序固定。眼睛每次运行都由程序自己找（SPEC-38），
/// 不读玩家的测种配置，因此没有模板。
fn park_seed() -> (SeedKind, HuntSeedTemplate) {
    let unset = Rect {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    let seed = HuntSeedTemplate {
        template: None,
        capture: BlinkCaptureConfig {
            region: unset,
            threshold: 0.9,
            entry: BlinkEntryMode::Automated,
            timeout_ms: automated_capture_timeout_ms(SeedKind::Normal),
        },
        npc: 0,
        one_pk_npc: false,
        timeline: TimelineConfig {
            npc: 0,
            pokemon_npc: 0,
            white_delay_sec: 0.0,
            advance_delay: 0,
            advance_delay_2: 0,
        },
    };
    (SeedKind::Normal, seed)
}

/// SPEC-39：玫瑰公园全程由程序完成，不列脚本、队首和测种配置。它们只缺文字识别，已单列一项。
fn full_auto_park_items(items: &mut Vec<ReadinessCheckItem>, threshold: f64) {
    items.retain_mut(|item| {
        item.label = match item.id.as_str() {
            "target" => "宝可梦条件",
            "delay" => "delay",
            "parameters" => {
                // 判闪关闭时会把闪光当成普通的捉掉再重开。
                if threshold <= 0.0 {
                    item.status = ReadinessCheckStatus::Missing;
                    item.why = "判闪已关闭，请先在「定点乱数」把判闪阈值调到 0 以上".into();
                }
                "轮数与判闪"
            }
            "seedConfig" | "seed" | "shiny" | "advance" | "reverse" | "syncMode" => return false,
            _ => return true,
        }
        .into();
        true
    });
}

fn config_payload_error(cause: GatewayError) -> GatewayError {
    // SPEC-9C：请求在读取原件前已被拒绝。不能误报文件损坏，诱导玩家重建可用配置。
    config_error(format!("{}，{HUNT_REQUEST_REJECTED}。", cause.message))
}

fn existing_seed(config: &HuntConfig) -> Option<(SeedPair64, u64)> {
    let seed = config.extra.get("existingSeed")?;
    let word = |name| {
        let text = seed.get(name)?.as_str()?.trim();
        u64::from_str_radix(
            text.strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))
                .unwrap_or(text),
            16,
        )
        .ok()
    };
    let (s0, s1) = (word("seed0")?, word("seed1")?);
    (s0 != 0 || s1 != 0).then_some((SeedPair64(s0, s1), seed.get("adv")?.as_u64()?))
}

fn template_readiness((kind, template): &(SeedKind, HuntSeedTemplate)) -> TemplateReadiness<'_> {
    TemplateReadiness {
        kind: *kind,
        template: template.template.as_ref(),
        capture: template.capture,
    }
}

fn script_asset_slot(id: &str) -> &str {
    match id {
        "tidSeed" => "seed",
        "tidNaming" => "naming",
        _ => id,
    }
}

// SPEC-01/10/13：两种运行器均根据冻结副本中是否有测种脚本决定能否重开。
// 可选槽缺少 OCR 时保留首轮和磁盘选择，不能在下一轮先发脚本按键再报错。
fn admitted_scripts(mut scripts: FrozenScripts, result: &PreflightResult) -> FrozenScripts {
    if !seed_ready(result) {
        scripts.remove("seed");
    }
    scripts
}

/// 能否重开游戏进入下一轮。
fn seed_ready(result: &PreflightResult) -> bool {
    !result.items.iter().any(|item| {
        script_asset_slot(&item.id) == "seed" && item.status == ReadinessCheckStatus::Warn
    })
}

fn require_ready(
    result: &PreflightResult,
    failures: &BTreeMap<String, String>,
) -> Result<(), GatewayError> {
    if result.ready() {
        Ok(())
    } else {
        Err(missing_required(&result.items, failures))
    }
}

fn missing_required(
    items: &[ReadinessCheckItem],
    failures: &BTreeMap<String, String>,
) -> GatewayError {
    let details = items
        .iter()
        .filter(|item| item.required && item.status == ReadinessCheckStatus::Missing)
        .map(|item| {
            // SPEC-24 / 实机审查 #7: 启动门禁复用脚本预检的具体资源错误，玩家可直接定位坏标签。
            let reason = failures
                .get(script_asset_slot(&item.id))
                .unwrap_or(&item.why);
            format!("{}：{reason}", item.label)
        })
        .collect::<Vec<_>>()
        .join("；");
    GatewayError::coded("PREFLIGHT_BLOCKED", details)
}

fn admission(decision: ReadinessDecision) -> Result<RunPermit, GatewayError> {
    decision.admission.map_err(|rejection| match rejection {
        arbiter::ReadinessRejection::MissingRequired => {
            missing_required(&decision.items, &BTreeMap::new())
        }
        arbiter::ReadinessRejection::Admission(err) => {
            GatewayError::coded("RUN_BUSY", format!("无法启动自动任务：{err}"))
        }
    })
}

fn preflight_wire(
    result: &PreflightResult,
    hunt: Option<&HuntConfig>,
    tid: Option<&TidConfig>,
    delay: Option<&HuntDelay>,
    failures: &BTreeMap<String, String>,
) -> Value {
    let spec = hunt
        .and_then(|config| HuntRecipe::resolve(config).ok())
        .and_then(HuntRecipe::managed)
        .map(|r| r.spec());
    let items: Vec<_> = result.items.iter().map(|item| {
        let id = item.id.as_str();
        let group = match id {
            "video" | "easycon" | "deviceGeneration" => "device",
            "seedConfig" | "transitionConfig" | "existingSeed" => "seed",
            "ocr" | "reverseOcr" => "ocr",
            "seed" | "tidSeed" | "tidNaming" | "advance" | "shiny" | "reverse" | "transition" | "escape" => "script",
            _ => "target",
        };
        let mut row = json!({"id": id, "group": group, "label": item.label, "required": item.required, "status": item.status, "why": item.why});
        if let Some(reason) = failures.get(script_asset_slot(id)) { row["detail"] = json!(reason); }
        if id == "delay" && let Some(delay) = delay { row["delay"] = json!(delay); }
        let fix = match id {
            "video" => Some(json!({"kind": "connectVideo"})),
            "easycon" => Some(json!({"kind": "connectEasyCon"})),
            "seedConfig" => hunt.map(|config| spec.map_or(config.seed_config_id.as_str(),|spec|spec.seed.0)).or_else(|| tid.map(|config| config.seed_config_id.as_str())).map(|id| json!({"kind":"editSeedConfig", "configId": id})),
            "transitionConfig" => hunt.and_then(|config| config.extra.get("transitionConfigId")).map(|id| json!({"kind":"editSeedConfig", "configId": id})),
            "existingSeed" => Some(json!({"kind":"enterSeed"})),
            "target" | "targets" => Some(json!({"kind":"addTarget"})),
            "ocr" | "reverseOcr" => Some(json!({"kind":"openOcr"})),
            slot if group == "script" => Some(json!({"kind":"pickScript", "slot":slot})),
            _ => None,
        };
        if item.status != ReadinessCheckStatus::Ok && let Some(fix) = fix { row["fix"] = fix; }
        row
    }).collect();
    let mut projection = json!({"items": items});
    if let Some(id) = &result.request_id {
        projection["requestId"] = json!(id);
    }
    if let Some(revision) = result.config_revision {
        projection["configRevision"] = json!(revision);
    }
    if let Some(generation) = result.device_generation {
        projection["deviceGeneration"] =
            json!({"video": generation.video, "controller": generation.controller});
    }
    projection
}

impl AutomationSink for CoreGateway {
    fn on_seed_captured(&self, seed: SeedPair64, kind: TaskKind) {
        // SPEC-15: 三个自动入口与手动测种、试测共享同一个存储和广播事件。
        let source = match kind {
            TaskKind::Hunt => "hunt",
            TaskKind::Starter => "starter",
            TaskKind::Tid => "tid",
            // 火红叶绿不经珍钻的测种，不会走到这里。
            TaskKind::Frlg => "frlg",
        };
        self.record_last_successful_seed(seed, source);
    }

    fn on_blink_sample(&self, video_gen: u64, sample: Option<BlinkSample>) {
        match sample {
            Some(sample) => self.publish_blink_sample(video_gen, None, sample),
            None => self.clear_blink_sample(Some(video_gen)),
        }
    }

    fn on_event(&self, event: WorkflowEvent) {
        let wire = match event {
            WorkflowEvent::RunPreparing {
                run_id,
                kind,
                start_point,
                loop_mode,
                started_at,
                video_gen,
                controller_gen,
            } => {
                self.mark_full_auto(&run_id, json!({"type":"run.preparing", "runId":run_id, "kind":kind, "startPoint":start_point, "loop":loop_mode, "startedAt":started_at, "deviceGeneration":{"video":video_gen,"controller":controller_gen}}))
            }
            WorkflowEvent::RunStarted {
                run_id,
                kind,
                start_point,
                loop_mode,
                started_at,
            } => {
                self.mark_full_auto(&run_id, json!({"type":"run.started", "runId":run_id, "kind":kind, "startPoint":start_point, "loop":loop_mode, "startedAt":started_at}))
            }
            WorkflowEvent::RoundStarted { summary } => {
                json!({"type":"round.started", "summary":round_summary_wire(&summary)})
            }
            WorkflowEvent::RoundUpdated { summary } => {
                json!({"type":"round.updated", "summary":round_summary_wire(&summary)})
            }
            WorkflowEvent::PhaseChanged {
                key,
                phase,
                label,
                attempt,
                of,
            } => {
                let mut event = json!({"type":"phase", "runId":key.run_id, "round":key.round, "phase":phase, "label":label});
                if let Some(attempt) = attempt {
                    event["attempt"] = json!(attempt);
                }
                if let Some(of) = of {
                    event["of"] = json!(of);
                }
                event
            }
            WorkflowEvent::CaptureProgress {
                key,
                done,
                total,
                mode,
            } => {
                json!({"type":"capture.progress", "runId":key.run_id, "round":key.round, "done":done, "total":total, "mode":match mode { CaptureWireMode::Seed=>"seed", CaptureWireMode::Tid=>"tid", CaptureWireMode::Correction=>"correction" }})
            }
            WorkflowEvent::SearchSnapshotPublished { snapshot } => {
                // 保持与前端 SearchSnapshot 契约及 legacy 回退同构：始终携带 seed 对象与 searchId，
                // 同时保留顶层 seed0/seed1 兼容已有消费者，避免轮次记录读取 snapshot.seed.seed0 崩溃。
                let mut seed_obj = json!({});
                let mut wire = json!({"runId":snapshot.run_id, "round":snapshot.round, "snapshotId":snapshot.snapshot_id, "searchId":snapshot.snapshot_id, "seedEpoch":snapshot.seed_epoch,
                    "kind":match snapshot.kind { SearchSnapshotKind::Initial=>"initial", SearchSnapshotKind::Refilter=>"refilter", SearchSnapshotKind::Reseed=>"reseed", SearchSnapshotKind::Legacy=>"legacy" },
                    "createdAt":snapshot.created_at, "status":snapshot.status, "rawCount":snapshot.raw_count, "reachableCount":snapshot.reachable_count});
                if let Some(reason) = snapshot.reason {
                    wire["reason"] = json!(reason);
                }
                if let Some(parent) = snapshot.parent_snapshot_id {
                    wire["parentSnapshotId"] = json!(parent);
                }
                for (field, input) in [("seed0", snapshot.seed0), ("seed1", snapshot.seed1)] {
                    if let Some(raw) = input {
                        let normalized = u64::from_str_radix(&raw, 16)
                            .map(|value| format!("{value:016X}"))
                            .unwrap_or(raw);
                        wire[field] = json!(normalized);
                        seed_obj[field] = json!(normalized);
                    }
                }
                wire["seed"] = seed_obj;
                if let Some(id) = snapshot.locked_row_id {
                    wire["lockedRowId"] = json!(id);
                }
                if let Some(adv) = snapshot.locked_adv {
                    wire["lockedAdv"] = json!(adv);
                }
                self.remember_search(
                    &snapshot.snapshot_id,
                    &snapshot.run_id,
                    snapshot.round,
                    wire.clone(),
                );
                json!({"type":"search.snapshot", "snapshot":wire})
            }
            WorkflowEvent::TargetLocked {
                key,
                candidate,
                researched,
                snapshot_id,
            } => {
                json!({"type":"target.locked", "runId":key.run_id, "round":key.round, "candidate":candidate_wire(&candidate), "researched":researched, "snapshotId":snapshot_id})
            }
            WorkflowEvent::TargetCleared { key } => {
                json!({"type":"target.cleared", "runId":key.run_id, "round":key.round})
            }
            WorkflowEvent::ProgressUpdated { progress } => {
                json!({"type":"progress", "progress":progress_wire(&progress)})
            }
            WorkflowEvent::ProgressCleared { run_id } => {
                json!({"type":"progress.clear", "runId":run_id})
            }
            WorkflowEvent::TimelineAppended { item } => {
                json!({"type":"timeline", "item":timeline_wire(&item)})
            }
            WorkflowEvent::NamingFinished { result } => {
                let wire = json!({"runId":result.run_id, "round":result.round, "targetTid":result.target_tid, "targetAdv":result.target_adv,
                    "triggerAdv":result.trigger_adv, "actualAdv":result.actual_adv, "waitedMs":result.waited_ms, "readTid":result.read_tid, "landedAdv":result.landed_adv,
                    "status":match result.status { NamingStatus::Done=>"done", NamingStatus::SkippedLate=>"skippedLate", NamingStatus::Failed=>"failed" }});
                json!({"type":"naming.result", "result":wire})
            }
            WorkflowEvent::TidRowsPublished {
                key,
                total,
                matches,
            } => {
                self.remember_tid_targets(&key, &matches);
                json!({"type":"tid.rows", "runId":key.run_id, "round":key.round, "total":total, "matches":matches})
            }
            WorkflowEvent::DelayEstimateChanged {
                species,
                starter,
                next_estimate,
                delay_revision,
                reason,
            } => {
                json!({"type":"delay.estimate", "species":species, "starter":starter, "nextEstimate":next_estimate, "reason":reason, "delayRevision":delay_revision})
            }
            WorkflowEvent::RunStopping { run_id, by_user } => {
                json!({"type":"run.stopping", "runId":run_id, "by":if by_user {"user"} else {"system"}})
            }
            WorkflowEvent::RunReleasing { run_id } => {
                json!({"type":"run.releasing", "runId":run_id})
            }
            WorkflowEvent::RunStopped { report } => {
                // 任意停机路径兜底清理自动测种/校正覆盖层，防止画面残留识别框。
                self.clear_blink_sample(None);
                json!({"type":"run.stopped", "report":stop_report_wire(&report)})
            }
        };
        let activity = matches!(
            wire["type"].as_str(),
            Some(
                "run.preparing" | "run.started" | "run.stopping" | "run.releasing" | "run.stopped"
            )
        );
        if wire["type"] == "run.stopped" {
            // SPEC-LOCK：玩家看到 run.stopped 即可再次启动，此时手柄预留和运行槽均已释放，
            // 运行登记也必须同时交还，否则紧接着的启动会被误拒为 RUN_BUSY。持锁发布使两者对外
            // 同时生效：收到事件后的启动必定看到空闲，看到空闲的一方也必定能取到该事件。
            match wire["report"]["runId"].as_str().map(str::to_owned) {
                Some(run_id) => self.runs.unregister_after(&run_id, || self.emit(wire)),
                None => self.emit(wire),
            }
        } else {
            self.emit(wire);
        }
        if activity {
            self.sync_activity();
        }
    }

    fn on_script_output(
        &self,
        alert: bool,
        message: &str,
        location: &ecs_runtime::ScriptLocation,
        key: Option<&RoundKey>,
    ) {
        self.publish_script_output(alert, message, location, key);
    }

    fn on_log(
        &self,
        _phase: Phase,
        source: &'static str,
        key: Option<&RoundKey>,
        level: AutomationLogLevel,
        text: String,
    ) {
        let level = match level {
            AutomationLogLevel::Debug => LogLevel::Debug,
            AutomationLogLevel::Info => LogLevel::Info,
            AutomationLogLevel::Warn => LogLevel::Warn,
        };
        let mut message = LogMessage::new(wall_ms(), level, source, text);
        if let Some(key) = key {
            message.run_id = Some(key.run_id.clone());
            message.round = Some(key.round);
        }
        self.logs.publish(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::STOP_TIMEOUT;
    use std::{sync::mpsc, time::Instant};

    type TakeoverHook = Box<dyn FnOnce() + Send>;

    /// 接管键盘的那一刻执行一次 `at_takeover`，此时运行已占槽、尚未登记。
    #[derive(Default)]
    struct TakeoverHost {
        inner: crate::HeadlessHostPorts,
        at_takeover: Mutex<Option<TakeoverHook>>,
    }

    impl crate::GatewayHostPorts for TakeoverHost {
        fn write_clipboard(&self, text: &str) -> Result<(), GatewayError> {
            self.inner.write_clipboard(text)
        }
        fn save_path(&self, name: &str) -> Result<Option<std::path::PathBuf>, GatewayError> {
            self.inner.save_path(name)
        }
        fn toast(&self, event: &notifier::TerminalEvent) -> Result<(), GatewayError> {
            self.inner.toast(event)
        }
        fn secret_cipher(&self) -> Arc<dyn notifier::SecretCipher> {
            self.inner.secret_cipher()
        }
        fn takeover(&self) -> Result<(), GatewayError> {
            if let Some(hook) = self.at_takeover.lock().unwrap().take() {
                hook();
            }
            Ok(())
        }
    }

    /// SPEC-LOCK / FR-63：珍钻的停止请求绑定运行编号。登记前、接管期间和登记后按本次编号停止都有效，
    /// 上一次的编号迟到不影响本次运行。
    #[test]
    fn numbered_stop_ends_only_the_bound_task() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Stop {
            Stale,
            BeforeRegister,
            Takeover,
            Running,
        }
        let press = |core: &CoreGateway, run: u64| {
            core.request("task.stop", json!({"runId": run.to_string()}))
                .unwrap();
        };
        let host = Arc::new(TakeoverHost::default());
        let dir = tempfile::tempdir().unwrap();
        let mut options = crate::GatewayOptions::new(dir.path(), dir.path());
        options.host = host.clone();
        let core = CoreGateway::new(options).unwrap();
        core.controller_port()
            .connect_with(
                "COM17",
                Box::new(controller_port::MockEasyConTransport::new()),
            )
            .unwrap();
        let mut last = 0;
        for stop in [
            Stop::Running,
            Stop::Stale,
            Stop::BeforeRegister,
            Stop::Takeover,
        ] {
            let events = core.subscribe_events();
            let generation = core.automation_devices().generation;
            let controller = core
                .reserve_automation_controller(generation.controller)
                .unwrap();
            assert_eq!(core.stoppable_run(), None);
            let permit = arbiter::ReadinessChecker::default()
                .check_and_prepare(&(), &core.arbiter, StopPlan::default())
                .admission
                .unwrap();
            let run = permit.run_number();
            assert_eq!(core.stoppable_run(), Some(run));
            // 上一次运行的迟到停止。
            press(&core, last);
            match stop {
                Stop::BeforeRegister => press(&core, run),
                Stop::Takeover => {
                    let core = core.clone();
                    *host.at_takeover.lock().unwrap() = Some(Box::new(move || press(&core, run)));
                }
                Stop::Running | Stop::Stale => {}
            }
            let config = TidConfig::default();
            let (cancelled, seen) = mpsc::channel();
            let result = core.launch_automation(
                permit,
                generation,
                controller,
                RunInfo {
                    kind: TaskKind::Tid,
                    start_point: config.start,
                    loop_mode: config.loop_mode,
                    started_at: wall_ms(),
                },
                move || {
                    assert!(
                        matches!(stop, Stop::Running | Stop::Stale),
                        "{stop:?} 不得写盘"
                    );
                    Ok(None)
                },
                move |gateway, context| {
                    press(gateway, if stop == Stop::Running { run } else { last });
                    cancelled
                        .send(context.permit.cancel_token().is_cancelled())
                        .unwrap();
                    Err(WorkflowFailure::script("用例结束"))
                },
            );
            match stop {
                Stop::Running | Stop::Stale => {
                    result.unwrap();
                    let stopped = seen.recv_timeout(STOP_TIMEOUT).unwrap();
                    assert_eq!(stopped, stop == Stop::Running, "{stop:?}");
                }
                _ => assert!(result.unwrap_err().message.contains("启动已取消")),
            }
            let deadline = Instant::now() + STOP_TIMEOUT;
            while core.run_active() {
                assert!(Instant::now() < deadline, "{stop:?} 未完成收尾");
                std::thread::yield_now();
            }
            let stopping = events
                .try_iter()
                // 任务自己失败也会发布 `run.stopping`，来源是 `system`。
                .filter(|e| e.event["type"] == "run.stopping" && e.event["by"] == "user")
                .count();
            assert_eq!(stopping, usize::from(stop == Stop::Running), "{stop:?}");
            assert!(!core.controller_port().output().input_locked(), "{stop:?}");
            last = run;
        }
    }

    #[test]
    fn preparation_failure_and_cancel_publish_round_zero_before_reconnect() {
        // SPEC-LOCK/LOOP：准备事件已发、尚无轮次时，玩家取消和工作线程失败都要结束页面忙碌态。
        // 直接在网关放行的工作线程内触发，避免在启动回执后抢时间而误测到第一轮。
        for cancel in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let core =
                CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
            let serial = controller_port::MockEasyConTransport::new();
            core.controller_port()
                .connect_with("COM17", Box::new(serial.clone()))
                .unwrap();
            let rx = core.subscribe_events();
            let generation = core.automation_devices().generation;
            let controller = core
                .reserve_automation_controller(generation.controller)
                .unwrap();
            let permit = arbiter::ReadinessChecker::default()
                .check_and_prepare(&(), &core.arbiter, StopPlan::default())
                .admission
                .unwrap();
            let config = TidConfig::default();
            let receipt = core
                .launch_automation(
                    permit,
                    generation,
                    controller,
                    RunInfo {
                        kind: TaskKind::Tid,
                        start_point: config.start,
                        loop_mode: config.loop_mode,
                        started_at: wall_ms(),
                    },
                    || Ok(None),
                    move |gateway, context| {
                        if cancel {
                            gateway
                                .request("task.stop", json!({"runId":context.permit.run_id()}))
                                .unwrap();
                            context.check().map(|()| None)
                        } else {
                            Err(WorkflowFailure::script("首轮前准备失败"))
                        }
                    },
                )
                .unwrap();
            let deadline = Instant::now() + STOP_TIMEOUT;
            while core.run_active() {
                assert!(Instant::now() < deadline, "首轮前未完成收尾");
                std::thread::yield_now();
            }
            let live: Vec<_> = rx.try_iter().map(|e| e.event).collect();
            for events in [live, core.snapshot_bundle().events] {
                // SPEC-LOCK：重连仍须先知道是哪次准备，再收到唯一的第 0 轮报告，不能伪造第 1 轮。
                let transitions: Vec<_> = events
                    .iter()
                    .filter(|e| {
                        matches!(
                            e["type"].as_str(),
                            Some("run.preparing" | "run.started" | "round.started" | "run.stopped")
                        )
                    })
                    .collect();
                assert_eq!(transitions.len(), 2, "{transitions:?}");
                assert_eq!(transitions[0]["type"], "run.preparing");
                assert_eq!(transitions[0]["runId"], receipt["runId"]);
                assert_eq!(transitions[1]["type"], "run.stopped");
                let report = &transitions[1]["report"];
                assert_eq!(report["runId"], receipt["runId"]);
                assert_eq!(report["round"], 0);
                assert_eq!(
                    report["code"],
                    if cancel { "userStopped" } else { "scriptError" }
                );
            }
            assert!(!core.controller_port().output().input_locked());
            assert!(
                serial
                    .reports()
                    .iter()
                    .all(|r| *r == controller_port::SwitchReport::NEUTRAL)
            );
            core.shutdown_drain().unwrap();
        }
    }

    #[test]
    fn hunt_freeze_uses_six_current_slots_even_with_legacy_sync_paths() {
        let dir = tempfile::tempdir().unwrap();
        let scripts_dir = dir.path().join("scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        std::fs::write(scripts_dir.join("valid.txt"), "A 20").unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), &scripts_dir)).unwrap();
        let store = dir.path().join("automation");
        std::fs::create_dir_all(&store).unwrap();
        // SPEC-09: 历史路径可能仍存在、已删除或留空，六槽冻结与诊断不依赖它们。
        for legacy in [Some("deleted.txt"), Some("valid.txt"), None] {
            let raw = json!({"starterShinyThresholdSec":5.0, "starterDelaysBySpecies":{}, "transitionReserve":1, "scripts":{
                "seed":"valid.txt", "advance":"valid.txt", "shiny":"valid.txt",
                "transition":"valid.txt", "reverse":"valid.txt", "escape":"missing.txt",
                "sync_switch":legacy, "sync_shiny":legacy, "naming":"valid.txt"
            }});
            std::fs::write(store.join("hunt.json"), raw.to_string()).unwrap();
            let config = core.config.hunt().unwrap();
            assert_eq!(config.scripts["sync_switch"].as_deref(), legacy);
            assert_eq!(config.scripts["sync_shiny"].as_deref(), legacy);
            let (scripts, failures) = core.freeze_hunt_scripts(&config);
            assert_eq!(
                scripts.keys().map(String::as_str).collect::<Vec<_>>(),
                ["advance", "reverse", "seed", "shiny", "transition"]
            );
            assert_eq!(
                failures.keys().map(String::as_str).collect::<Vec<_>>(),
                ["escape"]
            );
        }
    }

    /// SPEC-37：命中的号码先成为当前玩家存档，御三家再从重开游戏开始；已保存的定点设置不变。
    #[test]
    fn spec37_a_matched_id_is_used_by_the_starter_that_follows() {
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let ids = TidHit { tid: 11, sid: 22 };
        assert!(core.starter_after_request(Some(ids)).is_err(), "未选御三家");

        let mut config = core.request("hunt.getConfig", json!({})).unwrap();
        config["target"]["species"] = json!(387);
        config["starterAuto"] = json!(true);
        config["start"] = json!("capture");
        core.request("hunt.saveConfig", json!({"config": config}))
            .unwrap();
        let before = core.request("hunt.getConfig", json!({})).unwrap();
        let request = core.starter_after_request(Some(ids)).unwrap();
        assert_eq!(request.config["start"], "script");
        assert_eq!(request.config["profile"]["tid"], 11);
        assert_eq!(request.config["profile"]["sid"], 22);

        // 没有设备时不能启动，但号码已经记下。同一号码再次命中不重复新增。
        for _ in 0..2 {
            core.start_starter_after("小雨", ids);
            assert!(!core.run_active());
            let saves = core.request("saves.get", json!({})).unwrap();
            let list = saves["saves"].as_array().unwrap();
            assert_eq!(list.len(), 2, "{saves}");
            let save = list
                .iter()
                .find(|save| save["id"] == saves["active"])
                .unwrap();
            assert_eq!((&save["tid"], &save["sid"]), (&json!(11), &json!(22)));
            assert_eq!(save["name"], "小雨 441803");
        }
        assert_eq!(core.request("hunt.getConfig", json!({})).unwrap(), before);
    }

    /// SPEC-39：全自动刷到号码后只用自己的御三家设置接续，不读也不写定点乱数页的配置。
    #[test]
    fn spec39_full_auto_continues_with_its_own_starter() {
        use bdsp_automation::hunt::RoundConfigProvider;
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let mut hunt = core.request("hunt.getConfig", json!({})).unwrap();
        hunt["target"]["species"] = json!(387);
        hunt["starterAuto"] = json!(true);
        core.request("hunt.saveConfig", json!({"config": hunt}))
            .unwrap();
        let file = dir.path().join("automation/hunt.json");
        let before = std::fs::read(&file).unwrap();

        let mut config = core.request("auto.getConfig", json!({})).unwrap();
        config["starter"] = json!({"species":393, "groups":[{"shiny":"star"}]});
        config["starterDelay"] = json!(24);
        core.request("auto.saveConfig", json!({"config": config}))
            .unwrap();
        // 每轮重读的来源也不同：同一时刻两页各得各的目标与 delay。
        let own = core.round_provider(Some(FullAutoMode::Starter)).unwrap();
        let round = own.latest_round_params(393, true).unwrap();
        assert_eq!(round.delay, 24);
        assert_eq!(round.target.unwrap().species, 393);
        let page = core.round_provider(None).unwrap();
        assert_eq!(page.latest_round_params(393, true).unwrap().delay, 66);

        let events = core.subscribe_events();
        let ids = TidHit { tid: 11, sid: 22 };
        for (mode, notices) in [(FullAutoMode::Tid, 0), (FullAutoMode::Both, 1)] {
            core.continue_full_auto("小雨", ids, mode);
            let saves = core.request("saves.get", json!({})).unwrap();
            assert_eq!(saves["saves"].as_array().unwrap().len(), 2);
            let starter = core.config.full_auto_starter().unwrap();
            assert_eq!((starter.profile.tid, starter.profile.sid), (11, 22));
            // 没有设备时接不下去，须告诉玩家原因。
            let found: Vec<_> = events
                .try_iter()
                .filter(|event| event.event["type"] == "notice")
                .map(|event| event.event["text"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(found.len(), notices, "{found:?}");
            assert!(found.iter().all(|text| text.contains("视频源")));
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    /// SPEC-39：玫瑰公园反查得出唯一结果时写回自己的 delay，下一轮就用；结果不唯一时不改。
    /// 样本不进共用的校准库，定点乱数页的文件也不变。
    #[test]
    fn spec39_the_park_keeps_the_measured_delay_for_the_next_round() {
        use bdsp_automation::hunt::RoundConfigProvider;
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let mut config = core.request("auto.getConfig", json!({})).unwrap();
        config["mode"] = json!("park");
        core.request("auto.saveConfig", json!({"config": config}))
            .unwrap();
        let park = core.round_provider(Some(FullAutoMode::Park)).unwrap();
        let delay = || park.latest_round_params(249, false).unwrap().delay;
        assert_eq!(delay(), 100);
        assert_eq!(
            park.record_delay_sample(249, false, vec![72, 80])
                .unwrap()
                .0,
            100
        );
        assert_eq!(delay(), 100);
        assert_eq!(
            park.record_delay_sample(249, false, vec![72]).unwrap().0,
            72
        );
        assert_eq!(delay(), 72);
        let saved = core.request("auto.getConfig", json!({})).unwrap();
        assert_eq!(saved["park"]["delays"], json!({"249": 72}));
        let samples = core
            .request("hunt.delaySamples", json!({"species": 249}))
            .unwrap();
        assert_eq!(samples["rows"], json!([]));
        assert!(!dir.path().join("automation/hunt.json").exists());
    }

    /// SPEC-39：玫瑰公园的清单不出现脚本、队首和测种配置，判闪关闭时不能开始。
    #[test]
    fn spec39_the_park_checklist_only_lists_what_the_player_can_fix() {
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let mut config = core.request("auto.getConfig", json!({})).unwrap();
        config["mode"] = json!("park");
        let mut hunt = core.request("hunt.getConfig", json!({})).unwrap();
        for (threshold, status) in [(4.0, "ok"), (0.0, "missing")] {
            hunt["shinyThresholdSec"] = json!(threshold);
            core.request("hunt.saveConfig", json!({"config": hunt}))
                .unwrap();
            let checks = core
                .request("auto.preflight", json!({"config": config}))
                .unwrap();
            let items = checks["items"].as_array().unwrap();
            let known = [
                "target",
                "parameters",
                "delay",
                "video",
                "easycon",
                "ocr",
                "reverseOcr",
            ];
            for item in items {
                assert!(known.contains(&item["id"].as_str().unwrap()), "{item}");
            }
            let parameters = items.iter().find(|item| item["id"] == "parameters");
            assert_eq!(parameters.unwrap()["status"], status, "{checks}");
        }
    }

    /// SPEC-39：没连设备时只报设备，确实缺少的模板直接写明，不出现脚本与测种配置。
    #[test]
    fn spec39_each_missing_reason_is_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let mut config = core.request("auto.getConfig", json!({})).unwrap();
        config["targets"] = json!([123456]);
        config["trainer"] = json!({"look":0, "name":"小雨", "pinyin":"xiao yu"});
        for (mode, start) in [
            ("both", "script"),
            ("tid", "capture"),
            ("starter", "script"),
        ] {
            config["mode"] = json!(mode);
            config["start"] = json!(start);
            let checks = core
                .request("auto.preflight", json!({"config": config}))
                .unwrap();
            let items = checks["items"].as_array().unwrap();
            assert!(
                items
                    .iter()
                    .all(|item| item["group"] != "script" || item["id"] == "tidNaming"),
                "{checks}"
            );
            let missing: Vec<_> = items
                .iter()
                .filter(|item| item["required"] == true && item["status"] == "missing")
                .map(|item| item["id"].as_str().unwrap())
                .filter(|id| *id != "ocr")
                .collect();
            let mut unique = missing.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), missing.len(), "{checks}");
            assert!(missing.contains(&"video") && missing.contains(&"easycon"));
            for item in items {
                let why = item["why"].as_str().unwrap();
                assert!(!why.contains("尚无眼睛模板"), "{checks}");
            }
        }
    }

    #[test]
    fn gateway_starter_fallback_tracks_normal_delay_without_persisting_estimate() {
        let dir = tempfile::tempdir().unwrap();
        let scripts_dir = dir.path().join("scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), &scripts_dir)).unwrap();
        let fixed = |base| {
            json!({
                "strategy": "fixed",
                "base": base,
                "nextEstimate": base,
                "window": 5
            })
        };
        let mut config = core.request("hunt.getConfig", json!({})).unwrap();
        config["delay"] = fixed(72);
        config["delaysBySpecies"] = json!({"387": fixed(72)});
        core.request(
            "hunt.saveConfig",
            json!({
                "config": config,
                "delayUpdates": [{"species": 387, "starter": false, "delay": fixed(72)}]
            }),
        )
        .unwrap();

        // 首次开启托管时没有专属策略，返回值不得把 72 固化到 starterDelaysBySpecies。
        config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(true);
        let starter = core
            .request("hunt.saveConfig", json!({"config": config}))
            .unwrap();
        assert!(starter["starterDelaysBySpecies"].get("387").is_none());

        // 切回普通模式显式保存 74，再次开启托管应动态回退到 74。
        config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(false);
        config["delay"] = fixed(74);
        config["delaysBySpecies"]["387"] = fixed(74);
        core.request(
            "hunt.saveConfig",
            json!({
                "config": config,
                "delayUpdates": [{"species": 387, "starter": false, "delay": fixed(74)}]
            }),
        )
        .unwrap();
        config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(true);
        let starter = core
            .request("hunt.saveConfig", json!({"config": config}))
            .unwrap();
        assert_eq!(starter["delay"]["base"], 74);
        assert!(starter["starterDelaysBySpecies"].get("387").is_none());

        let persisted: Value = serde_json::from_slice(
            &std::fs::read(dir.path().join("automation/hunt.json")).unwrap(),
        )
        .unwrap();
        assert!(persisted["starterDelaysBySpecies"].get("387").is_none());
    }

    #[test]
    fn save_config_rejects_bad_delay_store_before_writing_hunt_file() {
        let dir = tempfile::tempdir().unwrap();
        let scripts_dir = dir.path().join("scripts");
        std::fs::create_dir_all(scripts_dir.clone()).unwrap();
        let automation = dir.path().join("automation");
        std::fs::create_dir_all(&automation).unwrap();
        let original = json!({
            "target": {"species": 387, "groups": [{"shiny": "either"}]},
            "starterAuto": false,
            "shinyThresholdSec": 4.0,
            "starterShinyThresholdSec": 5.0,
            "starterDelaysBySpecies": {}
        });
        let hunt_path = automation.join("hunt.json");
        std::fs::write(&hunt_path, serde_json::to_vec(&original).unwrap()).unwrap();
        let before = std::fs::read(&hunt_path).unwrap();
        // SPEC-9C: 不支持的校准库版本应在配置提交前失败，不能先改判闪阈值。
        std::fs::write(
            automation.join("delay-samples-v1.json"),
            br#"{"version":2,"legacy_baselines":{},"modes":{}}"#,
        )
        .unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), &scripts_dir)).unwrap();
        // 已有文件时全量草稿须含契约必填字段（SPEC-32/9C），这里只让校准库版本成为唯一问题。
        let mut config = serde_json::to_value(HuntConfig::default()).unwrap();
        config["shinyThresholdSec"] = json!(7.5);
        let result = core.request("hunt.saveConfig", json!({ "config": config }));
        let error = result.unwrap_err();
        assert!(
            error.message.contains("不支持此版本的 delay 样本库"),
            "{}",
            error.message
        );
        assert_eq!(std::fs::read(&hunt_path).unwrap(), before);
    }

    #[test]
    fn save_config_rejects_invalid_starter_delay_before_overwriting_valid_policy() {
        let dir = tempfile::tempdir().unwrap();
        let scripts_dir = dir.path().join("scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), &scripts_dir)).unwrap();
        let fixed = |base| {
            json!({
                "strategy": "fixed",
                "base": base,
                "nextEstimate": base,
                "window": 5
            })
        };
        let mut config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(true);
        config["starterDelaysBySpecies"] = json!({"387": fixed(77)});
        core.request("hunt.saveConfig", json!({"config": config}))
            .unwrap();
        let path = dir.path().join("automation/hunt.json");
        let before = std::fs::read(&path).unwrap();

        // SPEC-08 / SPEC-32：固定 78 超出 200 帧保护窗口，必须在写盘前拒绝。
        config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(true);
        let error = core
            .request(
                "hunt.saveConfig",
                json!({"config": config, "starterDelayUpdates": {"387": fixed(78)}}),
            )
            .unwrap_err();
        assert!(error.message.contains("小于 78 帧"), "{}", error.message);
        assert_eq!(std::fs::read(path).unwrap(), before);

        // 合法边界 0、1、66、77 仍可提交，普通模式的显式 100 不受影响。
        for value in [0, 1, 66, 77] {
            config = core.request("hunt.getConfig", json!({})).unwrap();
            config["starterAuto"] = json!(true);
            core.request(
                "hunt.saveConfig",
                json!({"config": config, "starterDelayUpdates": {"387": fixed(value)}}),
            )
            .unwrap();
        }
        config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(false);
        config["delay"] = fixed(100);
        config["delaysBySpecies"] = json!({"387": fixed(100)});
        core.request(
            "hunt.saveConfig",
            json!({"config": config, "delayUpdates": [{"species": 387, "starter": false, "delay": fixed(100)}]}),
        )
        .unwrap();
    }

    #[test]
    fn save_config_rejects_managed_species_without_registered_recipe() {
        let dir = tempfile::tempdir().unwrap();
        let scripts_dir = dir.path().join("scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), &scripts_dir)).unwrap();
        let mut config = core.request("hunt.getConfig", json!({})).unwrap();
        config["starterAuto"] = json!(true);
        config["target"]["species"] = json!(493);
        let error = core
            .request("hunt.saveConfig", json!({"config": config}))
            .unwrap_err();

        // SPEC-08 / SPEC-32：托管物种未注册时必须明确拒绝，不能降级写成自定义流程。
        assert!(
            error.message.contains("不支持全自动流程"),
            "{}",
            error.message
        );
        let saved = core.request("hunt.getConfig", json!({})).unwrap();
        assert_eq!(saved["starterAuto"], json!(false));
    }

    #[test]
    fn history_preserves_round_outcome_independently_of_the_stop_code() {
        use bdsp_ledger::RoundFrozen;
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let events = core.subscribe_events();
        let frozen = RoundFrozen {
            delay: 0,
            delay_revision: None,
            strategy: bdsp_ledger::DelayStrategy::Fixed,
            species: 481,
            target: None,
            script_wait_frames: 0,
            shiny_threshold_sec: None,
        };
        // SPEC-11 / SPEC-LOOP: 轮次判定与整次运行的停机原因是独立字段，历史按原判定归档。
        for (run, outcome, expected) in [
            ("unchecked", RoundOutcome::Unknown, "unknown"),
            ("confirmed", RoundOutcome::NotShiny, "notShiny"),
        ] {
            let key = RoundKey::new(run, 1);
            core.ledger
                .start_round(key, TaskKind::Hunt, Phase::Capture, 1, frozen.clone())
                .unwrap();
            let report: StopReport = serde_json::from_value(json!({
                "runId":run,"round":1,"phase":"capture","code":"completed",
                "title":"完成","detail":"","evidence":[],"candidateIds":[],"suggestions":[]
            }))
            .unwrap();
            let terminal = core.ledger.finish_run(2, outcome, report).unwrap();
            core.on_event(WorkflowEvent::RoundUpdated {
                summary: terminal.summary,
            });
            core.on_event(WorkflowEvent::RunStopped {
                report: terminal.report,
            });
            let history = core
                .request("records.rounds", json!({"runId":run}))
                .unwrap();
            assert_eq!(history.as_array().unwrap().len(), 1);
            assert_eq!(history[0]["outcome"], expected);
            let updated = events
                .try_iter()
                .find(|e| e.event["type"] == "round.updated")
                .unwrap()
                .event;
            assert_eq!(updated["summary"]["outcome"], expected);
            let stopped = events
                .try_iter()
                .find(|e| e.event["type"] == "run.stopped")
                .unwrap()
                .event;
            assert_eq!(stopped["report"]["code"], "completed");
        }
    }

    #[test]
    fn search_snapshot_wire_and_records_snapshots_always_include_seed_object() {
        use bdsp_automation::ports::SearchSnapshotWire;
        use bdsp_ledger::{CandidateColumns, CandidateTable, RoundFrozen};

        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let events = core.subscribe_events();
        let frozen = RoundFrozen {
            delay: 50,
            delay_revision: None,
            strategy: bdsp_ledger::DelayStrategy::Fixed,
            species: 481,
            target: None,
            script_wait_frames: 0,
            shiny_threshold_sec: None,
        };
        // 属性：无论快照类型与 seed0/seed1 是否缺省，运行中与停机后下发及查询的搜索快照都包含 seed 对象与 searchId，
        // 避免前端轮次记录读取 snapshot.seed.seed0 时触发未捕获异常导致黑屏。
        let kinds = [
            SearchSnapshotKind::Initial,
            SearchSnapshotKind::Refilter,
            SearchSnapshotKind::Reseed,
            SearchSnapshotKind::Legacy,
        ];
        let seed_cases = [
            (Some("0123456789abcdef"), Some("fedcba9876543210")),
            (Some("00000000000000aa"), None),
            (None, Some("00000000000000bb")),
            (None, None),
        ];
        for (idx, (kind, (seed0, seed1))) in kinds
            .into_iter()
            .flat_map(|k| seed_cases.into_iter().map(move |s| (k, s)))
            .enumerate()
        {
            let run_id = format!("snap-{idx}");
            let key = RoundKey::new(&run_id, 1);
            core.ledger
                .start_round(
                    key.clone(),
                    TaskKind::Hunt,
                    Phase::Search,
                    100 + idx as u64,
                    frozen.clone(),
                )
                .unwrap();
            let snapshot_id = format!("{run_id}:1:s1");
            core.ledger
                .set_candidates(
                    &key,
                    Some(snapshot_id.clone()),
                    Arc::new(CandidateTable::new(CandidateColumns::default()).unwrap()),
                )
                .unwrap();
            core.on_event(WorkflowEvent::SearchSnapshotPublished {
                snapshot: SearchSnapshotWire {
                    run_id: run_id.clone(),
                    round: 1,
                    snapshot_id: snapshot_id.clone(),
                    seed_epoch: 1,
                    kind,
                    reason: None,
                    parent_snapshot_id: None,
                    seed0: seed0.map(str::to_owned),
                    seed1: seed1.map(str::to_owned),
                    created_at: 200 + idx as u64,
                    status: "locked".into(),
                    raw_count: 1,
                    reachable_count: 1,
                    locked_row_id: None,
                    locked_adv: None,
                },
            });
            let expected_s0 = seed0.map(|s| s.to_ascii_uppercase());
            let expected_s1 = seed1.map(|s| s.to_ascii_uppercase());
            let check = |snap: &Value| {
                assert!(snap["seed"].is_object(), "snapshot 缺少 seed 对象: {snap}");
                assert_eq!(snap["seed"]["seed0"].as_str(), expected_s0.as_deref());
                assert_eq!(snap["seed"]["seed1"].as_str(), expected_s1.as_deref());
                assert_eq!(snap["searchId"].as_str(), Some(snapshot_id.as_str()));
            };
            let emitted = events
                .try_iter()
                .find(|e| {
                    e.event["type"] == "search.snapshot"
                        && e.event["snapshot"]["snapshotId"] == snapshot_id
                })
                .expect("应发出 search.snapshot 事件")
                .event;
            check(&emitted["snapshot"]);

            // 运行中查询 records.snapshots
            let during = core
                .request("records.snapshots", json!({"runId": run_id, "round": 1}))
                .unwrap();
            let during_arr = during.as_array().unwrap();
            assert_eq!(during_arr.len(), 1);
            check(&during_arr[0]);

            // 停机后再次查询 records.snapshots
            let report: StopReport = serde_json::from_value(json!({
                "runId": run_id, "round": 1, "phase": "search", "code": "user",
                "title": "已停止", "detail": "", "evidence": [], "candidateIds": [], "suggestions": []
            }))
            .unwrap();
            let _ = core
                .ledger
                .finish_run(300 + idx as u64, RoundOutcome::UserStopped, report)
                .unwrap();
            let after = core
                .request("records.snapshots", json!({"runId": run_id, "round": 1}))
                .unwrap();
            let after_arr = after.as_array().unwrap();
            assert_eq!(after_arr.len(), 1);
            check(&after_arr[0]);
        }
    }

    #[test]
    fn preflight_and_start_report_only_referenced_corrupt_labels() {
        let dir = tempfile::tempdir().unwrap();
        let builtin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script");
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), builtin)).unwrap();
        let repo = core.script_repository();
        let labels = dir.path().join("script-overrides/ImgLabel");
        std::fs::create_dir_all(&labels).unwrap();
        std::fs::write(labels.join("broken_label.IL"), "{").unwrap();
        let reason = repo.read_label("broken_label").unwrap_err().to_string();
        let payload = |naming| json!({"config":{"targets":[123456],"scripts":{"naming":naming}}});
        let check_naming = |naming| {
            let check = core.request("tid.preflight", payload(naming)).unwrap();
            check["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == "tidNaming")
                .unwrap()
                .clone()
        };
        assert_eq!(check_naming("取名.txt")["status"], "ok");
        let lib = dir.path().join("script-overrides/lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("vision.ecs"), "PRINT @broken_label").unwrap();
        for text in ["PRINT @broken_label", "IMPORT 'vision.ecs'"] {
            core.request("scripts.save", json!({"path":"bad.txt","text":text}))
                .unwrap();
            let check = check_naming("bad.txt");
            assert_eq!(check["status"], "missing");
            let start = core.request("tid.start", payload("bad.txt")).unwrap_err();
            let editor = core
                .request("scripts.run", json!({"path":"bad.txt","text":text}))
                .unwrap_err();
            for message in [
                check["detail"].as_str().unwrap(),
                start.message.as_str(),
                editor.message.as_str(),
            ] {
                assert!(message.contains("broken_label"), "{message}");
                assert!(message.contains(&reason), "{message}");
            }
        }
        // 同一坏标签不妨碍手动纯按键脚本通过编译并进入设备检查。
        let pure = core
            .request("scripts.run", json!({"path":"plain.txt","text":"A 20"}))
            .unwrap_err();
        assert!(pure.message.contains("请先连接伊机控"), "{pure}");
    }

    #[test]
    fn readiness_replays_correlations_and_tid_slot_fix() {
        let config = TidConfig::default();
        let request = Correlation {
            request_id: Some("tab-1".into()),
            config_revision: Some(7),
            device_generation: Some(GenerationWire {
                video: 2,
                controller: 6,
            }),
        };
        let devices = PreflightDevices {
            generation: DeviceGeneration {
                video: 3,
                controller: 6,
            },
            video_size: Some((1920, 1080)),
            controller_ready: true,
            ocr_ready: false,
        };
        let result = preflight::tid_preflight(&TidPreflight {
            request: &request.request(devices.generation),
            devices,
            config: &config,
            template: None,
            scripts: &FrozenScripts::new(),
        });
        let failures = BTreeMap::from([("naming".into(), "脚本第一行无效".into())]);
        let wire = preflight_wire(&result, None, Some(&config), None, &failures);
        assert_eq!(wire["requestId"], "tab-1");
        assert_eq!(wire["configRevision"], 7);
        assert_eq!(
            wire["deviceGeneration"],
            json!({"video": 2, "controller": 6})
        );
        let items = wire["items"].as_array().unwrap();
        let item = |id| items.iter().find(|row| row["id"] == id);
        assert_eq!(item("video").unwrap()["status"], "missing");
        let naming = item("tidNaming").unwrap();
        assert_eq!(naming["group"], "script");
        assert_eq!(
            naming["fix"],
            json!({"kind": "pickScript", "slot": "tidNaming"})
        );
        assert_eq!(naming["detail"], "脚本第一行无效");
        assert!(item("displayTid").is_none());
    }

    #[test]
    fn automated_capture_timeout_covers_40_and_64_blink_replays() {
        assert_eq!(automated_capture_timeout_ms(SeedKind::Normal), 600_000);
        assert_eq!(automated_capture_timeout_ms(SeedKind::Transition), 600_000);
        assert_eq!(automated_capture_timeout_ms(SeedKind::Starter), 600_000);
        assert_eq!(automated_capture_timeout_ms(SeedKind::Tid), 1_200_000);
    }

    #[test]
    fn stale_task_stop_preserves_the_next_run_until_its_own_stop() {
        use std::sync::mpsc;

        use bdsp_ledger::{DelayStrategy, Progress, RoundFrozen};

        // SPEC-LOCK/LOOP：两次任务共用网关和控制器。让工作线程停在进度发布后，
        // 确保旧任务的停止请求恰好落在新任务持有许可且账本有活跃轮的窗口。
        let dir = tempfile::tempdir().unwrap();
        let core = CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
        let serial = controller_port::MockEasyConTransport::new();
        core.controller_port()
            .connect_with("COM17", Box::new(serial))
            .unwrap();
        let run = |previous: Option<&str>| {
            let generation = core.automation_devices().generation;
            let controller = core
                .reserve_automation_controller(generation.controller)
                .unwrap();
            let permit = arbiter::ReadinessChecker::default()
                .check_and_prepare(&(), &core.arbiter, StopPlan::default())
                .admission
                .unwrap();
            let cancel = permit.cancel_token();
            let config = TidConfig::default();
            let info = RunInfo {
                kind: TaskKind::Tid,
                start_point: config.start,
                loop_mode: config.loop_mode,
                started_at: wall_ms(),
            };
            let (ready, published) = mpsc::channel();
            let (resume, wait) = mpsc::channel();
            let receipt = core
                .launch_automation(
                    permit,
                    generation,
                    controller,
                    info,
                    || Ok(None),
                    move |_, context| {
                        context.start_run(info)?;
                        let key = RoundKey::new(context.permit.run_id(), 1);
                        let frozen = RoundFrozen {
                            delay: i64::from(config.delay),
                            delay_revision: None,
                            strategy: DelayStrategy::Fixed,
                            species: 0,
                            target: None,
                            script_wait_frames: 0,
                            shiny_threshold_sec: None,
                        };
                        context.start_round(&key, info.kind, Phase::WaitTrigger, frozen)?;
                        let progress = Progress {
                            key,
                            at: wall_ms(),
                            current_adv: 17,
                            base_adv: 0,
                            target_adv: 100,
                            trigger_adv: 80,
                            eta_ms: 1000.0,
                            target_eta_ms: None,
                            adv_per_sec: None,
                        };
                        context.ledger.set_progress(progress.clone())?;
                        context.sink.on_event(WorkflowEvent::ProgressUpdated {
                            progress: progress.clone(),
                        });
                        ready.send(progress).unwrap();
                        wait.recv().unwrap();
                        context.check().map(|()| None)
                    },
                )
                .unwrap();
            let progress = published.recv_timeout(STOP_TIMEOUT).unwrap();
            assert_eq!(receipt["runId"], progress.key.run_id);
            let terminal = core.ledger.subscribe_terminal();
            let events = core.subscribe_events();
            if let Some(old) = previous {
                assert_ne!(old, progress.key.run_id);
                let before = core.snapshot_bundle().watermarks.run;
                core.request("task.stop", json!({"runId":old})).unwrap();
                assert!(!cancel.is_cancelled());
                let ledger = core.ledger.snapshot();
                let active = ledger.active().unwrap();
                assert_eq!(active.summary.key, progress.key);
                assert_eq!(active.progress.as_ref(), Some(&progress));
                assert_eq!(terminal.try_iter().count(), 0);
                assert!(
                    !events
                        .try_iter()
                        .any(|e| e.slice == Some(crate::GatewaySlice::Run))
                );
                let after = core.snapshot_bundle();
                assert_eq!(after.watermarks.run, before);
                let wire = json!({"type":"progress","progress":progress_wire(&progress)});
                assert!(after.events.contains(&wire));
            }
            core.request("task.stop", receipt).unwrap();
            assert!(cancel.is_cancelled());
            resume.send(()).unwrap();
            let report = terminal.recv_timeout(STOP_TIMEOUT).unwrap().report;
            assert_eq!(report.key, progress.key);
            assert_eq!(report.code, StopCode::UserStopped);
            let deadline = Instant::now() + STOP_TIMEOUT;
            while core.run_active() {
                assert!(Instant::now() < deadline, "停止后未交还运行许可");
                std::thread::yield_now();
            }
            let stops: Vec<_> = events
                .try_iter()
                .map(|e| e.event)
                .filter(|e| e["type"] == "run.stopping")
                .collect();
            assert_eq!(
                stops,
                [json!({"type":"run.stopping","runId":progress.key.run_id,"by":"user"})]
            );
            progress.key.run_id
        };
        let first = run(None);
        run(Some(&first));
        core.shutdown_drain().unwrap();
    }

    #[test]
    fn run_stopped_admits_the_next_start_before_the_old_worker_exits() {
        use std::sync::mpsc;

        use bdsp_ledger::{DelayStrategy, RoundFrozen};

        // SPEC-LOCK：玩家看到 run.stopped 就可以再次启动，此时旧工作线程可能还没退出。
        // 让旧线程停在终态事件之后，固定“新任务先启动、旧线程后收尾”的交错顺序。
        // 第 0 轮由网关直接发布终态，已建轮由运行器的 finish_run 发布，两条路径都要覆盖。
        for round in [0, 1] {
            let dir = tempfile::tempdir().unwrap();
            let core =
                CoreGateway::new(crate::GatewayOptions::new(dir.path(), dir.path())).unwrap();
            let serial = controller_port::MockEasyConTransport::new();
            core.controller_port()
                .connect_with("COM17", Box::new(serial.clone()))
                .unwrap();
            let events = core.subscribe_events();
            let start = || {
                // 与两个启动入口相同的准入顺序：先查占用，再预留手柄和运行槽。
                core.require_idle_automation().unwrap();
                let generation = core.automation_devices().generation;
                let controller = core
                    .reserve_automation_controller(generation.controller)
                    .unwrap();
                let permit = arbiter::ReadinessChecker::default()
                    .check_and_prepare(&(), &core.arbiter, StopPlan::default())
                    .admission
                    .unwrap();
                let cancel = permit.cancel_token();
                let config = TidConfig::default();
                let info = RunInfo {
                    kind: TaskKind::Tid,
                    start_point: config.start,
                    loop_mode: config.loop_mode,
                    started_at: wall_ms(),
                };
                let (ready, running) = mpsc::channel();
                let (stop, stopping) = mpsc::channel::<()>();
                let (exit, exiting) = mpsc::channel::<()>();
                let receipt = core
                    .launch_automation(
                        permit,
                        generation,
                        controller,
                        info,
                        || Ok(None),
                        move |gateway, context| {
                            context.start_run(info)?;
                            if round > 0 {
                                let key = RoundKey::new(context.permit.run_id(), round);
                                let frozen = RoundFrozen {
                                    delay: i64::from(config.delay),
                                    delay_revision: None,
                                    strategy: DelayStrategy::Fixed,
                                    species: 0,
                                    target: None,
                                    script_wait_frames: 0,
                                    shiny_threshold_sec: None,
                                };
                                context.start_round(&key, info.kind, Phase::WaitTrigger, frozen)?;
                            }
                            ready.send(()).unwrap();
                            let _ = stopping.recv();
                            gateway.automation_failed(context, WorkflowFailure::script("测试停机"));
                            let _ = exiting.recv();
                            Ok(None)
                        },
                    )
                    .unwrap();
                running.recv_timeout(STOP_TIMEOUT).unwrap();
                (receipt["runId"].clone(), cancel, stop, exit)
            };
            let wait_stopped = |run: &Value| {
                let deadline = Instant::now() + STOP_TIMEOUT;
                loop {
                    let event = events
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .expect("未收到停机事件")
                        .event;
                    if event["type"] == "run.stopped" && event["report"]["runId"] == *run {
                        assert_eq!(event["report"]["round"], round);
                        break;
                    }
                }
            };
            let running_workers = || {
                core.workers
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|w| w.thread().name() == Some("automation-run") && !w.is_finished())
                    .count()
            };
            let assert_second_owns_run = |second: &Value| {
                let permit = core.runs.permit().expect("新任务的登记被清掉");
                assert_eq!(permit.run_id(), second.as_str().unwrap());
                assert_eq!(core.arbiter.state(), arbiter::RunSlotState::Running);
            };

            let (first, _, stop_first, exit_first) = start();
            stop_first.send(()).unwrap();
            wait_stopped(&first);
            let (second, cancel, stop_second, exit_second) = start();
            assert_ne!(first, second);
            assert_eq!(running_workers(), 2, "旧线程必须仍停在终态事件之后");
            assert_second_owns_run(&second);
            let writes = serial.writes().len();

            // 旧线程的收尾只能结算自己的登记，不能清掉或取消已经启动的新任务，也不能再写串口。
            exit_first.send(()).unwrap();
            let deadline = Instant::now() + STOP_TIMEOUT;
            while running_workers() != 1 {
                assert!(Instant::now() < deadline, "旧线程未退出");
                std::thread::yield_now();
            }
            assert_eq!(serial.writes().len(), writes, "旧线程收尾不能写串口");
            assert_second_owns_run(&second);
            assert_eq!(
                core.require_idle_automation().unwrap_err().code.as_deref(),
                Some("RUN_BUSY")
            );
            assert!(!cancel.is_cancelled());
            assert!(core.controller_port().output().automation_reserved);

            stop_second.send(()).unwrap();
            wait_stopped(&second);
            core.require_idle_automation().unwrap();
            exit_second.send(()).unwrap();
            core.shutdown_drain().unwrap();
        }
    }
}
