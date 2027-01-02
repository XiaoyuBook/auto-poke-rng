import { useSyncExternalStore, useRef, useCallback, useEffect } from 'react';
import type { HintMode } from './lib/hints';
import { errorText, frameError, frameIdentity } from './lib/frames';
import { appendLog, LOG_LIMIT } from './lib/logs';
import type {
  FrlgPlan, FrlgPlanRequest, FrlgRunOptions,
  ActivitySnapshot, LogSettings, SearchSnapshot, PreflightResult, AcceptedCapture, LastSuccessfulSeed, CaptureLive, CaptureMode, CaptureResult, ControllerKeyboard, ControllerOutput, Preferences, Backend, BackendEvent, UpdateCheck, Candidate, Devices, FixAction, LogEntry, LoopMode, NamingResult, Phase, PreflightItem,
  HuntConfig, PreviewFrame, Progress, Rect, RoundSummary, ScriptRunState, SeedConfig, StartPoint, StaticQuery, VideoState, StopReport, TaskKind, TemplateDraft, TimelineItem, TrainerSaves, VideoOverlay, FrlgSaves, SwshOptions, SwshSaves, SwshSearchRequest,
} from './contract/types';
import { defaultFrlgSaves, normalizeFrlgSaves } from './lib/frlg-saves';
import { normalizeSwshSaves } from './lib/swsh-saves';
import { draftOf, type SwshDraft } from './lib/swsh-search';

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
export type Page = 'hunt' | 'tid' | 'static' | 'capture' | 'iv' | 'script' | 'ocr' | 'label' | 'records' | 'frlg' | 'swshSearch';
export interface Nav {
  page: Page;
  /** 页面参数（例如轮次记录要定位的运行/轮次/候选） */
  params?: Record<string, any>;
  /** 每次导航自增，页面据此响应“再次跳转到同一处” */
  seq: number;
}

type DelayEstimate = { species: number; starter: boolean; nextEstimate: number; reason: string; delayRevision?: number };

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

/** 剑盾最近一次提交的搜索（R.1/R.4：随会话重建或切换后端失效，切页后保留）。 */
export interface SwshBinding {
  /** 后端受理后才有。 */
  jobId: string | null;
  /** 提交时的请求。页面据此判断条件有没有改过，表格的列也按它显示。 */
  request: SwshSearchRequest;
  submitting?: boolean;
  /** 没能开始的原因。 */
  error?: string;
}
/** 剑盾页面的全部会话状态，换后端时整体清空。 */
export interface SwshView {
  /** 选项目录与存档一起读取，未读到时为 null。 */
  options: SwshOptions | null;
  /** 可以是空列表：内部 TID/SID 没有缺省值，程序不代为新建。 */
  saves: SwshSaves | null;
  /** 读取失败的原因。 */
  error: string;
  /** 存档整表提交进行中，含义同 `savesBusy`。 */
  savesBusy: boolean;
  /** 正在填写的 Seed 与条件。搜索受理后才写入设置。 */
  draft: SwshDraft | null;
  binding: SwshBinding | null;
  progress: Record<string, Extract<BackendEvent, { type: 'swsh.search.progress' }>>;
}
const EMPTY_SWSH: SwshView = { options: null, saves: null, error: '', savesBusy: false, draft: null, binding: null, progress: {} };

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
  frlgProgress: { session: number; frlgSession: number; progress: import('./lib/frlg-progress').FrlgProgress } | null;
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
  swsh: SwshView;
  nav: Nav;
  framing: Framing | null;
  /** SPEC-26/27/9C：切页时只在本窗口保留未保存的定点编辑与原始配置，返回后按最新配置复核。 */
  huntDraft: { saved: HuntConfig; cfg: HuntConfig } | null;
  /** 任务配置页上改了还没保存的测种参数，按配置文件名存放。 */
  seedDrafts: import('./lib/seed-drafts').SeedDrafts;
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

/** 收到开跑事件时任务已经跑了这么久，说明页面是中途接上的。 */
const RESUME_GAP_MS = 3000;
/** 接上后这段时间内到达的阶段事件是补发的，收件时刻不是真正的开始时刻。 */
const REPLAY_MS = 1000;
/** 结算当前阶段：累计到本轮，并记成最近一次。开始时刻未知时整个阶段记为未知，不能把接上之后的一小段当成全程。 */
function endPhase(t: TaskView): Pick<TaskView, 'phaseTimes' | 'lastPhaseTimes'> {
  const { phase, phaseSince, phaseTimes, lastPhaseTimes } = t;
  if (phase === 'idle' || phaseSince === undefined) return { phaseTimes, lastPhaseTimes };
  const before = phaseTimes?.[phase];
  if (phaseSince === null) return { phaseTimes: { ...phaseTimes, [phase]: null }, lastPhaseTimes };
  const took = Math.max(0, Date.now() - phaseSince);
  return { phaseTimes: { ...phaseTimes, [phase]: before === null ? null : (before ?? 0) + took }, lastPhaseTimes: { ...lastPhaseTimes, [phase]: took } };
}
/** 同一阶段重复上报（对话推进、续搜说明）时继续计时，换阶段时结算上一段。 */
function enterPhase(t: TaskView, phase: Phase): Partial<TaskView> {
  if (t.phase === phase && t.phaseSince !== undefined) return {};
  const replayed = t.resumedAt !== undefined && Date.now() - t.resumedAt < REPLAY_MS;
  return { ...endPhase(t), phaseSince: replayed ? null : Date.now() };
}

const GAME_KEY = 'auto-poke.game';
/** 上次选择的游戏。读不到或不可用时回到珍钻复刻。 */
function savedGame(): AppState['ui']['game'] {
  try {
    const saved = globalThis.localStorage?.getItem(GAME_KEY);
    return saved === 'frlg' || saved === 'swsh' ? saved : 'bdsp';
  } catch {
    return 'bdsp';
  }
}

/** 切换游戏并记住选择，跳到该游戏的第一个页面。 */
export function switchGame(game: AppState['ui']['game'], firstPage: Page) {
  try {
    globalThis.localStorage?.setItem(GAME_KEY, game);
  } catch {
    // 无法持久化时仍切换本次会话。
  }
  // 眼睛预览只属于珍钻复刻：离开时撤下选中的 Seed 配置。存档窗按游戏显示各自的存档，切换时关闭。
  setState((s) => ({
    eyeSeed: game === 'bdsp' ? s.eyeSeed : null,
    ui: { ...s.ui, game, popover: null, modal: s.ui.modal === 'saves' ? null : s.ui.modal },
  }));
  navigate(firstPage);
}

const initial: AppState = {
  connected: false,
  sample: false,
  version: '',
  devices: { video: { status: 'disconnected' }, easycon: { status: 'disconnected' }, ports: [], cameras: [] },
  frame: null,
  overlay: {},
  logs: [],
  unseenWarn: 0,
  preflight: { hunt: [], tid: [] },
  task: null,
  recordsRevision: 0,
  recordsAdded: 0,
  delayEstimate: null,
  script: { status: 'idle', recording: 'off' },
  recordedSeq: 0,
  recorded: [],
  capture: null,
  captureResult: null,
  captureTestResult: null,
  acceptedCapture: null,
  lastSuccessfulSeed: null,
  captureWarning: null,
  deviceFault: null,
  captureLive: null,
  preferences: null,
  controllerKeyboard: null,
  controllerOutput: null,
  activity: { busy: false, mode: 'normal', blockers: [] },
  frlgStarting: false,
  frlgRun: null,
  frlgRuns: 0,
  frlgError: undefined, frlgProgress: null,
  frlgSession: 0,
  frlgDraft: null,
  staticProgress: {},
  staticBinding: null,
  swsh: EMPTY_SWSH,
  nav: { page: 'hunt', seq: 0 },
  framing: null,
  huntDraft: null,
  seedDrafts: {},
  seedConfigs: [],
  saves: null,
  savesError: '',
  savesBusy: false,
  frlgSaves: null,
  frlgSound: null,
  frlgGames: [],
  frlgSavesError: '',
  frlgSavesBusy: false,
  session: 0,
  seedEdit: null,
  seedSaved: null,
  eyeSeed: null,
  fixRequest: null,
  ui: { videoOpen: false, popover: null, modal: null, pad: false, eyeInfo: false, record: false, hints: 'concise', game: savedGame(), runPage: false },
  toasts: [],
  update: null,
  notify: { enabled: false },
  keymap: null,
};

