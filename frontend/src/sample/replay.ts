import type {
  ActivitySnapshot, AppliedStaticProfile, SearchSnapshot, AcceptedCapture, LastSuccessfulSeed,
  CaptureMode, HuntDelayUpdate, BackendEvent, Candidate, Commands, Devices, HuntConfig, LogEntry,
  LogSource, Level, OcrRegion, Phase, PreflightItem, Progress, RoundSummary, ScriptRunState,
  SeedConfig, StaticRow, StopReport, TidConfig, TidRow, TimelineItem, StartPoint, TaskKind,
  NamingResult, Rect, ImageLabel, FrlgSettings, FrlgPlanRequest,
} from '../contract/types';
import { isStarter, spName, speciesById } from '../data/game';
import { samplePool, sampleStatic, sampleTidRows, Xorshift128 } from './rng';
import { SAMPLE_FRLG_SETTINGS, sampleFrlgOptions, type FrlgBeat } from './frlg';
import { SampleMatcher, type Template } from './match';
import { downloadText, tid6 } from '../lib/format';
import { migrateTarget } from '../lib/target';
import { applyHuntDelayUpdates, huntDelay, huntShinyThreshold, normalizeHuntConfig } from '../lib/hunt';
import { DEFAULT_SAVES } from '../lib/saves';
import { PHASE_LABEL } from '../lib/phase';
import {
  displayDelay, check, scriptSelection, STAGE_TEXT, TID_STAGE_TEXT, blinkWait, type SceneId,
  sampleWorkspacePreferences, samplePreviewPreferences, sampleUpdateSettings, SAMPLE_FRAME,
  EYE_TEMPLATE, rid, createInitialDevices, createSeedConfigs, createInitialHunt, createInitialTid,
  createOcrRegions, createInitialQqNotify, createInitialQqBinding, createSampleLabels,
} from './presets';

type Listener = (e: BackendEvent) => void;

/** 样例实例的状态、订阅和场景回放；请求入口复用同一份实例与计时器。 */
export class SampleReplay {
  private disposed = false;
  /** 制作视频（`?mode=record`）：不写开场日志，也不列样例说明，画面与玩家的软件一致。 */
  filming = false;
  private listeners = new Set<Listener>();
  private logId = 1;
  private tlId = 1;
  protected logs: LogEntry[] = [];
  protected timeline: TimelineItem[] = [];
  protected rounds: RoundSummary[] = [];
  candidates = new Map<string, Candidate[]>(); // key `${runId}:${round}`
  private timers = new Set<number>();

  devices: Devices = createInitialDevices();

  seedConfigs: SeedConfig[] = createSeedConfigs();
  /** 每份配置已保存的模板；草稿模板单独存放，保存配置时才写入 */
  protected templates = new Map<string, Template>();
  protected drafts = new Map<string, Template>();
  protected draftSeq = 1;

  hunt: HuntConfig = createInitialHunt();

  tid: TidConfig = createInitialTid();

  ocrRegions: OcrRegion[] = createOcrRegions();

