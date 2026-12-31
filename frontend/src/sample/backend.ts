/**
 * 样例后端：实现 Backend 接口，用本地样例数据与事件回放驱动前端。
 * 只用于开发与验收；所有数据带「样例数据」标记，不代表真实计算结果。
 */
import type {
  UpdateCheck, ActivitySnapshot, AppliedStaticProfile, SearchSnapshot, AcceptedCapture, LastSuccessfulSeed, CaptureMode, HuntDelayUpdate, Backend, BackendEvent, Candidate, Commands, Devices, HuntConfig, HuntDelay, HuntScriptSlot, LogEntry, LogSource, Level, OcrRegion,
  Phase, PreflightItem, Progress, RoundSummary, ScriptRunState, SeedConfig, StaticRow, StopReport, TidConfig,
  TidRow, TimelineItem, StartPoint, TaskKind, NamingResult, Rect, SeedPreview, TemplateDraft, ImageLabel, FrlgSettings,
  FrlgPlanRequest, FrlgSaves, FullAutoConfig, FullAutoMode,
} from '../contract/types';
import { autoReverse, BASE_STATS, isAuto, isParkSpecies, isStarter, spName, speciesById } from '../data/game';
import { SCRIPT_FILES, scriptText } from './scripts';
import { sampleIvs, samplePool, sampleStatic, sampleTidRows, Xorshift128 } from './rng';
import { frlgSavesError, normalizeFrlgSaves } from '../lib/frlg-saves';
import { SAMPLE_FRLG_RUNS, SAMPLE_JAPANESE_ONLY, SAMPLE_FRLG_SETTINGS, SAMPLE_SOUND_DEVICES, sampleNeeds, sampleSoundLevel, sampleFrlgOptions, sampleFrlgPlan, sampleFrlgRun, type FrlgBeat } from './frlg';

import { SampleMatcher, type Template } from './match';
import { copyText, downloadText, tid6 } from '../lib/format';
import { migrateTarget } from '../lib/target';
import { applyHuntDelayUpdates, DEFAULT_HUNT_MAX_WAIT, huntDelay, huntShinyThreshold, normalizeHuntConfig } from '../lib/hunt';
import { DEFAULT_SAVES, normalizeSaves, savesError, versionConflict } from '../lib/saves';
import { labelProblems, methodInfo, OCR_METHOD } from '../lib/labels';
import { validSeedTimeDelay } from '../lib/seedConfig';

// SPEC-08: 固定策略直接回显输入，动态策略只显示夹具或已有响应，不在浏览器估算。
const displayDelay = (delay: HuntDelay): HuntDelay => ({ ...delay, nextEstimate: delay.strategy === 'fixed' ? delay.base : delay.nextEstimate });

function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

/** 与网关的 `preflight_wire` 同构：已就绪的项目只写「已就绪」，未就绪的才带原因和补齐入口，当前取值由页面自行补上。 */
function check(item: Pick<PreflightItem, 'id' | 'group' | 'label'> & { required?: boolean; ok: boolean; why: string; fix?: PreflightItem['fix'] }): PreflightItem {
  const { ok, why, fix, required = true, ...rest } = item;
  return { ...rest, required, status: ok ? 'ok' : required ? 'missing' : 'warn', why: ok ? '已就绪' : why, ...(!ok && fix ? { fix } : {}) };
}
// SPEC-05/09/31：选择器从脚本目录回显参数，样例预检只展示槽位选择。声明和执行条件由桌面端检查。
const scriptSelection = (id: HuntScriptSlot | 'tidSeed' | 'tidNaming', label: string, path?: string | null, required = false) =>
  check({ id, group: 'script', label, required, ok: !!path, why: id === 'shiny' ? '撞闪脚本未选定或无法编译' : '脚本未选定或无法编译', fix: { kind: 'pickScript', slot: id } });

const AUTO_EYE = '尚无眼睛模板，测种前将自动放大画面寻找眼睛';

/** 阶段说明与网关逐字一致，运行页直接拿它作标题；没有列出的沿用前端的名称。 */
const STAGE_TEXT: Partial<Record<Phase, string>> = {
  capture: '记录 40 次眨眼', reseed: '补救重测 Seed', advance: '运行过帧脚本', transition: '运行过场脚本', correction: '校正当前帧', shiny: '运行撞闪脚本',
  ocr: '识别对话，判断是否出闪', reverse: '运行反查脚本', escape: '运行逃跑脚本，继续本轮搜索', naming: '运行取名脚本',
};
const TID_STAGE_TEXT: Partial<Record<Phase, string>> = { capture: '记录 64 次眨眼', search: '搜索目标号码' };

type Listener = (e: BackendEvent) => void;

/** 回放时第 `done` 次眨眼之后等多久：开头慢，中间快，末几次又慢下来，看得清最后几颗珠子。 */
export const blinkWait = (done: number, total: number) => (done === 0 ? 1_100 : done >= total ? 700 : total <= 20 ? 900 : done < 5 ? 600 : done < total * 0.3 ? 320 : done < total - 4 ? 9_000 / total : 560);
export type SceneId = 'autoSetup' | 'autoTid' | 'autoStarter' | 'autoHit' | 'autoMiss' | 'autoError' | 'autoPark' | 'autoParkHit' | 'setup' | 'capture' | 'waiting' | 'shiny' | 'ocr' | 'guard' | 'starter' | 'starterUnknown' | 'tid' | 'tidDone' | 'fresh';

const PREVIEW_PREFERENCES_KEY = 'auto-poke-rng.sample.preview';
const UPDATE_SETTINGS_KEY = 'auto-poke-rng.sample.update';
const SAMPLE_WORKSPACE_PREFERENCES_KEY = 'auto-poke-rng.sample.workspace';

function sampleWorkspacePreferences(): Commands['prefs.get']['res'] {
  try {
    const saved = JSON.parse(globalThis.localStorage?.getItem(SAMPLE_WORKSPACE_PREFERENCES_KEY) ?? '{}');
    return { previewAlwaysOnTop: false, previewShowRegions: true, zoomFactor: null, monitorCollapsed: false, monitorWidth: typeof saved?.monitorWidth === 'number' ? saved.monitorWidth : null };
  } catch {
    return { previewAlwaysOnTop: false, previewShowRegions: true, zoomFactor: null, monitorCollapsed: false, monitorWidth: null };
  }
}

function samplePreviewPreferences(): Commands['preview.prefs.get']['res'] {
  try {
    const saved = JSON.parse(globalThis.localStorage?.getItem(PREVIEW_PREFERENCES_KEY) ?? '{}');
    return { alwaysOnTop: saved?.alwaysOnTop === true, showOverlay: saved?.showOverlay !== false };
  } catch {
    return { alwaysOnTop: false, showOverlay: true };
  }
}

/** 自动检查开关存在浏览器本地，刷新页面相当于重新启动。没有保存过时默认打开。 */
function sampleUpdateSettings(): Commands['app.getUpdateSettings']['res'] {
  try {
    return { autoCheck: JSON.parse(globalThis.localStorage?.getItem(UPDATE_SETTINGS_KEY) ?? '{}')?.autoCheck !== false };
  } catch {
    return { autoCheck: true };
  }
}

/** 样例的检查结果，手动和自动检查共用。写死在本地，不访问外网。 */
const SAMPLE_UPDATE: UpdateCheck = { latest: '0.0.2', current: '0.0.1-ui-preview', hasUpdate: true, site: 'github', notes: '· 修复 TID 等待阶段倒计时偶发的跳变\n· 轮次记录可按停机原因筛选' };

const SAMPLE_DIALOG = '野生的阿尔宙斯出现了！';
export const SAMPLE_FRAME = { url: './sample/frame-cave.jpg', sourceWidth: 1920, sourceHeight: 1080 };
/** 样例帧中眼睛模板所在位置（源像素） */
const EYE_TEMPLATE: Rect = { x: 884, y: 426, w: 156, h: 63 };

import { PHASE_LABEL } from '../lib/phase';

/** 单调递增序号，保证同毫秒内连续或跨实例创建的样例任务、ID 表与定点查询编号严格唯一。 */
let ridSeq = 0;
const rid = () => `R${Date.now().toString(36).slice(-5).toUpperCase()}_${(++ridSeq).toString(36).toUpperCase()}`;

export class SampleBackend implements Backend {
  private disposed = false;
  /** 制作视频（`?mode=record`）：不写开场日志，也不列样例说明，画面与玩家的软件一致。 */
  filming = false;
  private listeners = new Set<Listener>();
  private logId = 1;
  private tlId = 1;
  private logs: LogEntry[] = [];
  private timeline: TimelineItem[] = [];
  private rounds: RoundSummary[] = [];
  candidates = new Map<string, Candidate[]>(); // key `${runId}:${round}`
  private timers = new Set<number>();

  devices: Devices = {
    video: { status: 'connected', sourceId: 'sample-0', device: 'USB3.0 HD Video Capture', api: 'mf', sourceWidth: 1920, sourceHeight: 1080, fps: 30 },
    easycon: { status: 'connected', port: 'COM3', busyBy: null },
    ports: ['COM3', 'COM5'],
    cameras: ['USB3.0 HD Video Capture', 'OBS Virtual Camera'],
  };