// ───────────────────────── Store ─────────────────────────
type Listener = () => void;
let state: AppState = initial;
const listeners = new Set<Listener>();
const frameListeners = new Set<Listener>();
let backend: Backend | null = null;
let tauriPadBackend: Backend | null = null;
let toastId = 1;
let navSeq = 1;
let fixSeq = 1;
let framingSeq = 1;
let seedEditSeq = 1;
// SPEC-15：配置草稿、画布和后端连接都能独立结束。单槽随本次框选、来源和分辨率失效。
let eyeSnapshot: {
  seq: number;
  backend: Backend;
  video: VideoState;
  frame?: PreviewFrame;
} | undefined;
/** 正在进行的模板截取。同一张定格图上的同一个框只截一次。 */
let eyeCapture: { shot: PreviewFrame; rect: Rect; done: Promise<boolean> } | undefined;
let deviceRevision = 0;
let padClosedRevision = 0;
let seedConfigRequest: Promise<SeedConfig[]> | null = null;
let savesRequest: Promise<TrainerSaves> | null = null;
/** 当前存档提交的序号；换后端或新提交后，旧提交结束时不再改动只读状态。 */
let savesSaveSeq = 0;
let frlgSavesRequest: Promise<FrlgSaves> | null = null;
let frlgSavesSaveSeq = 0;
let frlgSoundSeq = 0;
let swshRequest: Promise<void> | null = null;
let swshSaveSeq = 0;
// SPEC-15/18：试测由整个窗口共享，编辑卡可能在启动 IPC 返回前卸载。用对象身份区分连续两次试测。
let seedTest: { accepted: boolean; cancelled: boolean; stopping: boolean } | null = null;

export function getState() {
  return state;
}
export function setState(fn: (s: AppState) => Partial<AppState> | AppState) {
  const previous = state;
  const patch = fn(previous);
  state = { ...previous, ...patch };
  if (eyeSnapshot && (state.framing?.seq !== eyeSnapshot.seq || !sameVideo(eyeSnapshot.video, state.devices.video))) {
    releaseEyeSnapshot(eyeSnapshot.seq);
  }
  // 同步读和画布共用一次提交。只更新帧时跳过其他选择器，换源、清帧、会话重置仍按完整快照通知。
  if (!Object.hasOwn(patch, 'frame') || Object.keys(patch).length !== 1) {
    for (const l of listeners) l();
  }
  if (state.frame !== previous.frame) {
    for (const l of frameListeners) l();
  }
}
function subscribe(l: Listener) {
  listeners.add(l);
  return () => listeners.delete(l);
}

function subscribeFrame(listener: Listener) {
  frameListeners.add(listener);
  return () => frameListeners.delete(listener);
}
const readFrame = () => state.frame;
const skipFrame = () => null;
const skipSubscription = () => () => {};

/** 读取当前预览帧。停用的监看栏返回空帧，重新启用时直接读取最新快照。 */
export function usePreviewFrame(enabled = true) {
  const read = enabled ? readFrame : skipFrame;
  return useSyncExternalStore(enabled ? subscribeFrame : skipSubscription, read, read);
}

export function useStore<T>(sel: (s: AppState) => T, eq: (a: T, b: T) => boolean = Object.is): T {
  const last = useRef<{ v: T } | null>(null);
  const get = useCallback(() => {
    const v = sel(state);
    if (last.current && eq(last.current.v, v)) return last.current.v;
    last.current = { v };
    return v;
  }, [sel, eq]);
  return useSyncExternalStore(subscribe, get, get);
}
export const shallow = <T extends object>(a: T, b: T) => {
  if (a === b) return true;
  const ka = Object.keys(a) as Array<keyof T>;
  if (ka.length !== Object.keys(b).length) return false;
  return ka.every((k) => Object.is(a[k], b[k]));
};

export function api(): Backend {
  if (!backend) throw new Error('backend not connected');
  return backend;
}

/** 返回当前已连接的后端实例（未连接时为 null），供页面在异步回执到达时核对后端身份（R.4）。 */
export function currentBackend(): Backend | null {
  return backend;
}

export async function refreshDevices(captureApi?: VideoState['api']) {
  const revision = deviceRevision;
  const devices = await api().request('devices.list', { api: captureApi });
  if (deviceRevision === revision) setState((s) => updateDevices(s, devices));
  return devices;
}

export async function syncControllerKeyboard(enabled?: boolean | 'toggle') {
  const source = api();
  const previous = state.controllerKeyboard;
  const keyboard = enabled === undefined
    ? await source.request('controller.getKeyboard', {})
    : enabled === 'toggle'
      ? await source.request('controller.toggleKeyboard', {})
      : await source.request('controller.setKeyboard', { enabled });
  // A takeover broadcast can arrive before an earlier IPC reply.
  if (backend === source && state.controllerKeyboard === previous) {
    setState(() => ({ controllerKeyboard: keyboard }));
  }
}

export function takeRecordedLines() {
  const lines = state.recorded;
  if (lines.length) setState(() => ({ recorded: [] }));
  return lines;
}

// ───────────────────────── 动作 ─────────────────────────
export function toast(text: string, tone: Toast['tone'] = 'info', ms = 3600, passive = false) {
  const id = toastId++;
  setState((s) => ({ toasts: [...s.toasts, { id, tone, text, passive }].slice(-4) }));
  setTimeout(() => setState((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })), ms);
}

export function navigate(page: Page, params?: Record<string, any>) {
  const leaving = page !== state.nav.page;
  if (leaving && state.seedEdit) {
    stopSeedTest();
    void api().request('config.previewRoi', { clear: true }).catch(() => {});
  }
  setState((s) => ({ nav: { page, params, seq: navSeq++ }, ui: { ...s.ui, popover: null }, framing: leaving ? null : s.framing, seedEdit: leaving ? null : s.seedEdit }));
}

export function setUi(patch: Partial<AppState['ui']>) {
  setState((s) => ({ ui: { ...s.ui, ...patch } }));
}

export function controllerOccupied(s: AppState) {
  return (s.task !== null && s.task.status !== 'stopped')
    || ['running', 'paused', 'pausing', 'stopping'].includes(s.script.status)
    || !!s.devices.easycon.busyBy;
}

/** 火红叶绿流程正在运行。网关只对这类脚本上报 canPause=false（流程按毫秒定 Seed），据此和脚本页启动的普通脚本区分。 */
export function frlgRunning(s: Pick<AppState, 'script'>) {
  return s.script.canPause === false && s.script.status !== 'idle' && s.script.status !== 'error';
}

/** 火红叶绿正在准备或交接（后端准备期，或本窗口刚发出启动请求）。 */
export function frlgPreparing(s: AppState) {
  return s.frlgStarting || s.activity.blockers.some((item) => item.kind === 'script' && item.stage === 'preparing');
}

/** 火叶页面现在显示哪一幕：配置、准备、运行、跑完后的结果（玩家点返回之前一直留着）。 */
export type FrlgView = 'config' | 'starting' | 'running' | 'ended';
export function frlgView(s: AppState): FrlgView {
  if (frlgRunning(s)) return 'running';
  if (frlgPreparing(s)) return 'starting';
  const run = s.frlgRun, busy = s.script.status !== 'idle' && s.script.status !== 'error';
  // 别的脚本占着手柄时，停止按钮在配置那一幕，不能停在上次的结果上。
  if (busy || !run || run.closed || s.frlgRuns > run.no) return 'config';
  // 启动已成功、运行事件还没到时仍算准备中；跑起来过、现在不在跑，就是结束了。
  return s.frlgRuns < run.no ? 'starting' : 'ended';
}

/** 控制器被占用或火红叶绿正在准备时不能切换游戏，否则会卸载唯一的停止入口（FR-34）。 */
export function gameSwitchLocked(s: AppState) {
  return controllerOccupied(s) || frlgPreparing(s);
}

export function closeVirtualPad() {
  if (!state.ui.pad) return;
  setUi({ pad: false });
  void api().request('controller.closeGamepad', {}).catch((err: unknown) => toast(errorText(err), 'error'));
}

