/**
 * 前端 ⇄ 后端 对接契约（类型即规格）。
 *
 * 约定：
 * - 前端只通过 Backend.request 发出操作，只通过 Backend.subscribe 接收事件。
 * - 所有“业务结果”（已停止、已取名、候选、Seed）以后端事件为准，前端不自行推断。
 * - 坐标：所有 ROI / OCR 区域均为「源画面像素坐标」，原点左上，整数，
 *   x ∈ [0, sourceWidth)，x + w ≤ sourceWidth（y 同理）。预览图可以被缩放或压缩，
 *   但每帧必须带上 sourceWidth / sourceHeight。
 * - 大数字（Adv、Seed）以字符串或 number 传输：Adv ≤ 2^53 用 number，64 位 Seed 用 16 位十六进制字符串。
 */

// ───────────────────────── 通用 ─────────────────────────
export type Rect = { x: number; y: number; w: number; h: number };
export type Level = 'debug' | 'info' | 'warn' | 'error';
/** 日志来源。`video` 是自动流程中的视频故障与停机保护。 */
export type LogSource = 'app' | 'hunt' | 'tid' | 'capture' | 'ocr' | 'video' | 'easycon' | 'script' | 'frlg';

export interface LogEntry {
  id: number; // 会话内单调递增
  ts: number; // epoch ms
  level: Level;
  source: LogSource;
  text: string;
  /** 若属于某个任务运行，带上运行与轮次，用于「本轮日志」精确过滤 */
  runId?: string;
  round?: number;
}

// ───────────────────────── 设备 ─────────────────────────
export type LinkStatus = 'disconnected' | 'connecting' | 'connected' | 'error';
export interface VideoState {
  status: LinkStatus;
  device?: string;
  /** 每次打开视频源时分配的会话标识。 */
  sourceId?: string;
  api?: 'mf' | 'dshow' | 'auto' | 'obs';
  sourceWidth?: number;
  sourceHeight?: number;
  fps?: number;
  /** Tauri 实时预览地址，每次请求返回一张 JPEG。 */
  previewUrl?: string;
  error?: string;
}
export interface EasyConState {
  status: LinkStatus;
  port?: string;
  error?: string;
  /** 正在运行的脚本（任意来源） */
  busyBy?: 'editor' | 'hunt' | 'tid' | 'ocr' | null;
}
export interface Preferences {
  previewAlwaysOnTop: boolean;
  previewShowRegions: boolean;
  zoomFactor: number | null;
  monitorCollapsed: boolean;
  monitorWidth?: number | null;
}
export type ControllerStick = { x: number; y: number };
export type ControllerOutput = { buttons: string[]; sticks: Record<'LS' | 'RS', ControllerStick> };
export type PreviewPreferences = { alwaysOnTop: boolean; showOverlay: boolean };
export type ControllerKeyboard = { enabled: boolean; available: boolean; revision?: number };
export interface Devices {
  video: VideoState;
  easycon: EasyConState;
  ports: string[];
  cameras: string[];
  videoPreference?: { device: string; id: string; api: NonNullable<VideoState['api']> };
}

/** 预览帧。url 可以是 blob:/http:/data: 任一可被 <img> 加载的地址 */
export interface PreviewFrame {
  frameSequence?: string;
  frameId: number | string;
  snapshotId?: string;
  /** 与原始帧缓存中的来源会话一致。 */
  sourceId?: string;
  ts: number;
  url: string;
  sourceWidth: number;
  sourceHeight: number;
}

/** 叠加在视频上的实时数据（不写入画面） */
export interface VideoOverlay {
  adv?: number;
  seed0?: string;
  seed1?: string;
  /** 当前眼睛模板在 ROI 内的匹配分数（0~1），无有效匹配时缺省 */
  matchScore?: number;
  threshold?: number;
  /** 按 Project_Xs 规则判定本帧是否处于闭眼区间（主角 0.01 < score < 阈值，小卡比兽 0.40 < score < 阈值） */
  blinking?: boolean;
  /** 后端认定的最佳匹配位置（源像素坐标），用于画出“实际匹配到哪里” */
  matchAt?: Rect;
  /** 本次匹配所用的配置与 ROI（编辑期为草稿值），前端据此画搜索范围 */
  matchConfigId?: string;
  matchRoi?: Rect;
  /** 是否来自编辑期草稿（config.previewRoi） */
  matchPreview?: boolean;
  /** 没有分数时的原因，例如「ROI 比眼睛模板小」「模板未就绪」 */
  matchReason?: string;
  blink?: { done: number; total: number };
}

// ───────────────────────── 配置 ─────────────────────────
export type SeedConfigKind = 'normal' | 'tid' | 'transition' | 'starter';
export interface SeedConfigAdvanced {
  timeDelay: number;
  /** Advance Delay（帧） */
  advanceDelay: number;
  /** Advance Delay 2（帧） */
  advanceDelay2: number;
  timelineNpc: number;
  pokemonNpc: number;
}
export interface SeedConfig {
  id: string; // 文件名，如 config_cave.json
  kind: SeedConfigKind;
  /** 程序搜索眼睛的区域（源像素） */
  roi: Rect;
  threshold: number;
  hasTemplate: boolean;
  /** 已保存模板的缩略图地址（原始像素，不含任何叠加） */
  templateUrl?: string;
  /** 已保存模板的尺寸（源像素） */
  templateSize?: { w: number; h: number };
  npc: number;
  advanced: SeedConfigAdvanced;
  /** 校正时按「1 PK NPC」（noisy）模型处理 */
  onePkNpc: boolean;
  /** 被后端锁定的字段。旧宿主可锁定模板，Tauri 御三家允许自采。 */
  locked?: Array<'template' | 'npc' | 'advanced' | 'onePkNpc'>;
  /** 缺少可用模板时提示玩家截取眼睛。 */
  needsTemplateCapture?: boolean;
  /** 锁定原因，展示给玩家 */
  lockedReason?: string;
  usedBy: string[]; // 哪些任务使用此文件，保存时提示影响面
}

/** 从某一帧原始画面截取、尚未保存的眼睛模板 */
export interface TemplateDraft {
  /** 后端分配的草稿 id；保存配置时提交 */
  draftId: string;
  /** 截取所用的原始帧及其来源会话。 */
  frameId: number | string;
  sourceId?: string;
  /** 在该帧中的位置（源像素） */
  rect: Rect;
  /** 只含游戏像素的模板图（原始分辨率） */
  url: string;
}

/** 编辑期的临时匹配参数：不落盘，只影响 overlay 中的匹配反馈 */
export type SeedPreview =
  | { configId: string; roi: Rect; threshold: number; /** 使用草稿模板；缺省使用该配置已保存的模板 */ templateDraftId?: string }
  /** SPEC-03/15：撤下草稿预览。仅临时隐藏编辑卡时保留截取的模板，缺省按结束编辑清空。 */
  | { clear: true; keepDrafts?: boolean };

export interface ScriptFile {
  path: string; // 相对 script 目录
  name: string;
  category: 'seed' | 'advance' | 'transition' | 'shiny' | 'reverse' | 'escape' | 'record' | 'naming' | 'misc';
  /** 脚本头部声明的参数，如 _闪帧 */
  params: Record<string, string | number>;
  builtin?: boolean;
}

export type StartPoint = 'script' | 'capture' | 'correction';
export type LoopMode = { kind: 'once' } | { kind: 'count'; count: number } | { kind: 'infinite' };
export type DelayStrategy = 'fixed' | 'last' | 'mode' | 'median' | 'rolling' | 'ema' | 'trimmed' | 'dense';

/**
 * 一组筛选条件。组内所有已填写的字段必须同时满足（AND）；未填写的字段表示不限。
 * 六项数组顺序固定为 HP / 攻击 / 防御 / 特攻 / 特防 / 速度。
 */
export interface TargetFilter {
  shiny?: 'any' | 'none' | 'star' | 'square' | 'either';
  /** 性格，满足其一即可；空或缺省 = 不限 */
  natures?: string[];
  /** 个性（由最高个体值决定的描述），满足其一即可 */
  characteristics?: string[];
  characteristicIds?: number[];
  /** 个体值 IV，取值 0~31 */
  ivMin?: number[];
  ivMax?: number[];
  /** 实际能力值，取值 1~999，按目标等级、努力值 0 与性格修正计算；null 表示该项不限 */
  statMin?: (number | null)[];
  statMax?: (number | null)[];
  /** 身高 / 体重标量，取值 0~255，闭区间 */
  height?: [number, number];
  weight?: [number, number];
  ability?: 0 | 1 | 2 | 'any';
  gender?: 'any' | 'male' | 'female' | 'genderless';
}
/**
 * 自动定点目标：一次任务只针对一种宝可梦，可配置多组条件。
 * 命中规则：任一组满足即可（组间 OR）。groups 至少 1 组。
 */