  seedConfigs: SeedConfig[] = [
    {
      id: 'config_cave.json', kind: 'normal', roi: { x: 840, y: 392, w: 250, h: 128 }, threshold: 0.8, hasTemplate: true,
      npc: 0, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 }, onePkNpc: false,
      usedBy: ['定点乱数', '手动测种'],
    },
    {
      id: 'config_bebe.json', kind: 'normal', roi: { x: 860, y: 400, w: 210, h: 110 }, threshold: 0.75, hasTemplate: true,
      npc: 1, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 }, onePkNpc: false, usedBy: [],
    },
    {
      id: 'config_munchlax.json', kind: 'tid', roi: { x: 840, y: 392, w: 250, h: 128 }, threshold: 0.8, hasTemplate: true,
      npc: 0, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 }, onePkNpc: false, usedBy: ['TID 乱数'],
    },
    {
      id: 'config_transition.json', kind: 'transition', roi: { x: 840, y: 392, w: 250, h: 128 }, threshold: 0.8, hasTemplate: true,
      npc: 1, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 1 }, onePkNpc: false, usedBy: ['定点乱数（过场后）'],
    },
    {
      id: 'config_starter.json', kind: 'starter', roi: { x: 846, y: 398, w: 236, h: 118 }, threshold: 0.78, hasTemplate: true,
      npc: 1, advanced: { timeDelay: 0, advanceDelay: 41, advanceDelay2: 48, timelineNpc: -1, pokemonNpc: 2 }, onePkNpc: false,
      locked: ['npc', 'advanced', 'onePkNpc'],
      lockedReason: '御三家的 NPC 数与流程时序均已固定，请自行截取眼睛模板，并设定眼睛范围与匹配阈值。',
      usedBy: ['御三家全自动'],
    },
  ];
  /** 每份配置已保存的模板；草稿模板单独存放，保存配置时才写入 */
  private templates = new Map<string, Template>();
  private drafts = new Map<string, Template>();
  private draftSeq = 1;

  hunt: HuntConfig = {
    target: { species: 493, groups: [{ shiny: 'either', natures: ['胆小'] }, { shiny: 'square', natures: ['内敛'] }] },
    seedConfigId: 'config_cave.json',
    transitionConfigId: 'config_transition.json',
    range: 1_000_000,
    maxWait: DEFAULT_HUNT_MAX_WAIT,
    start: 'script',
    loop: { kind: 'infinite' },
    delay: { strategy: 'fixed', base: 100, nextEstimate: 100, window: 5 },
    scripts: { seed: 'BDSP测种.txt', advance: 'bdsp过帧.txt', shiny: null, reverse: '捕捉反查脚本.txt' },
    starterAuto: false,
    autoRecordOnShiny: true,
    wakeBeforeCapture: true,
    starterShinyThresholdSec: 5,
    syncMode: 'off',
    shinyThresholdSec: 4,
    escapeContinue: false,
    correction: { maxAdv: 900_000, attempts: 2, onFail: 'nextRound', reseedAttempts: 1 },
    transitionReserve: 500_000,
  };

  tid: TidConfig = {
    targets: [123, 777777, 202612],
    seedConfigId: 'config_munchlax.json',
    range: 30_000,
    delay: 118,
    start: 'script',
    loop: { kind: 'infinite' },
    scripts: { seed: 'id测种.txt', naming: '取名.txt' },
    wakeBeforeCapture: true,
  };

  /** SPEC-39：全自动自己的设置，与上面两页互不读写。 */
  auto: FullAutoConfig = {
    mode: 'both', start: 'script', targets: [123456], trainer: { look: 2, name: '小雨', pinyin: 'xiao yu' }, tidRange: 300, tidDelay: 118, tidLoop: { kind: 'infinite' },
    starter: { species: 387, groups: [{ shiny: 'either' }] }, starterRange: 100_000, starterDelay: 24, starterLoop: { kind: 'infinite' },
    park: { target: { species: 249, groups: [{ shiny: 'either' }] }, range: 100_000, delays: {}, loop: { kind: 'infinite' } },
  };

  ocrRegions: OcrRegion[] = [
    { id: 'nature', label: '性格', group: 'pokemon', rect: { x: 1320, y: 168, w: 260, h: 56 }, isDefault: true },
    { id: 'characteristic', label: '个性', group: 'pokemon', rect: { x: 1180, y: 812, w: 560, h: 60 }, isDefault: true },
    { id: 'hp', label: 'HP', group: 'pokemon', rect: { x: 1500, y: 300, w: 180, h: 50 }, isDefault: true },
    { id: 'atk', label: '攻击', group: 'pokemon', rect: { x: 1500, y: 370, w: 180, h: 50 }, isDefault: true },
    { id: 'def', label: '防御', group: 'pokemon', rect: { x: 1500, y: 440, w: 180, h: 50 }, isDefault: true },
    { id: 'spa', label: '特攻', group: 'pokemon', rect: { x: 1500, y: 510, w: 180, h: 50 }, isDefault: true },
    { id: 'spd', label: '特防', group: 'pokemon', rect: { x: 1500, y: 580, w: 180, h: 50 }, isDefault: true },
    { id: 'spe', label: '速度', group: 'pokemon', rect: { x: 1500, y: 650, w: 180, h: 50 }, isDefault: true },
    { id: 'shinyDialog', label: '判闪对话', group: 'shiny', rect: { x: 6, y: 895, w: 1914, h: 175 }, isDefault: true },
    { id: 'starterBattle', label: '御三家战斗按钮', group: 'shiny', rect: { x: 1560, y: 700, w: 320, h: 320 }, isDefault: true },
  ];

  private defaultOcrRegions = structuredClone(this.ocrRegions);
  private matcher = new SampleMatcher(SAMPLE_FRAME.url, SAMPLE_FRAME.sourceWidth, SAMPLE_FRAME.sourceHeight);
  private preview: { configId: string; roi: Rect; threshold: number; templateDraftId?: string } | null = null;
  private liveAdv = 0;
  private preparing?: string;
  /** 导演（`director.ts`）接管启动时由它发事件，返回真表示已经接手。 */
  directed?: (kind: TaskKind, runId: string) => boolean;
  run: null | {
    runId: string; kind: TaskKind; round: number; phase: Phase; startPoint: StartPoint; summary: RoundSummary;
    progress?: Progress; stopping?: boolean;
  } = null;
  private script: ScriptRunState = { status: 'idle', recording: 'off' };
  private scriptLines: string[] = [];
  private savedScripts = new Map<string, string>();
  private sourceSequence = 0;
  private snapshot?: Commands['devices.captureSnapshot']['res'];
  private lastStopReport: StopReport | null = null;
  private systemNotify = { enabled: false };
  private qqNotify: Commands['notify.getQqSettings']['res'] = {
    appId: '', hasSecret: false, rememberSecret: false, enabled: false, userBound: false, groupBound: false, groupOpenidCount: 0,
    userEnabled: false, groupEnabled: false, onCompleted: true, onFailed: true, onStopped: false, attachImage: false,
  };
  private qqBinding: Commands['notify.getQqBinding']['res'] = { ok: true, status: 'idle', remainingSeconds: 0, generation: 0 };
  private preferences: Commands['prefs.get']['res'] = sampleWorkspacePreferences();
  private previewPreferences = samplePreviewPreferences();
  private keyboard: Commands['controller.getKeyboard']['res'] = { enabled: false, available: true };
  private accepted: AcceptedCapture | undefined;
  private lastSuccessfulSeed: LastSuccessfulSeed | undefined;
  private manualRunning: { id: number; mode: CaptureMode; test: boolean } | null = null;
  private manualLive = false;
  private logSettings = { autoSave: true, logDirectory: '样例日志目录' };
  private updateSettings = sampleUpdateSettings();
  /** 本次启动还欠一次自动检查，取启动时的开关。与桌面宿主一致，运行中改开关不影响本次启动。 */
  private startupCheckDue = this.updateSettings.autoCheck;
  private presets: Commands['static.presets']['res'] = [];
  saves: Commands['saves.get']['res'] = structuredClone(DEFAULT_SAVES) as Commands['saves.get']['res'];
  private independentTables = new Map<string, { rows: TidRow[]; targets: Set<number> }>();
  // SPEC-09/LOOP：样例也要区分轮次记录与反查样本的生命周期，不能按时间戳跨模式划除。
  /** 轮号与真实后端相同，按物种和模式各自从 1 起递增；`at` 为记录时刻，毫秒。 */
  private delaySamples: { species: number; starter: boolean; round: number; at?: number; value: number; excluded?: boolean }[] = [];
  /** 样例搜图标签：第一份框的是样例画面里的图案，其余名称与坐标取自仓库 script/ImgLabel，模板都从样例画面同位置裁出 */
  private labels: ImageLabel[] = [
    ['白色帽子', [800, 236, 350, 190], [868, 266, 208, 118], []],
    ['上吧嘴', [149, 893, 372, 78], [163, 901, 58, 61], ['红圣菇.txt', '美梦神.txt']],
    ['喷雾消失了', [416, 893, 288, 69], [433, 901, 58, 52], []],
    ['宝可表', [1850, 170, 60, 150], [1864, 199, 31, 76], ['红圣菇.txt', '美梦神.txt']],
    ['站在艾姆利多面前', [872, 305, 177, 105], [922, 334, 82, 55], []],
    ['艾姆利多出现了', [146, 890, 441, 84], [163, 898, 58, 61], []],
    ['艾姆利多在202路', [1478, 218, 75, 69], [1501, 241, 25, 25], []],
    ['艾姆利多在水域', [1454, 194, 66, 78], [1471, 220, 25, 28], []],
  ].map(([name, range, target, usedBy]) => {
    const rect = (v: unknown) => { const [x, y, w, h] = v as number[]; return { x, y, w, h }; };
    return { name: name as string, method: 1, range: rect(range), target: rect(target), matchDegree: 101, usedBy: usedBy as string[] };
  });
  private labelTemplates = new Map<string, Template>();
  private staticJobs = new Map<string, { rows: StaticRow[]; appliedProfile: AppliedStaticProfile; scanned: number; range: number; done: boolean; cancelled?: boolean }>();
  /** 定点数据分段扫描的独立定时器表，按 jobId 纳管并在 dispose 或 static.cancel 时清理，不与运行定时器混清（R.4）。 */
  private staticTimers = new Map<string, ReturnType<typeof setTimeout>>();

  constructor() {
    this.matcher.ready.then(() => {
      if (this.disposed) return;
      // 样例：内置配置的模板都取自样例帧中的同一只眼睛（御三家略有不同）
      for (const c of this.seedConfigs) {
        if (!c.hasTemplate) continue;
        const r = c.kind === 'starter' ? { ...EYE_TEMPLATE, x: EYE_TEMPLATE.x + 4, y: EYE_TEMPLATE.y + 2, w: 148, h: 60 } : EYE_TEMPLATE;
        const t = this.matcher.makeTemplate(r);
        if (t) this.attachTemplate(c, t);
      }
      for (const label of this.labels) {
        const t = this.matcher.makeTemplate(label.target);
        if (t) this.attachLabelTemplate(label, t);
      }
      this.pushOverlay();
    });
  }
  /** 中文注释：窗口卸载时释放样例订阅、运行定时器、定点扫描定时器和录制定时器，避免 StrictMode 重挂载串入旧场景。 */
  dispose() {
    this.disposed = true;
    this.snapshot = undefined;
    this.clearRunTimers();
    this.clearStaticTimers();
    clearInterval(this.recordTimer);
    this.recordTimer = 0;
    this.listeners.clear();
    this.preparing = undefined;
    this.run = null;
  }
  private clearStaticTimers() {
    for (const timer of this.staticTimers.values()) globalThis.clearTimeout(timer);
    this.staticTimers.clear();
  }
  private attachLabelTemplate(label: ImageLabel, t: Template) {
    this.labelTemplates.set(label.name, t);
    label.templateUrl = t.url;
    label.templateSize = { w: t.rect.w, h: t.rect.h };
  }
  private attachTemplate(c: SeedConfig, t: Template) {
    this.templates.set(c.id, t);
    c.hasTemplate = true;
    c.templateUrl = t.url;
    c.templateSize = { w: t.rect.w, h: t.rect.h };
  }
  /** 实时画面使用的配置：运行中的任务优先，其次是定点任务当前选择 */
  private activeConfigId() {
    if (this.run?.kind === 'tid') return this.tid.seedConfigId;
    if (this.run?.kind === 'starter' || (this.hunt.starterAuto && isStarter(this.hunt.target.species))) return 'config_starter.json';
    return this.hunt.seedConfigId;
  }

  // ───────────── 基础设施 ─────────────
  subscribe(l: Listener) {
    // 中文注释：已卸载的样例实例禁止重新接收订阅，避免 StrictMode 旧实例被异步回调重新激活。
    if (this.disposed) return () => {};
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  }
  emit(e: BackendEvent) {
    // 卸载后的异步样例请求不得再向旧窗口发布事件，避免 StrictMode 重挂载串入旧实例。
    if (this.disposed) return;
    if (e.type === 'run.stopped') this.lastStopReport = e.report;
    for (const l of this.listeners) l(e);
  }

  private setKeyboard(enabled: boolean) {
    if (this.keyboard.enabled !== enabled) {
      this.keyboard = { ...this.keyboard, enabled };
      this.emit({ type: 'controller.keyboard', state: this.keyboard });
    }
    return { ...this.keyboard };
  }

  private announceActivity(runId?: string, preparing = false) {
    const activity: ActivitySnapshot = { busy: Boolean(runId), mode: 'normal', blockers: runId ? [{
      id: runId, kind: preparing ? 'prepare' : 'run', label: preparing ? '正在准备任务' : '正在运行任务',
      stage: preparing ? 'preparing' : 'running', cancellable: true,
    }] : [] };
    this.emit({ type: 'app.activity', activity });
  }

  private prepareRun(runId: string, kind: TaskKind, config: Pick<HuntConfig | TidConfig, 'start' | 'loop'>, run: () => void, fullAuto?: FullAutoMode) {
    if (this.preparing || this.run) throw new Error('已有任务正在运行，请停止后重试。');
    this.preparing = runId;
    // SPEC-LOCK/29：任务接管时结束手动录制，不把自动脚本或静态回放的按键写入玩家脚本。
    if (this.script.recording !== 'off') this.record('stop');
    this.setKeyboard(false);
    this.announceActivity(runId, true);
    this.emit({ type: 'run.preparing', runId, kind, startPoint: config.start, loop: config.loop, startedAt: Date.now(), ...(fullAuto && { fullAuto }) });
    this.after(350, () => {
      if (this.preparing !== runId) return;
      this.preparing = undefined;
      this.announceActivity(runId);
      run();
    });
  }

  private recordSnapshots(runId: string, round: number): SearchSnapshot[] {
    const summary = this.rounds.find((item) => item.runId === runId && item.round === round);
    const rows = this.candidates.get(`${runId}:${round}`);
    if (!summary || !rows) return [];
    const lockedRowId = rows.find((row) => row.tags?.includes('locked'))?.id;
    // SPEC-19：锁帧时的统计不含随后追加的反查证据，分页则保留两种来源。
    const rawCount = rows.filter((row) => row.source !== 'reverse').length;
    return [{ snapshotId: `${runId}:${round}:sample`, runId, round, searchId: 'sample', seedEpoch: 1,
      kind: 'initial', seed: { seed0: summary.seed0, seed1: summary.seed1 }, createdAt: summary.startedAt,
      status: 'completed', rawCount, reachableCount: rawCount, lockedRowId }];
  }
  private after(ms: number, fn: () => void) {
    // StrictMode 卸载后仍可能收到已排队的设备请求，旧实例不能重新启动计时。
    if (this.disposed) return 0;
    const id = globalThis.setTimeout(() => {
      this.timers.delete(id);
      fn();
    }, ms);
    this.timers.add(id);
    return id;
  }
  private clearRunTimers() {
    for (const timer of this.timers) globalThis.clearTimeout(timer);
    this.timers.clear();
  }
  log(source: LogSource, text: string, level: Level = 'info', ts = Date.now()) {
    const entry: LogEntry = { id: this.logId++, ts, level, source, text };
    if (this.run) {
      entry.runId = this.run.runId;
      entry.round = this.run.round;
    }
    this.logs.push(entry);
    if (this.logs.length > 10000) this.logs.shift();
    this.emit({ type: 'log', entry });
    return entry;
  }
  private tl(kind: TimelineItem['kind'], text: string, data?: TimelineItem['data'], ts = Date.now()) {
    if (!this.run) return;
    const item: TimelineItem = { id: this.tlId++, ts, runId: this.run.runId, round: this.run.round, phase: this.run.phase, kind, text, data };
    this.timeline.push(item);
    this.emit({ type: 'timeline', item });
  }

  /** 首次连接：推送当前全部状态 */
  boot(scene: SceneId) {
    // 场景与旧实例的任务、设备及预检完全独立，复用桌面重连的重置约定。
    this.emit({ type: 'sync.reset' });
    this.emit({ type: 'hello', sample: true, version: '0.0.1-ui-preview' });
    if (scene === 'fresh') {
      this.devices.video = { status: 'disconnected' };
      this.devices.easycon = { status: 'disconnected' };
    }
    this.emit({ type: 'devices', devices: this.devices });
    if (this.devices.video.status === 'connected') this.emitFrame();
    const t0 = Date.now() - 1000 * 60 * 42;
    if (!this.filming) this.log('app', '样例后端已启动，所有数据均为本地样例', 'info', t0);
    if (scene !== 'fresh' && !this.filming) {
      this.log('easycon', '伊机控已连接：COM3，115200', 'info', t0 + 2000);
      this.log('capture', '视频源已连接：USB3.0 HD Video Capture，1920×1080', 'info', t0 + 3000);
    }
    this.applyScene(scene);
  }

  private emitFrame() {
    this.emit({ type: 'frame', frame: { frameId: 1, sourceId: this.devices.video.sourceId, ts: Date.now(), ...SAMPLE_FRAME } });
  }

  private pushOverlay() {
    if (this.devices.video.status !== 'connected') {
      this.emit({ type: 'overlay', overlay: {} });
      return;
    }
    const p = this.preview;
    const cfgId = p?.configId ?? this.activeConfigId();
    const saved = this.seedConfigs.find((c) => c.id === cfgId) ?? this.seedConfigs[0];
    const roi = p?.roi ?? saved.roi;
    const threshold = p?.threshold ?? saved.threshold;
    const tpl = p?.templateDraftId ? this.drafts.get(p.templateDraftId) : this.templates.get(saved.id);
    const m = this.matcher.match(roi, tpl);
    const low = saved.kind === 'tid' ? 0.4 : 0.01;
    const blinking = m.score !== undefined && m.score > low && m.score < threshold;
    this.emit({
      type: 'overlay',
      overlay: {
        adv: this.run?.progress?.currentAdv ?? this.liveAdv,
        seed0: this.lastSeed?.[0],
        seed1: this.lastSeed?.[1],
        matchScore: m.score,
        threshold,
        blinking,
        matchAt: m.at,
        matchConfigId: saved.id,
        matchRoi: roi,
        matchPreview: !!p,
        matchReason: m.reason,
      },
    });
  }
  private frlgSettings: FrlgSettings = structuredClone(SAMPLE_FRLG_SETTINGS);
  private frlgPlanId = 0;
  private frlgReplay = 0;
  private lastSeed: [string, string] | null = ['52894F4C57C832DD', 'FB09215F46310E06'];

  private checkFrame({ frameId, sourceId }: { frameId?: number | string; sourceId?: string }) {
    if (this.devices.video.status !== 'connected' || (frameId !== undefined && String(frameId) !== '1')
      || (sourceId !== undefined && sourceId !== this.devices.video.sourceId)) throw new Error('FRAME_EXPIRED');
  }

  // ───────────── 请求 ─────────────
  async request<K extends keyof Commands>(cmd: K, payload: Commands[K]['req']): Promise<Commands[K]['res']> {
    // SPEC-9C：与宿主一样在请求分发前拒绝位置数组，避免误写样例配置或删除历史。
    if (!isObject(payload)) throw new Error('请求参数必须是对象。');
    const p = payload as never as Record<string, any>;
    const r = (v: unknown) => v as Commands[K]['res'];
    // SPEC-15/30：新建和更新分别保护同名原件及编辑目标，保存方式不明时不能跳过这两项检查。
    if ((cmd === 'config.saveSeed' || cmd === 'labels.save') && p.mode !== 'create' && p.mode !== 'update') {
      throw new Error('保存方式无效，原配置未修改。');
    }
    // SPEC-15/22/27：画布直接读取矩形，TID 页直接枚举目标池并访问脚本和轮次。缺少这些对象时保护样例内存。
    if (((cmd === 'config.captureTemplate' || cmd === 'labels.captureTemplate' || cmd === 'ocr.setRegion') && !isObject(p.rect))
      || (cmd === 'config.previewRoi' && !p.clear && !isObject(p.roi))
      || (cmd === 'config.saveSeed' && !isObject(p.config?.roi))
      || ((cmd === 'tid.saveConfig' || cmd === 'tid.preflight' || cmd === 'tid.start')
        && (!Array.isArray(p.config?.targets) || !isObject(p.config.scripts) || !isObject(p.config.loop)))) {
      throw new Error('缺少画布或任务数据，原配置未修改。');
    }
    switch (cmd) {
      case 'devices.list':
        return r(structuredClone(this.devices));
      case 'devices.captureSnapshot':
        this.checkFrame(p);
        this.snapshot = { frameId: 1, sourceId: this.devices.video.sourceId, ts: Date.now(), ...SAMPLE_FRAME };
        return r(this.snapshot);
      case 'devices.releaseSnapshot':
        // SPEC-15：样例重连后静帧号相同，旧回执只能释放原来源的单槽。
        if (this.snapshot && this.snapshot.sourceId === p.sourceId && String(this.snapshot.frameId) === String(p.frameId)) {
          this.snapshot = undefined;
        }
        return r(undefined);
      case 'devices.connectVideo':
      case 'devices.reconnectVideo': {
        this.snapshot = undefined;
        const device = p.device ?? this.devices.video.device ?? this.devices.cameras[0];
        const api = p.api ?? this.devices.video.api ?? 'auto';
        this.devices.video = { status: 'connecting', device, api };
        this.emit({ type: 'devices', devices: this.devices });
        this.after(900, () => {
          this.devices.video = { status: 'connected', device, api, sourceId: `sample-${++this.sourceSequence}`, sourceWidth: 1920, sourceHeight: 1080, fps: 30 };
          this.emit({ type: 'devices', devices: { ...this.devices } });
          this.emitFrame();
          this.pushOverlay();
          this.log('capture', `视频源已连接：${device}，1920×1080`);
        });
        return r(undefined);
      }
      case 'devices.disconnectVideo':
        this.snapshot = undefined;
        this.devices.video = { status: 'disconnected' };
        this.emit({ type: 'devices', devices: { ...this.devices } });
        this.pushOverlay();
        this.log('capture', '视频源已断开');
        return r(undefined);
      case 'devices.connectEasyCon':
      case 'devices.reconnectEasyCon': {
        const port = p.port ?? this.devices.easycon.port ?? this.devices.ports[0];
        this.devices.easycon = { status: 'connecting', port };
        this.emit({ type: 'devices', devices: { ...this.devices } });
        this.after(700, () => {
          this.devices.easycon = { status: 'connected', port, busyBy: null };
          this.emit({ type: 'devices', devices: { ...this.devices } });
          this.log('easycon', `伊机控已连接：${port}，115200`);
          this.refreshPreflight();
        });
        return r(undefined);
      }
      case 'devices.disconnectEasyCon':
        this.setKeyboard(false);
        if (this.script.recording !== 'off') this.record('stop');
        this.devices.easycon = { status: 'disconnected' };
        this.emit({ type: 'devices', devices: { ...this.devices } });
        this.log('easycon', '伊机控已断开');
        this.refreshPreflight();
        return r(undefined);

      case 'prefs.get': return r({ ...this.preferences });
      case 'prefs.save':
        this.preferences = { ...this.preferences, ...p };
        globalThis.localStorage?.setItem(SAMPLE_WORKSPACE_PREFERENCES_KEY, JSON.stringify({ monitorWidth: this.preferences.monitorWidth }));
        this.emit({ type: 'prefs.changed', preferences: { ...this.preferences } });
        return r({ ...this.preferences });
      case 'preview.prefs.get': return r({ ...this.previewPreferences });
      case 'preview.prefs.set': {
        if (Object.entries(p).some(([key, value]) => !['alwaysOnTop', 'showOverlay'].includes(key) || typeof value !== 'boolean')) {
          throw new Error('预览设置无效。');
        }
        const next = { ...this.previewPreferences, ...p };
        globalThis.localStorage?.setItem(PREVIEW_PREFERENCES_KEY, JSON.stringify(next));
        this.previewPreferences = next;
        return r({ ...next });
      }
      case 'controller.getKeyboard': return r({ ...this.keyboard });
      case 'controller.setKeyboard':
      case 'controller.toggleKeyboard': {
        const enabled = cmd === 'controller.toggleKeyboard' ? !this.keyboard.enabled : p.enabled;
        if (typeof enabled !== 'boolean') throw new Error('键盘控制设置无效。');
        if (enabled && (this.devices.easycon.status !== 'connected' || this.devices.easycon.busyBy || this.run || this.preparing
          || ['running', 'paused', 'pausing', 'stopping'].includes(this.script.status))) {
          throw new Error('无法启用虚拟手柄，请确认伊机控已连接，且未被任务占用。');
        }
        if (!enabled && this.keyboard.enabled && this.script.recording !== 'off') this.record('stop');
        return r(this.setKeyboard(enabled));
      }
      case 'controller.openGamepad':
        return r({ open: true });
      case 'pad.move':
      case 'pad.resetPosition':
        return r(undefined);
      case 'controller.standby':
      case 'controller.closeGamepad':
        this.setKeyboard(false);
        if (this.script.recording !== 'off') this.record('stop');
        if (cmd === 'controller.closeGamepad') this.emit({ type: 'controller.gamepadClosed' });
        return r(undefined);
      case 'controller.key':
      case 'controller.stick':
      case 'controller.release':
        return r(undefined);

      case 'config.listSeed':
        await this.matcher.ready;
        return r(structuredClone(this.seedConfigs));
      case 'config.saveSeed': {
        const c = p.config as SeedConfig;
        const mode = p.mode as 'create' | 'update';
        const id = c.id.trim();
        const i = this.seedConfigs.findIndex((x) => x.id === id);
        if (mode === 'create' && i >= 0) throw new Error('同名配置已存在。');
        if (mode === 'update' && i < 0) throw new Error('待更新的配置不存在。');
        const prev = this.seedConfigs[i];
        let next: SeedConfig;
        if (prev?.locked?.length) {
          // SPEC-15: 御三家 NPC 与流程时序由文件锁定，模板、ROI 和阈值按编辑结果更新。
          next = { ...prev, roi: c.roi, threshold: c.threshold };
        } else {
          // SPEC-03/15: 预览与桌面保存共用非负有限秒数契约，避免预览接受实机无法使用的参数。
          if (!validSeedTimeDelay(c.advanced.timeDelay)) throw new Error('时间延迟须为不小于 0 的秒数。');
          next = { ...c, id, locked: undefined, lockedReason: undefined, usedBy: prev?.usedBy ?? [] };
          if (mode === 'create' && p.copyTemplateFrom) {
            const src = this.templates.get(p.copyTemplateFrom);
            if (src) this.templates.set(id, src);
          }
        }
        if (!prev?.locked?.includes('template')) {
          const d = p.templateDraftId ? this.drafts.get(p.templateDraftId) : undefined;
          if (d) {
            this.templates.set(id, d);
            this.drafts.delete(p.templateDraftId);
          }
          const t = this.templates.get(id);
          if (t) this.attachTemplate(next, t);
          else if (!prev?.locked?.length) Object.assign(next, { hasTemplate: false, templateUrl: undefined, templateSize: undefined });
        }
        if (i >= 0) this.seedConfigs[i] = next;
        else this.seedConfigs.push(next);
        this.preview = null;
        this.pushOverlay();
        this.log('capture', `测种配置「${id.replace(/\.json$/, '')}」已${mode === 'create' ? '新建' : '保存'}，眼睛范围 ${next.roi.x}, ${next.roi.y}, ${next.roi.w}×${next.roi.h}，匹配阈值 ${next.threshold.toFixed(2)}${p.templateDraftId ? '，眼睛模板已更新' : ''}`);
        this.refreshPreflight();
        return r(structuredClone(next));
      }
      case 'config.captureTemplate':
      case 'labels.captureTemplate': {
        // SPEC-15/30：等待样例画面就绪后核对帧身份，眼睛和标签的草稿分别沿用各自的编号前缀。
        await this.matcher.ready;
        this.checkFrame(p);
        const t = this.matcher.makeTemplate(p.rect);
        if (!t) throw new Error('当前画面不可用。');
        const draftId = (cmd === 'config.captureTemplate' ? 'T' : 'L') + this.draftSeq++;
        this.drafts.set(draftId, t);
        const draft: TemplateDraft = { draftId, frameId: p.frameId, sourceId: p.sourceId, rect: t.rect, url: t.url };
        return r(draft);
      }
      case 'config.previewRoi': {
        const q = p as SeedPreview;
        this.preview = 'clear' in q ? null : { configId: q.configId, roi: q.roi, threshold: q.threshold, templateDraftId: q.templateDraftId };
        await this.matcher.ready;
        this.pushOverlay();
        return r(undefined);
      }

      case 'scripts.list':
        return r(structuredClone([...SCRIPT_FILES, ...[...this.savedScripts.keys()].filter((path) => !SCRIPT_FILES.some((file) => file.path === path)).map((path) => ({ path, name: path.split('/').at(-1), category: 'misc', params: {} }))]));
      case 'scripts.read':
        return r({ text: this.savedScripts.get(p.path) ?? scriptText(p.path) });
      case 'scripts.save':
        this.savedScripts.set(p.path, p.text);
        this.log('script', `已保存「${p.path}」`);
        return r(undefined);
      case 'scripts.run':
        this.runScript(p.path, p.text);
        return r(undefined);
      case 'scripts.pause':
        if (this.script.status !== 'running') throw new Error('没有正在运行的脚本。');
        this.setScript({ status: 'pausing' });
        this.after(300, () => {
          if (this.script.status === 'pausing') this.setScript({ status: 'paused' });
        });
        return r(undefined);
      case 'scripts.resume': {
        if (this.script.status !== 'paused') return r({ ok: false, reason: '脚本尚未暂停。' });
        const lines = (p.text as string).split('\n');
        const upto = this.script.line ?? 0;
        for (let i = 0; i < upto; i++) {
          if ((lines[i] ?? '') !== (this.scriptLines[i] ?? ''))
            return r({ ok: false, reason: `第 ${i + 1} 行已执行或正在等待，不可更改，请自第 ${upto + 1} 行起编辑。` });
        }
        // SPEC-LOCK: 暂停后仅展示已执行行不可修改的反馈，语法及执行由 Rust 负责。
        this.scriptLines = lines;
        this.setScript({ status: 'running' });
        return r({ ok: true });
      }
      case 'scripts.stop':
        this.frlgReplay++;
        if (this.script.status === 'idle') return r(undefined);
        this.setScript({ status: 'stopping' });
        this.after(400, () => {
          // 火叶流程停下时桌面端不另写日志，页面自己说明是手动停止的。
          if (this.script.canPause) this.log('script', '脚本已停止，按键均已松开');
          this.releaseScript();
        });
        return r(undefined);
      case 'scripts.record':
        this.record(p.action);
        return r(undefined);

      case 'hunt.delaySamples': {
        const cfg = { ...this.hunt, target: { ...this.hunt.target, species: p.species } };
        const delay = displayDelay(p.delay ?? huntDelay(cfg, p.starter, undefined, p.species));
        const samples = this.delaySamples.filter((row) => row.species === p.species && row.starter === !!p.starter)
          .sort((a, b) => b.round - a.round);
        // 与后端相同：由新到旧数满统计窗口，更早的有效样本不再计入。「上次实际」只计最近一轮。
        let left = delay.strategy === 'last' ? 1 : delay.window;
        const rows = samples.map(({ round, at = round, value, excluded = false }) => ({
          round, observedAt: new Date(at).toISOString(), candidates: [value], excluded,
          status: excluded ? 'excluded' : delay.strategy === 'fixed' ? 'fixed_strategy' : left-- > 0 ? 'used' : 'outside_window',
        })).slice(p.offset, p.offset + p.limit);
        return r({ rows, total: samples.length, delay });
      }
      case 'hunt.setDelaySampleExcluded': {
        // SPEC-09：旧调用没有模式，只有一条时直接选中。重号时才按已保存的物种与模式判断。
        const matches = this.delaySamples.filter((row) => row.species === p.species && row.round === p.round);
        const starter = p.starter ?? (matches.length === 1 ? matches[0].starter : this.hunt.target.species === p.species && this.hunt.starterAuto);
        const sample = matches.find((row) => row.starter === starter);
        if (!sample) throw new Error('此轮样本已清除，或属于只读的旧版数据');
        sample.excluded = p.excluded;
        return r({ ok: true });
      }
      case 'hunt.clearDelaySamples':
        this.delaySamples = this.delaySamples.filter((row) => row.species !== p.species);
        return r({ ok: true });
      case 'hunt.getConfig':
        return r(this.normHunt(this.hunt));
      case 'hunt.saveConfig': {
        const request = payload as Commands['hunt.saveConfig']['req'];
        if ('calibrationThresholdSec' in request) {
          // SPEC-26/9C：与桌面事务一致，在写入时选择模式，不广播无关的 Delay 更新。
          const key = this.hunt.starterAuto ? 'starterShinyThresholdSec' : 'shinyThresholdSec';
          this.hunt = { ...this.hunt, [key]: request.calibrationThresholdSec };
          return r(structuredClone(this.hunt));
        }
        if ('delayUpdate' in request) {
          // SPEC-08/09：运行页只编辑一个物种和模式。普通策略同时回显在旧版的 delay 字段。
          const { species, starter } = request.delayUpdate;
          const delay = displayDelay(request.delayUpdate.delay);
          const config = starter ? this.hunt : { ...this.hunt, delay, delaySpecies: species };
          this.hunt = applyHuntDelayUpdates(config, [{ species, starter, delay }]);
        } else {
          this.hunt = this.mergeHuntConfig(request.config, request.starterDelayUpdates, request.delayUpdates);
        }
        // SPEC-08/09: 样例只回显当前模式的夹具值，动态估算由真实后端负责。
        const { target: { species }, starterAuto: starter } = this.hunt;
        const { nextEstimate } = displayDelay(huntDelay(this.hunt, starter));
        this.emit({ type: 'delay.estimate', species, starter, nextEstimate, reason: 'strategy' });
        this.log('hunt', '定点任务配置已保存');
        this.pushOverlay();
        return r(structuredClone(this.hunt));
      }
      case 'hunt.preflight':
      case 'tid.preflight': {
        // SPEC-LOCK：两种任务的回执与事件都带上发起检查的草稿和设备版本，供页面识别迟到结果。
        const task = cmd === 'hunt.preflight' ? 'hunt' : 'tid';
        const items = task === 'hunt'
          ? this.huntPreflight(this.mergeHuntConfig(p.config, undefined, p.delayUpdates))
          : this.tidPreflight(p.config);
        const meta = { requestId: p.requestId, configRevision: p.configRevision, deviceGeneration: p.deviceGeneration };
        this.emit({ type: 'preflight', task, items, ...meta });
        return r(p.requestId ? { items, ...meta } : items);
      }
      case 'hunt.start': {
        const config = this.mergeHuntConfig(p.config, undefined, p.delayUpdates);
        const items = this.huntPreflight(config);
        if (items.some((i) => i.required && i.status === 'missing')) throw new Error('启动条件尚未齐备');
        // SPEC-9C/32: 仅在启动被接收后回显已保存配置，拒绝重复启动时保留原档案。
        const runId = rid();
        this.prepareRun(runId, config.starterAuto ? 'starter' : 'hunt', config, () => this.startHuntRun(runId));
        this.hunt = config;
        return r({ runId, config: structuredClone(config) });
      }
      case 'auto.getConfig': return r(structuredClone(this.auto));
      case 'auto.saveConfig': {
        if (!Array.isArray(p.config?.targets) || !isObject(p.config.trainer) || !isObject(p.config.starter) || !isObject(p.config.park)) throw new Error('全自动设置不完整，原配置未修改。');
        this.auto = structuredClone(p.config);
        return r(structuredClone(this.auto));
      }
      case 'auto.preflight': {
        const items = this.autoPreflight(p.config), meta = { requestId: p.requestId, configRevision: p.configRevision, deviceGeneration: p.deviceGeneration };
        return r(p.requestId ? { items, ...meta } : items);
      }
      case 'auto.start': {
        const config: FullAutoConfig = structuredClone(p.config);
        if (this.autoPreflight(config).some((i) => i.required && i.status === 'missing')) throw new Error('启动条件尚未齐备');
        const runId = rid(), tid = config.mode === 'both' || config.mode === 'tid';
        if (config.mode === 'park') {
          this.prepareRun(runId, 'hunt', { start: 'script', loop: config.park.loop }, () => this.playAutoPark(runId, config), 'park');
          this.auto = config;
          return r({ runId, config: structuredClone(config) });
        }
        this.prepareRun(runId, tid ? 'tid' : 'starter', { start: tid ? config.start : 'script', loop: tid ? config.tidLoop : config.starterLoop }, () => (tid ? this.playAutoTid(runId, config) : this.playAutoStarter(runId, config)), config.mode);
        this.auto = config;
        return r({ runId, config: structuredClone(config) });
      }
      case 'tid.getConfig':
        return r(structuredClone(this.tid));
      case 'tid.saveConfig':
        this.tid = structuredClone(p.config);
        return r(undefined);
      case 'tid.start': {
        // SPEC-22/LOCK：显式保存允许空池，启动须先通过预检和独占准入。拒绝的草稿不参与后续回放。
        const config = structuredClone(p.config);
        if (this.tidPreflight(config).some((i) => i.required && i.status === 'missing')) throw new Error('启动条件尚未齐备');
        const runId = rid();
        this.prepareRun(runId, 'tid', config, () => this.startTidRun(runId, config));
        this.tid = config;
        return r({ runId });
      }
      case 'tid.table.generate': return r(this.generateTidTable(p as Commands['tid.table.generate']['req']));
      case 'tid.table.cancelGeneration': return r(undefined);
      case 'tid.table.cancelTransfer': return r({ cancelled: false });
      case 'tid.rows': return r(this.pageTidTable(p as Commands['tid.rows']['req']));
      case 'tid.table.copy':
      case 'tid.table.export': {
        const request = p as Commands['tid.table.copy']['req'];
        const rows = this.pageTidTable({ ...request, offset: 0, limit: Number.MAX_SAFE_INTEGER }).rows.filter((row) => request.adv === undefined || row.adv === request.adv);
        if (!rows.length && !request.tableId) return r({ rows: 0 });
        const text = ['帧数,TID,SID,TSV,Display TID,累计用时 (ms),预计到达时间', ...rows.map((row) => [row.adv, row.tid, row.sid, row.tsv, tid6(row.display), row.elapsedMs ?? '', row.arrivalAt ? new Date(row.arrivalAt).toLocaleString() : ''].join(','))].join('\n');
        if (cmd === 'tid.table.copy') await copyText(text); else downloadText('ID 表.csv', text);
        return r({ rows: rows.length });
      }
      case 'task.stop':
        if (this.preparing === p.runId) {
          this.preparing = undefined;
          const report: StopReport = { runId: p.runId, round: 0, phase: 'idle', code: 'user', title: '运行已停止',
            detail: '运行已取消', inputsStopped: true, controllerNeutral: { status: 'notNeeded' },
            evidence: [], candidateIds: [], suggestions: [] };
          this.announceActivity();
          this.emit({ type: 'run.stopped', report });
        } else if (this.run?.runId === p.runId) this.stopRun('user');
        return r(undefined);

      case 'records.rounds':
        return r(structuredClone(this.rounds.filter((x) => !p.runId || x.runId === p.runId)));
      case 'records.snapshots': return r(this.recordSnapshots(p.runId, p.round));
      case 'records.reverseEvidence': {
        // SPEC-19：样例只有保护停机现场包含一次唯一反查，按完整快照号定位，清空后不可重现旧行。
        const evidenceId = `${p.snapshotId}:reverse`;
        const key = this.rounds.find((item) => `${item.runId}:${item.round}:sample` === p.snapshotId);
        if (!key || (p.evidenceId && p.evidenceId !== evidenceId)) return r([]);
        const rows = this.candidates.get(`${key.runId}:${key.round}`)?.filter((row) => row.source === 'reverse');
        return r(rows?.length ? [{ snapshotId: p.snapshotId, evidenceId, matchKind: 'unique', rows }] : []);
      }
      case 'records.candidates': {
        if (!this.rounds.some((round) => round.runId === p.runId && round.round === p.round)) return r({ total: 0, rows: [] });
        const snapshot = this.recordSnapshots(p.runId, p.round)[0];
        if (p.snapshotId && snapshot?.snapshotId !== p.snapshotId) return r({ total: 0, rows: [] });
        const all = (this.candidates.get(`${p.runId}:${p.round}`) ?? []).map((row) => ({ ...row,
          snapshotId: snapshot?.snapshotId, rowId: row.rowId ?? row.id }));
        const rowId = p.rowId ?? p.candidateId;
        if (rowId) {
          const foundIndex = all.findIndex((candidate) => candidate.rowId === rowId || candidate.id === rowId);
          return r(foundIndex < 0 ? { total: all.length, rows: [] } : { total: all.length, rows: [all[foundIndex]], foundIndex });
        }
        const query = String(p.q ?? '').trim().toLowerCase();
        const rows = all.filter((row) => !query || [row.adv, row.pid, row.nature].some((value) => String(value).toLowerCase().includes(query)));
        return r({ total: rows.length, rows: rows.slice(p.offset, p.offset + p.limit) });
      }
      case 'records.clear': {
        // SPEC-LOOP/24：错误范围不能扩大成整次运行或整会话清理。仅精确命中时广播单轮事件。
        if (Object.keys(p).some((key) => key !== 'runId' && key !== 'round')
          || ('runId' in p && typeof p.runId !== 'string')
          || ('round' in p && (typeof p.runId !== 'string' || !Number.isInteger(p.round) || p.round < 0 || p.round > 0xffffffff))) {
          throw new Error('轮次记录清理范围无效');
        }
        const before = this.rounds.length;
        const active = this.run;
        // SPEC-LOOP：按真实账本的删除范围同步摘要、时间轴、候选和行表。活跃轮仍要用于反查与停机保护。
        const runId = p.runId ?? active?.runId ?? this.lastStopReport?.runId;
        const keep = (item: Pick<RoundSummary, 'runId' | 'round'>) =>
          (p.runId !== undefined && p.runId !== item.runId) || (p.round !== undefined && p.round !== item.round)
          || (active?.runId === item.runId && active.round === item.round);
        let throughRound: number | undefined;
        for (const summary of this.rounds) {
          if (keep(summary)) continue;
          const key = `${summary.runId}:${summary.round}`;
          this.candidates.delete(key);
          this.tidTables.delete(key);
          if (summary.runId === runId) throughRound = Math.max(throughRound ?? 0, summary.round);
        }
        this.rounds = this.rounds.filter(keep);
        this.timeline = this.timeline.filter(keep);
        const cleared = before - this.rounds.length;
        if (cleared) this.emit(p.round === undefined
          ? { type: 'records.cleared', runId, throughRound }
          : { type: 'records.cleared', runId: p.runId, round: p.round });
        return r({ cleared });
      }
      case 'records.copy':
      case 'records.export': {
        const lines: string[] = [];
        for (const round of this.rounds) {
          if ((p.runId && round.runId !== p.runId) || (p.round !== undefined && p.round !== round.round)) continue;
          if (p.snapshotId && p.snapshotId !== this.recordSnapshots(round.runId, round.round)[0]?.snapshotId) continue;
          const rowId = p.rowId ?? p.candidateId;
          const candidates = (this.candidates.get(`${round.runId}:${round.round}`) ?? []).filter((row) => !rowId || row.rowId === rowId || row.id === rowId);
          for (const row of candidates) lines.push([round.runId, round.round, row.adv, row.nature, row.pid, row.tags?.join(' ')].join(','));
          if (!candidates.length && !rowId) lines.push(`${round.runId},${round.round},,,,`);
        }
        // SPEC-19：已过期的所选行不能用空摘要覆盖剪贴板或触发下载。
        if (!lines.length) return r({ rows: 0 });
        const text = ['会话,轮次,Adv,性格,PID,标记', ...lines].join('\n');
        if (cmd === 'records.copy') await copyText(text); else downloadText('候选记录.csv', text);
        return r({ rows: lines.length });
      }
      case 'records.stopReport':
        return r(this.rounds.some((round) => round.runId === p.runId && round.round === p.round)
          && this.lastStopReport?.runId === p.runId && this.lastStopReport?.round === p.round ? this.lastStopReport : null);
      case 'records.timeline':
        return r(this.rounds.some((round) => round.runId === p.runId && round.round === p.round)
          ? this.timeline.filter((t) => t.runId === p.runId && t.round === p.round) : []);
      case 'logs.settings': return r({ ...this.logSettings });
      case 'logs.saveSettings':
        this.logSettings.autoSave = p.autoSave;
        this.emit({ type: 'logs.settings', settings: { ...this.logSettings } });
        return r({ ...this.logSettings });
      case 'logs.openFolder': return r({ path: this.logSettings.logDirectory });
      case 'logs.query':
      case 'logs.export': {
        const levels: Level[] = ['debug', 'info', 'warn', 'error'];
        const query = String(p.q ?? '').toLowerCase();
        const rows = this.logs.filter((row) =>
          (!p.runId || row.runId === p.runId) && (p.round === undefined || row.round === p.round) && row.id > (p.afterId ?? 0) &&
          (!p.sources?.length || p.sources.includes(row.source)) && (!p.level || row.level === p.level) &&
          (!p.minLevel || levels.indexOf(row.level) >= levels.indexOf(p.minLevel)) && (!query || row.text.toLowerCase().includes(query)),
        ).slice(-(p.limit ?? 10_000));
        if (cmd === 'logs.query') return r(rows);
        const path = '样例日志.txt';
        downloadText(path, rows.map((row) => `${new Date(row.ts).toISOString()} [${row.level}] [${row.source}] ${row.text}`).join('\n'), 'text/plain;charset=utf-8');
        return r({ path, rows: rows.length });
      }
      case 'saves.get': return r(structuredClone(this.saves));
      case 'saves.save': {
        // 与桌面一致：整份列表校验通过才替换，失败时原存档不变。
        const next = (payload as Partial<Commands['saves.save']['req']>).saves;
        const error = isObject(next) && Array.isArray(next.saves) && typeof next.active === 'string'
          && next.saves.every((save) => isObject(save) && typeof save.id === 'string' && typeof save.name === 'string')
          ? savesError(next) : '存档格式无效。';
        if (error) throw new Error(`玩家存档未能保存，原有内容未作改动。${error}`);
        this.saves = normalizeSaves(structuredClone(next!));
        return r(structuredClone(this.saves));
      }
      case 'static.presets': return r(structuredClone(this.presets));
      case 'static.savePreset': {
        // SPEC-21/9C：桌面按去除首尾空白的名称原位替换，不得在样例中追加同名方案。
        const entry = structuredClone(payload as Commands['static.savePreset']['req']);
        entry.name = entry.name.trim();
        const index = this.presets.findIndex((preset) => preset.name === entry.name);
        if (index < 0) this.presets.push(entry);
        else this.presets[index] = entry;
        return r(structuredClone(this.presets));
      }
      case 'static.deletePreset':
        this.presets = this.presets.filter((preset) => preset.name !== p.name);
        return r(structuredClone(this.presets));
      case 'static.copy': {
        const job = this.staticJobs.get(p.jobId);
        if (!job) throw new Error('候选已失效，请重新生成。');
        const rows = job.rows.filter((row) => p.adv === undefined || p.adv === row.adv);
        await copyText(rows.map((row) => [row.adv, row.shiny, row.nature, ...row.ivs, ...(row.stats ?? [])].join('\t')).join('\n'));
        return r({ rows: rows.length });
      }
      case 'static.generate':
        return r({ jobId: this.staticGenerate(p.query) });
      case 'static.cancel': {
        const j = this.staticJobs.get(p.jobId);
        const timer = this.staticTimers.get(p.jobId);
        if (timer !== undefined) {
          globalThis.clearTimeout(timer);
          this.staticTimers.delete(p.jobId);
        }
        if (j && !j.done) {
          j.cancelled = true;
          j.done = true;
          this.emit({
            type: 'static.progress',
            jobId: p.jobId,
            scanned: j.scanned,
            range: j.range,
            matched: j.rows.length,
            done: true,
            cancelled: true,
            appliedProfile: j.appliedProfile,
          });
        }
        return r(undefined);
      }
      case 'static.page':
        return r(this.staticPage(p.jobId, p.offset, p.limit, p.sort, p.findPrefix));
      case 'static.export':
        return r(this.staticExport(p.jobId, p.format));

      case 'capture.start':
        this.manualCapture(p.mode, !!p.test);
        return r(undefined);
      case 'capture.correct':
        this.manualCapture('correction', !!p.test, [p.seed0, p.seed1], p.npcMode === 'onePkNpc');
        return r(undefined);
      case 'capture.state': return r({ accepted: this.accepted, lastSuccessfulSeed: this.lastSuccessfulSeed, live: this.manualLive });
      case 'capture.liveStart': this.toggleManualLive(true); return r(undefined);
      case 'capture.liveStop': this.toggleManualLive(false); return r(undefined);
      case 'capture.stop':
        // SPEC-15/18：只停止发起页面所属的捕获。兼容旧调用不传来源。
        if (this.manualRunning && (p.test === undefined || p.test === this.manualRunning.test)) {
          const { id, mode, test } = this.manualRunning;
          clearInterval(id);
          this.manualRunning = null;
          this.emit({ type: 'capture.result', mode, test, ok: false, message: '测种已停止，仍保留上次求得的 Seed。' });
        }
        return r(undefined);

      case 'ocr.regions':
        return r(structuredClone(this.ocrRegions));
      case 'ocr.setRegion': {
        this.checkFrame(p);
        const reg = this.ocrRegions.find((x) => x.id === p.id);
        if (reg) {
          reg.rect = p.rect;
          reg.isDefault = false;
        }
        this.log('ocr', `OCR 区域「${reg?.label}」已更新：${p.rect.x}, ${p.rect.y}, ${p.rect.w}×${p.rect.h}`);
        return r(undefined);
      }
      case 'ocr.resetRegion': {
        const original = this.defaultOcrRegions.find((region) => region.id === p.id);
        if (original) this.ocrRegions = this.ocrRegions.map((region) => region.id === p.id ? structuredClone(original) : region);
        return r(undefined);
      }
      case 'ocr.cancel': return r(undefined);
      case 'ocr.calibrateShiny': {
        this.checkFrame(p);
        // SPEC-26: 两份固定回执只用于确认弹窗的秒和毫秒显示，校准计算归 Rust。
        return r(p.starter ? { intervalMs: 5400, suggestedThresholdSec: 6.48, mode: 'starter' }
          : { intervalMs: 1200, suggestedThresholdSec: 1.44, mode: 'normal' });
      }
      case 'ocr.test':
      case 'ocr.testAll': {
        this.checkFrame(p);
        // SPEC-27：测试全部只回放已保存的宝可梦区域，按钮的可用状态由 OCR 页面控制。
        const saved = this.ocrRegions.filter(({ group, isDefault, rect }) => group === 'pokemon' && !isDefault && rect.w > 0 && rect.h > 0);
        const sample: Record<string, string> = {
          nature: '固执', characteristic: '喜欢胡闹', hp: '173', atk: '161', def: '130', spa: '129', spd: '135', spe: '146',
          shinyDialog: SAMPLE_DIALOG, starterBattle: '战斗',
        };
        const result = (id: string) => ({ text: sample[id] ?? '', ok: id in sample });
        return r(cmd === 'ocr.testAll' ? { results: Object.fromEntries(saved.map(({ id }) => [id, result(id)])) } : result(p.id));
      }
      case 'labels.list':
        await this.matcher.ready;
        return r(structuredClone([...this.labels].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))));
      case 'labels.test': {
        await this.matcher.ready;
        this.checkFrame(p);
        const label = p.label as ImageLabel;
        // SPEC-30：文字识别用固定读数演示结果，只有画布中的图像模板需要即时匹配反馈。
        if (label.method === OCR_METHOD) return r({ text: SAMPLE_DIALOG, score: 96 });
        if (methodInfo(label.method)?.supported === false) return r({ score: 0, reason: '此方法在兼容模式下得分恒为 0' });
        const started = performance.now();
        const tpl = p.templateDraftId ? this.drafts.get(p.templateDraftId) : this.labelTemplates.get(label.name);
        const m = this.matcher.match(label.range, tpl);
        return r({ score: m.score === undefined ? undefined : Math.round(m.score * 1000) / 10, at: m.at,
          reason: tpl ? m.reason?.replace('眼睛', '目标') : '尚未截取模板', elapsedMs: Math.round(performance.now() - started) });
      }
      case 'labels.save': {
        const label = structuredClone(p.label as ImageLabel);
        const previous = (p.previousName as string | undefined) ?? label.name;
        const exists = (name: string) => this.labels.some((item) => item.name === name);
        if (p.mode === 'create' && exists(label.name)) throw new Error(`标签「${label.name}」已存在。`);
        if (p.mode === 'update' && !exists(previous)) throw new Error(`找不到标签「${previous}」。`);
        if (p.mode === 'update' && previous !== label.name && exists(label.name)) throw new Error(`标签「${label.name}」已存在。`);
        const draft = p.templateDraftId ? this.drafts.get(p.templateDraftId) : undefined;
        if (p.templateDraftId && !draft) throw new Error('所截模板已失效，请重新截取。');
        const template = draft ?? this.labelTemplates.get(previous);
        const problems = labelProblems(label, { hasTemplate: !!template });
        if (problems.length) throw new Error(problems[0]);
        const old = this.labels.find((item) => item.name === previous);
        delete label.templateUrl;
        delete label.templateSize;
        label.usedBy = old?.usedBy ?? [];
        this.labels = [...this.labels.filter((item) => item.name !== previous), label];
        this.labelTemplates.delete(previous);
        if (label.method !== OCR_METHOD && template) this.attachLabelTemplate(label, template);
        if (p.templateDraftId) this.drafts.delete(p.templateDraftId);
        this.log('script', `搜图标签「${label.name}」已${p.mode === 'create' ? '新建' : '保存'}`);
        return r(structuredClone(label));
      }
      case 'labels.delete': {
        if (!this.labels.some((item) => item.name === p.name)) throw new Error(`找不到标签「${p.name}」。`);
        this.labels = this.labels.filter((item) => item.name !== p.name);
        this.labelTemplates.delete(p.name);
        this.log('script', `搜图标签「${p.name}」已删除`);
        return r(undefined);
      }

      case 'iv.species': return r(await this.sampleIvSpecies());
      case 'iv.calc': return r(sampleIvs((await this.sampleIvCatalog())[p.species - 1]?.slice(1) as number[] ?? BASE_STATS[p.species], p as Commands['iv.calc']['req']));
      case 'app.activity': {
        const id = this.preparing ?? this.run?.runId;
        return r({ busy: Boolean(id), mode: 'normal', blockers: id ? [{ id, label: this.preparing ? '自动任务准备' : '自动任务',
          kind: this.preparing ? 'prepare' : 'run', stage: this.preparing ? 'preparing' : 'running', cancellable: true }] : [] });
      }
      // 火红叶绿：样例只给演示数据，运行沿用脚本槽的静态回放。
      case 'frlg.options': return r(sampleFrlgOptions());
      case 'frlg.settings': return r(structuredClone(this.frlgSettings));
      case 'frlg.saveSettings': {
        // 与桌面一致：存档列表整体校验通过才替换，失败时整次不写。
        const saves = p.settings.saves;
        if (saves !== undefined) {
          const error = isObject(saves) && Array.isArray(saves.saves) && typeof saves.active === 'string'
            && saves.saves.every((save) => isObject(save) && typeof save.id === 'string' && typeof save.name === 'string' && typeof save.game === 'string')
            ? frlgSavesError(saves as unknown as FrlgSaves, sampleFrlgOptions().games) : '存档格式无效。';
          if (error) throw new Error(`设置无效：saves：${error}`);
        }
        this.frlgSettings = { ...this.frlgSettings, ...p.settings, options: { ...this.frlgSettings.options, ...p.settings.options }, ...(saves && { saves: normalizeFrlgSaves(saves) }) };
        return r(null);
      }
      case 'frlg.plan':
        await new Promise((resolve) => setTimeout(resolve, 450));
        if (p.request.game.includes('_jpn_') && p.request.category !== 'Starter') throw Object.assign(new Error(SAMPLE_JAPANESE_ONLY), { code: 'INVALID_REQUEST' });
        return r(sampleFrlgPlan(p.request, ++this.frlgPlanId));
      case 'frlg.cancelPlan': return r(null);
      case 'frlg.exportDiagnostics': throw Object.assign(new Error('暂无原生校准失败记录'), { code: 'DIAGNOSTICS_FAILED' });
      case 'frlg.soundDevices': return r(SAMPLE_SOUND_DEVICES);
      case 'frlg.soundLevel': return r(sampleSoundLevel(p.device, Date.now()));
      case 'frlg.runs': return r(SAMPLE_FRLG_RUNS);
      case 'frlg.exportScript': {
        const run = SAMPLE_FRLG_RUNS.at(-1)!;
        return r({ run: run.run, round: run.rounds.at(-1)!.round, path: `火叶复现-${p.run ?? run.run}-第${p.round ?? run.rounds.at(-1)!.round}轮.ecs`, ...p });
      }
      case 'frlg.targets': {
        // 能不能选与下面的资格检查同一结论，逐个目标问一遍。
        const all = sampleFrlgOptions(), ver = p.game.startsWith('lg') ? 'lg' as const : 'fr' as const, japanese = p.game.includes('_jpn_');
        const rows = [
          ...Object.entries(all.statics[ver]).flatMap(([category, names]) => names.map((name) => ({ method: 'Static 1', category, location: '', name }))),
          ...all.wild[ver].flatMap((row) => row.species.map((id) => ({ method: 'All Wild Methods', category: row.category, location: row.location, name: all.species[id] }))),
        ];
        return r(await Promise.all(rows.map(async ({ method, category, location, name }) => {
          const request = { game: p.game, method, category, location, pokemon: name } as FrlgPlanRequest;
          const searchable = !japanese || category === 'Starter', verdict = await this.request('frlg.eligibility', { request });
          const reason = !searchable ? SAMPLE_JAPANESE_ONLY : japanese ? '日版目前只支持搜索方案，自动运行暂未接入' : verdict.reason;
          return { category, location, pokemon: [name], needs: reason ? [] : sampleNeeds(request), reason, searchable, ...(verdict.unverified && searchable && !japanese && { unverified: true }) };
        })));
      }
      case 'frlg.eligibility': {
        // 与桌面一致：四个英文版本的普通草丛、冲浪、三种钓竿和全部定点都在路线表里，凤王和叶绿的代欧奇希斯缺精灵图。
        // 开启过神秘礼物的存档只有洛奇亚和代欧奇希斯能用。#104：只有火红 Switch 2 的华蓝洞窟 1F 草丛有实机记录，其余未经实机验证。
        const { game, category, location, pokemon } = p.request, wild = /^(?:Grass|Surfing|.*Rod)$/.test(category);
        const listed = ['fr_nx2', 'lg_nx2', 'fr_nx', 'lg_nx'].includes(game) && (wild ? category !== 'Surfing' || !location?.startsWith('Safari Zone')
          : ['Stationary', 'Legend', 'Event', 'Fossil', 'Gift', 'GameCorner', 'Roaming', 'Starter'].includes(category));
        // 狩猎地带没有冲浪，北区和西区的草丛要上水，可能在判闪之前误投球。
        const surfs = category === 'Grass' && /^Safari Zone (?:North|West)$/.test(location ?? '');
        const reason = pokemon === 'Ho-Oh' ? "物种 Ho-Oh (250) 暂不支持：缺少字符 '-' 的内置识图标签和精灵图，须在战斗画面截取"
          : !listed ? '原生校准的路线表里没有这个目标'
          : pokemon === 'Deoxys' && game.startsWith('lg') ? '缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取'
          : surfs ? '上水途中遇到野生宝可梦时，可能在判闪之前误投一球，须先实机量出抓捕菜单出现的时间'
          : p.options?.mysteryGiftEnabled && category !== 'Event' ? '存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面' : null;
        const verified = game === 'fr_nx2' && category === 'Grass' && location === 'Cerulean Cave 1F';
        return r({ canRun: !reason, reason, ...(!reason && !verified && { unverified: true }) });
      }
      case 'frlg.run': {
        if (this.devices.easycon.status !== 'connected' || this.devices.video.status !== 'connected') throw new Error('请先连接视频源与伊机控');
        if (this.script.status !== 'idle' && this.script.status !== 'error') throw new Error('已有脚本正在运行');
        const id = ++this.frlgReplay, { unverified } = await this.request('frlg.eligibility', { request: p.request, options: p.options });
        await new Promise((resolve) => setTimeout(resolve, 600));
        // 与桌面一致：准备期间点了停止就不再启动。
        if (id !== this.frlgReplay) throw Object.assign(new Error('已停止，本次运行未启动。'), { code: 'STOPPED' });
        this.claimScript('火红叶绿', '', false, unverified);
        this.replayFrlg(sampleFrlgRun(p.continuousCalibration ? 'continuous' : p.verifyCalibration ? 'verify' : 'single', sampleFrlgOptions().species.indexOf(p.request.pokemon), p.request.pokemon, !!p.options?.soundDevice?.trim()), id, p.request, unverified);
        return r({ runId: `F${id}`, project: 'frlg/native-runs/样例', plan: null, seedMode: 2, ...(unverified && { unverified }) });
      }
      case 'app.rendererReady': {
        // 制作视频时不提示，避免入镜。
        if (this.startupCheckDue && !this.filming) setTimeout(() => this.emit({ type: 'app.updateAvailable', result: { ...SAMPLE_UPDATE }, announce: true }), 0);
        this.startupCheckDue = false;
        return r(undefined);
      }
      case 'transfer.cancel':
      case 'records.cancelTransfer':
      case 'logs.cancelTransfer': return r({ cancelled: false });
      case 'app.getUpdateSettings': return r({ ...this.updateSettings });
      case 'app.saveUpdateSettings':
        this.updateSettings.autoCheck = p.autoCheck;
        try { globalThis.localStorage?.setItem(UPDATE_SETTINGS_KEY, JSON.stringify(this.updateSettings)); } catch { /* 无法持久化时只在本页有效。 */ }
        return r({ ...this.updateSettings });
      case 'app.openRelease': return r({ ok: true });
      case 'app.checkUpdate':
        return r({ ...SAMPLE_UPDATE });
      case 'notify.getSettings': return r({ ...this.systemNotify });
      case 'notify.saveSettings':
        this.systemNotify = { enabled: p.enabled };
        return r({ ...this.systemNotify });
      case 'notify.getQqSettings': return r({ ...this.qqNotify });
      case 'notify.saveQqSettings': {
        const { secret, ...settings } = p as Commands['notify.saveQqSettings']['req'];
        const hasSecret = !!secret || (settings.appId === this.qqNotify.appId && this.qqNotify.hasSecret);
        const sameApp = settings.appId === this.qqNotify.appId;
        this.qqNotify = { ...this.qqNotify, ...settings, hasSecret,
          ...(!sameApp ? { userBound: false, groupBound: false, userEnabled: false, groupEnabled: false } : {}) };
        return r({ ...this.qqNotify });
      }
      case 'notify.verifyQq': return r({ ok: false, error: '样例不连接 QQ，请在桌面版中验证凭据。' });
      case 'notify.startQqBinding':
        // SPEC-16: 浏览器样例没有官方网关会话，不能签发验证码或假装绑定成功。
        this.qqBinding = { ok: false, kind: p.kind, status: 'failed', remainingSeconds: 0, generation: 0, error: '样例不连接 QQ，请在桌面版中绑定。' };
        return r({ ...this.qqBinding });
      case 'notify.getQqBinding': return r({ ...this.qqBinding });
      case 'notify.cancelQqBinding':
        this.qqBinding = { ok: true, status: 'cancelled', remainingSeconds: 0, generation: 0 };
        return r({ ...this.qqBinding });
      case 'notify.testQq': return r({ ok: false, error: '样例不连接 QQ，请在桌面版中测试。' });
      case 'notify.test':
        return r({ ok: true });
    }
    throw new Error('样例后端未实现：' + String(cmd));
  }

  // ───────────── 启动检查 ─────────────
  private normHunt(input: HuntConfig): HuntConfig {
    // SPEC-21：仅旧版 targets 需要迁移，新草稿保留页面当前选择的条件组。
    const config = structuredClone(input);
    if ('targets' in config) {
      config.target ??= migrateTarget(config);
      delete config.targets;
    }
    const normalized = normalizeHuntConfig(config);
    normalized.starterShinyThresholdSec = huntShinyThreshold(normalized, true);
    normalized.shinyThresholdSec = huntShinyThreshold(normalized, false);
    return normalized;
  }
  private mergeHuntConfig(input: HuntConfig, updates?: HuntConfig['starterDelaysBySpecies'], delayUpdates?: HuntDelayUpdate[]): HuntConfig {
    const config = this.normHunt(input);
    // SPEC-08/09：校准会传空更新列表。只要提供现代列表，同传的旧托管表不能覆盖已保存策略。
    return applyHuntDelayUpdates({ ...config, delay: this.hunt.delay, delaySpecies: this.hunt.delaySpecies,
      delaysBySpecies: this.hunt.delaysBySpecies,
      starterDelaysBySpecies: { ...this.hunt.starterDelaysBySpecies, ...(delayUpdates === undefined ? updates : {}) },
    }, (delayUpdates ?? []).map((update) => ({ ...update, delay: displayDelay(update.delay) })));
  }

  // 两个任务共用设备和眼睛模板的补齐入口。提示项始终可见，避免将选择回显误作桌面端检查结果。
  // SPEC-38：定点与御三家在测种前自动寻找眼睛，没有模板只提醒。小卡比兽仍须先有模板。
  private commonPreflight(configId: string, autoEye = false): PreflightItem[] {
    const { video, easycon } = this.devices;
    const videoReady = video.status === 'connected';
    const controllerReady = easycon.status === 'connected';
    const config = this.seedConfigs.find((item) => item.id === configId);
    return [
      // 出片时不出现样例字样；平时留着，免得把样例的检查结果当成真的。
      ...(this.filming ? [] : [{ id: 'sample', group: 'target' as const, label: '样例说明', status: 'warn' as const, required: false, why: '样例仅演示操作，实际检查以桌面端为准' }]),
      check({ id: 'video', group: 'device', label: '视频源', ok: videoReady, why: '视频源未就绪，或已更换', fix: { kind: 'connectVideo' } }),
      check({ id: 'easycon', group: 'device', label: '伊机控', ok: controllerReady, why: '伊机控未就绪，或已更换', fix: { kind: 'connectEasyCon' } }),
      check({ id: 'seedConfig', group: 'seed', label: '测种配置', ok: !!config?.hasTemplate, required: !(autoEye && config && !config.hasTemplate),
        why: autoEye && config ? AUTO_EYE : '尚无眼睛模板，或当前画面不可用', fix: { kind: 'editSeedConfig', configId } }),
    ];
  }

  private huntPreflight(c: HuntConfig): PreflightItem[] {
    const starter = c.starterAuto && isStarter(c.target.species);
    const delay = displayDelay(huntDelay(c, starter));
    const items: PreflightItem[] = [
      check({ id: 'target', group: 'target', label: '目标宝可梦', ok: !!c.target.species && c.target.groups.length > 0,
        why: c.target.species ? '请至少设定一组目标条件' : '请选择定点宝可梦', fix: { kind: 'addTarget' } }),
      check({ id: 'parameters', group: 'target', label: '运行参数', ok: true, why: '' }),
      { ...check({ id: 'delay', group: 'target', label: 'delay 策略', ok: true, why: '' }), delay },
      ...this.commonPreflight(starter ? 'config_starter.json' : c.seedConfigId, true),
    ];
    if (c.start === 'correction') {
      const seed = c.existingSeed;
      items.push(check({ id: 'existingSeed', group: 'seed', label: '已有 Seed', ok: !!(seed?.seed0 && seed.seed1), why: '请填写已有 Seed，且不可全为零', fix: { kind: 'enterSeed' } }));
    }
    const ocr = check({ id: 'ocr', group: 'ocr', label: 'OCR 引擎', ok: true, why: '' });
    if (starter) {
      items.push(ocr);
      return items;
    }
    const s = c.scripts;
    items.push(
      // SPEC-40/41/43：能由程序完成的测种、过帧、撞闪，不选脚本即由程序完成。
      isAuto('seed', c) ? check({ id: 'seed', group: 'script', label: '测种脚本', ok: true, why: '' }) : scriptSelection('seed', '测种脚本', s.seed, c.start === 'script'),
      isAuto('shiny', c) ? check({ id: 'shiny', group: 'script', label: '撞闪脚本', ok: true, why: '' }) : scriptSelection('shiny', '撞闪脚本', s.shiny, true),
      isAuto('advance', c) ? check({ id: 'advance', group: 'script', label: '过帧脚本', ok: true, why: '' }) : scriptSelection('advance', '过帧脚本', s.advance),
      autoReverse(c) ? check({ id: 'reverse', group: 'script', label: '捕捉反查脚本', ok: true, why: '' }) : scriptSelection('reverse', '捕捉反查脚本', s.reverse),
    );
    // SPEC-03：展开过场选择后，缺配置时定位到下拉框，已有配置缺模板时定位到编辑卡。
    if (s.transition && c.transitionReserve > 0) {
      const transition = this.seedConfigs.find((config) => config.kind === 'transition' && config.id === c.transitionConfigId);
      items.push(scriptSelection('transition', '过场脚本', s.transition), check({
        id: 'transitionConfig', group: 'seed', label: '过场后的测种配置', ok: !!transition?.hasTemplate,
        required: !(transition && !transition.hasTemplate), why: transition ? AUTO_EYE : '尚无眼睛模板，或当前画面不可用', fix: transition ? { kind: 'editSeedConfig', configId: transition.id } : undefined,
      }));
    }
    if (c.escapeContinue) items.push(scriptSelection('escape', '逃跑脚本', s.escape));
    items.push(check({ id: 'syncMode', group: 'target', label: '队首', ok: true, why: '' }));
    if (huntShinyThreshold(c, false) > 0 || s.reverse || autoReverse(c)) items.push(ocr);
    return items;
  }

  private tidPreflight(c: TidConfig): PreflightItem[] {
    return [
      check({ id: 'targets', group: 'target', label: '目标号码', ok: c.targets.length > 0, why: '请至少设定一个目标号码（0 至 999999）', fix: { kind: 'addTarget' } }),
      check({ id: 'parameters', group: 'target', label: '运行参数', ok: true, why: '' }),
      ...this.commonPreflight(c.seedConfigId),
      // SPEC-33：从脚本起步而未选脚本时用内置开局，与网关一样另列 OCR 一项。
      ...(c.start === 'script' && !c.scripts.seed
        ? [check({ id: 'ocr', group: 'ocr', label: 'OCR 引擎', ok: true, why: '' }), check({ id: 'tidSeed', group: 'script', label: '测种脚本', ok: true, why: '' })]
        : [scriptSelection('tidSeed', '测种脚本', c.scripts.seed, c.start === 'script')]),
      // SPEC-35：未选取名脚本时检查主角与名字；样例只核对字数，网关另核对拼音写法。
      c.scripts.naming ? scriptSelection('tidNaming', '取名脚本', c.scripts.naming, true) : check({
        id: 'tidNaming', group: 'script', label: '主角与名字', why: '请填写一至六个汉字的名字和逐字拼音', fix: { kind: 'pickScript', slot: 'tidNaming' },
        ok: !!c.trainer && c.trainer.name.length > 0 && c.trainer.name.length <= 6 && c.trainer.pinyin.trim().split(/\s+/).length === c.trainer.name.length,
      }),
      // SPEC-37：命中后接着刷御三家时，先确认已保存的定点设置可用。
      ...(!c.scripts.naming && c.starterAfter ? [check({
        id: 'starterAfter', group: 'target', label: '接着刷御三家', ok: this.hunt.starterAuto && [387, 390, 393].includes(this.hunt.target.species), why: '请先在自动定点选定御三家，并打开「御三家全自动」',
      })] : []),
    ];
  }

  /** SPEC-39：与网关同一套项目，同一个原因只列一次；没有视频源时不再说眼睛模板。 */
  private autoPreflight(c: FullAutoConfig): PreflightItem[] {
    const tid = c.mode === 'both' || c.mode === 'tid', starter = c.mode === 'both' || c.mode === 'starter', common = this.commonPreflight('config_munchlax.json'), video = common.find((i) => i.id === 'video')!.status === 'ok';
    if (c.mode === 'park') {
      const { species, groups } = c.park.target, save = this.saves.saves.find(({ id }) => id === this.saves.active)!, conflict = versionConflict(species, save.version);
      return [
        check({ id: 'target', group: 'target', label: '宝可梦条件', ok: isParkSpecies(species) && groups.length > 0 && !conflict, why: conflict ?? '请至少设定一组目标条件', fix: { kind: 'addTarget' } }),
        check({ id: 'parameters', group: 'target', label: '轮数与判闪', ok: huntShinyThreshold(this.hunt, false) > 0, why: '判闪已关闭，请先在「定点乱数」把判闪阈值调到 0 以上' }),
        check({ id: 'delay', group: 'target', label: 'delay', ok: true, why: '' }),
        ...common.filter((i) => i.id !== 'seedConfig'),
        check({ id: 'ocr', group: 'ocr', label: 'OCR 引擎', ok: true, why: '' }),
        check({ id: 'reverseOcr', group: 'ocr', label: '能力页识别区域', ok: true, why: '' }),
      ];
    }
    const template = !!this.seedConfigs.find((i) => i.id === 'config_munchlax.json')?.hasTemplate, name = c.trainer.name.trim(), sound = c.trainer.pinyin.trim().split(/\s+/).filter(Boolean);
    const why = !name ? '尚未填写主角名字' : [...name].length > 6 ? '名字最多 6 个字' : !/^[\u3400-\u9fff]+$/.test(name) ? '名字仅支持汉字'
      : sound.length !== [...name].length ? `${[...name].length} 个字应填 ${[...name].length} 段拼音` : sound.some((x) => !/^[a-z]{1,6}$/.test(x)) ? '拼音只能用小写字母，逐字以空格隔开' : '';
    return [
      ...(tid ? [
        check({ id: 'targets', group: 'target', label: '目标号码', ok: c.targets.length > 0, why: '请至少设定一个目标号码（0 至 999999）', fix: { kind: 'addTarget' } }),
        check({ id: 'parameters', group: 'target', label: '号码轮数', ok: true, why: '' }),
      ] : []),
      ...common.filter((i) => i.id !== 'seedConfig'),
      ...(tid && (video || !template) ? [check({ id: 'seedConfig', group: 'seed', label: '小卡比兽眼睛', ok: template, why: '缺少眼睛模板，请在「TID 乱数」的测种配置中截取', fix: { kind: 'editSeedConfig', configId: 'config_munchlax.json' } })] : []),
      check({ id: 'ocr', group: 'ocr', label: 'OCR 引擎', ok: true, why: '' }),
      ...(tid ? [check({ id: 'tidNaming', group: 'script', label: '主角与名字', ok: !why, why, fix: { kind: 'pickScript', slot: 'tidNaming' } })] : []),
      ...(starter ? [
        check({ id: 'starter.target', group: 'target', label: '御三家条件', ok: c.starter.groups.length > 0, why: '请至少设定一组目标条件', fix: { kind: 'addTarget' } }),
        check({ id: 'starter.delay', group: 'target', label: '御三家 delay', ok: c.starterDelay < 78, why: '御三家 delay 须小于 78 帧' }),
      ] : []),
    ];
  }

  private refreshPreflight() {
    this.emit({ type: 'preflight', task: 'hunt', items: this.huntPreflight(this.hunt) });
    this.emit({ type: 'preflight', task: 'tid', items: this.tidPreflight(this.tid) });
  }

  // ───────────── 静态场景回放 ─────────────
  setPhase(phase: Phase, attempt?: number, of?: number, label?: string) {
    if (!this.run) return;
    this.run.phase = phase;
    this.emit({ type: 'phase', runId: this.run.runId, round: this.run.round, phase, label: label ?? (this.run.kind === 'tid' ? TID_STAGE_TEXT[phase] : undefined) ?? STAGE_TEXT[phase] ?? PHASE_LABEL[phase], attempt, of });
  }
  newRound(round: number, kind: TaskKind, species: number, delay: number, startedAt = Date.now()): RoundSummary {
    // SPEC-02/31：普通定点沿用等待场景的 36 帧，手动启动和回放共用同一条时间轴。
    return { runId: this.run!.runId, round, startedAt, kind, outcome: 'running',
      frozen: { delay, strategy: 'fixed', species, scriptWaitFrames: kind === 'hunt' ? 36 : 0,
        ...(kind === 'tid' ? {} : { target: structuredClone(this.hunt.target), shinyThresholdSec: huntShinyThreshold(this.hunt, kind === 'starter') }) },
      candidateCount: 0, warnings: [], researchCount: 0 };
  }
  updateRound(patch: Partial<RoundSummary>) {
    if (!this.run) return;
    // SPEC-09：只在本轮首次收到实际 Delay 时留存读数，不因后续进度或清除历史重新生成。
    if (patch.actualDelay !== undefined && this.run.summary.actualDelay === undefined) {
      const { frozen, kind, startedAt } = this.run.summary;
      const starter = kind === 'starter', same = this.delaySamples.filter((row) => row.species === frozen.species && row.starter === starter);
      this.delaySamples.push({ species: frozen.species, starter, round: Math.max(0, ...same.map((row) => row.round)) + 1, at: startedAt, value: patch.actualDelay });
    }
    Object.assign(this.run.summary, patch);
    const index = this.rounds.findIndex((item) => item.runId === this.run!.runId && item.round === this.run!.round);
    if (index >= 0) this.rounds[index] = { ...this.run.summary };
    this.emit({ type: 'round.updated', summary: { ...this.run.summary } });
  }
  beginRound(summary: RoundSummary) {
    this.run!.summary = summary;
    this.rounds.push({ ...summary });
    this.emit({ type: 'round.started', summary: { ...summary } });
  }
  /** 场景回放的候选，见 `samplePool`。记录内的 ID 按轮次唯一（SPEC-LOOP）。 */
  fixtureCandidates(species: number, count: number, base: number, round: number): Candidate[] {
    const save = this.saves.saves.find(({ id }) => id === this.saves.active) ?? DEFAULT_SAVES.saves[0];
    return samplePool(species, this.hunt.target.groups, count, base, round, save).map((row) => ({ ...row, id: `${round}:${row.adv}` }));
  }
  private startHuntRun(runId: string) {
    const starter = this.hunt.starterAuto && isStarter(this.hunt.target.species);
    const kind: TaskKind = starter ? 'starter' : 'hunt';
    if (this.directed?.(kind, runId)) return;
    const species = this.hunt.target.species;
    this.run = { runId, kind, round: 1, phase: 'idle', startPoint: this.hunt.start, summary: null as never };
    this.emit({ type: 'run.started', runId, kind, startPoint: this.hunt.start, loop: this.hunt.loop, startedAt: Date.now() });
    // 手动启动只进入捕获画面，保持到用户停止；不根据表单推演判闪、历史或后续轮次。
    this.beginRound(this.newRound(1, kind, species, huntDelay(this.hunt, starter).nextEstimate));
    this.showCapture();
  }
  // ───────────── 全自动回放 ─────────────
  // SPEC-39：演示号码落空一轮、再命中、接着刷御三家。时间已压缩，数值都是样例。
  private openAuto(runId: string, kind: TaskKind, c: FullAutoConfig, round = 1, startedAt = Date.now()) {
    this.run = { runId, kind, round, phase: 'idle', startPoint: kind === 'tid' ? c.start : 'script', summary: null as never };
    this.emit({ type: 'run.started', runId, kind, startPoint: this.run.startPoint, loop: kind === 'tid' ? c.tidLoop : kind === 'hunt' ? c.park.loop : c.starterLoop, startedAt, fullAuto: c.mode });
  }
  private autoRound(c: FullAutoConfig, round: number, startedAt = Date.now()) {
    const run = this.run!, tid = run.kind === 'tid', target = run.kind === 'hunt' ? c.park.target : c.starter;
    const delay = tid ? c.tidDelay : run.kind === 'hunt' ? c.park.delays[target.species] ?? 100 : c.starterDelay;
    run.round = round;
    this.beginRound({ ...this.newRound(round, run.kind, tid ? 0 : target.species, delay, startedAt), ...(!tid && { frozen: { delay, strategy: 'fixed', species: target.species, scriptWaitFrames: 0, target: structuredClone(target), shinyThresholdSec: 5 } }) });
  }
  /** 搜索选中目标：号码写进本轮 ID 表，精灵发出锁定的候选。 */
  private autoLock(c: FullAutoConfig, adv: number) {
    const run = this.run!, key = `${run.runId}:${run.round}`;
    if (run.kind === 'tid') {
      const display = c.targets[0] ?? 123456;
      this.tidTables.set(key, { runId: run.runId, round: run.round, rows: [{ adv, tid: 45632, sid: 16387, tsv: 3873, display, elapsedMs: null }], targets: new Set([display]), matches: [adv] });
      return this.updateRound({ candidateCount: 1, lockedAdv: adv });
    }
    const target = run.kind === 'hunt' ? c.park.target : c.starter, save = this.saves.saves.find(({ id }) => id === this.saves.active) ?? DEFAULT_SAVES.saves[0];
    const row = { ...samplePool(target.species, target.groups, 1, adv, run.round, save)[0], id: `${run.round}:${adv}`, adv };
    this.candidates.set(key, [row]);
    this.updateRound({ candidateCount: 1, lockedAdv: adv });
    this.emit({ type: 'target.locked', runId: run.runId, round: run.round, candidate: row, researched: false });
  }
  private autoCapture(total: number, then: () => void, done = 0) {
    const run = this.run!;
    if (!done) this.setPhase('capture', undefined, undefined, `记录 ${total} 次眨眼`);
    this.emit({ type: 'capture.progress', runId: run.runId, round: run.round, mode: run.kind === 'tid' ? 'tid' : 'seed', done, total });
    this.after(90, () => (done >= total ? then() : this.autoCapture(total, then, done + 1)));
  }
  private autoWait(phase: Phase, label: string, trigger: number, target: number, then: () => void, at = trigger - 60) {
    if (at === trigger - 60) this.setPhase(phase, undefined, undefined, label);
    this.showProgress({ currentAdv: at, baseAdv: 0, targetAdv: target, triggerAdv: trigger, etaMs: (trigger - at) * 100 });
    this.after(100, () => (at >= trigger ? then() : this.autoWait(phase, label, trigger, target, then, at + 1)));
  }
  private autoNaming(c: FullAutoConfig, late: number) {
    const run = this.run!, targetAdv = 240, triggerAdv = targetAdv - c.tidDelay, targetTid = c.targets[0] ?? 123456, readTid = late ? 654321 : targetTid;
    this.emit({ type: 'progress.clear', runId: run.runId });
    this.emit({ type: 'naming.result', result: { runId: run.runId, round: run.round, status: 'done', targetTid, targetAdv, triggerAdv, actualAdv: triggerAdv, waitedMs: 6000, readTid, landedAdv: late ? targetAdv + late : null } });
    this.updateRound({ outcome: 'named', endedAt: Date.now() });
    this.tl('result', late ? `号码与目标不符：游戏显示 ${tid6(readTid)}，晚了 ${late} 帧` : '号码与目标一致');
  }
  private endAuto(code: StopReport['code'], title: string, detail: string, phase: Phase, suggestions: StopReport['suggestions'] = []) {
    const { runId, round } = this.run!;
    this.finishRun({ runId, round, phase, code, title, detail, evidence: [], candidateIds: [], suggestions, inputsStopped: true, ...(code === 'completed' && { outcome: 'named' as const }) });
  }
  private playAutoTid(runId: string, c: FullAutoConfig, round = 1) {
    if (round === 1) this.openAuto(runId, 'tid', c);
    this.autoRound(c, round);
    const once = c.start === 'capture' || c.tidLoop.kind === 'once';
    const seeded = () => this.autoCapture(64, () => {
      this.tl('result', '测种成功，起点 Adv 0。');
      this.setPhase('search');
      this.after(700, () => this.autoLock(c, 240));
      this.after(700, () => this.autoWait('waitTrigger', '等待触发帧', 240 - c.tidDelay, 240, () => {
        this.setPhase('naming', undefined, undefined, '选择主角并取名');
        this.after(3000, () => {
          const late = round === 1 ? 4 : 0;
          this.autoNaming(c, late);
          if (late && !once) return void this.playAutoTid(runId, c, round + 1);
          this.endAuto('completed', late ? '号码与目标不符' : '号码与目标一致', '', 'naming');
          if (!late && c.mode === 'both') this.after(900, () => { const next = rid(); this.prepareRun(next, 'starter', { start: 'script', loop: c.starterLoop }, () => this.playAutoStarter(next, c), c.mode); });
        });
      }));
    });
    if (c.start === 'capture') return seeded();
    this.setPhase('seedScript', undefined, undefined, round > 1 ? '删除上一轮存档并重新打开游戏' : '从桌面打开游戏');
    this.after(3000, seeded);
  }
  private playAutoStarter(runId: string, c: FullAutoConfig, round = 1) {
    if (round === 1) this.openAuto(runId, 'starter', c);
    this.autoRound(c, round);
    this.setPhase('seedScript', undefined, undefined, '读回湖口存档，推进到测种的对话');
    this.after(2500, () => this.autoCapture(40, () => {
      this.tl('result', '测种成功，起点 Adv 0。');
      this.autoLock(c, 400 + c.starterDelay);
      this.autoWait('starterDialog', '停留于博士对话', 400, 400 + c.starterDelay, () => {
        this.emit({ type: 'progress.clear', runId });
        this.setPhase('ocr');
        this.after(2500, () => {
          const hit = round > 1 || c.starterLoop.kind === 'once';
          this.updateRound({ outcome: hit ? 'shiny' : 'notShiny', endedAt: Date.now(), ...(!hit && { actualDelay: c.starterDelay + 2 }) });
          if (hit) this.endAuto('starterShiny', '疑似出闪', '战斗按钮出现得比平时晚。', 'ocr'); else this.playAutoStarter(runId, c, round + 1);
        });
      });
    }));
  }
  /** 玫瑰公园：第一轮没闪，反查得出 delay 并存下；第二轮用新 delay 出闪。 */
  private playAutoPark(runId: string, c: FullAutoConfig, round = 1) {
    if (round === 1) this.openAuto(runId, 'hunt', c);
    this.autoRound(c, round);
    this.setPhase('seedScript', undefined, undefined, '重开游戏，回到存档处');
    this.after(2500, () => this.autoCapture(40, () => {
      this.tl('result', '测种成功，起点 Adv 0。');
      this.autoLock(c, 472);
      this.setPhase('advance', undefined, undefined, '翻图鉴推进帧数');
      this.after(2500, () => this.autoWait('waitTrigger', '退出放大，等待触发帧', 400, 472, () => {
        this.emit({ type: 'progress.clear', runId });
        this.setPhase('ocr');
        this.after(2000, () => {
          if (round > 1 || c.park.loop.kind === 'once') { this.updateRound({ outcome: 'shiny', endedAt: Date.now() }); return this.endAuto('shinyFound', '疑似出闪', '两段对话的间隔比平时长。', 'ocr'); }
          this.setPhase('reverse', undefined, undefined, '捕捉宝可梦，打开训练家笔记');
          this.after(3000, () => {
            const { species } = c.park.target;
            this.saveParkDelay(species, 72);
            this.updateRound({ outcome: 'notShiny', endedAt: Date.now(), actualDelay: 72 });
            this.emit({ type: 'delay.estimate', species, starter: false, nextEstimate: 72, reason: 'fixed' });
            this.playAutoPark(runId, { ...c, park: structuredClone(this.auto.park) }, round + 1);
          });
        });
      }));
    }));
  }
  private saveParkDelay(species: number, delay: number) {
    this.auto = { ...this.auto, park: { ...this.auto.park, delays: { ...this.auto.park.delays, [species]: delay } } };
  }
  /** 直接摆出一个画面，供核对界面。 */
  private autoScene(scene: SceneId) {
    const c = this.auto, now = Date.now(), min = 60_000;
    this.refreshPreflight();
    if (scene === 'autoSetup') return;
    if (scene === 'autoPark' || scene === 'autoParkHit') {
      const save = this.saves.saves.find(({ id }) => id === this.saves.active)!;
      save.version = 'SP';
      this.auto = { ...c, mode: 'park' };
      this.openAuto('RA1', 'hunt', this.auto, 1, now - 14 * min);
      this.autoRound(this.auto, 1, now - 14 * min);
      this.autoLock(this.auto, 472);
      this.saveParkDelay(249, 72);
      this.updateRound({ outcome: 'notShiny', endedAt: now - 6 * min, actualDelay: 72 });
      this.autoRound(this.auto, 2, now - 6 * min);
      this.autoLock(this.auto, 472);
      if (scene === 'autoParkHit') { this.setPhase('ocr'); this.updateRound({ outcome: 'shiny', endedAt: now }); return this.endAuto('shinyFound', '疑似出闪', '两段对话的间隔比平时长。', 'ocr'); }
      return this.setPhase('advance', undefined, undefined, '翻图鉴推进帧数');
    }
    const tidUntil = (rounds: number) => {
      this.openAuto('RA1', 'tid', c, 1, now - 46 * min);
      for (let round = 1; round < rounds; round += 1) { this.autoRound(c, round, now - (46 - round * 5) * min); this.autoNaming(c, round === 1 ? 4 : 2); }
      this.autoRound(c, rounds, now - 9 * min);
      this.autoLock(c, 240);
    };
    if (scene === 'autoMiss') { this.auto = { ...c, mode: 'tid', tidLoop: { kind: 'once' } }; this.openAuto('RA1', 'tid', this.auto, 1, now - 6 * min); this.autoRound(this.auto, 1, now - 6 * min); this.autoLock(this.auto, 240); this.setPhase('naming'); this.autoNaming(this.auto, 4); return this.endAuto('completed', '号码与目标不符', '', 'naming'); }
    tidUntil(3);
    if (scene === 'autoTid') { this.setPhase('waitTrigger', undefined, undefined, '等待触发帧'); this.tl('result', '测种成功，起点 Adv 0。'); return this.showProgress({ currentAdv: 78, baseAdv: 0, targetAdv: 240, triggerAdv: 240 - c.tidDelay, etaMs: 44_000 }); }
    if (scene === 'autoError') { this.setPhase('naming', undefined, undefined, '选择主角并取名'); this.updateRound({ outcome: 'scriptError', endedAt: now }); return this.endAuto('scriptError', '脚本执行失败', '拼音 yu 的候选已翻到最后，没有找到“雨”', 'naming'); }
    this.setPhase('naming');
    this.autoNaming(c, 0);
    this.endAuto('completed', '号码与目标一致', '', 'naming');
    this.openAuto('RA2', 'starter', c, 1, now - 8 * min);
    this.autoRound(c, 1, now - 8 * min);
    this.autoLock(c, 400 + c.starterDelay);
    this.updateRound({ outcome: 'notShiny', endedAt: now - 5 * min, actualDelay: c.starterDelay + 2 });
    this.autoRound(c, 2, now - 5 * min);
    if (scene === 'autoHit') { this.autoLock(c, 400 + c.starterDelay); this.setPhase('ocr'); this.updateRound({ outcome: 'shiny', endedAt: now }); return this.endAuto('starterShiny', '疑似出闪', '战斗按钮出现得比平时晚。', 'ocr'); }
    this.setPhase('capture', undefined, undefined, '记录 40 次眨眼');
    this.emit({ type: 'capture.progress', runId: 'RA2', round: 2, mode: 'seed', done: 23, total: 40 });
  }
  private showCapture() {
    this.setPhase('capture');
    this.emit({ type: 'capture.progress', runId: this.run!.runId, round: this.run!.round, mode: 'seed', done: 17, total: 40 });
  }
  showProgress(values: Omit<Progress, 'at' | 'runId' | 'round'>) {
    if (!this.run) return;
    this.run.progress = { ...values, at: Date.now(), runId: this.run.runId, round: this.run.round };
    this.emit({ type: 'progress', progress: this.run.progress });
  }
  /** SPEC-02: 仅在定点等待场景手动回放下一条固定进度，Adv 单位为帧，剩余时间以毫秒计。 */
  replayWaitingProgress() {
    if (this.run?.kind === 'hunt' && this.run.phase === 'waitTrigger') {
      this.showProgress({ currentAdv: 2260, baseAdv: 0, targetAdv: 2485, triggerAdv: 2369, etaMs: 54000, targetEtaMs: 111700 });
    }
  }
  finishRun(report: StopReport) {
    if (!this.run) return;
    this.clearRunTimers();
    // 与正式后端停机收尾的顺序一致：先清目标和进度，再报停机。
    this.emit({ type: 'target.cleared', runId: this.run.runId, round: this.run.round });
    this.emit({ type: 'progress.clear', runId: this.run.runId });
    this.run.phase = 'idle';
    this.emit({ type: 'run.stopped', report });
    this.run = null;
    this.announceActivity();
    this.pushOverlay();
  }
  private stopRun(by: 'user' | 'system') {
    if (!this.run || this.run.stopping) return;
    this.run.stopping = true;
    const run = this.run;
    this.emit({ type: 'run.stopping', runId: run.runId, by });
    this.emit({ type: 'run.releasing', runId: run.runId });
    this.clearRunTimers();
    this.after(100, () => {
      if (this.run !== run) return;
      this.updateRound({ outcome: 'stopped', endedAt: Date.now() });
      this.finishRun({ runId: run.runId, round: run.round, phase: run.phase, code: 'user', title: run.kind === 'tid' ? 'TID 任务已停止' : '定点任务已停止', detail: '运行已取消', evidence: [], candidateIds: [], suggestions: [] });
    });
  }

  // ───────────── TID 静态表 ─────────────
  /** 目标号码 000123 恰在此对 Seed 的 Adv 157。 */
  tidSeed: [string, string] = ['95A74698209C935D', '4FC98DC36EBBDFBE'];
  tidTables = new Map<string, { runId: string; round: number; rows: TidRow[]; targets: Set<number>; matches: number[] }>();
  /** 浏览器样例最多推算前两万帧，数量足够翻页；完整范围由 Rust 网关负责。 */
  private tidTable(seed: [string, string], range: number, targets: Set<number>, measuredAt?: number, anchor = 0) {
    const rows = sampleTidRows(seed, Math.min(range + 1, 20_000), anchor, measuredAt);
    return { rows, targets, matches: rows.filter((row) => targets.has(row.display)).map((row) => row.adv) };
  }
  computeTid(runId: string, round: number) {
    const table = this.tidTable(this.tidSeed, 511, new Set(this.tid.targets.length ? this.tid.targets : [123]));
    this.tidTables.set(`${runId}:${round}`, { runId, round, ...table });
  }
  private generateTidTable(query: Commands['tid.table.generate']['req']) {
    const tableId = 'T' + rid();
    const table = this.tidTable([query.seed0, query.seed1], query.range, new Set(query.targets ?? []), query.measuredAt, query.adv ?? 0);
    this.independentTables.clear();
    this.independentTables.set(tableId, table);
    return { tableId, total: table.rows.length, matches: table.matches, matchCount: table.matches.length, targetAdv: table.matches[0] };
  }
  private pageTidTable(query: Commands['tid.rows']['req']) {
    const saved = query.tableId ? this.independentTables.get(query.tableId) : this.tidTables.get(`${query.runId}:${query.round}`);
    if (!saved) {
      if (query.tableId) throw new Error('ID 表已失效，请重新生成。');
      return { total: 0, rows: [] };
    }
    let rows = saved.rows;
    if (query.onlyTargets) rows = rows.filter((row) => saved.targets.has(row.display));
    if (query.sort) {
      const { key, dir } = query.sort;
      rows = [...rows].sort((a, b) => ((a[key] ?? -1) - (b[key] ?? -1)) * dir || a.adv - b.adv);
    }
    const q = query.findPrefix?.trim();
    const index = query.targetAdv !== undefined ? rows.findIndex((row) => row.adv === query.targetAdv)
      : q ? rows.findIndex((row) => [row.adv, row.tid, row.sid, row.tsv, tid6(row.display)].some((value) => String(value).startsWith(q))) : -1;
    return { total: rows.length, rows: rows.slice(query.offset, query.offset + query.limit), foundIndex: index < 0 ? undefined : index };
  }
  private startTidRun(runId: string, config: TidConfig) {
    if (this.directed?.('tid', runId)) return;
    // SPEC-22：准备期间另外保存参数不改变已受理任务的起点、轮次和 Delay。
    this.run = { runId, kind: 'tid', round: 1, phase: 'idle', startPoint: config.start, summary: null as never };
    this.emit({ type: 'run.started', runId, kind: 'tid', startPoint: config.start, loop: config.loop, startedAt: Date.now() });
    this.run.round = 1;
    this.beginRound({ ...this.newRound(1, 'tid', 0, config.delay), seed0: this.tidSeed[0], seed1: this.tidSeed[1] });
    this.setPhase('waitTrigger');
    this.computeTid(runId, 1);
    const table = this.tidTables.get(`${runId}:1`)!;
    this.updateRound({ candidateCount: table.matches.length, lockedAdv: table.matches[0] ?? 0 });
    this.emit({ type: 'tid.rows', runId, round: 1, total: table.rows.length, matches: table.matches });
  }

  // ───────────── 场景回放 ─────────────
  applyScene(scene: SceneId) {
    this.clearRunTimers();
    this.preparing = undefined;
    this.run = null;
    this.timeline = [];
    this.rounds = [];
    this.delaySamples = [];
    this.candidates.clear();
    this.tidTables.clear();
    this.emit({ type: 'progress.clear', runId: '*' });
    const now = Date.now();
    if (scene.startsWith('auto')) return this.autoScene(scene);
    if (scene === 'setup' || scene === 'fresh') {
      if (scene === 'fresh') {
        this.devices.video = { status: 'disconnected' };
        this.devices.easycon = { status: 'disconnected' };
        this.emit({ type: 'devices', devices: this.devices });
      }
      this.refreshPreflight();
      return;
    }
    if (scene === 'tid' || scene === 'tidDone') {
      const runId = 'R7T2Q';
      this.run = { runId, kind: 'tid', round: 2, phase: 'waitTrigger', startPoint: 'script', summary: null as never };
      this.emit({ type: 'run.started', runId, kind: 'tid', startPoint: 'script', loop: this.tid.loop, startedAt: now - 9 * 60_000 });
      this.run.round = 1;
      this.beginRound({ ...this.newRound(1, 'tid', 0, this.tid.delay, now - 9 * 60_000), outcome: 'noCandidate', endedAt: now - 5 * 60_000, seed0: '1B0F3C9A7E2D4410', seed1: '9C3E02B7A1D5F688' });
      this.run.round = 2;
      this.computeTid(runId, 2);
      this.beginRound({ ...this.newRound(2, 'tid', 0, this.tid.delay, now - 5 * 60_000), seed0: this.tidSeed[0], seed1: this.tidSeed[1] });
      this.emit({ type: 'phase', runId, round: 2, phase: 'waitTrigger', label: PHASE_LABEL.waitTrigger });
      const table = this.tidTables.get(`${runId}:2`)!;
      const target = table.matches[0] ?? 0;
      this.updateRound({ lockedAdv: target, candidateCount: table.matches.length });
      this.emit({ type: 'tid.rows', runId, round: 2, total: table.rows.length, matches: table.matches });
      if (scene === 'tid') this.showProgress({ baseAdv: 0, currentAdv: target - this.tid.delay - 14, targetAdv: target, triggerAdv: target - this.tid.delay, etaMs: 104_633 });
      if (scene === 'tidDone') {
        const row = table.rows.find((entry) => entry.adv === target)!;
        const result: NamingResult = { runId, round: 2, status: 'done', targetTid: row.display, targetAdv: target, triggerAdv: target - this.tid.delay, actualAdv: target - this.tid.delay + 1, waitedMs: 6288 };
        this.emit({ type: 'naming.result', result });
        this.updateRound({ outcome: 'named', endedAt: now });
        this.finishRun({ runId, round: 2, phase: 'naming', code: 'completed', outcome: 'named', title: '取名脚本已执行完毕', detail: '请于游戏内核对训练家卡片上的号码。', inputsStopped: true,
          evidence: [{ label: '目标号码', value: tid6(row.display) }, { label: '目标 Adv', value: String(target) }, { label: '触发 Adv', value: String(target - this.tid.delay) }], candidateIds: [], suggestions: [] });
      }
      return;
    }
    const starter = scene === 'starter' || scene === 'starterUnknown';
    this.hunt = starter
      ? { ...this.hunt, target: { species: 387, groups: [{ shiny: 'either' }] }, starterAuto: true }
      : { ...this.hunt, target: { species: 493, groups: [{ shiny: 'either', natures: ['胆小'] }, { shiny: 'square', natures: ['内敛'] }] }, starterAuto: false, shinyThresholdSec: 5, scripts: { ...this.hunt.scripts, shiny: '阿尔宙斯.txt' } };
    const species = this.hunt.target.species;
    const kind: TaskKind = starter ? 'starter' : 'hunt';
    const runId = starter ? 'R5S8K' : 'R3M9A';
    const t0 = now - 31 * 60_000;
    this.run = { runId, kind, round: 4, phase: 'idle', startPoint: 'script', summary: null as never };
    this.emit({ type: 'run.started', runId, kind, startPoint: 'script', loop: this.hunt.loop, startedAt: t0 });
    for (let round = 1; round <= 3; round++) {
      this.run.round = round;
      const outcome: RoundSummary['outcome'] = round === 2 && !starter ? 'noCandidate' : round === 1 && starter ? 'starterMissed' : 'notShiny';
      const summary = { ...this.newRound(round, kind, species, starter ? 66 : 78 + round - 1, t0 + round * 9 * 60_000), outcome, endedAt: t0 + round * 9 * 60_000 + 8 * 60_000, warnings: outcome === 'starterMissed' ? ['已错过选择时机'] : [] };
      this.beginRound(summary);
      const rows = outcome === 'noCandidate' ? [] : this.fixtureCandidates(species, 12 + round, 1200, round);
      this.candidates.set(`${runId}:${round}`, rows);
      this.updateRound({ seed0: 'E4C1A9077B2D53F0', seed1: '19A0BC77D3E2F481', candidateCount: rows.length, lockedAdv: rows[3]?.adv, actualDelay: outcome === 'notShiny' ? summary.frozen.delay + 1 : undefined });
    }
    this.run.round = 4;
    if (scene === 'capture') {
      this.beginRound(this.newRound(4, kind, species, 80));
      this.showCapture();
      return;
    }
    const rows = this.fixtureCandidates(species, 12, 2000, 4);
    this.beginRound({ ...this.newRound(4, kind, species, starter ? 67 : 80, now - 4 * 60_000), seed0: 'E4C1A9077B2D53F0', seed1: '19A0BC77D3E2F481' });
    this.candidates.set(`${runId}:4`, rows);
    this.updateRound({ candidateCount: rows.length, lockedAdv: rows[5].adv, researchCount: starter ? 0 : 1 });
    if (scene === 'guard') {
      // SPEC-12: 反查命中第 1 组的闪光与胆小，不能保留等待场景第 2 组的条件徽标。
      rows[5] = { ...rows[5], nature: '胆小', matchedGroups: [0], tags: ['locked'] };
    }
    this.emit({ type: 'target.locked', runId, round: 4, candidate: rows[5], researched: !starter });
    if (scene === 'waiting') {
      this.setPhase('waitTrigger');
      this.showProgress({ currentAdv: 2180, baseAdv: 0, targetAdv: 2485, triggerAdv: 2369, etaMs: 94000, targetEtaMs: 151700 });
      this.tl('warn', `已错过第 ${rows[1].adv} 帧的目标，继续搜索同一 Seed`);
    } else if (scene === 'shiny') {
      // 过了触发帧：撞闪脚本运行期间只保留到达触发帧时的最后一份进度，由前端倒数到目标。
      this.setPhase('shiny');
      this.showProgress({ currentAdv: 2369, baseAdv: 0, targetAdv: 2485, triggerAdv: 2369, etaMs: 0, targetEtaMs: 57700 });
    } else if (scene === 'ocr') {
      this.setPhase('ocr');
    } else if (scene === 'guard') {
      this.setPhase('reverse');
      // SPEC-19：反查追加到本轮快照，不能改写同 Adv 的锁定行。生产唯一证据只标 unique。
      const rowId = `reverse:0:${rows[5].adv}`;
      const ref = { snapshotId: `${runId}:4:sample`, rowId };
      const id = `4:${rowId}`;
      rows.push({ ...rows[5], ...ref, id, source: 'reverse', tags: ['unique'] });
      this.updateRound({ outcome: 'reverseGuard', endedAt: now, candidateCount: rows.length });
      this.log('hunt', '反查唯一匹配为闪光，自动流程已停止', 'warn');
      this.finishRun({ runId, round: 4, phase: 'reverse', code: 'reverseGuard', title: '反查唯一匹配为闪光', detail: '自动流程已停止。请于游戏内确认，并核对判闪阈值。', inputsStopped: true, evidence: [], candidateIds: [id], candidateRefs: [ref], suggestions: [] });
    } else if (scene === 'starter') {
      this.setPhase('starterDialog', undefined, undefined, '停留于博士对话，等待目标前 200 帧');
      this.showProgress({ currentAdv: 2230, baseAdv: 1, targetAdv: 2485, triggerAdv: 2418, etaMs: 35400 });
    } else if (scene === 'starterUnknown') {
      this.updateRound({ outcome: 'unknown', endedAt: now });
      this.finishRun({ runId, round: 4, phase: 'starterDialog', code: 'starterUnknown', title: '未能完成自动判闪', detail: '请核对当前游戏画面。', inputsStopped: true, evidence: [], candidateIds: [], suggestions: [] });
    }
  }

  // ───────────── 定点数据（离线） ─────────────
  private staticGenerate(q: Commands['static.generate']['req']['query']) {
    const jobId = 'J' + rid();
    const profile: AppliedStaticProfile = { version: q.profile?.version ?? 'BD', tid: q.profile?.tid ?? 12345, sid: q.profile?.sid ?? 54321, pid: q.pid?.toUpperCase() };
    const rows: StaticRow[] = [], work = sampleStatic(q, profile), step = 40_000;
    const job: { rows: StaticRow[]; appliedProfile: AppliedStaticProfile; scanned: number; range: number; done: boolean; cancelled?: boolean } = {
      rows, appliedProfile: profile, scanned: 0, range: work.total, done: false,
    };
    this.staticJobs.set(jobId, job);
    // 与网关一样分段推算、逐段上报；第一段立即给出，小范围一次就算完。
    const scan = (from: number) => {
      this.staticTimers.delete(jobId);
      if (this.disposed || job.done || job.cancelled) return;
      for (const row of work.scan(from, step)) rows.push(row);
      const scanned = Math.min(work.total, from + step);
      job.scanned = scanned;
      job.done = scanned >= work.total || !!job.cancelled;
      this.emit({ type: 'static.progress', jobId, scanned, range: work.total, matched: rows.length, done: job.done, cancelled: job.cancelled, appliedProfile: profile });
      if (!job.done && !this.disposed) {
        const timer = globalThis.setTimeout(() => scan(from + step), 16);
        this.staticTimers.set(jobId, timer);
      }
    };
    scan(0);
    return jobId;
  }
  private staticPage(jobId: string, offset: number, limit: number, sort?: { key: string; dir: 1 | -1 }, findPrefix?: string) {
    const job = this.staticJobs.get(jobId);
    if (!job) return { jobId, total: 0, scanned: 0, rows: [], offset };
    let rows = [...job.rows];
    if (sort) {
      const value = (row: StaticRow) => sort.key === 'ivsum' ? row.ivs.reduce((a, b) => a + b, 0) : sort.key.startsWith('iv') ? row.ivs[+sort.key.slice(2)] : (row as any)[sort.key];
      rows.sort((a, b) => (value(a) > value(b) ? 1 : value(a) < value(b) ? -1 : a.adv - b.adv) * sort.dir);
    }
    const foundIndex = findPrefix ? rows.findIndex((row) => String(row.adv).startsWith(findPrefix) || row.pid.startsWith(findPrefix.toUpperCase()) || row.ec.startsWith(findPrefix.toUpperCase())) : undefined;
    return { jobId, total: rows.length, scanned: rows.length, rows: rows.slice(offset, offset + limit), offset, foundIndex, appliedProfile: job.appliedProfile };
  }
  private staticExport(jobId: string, format: 'csv' | 'txt') {
    const job = this.staticJobs.get(jobId);
    if (!job) return { path: '', rows: 0 };
    const sep = format === 'csv' ? ',' : '\t';
    const lines = [['Adv', '异色', '性格', '个性', 'HP', '攻击', '防御', '特攻', '特防', '速度', '特性', '性别', 'EC', 'PID', '身高', '体重'].join(sep), ...job.rows.map((row) => [row.adv, row.shiny, row.nature, row.characteristic, ...row.ivs, row.ability, row.gender, row.ec, row.pid, row.height, row.weight].join(sep))];
    const path = `定点候选_${spName(job.rows[0]?.species ?? 0)}_${job.rows.length}条.${format}`;
    downloadText(path, lines.join('\r\n'));
    return { path, rows: job.rows.length };
  }

  // ───────────── 手动测种 ─────────────
  /** 导演接手后，手动测种与校正逐次眨眼回放；`fail` 表示演到末尾求解失败。平时为空，直接给出结果。 */
  manualTake: { fail?: boolean } | null = null;
  private manualCapture(mode: CaptureMode, test: boolean, seedPair?: [string, string], onePk = true) {
    if (this.manualRunning) throw new Error('已有任务正在运行，请停止后重试。');
    if (!test) this.toggleManualLive(false);
    const take = test ? null : this.manualTake, total = mode === 'tid' ? 64 : mode === 'correction' ? (take && !onePk ? 7 : 20) : 40;
    this.emit({ type: 'capture.progress', done: 0, total, mode, test });
    const blink = (done: number): number => this.after(blinkWait(done, total), () => {
      if (done < total) { this.emit({ type: 'capture.progress', done: done + 1, total, mode, test }); this.manualRunning!.id = blink(done + 1); return; }
      if (!take?.fail) { finish(); return; }
      this.manualRunning = null;
      this.emit({ type: 'capture.result', mode, test, ok: false, message: mode === 'correction' ? '未能在校正范围内找到当前帧' : '眨眼求解失败：记录前后不符，可能有漏记或误记' });
    });
    const finish = () => {
      this.manualRunning = null;
      const [seed0, seed1] = seedPair ?? (mode === 'tid' ? this.tidSeed : ['52894F4C57C832DD', 'FB09215F46310E06']);
      const adv = mode === 'correction' ? 48213 : 0;
      const measuredAt = Date.now();
      this.recordRecentSeed([seed0, seed1], test ? 'probe' : 'manual');
      this.emit({ type: 'capture.progress', done: total, total, mode, test });
      this.emit({ type: 'capture.result', mode, test, ok: true, seed0, seed1, adv, measuredAt, message: mode === 'correction' ? `校正完成，当前 Adv ${adv}` : '已求得 Seed' });
      if (!test) { this.accepted = { mode, seed0, seed1, adv, measuredAt }; this.toggleManualLive(true); }
    };
    this.manualRunning = { id: take ? blink(0) : this.after(120, finish), mode, test };
  }
  private recordRecentSeed([seed0, seed1]: [string, string], source: LastSuccessfulSeed['source']) {
    this.lastSuccessfulSeed = { seed0, seed1, source };
    this.lastSeed = [seed0, seed1];
    this.emit({ type: 'capture.lastSuccessfulSeed', lastSuccessfulSeed: this.lastSuccessfulSeed });
  }
  private toggleManualLive(active: boolean) {
    this.manualLive = active && !!this.accepted;
    if (!this.accepted) return;
    this.emit({ type: 'capture.live', ...this.accepted, active: this.manualLive });
    if (this.manualTake && this.manualLive) this.tickManual(this.accepted);
  }
  /** 回放时让手动走表逐帧推进，状态按同一颗 Seed 推算，与网关一致。 */
  private tickManual(anchor: AcceptedCapture) {
    const rng = new Xorshift128([anchor.seed0, anchor.seed1]);
    let adv = 0;
    const tick = () => {
      if (this.accepted !== anchor || !this.manualLive) return;
      const now = anchor.adv + Math.max(0, Math.floor((Date.now() - anchor.measuredAt) / 1018));
      for (; adv < now; adv += 1) rng.next();
      const [seed0, seed1] = rng.pair();
      this.emit({ type: 'capture.live', ...anchor, adv: now, seed0, seed1, active: true });
      this.after(1018, tick);
    };
    this.after(1018, tick);
  }

  // ───────────── 脚本 ─────────────
  private setScript(s: Partial<ScriptRunState>) {
    this.script = { ...this.script, ...s };
    this.emit({ type: 'script.state', state: { ...this.script } });
  }
  private runScript(path: string, text: string) {
    this.log('script', `开始运行「${path}」`);
    this.claimScript(path, text, true);
    void this.playScript(++this.scriptRun);
  }
  private scriptRun = 0;
  /**
   * 逐行演示脚本走到哪里、等待还剩多久、PRINT 写出什么。脚本由桌面后端执行，这里只认循环、等待、赋值和输出，
   * 其余指令都按一次按键的时长略过，不解释含义。
   */
  private async playScript(run: number) {
    const alive = () => run === this.scriptRun && ['running', 'pausing', 'paused'].includes(this.script.status);
    const values = new Map<string, string>(), loops: { line: number; left: number }[] = [];
    const ms = (word = '') => Number(values.get(word) ?? word) || 0;
    const wait = async (total: number) => {
      const shown = total >= 300;
      // SPEC-LOCK：暂停期间剩余时间冻结，继续后接着数。
      for (let left = total; left > 0 && alive();) {
        if (shown) this.setScript({ waitLeftMs: left });
        const slice = Math.min(left, 100);
        await new Promise<void>((done) => this.after(slice, done));
        if (this.script.status !== 'paused') left -= slice;
      }
      if (shown && alive()) this.setScript({ waitLeftMs: undefined });
    };
    for (let i = 0; alive() && i < this.scriptLines.length; i += 1) {
      const code = this.scriptLines[i].replace(/#.*/, '').trim(), [head, ...rest] = code.split(/[\s,]+/), key = head.toUpperCase();
      if (!code) continue;
      this.setScript({ line: i + 1 });
      if (rest[0] === '=') values.set(head, rest[1]);
      else if (key === 'FOR') loops.push({ line: i, left: rest.length ? ms(rest[0]) : Infinity });
      else if (key === 'PRINT') this.log('script', code.slice(5).trim().replace(/\{(.+?)\}/g, (_, name: string) => values.get(name) ?? name));
      else if (key === 'NEXT') {
        const loop = loops.at(-1);
        await wait(10);
        if (loop && --loop.left > 0) i = loop.line; else loops.pop();
      } else await wait(ms(key === 'WAIT' || /^\d+$/.test(head) ? rest[0] ?? head : rest.at(-1)) || 60);
    }
    if (!alive()) return;
    this.log('script', '脚本运行完毕');
    this.releaseScript();
  }
  /** 占住手柄并把脚本标成运行中。火叶流程没有脚本正文，也不能暂停。 */
  private claimScript(path: string, text: string, canPause: boolean, unverified?: boolean) {
    this.scriptLines = text.split('\n');
    this.setKeyboard(false);
    this.devices.easycon.busyBy = 'editor';
    this.emit({ type: 'devices', devices: { ...this.devices } });
    this.setScript({ status: 'running', canPause, file: path, source: path, line: 1, action: undefined, waitLeftMs: undefined, loop: undefined, error: undefined, unverified });
  }
  private releaseScript() {
    // 与桌面一致：停下以后不再区分是哪种脚本，canPause 恢复为 true。
    this.setScript({ status: 'idle', canPause: true, action: undefined, waitLeftMs: undefined, unverified: undefined });
    this.devices.easycon.busyBy = null;
    this.emit({ type: 'devices', devices: { ...this.devices } });
  }
  /** 逐步放出火叶样例的日志。停止或者又开始了新的一次，剩下的就不放了。 */
  /** 一轮的结果写完后补一条轮次记录，内容取自同一步的日志，与桌面一样写完再通知页面。 */
  private recordFrlg(say: string[], request: FrlgPlanRequest, id: number, last: boolean, unverified?: boolean) {
    const hit = say.map((text) => /^反查 Seed (\w+) \/ (\d+)/.exec(text)).find(Boolean);
    if (!hit) return;
    const runId = `F${id}`, now = Date.now(), round = this.rounds.filter((item) => item.runId === runId).length + 1;
    const grass = request.category === 'Grass';
    this.rounds.push({ ...this.newRound(round, 'hunt', sampleFrlgOptions().species.indexOf(request.pokemon), 0, now - 12_000), runId, kind: 'frlg', endedAt: now,
      outcome: last ? 'stopped' : 'notShiny', candidateCount: 1, frlg: {
        game: request.game, category: request.category, ...(grass && { location: request.location }), targetSeed: '7422', targetAdvances: 25296, ...(unverified && { unverified }),
        retries: 0, detail: last ? say.at(-2)! : '普通个体，已重开下一轮', seed: hit[1], advances: Number(hit[2]),
        ...(grass && { lag: 'clear' }), resultFile: `native-runs/样例/${round > 1 ? `rounds/${round}/` : ''}result.json`,
      } });
    this.emit({ type: 'records.added', runId, round });
  }
  private replayFrlg([beat, ...rest]: FrlgBeat[], id: number, request: FrlgPlanRequest, unverified?: boolean) {
    if (!beat) { this.releaseScript(); return; }
    this.after(beat.wait, () => {
      if (id !== this.frlgReplay || this.script.status !== 'running') return;
      for (const text of beat.say) this.log('frlg', text);
      this.recordFrlg(beat.say, request, id, rest.length < 2, unverified);
      this.replayFrlg(rest, id, request, unverified);
    });
  }
  private recordTimer = 0;
  private record(action: 'start' | 'pause' | 'resume' | 'stop') {
    if (this.disposed) return;
    // SPEC-LOCK/29：无效转换保持原样，自动任务准备、倒计时和收尾期间不得重新接管控制器。
    if (action === 'start' || action === 'resume') {
      if (this.script.recording !== (action === 'start' ? 'off' : 'paused')) return;
      if (this.preparing || this.run || this.devices.easycon.busyBy || this.devices.easycon.status !== 'connected') {
        throw new Error('请先连接伊机控，并待自动脚本结束后再行录制。');
      }
    } else if (this.script.recording === 'off') return;
    clearInterval(this.recordTimer);
    if (action === 'start' || action === 'resume') {
      this.setScript({ recording: 'on' });
      const keys = ['A', 'B', 'LS UP,200', 'X', 'A', 'DOWN', 'A'];
      let i = 0;
      this.recordTimer = window.setInterval(() => {
        this.emit({ type: 'script.recorded', lines: ['WAIT 500', keys[i++ % keys.length]] });
      }, 1600);
    } else if (action === 'pause') this.setScript({ recording: 'paused' });
    else this.setScript({ recording: 'off' });
  }

  // ───────────── 个体值 ─────────────
  private ivCatalog: Promise<ReadonlyArray<readonly [string, ...number[]]>> | undefined;
  private async sampleIvCatalog() {
    this.ivCatalog ??= fetch('./sample/iv-species-bdsp.json').then(async (response) => {
      if (!response.ok) return [];
      return (await response.json()).species ?? [];
    }).catch(() => []);
    return this.ivCatalog;
  }
  private async sampleIvSpecies() {
    const catalog = await this.sampleIvCatalog();
    return catalog.length ? catalog.map(([name], index) => ({ id: index + 1, name })) : [...speciesById].map(([id]) => ({ id, name: spName(id) }));
  }
}