async function showVirtualPad(enable: boolean) {
  const source = api();
  if (tauriPadBackend === source) {
    // Tauri 由原生钩子接管映射键，主窗直接提交开窗意图。
    const previous = state.controllerKeyboard;
    const closedRevision = padClosedRevision;
    const result = await source.request('controller.openGamepad', { enableKeyboard: enable });
    if (!result.open) throw new Error('虚拟手柄未能打开。');
    // 用户可在浮窗刚显示时按 Esc；关闭事件优先于此前发出的开窗回执。
    if (tauriPadBackend === source && padClosedRevision === closedRevision) {
      setState(s => ({ ui: { ...s.ui, pad: true },
        // 开窗期间可能收到任务接管广播，以较新的状态为准。
        controllerKeyboard: s.controllerKeyboard === previous ? result.keyboard ?? previous : s.controllerKeyboard,
      }));
    }
    return;
  }
  // Electron 和网页样例的开窗回执不包含接管结果，沿用它们的两步协议。
  const wasOpen = state.ui.pad;
  if (state.devices.easycon.status !== 'connected') {
    if (enable) setUi({ pad: true });
    return;
  }
  let opened = false;
  try {
    const result = await source.request('controller.openGamepad', {});
    if (!result.open) throw new Error('虚拟手柄未能打开。');
    opened = true;
    if (backend !== source) return;
    const keyboard = result.keyboard ?? state.controllerKeyboard;
    if (enable && state.devices.easycon.status === 'connected' && !controllerOccupied(state)
      && keyboard?.available !== false && !keyboard?.enabled) {
      await syncControllerKeyboard(true);
    }
    if (backend === source) setUi({ pad: true });
  } catch (error) {
    if (backend !== source) return;
    setUi({ pad: wasOpen });
    if (opened && !wasOpen) await source.request('controller.closeGamepad', {}).catch(() => {});
    throw error;
  }
}

export function openVirtualPad() {
  return showVirtualPad(true).catch((err: unknown) => toast(errorText(err), 'error'));
}

// 自动显示仅创建窗口，保留原有键盘接管状态。
export function showRecordingPad() {
  return showVirtualPad(false);
}

export function toggleVirtualPad() {
  if (state.ui.pad) closeVirtualPad();
  else openVirtualPad();
}

export function handleVirtualPadShortcut(event: KeyboardEvent) {
  const { ui, framing } = state;
  if (event.key !== 'Escape' || event.altKey || event.metaKey || event.shiftKey || event.isComposing) return false;
  if (!ui.pad) return false;
  if (event.ctrlKey) {
    event.preventDefault();
    if (!event.repeat) closeVirtualPad();
    return true;
  }
  if (controllerOccupied(state)) {
    // SPEC-LOCK：流程占用手柄时 Esc 只关浮窗，不停止、不暂停运行。与桌面宿主相同，先于弹窗处理。
    event.preventDefault();
    if (!event.repeat) closeVirtualPad();
    return true;
  }
  if (ui.modal || ui.popover || framing || event.defaultPrevented) return false;
  event.preventDefault();
  if (!event.repeat && state.devices.easycon.status === 'connected' && state.controllerKeyboard?.available) {
    void syncControllerKeyboard('toggle').catch((err: unknown) => toast(errorText(err), 'error'));
  }
  return true;
}

/** 保存界面偏好并同步到前端 store；保存成功返回 `true`，失败弹出提示并返回 `false`。 */
export async function savePreferences(patch: Partial<Preferences>): Promise<boolean> {
  try {
    const preferences = await api().request('prefs.save', patch);
    setState(() => ({ preferences }));
    return true;
  } catch (err) {
    toast(err instanceof Error ? err.message : String(err), 'error');
    return false;
  }
}

export function openLog(ctx?: AppState['ui']['logContext']) {
  setState((s) => ({ ui: { ...s.ui, modal: 'log', logContext: ctx, popover: null }, unseenWarn: 0 }));
}

/** 页面能处理的补齐动作：启动检查给出的，加上停机报告里的「调整判闪阈值」。 */
type PageFix = FixAction | { kind: 'openThreshold' };

/** 处理启动检查的「补齐」，itemId 为可选的预检项标识，决定打开哪个配置槽。 */
export function requestFix(action: PageFix, itemId?: string) {
  if (action.kind === 'connectVideo') return setUi({ popover: 'video' });
  if (action.kind === 'connectEasyCon') return setUi({ popover: 'easycon' });
  if (action.kind === 'openOcr') return navigate('ocr', { region: action.region });
  // SPEC-03: 过场预检项打开自己的编辑卡，避免保存回执写入普通测种槽。
  if (action.kind === 'editSeedConfig') return beginSeedEdit('edit', action.configId,
    itemId === 'transitionConfig' ? 'hunt.transition' : `${state.nav.page}.seed`);
  setState(() => ({ fixRequest: { action, seq: fixSeq++ } }));
}
export function clearFix() {
  setState(() => ({ fixRequest: null }));
}

// ───────────── 玩家存档：BDSP 页面共用 ─────────────
/** 读取存档列表。并发调用共用一次请求，失败时记录原因供页面提示重试。 */
export function refreshSaves() {
  if (savesRequest) return savesRequest;
  const from = api();
  const pending: Promise<TrainerSaves> = from.request('saves.get', {}).then((saves) => {
    if (backend === from) setState(() => ({ saves, savesError: '' }));
    return saves;
  }, (error: unknown) => {
    if (backend === from) setState(() => ({ savesError: errorText(error) }));
    throw error;
  }).finally(() => { if (savesRequest === pending) savesRequest = null; });
  savesRequest = pending;
  return pending;
}
/** 提交整份存档列表。后端校验通过才替换，失败时保留原列表并抛出原因。 */
export async function saveSaves(next: TrainerSaves) {
  if (state.savesBusy) throw new Error('上次修改尚在保存，请稍候再试。');
  const from = api();
  const seq = ++savesSaveSeq;
  setState(() => ({ savesBusy: true }));
  try {
    const saves = await from.request('saves.save', { saves: next });
    if (backend === from) setState(() => ({ saves, savesError: '' }));
    return saves;
  } finally {
    if (seq === savesSaveSeq) setState(() => ({ savesBusy: false }));
  }
}

// ───────────── 玩家存档：火红叶绿 ─────────────
/**
 * 读取火红叶绿存档与支持的游戏键。并发调用共用一次请求。设置里没有存档时用上次请求推出缺省存档，
 * 不写盘；读取失败时记录原因供侧栏提示重试。
 */
export function refreshFrlgSaves() {
  if (frlgSavesRequest) return frlgSavesRequest;
  const from = api(), soundSeq = frlgSoundSeq;
  const pending: Promise<FrlgSaves> = Promise.all([from.request('frlg.settings', {}), from.request('frlg.options', {})]).then(([settings, options]) => {
    const saves = settings.saves ?? defaultFrlgSaves(settings.request, options.games);
    if (backend === from) setState((s) => ({
      frlgSaves: saves, frlgGames: options.games, frlgSavesError: '',
      // 旧设置没有这一项，等于没有选（SPEC-FRLG）。读取期间已经改选的以改选的为准。
      frlgSound: soundSeq === frlgSoundSeq ? settings.options?.soundDevice ?? '' : s.frlgSound,
    }));
    return saves;
  }, (error: unknown) => {
    if (backend === from) setState(() => ({ frlgSavesError: errorText(error) }));
    throw error;
  }).finally(() => { if (frlgSavesRequest === pending) frlgSavesRequest = null; });
  frlgSavesRequest = pending;
  return pending;
}
/** 提交整份火红叶绿存档列表。后端校验通过才替换，失败时保留原列表并抛出原因。 */
export async function saveFrlgSaves(next: FrlgSaves) {
  if (state.frlgSavesBusy) throw new Error('上次修改尚在保存，请稍候再试。');
  const from = api();
  const seq = ++frlgSavesSaveSeq;
  const saves = normalizeFrlgSaves(next);
  setState(() => ({ frlgSavesBusy: true }));
  try {
    await from.request('frlg.saveSettings', { settings: { saves } });
    if (backend === from) setState(() => ({ frlgSaves: saves, frlgSavesError: '' }));
    return saves;
  } finally {
    if (seq === frlgSavesSaveSeq) setState(() => ({ frlgSavesBusy: false }));
  }
}

/** 改选判闪用的录音设备，空串为不选。只提交这一项，其他设置由后端保留；失败时保留原来的选择并抛出原因。 */
export async function saveFrlgSound(soundDevice: string) {
  const from = api();
  await from.request('frlg.saveSettings', { settings: { options: { soundDevice } } });
  if (backend !== from) return;
  frlgSoundSeq++;
  setState(() => ({ frlgSound: soundDevice }));
}

// ───────────── 剑盾：选项目录、存档与搜索条件 ─────────────
/** 改剑盾页面的会话状态。 */
export const setSwsh = (patch: Partial<SwshView>) => setState((s) => ({ swsh: { ...s.swsh, ...patch } }));