export interface HuntTarget { species: number; groups: TargetFilter[] }

export type HuntScriptSlot = 'seed' | 'advance' | 'shiny' | 'reverse' | 'escape' | 'transition' | 'sync_switch' | 'sync_shiny';
export type HuntSyncMode = 'off' | 'noSync' | 'sync';
export interface HuntDelay {
  strategy: DelayStrategy;
  base: number;
  nextEstimate: number;
  window: number;
  multiCandidatePolicy?: 'ignore' | 'weighted';
  ewmaAlpha?: number;
  denseIntervalWidth?: number;
  recommendedBase?: number;
}
export interface DelaySample {
  round: number;
  observedAt: string;
  candidates: number[];
  excluded: boolean;
  status: 'excluded' | 'empty' | 'fixed_strategy' | 'ambiguous' | 'outside_window' | 'used';
}
export type StarterDelaysBySpecies = Partial<Record<number, HuntDelay>>;
export interface HuntDelayUpdate { species: number; starter: boolean; delay: HuntDelay }
/** SPEC-32: 游戏版本和两个独立的 16 位训练家 ID，单位均为整数 ID。 */
export interface TrainerProfile { version: 'BD' | 'SP'; tid: number; sid: number }
/** BDSP 模块共享的玩家存档。定点配置的 profile 是提交时当前存档的副本。 */
/** 游戏内快捷道具的方向。注入脚本时依次为 1 至 4。 */
export type ShortcutDirection = 'up' | 'right' | 'down' | 'left';
/**
 * 存档里会被脚本用到的游戏内布局。省略的项按脚本里写的默认值运行。
 * 运行前替换脚本入口的 `_钓竿方向`、`_单车方向`、`_大师球位置`。
 */
export interface SaveLayout {
  /** 快捷道具里钓鱼竿的方向。 */
  rod?: ShortcutDirection;
  /** 快捷道具里自行车的方向。 */
  bike?: ShortcutDirection;
  /** 大师球在扔球界面是第几个，从 1 数，最大 30。 */
  masterBall?: number;
}
export interface TrainerSave extends TrainerProfile { id: string; name: string; layout: SaveLayout }
export interface TrainerSaves { active: string; saves: TrainerSave[] }
export interface HuntConfig {
  target: HuntTarget;
  /** 当前存档的副本，保存和启动时随配置提交并冻结。历史任务可省略。 */
  profile?: TrainerProfile;
  seedConfigId: string;
  transitionConfigId?: string;
  range: number;
  maxWait: number;
  start: StartPoint;
  loop: LoopMode;
  /** 从校正开始时使用的已有 Seed */
  existingSeed?: { seed0: string; seed1: string; adv: number };
  delay: HuntDelay;
  /** 记录当前普通 Delay 最近为哪只精灵编辑，供同物种御三家首次启用时继承。 */
  delaySpecies?: number;
  /** 策略按御三家图鉴号独立保存，未配置时由后端结合反查样本解析。 */
  starterDelaysBySpecies?: StarterDelaysBySpecies;
  delaysBySpecies?: Partial<Record<number, HuntDelay>>;
  reverseWindow?: number;
  scripts: Partial<Record<HuntScriptSlot, string | null>>;
  starterAuto: boolean;
  /** SPEC-20: 判闪成功后由后端使用内建长按录像。 */
  autoRecordOnShiny: boolean;
  /** 自动测种与校正前先按 L 唤醒暗屏，等画面恢复后再识别眼睛；缺省视为开启。 */
  wakeBeforeCapture?: boolean;
  /** 普通定点判闪阈值。0 表示关闭自动 OCR 判闪。 */
  shinyThresholdSec: number;
  /** 御三家独立判闪阈值，缺省为 5 秒。 */
  starterShinyThresholdSec?: number;
  /** 普通定点的队首状态。同步性格与目标筛选性格独立配置。 */
  syncMode?: HuntSyncMode;
  syncNature?: string;
  escapeContinue: boolean;
  correction: { maxAdv: number; attempts: number; onFail: 'nextRound' | 'reseed'; reseedAttempts: number };
  transitionReserve: number;
}

export interface TidConfig {
  targets: number[]; // Display TID 0~999999
  seedConfigId: string;
  range: number;
  delay: number;
  start: Exclude<StartPoint, 'correction'>;
  loop: LoopMode;
  scripts: { seed?: string | null; naming?: string | null };
  /** 自动测种前先按 L 唤醒暗屏，等画面恢复后再识别眼睛；缺省视为开启。 */
  wakeBeforeCapture?: boolean;
}

/** 启动前检查项，由后端根据起点和配置给出；前端负责呈现与“就地补齐”入口 */
export type FixAction =
  | { kind: 'pickScript'; slot: HuntScriptSlot | 'tidSeed' | 'tidNaming' }
  | { kind: 'connectVideo' }
  | { kind: 'connectEasyCon' }
  | { kind: 'editSeedConfig'; configId: string }
  | { kind: 'openOcr'; region?: string }
  | { kind: 'enterSeed' }
  | { kind: 'addTarget' };
export interface PreflightItem {
  id: string;
  group: 'device' | 'seed' | 'script' | 'ocr' | 'target';
  label: string;
  status: 'ok' | 'missing' | 'warn';
  /** 当前起点下是否必需 */
  required: boolean;
  detail?: string;
  /** 为什么需要（与起点相关，例如“从测种开始需要测种脚本”） */
  why?: string;
  /** Delay 检查项返回的生效策略与样本估算。 */
  delay?: HuntDelay;
  fix?: FixAction;
}

// ───────────────────────── 运行 ─────────────────────────
export type TaskKind = 'hunt' | 'starter' | 'tid';
/** 轮次记录的类别。火红叶绿不走珍钻的任务事件，只在记录里与它们并列。 */
export type RoundKind = TaskKind | 'frlg';
export type Phase =
  | 'idle'
  | 'seedScript' // 运行测种脚本
  | 'capture' // 眨眼捕获 Seed
  | 'search' // 搜索目标
  | 'advance' // 过帧脚本
  | 'transition' // 过场脚本
  | 'correction' // 校正
  | 'reseed' // 补救重测
  | 'waitTrigger' // 等待触发帧
  | 'shiny' // 撞闪脚本
  | 'ocr' // OCR 判闪
  | 'reverse' // 自动反查
  | 'escape' // 逃跑续搜
  | 'starterDialog' // 御三家固定对话
  | 'naming' // 取名脚本
  | 'stopping';

export interface Candidate {
  id: string;
  rowId?: string;
  snapshotId?: string;
  source?: 'normal' | 'sync' | 'reverse';
  reachable?: boolean;
  adv: number;
  species: number;
  shiny: 'none' | 'star' | 'square';
  nature: string;
  characteristic?: string;
  characteristicId?: number;
  ivs: number[];
  ability: 0 | 1 | 2;
  gender: 'male' | 'female' | 'genderless';
  ec: string;
  pid: string;
  height: number;
  weight: number;
  /** 本轮锁定 / 反查匹配 / 同步来源等标记 */
  tags?: Array<'locked' | 'matched' | 'unique' | 'synced'>;
  syncSource?: 'sync' | 'no_sync';
  /** 满足的条件组序号（0 起，对应本轮冻结的 target.groups） */
  matchedGroups?: number[];
}

export interface RoundFrozen {
  delay: number;
  /** SPEC-09：同一会话冻结时纳入的 Delay 修订号；旧事件可缺省。 */
  delayRevision?: number;
  strategy: DelayStrategy;
  species: number;
  /** 本轮开始时冻结的目标与条件组（定点 / 御三家） */
  target?: HuntTarget;
  /** 撞闪脚本声明的 _闪帧，脚本内部等待 */
  scriptWaitFrames: number;
  /** 本轮有效判闪阈值，仅用于定点和御三家。 */
  shinyThresholdSec?: number;
}

/** 进度采样。前端在两次采样之间按 etaMs 本地插值倒计时，不推算 Adv。 */
export interface Progress {
  runId: string;
  round: number;
  at: number; // 采样时刻 epoch ms
  currentAdv: number;
  /** 本轮起点 Adv（捕获 Seed 时为 0 或校正得到的位置） */
  baseAdv: number;
  targetAdv: number;
  /** 触发帧 = targetAdv - delay - scriptWaitFrames（TID 为 targetAdv - delay） */
  triggerAdv: number;
  /** 距触发帧的预计剩余时间（后端按活帧模型计算） */
  etaMs: number;
  /** 距目标 Adv 的预计剩余时间；定点撞闪会给出，供过了触发帧后继续倒数（后端按活帧模型计算） */
  targetEtaMs?: number;
  /** 后端认为的当前帧速率（帧/秒），仅用于展示 */
  advPerSec?: number;
}