  protected defaultOcrRegions = structuredClone(this.ocrRegions);
  protected matcher = new SampleMatcher(SAMPLE_FRAME.url, SAMPLE_FRAME.sourceWidth, SAMPLE_FRAME.sourceHeight);
  protected preview: { configId: string; roi: Rect; threshold: number; templateDraftId?: string } | null = null;
  private liveAdv = 0;
  protected preparing?: string;
  /** 导演（`director.ts`）接管启动时由它发事件，返回真表示已经接手。 */
  directed?: (kind: TaskKind, runId: string) => boolean;
  run: null | {
    runId: string; kind: TaskKind; round: number; phase: Phase; startPoint: StartPoint; summary: RoundSummary;
    progress?: Progress; stopping?: boolean;
  } = null;
  protected script: ScriptRunState = { status: 'idle', recording: 'off' };
  protected scriptLines: string[] = [];
  protected savedScripts = new Map<string, string>();
  protected sourceSequence = 0;
  protected snapshot?: Commands['devices.captureSnapshot']['res'];
  protected lastStopReport: StopReport | null = null;
  protected systemNotify = { enabled: false };
  protected qqNotify: Commands['notify.getQqSettings']['res'] = createInitialQqNotify();
  protected qqBinding: Commands['notify.getQqBinding']['res'] = createInitialQqBinding();
  protected preferences: Commands['prefs.get']['res'] = sampleWorkspacePreferences();
  protected previewPreferences = samplePreviewPreferences();
  protected keyboard: Commands['controller.getKeyboard']['res'] = { enabled: false, available: true };
  protected accepted: AcceptedCapture | undefined;
  protected lastSuccessfulSeed: LastSuccessfulSeed | undefined;
  protected manualRunning: { id: number; mode: CaptureMode; test: boolean } | null = null;
  protected manualLive = false;
  protected logSettings = { autoSave: true, logDirectory: '样例日志目录' };
  protected updateSettings = sampleUpdateSettings();
  /** 本次启动还欠一次自动检查，取启动时的开关。与桌面宿主一致，运行中改开关不影响本次启动。 */
  protected startupCheckDue = this.updateSettings.autoCheck;
  protected presets: Commands['static.presets']['res'] = [];
  saves: Commands['saves.get']['res'] = structuredClone(DEFAULT_SAVES) as Commands['saves.get']['res'];
  private independentTables = new Map<string, { rows: TidRow[]; targets: Set<number> }>();
  // SPEC-09/LOOP：样例也要区分轮次记录与反查样本的生命周期，不能按时间戳跨模式划除。
  /** 轮号与真实后端相同，按物种和模式各自从 1 起递增；`at` 为记录时刻，毫秒。 */
  protected delaySamples: { species: number; starter: boolean; round: number; at?: number; value: number; excluded?: boolean }[] = [];
  /** 样例搜图标签：第一份框的是样例画面里的图案，其余名称与坐标取自仓库 script/ImgLabel，模板都从样例画面同位置裁出 */
  protected labels: ImageLabel[] = createSampleLabels();
  protected labelTemplates = new Map<string, Template>();
  protected staticJobs = new Map<string, { rows: StaticRow[]; appliedProfile: AppliedStaticProfile; scanned: number; range: number; done: boolean; cancelled?: boolean }>();
  /** 定点数据分段扫描的独立定时器表，按 jobId 纳管并在 dispose 或 static.cancel 时清理，不与运行定时器混清（R.4）。 */
  protected staticTimers = new Map<string, ReturnType<typeof setTimeout>>();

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
  protected attachLabelTemplate(label: ImageLabel, t: Template) {
    this.labelTemplates.set(label.name, t);
    label.templateUrl = t.url;
    label.templateSize = { w: t.rect.w, h: t.rect.h };
  }
  protected attachTemplate(c: SeedConfig, t: Template) {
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

  protected setKeyboard(enabled: boolean) {
    if (this.keyboard.enabled !== enabled) {
      this.keyboard = { ...this.keyboard, enabled };
      this.emit({ type: 'controller.keyboard', state: this.keyboard });
    }
    return { ...this.keyboard };
  }

  protected announceActivity(runId?: string, preparing = false) {
    const activity: ActivitySnapshot = { busy: Boolean(runId), mode: 'normal', blockers: runId ? [{
      id: runId, kind: preparing ? 'prepare' : 'run', label: preparing ? '正在准备任务' : '正在运行任务',
      stage: preparing ? 'preparing' : 'running', cancellable: true,
    }] : [] };
    this.emit({ type: 'app.activity', activity });
  }

  protected prepareRun(runId: string, kind: TaskKind, config: Pick<HuntConfig | TidConfig, 'start' | 'loop'>, run: () => void) {
    if (this.preparing || this.run) throw new Error('已有任务正在运行，请停止后重试。');
    this.preparing = runId;
    // SPEC-LOCK/29：任务接管时结束手动录制，不把自动脚本或静态回放的按键写入玩家脚本。
    if (this.script.recording !== 'off') this.record('stop');
    this.setKeyboard(false);
    this.announceActivity(runId, true);
    this.emit({ type: 'run.preparing', runId, kind, startPoint: config.start, loop: config.loop, startedAt: Date.now() });
    this.after(350, () => {
      if (this.preparing !== runId) return;
      this.preparing = undefined;
      this.announceActivity(runId);
      run();
    });
  }

  protected recordSnapshots(runId: string, round: number): SearchSnapshot[] {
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
  protected after(ms: number, fn: () => void) {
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

  protected emitFrame() {
    this.emit({ type: 'frame', frame: { frameId: 1, sourceId: this.devices.video.sourceId, ts: Date.now(), ...SAMPLE_FRAME } });
  }

  protected pushOverlay() {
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
  protected frlgSettings: FrlgSettings = structuredClone(SAMPLE_FRLG_SETTINGS);
  protected frlgPlanId = 0;
  protected frlgReplay = 0;
  private lastSeed: [string, string] | null = ['52894F4C57C832DD', 'FB09215F46310E06'];

  protected checkFrame({ frameId, sourceId }: { frameId?: number | string; sourceId?: string }) {
    if (this.devices.video.status !== 'connected' || (frameId !== undefined && String(frameId) !== '1')
      || (sourceId !== undefined && sourceId !== this.devices.video.sourceId)) throw new Error('FRAME_EXPIRED');
  }

  // ───────────── 启动检查 ─────────────
  protected normHunt(input: HuntConfig): HuntConfig {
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
  protected mergeHuntConfig(input: HuntConfig, updates?: HuntConfig['starterDelaysBySpecies'], delayUpdates?: HuntDelayUpdate[]): HuntConfig {
    const config = this.normHunt(input);
    // SPEC-08/09：校准会传空更新列表。只要提供现代列表，同传的旧托管表不能覆盖已保存策略。
    return applyHuntDelayUpdates({ ...config, delay: this.hunt.delay, delaySpecies: this.hunt.delaySpecies,
      delaysBySpecies: this.hunt.delaysBySpecies,
      starterDelaysBySpecies: { ...this.hunt.starterDelaysBySpecies, ...(delayUpdates === undefined ? updates : {}) },
    }, (delayUpdates ?? []).map((update) => ({ ...update, delay: displayDelay(update.delay) })));
  }

  // 两个任务共用设备和眼睛模板的补齐入口。提示项始终可见，避免将选择回显误作桌面端检查结果。
  private commonPreflight(configId: string): PreflightItem[] {
    const { video, easycon } = this.devices;
    const videoReady = video.status === 'connected';
    const controllerReady = easycon.status === 'connected';
    const config = this.seedConfigs.find((item) => item.id === configId);
    return [
      // 出片时不出现样例字样；平时留着，免得把样例的检查结果当成真的。
      ...(this.filming ? [] : [{ id: 'sample', group: 'target' as const, label: '样例说明', status: 'warn' as const, required: false, why: '样例仅演示操作，实际检查以桌面端为准' }]),
      check({ id: 'video', group: 'device', label: '视频源', ok: videoReady, why: '视频源未就绪，或已更换', fix: { kind: 'connectVideo' } }),
      check({ id: 'easycon', group: 'device', label: '伊机控', ok: controllerReady, why: '伊机控未就绪，或已更换', fix: { kind: 'connectEasyCon' } }),
      check({ id: 'seedConfig', group: 'seed', label: '测种配置', ok: !!config?.hasTemplate, why: '尚无眼睛模板，或当前画面不可用', fix: { kind: 'editSeedConfig', configId } }),
    ];
  }

  protected huntPreflight(c: HuntConfig): PreflightItem[] {
    const starter = c.starterAuto && isStarter(c.target.species);
    const delay = displayDelay(huntDelay(c, starter));
    const items: PreflightItem[] = [
      check({ id: 'target', group: 'target', label: '目标宝可梦', ok: !!c.target.species && c.target.groups.length > 0,
        why: c.target.species ? '请至少设定一组目标条件' : '请选择定点宝可梦', fix: { kind: 'addTarget' } }),
      check({ id: 'parameters', group: 'target', label: '运行参数', ok: true, why: '' }),
      { ...check({ id: 'delay', group: 'target', label: 'delay 策略', ok: true, why: '' }), delay },
      ...this.commonPreflight(starter ? 'config_starter.json' : c.seedConfigId),
    ];
    if (c.start === 'correction') {
      const seed = c.existingSeed;
      items.push(check({ id: 'existingSeed', group: 'seed', label: '已有 Seed', ok: !!(seed?.seed0 && seed.seed1), why: '请填写已有 Seed，且不可全为零', fix: { kind: 'enterSeed' } }));
    }
    const ocr = check({ id: 'ocr', group: 'ocr', label: 'OCR 引擎', ok: true, why: '' });
    if (starter) {
      items.push(ocr, check({ id: 'starterScripts', group: 'script', label: '御三家脚本', ok: true, why: '' }));
      return items;
    }
    const s = c.scripts;
    items.push(
      scriptSelection('seed', '测种脚本', s.seed, c.start === 'script'),
      scriptSelection('shiny', '撞闪脚本', s.shiny, true),
      scriptSelection('advance', '过帧脚本', s.advance),
      scriptSelection('reverse', '捕捉反查脚本', s.reverse),
    );
    // SPEC-03：展开过场选择后，缺配置时定位到下拉框，已有配置缺模板时定位到编辑卡。
    if (s.transition && c.transitionReserve > 0) {
      const transition = this.seedConfigs.find((config) => config.kind === 'transition' && config.id === c.transitionConfigId);
      items.push(scriptSelection('transition', '过场脚本', s.transition), check({
        id: 'transitionConfig', group: 'seed', label: '过场后的测种配置', ok: !!transition?.hasTemplate,
        why: '尚无眼睛模板，或当前画面不可用', fix: transition ? { kind: 'editSeedConfig', configId: transition.id } : undefined,
      }));
    }
    if (c.escapeContinue) items.push(scriptSelection('escape', '逃跑脚本', s.escape));
    items.push(check({ id: 'syncMode', group: 'target', label: '队首', ok: true, why: '' }));
    if (huntShinyThreshold(c, false) > 0 || s.reverse) items.push(ocr);
    return items;
  }

  protected tidPreflight(c: TidConfig): PreflightItem[] {
    return [
      check({ id: 'targets', group: 'target', label: '目标号码', ok: c.targets.length > 0, why: '请至少设定一个目标号码（0 至 999999）', fix: { kind: 'addTarget' } }),
      check({ id: 'parameters', group: 'target', label: '运行参数', ok: true, why: '' }),
      ...this.commonPreflight(c.seedConfigId),
      scriptSelection('tidSeed', '测种脚本', c.scripts.seed, c.start === 'script'),
      scriptSelection('tidNaming', '取名脚本', c.scripts.naming, true),
    ];
  }

  protected refreshPreflight() {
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
  protected startHuntRun(runId: string) {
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
  protected stopRun(by: 'user' | 'system') {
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
  protected generateTidTable(query: Commands['tid.table.generate']['req']) {
    const tableId = 'T' + rid();
    const table = this.tidTable([query.seed0, query.seed1], query.range, new Set(query.targets ?? []), query.measuredAt, query.adv ?? 0);
    this.independentTables.clear();
    this.independentTables.set(tableId, table);
    return { tableId, total: table.rows.length, matches: table.matches, matchCount: table.matches.length, targetAdv: table.matches[0] };
  }
  protected pageTidTable(query: Commands['tid.rows']['req']) {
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
  protected startTidRun(runId: string, config: TidConfig) {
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
  protected staticGenerate(q: Commands['static.generate']['req']['query']) {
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
  protected staticPage(jobId: string, offset: number, limit: number, sort?: { key: string; dir: 1 | -1 }, findPrefix?: string) {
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
  protected staticExport(jobId: string, format: 'csv' | 'txt') {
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
  protected manualCapture(mode: CaptureMode, test: boolean, seedPair?: [string, string], onePk = true) {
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
  protected toggleManualLive(active: boolean) {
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
  protected setScript(s: Partial<ScriptRunState>) {
    this.script = { ...this.script, ...s };
    this.emit({ type: 'script.state', state: { ...this.script } });
  }
  protected runScript(path: string, text: string) {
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
  protected claimScript(path: string, text: string, canPause: boolean, unverified?: boolean) {
    this.scriptLines = text.split('\n');
    this.setKeyboard(false);
    this.devices.easycon.busyBy = 'editor';
    this.emit({ type: 'devices', devices: { ...this.devices } });
    this.setScript({ status: 'running', canPause, file: path, source: path, line: 1, action: undefined, waitLeftMs: undefined, loop: undefined, error: undefined, unverified });
  }
  protected releaseScript() {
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
  protected replayFrlg([beat, ...rest]: FrlgBeat[], id: number, request: FrlgPlanRequest, unverified?: boolean) {
    if (!beat) { this.releaseScript(); return; }
    this.after(beat.wait, () => {
      if (id !== this.frlgReplay || this.script.status !== 'running') return;
      for (const text of beat.say) this.log('frlg', text);
      this.recordFrlg(beat.say, request, id, rest.length < 2, unverified);
      this.replayFrlg(rest, id, request, unverified);
    });
  }
  private recordTimer = 0;
  protected record(action: 'start' | 'pause' | 'resume' | 'stop') {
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
  protected async sampleIvCatalog() {
    this.ivCatalog ??= fetch('./sample/iv-species-bdsp.json').then(async (response) => {
      if (!response.ok) return [];
      return (await response.json()).species ?? [];
    }).catch(() => []);
    return this.ivCatalog;
  }
  protected async sampleIvSpecies() {
    const catalog = await this.sampleIvCatalog();
    return catalog.length ? catalog.map(([name], index) => ({ id: index + 1, name })) : [...speciesById].map(([id]) => ({ id, name: spName(id) }));
  }
}