/**
 * 读取选项目录和设置。并发调用共用一次请求。已经在填写的条件不被设置覆盖；
 * 读取失败时记录原因，页面与侧栏提示重试。
 */
export function refreshSwsh() {
  if (swshRequest) return swshRequest;
  const from = api();
  const pending: Promise<void> = Promise.all([from.request('swsh.options', {}), from.request('swsh.settings', {})]).then(([options, settings]) => {
    if (backend === from) setSwsh({ options, saves: settings.saves ?? { active: '', saves: [] }, draft: state.swsh.draft ?? draftOf(settings), error: '' });
  }, (error: unknown) => {
    if (backend === from) setSwsh({ error: errorText(error) });
    throw error;
  }).finally(() => { if (swshRequest === pending) swshRequest = null; });
  swshRequest = pending;
  return pending;
}
/** 提交整份剑盾存档列表。后端校验通过才替换，失败时保留原列表并抛出原因。 */
export async function saveSwshSaves(next: SwshSaves) {
  if (state.swsh.savesBusy) throw new Error('上次修改尚在保存，请稍候再试。');
  const from = api(), seq = ++swshSaveSeq, saves = normalizeSwshSaves(next);
  setSwsh({ savesBusy: true });
  try {
    await from.request('swsh.saveSettings', { settings: { saves } });
    if (backend === from) setSwsh({ saves });
  } finally {
    if (seq === swshSaveSeq) setSwsh({ savesBusy: false });
  }
}

// ───────────── Seed 配置：共享列表、编辑草稿、眼睛画布 ─────────────
/** 读取测种配置列表。并发调用共用一次请求；会话重建或换了后端后，旧请求的结果不再写入。 */
export function refreshSeedConfigs() {
  if (seedConfigRequest) return seedConfigRequest;
  const from = api(), session = state.session;
  const pending: Promise<SeedConfig[]> = from.request('config.listSeed', {}).then((list) => {
    if (backend === from && state.session === session) setState(() => ({ seedConfigs: list }));
    return list;
  }).finally(() => { if (seedConfigRequest === pending) seedConfigRequest = null; });
  seedConfigRequest = pending;
  return pending;
}

function copyName(id: string, list: SeedConfig[]) {
  const stem = id.replace(/\.json$/i, '').replace(/_copy\d*$/, '');
  for (let i = 1; ; i++) {
    const n = `${stem}_copy${i === 1 ? '' : i}.json`;
    if (!list.some((c) => c.id === n)) return n;
  }
}

/** 打开配置编辑。新建时以 baseId 的当前值为蓝本。页面上改过、还没保存的参数一起带进弹窗，从哪个入口打开都一样。 */
export async function beginSeedEdit(mode: 'create' | 'edit', baseId: string, scope?: string) {
  const list = state.seedConfigs.length ? state.seedConfigs : await refreshSeedConfigs();
  const base = list.find((c) => c.id === baseId);
  if (!base) return toast(`配置文件「${baseId}」不存在`, 'error');
  if (mode === 'create' && base.locked?.length) return toast('御三家专用配置不可用作新配置的蓝本', 'warn');
  const cfg: SeedConfig = structuredClone({ ...base, ...state.seedDrafts[baseId] });
  if (mode === 'create') {
    cfg.id = copyName(base.id, list);
    cfg.usedBy = [];
  }
  setState((s) => ({ seedEdit: { mode, baseId, cfg, opened: cfg, template: null, page: s.nav.page, scope: scope ?? `${s.nav.page}.seed`, seq: seedEditSeq++ }, framing: null }));
}
export function updateSeedEdit(patch: Partial<SeedConfig>) {
  setState((s) => ({ seedEdit: s.seedEdit && { ...s.seedEdit, cfg: { ...s.seedEdit.cfg, ...patch } } }));
}

/** 用已保存的配置开始试测。过场校正使用最近成功的 Seed，启动失败释放本次标记并向编辑器抛出原因。 */
export async function startSeedTest(config: SeedConfig) {
  const recent = state.lastSuccessfulSeed;
  if (seedTest || state.capture || (config.kind === 'transition' && !recent)) return;
  const test = { accepted: false, cancelled: false, stopping: false };
  seedTest = test;
  try {
    if (config.kind === 'transition' && recent) {
      await api().request('capture.correct', { configId: config.id, seed0: recent.seed0, seed1: recent.seed1, test: true });
    } else {
      await api().request('capture.start', { configId: config.id, mode: config.kind === 'tid' ? 'tid' : 'seed', test: true });
    }
  } catch (error) {
    if (seedTest === test) seedTest = null;
    throw error;
  }
  // SPEC-18：进度与终态可能早于启动回执。已结束的试测不能补发停止，避免误停刚开始的手动测种。
  if (seedTest !== test) return;
  test.accepted = true;
  if (test.cancelled) stopSeedTest();
}

/** 取消准备中或正在采样的配置试测。停止失败显示宿主错误，保留再次停止入口。 */
export function stopSeedTest() {
  if (!backend || (state.capture && !state.capture.test) || (!seedTest && !state.capture?.test)) return;
  // SPEC-15/18：切子页、取消草稿和卸载可能连续触发。等首个试测进度或受理回执再停，避免向空槽发送停止。
  const test = seedTest ??= { accepted: true, cancelled: false, stopping: false };
  test.cancelled = true;
  if (test.stopping || (!test.accepted && !state.capture?.test)) return;
  test.stopping = true;
  void backend.request('capture.stop', { test: true }).catch((error: unknown) => {
    if (seedTest !== test) return;
    test.stopping = false;
    test.cancelled = false;
    toast(errorText(error), 'error');
  });
}

/** 仅隐藏原槽的编辑卡。停止其试测并撤下草稿预览，保留未保存的模板和参数，失败时提示宿主原因。 */
export function hideSeedEditor({ scope, baseId }: SeedEdit) {
  stopSeedTest();
  // SPEC-03/15：另一张编辑卡正在预览时不覆盖它。放弃、跨页与保存各自负责清空草稿。
  if (state.seedEdit?.scope !== scope || state.seedEdit.baseId !== baseId) return;
  if (state.framing) setState(() => ({ framing: null }));
  void backend?.request('config.previewRoi', { clear: true, keepDrafts: true }).catch((error: unknown) => toast(errorText(error), 'error'));
}

export function cancelSeedEdit() {
  stopSeedTest();
  setState(() => ({ seedEdit: null, framing: null }));
  api().request('config.previewRoi', { clear: true }).catch(() => {});
}
/**
 * 提交草稿；返回保存后的配置 id。stay 为真时编辑器不关闭，改为继续编辑刚保存的文件，
 * 供「保存并试测」使用（SPEC-15：试测只用已保存的配置）。
 */
export async function saveSeedEdit(stay = false): Promise<string | null> {
  const e = state.seedEdit, drafts = state.seedDrafts;
  if (!e) return null;
  const saved = await api().request('config.saveSeed', {
    config: e.cfg,
    mode: e.mode === 'create' ? 'create' : 'update',
    templateDraftId: e.template?.draftId,
    copyTemplateFrom: e.mode === 'create' ? e.baseId : undefined,
  });
  // 按打开序号判断归属：保存途中草稿对象会因截取回执等更新而替换，仍是同一次编辑。
  const own = (s: AppState) => s.seedEdit?.seq === e.seq;
  setState((s) => ({
    seedConfigs: s.seedConfigs.some((config) => config.id === saved.id)
      ? s.seedConfigs.map((config) => config.id === saved.id ? saved : config)
      : [...s.seedConfigs, saved],
    seedEdit: !own(s) ? s.seedEdit : stay ? { ...e, mode: 'edit' as const, baseId: saved.id, cfg: structuredClone(saved), opened: saved, template: null } : null,
    framing: own(s) && !stay ? null : s.framing,
    // SPEC-03/15：旧草稿的保存仍更新共享列表。再次打开相同选择器后不能替新草稿选中旧文件。
    seedSaved: own(s) ? { scope: e.scope, baseId: e.baseId, id: saved.id, seq: Date.now() } : s.seedSaved,
    // 页面上改过的参数已经随弹窗存进这份配置，新增时存进新的那份、起点不变。保存途中又改过的仍留着。
    seedDrafts: Object.fromEntries(Object.entries(s.seedDrafts).filter(([id, draft]) => (id !== e.baseId && id !== saved.id) || draft !== drafts[id])),
  }));
  if (!state.seedEdit) api().request('config.previewRoi', { clear: true }).catch(() => {});
  return saved.id;
}

