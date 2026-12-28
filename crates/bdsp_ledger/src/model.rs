use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};
use table_and_logs::RoundKey;

macro_rules! wire_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$item:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { $($(#[$item])* $variant),+ }
    };
}

wire_enum!(/// 运行任务类别。
    TaskKind { Hunt, Starter, Tid,
        /// 火红叶绿原生流程。只用于轮次记录，不经珍钻的工作流启动。
        Frlg }
);
wire_enum!(/// 工作流当前阶段。报告中的此字段表示终止发生的位置。
    Phase { Idle, SeedScript, Capture, Search, Advance, Transition, Correction, Reseed,
        WaitTrigger, Shiny, Ocr, Reverse, Escape, StarterDialog, Naming, Stopping }
);
wire_enum!(/// 轮次结果。`Running` 仅用于未结束的轮次。
    RoundOutcome { Running, NotShiny, Shiny, NoCandidate, Missed, Unknown, Stopped, ReverseGuard,
        Named, StarterMissed, CaptureExhausted, MissedTrigger, UserStopped, DeviceLost, ScriptError,
        /// 火红叶绿流程报错停机，原因见 [`FrlgRound::detail`]。
        Failed }
);
wire_enum!(/// 火红叶绿本轮战斗的声音判闪结论。`Unclear` 不能当作没有出闪。
    FrlgSound { Heard, NotHeard, Unclear }
);
wire_enum!(/// 火红叶绿本轮战斗的时差判闪结论。`Unused` 为声音已听清而不用，`Unreliable` 为出场键推迟后看不准。
    FrlgLag { Shiny, Clear, Unused, Unreliable }
);
wire_enum!(/// 机器可读的停机原因，与面向用户的说明分离。
    StopCode { User, Completed, ShinyFound, ReverseGuard, SameSeedNoCandidate, StarterUnknown,
        StarterShiny, DeviceLost, ScriptError, MissedTrigger, Named, NoCandidate, CaptureExhausted, UserStopped }
);
wire_enum!(/// TID 工作流的终态分类。
    TidOutcome { Named, NoCandidate, CaptureExhausted, MissedTrigger, UserStopped, DeviceLost, ScriptError }
);
wire_enum!(/// 本轮开始时选定的 Delay 估算策略。
    DelayStrategy { Fixed, Last, Mode, Median, Rolling, Ema, Trimmed, Dense }
);
wire_enum!(/// 时间轴条目的类别。
    TimelineKind { Phase, Result, Warn, Error, Info }
);
wire_enum!(/// 阈值证据的展示语气。
    EvidenceTone { Neutral, Warn, Danger, Good }
);
wire_enum!(/// 输入停止后的归中回执状态。`Unconfirmed` 保留发送成功但无法确认设备执行的情况。
    NeutralStatus { NotNeeded, Pending, Confirmed, Unconfirmed, Failed }
);
wire_enum!(/// 反查结果的匹配基数。
    ReverseMatchKind { None, Unique, Multiple }
);
wire_enum!(/// 目标筛选的异色条件。
    ShinyFilter { Any, None, Star, Square, Either }
);
wire_enum!(/// 目标筛选的性别条件。
    GenderFilter { Any, Male, Female, Genderless }
);
wire_enum!(/// 可由停机建议跳转到的脚本槽位。
    ScriptSlot { Seed, Advance, Shiny, Reverse, Escape, Transition, Record, TidSeed, TidNaming }
);

/// 特性筛选。索引为 0、1 或 2，或用 `Any` 表示任意特性。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AbilityFilter {
    /// 特性索引。
    Index(u8),
    /// 任意特性，前端序列化为 `"any"`。
    Any(AnyAbility),
}

wire_enum!(/// 用于特性筛选的 `"any"` 哨兵。
    AnyAbility { Any }
);

