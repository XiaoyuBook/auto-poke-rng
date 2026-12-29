import type { HintMode } from '../lib/hints';
import type {
  FrlgPlan, FrlgPlanRequest, FrlgRunOptions, ActivitySnapshot, LogSettings, SearchSnapshot,
  AcceptedCapture, LastSuccessfulSeed, CaptureLive, CaptureMode, CaptureResult, ControllerKeyboard,
  ControllerOutput, Preferences, BackendEvent, UpdateCheck, Candidate, Devices, FixAction,
  LogEntry, LoopMode, NamingResult, Phase, PreflightItem, HuntConfig, PreviewFrame, Progress, Rect,
  RoundSummary, ScriptRunState, SeedConfig, StartPoint, StaticQuery, StopReport, TaskKind,
  TemplateDraft, TimelineItem, TrainerSaves, VideoOverlay, FrlgSaves,
} from '../contract/types';

// ───────────────────────── 状态形状 ─────────────────────────
/** 启动时冻结的火红叶绿方案。`pokemon` 是显示名，`pokemonKey` 是后端图鉴键，`seed` 为四位初始 Seed。 */
export interface FrlgRunInfo { pokemon: string; pokemonKey: string; seed: string; advances: number; save: string;
  /** 启动时方案搜到的个体；指定 Seed 与帧数时 pid 为空 */
  target?: FrlgPlan['target'];
  /** 本窗口看到的第几次火叶运行，和 `frlgRuns` 比较就知道它跑起来没有 */
  no: number;
  /** 点「开始」那一刻最后一条日志的编号，此后的输出都属于这次运行 */
  logFrom: number;
  /** 启动时后端给出的：目标未经实机验证 */
  unverified?: boolean;
  /** 是玩家点停止的 */
  stopped?: boolean;
  /** 玩家看过结果、回到配置了 */
  closed?: boolean }
export type Page = 'hunt' | 'tid' | 'static' | 'capture' | 'iv' | 'script' | 'ocr' | 'label' | 'records' | 'frlg';
export interface Nav {
  page: Page;
  /** 页面参数（例如轮次记录要定位的运行/轮次/候选） */
  params?: Record<string, any>;
  /** 每次导航自增，页面据此响应“再次跳转到同一处” */
  seq: number;
}

export type DelayEstimate = { species: number; starter: boolean; nextEstimate: number; reason: string; delayRevision?: number };

export interface TaskView {
  runId: string;
  kind: TaskKind;
  startPoint: StartPoint;
  loop: LoopMode;
  startedAt: number;
  status: 'preparing' | 'running' | 'cancelling' | 'releasing' | 'stopped';
  /** 用户点击停止后、后端回执前的本地标记 */
  stopRequestedAt?: number;
  /** SPEC-LOCK：仅在本地等待停机确认时存在。请求身份不依赖可能复用的运行编号或点击毫秒。 */
  pendingStop?: { request: symbol; resume: 'preparing' | 'running' };
  round: number;
  phase: Phase;
  phaseLabel: string;
  attempt?: number;
  of?: number;
  /** 当前阶段的开始时刻（epoch 毫秒）。null 表示页面是中途接上的，不知道真正的开始时刻；undefined 表示本轮还没进入阶段。 */
  phaseSince?: number | null;
  /** 本轮已走完的各阶段累计用时（毫秒），只由本页收到的阶段事件计时。null 表示中途接上，其中有一段不知道多久。 */
  phaseTimes?: Partial<Record<Phase, number | null>>;
  /** 本次运行中各阶段最近走完一次的用时（毫秒），供当前阶段对照。 */
  lastPhaseTimes?: Partial<Record<Phase, number>>;
  /** 页面中途接上正在跑的任务的时刻，用来认出随后补发的旧阶段。 */
  resumedAt?: number;
  /** 收件时的系统时间和页面单调时间，单位均为毫秒。两个时钟的原点不同。 */
  progress?: Progress & { receivedAt: number; receivedMonoMs?: number; waitStartAdv: number };
  locked?: Candidate;
  searchSnapshot?: SearchSnapshot;
  researched?: boolean;
  /** 本轮最近一次测出的 Seed0 与 Seed1 连写。搜索开始前就有，`summary` 里的要等搜索结束才写入；重新测种时清空。 */
  capturedSeed?: string;
  /** 本次搜索开始时还留着的旧快照编号。快照编号仍等于它时，锁定的个体和候选数都是上一次搜索的结果。 */
  searchFrom?: string;
  summary?: RoundSummary;
  /** SPEC-09：任务模式已知、首轮物种尚未知时，按物种暂存本模式的最新广播。 */
  pendingDelayEstimates?: Record<number, DelayEstimate>;
  timeline: TimelineItem[];
  capture?: { done: number; total: number; mode: string };
  naming?: NamingResult;
  tidMatches?: number[];
  report?: StopReport;
  /** 已完成轮次的简要结果，用于显示最近几轮 */
  history: RoundSummary[];
  historyClearedThrough?: number;
  /** SPEC-LOOP：已归档但还显示在当前页的单轮可能被精确删除，不能把它之前的轮次也算作已删。 */
  historyClearedRound?: number;
}