/** 在编辑弹窗里打开画布。范围、阈值和模板都直接写进配置草稿，画布只记录眼睛框的位置和截取进度。 */
export function openEyeCanvas(mode: 'roi' | 'template' = 'template') {
  const e = state.seedEdit;
  if (!e) return;
  const locked = !!e.cfg.locked?.includes('template');
  setState(() => ({
    framing: { mode: locked ? 'roi' : mode, tplRect: e.template?.rect ?? null, tplDirty: false, error: '', locked, seq: framingSeq++ },
  }));
}
/** 放弃本次截取的模板，沿用已保存的那张。画布上的眼睛框清空，等新的匹配位置或玩家重画。 */
export function revertEyeTemplate(base: SeedConfig) {
  setState((s) => ({
    seedEdit: s.seedEdit && { ...s.seedEdit, template: null, cfg: { ...s.seedEdit.cfg, templateSize: base.templateSize } },
    framing: s.framing && { ...s.framing, tplRect: null, tplDirty: false, error: '' },
  }));
}
export function patchFraming(p: Partial<Framing>) {
  setState((s) => ({ framing: s.framing && { ...s.framing, ...p } }));
}

function sameVideo(before: VideoState, video: VideoState) {
  // 同一 sourceId 内 WGC 允许变更原图尺寸，快照身份仍由来源代数和响应帧元数据确定。
  return video.status === 'connected' && before.sourceId === video.sourceId;
}

function releaseSnapshot(source: Backend, frame: PreviewFrame) {
  const { snapshotId, frameId, sourceId } = frame;
  if (!snapshotId && (!sourceId || frameId === undefined)) throw new Error('抓拍回执缺少快照身份');
  const payload = snapshotId
    ? { snapshotId, frameId, sourceId }
    : { frameId, sourceId };
  void source.request('devices.releaseSnapshot', payload)
    .catch(error => toast(`眼睛快照释放失败：${errorText(error)}`, 'error'));
}

/** 卸载与关窗可先后发生。仅当前画布的第一次清理会向原连接归还快照。 */
export function releaseEyeSnapshot(seq: number) {
  if (eyeSnapshot?.seq !== seq) return;
  const { backend, frame } = eyeSnapshot;
  eyeSnapshot = undefined;
  if (frame) releaseSnapshot(backend, frame);
}

export function ownsEyeSnapshot(frame: PreviewFrame) {
  return eyeSnapshot?.frame === frame;
}

/** SPEC-15：每次抓拍用独立对象区分回执。重拍成功由网关替换旧槽，失败保留有效旧图。 */
export async function captureEyeSnapshot(seq: number) {
  const video = state.devices.video;
  if (state.framing?.seq !== seq || video.status !== 'connected') return null;
  const owner = { seq, backend: api(), video, frame: eyeSnapshot?.frame };
  eyeSnapshot = owner;
  const frame = await owner.backend.request('devices.captureSnapshot', { sourceId: video.sourceId });
  if (eyeSnapshot !== owner) {
    // F1：每个回执携带自己的 snapshotId，换画布后也必须只归还该回执对应的单槽。
    releaseSnapshot(owner.backend, frame);
    return null;
  }
  owner.frame = frame;
  if (frame.sourceId !== video.sourceId) {
    releaseEyeSnapshot(seq);
    return null;
  }
  return frame;
}

/**
 * SPEC-15：从定格原图截取当前眼睛框，成功后写入配置草稿。同一个框正在截取时共用那次结果；
 * 截取期间框又动了或换了草稿，旧回执作废，由新框自己的截取负责。返回当前框是否已截好。
 */
export function captureEyeTemplate(): Promise<boolean> {
  const f = state.framing;
  const e = state.seedEdit;
  const rect = f?.tplRect;
  if (!f || !e || f.locked || !rect) return Promise.resolve(false);
  const shot = eyeSnapshot?.seq === f.seq ? eyeSnapshot.frame : undefined;
  if (!shot) {
    patchFraming({ error: '定格画面已失效，请点「重拍一帧」后重新框选。' });
    return Promise.resolve(false);
  }
  if (eyeCapture?.shot === shot && eyeCapture.rect === rect) return eyeCapture.done;
  const own = () => state.framing?.seq === f.seq && state.framing.tplRect === rect && ownsEyeSnapshot(shot);
  const done = api().request('config.captureTemplate', { configId: e.mode === 'create' ? e.baseId : e.cfg.id, rect, ...frameIdentity(shot) })
    .then((draft) => {
      if (!own()) return false;
      setState((s) => ({
        framing: s.framing && { ...s.framing, tplDirty: false, error: '' },
        seedEdit: s.seedEdit && { ...s.seedEdit, template: draft, cfg: { ...s.seedEdit.cfg, templateSize: { w: draft.rect.w, h: draft.rect.h } } },
      }));
      return true;
    }, (error: unknown) => {
      if (own()) patchFraming({ error: frameError(error, '请点「重拍一帧」并重新框选。') });
      return false;
    })
    .finally(() => { if (eyeCapture?.done === done) eyeCapture = undefined; });
  eyeCapture = { shot, rect, done };
  return done;
}

export function preflightItems(result: PreflightResult, requestId: string, configRevision: number): PreflightItem[] | undefined {
  if (Array.isArray(result)) return result;
  if (result.requestId === requestId && result.configRevision === configRevision) return result.items;
}

export function taskStopping(task: TaskView) {
  return task.status === 'cancelling' || task.status === 'releasing';
}

// SPEC-LOCK：点击停止只锁住按钮。后端尚未确认时，仍须接收正在执行的那一轮的进度。
function acceptsRunProgress(t: TaskView) {
  return t.status === 'running' || t.pendingStop?.resume === 'running';
}

/** 请求停止当前任务并记录点击时刻（毫秒）。发送失败时按最新后端事件恢复，已确认停机或换代则忽略。 */
export async function stopTask() {
  const t = state.task;
  if (!t || (t.status !== 'running' && t.status !== 'preparing')) return;
  const pendingStop = { request: Symbol(), resume: t.status };
  setState(() => ({ task: { ...t, status: 'cancelling', pendingStop, stopRequestedAt: Date.now() } }));
  try {
    await api().request('task.stop', { runId: t.runId });
  } catch (e) {
    // SPEC-LOCK：新会话可能复用 runId，旧请求失败不能撤销新任务的停止或覆盖停机报告。
    const current = state.task;
    if (current?.pendingStop?.request !== pendingStop.request) return;
    const status = current.pendingStop.resume;
    setState(() => ({ task: { ...current, status, stopRequestedAt: undefined, pendingStop: undefined } }));
    toast('停止请求失败：' + errorText(e), 'error');
  }
}

export function dismissTask() {
  setState(() => ({ task: null }));
}

// ───────────────────────── 事件归约 ─────────────────────────
function updateDevices(s: AppState, devices: Devices): Partial<AppState> {
  const { video, easycon } = devices;
  const prior = s.devices.video;
  const newVideo = video.status !== 'connected' || video.device !== prior.device || video.api !== prior.api
    || (video.sourceId !== undefined && video.sourceId !== s.frame?.sourceId);
  return {
    devices,
    ...(easycon.status === 'connected' ? {} : { controllerOutput: null }),
    ...(newVideo ? { frame: null, overlay: {} } : {}),
    ...(easycon.status === 'connected' || !s.ui.pad ? {} : { ui: { ...s.ui, pad: false } }),
  };
}

// SPEC-LOOP：归档和广播分两步完成，迟到的时间轴、行表和换轮事件不能把已清理的记录带回来。
function roundCleared(task: TaskView, round: number) {
  return round === task.historyClearedRound || (task.historyClearedThrough !== undefined && round <= task.historyClearedThrough);
}

