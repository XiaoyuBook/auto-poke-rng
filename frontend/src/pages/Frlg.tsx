import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import type { FrlgEntry, FrlgOptions, FrlgPackageInfo, FrlgPlan, FrlgPlanRequest, FrlgRunOptions, FrlgRunSupport, FrlgSettings } from '../contract/types';
import { errorText } from '../lib/frames';
import { api, frlgPreparing, frlgRunning, setState, toast, useStore } from '../store';
import { HintIcon, IvCell, NumInput, rowKey, Seg, Sprite, TargetTint, useHoverPin } from '../ui/common';
import { TargetTile, useRunPage } from '../ui/handoff';
import { fmtInt } from '../lib/format';
import { I, Spinner } from '../ui/icons';
import { NATURES, STATS_SHORT } from '../data/game';
import { activeFrlgSave, frlgGameLabel } from '../lib/frlg-saves';
import { useFrlgSaves } from '../ui/Saves';
import { FrlgTargetEditor, GENDER_LABEL, TYPE_LABEL, isWild } from './FrlgTarget';
import './frlg.css';

/** 火红·叶绿一键乱数：选目标、搜方案，再用用户安装的原版 2.0 脚本包生成工程并运行。 */

const ivList = (ivs: FrlgPlan['target']['ivs']) => [ivs.hp, ivs.attack, ivs.defense, ivs.sp_attack, ivs.sp_defense, ivs.speed];

/** 方案个体的闪光分类。 */
const SHINY_RESULT_LABEL: Record<string, string> = { None: '不闪', Star: '星闪', Square: '方闪' };

/**
 * 后端按标准顺序（Hardy … Quirky）返回 25 个英文性格名，与 `data/game.ts` 的中文 `NATURES` 同序，按下标对应。
 * 数量不是 25 时无法确认顺序，保留英文名。提交给后端的值始终是英文名。
 */
export function frlgNatureZh(natures: readonly string[]): Record<string, string> {
  if (natures.length !== NATURES.length) return {};
  return Object.fromEntries(natures.map((name, i) => [name, NATURES[i]]));
}

const DEFAULT_REQUEST: FrlgPlanRequest = {
  game: 'fr_nx', tid: 0, sid: 0, method: 'Static 1', category: 'Legend', location: '', pokemon: 'Mewtwo',
  maxAdvances: 100000, minAdvances: 3000, ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31],
  shiny: 'Star/Square', nature: 'Any', gender: 'Any', ability: 'Any', hiddenType: 'Any', seedMode: null,
  directMode: false, directSeed: null, directAdvances: null,
};
const DEFAULT_OPTIONS: FrlgRunOptions = {
  paralysis: false, falseSwipe: false, continueCaptureAfterShiny: false, homeBufferAdaptiveThreshold: false,
  seedStartupScheme: 0, seedCalibrationScheme: 0, itemRngMode: false, partyEmptySlots: 1, debugLogOutput: 1,
  frameParityScheme: 1, mysteryGiftEnabled: false, recordShinyVideo: false, stopOnNonTargetShiny: true, updatePrecalibration: false,
};

const version = (game: string): 'fr' | 'lg' => (game.startsWith('lg') ? 'lg' : 'fr');
const japanese = (game: string) => game.includes('_jpn_');

/** 日版只有模式 0；切到日版时清掉其他模式，避免隐藏的非零模式进入搜索。 */
export function withGame(request: FrlgPlanRequest, game: string): FrlgPlanRequest {
  const seedMode = japanese(game) && request.seedMode !== 0 ? null : request.seedMode;
  return { ...request, game, seedMode };
}

/** 搜索前按目标预判有效选项（与后端 `run_support` 一致）；搜到方案后以方案返回的为准。 */
export function localRunSupport(request: FrlgPlanRequest, catalog: Pick<FrlgOptions, 'species' | 'captureSpecies'>): FrlgRunSupport {
  const wild = isWild(request.method);
  const id = catalog.species.indexOf(request.pokemon);
  const reason = japanese(request.game) ? '日版目前只支持搜索方案，自动运行（日版御三家模式 10）尚未接入' : null;
  return { canRun: reason === null, reason, captureOptions: wild || catalog.captureSpecies.includes(id), itemRngMode: wild };
}

/** 开关「指定 Seed 与帧数」：三节形态筛选在直连模式下隐藏且不适用，一并清掉；帧数从界面显示的值开始，不留 null。 */
export function withDirectMode(request: FrlgPlanRequest, directMode: boolean): FrlgPlanRequest {
  if (!directMode) return { ...request, directMode };
  return { ...request, directMode, dunsparceThreeSegment: false, directAdvances: request.directAdvances ?? 0 };
}

const REQUEST_FIELDS = [
  'game', 'tid', 'sid', 'method', 'category', 'location', 'pokemon', 'maxAdvances', 'minAdvances',
  'ivMin', 'ivMax', 'shiny', 'nature', 'gender', 'ability', 'hiddenType', 'initialSeedResultCount',
  'maxIvCombinations', 'seedMode', 'directMode', 'directSeed', 'directAdvances', 'dunsparceThreeSegment',
] as const satisfies ReadonlyArray<keyof FrlgPlanRequest>;

const OPTION_FIELDS = [
  'paralysis', 'falseSwipe', 'continueCaptureAfterShiny', 'homeBufferAdaptiveThreshold',
  'seedStartupScheme', 'seedCalibrationScheme', 'updatePrecalibration',
  'itemRngMode', 'partyEmptySlots', 'debugLogOutput', 'frameParityScheme', 'mysteryGiftEnabled',
  'reverseExpansion', 'togepiSeedReverseFrameHalfWidth', 'recordShinyVideo', 'stopOnNonTargetShiny',
] as const satisfies ReadonlyArray<keyof FrlgRunOptions>;

/** 按已知字段投影搜索请求，剥离旧配置或新版本留下的未知键，避免提交时被后端拒绝（FR-51）。 */
function pickRequest(saved: Partial<FrlgPlanRequest>): Partial<FrlgPlanRequest> {
  const out: Record<string, unknown> = {};
  const source = saved as Record<string, unknown>;
  for (const key of REQUEST_FIELDS) {
    if (Object.prototype.hasOwnProperty.call(source, key) && source[key] !== undefined) out[key] = source[key];
  }
  return out as Partial<FrlgPlanRequest>;
}