/**
 * Seed 配置编辑草稿（新增或编辑）。保存前只存在于前端；
 * 匹配反馈通过 config.previewRoi 让后端按草稿计算。
 */
export interface SeedEdit {
  mode: 'create' | 'edit';
  /** 打开编辑时选中的配置；新增以它为起点，取消新增回到它 */
  baseId: string;
  /** 草稿（新增时 id 为玩家输入的新名称） */
  cfg: SeedConfig;
  /** 打开弹窗那一刻的内容。关闭时和它相同就直接关，不同才问要不要放弃。 */
  opened: SeedConfig;
  /** 本次截取、尚未保存的模板；null 表示沿用 baseId 的模板 */
  template: TemplateDraft | null;
  /** 发起编辑的页面与控件位置（同一页可有多个选择器） */
  page: Page;
  scope: string;
  /** 每次打开编辑自增。保存、试测等异步回执据此确认仍是同一次编辑 */
  seq: number;
}

/** 眼睛画布：在编辑弹窗里框选范围与模板。范围、阈值和模板写进 seedEdit，这里只有画布自己的状态。 */
export interface Framing {
  /** 在空白处拖动时画哪一个框：template 画眼睛，roi 画搜索范围 */
  mode: 'roi' | 'template';
  /** 画布上的眼睛框（源像素）。没有可信位置时为 null，由玩家自己画 */
  tplRect: Rect | null;
  /** 眼睛框已改动，还没有从定格原图截成模板草稿 */
  tplDirty: boolean;
  /** 最近一次抓拍或截取失败的原因 */
  error: string;
  /** 模板由程序固定，画布只能改范围 */
  locked: boolean;
  /** 每次打开画布自增，用于触发抓拍并核对快照归属 */
  seq: number;
}

/** `passive` 的提示不接收鼠标，点击落到它下面的控件上。 */
export interface Toast { id: number; tone: 'info' | 'warn' | 'error' | 'good'; text: string; passive?: boolean }

/** 定点数据页当前会话最后一次发起的查询绑定（R.1：随会话重建或切换后端自动失效，跨切页保留）。 */
export interface StaticBinding {
  session: number;
  jobId: string | null;
  queryKey: string;
  /** 发起本次提交时的表单条件快照，用于提交在途或结果存在期间切页重挂载时恢复表单条件（R.1/R.4）。 */
  query: StaticQuery;
  submitting?: boolean;
  submitError?: string;
}