function reduce(s: AppState, e: BackendEvent): Partial<AppState> {
  switch (e.type) {
    case 'sync.reset':
      deviceRevision++;
      padClosedRevision++;
      seedConfigRequest = null;
      return {
        ...initial, session: s.session + 1, nav: s.nav, toasts: s.toasts, huntDraft: s.huntDraft, seedDrafts: s.seedDrafts,
        frlgSession: s.frlgSession + 1,
        frlgDraft: s.frlgDraft && { ...s.frlgDraft, plan: null },
        swsh: { ...EMPTY_SWSH, draft: s.swsh.draft },
        // 页面还开着，它登记的测种配置照旧，列表读回来后预览自动续上。
        eyeSeed: s.eyeSeed,
        ui: { ...s.ui, pad: false }, recordsRevision: s.recordsRevision + 1,
        recordedSeq: s.recordedSeq + 1, logSettings: undefined,
      };
    case 'log.reset':
      return { logs: e.entries.slice(-LOG_LIMIT), unseenWarn: 0 };
    case 'hello':
      return { connected: true, sample: e.sample, version: e.version, runtimeError: e.runtimeError };
    case 'devices':
    case 'device.status':
      deviceRevision++;
      return updateDevices(s, e.devices);
    case 'prefs.changed':
      return { preferences: e.preferences };
    case 'controller.keyboard':
      return { controllerKeyboard: e.state };
    case 'controller.gamepadClosed':
      padClosedRevision++;
      return s.ui.pad ? { ui: { ...s.ui, pad: false } } : {};
    case 'controller.output':
      return { controllerOutput: { buttons: e.buttons, sticks: e.sticks } };
    case 'app.activity':
      return { activity: e.activity };
    case 'logs.settings':
      return { logSettings: e.settings };
    case 'frame.clear':
      return { frame: null, overlay: {} };
    case 'frame':
      if (s.devices.video.sourceId && e.frame.sourceId !== s.devices.video.sourceId) return {};
      return { frame: e.frame };
    case 'overlay':
      return { overlay: e.overlay };
    case 'log': {
      const logs = appendLog(s.logs, e.entry);
      const warn = e.entry.level === 'warn' || e.entry.level === 'error';
      return { logs, unseenWarn: warn && s.ui.modal !== 'log' ? s.unseenWarn + 1 : s.unseenWarn };
    }
    case 'preflight':
      return { preflight: { ...s.preflight, [e.task === 'starter' ? 'hunt' : e.task]: e.items } };
    case 'run.preparing':
    case 'run.started':
      if (s.task?.runId === e.runId && (taskStopping(s.task) || s.task.status === 'stopped')) {
        // SPEC-LOCK、SPEC-LOOP：取消准备与真实开跑可能交错。只更新失败后应恢复的状态，保持停止中，保留已到的轮次和进度。
        const t = s.task;
        if (e.type !== 'run.started' || t.pendingStop?.resume !== 'preparing') return {};
        return { task: { ...t, pendingStop: { ...t.pendingStop, resume: 'running' }, startedAt: e.startedAt, round: Math.max(1, t.round) } };
      }
      return {
        // SPEC-09: 新任务按本次配置起步，不能带入上一次运行的旧估算。
        delayEstimate: s.task?.runId === e.runId ? s.delayEstimate : null,
        task: {
          // SPEC-09：同一次准备转为运行时保留早到的批量更新，新任务从空缓存开始。
          pendingDelayEstimates: s.task?.runId === e.runId ? s.task.pendingDelayEstimates : undefined,
          runId: e.runId, kind: e.kind, startPoint: e.startPoint, loop: e.loop, startedAt: e.startedAt, status: e.type === 'run.preparing' ? 'preparing' : 'running',
          round: e.type === 'run.preparing' ? 0 : 1, phase: 'idle', phaseLabel: '准备中', timeline: [], history: [],
          resumedAt: Date.now() - e.startedAt > RESUME_GAP_MS ? Date.now() : undefined,
        },
      };
    case 'round.started': {
      const t = s.task;
      if (!t || t.runId !== e.summary.runId) return {};
      const previous = t.summary;
      const archivePrevious = previous && previous.round !== e.summary.round && !roundCleared(t, previous.round);
      const history = archivePrevious ? [...t.history.filter((h) => h.round !== previous.round), previous] : t.history;
      // SPEC-09：新一轮只切掉冻结时已纳入的旧估算，保留冻结之后、摘要之前
      // 已送达的新值。同轮重复摘要不清除；旧版无修订号时维持原行为。
      const newRound = previous?.round !== e.summary.round;
      const { species, delayRevision } = e.summary.frozen;
      const estimate = t.pendingDelayEstimates?.[species] ?? s.delayEstimate;
      const newer = delayRevision !== undefined && estimate?.delayRevision !== undefined && estimate.delayRevision > delayRevision;
      return {
        ...(newRound && { delayEstimate: newer ? estimate : null }),
        task: { ...t, pendingDelayEstimates: undefined, round: e.summary.round, summary: e.summary, timeline: [], locked: undefined, searchSnapshot: undefined, capturedSeed: undefined, searchFrom: undefined, researched: false, progress: undefined, capture: undefined, naming: undefined, tidMatches: undefined, history,
          ...(newRound && { phaseSince: undefined, phaseTimes: undefined, lastPhaseTimes: endPhase(t).lastPhaseTimes }) },
      };
    }
    case 'round.updated': {
      const t = s.task;
      if (!t || t.runId !== e.summary.runId) return {};
      if (t.summary?.round === e.summary.round) return { task: { ...t, summary: e.summary } };
      return { task: { ...t, history: t.history.map((h) => (h.round === e.summary.round ? e.summary : h)) } };
    }
    case 'records.cleared': {
      const recordsRevision = s.recordsRevision + 1;
      const task = s.task;
      if (!task || (e.runId && e.runId !== task.runId) || (e.throughRound === undefined && e.round === undefined)) return { recordsRevision };
      // SPEC-24/SPEC-LOOP：账本只会删除已结束的轮次。清理可能先于停机回执，按实际删除范围卸载行表，保留取名结果和报告。
      const deleted = (round: number) => round === e.round || (e.throughRound !== undefined && round <= e.throughRound);
      return { recordsRevision, task: { ...task,
        ...(e.throughRound !== undefined && { historyClearedThrough: Math.max(e.throughRound, task.historyClearedThrough ?? 0) }),
        ...(e.round === task.round && { historyClearedRound: task.round }),
        ...(task.kind === 'tid' && deleted(task.round) && { tidMatches: undefined }),
        history: task.history.filter((summary) => !deleted(summary.round)),
        timeline: task.timeline.filter((entry) => !deleted(entry.round)),
      } };
    }
    case 'records.added':
      return { recordsAdded: s.recordsAdded + 1 };
    case 'phase': {
      const t = s.task;
      if (!t || t.runId !== e.runId) return {};
      // 仅同眨眼阶段重复刷新 phase 时保留进度；跨阶段切换立即清空，防止旧眨次串位到下一阶段。
      return { task: { ...t, phase: e.phase, phaseLabel: e.label, attempt: e.attempt, of: e.of, ...enterPhase(t, e.phase), capture: e.phase === t.phase && isBlinkPhase(e.phase) ? t.capture : undefined,
        ...(e.phase === 'search' && { searchFrom: t.searchSnapshot?.snapshotId }), ...((e.phase === 'capture' || e.phase === 'reseed') && { capturedSeed: undefined }) } };
    }
    case 'progress': {
      const t = s.task;
      if (!t || t.runId !== e.progress.runId || t.round !== e.progress.round || !acceptsRunProgress(t)) return {};
      const prev = t.progress;
      const waitStartAdv = prev && prev.round === e.progress.round && prev.targetAdv === e.progress.targetAdv ? prev.waitStartAdv : e.progress.currentAdv;
      // SPEC-03/14：保留快照和增量的原始采样时刻与 Adv，收件后用本页单调时间插值。
      return { task: { ...t, progress: { ...e.progress, receivedAt: Date.now(), receivedMonoMs: performance.now(), waitStartAdv } } };
    }
    case 'progress.clear': {
      const t = s.task;
      if (!t || (e.runId !== '*' && t.runId !== e.runId)) return {};
      return { task: { ...t, progress: undefined } };
    }
    case 'timeline': {
      const t = s.task;
      if (!t || t.runId !== e.item.runId || t.round !== e.item.round || roundCleared(t, e.item.round)) return {};
      return { task: { ...t, timeline: [...t.timeline, e.item] } };
    }
    case 'search.snapshot': {
      const t = s.task;
      const snapshot = e.snapshot;
      if (!t || t.runId !== snapshot.runId || t.round !== snapshot.round) return {};
      const changedSnapshot = t.searchSnapshot?.snapshotId !== snapshot.snapshotId;
      return { task: { ...t, searchSnapshot: snapshot, ...(changedSnapshot && { locked: undefined, researched: false }) } };
    }
    case 'target.cleared': {
      const t = s.task;
      if (!t || t.runId !== e.runId || t.round !== e.round) return {};
      // 本轮已写结束时间时，这是停机收尾的清除，只停掉进度。锁定的个体留给停机报告旁的「本轮锁定的目标」和「本次运行」。
      if (t.summary?.endedAt !== undefined) return { task: { ...t, progress: undefined } };
      return { task: { ...t, locked: undefined, researched: false, progress: undefined,
        summary: t.summary && { ...t.summary, lockedAdv: undefined } } };
    }
    case 'target.locked': {
      const t = s.task;
      if (!t || t.runId !== e.runId) return {};
      if (t.round !== e.round || (e.snapshotId && e.snapshotId !== t.searchSnapshot?.snapshotId)) return {};
      return { task: { ...t, locked: e.candidate, researched: e.researched } };
    }
    case 'naming.result': {
      const t = s.task;
      if (!t || t.runId !== e.result.runId || t.round !== e.result.round || t.status === 'stopped') return {};
      return { task: { ...t, naming: e.result } };
    }
    case 'tid.rows': {
      const t = s.task;
      if (!t || t.runId !== e.runId || t.round !== e.round || t.status === 'stopped' || roundCleared(t, e.round)) return {};
      return { task: { ...t, tidMatches: e.matches } };
    }
    case 'run.releasing':
    case 'run.stopping': {
      const t = s.task;
      if (!t || t.runId !== e.runId || t.status === 'stopped') return {};
      // SPEC-LOCK：任一停机回执都会使本地请求失效，此后不再接收倒计时和眨眼进度。
      const releasing = e.type === 'run.releasing' || t.status === 'releasing' || acceptsRunProgress(t);
      return { task: { ...t, status: releasing ? 'releasing' : 'cancelling', pendingStop: undefined, stopRequestedAt: t.stopRequestedAt ?? Date.now() } };
    }
    case 'run.stopped': {
      const t = s.task;
      // SPEC-06: 准备阶段（第 0 轮）可能没有本地任务，设备故障也必须全局显示。
      const fault = e.report.code === 'deviceLost' ? { deviceFault: e.report } : {};
      if (!t || t.runId !== e.report.runId) return fault;
      return { ...fault, task: { ...t, status: 'stopped', pendingStop: undefined, report: e.report, progress: undefined, phase: 'idle', ...endPhase(t), phaseSince: undefined } };
    }
    case 'capture.progress': {
      const capture = { done: e.done, total: e.total, mode: e.mode, test: e.test };
      const t = s.task;
      if (e.runId !== undefined) {
        if (!t || !acceptsRunProgress(t) || e.runId !== t.runId || e.round !== t.round) return {};
        return { task: { ...t, capture } };
      }
      if (s.sample && t && acceptsRunProgress(t) && isBlinkPhase(t.phase)) return { task: { ...t, capture } };
      return { capture, ...(s.capture ? {} : { captureWarning: null }) };
    }
    case 'capture.warning':
      // SPEC-18: 保活失败只告警，继续采样，原文也由后端写入日志。
      return { captureWarning: e };
    case 'capture.lastSuccessfulSeed': {
      // SPEC-15: 自动流程和试测回填共用结果，但不会改动手动走表锚点。
      const t = s.task, { seed0, seed1, source } = e.lastSuccessfulSeed;
      const mine = t && acceptsRunProgress(t) && source === t.kind && (t.phase === 'capture' || t.phase === 'reseed');
      return { lastSuccessfulSeed: e.lastSuccessfulSeed, ...(mine && { task: { ...t, capturedSeed: seed0 + seed1 } }) };
    }
    case 'capture.result': {
      const result = { ...e, at: Date.now() };
      if (e.test) return { captureTestResult: result, capture: null };
      const accepted = e.ok && e.seed0 && e.seed1 && e.mode && e.measuredAt !== undefined
        ? { mode: e.mode, seed0: e.seed0, seed1: e.seed1, adv: e.adv ?? 0, measuredAt: e.measuredAt }
        : null;
      return { captureResult: result, capture: null, ...(accepted ? { acceptedCapture: accepted } : {}) };
    }
    case 'capture.live':
      return { captureLive: e };
    case 'script.state': {
      const flow = frlgRunning({ script: e.state }), was = frlgRunning(s), run = s.frlgRun;
      return {
        script: e.state,
        // 运行事件与启动回执走不同通道，谁先到都可能，还可能一启动就结束。记下跑起来过几次，页面据此分清还没开始和已经结束（R.4）。
        ...(flow && !was && { frlgRuns: s.frlgRuns + 1, frlgError: undefined }),
        // 停下以后的状态分不出是哪种脚本。在它停下的这一刻把出错原因记到火叶名下，之后脚本页的脚本出错不会算到它头上。
        ...(was && !flow && { frlgError: e.state.error }),
        // 后端只在玩家点停止时报「停止中」，结束后靠它区分是自己停的还是脚本停的。
        ...(flow && e.state.status === 'stopping' && run && !run.stopped && { frlgRun: { ...run, stopped: true } }),
      };
    }
    case 'script.recorded':
      return { recorded: [...s.recorded, ...e.lines], recordedSeq: s.recordedSeq + 1 };
    case 'static.progress': {
      const prev = s.staticProgress[e.jobId];
      // R.4：同一作业进入终态后忽略迟到的进行中进度，进行中也不允许已推算帧数倒退。
      if (prev?.done && !e.done) return {};
      if (prev && !prev.done && !e.done && e.scanned < prev.scanned) return {};
      return { staticProgress: { ...s.staticProgress, [e.jobId]: e } };
    }
    case 'swsh.search.progress': {
      const prev = s.swsh.progress[e.jobId];
      // R.4：终态之后的进度、往回退的进度都是迟到的。
      if (prev && (prev.done || (!e.done && e.scanned < prev.scanned))) return {};
      return { swsh: { ...s.swsh, progress: { ...s.swsh.progress, [e.jobId]: e } } };
    }
    case 'delay.estimate': {
      // SPEC-08/09: 另一窗口更新不同样本桶时，保留当前轮已经收到的下轮估算。旧事件沿用任务模式。
      const task = s.task;
      if (!task || task.kind === 'tid') return {};
      const starter = task.kind === 'starter';
      const species = task.summary?.frozen.species;
      if ((e.starter ?? starter) !== starter || (species != null && e.species !== species)) return {};
      // SPEC-09：同一提交修订内仍允许接收新的描述，旧修订不能在冻结或新估算后倒灌。
      const frozen = task.summary?.frozen.delayRevision;
      const previous = task.pendingDelayEstimates?.[e.species] ?? s.delayEstimate;
      const seen = previous?.species === e.species && previous.starter === starter ? previous.delayRevision : undefined;
      if (e.delayRevision !== undefined &&
          ((frozen !== undefined && e.delayRevision <= frozen) || (seen !== undefined && e.delayRevision < seen))) return {};
      const estimate = { species: e.species, starter, nextEstimate: e.nextEstimate, reason: e.reason, delayRevision: e.delayRevision };
      // SPEC-09：首轮摘要前无法判断当前物种，另一物种的广播不能挤掉它的更新。
      if (!task.summary) return { task: { ...task, pendingDelayEstimates: { ...task.pendingDelayEstimates, [e.species]: estimate } } };
      return { delayEstimate: estimate };
    }
    case 'app.updateAvailable':
      return { update: { result: e.result, announce: e.announce } };
    case 'notice':
      setTimeout(() => toast(e.text, e.tone));
      return {};
  }
  return {};
}