/// 一组冻结的目标筛选。组内所有已填字段使用 AND 条件。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetFilter {
    /// 异色条件，缺省表示不限。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shiny: Option<ShinyFilter>,
    /// 可接受的性格名称，空表示不限。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub natures: Vec<String>,
    /// 可接受的个性描述，空表示不限。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characteristics: Vec<String>,
    /// 可接受的个性索引，空表示不限。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characteristic_ids: Vec<u16>,
    /// 六项个体值下限，顺序为 HP、攻、防、特攻、特防、速。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iv_min: Option<[u8; 6]>,
    /// 六项个体值上限，同上下限顺序。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iv_max: Option<[u8; 6]>,
    /// 六项能力值下限；单项 `None` 表示不限。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stat_min: Option<[Option<u16>; 6]>,
    /// 六项能力值上限；单项 `None` 表示不限。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stat_max: Option<[Option<u16>; 6]>,
    /// 身高标量的闭区间，取值 0–255。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<[u8; 2]>,
    /// 体重标量的闭区间，取值 0–255。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<[u8; 2]>,
    /// 特性条件，缺省表示不限。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ability: Option<AbilityFilter>,
    /// 性别条件，缺省表示不限。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<GenderFilter>,
}

/// 定点目标。符合组内全部条件且命中任意一组即可通过。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HuntTarget {
    /// 全国图鉴编号。
    pub species: u16,
    /// 可接受的条件组，由上游验证至少一组。
    pub groups: Vec<TargetFilter>,
}

/// 本轮启动时冻结的有效参数。同轮后续的配置变更不会修改该值。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundFrozen {
    /// 实际应用的 Delay，单位为帧。
    pub delay: i64,
    /// SPEC-09：冻结的会话内 Delay 修订号。旧记录及非定点流程可缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_revision: Option<u64>,
    /// 本轮使用的估算策略。
    pub strategy: DelayStrategy,
    /// 全国图鉴编号，TID 可使用 0。
    pub species: u16,
    /// 本轮生效的单物种筛选目标。没有定点目标时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<HuntTarget>,
    /// 脚本声明的内部等待量，单位为帧。
    pub script_wait_frames: u64,
    /// 本轮有效的判闪阈值，单位为秒。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shiny_threshold_sec: Option<f64>,
}

/// 当前轮次进度采样。前端只对 ETA 插值。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// 采样的运行轮次。
    #[serde(flatten)]
    pub key: RoundKey,
    /// Unix epoch 毫秒。
    pub at: u64,
    /// 当前 RNG 推进数，单位为帧。
    pub current_adv: u64,
    /// 本轮推进起点，单位为帧。
    pub base_adv: u64,
    /// 锁定目标位置，单位为帧。
    pub target_adv: u64,
    /// 触发位置，单位为帧，可为负以描述起点前的触发点。
    pub trigger_adv: i64,
    /// 估计距触发位置的毫秒数，负值表示预计已迟到。
    pub eta_ms: f64,
    /// 估计距锁定目标位置的毫秒数，负值表示预计已过目标。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_eta_ms: Option<f64>,
    /// 估计推进速率，单位为帧/秒。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adv_per_sec: Option<f64>,
}

/// 时间轴数据单元。数字的单位由字段名及生产者约定。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TimelineValue {
    /// 展示文本。
    Text(String),
    /// 数值。
    Number(f64),
}

/// 属于单个运行轮次的时间轴记录。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineItem {
    /// 会话内递增的条目标识，与日志游标无关。
    pub id: u64,
    /// Unix epoch 毫秒。
    pub ts: u64,
    /// 条目所属轮次。
    #[serde(flatten)]
    pub key: RoundKey,
    /// 添加条目时的轮次阶段。
    pub phase: Phase,
    /// 记录类型。
    pub kind: TimelineKind,
    /// 面向用户的简述。
    pub text: String,
    /// 可选的表格化数值。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data: BTreeMap<String, TimelineValue>,
}