export type StopCode =
  | 'user' // 用户主动停止
  | 'completed' // 循环次数完成
  | 'shinyFound' // 判定出闪
  | 'reverseGuard' // OCR 未出闪，但反查唯一候选为闪
  | 'sameSeedNoCandidate' // 连续三次相同 Seed 零候选
  | 'starterUnknown' // 御三家判定未知 / 关键对话失败
  | 'starterShiny' // 御三家疑似出闪
  | 'deviceLost' // 视频或伊机控中断
  | 'scriptError'
  | 'missedTrigger' | 'named' | 'noCandidate' | 'captureExhausted' | 'userStopped';

export interface EvidenceItem {
  label: string;
  value: string;
  /** 与阈值对比时提供，用于画出对比条 */
  compare?: { measured: number; threshold: number; unit: string; higherMeans: string };
  tone?: 'neutral' | 'warn' | 'danger' | 'good';
}
export type DeviceGeneration = { video: number; controller: number };
export type PreflightRequest = { requestId?: string; configRevision?: number; deviceGeneration?: DeviceGeneration };
export type PreflightResult = PreflightItem[] | (PreflightRequest & { items: PreflightItem[] });
export type ControllerNeutral = { status: 'notNeeded' | 'pending' | 'confirmed' | 'unconfirmed' | 'failed'; evidence?: unknown; reason?: string; errorCode?: string; cleanupError?: string; guidance?: string };
export type CandidateRef = { snapshotId: string; rowId: string; evidenceId?: string };
export type SearchSnapshot = {
  snapshotId: string; runId: string; round: number; searchId?: string | number; seedEpoch: number;
  kind: 'initial' | 'refilter' | 'reseed' | 'legacy'; reason?: string; parentSnapshotId?: string;
  seed?: { seed0?: string; seed1?: string }; seed0?: string; seed1?: string; createdAt: number; status: string;
  rawCount: number; reachableCount: number; lockedRowId?: string; lockedAdv?: number;
};
export type ReverseEvidence = { snapshotId: string; evidenceId: string; matchKind: 'none' | 'unique' | 'multiple'; rows?: Candidate[] };
export type RecordScope = { scope?: 'snapshot' | 'round' | 'session'; runId?: string; round?: number; snapshotId?: string; rowId?: string; candidateId?: string; operationId?: string };
export type TidOutcome = 'named' | 'noCandidate' | 'captureExhausted' | 'missedTrigger' | 'userStopped' | 'deviceLost' | 'scriptError';
export interface StopReport {
  outcome?: TidOutcome;
  runId: string;
  round: number;
  phase: Phase;
  code: StopCode;
  title: string;
  detail: string;
  evidence: EvidenceItem[];
  /** 与停机相关的候选（例如反查唯一匹配个体） */
  candidateIds: string[];
  /** 建议玩家做的事 */
  suggestions: Array<{ label: string; action: FixAction | { kind: 'openRecord' } | { kind: 'openThreshold' } }>;
  inputsStopped?: boolean;
  controllerNeutral?: ControllerNeutral;
  candidateRefs?: CandidateRef[];
  /** 当前画面已保存至磁盘。 */
  framePreserved?: boolean;
  framePath?: string;
}

export type RoundOutcome =
  | 'running'
  | 'notShiny'
  | 'shiny'
  | 'noCandidate'
  | 'missed'
  | 'unknown'
  | 'stopped'
  | 'reverseGuard'
  | 'named'
  | 'starterMissed' | 'captureExhausted' | 'missedTrigger' | 'userStopped' | 'deviceLost' | 'scriptError'
  | 'failed'; // 火红叶绿流程报错停机，原因见 frlg.detail

export interface TimelineItem {
  id: number;
  ts: number;
  runId: string;
  round: number;
  phase: Phase;
  kind: 'phase' | 'result' | 'warn' | 'error' | 'info';
  text: string;
  /** 关键数值，用于表格化展示 */
  data?: Record<string, string | number>;
}

export interface RoundSummary {
  runId: string;
  round: number;
  startedAt: number;
  endedAt?: number;
  kind: RoundKind;
  outcome: RoundOutcome;
  seed0?: string;
  seed1?: string;
  lockedAdv?: number;
  frozen: RoundFrozen;
  candidateCount: number;
  snapshotId?: string;
  warnings: string[];
  actualDelay?: number;
  researchCount: number; // 同轮重新搜索次数
  /** 火红叶绿一轮的内容，其他任务和旧记录没有。此时 `frozen` 只有 `species` 有意义。 */
  frlg?: FrlgRound;
}

/** 火红叶绿一轮的内容。能力读数、分数和全部候选在结果文件里，这里不重复。 */
export interface FrlgRound {
  /** 游戏键，含版本、语言与机型，如 `fr_nx2`。 */
  game: string;
  category: string;
  location?: string;
  /** 目标 Seed，4 位十六进制。 */
  targetSeed: string;
  targetAdvances: number;
  /** 跑的是未经实机验证的目标。已验证的目标和旧记录不带这一项 */
  unverified?: boolean;
  /** 本轮作废重开的次数。作废的一轮沿用同一轮号，只有这一条记录。 */
  retries: number;
  retryReason?: string;
  /** 为什么重开，或停机原因。 */
  detail: string;
  /** 反查定出的 Seed 与帧数，没有定出唯一结果时缺省。 */
  seed?: string;
  advances?: number;
  /** 声音判闪。没有战斗、没有选声音来源或还没有结论时缺省。 */
  sound?: 'heard' | 'notHeard' | 'unclear';
  /** 时差判闪。`unused` 为声音已听清而不用，`unreliable` 为出场推迟后看不准。没有走到这一步时缺省。 */
  lag?: 'shiny' | 'clear' | 'unused' | 'unreliable';
  /** 相对火红叶绿数据目录的结果文件。只保留最近几份，可能已被清理。 */
  resultFile?: string;
}

export interface NamingResult {
  runId: string;
  round: number;
  /** SPEC-24: 取名成功后保留现场供人工核对。 */
  status: 'done' | 'skippedLate' | 'failed';
  targetTid: number;
  targetAdv: number;
  triggerAdv: number;
  actualAdv: number;
  waitedMs: number;
}

export interface TidRow { adv: number; tid: number; sid: number; tsv: number; display: number; elapsedMs: number | null; arrivalAt?: number }
export type TidSortKey = 'adv' | 'tid' | 'sid' | 'tsv' | 'display' | 'elapsedMs' | 'arrivalAt';
export type TidTableSource = { tableId?: string; runId?: string; round?: number };
export type TidTableQuery = { seed0: string; seed1: string; range: number; targets?: number[]; adv?: number; measuredAt?: number };
export type TransferResult = { rows: number; path?: string; cancelled?: boolean };
export type LogSettings = { autoSave: boolean; logDirectory: string; error?: string; writeError?: string; retentionWarning?: string };
export type ActivityBlocker = { id: string; kind: 'prepare' | 'run' | 'capture' | 'script' | 'ocr' | 'staticQuery' | 'swshSearch' | 'tidBuild' | 'export'; label: string; stage: 'preparing' | 'running' | 'saving'; cancellable: boolean };
export type ActivitySnapshot = { busy: boolean; mode: 'normal' | 'installing' | 'shuttingDown'; blockers: ActivityBlocker[] };
export type LogFilter = { runId?: string; round?: number; sources?: LogSource[]; level?: Level; minLevel?: Level; q?: string; afterId?: number };
export type CaptureMode = 'seed' | 'tid' | 'correction';
export interface AcceptedCapture { mode: CaptureMode; seed0: string; seed1: string; adv: number; measuredAt: number }
export type LastSuccessfulSeed = { seed0: string; seed1: string; source: 'probe' | 'manual' | 'hunt' | 'starter' | 'tid' };
export interface CaptureAttempt { mode: CaptureMode; status: 'running' | 'success' | 'failed' | 'stopped'; done: number; total: number; message?: string }
export interface CaptureResult { mode?: CaptureMode; seed0?: string; seed1?: string; seeds?: string[]; adv?: number; measuredAt?: number; ok: boolean; message: string; test?: boolean }
export interface CaptureLive extends AcceptedCapture { active: boolean }
/** 发行页所在的站点。地址写死在后端，前端只传站点名。 */
export type ReleaseSite = 'github';
/**
 * 检查更新的结果。成功时带 `site`（给出结果的站点），查不到时带 `error`，两者只有一个。
 * `latest` 不带 `v`，查询失败或还没有 Tauri 正式版时不提供。
 */