export interface AppState {
  connected: boolean;
  sample: boolean;
  version: string;
  runtimeError?: string;
  devices: Devices;
  frame: PreviewFrame | null;
  overlay: VideoOverlay;
  logs: LogEntry[];
  unseenWarn: number;
  preflight: { hunt: PreflightItem[]; tid: PreflightItem[] };
  task: TaskView | null;
  recordsRevision: number;
  /** 收到多少次新增记录的通知。与清理分开计，新增时保留列表和点选过的轮次；未点选时若携带初始 runId 且该运行仍有记录则停留在其最新轮次（火叶新写一轮不抢走珍钻运行详情），否则跟到全局最新一轮。 */
  recordsAdded: number;
  delayEstimate: DelayEstimate | null;
  script: ScriptRunState;
  recordedSeq: number;
  recorded: string[];
  capture: { done: number; total: number; mode: CaptureMode; test?: boolean } | null;
  captureResult: (CaptureResult & { at: number }) | null;
  captureTestResult: (CaptureResult & { at: number }) | null;
  acceptedCapture: AcceptedCapture | null;
  lastSuccessfulSeed: LastSuccessfulSeed | null;
  captureWarning: Extract<BackendEvent, { type: 'capture.warning' }> | null;
  deviceFault: StopReport | null;
  captureLive: CaptureLive | null;
  preferences: Preferences | null;
  controllerKeyboard: ControllerKeyboard | null;
  controllerOutput: ControllerOutput | null;
  activity: ActivitySnapshot;
  /** 火红叶绿点「开始」后请求已发出、后端尚未登记准备期的那一小段（FR-34）。 */
  frlgStarting: boolean;
  /** 最近一次启动的火红叶绿方案，切页返回后运行页仍能显示正在跑什么。没能启动时退回上一次的。 */
  frlgRun: FrlgRunInfo | null;
  /** 本次会话看到火叶流程跑起来的次数 */
  frlgRuns: number;
  /** 最近一次火叶流程出错停下的位置和原因，正常结束或手动停止时为空。再次跑起来时清掉 */
  frlgError?: ScriptRunState['error'];
  /** R.1：火叶日志进度按 `(session, frlgSession)` 隔离缓存，仅同会话切页返回续读；重连或换后端自动失效。 */
  frlgProgress: { session: number; frlgSession: number; progress: import('../lib/frlg-progress').FrlgProgress } | null;
  /** FR-75：即使断开和恢复合并为一次渲染，也须销毁上次连接的资格、方案及在途回执。 */
  frlgSession: number;
  /** FR-75：同一连接内保留方案与编辑值，运行资格由页面每次重新获取。 */
  frlgDraft: {
    request: FrlgPlanRequest;
    runOptions: FrlgRunOptions;
    calibration: 'single' | 'verify' | 'continuous';
    plan: FrlgPlan | null;
  } | null;
  logSettings?: LogSettings;
  staticProgress: Record<string, Extract<BackendEvent, { type: 'static.progress' }>>;
  /** 定点数据页本会话最后一次提交的查询绑定，跨切页卸载重挂载仍锚定当前查询，不回退旧作业（R.1/R.4）。 */
  staticBinding: StaticBinding | null;
  nav: Nav;
  framing: Framing | null;
  /** SPEC-26/27/9C：切页时只在本窗口保留未保存的定点编辑与原始配置，返回后按最新配置复核。 */
  huntDraft: { saved: HuntConfig; cfg: HuntConfig } | null;
  /** 任务配置页上改了还没保存的测种参数，按配置文件名存放。 */
  seedDrafts: import('../lib/seed-drafts').SeedDrafts;
  /** 已保存的 Seed 配置（所有选择器共用同一份） */
  seedConfigs: SeedConfig[];
  /** BDSP 玩家存档；未读取时为 null，读取失败时记录原因 */
  saves: TrainerSaves | null;
  savesError: string;
  /** 存档整表提交进行中。全局只允许一次，关掉再打开编辑框也保持只读，避免两次整表提交互相覆盖。 */
  savesBusy: boolean;
  /**
   * 火红叶绿玩家存档；未读取时为 null。设置里还没有存档时是按上次请求推出的缺省存档（不写盘）。
   * `frlgGames` 是后端支持的游戏键，存档编辑框据此校验。
   */
  frlgSaves: FrlgSaves | null;
  /** 判闪用的录音设备编号，空白为没有选，`null` 为还没读到。与存档一起读取，只由 `saveFrlgSound` 改写。 */
  frlgSound: string | null;
  frlgGames: string[];
  frlgSavesError: string;
  /** 火红叶绿存档整表提交进行中，含义同 `savesBusy`。 */
  frlgSavesBusy: boolean;
  /** 后端会话的序号。会话重建时加一：重置和回放在同一拍里完成，页面看不到断开，靠它重读各自的数据。 */
  session: number;
  seedEdit: SeedEdit | null;
  /** 最近一次保存的配置，发起编辑的选择器据此选中新项 */
  seedSaved: { scope: string; baseId: string; id: string; seq: number } | null;
  /** 当前页面 Seed 配置选择器选中的配置，监看画面的眼睛按钮按它预览 ROI；没有选择器的页面为 null。 */
  eyeSeed: { scope: string; id: string } | null;
  /** 需要“就地补齐”的配置项，页面据此打开对应控件并高亮 */
  fixRequest: { action: PageFix; seq: number } | null;
  ui: {
    videoOpen: boolean;
    popover: null | 'video' | 'easycon' | 'notify' | 'help' | 'sample' | 'beacon' | 'game' | 'base';
    modal: null | 'log' | 'update' | 'save' | 'saves' | 'scale' | 'guide' | 'keymap' | 'command';
    logContext?: { runId?: string; round?: number; source?: string };
    pad: boolean;
    /** 监看画面上的眼睛识别信息：ROI 外框、匹配框、分数与 Adv（本机偏好，默认隐藏）。 */
    eyeInfo: boolean;
    /** 制作视频：由地址参数 ?mode=record 打开，隐藏开发用的「样例数据」标记及规划中的游戏。 */
    record: boolean;
    /** 说明文字显示方式，默认简洁（只在标签旁放说明图标）。 */
    hints: HintMode;
    /** 当前游戏，侧栏和命令面板只显示它的导航。 */
    game: 'bdsp' | 'frlg' | 'swsh';
    /** 正停在某个运行页上，由 useRunPage 登记。 */
    runPage: boolean;
    /** 配置页占用监看栏：视频在上，下面放设置清单。 */
    cfgDock?: boolean;
    /** 正在挑眼睛：监看画面临时亮出识别框，不改本机偏好。 */
    eyeShow?: boolean | 'score';
  };
  toasts: Toast[];
  /** 查到的新版，用于「检查更新」入口的标记和弹窗。`announce` 表示还欠一条提示，由主窗口显示后清除。 */
  update: { result: UpdateCheck; announce: boolean } | null;
  notify: { enabled: boolean; qqEnabled?: boolean };
  keymap: Record<string, string> | null;
}

/** 火叶页面现在显示哪一幕：配置、准备、运行、跑完后的结果（玩家点返回之前一直留着）。 */
export type FrlgView = 'config' | 'starting' | 'running' | 'ended';

/** 页面能处理的补齐动作：启动检查给出的，加上停机报告里的「调整判闪阈值」。 */
export type PageFix = FixAction | { kind: 'openThreshold' };