/// 火红叶绿一轮的内容。读数、分数和全部候选在本轮结果文件里，这里只引用它。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrlgRound {
    /// 游戏键，含版本、语言与机型，如 `fr_nx2`。
    pub game: String,
    /// 目标类别，如 `Grass`、`Gift`。
    pub category: String,
    /// 目标地点。没有地点的目标缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// 目标 Seed，4 位大写十六进制。
    pub target_seed: String,
    /// 目标消耗帧数。
    pub target_advances: u64,
    /// 跑的是未经实机验证的路线，取自路线表。已验证的路线不写，没有此字段的旧记录读作 `false`。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unverified: bool,
    /// 本轮作废重开的次数。作废的一轮沿用同一轮号，只记这一条。
    pub retries: u32,
    /// 最近一次作废的说明。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_reason: Option<String>,
    /// 结论的说明：重开的依据，或停机原因。
    pub detail: String,
    /// 反查定出的 Seed，4 位大写十六进制。候选指向多个 Seed 或没有反查时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<String>,
    /// 反查定出的消耗帧数。没有定出唯一个体时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advances: Option<u64>,
    /// 声音判闪的结论。没有战斗、没有选声音来源或还没有结论时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<FrlgSound>,
    /// 时差判闪的结论。没有战斗或没有走到这一步时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lag: Option<FrlgLag>,
    /// 本轮结果文件，相对火红叶绿数据目录，以 `/` 分隔。没有写结果时缺省。文件只保留最近几份，可能已被清理。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_file: Option<String>,
}

/// 轮次摘要。运行中及结束后的查询使用同一个结构。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundSummary {
    /// 会话内运行轮次。
    #[serde(flatten)]
    pub key: RoundKey,
    /// 开始时刻，Unix epoch 毫秒。
    pub started_at: u64,
    /// 结束时刻，Unix epoch 毫秒。无值时仍在运行。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// 任务类别。
    pub kind: TaskKind,
    /// 当前轮次结果。
    pub outcome: RoundOutcome,
    /// 第一个 64 位 Seed，用 16 位十六进制字符串保存。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed0: Option<String>,
    /// 第二个 64 位 Seed，用 16 位十六进制字符串保存。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed1: Option<String>,
    /// 锁定目标的 RNG 推进数，单位为帧。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_adv: Option<u64>,
    /// 本轮启动时冻结的参数。
    pub frozen: RoundFrozen,
    /// 当前关联候选快照的行数。
    pub candidate_count: u32,
    /// 当前关联候选快照的标识。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    /// 本轮采集到的警告。
    pub warnings: Vec<String>,
    /// 本轮实测 Delay，单位为帧。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_delay: Option<i64>,
    /// 同轮重新搜索次数。
    pub research_count: u32,
    /// 火红叶绿一轮的内容。珍钻各任务和没有此字段的旧记录均缺省。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frlg: Option<FrlgRound>,
}

/// 一次增量测量，不修改冻结参数。缺省字段沿用已有值。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundObservation {
    /// 两个 64 位 Seed；账本统一格式化为 16 位十六进制。
    pub seed: Option<[u64; 2]>,
    /// 锁定 Adv，单位为帧。
    pub locked_adv: Option<u64>,
    /// 实测 Delay，单位为帧。
    pub actual_delay: Option<i64>,
    /// 同轮重新搜索次数。
    pub research_count: Option<u32>,
    /// 追加到摘要的警告。
    pub warnings: Vec<String>,
}

/// 一项测量与同单位阈值的对照数据。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceCompare {
    /// 实测值。
    pub measured: f64,
    /// 期望或判定阈值。
    pub threshold: f64,
    /// 两个数值共用的展示单位，例如 `秒`。
    pub unit: String,
    /// 实测超过阈值的含义。
    pub higher_means: String,
}

/// 一项可展示的终态证据。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvidenceItem {
    /// 证据标签。
    pub label: String,
    /// 展示值。
    pub value: String,
    /// 支持数值对照时提供该结构。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compare: Option<EvidenceCompare>,
    /// 可选的展示语气。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<EvidenceTone>,
}

/// 输入停止后归中操作的回执及失败诊断，由控制器边界提供。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerNeutral {
    /// 归中的执行或确认状态。
    pub status: NeutralStatus,
    /// 控制器提供的结构化证据。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    /// 失败或无法确认的原因。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 机器可读错误码。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// 清理失败诊断。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
    /// 用户可执行的恢复提示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
}