export type UpdateCheck = { current: string; latest?: string; hasUpdate: boolean; notes: string; site?: ReleaseSite; error?: string };
export type OcrTestResult = { text: string; ok: boolean };

// ───────────────────────── 事件（后端 → 前端） ─────────────────────────
export type BackendEvent =
  /** Tauri 适配器在进程会话更换时清理前一个会话的读模型。 */
  | { type: 'sync.reset' }
  /** 日志游标缺口后替换本地窗口，后续增量从新水位开始。 */
  | { type: 'log.reset'; entries: LogEntry[] }
  | { type: 'hello'; sample: boolean; version: string; runtimeError?: string }
  | { type: 'devices'; devices: Devices }
  | { type: 'device.status'; devices: Devices }
  | { type: 'prefs.changed'; preferences: Preferences }
  | ({ type: 'controller.output' } & ControllerOutput)
  | { type: 'controller.keyboard'; state: ControllerKeyboard }
  | { type: 'controller.gamepadClosed' }
  | { type: 'app.activity'; activity: ActivitySnapshot }
  /**
   * 查到新版。启动时的自动检查查到后发一次，`announce` 为 true。窗口重载时随快照补发，`announce` 为 false，
   * 只恢复标记。没有新版或查不到时不发。
   */
  | { type: 'app.updateAvailable'; result: UpdateCheck; announce: boolean }
  | { type: 'logs.settings'; settings: LogSettings }
  | { type: 'frame.clear' }
  | { type: 'frame'; frame: PreviewFrame }
  | { type: 'overlay'; overlay: VideoOverlay }
  | { type: 'log'; entry: LogEntry }
  | ({ type: 'preflight'; task: TaskKind; items: PreflightItem[] } & PreflightRequest)
  | { type: 'run.preparing'; runId: string; kind: TaskKind; startPoint: StartPoint; loop: LoopMode; startedAt: number; deviceGeneration?: DeviceGeneration }
  | { type: 'run.releasing'; runId: string }
  | { type: 'run.started'; runId: string; kind: TaskKind; startPoint: StartPoint; loop: LoopMode; startedAt: number }
  | { type: 'round.started'; summary: RoundSummary }
  | { type: 'round.updated'; summary: RoundSummary }
  /** SPEC-LOOP：批量删除用 throughRound 表示已删除的最大轮号，精确删除只影响 runId 对应的单轮。 */
  | { type: 'records.cleared'; runId?: string; throughRound?: number; round?: never }
  | { type: 'records.cleared'; runId: string; round: number; throughRound?: never }
  /** 火红叶绿一轮结束，记录已经写好。只提醒记录页重读，重连后不回放。 */
  | { type: 'records.added'; runId: string; round: number }
  | { type: 'phase'; runId: string; round: number; phase: Phase; label: string; attempt?: number; of?: number }
  | { type: 'progress'; progress: Progress }
  | { type: 'progress.clear'; runId: string }
  | { type: 'timeline'; item: TimelineItem }
  | { type: 'target.locked'; runId: string; round: number; candidate: Candidate; researched: boolean; snapshotId?: string }
  | { type: 'target.cleared'; runId: string; round: number }
  | { type: 'search.snapshot'; snapshot: SearchSnapshot }
  | { type: 'naming.result'; result: NamingResult }
  | { type: 'tid.rows'; runId: string; round: number; total: number; matches: number[] }
  | { type: 'run.stopping'; runId: string; by: 'user' | 'system' }
  | { type: 'run.stopped'; report: StopReport }
  | { type: 'capture.progress'; runId?: string; round?: number; done: number; total: number; mode: CaptureMode; test?: boolean }
  | ({ type: 'capture.result' } & CaptureResult)
  | { type: 'capture.lastSuccessfulSeed'; lastSuccessfulSeed: LastSuccessfulSeed }
  | { type: 'capture.warning'; mode: CaptureMode; test: boolean; blink: number | null; message: string }
  | ({ type: 'capture.live' } & CaptureLive)
  | { type: 'script.state'; state: ScriptRunState }
  /** 录制中每产生一条命令（含前置 WAIT）推送一次，前端追加到草稿末尾 */
  | { type: 'script.recorded'; lines: string[] }
  | { type: 'static.progress'; jobId: string; scanned: number; range: number; matched: number; done: boolean; cancelled?: boolean; error?: string; errorDetails?: { code: string; limit: number; guidance: string }; appliedProfile?: AppliedStaticProfile }
  /** 剑盾搜索进度。`range` 是要搜索的总帧数，后三项只在终态（`done`）出现。 */
  | { type: 'swsh.search.progress'; jobId: string; scanned: number; range: number; done: boolean; matched?: number; truncated?: boolean; cancelled?: boolean }
  /** SPEC-08/09: 下轮预计值（帧）按物种和样本模式隔离。旧事件缺少 starter 时沿用当前任务模式。 */
  | { type: 'delay.estimate'; species: number; starter?: boolean; nextEstimate: number; reason: string; delayRevision?: number }
  | { type: 'notice'; tone: 'info' | 'warn' | 'error' | 'good'; text: string };

export interface ScriptRunState {
  status: 'idle' | 'running' | 'pausing' | 'paused' | 'stopping' | 'error';
  /** false 表示当前脚本的执行器不支持暂停。 */
  canPause?: boolean;
  line?: number;
  file?: string;
  action?: string;
  waitLeftMs?: number;
  loop?: { i: number; n: number; line?: number };
  source?: string;
  caller?: { line: number; source?: string };
  error?: { line: number; file: string; message: string };
  recording?: 'off' | 'on' | 'paused';
  /** 正在跑的火红叶绿目标未经实机验证。其余情况不带这一项 */
  unverified?: boolean;
}

// ───────────────────────── 操作（前端 → 后端） ─────────────────────────
export type StaticProfile = { version?: 'BD' | 'SP'; tid?: number; sid?: number };
export type AppliedStaticProfile = Required<StaticProfile> & { pid?: string };
export interface StaticQuery {
  profile?: StaticProfile;
  pid?: string;
  seed0: string;
  seed1: string;
  initialAdv: number;
  extraAdv: number;
  offset: number;
  species: number;
  lead: 'none' | 'synchronize' | 'cuteCharm';
  /** 迷人之躯生效时的队首性别；未填写时默认为雌性。 */
  leadGender?: 'male' | 'female';
  syncNature?: string;
  filter: TargetFilter;
  /** 公共筛选 filter 必须满足。非空时还需至少满足其中一组。 */
  groups?: TargetFilter[];
}
export type StaticSortKey = 'adv' | 'shiny' | 'nature' | 'ivsum' | `iv${0 | 1 | 2 | 3 | 4 | 5}` | 'height' | 'weight';
export interface StaticSort { key: StaticSortKey; dir: 1 | -1 }
export interface StaticRow extends Omit<Candidate, 'id' | 'tags'> { stats?: number[] }
export type StaticPreset = { name: string; filter: TargetFilter; groups?: TargetFilter[] };
export type IvObservation = { level: number; stats: number[]; evs?: number[] };
export type IvResult = { nature: string; ranges: Array<[number, number]>; nextLevels?: Array<number | null>; values?: number[][] };
export interface StaticPage {
  jobId: string;
  appliedProfile?: AppliedStaticProfile;
  total: number;
  scanned: number;
  rows: StaticRow[];
  offset: number;
}

export type QqRecipient = 'user' | 'group';
export interface QqSettingsInput {
  appId: string;
  secret?: string;
  rememberSecret: boolean;
  userEnabled: boolean;
  groupEnabled: boolean;
  enabled: boolean;
  onCompleted: boolean;
  onFailed: boolean;
  onStopped: boolean;
  attachImage: boolean;
}
export interface QqSettings extends Omit<QqSettingsInput, 'secret'> {
  hasSecret: boolean;
  userBound: boolean;
  groupBound: boolean;
  groupOpenidCount: number;
  lastError?: string;
}
export interface QqResult {
  ok: boolean;
  error?: string;
  message?: string;
  deliveries?: Array<{ kind: QqRecipient; ok: boolean; error?: string; message?: string }>;
}
export interface QqBinding {
  ok: boolean;
  kind?: QqRecipient;
  status: 'idle' | 'connecting' | 'waiting' | 'bound' | 'cancelled' | 'failed';
  /** 后端计算的验证码剩余秒数和当前验证码代次。 */
  remainingSeconds: number;
  generation: number;
  code?: string;
  expiresAt?: number;
  error?: string;
}