/** SPEC-15: 窗口挂载时补齐已保存的 Seed 与实时锚点；快照不能盖过请求期间的新事件。 */
export async function refreshCaptureState(active: () => boolean) {
  const before = getState();
  const { accepted, lastSuccessfulSeed } = await api().request('capture.state', {});
  if (!active()) return;
  setState((s) => ({
    ...(accepted && s.acceptedCapture === before.acceptedCapture ? { acceptedCapture: accepted } : {}),
    ...(lastSuccessfulSeed && s.lastSuccessfulSeed === before.lastSuccessfulSeed ? { lastSuccessfulSeed } : {}),
  }));
}

/** 手动检查的结果同步到入口标记：有新版时换成新结果，确认没有新版时撤下，查不到时保留原标记。 */
export function recordUpdateCheck(result: UpdateCheck) {
  if (result.hasUpdate) setState(() => ({ update: { result, announce: false } }));
  else if (!result.error) setState(() => ({ update: null }));
}

export function connectBackend(b: Backend, { mainTauriWindow = false } = {}) {
  const switched = backend !== b;
  // R.4：先更新全局后端引用再通知订阅者，避免 disconnect() 后立刻 connectBackend(B) 时同步订阅者读到空后端。
  backend = b;
  tauriPadBackend = mainTauriWindow ? b : null;
  if (switched) {
    // SPEC-9C：同一宿主重连可以重新核对草稿；切换样例或换宿主不能把旧窗口的编辑带入另一份配置。
    // SPEC-32：存档和测种配置都属于后端。换宿主或样例后重新读取，旧后端迟到的结果不再写入。
    seedConfigRequest = null;
    savesRequest = null;
    savesSaveSeq++;
    frlgSavesRequest = null;
    frlgSavesSaveSeq++;
    frlgSoundSeq++;
    swshRequest = null;
    swshSaveSeq++;
    // R.1/R.4：切换后端时即使新后端尚未发出 sync.reset（如 Tauri 首帧快照），也须递增会话代次并清空旧日志、火叶与定点读模型，
    // 防止旧连接日志/进度残留或让旧后端在途回执写入新连接。
    setState((s) => ({
      ...(s.huntDraft || Object.keys(s.seedDrafts).length ? { huntDraft: null, seedDrafts: {} } : {}),
      ...(s.saves || s.savesError || s.savesBusy ? { saves: null, savesError: '', savesBusy: false } : {}),
      ...(s.frlgSaves || s.frlgSavesError || s.frlgSavesBusy ? { frlgSaves: null, frlgSound: null, frlgSavesError: '', frlgSavesBusy: false } : {}),
      session: s.session + 1,
      logs: [],
      unseenWarn: 0,
      frlgSession: s.frlgSession + 1,
      frlgDraft: null,
      frlgStarting: false,
      frlgRun: null,
      frlgRuns: 0,
      frlgError: undefined,
      frlgProgress: null,
      staticProgress: {},
      staticBinding: null,
      swsh: EMPTY_SWSH,
    }));
  }
  const stopBackend = b.subscribe((e) => {
    // R.4：已被新连接替换的旧后端若仍在推事件，直接丢弃，避免污染当前连接的作业进度与状态。
    if (backend !== b) return;
    // SPEC-15/18：终态或会话重建让旧启动回执失效。若进度先抵达，立即兑现编辑器卸载时的取消请求。
    if (e.type === 'sync.reset' || (e.type === 'capture.result' && e.test)) seedTest = null;
    setState((s) => reduce(s, e));
    if (e.type === 'capture.progress' && e.test && seedTest?.cancelled) stopSeedTest();
  });
  return () => {
    stopBackend();
    if (eyeSnapshot?.backend === b) releaseEyeSnapshot(eyeSnapshot.seq);
    // 断开后清除全局后端引用并推进会话代次，清理火叶与定点缓存，避免旧连接在途回调或重连窗口回退旧会话（R.1/R.4）。
    if (backend === b) {
      backend = null;
      seedTest = null;
      setState((s) => ({ session: s.session + 1, frlgProgress: null, staticProgress: {}, staticBinding: null, swsh: { ...s.swsh, binding: null, progress: {}, savesBusy: false } }));
    }
    if (tauriPadBackend === b) {
      tauriPadBackend = null;
      padClosedRevision++;
    }
  };
}