/** 按已知字段投影运行选项及嵌套的 `reverseExpansion`，不透传磁盘扩展字段（FR-51）。 */
function pickRunOptions(saved: Partial<FrlgRunOptions>): Partial<FrlgRunOptions> {
  const out: Record<string, unknown> = {};
  const source = saved as Record<string, unknown>;
  for (const key of OPTION_FIELDS) {
    if (!Object.prototype.hasOwnProperty.call(source, key) || source[key] === undefined) continue;
    if (key === 'reverseExpansion' && source[key] !== null && typeof source[key] === 'object' && !Array.isArray(source[key])) {
      const rev = source[key] as Record<string, unknown>;
      const projected: Record<string, unknown> = {};
      for (const field of ['layers', 'seedTolerances', 'frameHalfWidths']) {
        if (Object.prototype.hasOwnProperty.call(rev, field) && rev[field] !== undefined) projected[field] = rev[field];
      }
      out[key] = projected;
    } else {
      out[key] = source[key];
    }
  }
  return out as Partial<FrlgRunOptions>;
}

/** 读回已保存的请求：仅投影已知字段、补齐默认值，去掉界面已不提供的筛选与隐藏后不适用的字段（FR-51）。 */
export function restoredRequest(saved: Partial<FrlgPlanRequest>, shinyFilters: string[]): FrlgPlanRequest {
  const request = { ...DEFAULT_REQUEST, ...pickRequest(saved) };
  // 旧版页面曾把结果分类 None（只要非闪）当作筛选项，现只提供原版的四项。
  if (!shinyFilters.includes(request.shiny)) request.shiny = 'Any';
  if (!isWild(request.method) || request.pokemon !== 'Dunsparce') request.dunsparceThreeSegment = false;
  return request.directMode ? withDirectMode(request, true) : request;
}

/** 读回已保存的运行选项：仅投影当前版本认识的字段（含嵌套对象），磁盘扩展仍由后端保留（FR-51）。 */
export function restoredOptions(saved: Partial<FrlgRunOptions>): FrlgRunOptions {
  return { ...DEFAULT_OPTIONS, ...pickRunOptions(saved) };
}

/** 生成实际提交给后端的请求：剥离未知字段；关闭指定模式时隔离隐藏的直连草稿（FR-51、FR-54）。 */
export function submittedRequest(request: FrlgPlanRequest): FrlgPlanRequest {
  const next = pickRequest(request) as FrlgPlanRequest;
  if (!next.directMode) {
    delete next.directSeed;
    delete next.directAdvances;
  }
  return next;
}

/** 启动判定的输入：方案、脚本包检查、入口、资格检查回执与设备、脚本槽状态。 */
export interface RunCheckInput {
  plan: FrlgPlan | null; pkg: FrlgPackageInfo | null; entry: FrlgEntry; eligibilityKey: string;
  eligibilitySeq?: number;
  eligibility: { seq?: number; key: string; reason: string | null } | null; devicesReady: boolean; running: boolean;
}

/** 启动检查的一项。`ok` 已满足，`missing` 缺项，`pending` 等待回执，`idle` 前面的项满足后才检查。 */
export interface RunCheck {
  id: 'plan' | 'package' | 'eligibility' | 'devices' | 'slot';
  label: string;
  status: 'ok' | 'missing' | 'pending' | 'idle';
  /** 未满足时是阻塞原因，满足时是简短结论 */
  detail: string;
}

/**
 * 启动检查清单，按阻塞顺序排列。底栏清单与启动按钮都用它（R.3）：第一项未满足的原因就是 `runBlocker`。
 * 资格检查还没返回当前序号与组合的结论时算等待，不放行（FR-41、FR-68）。
 */
export function runChecks(input: RunCheckInput): RunCheck[] {
  const { plan, pkg, entry, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running } = input;
  const planCheck: RunCheck = !plan
    ? { id: 'plan', label: '方案', status: 'missing', detail: '先搜索方案' }
    : !plan.runSupport.canRun
      ? { id: 'plan', label: '方案', status: 'missing', detail: plan.runSupport.reason ?? plan.route_support.summary }
      : { id: 'plan', label: '方案', status: 'ok', detail: plan.initial_seed ? `Seed ${plan.initial_seed.seed} · 第 ${plan.initial_seed.advances} 帧` : '可以运行' };
  const entryName = entry === 'formal' ? '正式版' : '时间轴版';
  const pkgCheck: RunCheck = !pkg || pkg.problem
    ? { id: 'package', label: '脚本包', status: 'missing', detail: pkg?.problem ?? '先填写并检查脚本包目录' }
    : entry === 'formal' && !pkg.formal
      ? { id: 'package', label: '脚本包', status: 'missing', detail: '脚本包缺少正式版入口' }
      : entry === 'timeline' && !pkg.timeline
        ? { id: 'package', label: '脚本包', status: 'missing', detail: '脚本包缺少时间轴版入口' }
        : { id: 'package', label: '脚本包', status: 'ok', detail: `${pkg.version ?? '未登记版本'} · ${entryName}` };
  const matched = eligibility?.key === eligibilityKey
    && (eligibilitySeq === undefined || eligibility?.seq === eligibilitySeq);
  const upstreamOk = planCheck.status === 'ok' && pkgCheck.status === 'ok';
  const eligibilityCheck: RunCheck = eligibilityKey && !matched
    ? { id: 'eligibility', label: '脚本包能否运行此方案', status: 'pending', detail: '正在检查脚本包能否运行此方案…' }
    : eligibility?.reason
      ? { id: 'eligibility', label: '脚本包能否运行此方案', status: 'missing', detail: `所选脚本包不能运行此方案：${eligibility.reason}` }
      : upstreamOk
        ? { id: 'eligibility', label: '脚本包能否运行此方案', status: 'ok', detail: '可以运行' }
        : { id: 'eligibility', label: '脚本包能否运行此方案', status: 'idle', detail: '搜到方案并检查脚本包后自动检查' };
  return [
    planCheck,
    pkgCheck,
    eligibilityCheck,
    devicesReady
      ? { id: 'devices', label: '视频源与伊机控', status: 'ok', detail: '已连接' }
      : { id: 'devices', label: '视频源与伊机控', status: 'missing', detail: '先连接视频源和伊机控' },
    running
      ? { id: 'slot', label: '脚本槽', status: 'missing', detail: '已有脚本在运行' }
      : { id: 'slot', label: '脚本槽', status: 'ok', detail: '空闲' },
  ];
}

/** 启动按钮的阻塞原因；空串表示可以启动。取启动检查中第一项缺项或等待的原因。 */
export function runBlocker(input: RunCheckInput): string {
  return runChecks(input).find((check) => check.status === 'missing' || check.status === 'pending')?.detail ?? '';
}