export interface Commands {
  'devices.list': { req: { api?: VideoState['api'] }; res: Devices };
  /** 主窗实时编辑。标识按十进制串传输，结束时只回收匹配的会话。 */
  'devices.beginFrameEdit': { req: { sourceId: string }; res: { sessionId: string } };
  'devices.endFrameEdit': { req: { sessionId: string }; res: void };
  'devices.captureSnapshot': { req: { sourceId?: string }; res: PreviewFrame };
  'devices.releaseSnapshot': { req: { snapshotId?: string; frameId?: number | string; sourceId?: string }; res: void };
  'devices.connectVideo': { req: { device: string; api: VideoState['api'] }; res: void };
  'devices.reconnectVideo': { req: { device?: string; api?: VideoState['api'] }; res: void };
  'devices.disconnectVideo': { req: {}; res: void };
  'devices.connectEasyCon': { req: { port: string }; res: void };
  'devices.reconnectEasyCon': { req: { port?: string }; res: void };
  'devices.disconnectEasyCon': { req: {}; res: void };

  'prefs.get': { req: {}; res: Preferences };
  'prefs.save': { req: Partial<Preferences>; res: Preferences };
  'preview.prefs.get': { req: {}; res: PreviewPreferences };
  'preview.prefs.set': { req: Partial<PreviewPreferences>; res: PreviewPreferences };
  'controller.stick': { req: { side: 'LS' | 'RS' } & ControllerStick; res: void };
  'controller.getKeyboard': { req: {}; res: ControllerKeyboard };
  'controller.setKeyboard': { req: { enabled: boolean }; res: ControllerKeyboard };
  'controller.toggleKeyboard': { req: {}; res: ControllerKeyboard };
  'controller.standby': { req: {}; res: void };
  /** Tauri 在显示浮窗前启用手动控制。false 只显示、保留原模式。
   * SPEC-LOCK：自动流程或编辑器脚本占用手柄时照常打开，回执为 `enabled: false, available: false`，浮窗只能查看；断线时失败。 */
  'controller.openGamepad': { req: { enableKeyboard?: boolean }; res: { open: boolean; keyboard?: ControllerKeyboard } };
  'controller.closeGamepad': { req: {}; res: void };
  /** 同步编辑/组合态，启用时归中原生键盘输入。失败时拒绝请求。 */
  'controller.setTypingInInput': { req: { typing: boolean }; res: void };
  'pad.move': { req: { dx: number; dy: number; dragId?: string }; res: void };
  'pad.resetPosition': { req: {}; res: void };
  'controller.key': { req: { key: string; pressed: boolean }; res: void };
  'controller.release': { req: {}; res: void };
  'controller.getKeymap': { req: {}; res: { mapping: Record<string, string> } };
  'controller.saveKeymap': { req: { mapping: Record<string, string> }; res: { mapping: Record<string, string> } };

  'config.listSeed': { req: {}; res: SeedConfig[] };
  /**
   * 保存配置。mode='create' 时 config.id 为新文件名，已存在则报错；mode='update' 覆盖同名文件。
   * 锁定字段（config.locked）由后端忽略。
   * 模板优先级：templateDraftId（草稿）＞ copyTemplateFrom（新建时复制来源配置的模板）＞ 原有模板。
   */
  'config.saveSeed': { req: { config: SeedConfig; mode: 'create' | 'update'; templateDraftId?: string; copyTemplateFrom?: string }; res: SeedConfig };
  /** 从指定帧的原始画面截取模板，返回草稿（不改变任何已保存配置） */
  'config.captureTemplate': { req: { configId: string; rect: Rect; frameId: number | string; sourceId?: string }; res: TemplateDraft };
  /** 编辑期临时应用 ROI / 阈值 / 草稿模板以获得匹配反馈（不落盘）；clear 恢复生效配置 */
  'config.previewRoi': { req: SeedPreview; res: void };

  'scripts.list': { req: {}; res: ScriptFile[] };
  'scripts.read': { req: { path: string }; res: { text: string } };
  'scripts.save': { req: { path: string; text: string }; res: void };
  'scripts.run': { req: { path: string; text: string }; res: void };
  'scripts.pause': { req: {}; res: void };
  'scripts.resume': { req: { text: string }; res: { ok: boolean; reason?: string } };
  'scripts.stop': { req: {}; res: void };
  'scripts.record': { req: { action: 'start' | 'pause' | 'resume' | 'stop' }; res: void };

  'hunt.delaySamples': { req: { species: number; offset: number; limit: number; starter?: boolean; delay?: HuntDelay }; res: { rows: DelaySample[]; total: number; delay: HuntDelay } };
  /** SPEC-08: 新调用方传当前弹窗的模式，兼容旧调用时允许省略。 */
  'hunt.setDelaySampleExcluded': { req: { species: number; starter?: boolean; round: number; excluded: boolean }; res: { ok: true } };
  'hunt.clearDelaySamples': { req: { species: number }; res: { ok: true } };
  'saves.get': { req: {}; res: TrainerSaves };
  'saves.save': { req: { saves: TrainerSaves }; res: TrainerSaves };
  'hunt.getConfig': { req: {}; res: HuntConfig };
  /** SPEC-26：校准只传秒数，网关按最新已保存模式更新对应阈值并返回完整配置，失败保留原件。 */
  'hunt.saveConfig': { req: { config: HuntConfig; starterDelayUpdates?: StarterDelaysBySpecies; delayUpdates?: HuntDelayUpdate[] } | { delayUpdate: HuntDelayUpdate } | { calibrationThresholdSec: number }; res: HuntConfig };
  /** 重算本次配置的检查项，启动按钮使用此请求的返回值。 */
  'hunt.preflight': { req: { config: HuntConfig; delayUpdates?: HuntDelayUpdate[] } & PreflightRequest; res: PreflightResult };
  /** SPEC-9C: 启动与显式 Delay 更新一并提交，成功返回已确认的配置，失败保留原配置与编辑草稿。 */
  'hunt.start': { req: { config: HuntConfig; delayUpdates?: HuntDelayUpdate[] }; res: { runId: string; config: HuntConfig } };
  'tid.getConfig': { req: {}; res: TidConfig };
  'tid.saveConfig': { req: { config: TidConfig }; res: void };
  'tid.preflight': { req: { config: TidConfig } & PreflightRequest; res: PreflightResult };
  'tid.start': { req: { config: TidConfig }; res: { runId: string } };
  'tid.table.generate': { req: TidTableQuery; res: { tableId: string; total: number; matches: number[]; matchCount?: number; targetAdv?: number } };
  'tid.rows': { req: TidTableSource & { offset: number; limit: number; onlyTargets?: boolean; sort?: { key: TidSortKey; dir: 1 | -1 }; findPrefix?: string; targetAdv?: number }; res: { total: number; rows: TidRow[]; foundIndex?: number } };
  'tid.table.cancelGeneration': { req: {}; res: void };
  'tid.table.cancelTransfer': { req: { operationId?: string }; res: { cancelled: boolean } };
  'tid.table.copy': { req: TidTableSource & { adv?: number; operationId?: string }; res: TransferResult };
  'tid.table.export': { req: TidTableSource & { adv?: number; operationId?: string }; res: TransferResult };
  'task.stop': { req: { runId: string }; res: void };

  'records.rounds': { req: { runId?: string }; res: RoundSummary[] };
  'records.snapshots': { req: { runId: string; round: number }; res: SearchSnapshot[] };
  'records.reverseEvidence': { req: { snapshotId: string; evidenceId?: string }; res: ReverseEvidence[] };
  'records.candidates': { req: { runId: string; round: number; offset: number; limit: number; candidateId?: string; snapshotId?: string; rowId?: string; q?: string }; res: { total: number; rows: Candidate[]; foundIndex?: number } };
  // SPEC-LOOP：空对象清空会话，按轮清理必须带所属运行编号。
  'records.clear': { req: { runId?: string; round?: never } | { runId: string; round: number }; res: { cleared: number } };
  'records.stopReport': { req: { runId: string; round: number }; res: StopReport | null };
  'records.timeline': { req: { runId: string; round: number }; res: TimelineItem[] };
  'records.copy': { req: RecordScope; res: TransferResult };
  'records.export': { req: RecordScope; res: TransferResult };
  'records.cancelTransfer': { req: { operationId: string }; res: { cancelled: boolean } };
  'logs.cancelTransfer': { req: { operationId: string }; res: { cancelled: boolean } };
  'logs.export': { req: LogFilter & { limit?: number; operationId?: string }; res: { path: string; rows: number } | { cancelled: true } };
  'logs.query': { req: LogFilter & { limit: number }; res: LogEntry[] };
  'logs.settings': { req: {}; res: LogSettings };
  'logs.saveSettings': { req: { autoSave: boolean }; res: LogSettings };
  'logs.openFolder': { req: {}; res: { path: string } };