// ───────────────────────── 派生 ─────────────────────────
/** 只插值剩余毫秒，不推算 Adv。可显式传入当前 epoch 毫秒；无进度时返回 NaN。 */
export function etaNow(p: TaskView['progress'], now?: number) {
  if (!p) return NaN;
  // SPEC-03/14、对接契约 §3：先扣除采样到收件的耗时。调钟导致采样在未来时不能加长等待。
  const age = Math.max(0, p.receivedAt - p.at);
  // 收件后调系统时间不影响本次倒数。显式时间和旧视图沿用 epoch 毫秒。
  const elapsed = now === undefined && p.receivedMonoMs !== undefined
    ? performance.now() - p.receivedMonoMs : (now ?? Date.now()) - p.receivedAt;
  return Math.max(0, p.etaMs - age - Math.max(0, elapsed));
}

/** 距目标 Adv 的剩余毫秒，按 etaNow 的同一套收件时刻插值；后端未给出时返回 NaN。 */
export function targetEtaNow(p: TaskView['progress'], now?: number) {
  if (p?.targetEtaMs === undefined) return NaN;
  return etaNow({ ...p, etaMs: p.targetEtaMs }, now);
}

/**
 * 过了触发帧后撞闪脚本独占流程，后端不再采样。按最后一份进度在采样帧与目标 Adv 之间
 * 随剩余时间线性推算当前 Adv，结果落在 [采样帧, 目标] 内且随时间不减；缺 targetEtaMs 时原样返回采样帧。
 */
export function projectedAdv(p: NonNullable<TaskView['progress']>, now?: number) {
  const span = p.targetAdv - p.currentAdv;
  if (p.targetEtaMs === undefined || span <= 0) return p.currentAdv;
  if (!(p.targetEtaMs > 0)) return p.targetAdv;
  const left = Math.min(1, targetEtaNow(p, now) / p.targetEtaMs);
  return p.targetAdv - Math.ceil(span * left);
}

/** 定点已过触发帧、撞闪脚本或判闪在跑，且后端给出了距目标的预计时间。 */
export function pastTrigger(task: Pick<TaskView, 'phase' | 'progress'>) {
  return (task.phase === 'shiny' || task.phase === 'ocr') && task.progress?.targetEtaMs !== undefined;
}

/** 属于眨眼观测的自动流程阶段：捕获 Seed、校正推进和补救重测均会推送 capture.progress。 */
export function isBlinkPhase(phase?: Phase): boolean {
  return phase === 'capture' || phase === 'correction' || phase === 'reseed';
}

export function missingRequired(items: PreflightItem[]) {
  return items.filter((i) => i.required && i.status === 'missing');
}

// ───────────────────────── 眼睛按钮的 ROI 预览 ─────────────────────────

/** 选择器挂载或改选时登记当前页面的 Seed 配置。 */
export function setEyeSeed(scope: string, id: string) {
  if (state.eyeSeed?.scope === scope && state.eyeSeed.id === id) return;
  setState(() => ({ eyeSeed: { scope, id } }));
}

/** 选择器卸载时撤销登记；已被其他选择器接管时保持不变。 */
export function clearEyeSeed(scope: string) {
  if (state.eyeSeed?.scope === scope) setState(() => ({ eyeSeed: null }));
}

/**
 * 眼睛按钮在空闲时要预览的配置。返回 null 表示不由眼睛按钮发起预览：
 * 编辑卡（含临时隐藏）和框选画布自己管理预览，且切换配置会清掉它们的模板草稿；
 * 自动任务运行时由采集阶段推送实时匹配，其他阶段不额外占用识别计算。
 * 预览只用已保存的 ROI、阈值和模板，与正式采集一致（SPEC-15）。
 */
export function eyePreviewTarget(s: Pick<AppState, 'ui' | 'connected' | 'devices' | 'seedEdit' | 'framing' | 'task' | 'eyeSeed' | 'seedConfigs'>): { configId: string; roi: Rect; threshold: number } | null {
  if (s.ui.game !== 'bdsp') return null;
  if (!(s.ui.eyeInfo || s.ui.eyeShow) || !s.connected || s.devices.video.status !== 'connected') return null;
  if (s.seedEdit || s.framing || s.task?.status === 'running' || !s.eyeSeed) return null;
  const cfg = s.seedConfigs.find((c) => c.id === s.eyeSeed!.id);
  return cfg ? { configId: cfg.id, roi: cfg.roi, threshold: cfg.threshold } : null;
}

/**
 * 在监看画面可见时按 eyePreviewTarget 请求或撤下 ROI 预览。目标变化先撤旧再发新；
 * 撤下时若编辑卡或画布已接管预览则不发清除，避免抹掉它们刚发出的草稿预览。
 */
let eyePreviews = 0;
export function useEyePreview(enabled: boolean) {
  const key = useStore((s) => {
    const target = enabled ? eyePreviewTarget(s) : null;
    return target ? JSON.stringify(target) : '';
  });
  useEffect(() => {
    if (!key) return;
    const from = backend;
    // 监看画面和 TID 页可能同时在用同一份预览：先来的发起，最后走的撤下。
    if (!eyePreviews++) from?.request('config.previewRoi', JSON.parse(key)).catch((error: unknown) => toast(`眼睛识别预览失败：${errorText(error)}`, 'error'));
    return () => {
      if (--eyePreviews || backend !== from || state.seedEdit || state.framing) return;
      from?.request('config.previewRoi', { clear: true, keepDrafts: true }).catch(() => {});
    };
  }, [key]);
}