/** 设置保存逐个发出：后一次在前一次返回后才发，保证后端按点击顺序落盘（FR-41）。 */
export function serialSaver(send: (patch: FrlgSettings) => Promise<unknown>, onError: (error: unknown) => void) {
  let tail: Promise<void> = Promise.resolve();
  return (patch: FrlgSettings): Promise<void> => {
    tail = tail.then(() => send(patch)).then(() => {}, onError);
    return tail;
  };
}
const saveSettings = serialSaver(
  (settings) => api().request('frlg.saveSettings', { settings }),
  (error) => toast(`设置未保存：${errorText(error)}`, 'error', 6000),
);

/** 去掉对该方案无效的选项与未知字段，界面隐藏的旧值或磁盘扩展不随运行提交（FR-51）。 */
export function applicableOptions(options: FrlgRunOptions, support: FrlgRunSupport): FrlgRunOptions {
  const next = pickRunOptions(options) as FrlgRunOptions;
  if (!support.captureOptions) { next.paralysis = false; next.falseSwipe = false; }
  if (!support.itemRngMode) next.itemRngMode = false;
  if (!next.itemRngMode) next.partyEmptySlots = 1;
  if (next.mysteryGiftEnabled) next.frameParityScheme = 1;
  return next;
}

/** 启动时提交的是本方案适用的选项，保存的是玩家的完整选择（均仅含已知字段，FR-41、FR-51）。 */
export function startOptions(options: FrlgRunOptions, support: FrlgRunSupport): { run: FrlgRunOptions; saved: FrlgRunOptions } {
  const projected = pickRunOptions(options) as FrlgRunOptions;
  return { run: applicableOptions(projected, support), saved: projected };
}

function Switch({ label, hint, checked, onChange, testId }: { label: string; hint?: string; checked: boolean; onChange: (v: boolean) => void; testId?: string }) {
  return (
    <label className="lrow" data-testid={testId}>
      {rowKey(label, hint)}
      <input className="switch" type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
    </label>
  );
}