  'transfer.cancel': { req: { operationId: string }; res: { cancelled: boolean } };
  'static.copy': { req: { jobId: string; adv?: number; operationId?: string }; res: TransferResult };
  'static.presets': { req: {}; res: StaticPreset[] };
  'static.savePreset': { req: StaticPreset; res: StaticPreset[] };
  'static.deletePreset': { req: { name: string }; res: StaticPreset[] };
  'static.generate': { req: { query: StaticQuery }; res: { jobId: string } };
  'static.cancel': { req: { jobId: string }; res: void };
  'static.page': { req: { jobId: string; offset: number; limit: number; sort?: StaticSort; findPrefix?: string }; res: StaticPage & { foundIndex?: number } };
  /** 导出完整结果；真实后端弹出系统保存框并返回文件路径。样例实现直接下载 */
  'static.export': { req: { jobId: string; format: 'csv' | 'txt'; operationId?: string }; res: { path: string; rows: number } | { cancelled: true } };

  'capture.start': { req: { configId: string; mode: 'seed' | 'tid'; test?: boolean }; res: void };
  'capture.correct': { req: { configId: string; seed0: string; seed1: string; npcMode?: 'normal' | 'onePkNpc'; test?: boolean }; res: void };
  'capture.state': { req: {}; res: { accepted?: AcceptedCapture; lastSuccessfulSeed?: LastSuccessfulSeed; live: boolean; attempt?: CaptureAttempt } };
  'capture.liveStart': { req: {}; res: void };
  'capture.liveStop': { req: {}; res: void };
  /** SPEC-15/18：指定来源时，迟到的试测停止不影响手动捕获，反之亦然。旧调用可省略。 */
  'capture.stop': { req: { test?: boolean }; res: void };

  'ocr.regions': { req: {}; res: OcrRegion[] };
  'ocr.setRegion': { req: { id: string; rect: Rect; frameId?: number | string; sourceId?: string }; res: void };
  'ocr.test': { req: { id: string; frameId?: number | string; sourceId?: string }; res: OcrTestResult };
  'ocr.testAll': { req: { frameId?: number | string; sourceId?: string }; res: { results: Record<string, OcrTestResult> } };
  'ocr.resetRegion': { req: { id: string }; res: void };
  'ocr.cancel': { req: {}; res: void };
  'ocr.calibrateShiny': { req: { frameId?: number | string; sourceId?: string; starter?: boolean; timeoutMs?: number }; res: { intervalMs: number; suggestedThresholdSec: number; mode: 'normal' | 'starter' } };

  /** 列出 script/ImgLabel 下全部标签，按名称排序。读取失败的文件不返回，由后端写日志。 */
  'labels.list': { req: {}; res: ImageLabel[] };
  /** 从指定帧原始画面截取模板草稿（rect 为源像素），不修改任何已保存标签。帧过期时报 FRAME_EXPIRED。 */
  'labels.captureTemplate': { req: { rect: Rect; frameId: number | string; sourceId?: string }; res: TemplateDraft };
  /**
   * 用编辑中的参数在指定帧上试匹配，不落盘。templateDraftId 缺省时使用 label.name 已保存的模板；
   * 两者都没有时返回 reason。帧过期时报 FRAME_EXPIRED。
   */
  'labels.test': { req: { label: ImageLabel; templateDraftId?: string; frameId: number | string; sourceId?: string }; res: LabelTestResult };
  /**
   * 保存标签。mode='create' 时同名文件已存在则报错；mode='update' 覆盖 previousName（缺省为 label.name）对应的文件，
   * previousName 与 label.name 不同表示改名，新名称已存在时报错。非 107 方法必须有模板（草稿或已保存）。
   * 保留 `.IL` 中前端未识别的字段。返回保存后的标签。
   */
  'labels.save': { req: { label: ImageLabel; mode: 'create' | 'update'; previousName?: string; templateDraftId?: string }; res: ImageLabel };
  /** 删除标签文件。文件不存在时报错；不检查脚本引用，由前端按 usedBy 提示。 */
  'labels.delete': { req: { name: string }; res: void };

  'iv.species': { req: {}; res: Array<{ id: number; name: string }> };
  'iv.calc': { req: { species: number; level?: number; nature: string | null; stats?: number[]; evs?: number[]; observations?: IvObservation[]; characteristic?: string | number; hiddenPower?: string | number }; res: IvResult[] };

  'app.getInfo': { req: {}; res: { name: string; version: string; isPackaged: boolean } };
  /**
   * Tauri 无边框主窗的自绘标题栏，只允许主窗调用，返回操作后的最大化状态。
   * `window.close` 与系统关闭按钮一致，宿主拦截后走排空退出流程。
   */
  'window.minimize': { req: {}; res: { maximized: boolean } };
  'window.toggleMaximize': { req: {}; res: { maximized: boolean } };
  'window.startDragging': { req: {}; res: { maximized: boolean } };
  'window.close': { req: {}; res: { maximized: boolean } };
  'window.state': { req: {}; res: { maximized: boolean } };
  'app.openLogs': { req: {}; res: { ok: true } };
  'app.openGuide': { req: {}; res: { ok: true } };
  /** 在浏览器打开写死的发行页地址，不传 `site` 时打开 GitHub。 */
  'app.openRelease': { req: { site?: ReleaseSite }; res: { ok: true } };
  /** 只比较版本号，不下载、不安装。只查 GitHub，查不到时带 `error`，最长约 15 秒。已有检查在进行时等同一次结果。 */
  'app.checkUpdate': { req: {}; res: UpdateCheck };
  'app.activity': { req: {}; res: ActivitySnapshot };
  /** 主窗已可用。每次启动的首次报告触发自动检查更新（开关关闭时不触发），后端不等检查结束就返回。 */
  'app.rendererReady': { req: { version: string }; res: void };
  'app.getUpdateSettings': { req: {}; res: { autoCheck: boolean } };
  /** 只影响下一次启动，不触发检查。 */
  'app.saveUpdateSettings': { req: { autoCheck: boolean }; res: { autoCheck: boolean } };
  'notify.getSettings': { req: {}; res: { enabled: boolean } };
  'notify.saveSettings': { req: { enabled: boolean }; res: { enabled: boolean } };
  'notify.test': { req: {}; res: { ok: boolean; error?: string } };
  'notify.getQqSettings': { req: {}; res: QqSettings };
  'notify.saveQqSettings': { req: QqSettingsInput; res: QqSettings };
  'notify.verifyQq': { req: {}; res: QqResult };
  'notify.testQq': { req: {}; res: QqResult };
  'notify.startQqBinding': { req: { kind: QqRecipient }; res: QqBinding };
  'notify.getQqBinding': { req: {}; res: QqBinding };
  'notify.cancelQqBinding': { req: {}; res: QqBinding };
  'notify.openQqGuide': { req: {}; res: { ok: boolean; error?: string } };