/// 停机报告对候选行和可选反查证据的稳定引用。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateRef {
    /// 搜索快照标识。
    pub snapshot_id: String,
    /// 快照中的行标识。
    pub row_id: String,
    /// 相应反查证据的标识。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence_id: Option<String>,
}

/// 自动反查面板的最新证据索引。通过同轮候选快照读取行内容。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReversePanel {
    /// 证据关联的搜索快照标识。
    pub snapshot_id: String,
    /// 反查证据标识。
    pub evidence_id: String,
    /// 匹配基数分类。
    pub match_kind: ReverseMatchKind,
    /// 与证据关联的候选引用。
    pub candidates: Vec<CandidateRef>,
}

/// 建议跳转执行的已知界面动作。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SuggestionAction {
    /// 选择指定用途的脚本。
    PickScript { slot: ScriptSlot },
    /// 打开视频设备连接设置。
    ConnectVideo,
    /// 打开控制器连接设置。
    #[serde(rename = "connectEasyCon")]
    ConnectEasyCon,
    /// 打开指定的捕获配置。
    EditSeedConfig { config_id: String },
    /// 打开 OCR 设置，区域缺省时打开总设置。
    OpenOcr {
        #[serde(skip_serializing_if = "Option::is_none")]
        region: Option<String>,
    },
    /// 打开手动输入 Seed 的界面。
    EnterSeed,
    /// 打开目标配置界面。
    AddTarget,
    /// 打开本轮历史记录。
    OpenRecord,
    /// 打开判闪阈值设置。
    OpenThreshold,
}

/// 一条面向用户的停机后建议。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    /// 按钮或列表项标签。
    pub label: String,
    /// 用户选择该建议后触发的动作。
    pub action: SuggestionAction,
}

/// 已提交的停机报告。与终态事件及该轮历史共享同一份内容。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopReport {
    /// 报告所属的运行轮次。
    #[serde(flatten)]
    pub key: RoundKey,
    /// 停机原因发生时的阶段，可能早于 `Stopping`。
    pub phase: Phase,
    /// 机器可读停机原因。
    pub code: StopCode,
    /// 展示标题。
    pub title: String,
    /// 面向用户的诊断说明。
    pub detail: String,
    /// 决策证据，保留原始顺序。
    pub evidence: Vec<EvidenceItem>,
    /// 优先高亮的候选 `id`，按当前候选快照定位。
    pub candidate_ids: Vec<String>,
    /// 用户可执行的后续建议。
    pub suggestions: Vec<Suggestion>,
    /// TID 专有终态分类。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TidOutcome>,
    /// 是否已停止旧轮输入。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs_stopped: Option<bool>,
    /// 可选的控制器归中回执。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller_neutral: Option<ControllerNeutral>,
    /// 关联候选及证据的结构化标识。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidate_refs: Vec<CandidateRef>,
    /// 外部已经将现场画面持久化到磁盘的兼容标识。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_preserved: Option<bool>,
    /// 外部持久化画面的路径，纯内存锁帧时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_path: Option<String>,
}

/// 同一轮内采集的不可变 PNG 锁帧。只共享字节，不创建本地文件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameSnapshot {
    /// 画面采集时刻，Unix epoch 毫秒。
    pub captured_at: u64,
    png: Arc<[u8]>,
}

impl FrameSnapshot {
    /// 接收上游已编码的 PNG。空数据或 PNG 文件签名错误时返回 `None`。
    /// 本函数只检查文件签名，像素编码和校验由采集端负责。
    pub fn from_png(captured_at: u64, png: impl Into<Arc<[u8]>>) -> Option<Self> {
        let png = png.into();
        (png.len() > 8 && png.starts_with(b"\x89PNG\r\n\x1a\n"))
            .then_some(Self { captured_at, png })
    }

    /// 获取现场 PNG 字节的共享引用，不复制图像。
    pub fn png(&self) -> Arc<[u8]> {
        self.png.clone()
    }
}