export function FrlgPage() {
  const connected = useStore((s) => s.connected);
  const script = useStore((s) => s.script);
  const devices = useStore((s) => s.devices);
  const [options, setOptions] = useState<FrlgOptions | null>(null);
  const [loadError, setLoadError] = useState('');
  const frlgSaves = useFrlgSaves();
  const save = activeFrlgSave(frlgSaves);
  const [request, setRequest] = useState<FrlgPlanRequest>(DEFAULT_REQUEST);
  const [runOptions, setRunOptions] = useState<FrlgRunOptions>(DEFAULT_OPTIONS);
  const [entry, setEntry] = useState<FrlgEntry>('formal');
  const [supervision, setSupervision] = useState(false);
  const [packageDir, setPackageDir] = useState('');
  // FR-68：将包检结果与包检序号存为单一状态（R.1），同目录重查后可触发新一轮资格检查。
  const [pkgState, setPkgState] = useState<{ seq: number; info: FrlgPackageInfo } | null>(null);
  const pkg = pkgState?.info ?? null;
  const [plan, setPlan] = useState<FrlgPlan | null>(null);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState('');
  const preparing = useStore(frlgPreparing);
  const [runError, setRunError] = useState('');
  // 最近一次成功启动的方案快照，切页返回后仍可显示；其他窗口启动的流程没有快照，只显示运行状态。
  const launched = useStore((s) => s.frlgRun);
  const project = launched?.project ?? '';
  const flowRunning = useStore(frlgRunning);
  const [searchOpen, setSearchOpen] = useState(false);
  const [tuneOpen, setTuneOpen] = useState(false);
  const checkPop = useHoverPin();
  const [eligibility, setEligibility] = useState<{ seq: number; key: string; reason: string | null } | null>(null);
  const eligibilityRef = useRef({ key: '', seq: 0 });
  const revision = useRef(0);
  const packageCheck = useRef(0);
  /** 进行中的包检：离开输入框与点「检查」赶在一起时共用同一次请求。 */
  const pendingCheck = useRef<{ dir: string; at: number; result: Promise<FrlgPackageInfo> } | null>(null);
  /** 已保存的设置只在本页第一次读到时填入；重连只刷新选项并作废旧方案，不覆盖正在编辑的草稿。 */
  const restored = useRef(false);
  const packageDirNow = useRef(packageDir);
  packageDirNow.current = packageDir;
  const planningNow = useRef(false);
  planningNow.current = planning;

  useEffect(() => {
    if (!connected) return;
    let active = true;
    // 连接（含重连）后旧方案编号在后端可能已失效：作废方案并让迟到的搜索结果失效（FR-41）。
    revision.current += 1;
    setPlan(null);
    setPlanError('');
    Promise.all([api().request('frlg.options', {}), api().request('frlg.settings', {})]).then(([loaded, settings]) => {
      if (!active) return;
      setOptions(loaded);
      setLoadError('');
      if (restored.current) {
        if (packageDirNow.current.trim()) void checkPackage(packageDirNow.current, () => active);
        return;
      }
      restored.current = true;
      if (settings.request) setRequest(restoredRequest(settings.request, loaded.shinyFilters));
      if (settings.options) setRunOptions(restoredOptions(settings.options));
      if (settings.entry) setEntry(settings.entry);
      if (settings.supervision !== undefined) setSupervision(settings.supervision);
      if (settings.packageDir) {
        setPackageDir(settings.packageDir);
        void checkPackage(settings.packageDir, () => active);
      }
    }).catch((error: unknown) => { if (active) setLoadError(errorText(error)); });
    return () => { active = false; };
  }, [connected]);
  // 离开本页时取消还在进行的搜索，后台不再白算。
  useEffect(() => () => { if (planningNow.current) void api().request('frlg.cancelPlan', {}).catch(() => {}); }, []);

  // 只在明确的操作之后保存：成功启动后保存本次启动用的配置，检查通过后保存脚本包目录。失败要让玩家看到。
  const persist = (patch: FrlgSettings) => { void saveSettings(patch); };

  async function checkPackage(dir: string, alive: () => boolean = () => true, remember = false) {
    const trimmed = dir.trim();
    if (!trimmed) { packageCheck.current += 1; setPkgState(null); return; }
    // 换目录或重复检查时，立即作废旧包检与旧资格并丢弃迟到的旧结果；同一目录的检查还在进行时沿用它，不重复全量包检（FR-68）。
    let check = pendingCheck.current;
    if (!check || check.dir !== trimmed || check.at !== packageCheck.current) {
      const at = ++packageCheck.current;
      setPkgState(null);
      const result = api().request('frlg.package', { packageDir: trimmed }).then(
        (info) => info,
        (error: unknown): FrlgPackageInfo => ({ dir: trimmed, formal: false, timeline: false, libraries: 0, labels: 0, problem: errorText(error) }),
      );
      check = { dir: trimmed, at, result };
      pendingCheck.current = check;
      void result.finally(() => { if (pendingCheck.current === check) pendingCheck.current = null; });
    }
    const info = await check.result;
    if (!alive() || packageCheck.current !== check.at) return;
    setPkgState({ seq: check.at, info });
    if (remember && !info.problem) persist({ packageDir: trimmed });
  }

  const edit = (patch: Partial<FrlgPlanRequest>) => {
    revision.current += 1;
    setPlan(null);
    setPlanError('');
    setRequest((current) => ({ ...current, ...patch }));
  };
  const ver = version(request.game);
  const wild = isWild(request.method);
  const zhSpecies = (name: string) => options?.speciesZh[name] ?? name;

  const natureZh = useMemo(() => frlgNatureZh(options?.natures ?? []), [options]);
  const support = plan?.runSupport ?? (options ? localRunSupport(request, options) : null);

  /** 换存档的游戏：同版本只换键；换版本时保留在新版本里仍存在的目标，否则回到该版本的第一个可选项。 */
  const setGame = (game: string) => {
    const next = version(game);
    const seedMode = withGame(request, game).seedMode;
    if (next === ver) return edit({ game, seedMode });
    if (wild) {
      const rows = options?.wild[next] ?? [];
      const kept = rows.some((row) => row.location === request.location && row.category === request.category
        && row.species.some((id) => options?.species[id] === request.pokemon));
      if (kept) return edit({ game, seedMode });
      const row = rows[0];
      edit({ game, seedMode, location: row?.location ?? '', category: row?.category ?? 'Grass', pokemon: row ? options?.species[row.species[0]] ?? '' : '', ability: 'Any', dunsparceThreeSegment: false });
    } else {
      const targets = options?.statics[next][request.category] ?? [];
      if (targets.includes(request.pokemon)) return edit({ game, seedMode });
      edit({ game, seedMode, pokemon: targets[0] ?? '', ability: 'Any', dunsparceThreeSegment: false });
    }
  };
  // 搜索用的游戏与 ID 取自当前存档：读到或切换存档后写入请求，并像其他修改一样作废旧方案。
  useEffect(() => {
    if (!save || !options) return;
    if (save.game !== request.game) setGame(save.game);
    if (save.tid !== request.tid || save.sid !== request.sid) edit({ tid: save.tid, sid: save.sid });
  }, [save?.game, save?.tid, save?.sid, options, request.game, request.tid, request.sid]);
  const saveSynced = !!save && save.game === request.game && save.tid === request.tid && save.sid === request.sid;

  const search = async () => {
    const at = revision.current;
    setPlanning(true);
    setPlanError('');
    setPlan(null);
    try {
      const result = await api().request('frlg.plan', { request: submittedRequest(request) });
      if (revision.current === at) setPlan(result);
    } catch (error) {
      if (revision.current === at) setPlanError(errorText(error));
    } finally {
      setPlanning(false);
    }
  };
  const cancel = () => { void api().request('frlg.cancelPlan', {}).catch(() => {}); };

  const running = script.status !== 'idle' && script.status !== 'error';
  const devicesReady = devices.easycon.status === 'connected' && devices.video.status === 'connected';
  // 路线支持来自方案；所选脚本包对该方案的运行资格（如脚本自己的搜索下界）另行检查，与启动用同一判定。
  // FR-68：将包检序号纳入组合键，并在组合变更（含 A→B→A）时同步推进检查序号作废旧结果，仅接收本次序号回执。
  const eligibilityKey = plan && pkgState && !pkgState.info.problem
    ? JSON.stringify([plan.planId, pkgState.seq, packageDir.trim(), entry, applicableOptions(runOptions, plan.runSupport)]) : '';
  if (eligibilityRef.current.key !== eligibilityKey) {
    eligibilityRef.current = { key: eligibilityKey, seq: eligibilityRef.current.seq + 1 };
  }
  const eligibilitySeq = eligibilityRef.current.seq;
  useEffect(() => {
    if (!eligibilityKey || !plan) return;
    let active = true;
    const seq = eligibilitySeq;
    api().request('frlg.eligibility', {
      packageDir: packageDir.trim(), entry, request: submittedRequest(request), planId: plan.planId, options: applicableOptions(runOptions, plan.runSupport),
    }).then((result) => {
      if (active && eligibilityRef.current.seq === seq) setEligibility({ seq, key: eligibilityKey, reason: result.canRun ? null : result.reason });
    })
      .catch((error: unknown) => {
        if (active && eligibilityRef.current.seq === seq) setEligibility({ seq, key: eligibilityKey, reason: errorText(error) });
      });
    return () => { active = false; };
  }, [eligibilityKey, eligibilitySeq]);
  const blocker = runBlocker({ plan, pkg, entry, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running });
  const stopping = script.status === 'stopping';
  const start = async () => {
    if (!plan || blocker) return;
    // 请求发出到后端登记准备期之间，侧栏锁住游戏切换，切页返回后也据此保留停止按钮（FR-34、FR-57）。
    const previous = launched;
    setState(() => ({ frlgStarting: true, frlgRun: null }));
    setRunError('');
    const { run: options, saved } = startOptions(runOptions, plan.runSupport);
    const payloadRequest = submittedRequest(request);
    try {
      // 运行沿用搜索得到的方案（按编号），不改写成指定 Seed 重新规划。
      const result = await api().request('frlg.run', {
        packageDir: packageDir.trim(), entry, request: payloadRequest, planId: plan.planId, options, supervision,
      });
      const pokemonKey = plan.target?.pokemon ?? request.pokemon;
      setState(() => ({ frlgRun: { project: result.project, pokemon: zhSpecies(pokemonKey), pokemonKey, seed: plan.initial_seed.seed, advances: plan.initial_seed.advances, entry, save: save?.name ?? '', target: plan.target } }));
      toast('已生成工程并开始运行', 'good');
      persist({ packageDir: packageDir.trim(), request: payloadRequest, options: saved, entry, supervision });
    } catch (error) {
      // 没能启动时，上次生成的工程路径仍然有效，继续显示。
      setState(() => ({ frlgRun: previous }));
      setRunError(errorText(error));
    } finally {
      setState(() => ({ frlgStarting: false }));
    }
  };
  const stop = () => { void api().request('scripts.stop', {}).catch((error: unknown) => toast(errorText(error), 'error')); };
  const opt = (patch: Partial<FrlgRunOptions>) => setRunOptions((current) => ({ ...current, ...patch }));
  const stopControl = (running || preparing) ? (
    <button className="btn danger lg" data-testid="frlg-stop" disabled={stopping} onClick={stop}>
      {stopping ? <><Spinner />正在停止…</> : <><I.stop s={12} />停止</>}
    </button>
  ) : null;

  // FR-57：准备中切页返回，即使选项仍在加载或读取失败，也要保留可点击的停止入口。
  if (loadError) return (
    <div className="page frlg">
      <div className="callout warn" role="alert">读取火红叶绿选项失败：{loadError}</div>
      {stopControl && <div className="row wrap">{stopControl}{preparing && !running && <span className="dim">正在生成工程，停止后不会启动。</span>}</div>}
    </div>
  );
  if (!options) return (
    <div className="page frlg">
      <div className="row dim"><Spinner />读取选项…</div>
      {stopControl && <div className="row wrap">{stopControl}{preparing && !running && <span className="dim">正在生成工程，停止后不会启动。</span>}</div>}
    </div>
  );

  const target = plan?.target;
  const ivs = target ? ivList(target.ivs) : [];
  const targetId = target ? options.species.indexOf(target.pokemon) : -1;
  const checks = runChecks({ plan, pkg, entry, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running });
  const open = checks.filter((check) => check.status === 'missing' || check.status === 'pending');
  const readyCount = checks.filter((check) => check.status === 'ok').length;
  const searchShown = searchOpen || !!request.directMode;
  const searchSummary = request.directMode
    ? `指定 Seed ${request.directSeed || '—'} · 第 ${request.directAdvances ?? 0} 帧`
    : `${request.minAdvances}–${request.maxAdvances} 帧 · Seed 模式${request.seedMode == null ? '自动' : ` ${request.seedMode}`}`;
  const tuneSummary = [
    (runOptions.seedCalibrationScheme ?? 0) === 1 ? '锁定细调' : '原始众数',
    (runOptions.seedStartupScheme ?? 0) === 1 ? '固定 HOME' : 'HOME_BUFFER',
    runOptions.mysteryGiftEnabled || (runOptions.frameParityScheme ?? 1) === 1 ? '菜单修正' : 'F1/F2 修正',
  ].join(' · ');
  // 搜索要等当前存档写入请求，否则会按旧的游戏或 ID 计算。
  const searchBlocked = !request.pokemon ? '先选择目标' : !saveSynced ? '正在读取存档' : '';
  const launchedId = launched ? options.species.indexOf(launched.pokemonKey) : -1;
  const requestId = options.species.indexOf(request.pokemon);
  // 指定 Seed 与帧数时方案没有个体信息（PID 为空），运行页不显示性格与个体值。
  const runTarget = launched?.target?.pid ? launched.target : undefined;
  const wantShiny = !request.directMode && request.shiny !== 'Any';
  // 指定模式没有筛异色；没有方案快照时不知道目标，都按普通配色显示。
  const runShiny = !!runTarget && runTarget.shiny !== 'None';
  // 火叶流程运行时与其他任务共用同一种运行页：左边一条流程，画面和日志在右侧监看栏，停止固定在页首。
  // 脚本页启动的普通脚本不属于这里，配置照常显示，只在页首提示手柄被占用。
  if (flowRunning) return <FrlgRun tint={launchedId > 0 ? launchedId : requestId > 0 ? requestId : undefined} shiny={runShiny}
    tile={launched && (launchedId > 0 ? <TargetTile className="run-tile" id={launchedId} label={launched.pokemon} shiny={runShiny} /> : <span className="run-tile"><I.target s={24} /></span>)}
    title={launched?.pokemon ?? '一键乱数'} meta={launched && <><span>{launched.entry === 'formal' ? '正式版' : '时间轴版'}</span><span>{launched.save}</span></>}
    stopping={stopping} stopControl={stopControl} steps={[
      { key: 'plan', label: '方案', done: true, body: !launched ? <span className="dim">这次运行不是在这里启动的，没有方案信息。</span> : (
        <>
          <div className="step-facts"><span>初始 Seed <b className="mono">{launched.seed}</b></span><span>目标帧 <b className="num">{fmtInt(launched.advances)}</b></span></div>
          {runTarget ? (
            <div className="lockt">
              <p>
                <span className={runShiny ? 'gold' : undefined}>{SHINY_RESULT_LABEL[runTarget.shiny] ?? runTarget.shiny}</span>
                <b>{natureZh[runTarget.nature] ?? runTarget.nature}</b>
                {runTarget.ability && <span>{options.abilityZh[runTarget.ability] ?? runTarget.ability}</span>}
              </p>
              <div className="ivs">{ivList(runTarget.ivs).map((v, i) => <div key={i}><span>{STATS_SHORT[i]}</span><b><IvCell v={v} /></b></div>)}</div>
            </div>
          ) : <p className="dim">按指定的 Seed 与帧数运行，没有搜索到的个体信息。</p>}
        </>
      ) },
      { key: 'project', label: '生成工程', done: true, body: project && <span className="path" title={project}>{project}</span> },
      { key: 'script', label: '运行脚本', done: false, body: (
        <section className="now" data-tour="run-hero">
          <div className="now-h">
            <div className="now-t" aria-live="polite"><h2>{stopping ? '正在停止…' : '正在运行脚本'}</h2><p>流程按毫秒定 Seed，只能停止，不能暂停。停止后手柄归中。</p>{script.file && <p className="path" title={script.file}>{script.file}</p>}</div>
            {script.line !== undefined && <div className="big mono"><small>正在执行的行</small>{script.line}</div>}
          </div>
        </section>
      ) },
    ]} />;
  return (
    <div className="page hunt-cfg frlg-cfg" data-testid="frlg-page">
      <TargetTint id={requestId > 0 ? requestId : undefined} shiny={wantShiny} />
      <div className="page-hero">
        <div className="page-hero-t">
          <h1>一键乱数</h1>
        </div>
      </div>

      {(preparing || running) && (
        <section className="gsec frlg-live" data-testid="frlg-live" aria-live="polite">
          <div className="grp">
            <div className="frlg-live-h">
              <div className="frlg-live-t">
                <b><Spinner s={13} />{stopping ? '正在停止…' : preparing ? '正在生成工程' : '另一个脚本正在运行'}{!preparing && script.file && <span className="frlg-live-name">{script.file}</span>}</b>
                <small className="dim">{preparing ? '停止后不会启动，也不会再向主机发键。' : '脚本结束或停止后才能启动一键乱数。'}</small>
              </div>
            </div>
          </div>
        </section>
      )}

      <div className="cfg-cols">
        <section className="gsec cfg-wide">
          <h2 className="gsec-t">目标<HintIcon>一次搜索一种宝可梦和一组条件，全部满足才算命中。游戏版本、语言、机型与 ID 取自侧栏的当前存档。</HintIcon></h2>
          <FrlgTargetEditor
            options={options}
            request={request}
            ver={ver}
            natureZh={natureZh}
            onChange={edit}
          />
        </section>

        <div className="cfg-col">
          <section className="gsec">
            <h2 className="gsec-t">搜索</h2>
            <div className="grp">
              {/* 低频设置默认收起；打开「指定 Seed 与帧数」时保持展开，玩家能看到正在使用的直连输入。 */}
              <button className="lrow lrow-btn" onClick={() => setSearchOpen(!searchShown)} aria-expanded={searchShown} disabled={!!request.directMode && searchShown} data-testid="frlg-search-fold">
                <span className="lrow-k">搜索范围</span>
                {!searchShown && <span className="lrow-v num">{searchSummary}</span>}
                <I.chevron s={14} className="lrow-chev" style={{ transform: searchShown ? 'rotate(90deg)' : undefined }} />
              </button>
              {searchShown && (
                <div className="grp-sub">
                  <div className="lrow">{rowKey('帧数范围', '原版默认 3000 至 100000。2.0 脚本以目标帧减 100 作为搜索下界，目标帧低于 100 时无法运行。')}
                    <span className="row">
                      <NumInput aria-label="最小帧数" value={request.minAdvances} min={0} max={10000000} width={90} onChange={(minAdvances) => edit({ minAdvances })} />
                      <span className="dim">–</span>
                      <NumInput aria-label="最大帧数" value={request.maxAdvances} min={0} max={10000000} width={90} onChange={(maxAdvances) => edit({ maxAdvances })} />
                    </span>
                  </div>
                  <div className="lrow">{rowKey('Seed 模式', japanese(request.game) ? '日版只有模式 0。' : '自动选启动等待最短的模式。')}
                    <select className="sel soft" aria-label="Seed 模式" value={request.seedMode ?? ''} onChange={(e) => edit({ seedMode: e.target.value === '' ? null : Number(e.target.value) })}>
                      <option value="">自动</option>
                      {(japanese(request.game) ? [0] : [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]).map((mode) => <option key={mode} value={mode}>{mode}</option>)}
                    </select>
                  </div>
                  <Switch label="指定 Seed 与帧数" hint="跳过搜索，直接用已知的初始 Seed 和帧数生成方案。" checked={!!request.directMode} onChange={(directMode) => edit(withDirectMode(request, directMode))} testId="frlg-direct" />
                  {request.directMode && (
                    <div className="lrow">{rowKey('初始 Seed / 帧数')}
                      <span className="row">
                        <input className="inp mono" aria-label="初始 Seed" placeholder="四位十六进制" style={{ width: 90 }} value={request.directSeed ?? ''} onChange={(e) => edit({ directSeed: e.target.value.toUpperCase() })} />
                        <NumInput aria-label="目标帧数" value={request.directAdvances ?? 0} min={0} max={10000000} width={90} onChange={(directAdvances) => edit({ directAdvances })} />
                      </span>
                    </div>
                  )}
                </div>
              )}
            </div>
          </section>

          <section className="gsec">
            <h2 className="gsec-t">
              方案
              {plan && !planning && <button className="btn link sm gsec-aside" data-testid="frlg-plan" disabled={!!searchBlocked} title={searchBlocked || undefined} onClick={search}>重新搜索</button>}
            </h2>
            <div className="grp">
              {planning && (
                <div className="lrow" role="status">
                  <span className="lrow-k"><span className="lrow-l"><Spinner />正在搜索方案…</span></span>
                  <button className="btn sm" onClick={cancel}>取消</button>
                </div>
              )}
              {!plan && !planning && (
                <div className="frlg-empty">
                  <span className="dim">
                    {save ? <>按存档「{save.name}」（{frlgGameLabel(save.game)}）找出最快能到目标的初始 Seed 和帧数。</> : '读取存档后即可搜索。'}
                  </span>
                  <button className="btn primary" data-testid="frlg-plan" disabled={!!searchBlocked} title={searchBlocked || undefined} onClick={search}><I.hunt s={14} />搜索方案</button>
                </div>
              )}
              {planError && <div className="frlg-pad"><div className="callout warn" role="alert">{planError}</div></div>}
              {plan && (
                <div data-testid="frlg-result">
                  <dl className="metrics frlg-metrics">
                    <div className="metric"><dt>初始 Seed</dt><dd className="mono sig">{plan.initial_seed.seed}</dd></div>
                    <div className="metric"><dt>目标帧数</dt><dd className="num gold">{plan.initial_seed.advances}</dd></div>
                    <div className="metric"><dt>Seed 模式</dt><dd className="num">{plan.seedMode ?? '—'}</dd></div>
                    <div className="metric"><dt>预计用时</dt><dd className="mono">{plan.initial_seed.total_time}</dd></div>
                  </dl>
                  {target?.pid && (
                    <>
                      <div className="cand frlg-cand">
                        <b>
                          {targetId > 0 && <span className="frlg-cand-sp"><Sprite id={targetId} size="sm" label={zhSpecies(target.pokemon)} shiny={target.shiny !== 'None'} /></span>}
                          {zhSpecies(target.pokemon)}
                          {target.shiny !== 'None' && <span className="frlg-shiny gold">{target.shiny === 'Square' ? <I.diamond s={10} /> : <I.star s={11} />}{SHINY_RESULT_LABEL[target.shiny] ?? target.shiny}</span>}
                        </b>
                        <small>
                          {[
                            target.level ? `Lv.${target.level}` : '',
                            natureZh[target.nature] ?? target.nature,
                            target.gender ? GENDER_LABEL[target.gender] ?? target.gender : '',
                            target.ability ? options.abilityZh[target.ability] ?? target.ability : '',
                            target.hidden_type ? `觉醒力量 ${TYPE_LABEL[target.hidden_type] ?? target.hidden_type}${target.hidden_power ? ` ${target.hidden_power}` : ''}` : '',
                          ].filter(Boolean).join(' · ')}
                          <span className="frlg-pid"> · PID <b className="mono">{target.pid}</b></span>
                        </small>
                      </div>
                      <div className="ivs" aria-label="个体值">
                        {STATS_SHORT.map((name, i) => (
                          <div key={name}><span>{name}</span><b><span className={ivs[i] === 31 ? 'iv31' : ivs[i] === 0 ? 'iv0' : ''}>{ivs[i]}</span></b></div>
                        ))}
                      </div>
                    </>
                  )}
                  <div className="frlg-pad col" style={{ gap: 6 }}>
                    <div className={'callout ' + (plan.route_support.can_start ? '' : 'warn')}>{plan.route_support.summary}</div>
                    {!plan.runSupport.canRun && plan.runSupport.reason && plan.runSupport.reason !== plan.route_support.summary && <div className="callout warn">{plan.runSupport.reason}</div>}
                    {plan.warnings.map((warning) => <div key={warning} className="dim frlg-note">{warning}</div>)}
                  </div>
                </div>
              )}
            </div>
          </section>
        </div>

        <div className="cfg-col">
          <section className="gsec">
            <h2 className="gsec-t">脚本包</h2>
            <div className={'grp' + (pkg?.problem ? ' missing' : '')}>
              <div className="lrow frlg-pkg">
                {rowKey('目录', '原版 2.0 脚本包（含两个入口、lib 和 ImgLabel）所在目录。')}
                <input className="inp soft" aria-label="脚本包目录" value={packageDir} onChange={(e) => { setPackageDir(e.target.value); packageCheck.current += 1; setPkgState(null); }} onBlur={() => { if (packageDir.trim() !== pkg?.dir) void checkPackage(packageDir); }} placeholder="例如 D:\NS火叶全自动一键乱数2.0" title={packageDir || undefined} />
                <button className="btn sm" onClick={() => void checkPackage(packageDir, () => true, true)}>检查</button>
              </div>
              {pkg && (pkg.problem
                ? <div className="frlg-pad"><div className="callout warn" role="alert">{pkg.problem}</div></div>
                : (
                  <div className="lrow frlg-pkg-ok">
                    <span className="lrow-k"><span className="lrow-l"><I.check s={13} className="good-t" />可以使用</span></span>
                    <span className="lrow-v">{pkg.version ?? '未登记版本'} · {pkg.libraries} 个库 · {pkg.labels} 个标签</span>
                  </div>
                ))}
              {pkg && !pkg.problem && (pkg.warnings ?? []).map((warning) => <div key={warning} className="frlg-pad"><div className="callout warn">{warning}</div></div>)}
            </div>
          </section>

          <section className="gsec">
            <h2 className="gsec-t">运行选项</h2>
            <div className="grp">
              <Switch label="非目标闪光时停止" checked={runOptions.stopOnNonTargetShiny ?? true} onChange={(stopOnNonTargetShiny) => opt({ stopOnNonTargetShiny })} />
              <Switch label="出闪后继续抓捕" checked={!!runOptions.continueCaptureAfterShiny} onChange={(continueCaptureAfterShiny) => opt({ continueCaptureAfterShiny })} />
              <Switch label="出闪自动录像" checked={!!runOptions.recordShinyVideo} onChange={(recordShinyVideo) => opt({ recordShinyVideo })} />
              {support?.captureOptions && <Switch label="麻痹" checked={!!runOptions.paralysis} onChange={(paralysis) => opt({ paralysis })} />}
              {support?.captureOptions && <Switch label="点到为止" checked={!!runOptions.falseSwipe} onChange={(falseSwipe) => opt({ falseSwipe })} />}
              {support?.itemRngMode && <Switch label="道具乱数模式" checked={!!runOptions.itemRngMode} onChange={(itemRngMode) => opt({ itemRngMode })} />}
              {support?.itemRngMode && runOptions.itemRngMode && (
                <div className="lrow">{rowKey('队伍空位', '脚本会保存同样数量的携带道具目标。')}
                  <NumInput aria-label="队伍空位" value={runOptions.partyEmptySlots ?? 1} min={1} max={5} width={64} onChange={(partyEmptySlots) => opt({ partyEmptySlots })} />
                </div>
              )}
              <button className="lrow lrow-btn" onClick={() => setTuneOpen(!tuneOpen)} aria-expanded={tuneOpen} data-testid="frlg-tune-fold">
                <span className="lrow-k">校准与调试</span>
                {!tuneOpen && <span className="lrow-v">{tuneSummary}</span>}
                <I.chevron s={14} className="lrow-chev" style={{ transform: tuneOpen ? 'rotate(90deg)' : undefined }} />
              </button>
              {tuneOpen && (
                <div className="grp-sub">
                  <div className="lrow">{rowKey('Seed 校准方案', '0 为原版 12 轮众数；1 为实验性的锁定细调。')}
                    <Seg value={runOptions.seedCalibrationScheme ?? 0} onChange={(seedCalibrationScheme) => opt({ seedCalibrationScheme })} options={[{ v: 0, l: '原始众数' }, { v: 1, l: '锁定细调' }]} label="Seed 校准方案" />
                  </div>
                  <div className="lrow">{rowKey('Seed 启动方案')}
                    <Seg value={runOptions.seedStartupScheme ?? 0} onChange={(seedStartupScheme) => opt({ seedStartupScheme })} options={[{ v: 0, l: 'HOME_BUFFER' }, { v: 1, l: '固定 HOME' }]} label="Seed 启动方案" />
                  </div>
                  <Switch label="存档已开启神秘礼物" hint="开启后帧奇偶修正只能用菜单方案，预校准的帧修正也单独记录。" checked={!!runOptions.mysteryGiftEnabled} onChange={(mysteryGiftEnabled) => opt(mysteryGiftEnabled ? { mysteryGiftEnabled, frameParityScheme: 1 } : { mysteryGiftEnabled })} />
                  <div className="lrow">{rowKey('帧奇偶修正')}
                    <Seg value={runOptions.mysteryGiftEnabled ? 1 : runOptions.frameParityScheme ?? 1} disabled={!!runOptions.mysteryGiftEnabled} onChange={(frameParityScheme) => opt({ frameParityScheme })} options={[{ v: 0, l: 'F1/F2' }, { v: 1, l: '菜单' }]} label="帧奇偶修正" />
                  </div>
                  <Switch label="HOME_BUFFER 低分自适应" hint="只接受连续稳定的唯一最高分，默认关闭。" checked={!!runOptions.homeBufferAdaptiveThreshold} onChange={(homeBufferAdaptiveThreshold) => opt({ homeBufferAdaptiveThreshold })} />
                  <Switch label="命中后更新预校准" hint="只在完整命中目标后保存，按版本、机型、Seed 模式、启动方案、入口和流程分开记录；帧修正另按帧奇偶方案和神秘礼物分开。" checked={!!runOptions.updatePrecalibration} onChange={(updatePrecalibration) => opt({ updatePrecalibration })} />
                  <Switch label="标签故障保护" hint="识图阶段超时或脚本报告失败时立即停止并归中，默认关闭。" checked={supervision} onChange={setSupervision} />
                  <Switch label="完整调试日志" checked={(runOptions.debugLogOutput ?? 1) === 1} onChange={(on) => opt({ debugLogOutput: on ? 1 : 0 })} />
                </div>
              )}
            </div>
          </section>
        </div>

        {(script.error || runError || (project && !preparing && !running)) && (
          <section className="gsec cfg-wide col" style={{ gap: 6 }}>
            {script.error && <div className="callout warn" role="alert">{script.error.file}:{script.error.line} {script.error.message}</div>}
            {runError && <div className="callout warn" role="alert">{runError}</div>}
            {project && !preparing && !running && <div className="dim mono frlg-project">上次生成的工程：{project}</div>}
          </section>
        )}
      </div>

      {/* 底部操作栏与定点配置一致：左边选运行入口，右边是启动检查与「生成并运行」。清单与按钮共用 runChecks 的判定（R.3）。 */}
      <div className="actionbar hunt-bar frlg-bar" data-testid="frlg-actionbar">
        <div className="ab-opts">
          <Seg label="入口" value={entry} onChange={setEntry} disabled={preparing}
            options={[{ v: 'formal', l: '正式版', tip: '按原版流程运行。' }, { v: 'timeline', l: '时间轴版', tip: '按原版流程运行，另外输出时间轴。' }]} />
        </div>
        <span className="sp" />
        <div className={'ab-check' + (checkPop.open ? ' open' : '')} onPointerEnter={checkPop.show} onPointerLeave={checkPop.hide}
          onFocus={checkPop.show} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) checkPop.hide(); }}>
          <button type="button" className={'ab-check-btn' + (checkPop.pinned ? ' on' : '')} aria-expanded={checkPop.open} aria-controls="frlg-checks" aria-pressed={checkPop.pinned}
            onClick={checkPop.toggle} data-testid="frlg-launch-check">
            {preparing ? (
              <span className="ab-status">
                <span className={'dot ' + (stopping ? 'warn' : 'sig')} />
                <span className="ab-t"><b>{stopping ? '正在停止…' : '正在生成工程'}</b><small>停止后不会启动</small></span>
              </span>
            ) : open.length > 0 ? (
              <span className="blocker" data-testid="frlg-blocker">
                <span className="ab-ic">{open[0].status === 'pending' ? <Spinner s={12} /> : <I.warn s={14} />}</span>
                <span className="ab-t">
                  <b>{open.length === 1 ? `还差 1 项：${open[0].label}` : `还差 ${open.length} 项`}</b>
                  <small>{open[0].detail}</small>
                </span>
              </span>
            ) : (
              <span className="ab-status">
                <span className="dot ok" />
                <span className="ab-t"><b>可以启动</b><small>启动成功后保存本次配置</small></span>
              </span>
            )}
            <I.chevron s={13} className="ab-check-chev" />
          </button>
          <div id="frlg-checks" className="ab-pop" role="dialog" aria-label="启动检查" hidden={!checkPop.open}>
            <div className="ab-pop-h"><b>启动检查</b><span className="dim">{readyCount}/{checks.length} 项就绪</span></div>
            <div className="checks">
              {checks.map((check) => (
                <div className="check" key={check.id} data-status={check.status === 'missing' ? 'missing' : check.status}>
                  <span className="ic">{check.status === 'ok' ? <I.check s={14} className="good-t" /> : check.status === 'pending' ? <Spinner s={13} /> : check.status === 'idle' ? <I.info s={14} className="dim" /> : <I.warn s={14} className="warn-t" />}</span>
                  <span className="t">
                    <span className="ck-l">{check.label}</span>
                    <small className={check.status === 'missing' ? 'issue' : undefined} title={check.detail}>{check.detail}</small>
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>
        <button className="btn primary lg" data-testid="frlg-run" disabled={preparing || !!blocker} title={blocker || undefined} onClick={start}>{preparing ? <Spinner /> : <I.play s={15} />}生成并运行</button>
        {stopControl}
      </div>
    </div>
  );
}

/** 火叶的运行页。流程只有一个脚本，后端不分阶段：前两步在启动前已经完成，之后只知道执行到第几行。 */
function FrlgRun({ tint, shiny, tile, title, meta, stopping, stopControl, steps }: { tint?: number; shiny: boolean; tile: ReactNode; title: string; meta: ReactNode; stopping: boolean; stopControl: ReactNode; steps: Array<{ key: string; label: string; done: boolean; body: ReactNode }> }) {
  useRunPage();
  return (
    <div className="live-page" data-testid="frlg-page">
      <TargetTint id={tint} shiny={shiny} />
      <div className="run-view" data-testid="frlg-live">
        <header className={'run-head' + (stopping ? ' stopping' : '')}>
          <div className="run-head-r">{tile}<div className="run-head-t"><h1>{title}</h1><div className="run-meta">{meta}</div></div>{stopControl}</div>
        </header>
        <ol className="flow" aria-label="本次流程" data-tour="run-timeline">
          {steps.map((s, i) => (
            <li key={s.key} className={'step ' + (s.done ? 'done' : 'cur')} data-step={s.key} data-tour={s.key === 'plan' ? 'run-locked' : undefined}
              aria-current={s.done ? undefined : 'step'} style={{ '--i': i } as CSSProperties}>
              <span className="step-dot" />
              {!s.done && <span className="step-line" aria-hidden="true"><i className="step-pulse" /></span>}
              <div className="step-b">{s.done ? <div className="step-r"><span className="step-l">{s.label}</span><div className="step-v">{s.body}</div></div> : <div className="step-open">{s.body}</div>}</div>
            </li>
          ))}
        </ol>
      </div>
    </div>
  );
}