  'frlg.options': { req: {}; res: FrlgOptions };
  'frlg.settings': { req: {}; res: FrlgSettings };
  /** 只改请求里出现的字段，其他已保存的字段保留；`request`、`options` 按子字段合并后整体校验（范围与规划、生成相同）。原件无效时返回 `CONFIG_INVALID`，请求无效时返回 `INVALID_PAYLOAD`，都不改动原件。 */
  'frlg.saveSettings': { req: { settings: FrlgSettings }; res: null };
  /** 新的搜索开始时取消旧的；`frlg.cancelPlan` 取消正在进行的搜索。 */
  'frlg.plan': { req: { request: FrlgPlanRequest }; res: FrlgPlan };
  'frlg.cancelPlan': { req: {}; res: null };
  /** 导出最近一次原生校准失败的诊断文件至日志目录。 */
  'frlg.exportDiagnostics': { req: {}; res: { file: string } };
  /** `game` 的全部目标能不能自动运行、开跑前准备什么，不看 Seed、帧数和存档设置。未知的游戏键返回 `INVALID_PAYLOAD`。 */
  'frlg.targets': { req: { game: string }; res: FrlgTargets[] };
  /** 可以用来判闪的录音设备。系统不支持录音或列不出来时返回 `AUDIO_UNAVAILABLE`，说明里是原因。 */
  'frlg.soundDevices': { req: {}; res: { id: string; name: string }[] };
  /** 读一次录音设备的音量，第一次读时打开设备。换设备或 3 秒没有再读就关闭，与运行中的判闪无关。系统不支持录音或没有给出设备时返回 `AUDIO_UNAVAILABLE`。 */
  'frlg.soundLevel': { req: { device: string }; res: FrlgSoundLevel };
  /** 现存的运行历史，由旧到新。`recorded` 为假时没有按键记录，不能导出，`reason` 是原因（还在进行、保存失败或旧版本留下）。 */
  'frlg.runs': { req: {}; res: { run: string; rounds: { round: number; recorded: boolean; reason?: string }[] }[] };
  /** 把一轮的按键导出成复现脚本，存进脚本库。都不填时取最近一个可用的轮次，只填 `run` 时取该次运行里最近一个可用的，跳过没有记录或损坏的。`path` 可在脚本页打开。 */
  'frlg.exportScript': { req: { run?: string; round?: number }; res: { path: string; run: string; round: number } };
  /** 方案与选项能否运行（与 `frlg.run` 首键前检查相同，不写盘）。路线支持见 `FrlgPlan.runSupport`。 */
  'frlg.eligibility': { req: FrlgRunRequest; res: { canRun: boolean; code?: string; reason: string | null;
    /** 可以运行，但这个目标没有在实机上跑过。只在为真时出现，由后端路线表给出，界面不另行推断。 */
    unverified?: boolean } };
  /** 启动原生流程，占用自动运行槽，运行态与停止沿用 `script.state` 和 `scripts.stop`；准备期间 `scripts.stop` 也会取消本次运行，返回 `STOPPED`。`runId` 是运行编号，可用于 `task.stop`。`project` 是本次运行目录。 */
  'frlg.run': { req: FrlgRunRequest; res: { runId: string; project: string; plan: unknown; seedMode: number; unverified?: boolean } };

  /** 各类遭遇的区域、天气、宝可梦与中文名，内容固定。 */
  'swsh.options': { req: {}; res: SwshOptions };
  /** 首次使用时为空对象。原件损坏时返回 `CONFIG_INVALID`。 */
  'swsh.settings': { req: {}; res: SwshSettings };
  /** 只替换出现的几项，其余保留。原件无效或请求无效时都不写。 */
  'swsh.saveSettings': { req: { settings: SwshSettings }; res: null };
  /** 从这个 Seed 起连续关 `closes` 次菜单，各消耗多少推进。给了 `observed` 时另返回与之相符的 NPC 数。 */
  'swsh.menuClose': { req: SwshMenuCloseRequest; res: { consumed: number[]; candidates: number[] | null } };
  /** 前提不合法返回 `INVALID_SEARCH`，`message` 说明是哪一项，此时没有作业也没有进度事件。新搜索会取消旧的。 */
  'swsh.search': { req: { request: SwshSearchRequest }; res: { jobId: string } };
  'swsh.cancelSearch': { req: { jobId: string }; res: null };
  /** 按推进数升序，每次至多 1000 行。结果已被新搜索替换时，与复制、导出一样返回 `SEARCH_EXPIRED`。 */
  'swsh.page': { req: { jobId: string; offset: number; limit: number }; res: SwshPage };
  'swsh.copy': { req: { jobId: string; adv?: number; operationId?: string }; res: { rows: number; cancelled?: boolean } };
  'swsh.export': { req: { jobId: string; format: 'csv' | 'txt'; operationId?: string }; res: { path: string; rows: number } | { cancelled: true } };
}

/**
 * 伊机控搜图标签，对应 `script/ImgLabel/<name>.IL`，脚本中以 `@名称` 取得匹配度。
 * 坐标均为源像素（采集原始分辨率，通常 1920×1080），与 `.IL` 文件中的 Range / Target 一致。
 */
export interface ImageLabel {
  /** 标签名即文件名（不含扩展名）：只能包含文字、数字和下划线，不能有空格或标点。 */
  name: string;
  /** 搜索方法编号，见 LABEL_METHODS；107 为文字识别，其余为模板匹配。 */
  method: number;
  /** 搜索范围：只在此区域内寻找目标。 */
  range: Rect;
  /** 目标区域：截取模板的位置（107 时为识别文字的区域），必须位于搜索范围内。 */
  target: Rect;
  /** method=107 时期望识别到的文字；其余方法忽略。 */
  text?: string;
  /** 已保存模板的缩略图地址（源像素 1:1）；107 或尚无模板时缺省。 */
  templateUrl?: string;
  templateSize?: { w: number; h: number };
  /** 匹配度参考值（0~100），写入 `.IL` 的 matchDegree，仅供脚本作者参考，不参与匹配。 */
  matchDegree?: number;
  /** 引用该标签的脚本路径（相对 script 目录），删除和改名时提示影响面。 */
  usedBy?: string[];
}

/**
 * 单次测试结果。score 与脚本 `$n = @名称` 得到的值一致：图像方法 2、4 向零取整，
 * 其余图像方法按 `script_value()` 向上取整，方法 107 走 `score_text_label`；
 * 归一化方法为 0~100，非归一化方法（0/2/4）可能超出该范围；脚本中常写作 `IF $2 >= 95`。
 */
export interface LabelTestResult {
  /** 无法计算时缺省，并给出 reason */
  score?: number;
  /** 最佳匹配位置（源像素），107 或无结果时缺省 */
  at?: Rect;
  /** method=107 时实际识别到的文字 */
  text?: string;
  elapsedMs?: number;
  reason?: string;
}

export interface OcrRegion { id: string; label: string; group: 'pokemon' | 'shiny'; rect: Rect; isDefault: boolean; lastResult?: string }

// ───────────────────────── 火红叶绿 ─────────────────────────
/** 自动方案请求，字段与原版 `AutoSearchRequest` 相同（驼峰命名），缺省项由后端补齐。 */
export interface FrlgPlanRequest {
  game: string;
  tid: number;
  sid: number;
  /** `Static 1` 或 `All Wild Methods` 等原版方法名 */
  method: string;
  category: string;
  location: string;
  pokemon: string;
  maxAdvances: number;
  minAdvances: number;
  ivMin: number[];
  ivMax: number[];
  shiny: string;
  nature: string;
  gender: string;
  ability: string;
  hiddenType: string;
  initialSeedResultCount?: number;
  maxIvCombinations?: number;
  seedMode?: number | null;
  directMode?: boolean;
  directSeed?: string | null;
  directAdvances?: number | null;
  dunsparceThreeSegment?: boolean;
}

/** 运行选项。旧设置里脚本入口专用的字段由后端保留在原件中，提交时一律拒绝。 */
export interface FrlgRunOptions {
  /** 0 精简，1 完整调试（默认） */
  debugLogOutput?: number;
  /** 当前存档已开启神秘礼物：继续菜单的位置不同，目前的路线都不支持。 */
  mysteryGiftEnabled?: boolean;
  recordShinyVideo?: boolean;
  /** 听声音判闪用的录音设备，取自 `frlg.soundDevices` 的 `id`。缺省或空白表示没有选，只用画面判闪。 */
  soundDevice?: string;
}

/** `frlg.eligibility` 与 `frlg.run` 的请求。未知字段一律拒绝。 */
export interface FrlgRunRequest {
  request: FrlgPlanRequest;
  /** `frlg.plan` 的方案编号，运行沿用该方案；请求须与搜索时相同，否则返回 `PLAN_STALE`。 */
  planId?: number;
  options?: FrlgRunOptions;
  /** 首轮须修正时按实测偏差再验一轮。与 `continuousCalibration` 互斥，都不选为单轮。 */
  verifyCalibration?: boolean;
  /** 逐轮修正，直到命中、出闪或连续三轮没有反查出唯一个体。 */
  continuousCalibration?: boolean;
}

/** 原版 `PlanSearchResult.to_dict()`，另附 `seedMode`。 */
export interface FrlgPlan {
  target: {
    target_seed: string; method: string; pokemon: string; level: number; pid: string; shiny: string; nature: string; ability: string;
    ivs: { hp: number; attack: number; defense: number; sp_attack: number; sp_defense: number; speed: number };
    hidden_type: string; hidden_power: number; gender: string;
  };
  initial_seed: { seed: string; advances: number; total_frames: number; total_time: string; seed_time: number; settings: Record<string, unknown> };
  selection: { iv_total: number; iv_average: number };
  route_support: { level: string; summary: string; can_start: boolean };
  warnings: string[];
  search_summary: { matching_outcomes: number; reachable_outcomes: number; feasible_routes: number };
  seedMode: number | null;
  /** 方案编号，运行时传回。 */
  planId: number;
  runSupport: FrlgRunSupport;
}

/** 类别、地点和结论都相同的一组目标。 */
export interface FrlgTargets {
  category: string;
  /** 英文地点名，定点为空 */
  location: string;
  pokemon: string[];
  /** 开跑前的准备事项，取自路线表；不能运行时为空 */
  needs: string[];
  /** 不能自动运行的原因，`null` 表示可以 */
  reason: string | null;
  /** 能运行，但未经实机验证。其余情况不带这一项 */
  unverified?: boolean;
  /** 能不能搜索方案。为假时 `reason` 是搜索会给出的原因（日版的非御三家、未知图腾） */
  searchable: boolean;
}

/** 录音设备此刻的音量。`failed` 时 `reason` 是原因，后端仍会自动重试。 */
export interface FrlgSoundLevel {
  state: 'connecting' | 'connected' | 'failed';
  reason?: string;
  /** 最近的峰值，0～1 */
  peak: number;
  /** 接通后连续 5 秒几乎没有声音，门槛与判「音频静音或音量过低」的相同 */
  quiet: boolean;
}

/** 方案能否运行及原因。 */
export interface FrlgRunSupport { canRun: boolean; reason: string | null }

export interface FrlgOptions {
  games: string[];
  methods: string[];
  natures: string[];
  /** 闪光筛选：Any、Star、Square、Star/Square */
  shinyFilters: string[];
  /** 个体结果的闪光分类 */
  shininess: string[];
  /** 按全国图鉴号排列，每个物种可有的特性英文名 */
  abilities: string[][];
  abilityZh: Record<string, string>;
  genders: string[];
  hiddenTypes: string[];
  /** 版本（fr/lg）→ 定点类别 → 目标英文名 */
  statics: Record<'fr' | 'lg', Record<string, string[]>>;
  wild: Record<'fr' | 'lg', Array<{ location: string; category: string; species: number[] }>>;
  /** 按全国图鉴号排列的英文名，下标 0 为占位 */
  species: string[];
  speciesZh: Record<string, string>;
  locationZh: Record<string, string>;
}

/**
 * 火红叶绿玩家存档。`game` 是 `FrlgOptions.games` 中的游戏键，含版本、语言与机型（如 `lg_jpn_nx2`）；
 * `tid` / `sid` 为 0–65535 的游戏 ID。搜索与运行时按当前存档填入请求的 `game`、`tid`、`sid`。
 */
export interface FrlgSave { id: string; name: string; game: string; tid: number; sid: number }

/** 火红叶绿存档列表（1–20 项）与当前存档编号。保存时整体替换。 */
export interface FrlgSaves { active: string; saves: FrlgSave[] }

/** 火红叶绿页面保存的设置，由前端自定结构。 */
export interface FrlgSettings {
  request?: Partial<FrlgPlanRequest>;
  options?: FrlgRunOptions;
  /** 不提供时沿用原件；提供时整体替换存档列表，校验不通过整次拒绝。 */
  saves?: FrlgSaves;
}

export interface Backend {
  request<K extends keyof Commands>(cmd: K, payload: Commands[K]['req']): Promise<Commands[K]['res']>;
  subscribe(listener: (e: BackendEvent) => void): () => void;
}

// ───────────────────────── 剑盾 ─────────────────────────
export type SwshVersion = 'SW' | 'SH';
/** 遭遇类型：定点、明雷、暗雷、钓鱼。 */
export type SwshKind = 'static' | 'symbol' | 'hidden' | 'fishing';
/** 一份剑盾存档。`tid`、`sid` 是 16 位内部编号，不是训练家卡上的 6 位 ID，由玩家填写，没有缺省值。 */
export interface SwshSave { id: string; name: string; version: SwshVersion; tid: number; sid: number; shinyCharm: boolean; markCharm: boolean }
/** 列表可以为空，此时 `active` 为空字符串。 */
export interface SwshSaves { active: string; saves: SwshSave[] }

/** 英文键与中文名。保存和提交用 `key`，界面只显示 `name`。 */
export interface SwshNamed { key: string; name: string }
export interface SwshArea extends SwshNamed {
  /** 这里会出现的天气，以及各天气下的宝可梦。`shinyLocked` 是其中不会出闪的。 */
  tables: Array<{ weather: string; species: string[]; shinyLocked: string[] }>;
}
export interface SwshOptions {
  weathers: SwshNamed[];
  /** `dex` 是全国图鉴号，形态条目为 `null`。 */
  species: Array<SwshNamed & { dex: number | null }>;
  /** 能出现在图鉴推荐里的宝可梦，不限于当前区域。 */
  recommendable: string[];
  areas: Record<SwshVersion, Record<SwshKind, SwshArea[]>>;
  /** `kinds` 是这种特性对哪几类遭遇有作用。 */
  leads: Array<SwshNamed & { note: string; kinds: SwshKind[] }>;
  natures: SwshNamed[];
  marks: SwshNamed[];
  /** 体型档位与各档对应的数值范围。 */
  heights: Array<{ key: string; min: number; max: number }>;
  limits: { npcs: number; ticks: number; advances: number; results: number };
}

/** 筛选条件。空数组与 `null` 表示不筛；不适用于当前遭遇的条件由后端拒绝。 */
export interface SwshFilter {
  shiny: Array<'none' | 'star' | 'square'>;
  /** 有没有气场，只用于明雷和钓鱼。 */
  brilliant: boolean | null;
  nature: string | null;
  /** EC 能被 100 整除。 */
  rareEc: boolean;
  heights: string[];
  /** 证章的键，`none` 是没有证章。 */
  marks: string[];
  ivMin: number[];
  ivMax: number[];
  /** 为真的那一项改为「等于两个数之一」。 */
  ivOr: boolean[];
  /** 最多走几步遇敌，只用于暗雷。 */
  maxStep: number | null;
}
/** 搜索表单，原样保存。切换遭遇类型时暂时用不到的内容也留着。 */
export interface SwshForm {
  kind: SwshKind;
  area: string | null;
  weather: string | null;
  species: string | null;
  lead: string | null;
  recommended: Array<string | null>;
  kos: number;
  menuClose: boolean;
  npcs: number;
  holding: boolean;
  rain: boolean;
  rainTicks: number;
  fly: boolean;
  flyAreaLoad: number;
  flyNpcs: number;
  start: number;
  count: number;
  filter: SwshFilter;
}
/** 搜索起点。界面只能提交 `confirmed: false`；为真表示由程序测得。 */
export interface SwshAnchor { seed0: string; seed1: string; confirmed: boolean }
export interface SwshSettings { saves?: SwshSaves; search?: SwshForm; anchor?: SwshAnchor }

export interface SwshMenuCloseRequest { seed0: string; seed1: string; weather: string; holding: boolean; npcs: number; closes: number; observed: number | null }
/** 一次搜索。每个字段都必填，不适用的写 `null`、0 或空。 */
export interface SwshSearchRequest {
  seed0: string;
  seed1: string;
  /** 从 Seed 往后推进多少次开始找。 */
  start: number;
  /** 一共找多少帧。 */
  count: number;
  profile: Omit<SwshSave, 'id' | 'name'>;
  kind: SwshKind;
  area: string;
  weather: string;
  /** 定点时是要遇到的宝可梦，必填；其余类型是筛选。 */
  species: string | null;
  lead: string | null;
  recommended: Array<string | null>;
  kos: number;
  menuClose: { npcs: number; holding: boolean } | null;
  rain: { ticks: number } | null;
  fly: { areaLoad: number; npcs: number } | null;
  filter: SwshFilter;
}
export interface SwshRow {
  /** 从 Seed 起算的推进数。 */
  adv: number;
  /** 这一帧在队伍列表里看到的动作：物理或特殊。 */
  motion: 'physical' | 'special';
  /** 第几步遇敌，只有暗雷有。 */
  step: number | null;
  species: string;
  speciesName: string;
  level: number;
  shiny: 'none' | 'star' | 'square';
  /** `opposite` 表示与队首性别相反。 */
  gender: 'genderless' | 'male' | 'female' | 'opposite';
  /** `null` 表示与队首相同。 */
  natureName: string | null;
  ability: 0 | 1 | 2;
  abilityName: string;
  itemName: string | null;
  ec: string;
  pid: string;
  ivs: number[];
  height: number;
  markName: string | null;
  /** 有没有气场，只有明雷和钓鱼有。 */
  brilliant: boolean | null;
  eggMoveName: string | null;
  /** 遇敌之前关菜单、雨点和飞行消耗的推进数。 */
  consumed: number;
  seed0: string;
  seed1: string;
}
export interface SwshPage { jobId: string; offset: number; scanned: number; total: number; rows: SwshRow[] }
