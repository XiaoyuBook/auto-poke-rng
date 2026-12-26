import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import type { FrlgEntry, FrlgOptions, FrlgPackageInfo, FrlgPlan, FrlgPlanRequest, FrlgRunOptions, FrlgRunSupport, FrlgSettings } from '../contract/types';
import { fileName } from '../lib/format';
import { errorText } from '../lib/frames';
import { frlgSay } from '../lib/frlg-words';
import { api, frlgView, getState, setState, shallow, toast, useStore } from '../store';
import { Spinner } from '../ui/icons';
import { DeskPending } from '../ui/desk';
import { NATURES, spName } from '../data/game';
import { activeFrlgSave, frlgGameLabel } from '../lib/frlg-saves';
import { NO_PROGRESS, readFrlg, sortShiny } from '../lib/frlg-progress';
import { useFrlgSaves } from '../ui/Saves';
import { useSideSlot } from '../ui/handoff';
import { frlgFilterParts, FrlgTargetPanel, isWild, targetPlace } from './FrlgTarget';
import { japanese, ivList, nativeWords, PlanPanel, RunPanel, runWords, SHINY_RESULT_LABEL, type Calibration } from './FrlgPanels';
import { checkNote, FrlgLog, FrlgStage, planWords, rangeWords, type FrlgAct, type FrlgNote, type FrlgTopic, type Word } from './FrlgStage';
import './frlg.css';

/** 火红·叶绿一键乱数：选目标、搜方案，再用用户安装的原版 2.0 脚本包生成工程并运行，或者用本机识图库做原生校准。这里管状态和请求，界面在 `FrlgStage`。 */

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
  plan: FrlgPlan | null; pkg: FrlgPackageInfo | null; entry: FrlgEntry | 'native'; eligibilityKey: string;
  /** 原生校准正在导入识图资源 */
  importing?: boolean;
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
  /** 在哪一项里能解决，缺省按 `id` 判断 */
  at?: FrlgTopic;
}

/**
 * 启动检查清单，按阻塞顺序排列。底栏清单与启动按钮都用它（R.3）：第一项未满足的原因就是 `runBlocker`。
 * 资格检查还没返回当前序号与组合的结论时算等待，不放行（FR-41、FR-68）。
 */
export function runChecks(input: RunCheckInput): RunCheck[] {
  const { plan, pkg, entry, importing, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running } = input;
  const native = entry === 'native';
  const planCheck: RunCheck = !plan
    ? { id: 'plan', label: '方案', status: 'missing', detail: '请先搜索方案' }
    : !plan.runSupport.canRun
      ? { id: 'plan', label: '方案', status: 'missing', detail: frlgSay(plan.runSupport.reason ?? plan.route_support.summary) }
      : { id: 'plan', label: '方案', status: 'ok', detail: plan.initial_seed ? `Seed ${plan.initial_seed.seed}，第 ${plan.initial_seed.advances} 帧` : '可以运行' };
  const entryName = entry === 'formal' ? '正式版' : '时间轴版';
  // 原生校准不用脚本包，识图库是否齐全由资格检查一并回答。
  const pkgCheck: RunCheck = native
    ? importing ? { id: 'package', label: '识图库', status: 'pending', detail: '正在导入识图资源…' } : { id: 'package', label: '识图库', status: 'ok', detail: '采用本机图像' }
    : !pkg || pkg.problem
    ? { id: 'package', label: '脚本包', status: 'missing', detail: pkg?.problem ?? '请填写脚本包目录并加以检查' }
    : entry === 'formal' && !pkg.formal
      ? { id: 'package', label: '脚本包', status: 'missing', detail: '脚本包缺少正式版入口' }
      : entry === 'timeline' && !pkg.timeline
        ? { id: 'package', label: '脚本包', status: 'missing', detail: '脚本包缺少时间轴版入口' }
        : { id: 'package', label: '脚本包', status: 'ok', detail: `${pkg.version ?? '未登记版本'}，${entryName}` };
  const matched = eligibility?.key === eligibilityKey
    && (eligibilitySeq === undefined || eligibility?.seq === eligibilitySeq);
  const upstreamOk = planCheck.status === 'ok' && pkgCheck.status === 'ok';
  const label = native ? '能否原生校准' : '脚本包能否运行此方案';
  const eligibilityCheck: RunCheck = eligibilityKey ? !matched
    ? { id: 'eligibility', label, status: 'pending', detail: native ? '正在检查本机识图库…' : '正在检查脚本包能否运行此方案…' }
    : eligibility?.reason
      ? { id: 'eligibility', label, status: 'missing', at: native ? 'run' : undefined, detail: (native ? '' : '所选脚本包无法运行此方案：') + frlgSay(eligibility.reason) }
      : { id: 'eligibility', label, status: 'ok', detail: '可以运行' }
    : upstreamOk && !native
      ? { id: 'eligibility', label, status: 'ok', detail: '可以运行' }
      : { id: 'eligibility', label, status: native && upstreamOk ? 'pending' : 'idle', detail: !native ? '取得方案并检查脚本包后自动检查' : upstreamOk ? '正在检查本机识图库…' : '取得方案后自动检查' };
  return [
    planCheck,
    pkgCheck,
    eligibilityCheck,
    devicesReady
      ? { id: 'devices', label: '视频源与伊机控', status: 'ok', detail: '已连接' }
      : { id: 'devices', label: '视频源与伊机控', status: 'missing', detail: '请先连接视频源与伊机控' },
    running
      ? { id: 'slot', label: '脚本槽', status: 'missing', detail: '已有脚本正在运行' }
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
  (error) => toast(`设置保存失败：${errorText(error)}`, 'error', 6000),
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

/** 读到哪里了。离开页面再回来接着往下读，太旧的日志被挤掉以后，早先几轮的落点也还在。只有本页写它。 */
let latest = NO_PROGRESS;

export function FrlgPage() {
  // FR-75：换了连接就整页重来，旧连接的资格、方案和在途回执都留在旧的那一份里。
  const session = useStore((s) => s.frlgSession);
  return <FrlgForm key={session} session={session} />;
}

function FrlgForm({ session }: { session: number }) {
  const connected = useStore((s) => s.connected);
  // 剩余等待每秒更新几十次，这里只取会变的几项，免得整页跟着重绘。
  const script = useStore((s) => ({ status: s.script.status, file: s.script.file }), shallow);
  const flowError = useStore((s) => s.frlgError);
  const devices = useStore((s) => s.devices);
  const [options, setOptions] = useState<FrlgOptions | null>(null);
  const [loadError, setLoadError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const frlgSaves = useFrlgSaves();
  const save = activeFrlgSave(frlgSaves);
  // FR-75：离开页面再回来只恢复编辑内容和同连接的方案。包检与资格均重新发出。
  const [draft] = useState(() => getState().frlgDraft);
  const [request, setRequest] = useState<FrlgPlanRequest>(draft?.request ?? DEFAULT_REQUEST);
  const [runOptions, setRunOptions] = useState<FrlgRunOptions>(draft?.runOptions ?? DEFAULT_OPTIONS);
  const [entry, setEntry] = useState<FrlgEntry | 'native'>(draft?.entry ?? 'formal');
  const [calibration, setCalibration] = useState<Calibration>(draft?.calibration ?? 'single');
  /** 识图来源。没改过时为空值，显示脚本包目录；导入成功后清空 */
  const [imageDir, setImageDir] = useState<string | null>(draft?.imageDir ?? null);
  const [importing, setImporting] = useState(false);
  const [imported, setImported] = useState<{ ok: boolean; text: string } | null>(null);
  const [supervision, setSupervision] = useState(draft?.supervision ?? false);
  const [packageDir, setPackageDir] = useState(draft?.packageDir ?? '');
  // FR-68：将包检结果与包检序号存为单一状态（R.1），同目录重查后可触发新一轮资格检查。
  const [pkgState, setPkgState] = useState<{ seq: number; info: FrlgPackageInfo } | null>(null);
  const pkg = pkgState?.info ?? null;
  const [plan, setPlan] = useState<FrlgPlan | null>(draft?.plan ?? null);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState('');
  /** 上次没能启动的原因 */
  const [runError, setRunError] = useState<FrlgNote | null>(null);
  // 最近一次启动的方案快照，切页返回后仍可显示；其他窗口启动的流程没有快照，只显示运行状态。
  const launched = useStore((s) => s.frlgRun), runs = useStore((s) => s.frlgRuns);
  const view = useStore(frlgView);
  // 从点「开始」到跑起来：正在生成工程，或者启动已经成功、运行状态还在路上。这段时间按钮一直是停止。
  const starting = view === 'starting';
  const logs = useStore((s) => s.logs);
  const read = useMemo(() => (latest = readFrlg(latest, logs, launched?.logFrom ?? 0)), [logs, launched?.logFrom]);
  // 右栏从进页面起就是本页的日志，选项还没读完时也一样。等读完再换，右栏会先闪一下带标题的日志，窄窗口里还会晚一拍才出现。
  const side = useSideSlot(), log = side && createPortal(<FrlgLog lines={read.lines} />, side);
  const [topic, setTopic] = useState<FrlgTopic | ''>('');
  const [eligibility, setEligibility] = useState<{ seq: number; key: string; reason: string | null } | null>(null);
  const eligibilityRef = useRef({ key: '', seq: 0 });
  const revision = useRef(0);
  const packageCheck = useRef(0);
  /** 进行中的包检：离开输入框与点「检查」赶在一起时共用同一次请求。 */
  const pendingCheck = useRef<{ dir: string; at: number; result: Promise<FrlgPackageInfo> } | null>(null);
  /** 已保存的设置只在本页第一次读到时填入；重连只刷新选项并作废旧方案，不覆盖正在编辑的草稿。 */
  const restored = useRef(!!draft);
  const packageDirNow = useRef(packageDir);
  packageDirNow.current = packageDir;
  const planningNow = useRef(false);
  planningNow.current = planning;

  /** 页面还开着，回执也还属于这次连接。 */
  const open = useRef(true);
  useEffect(() => { open.current = true; return () => { open.current = false; }; }, []);
  const current = () => getState().frlgSession === session;

  useEffect(() => {
    if (connected && options && current()) {
      setState(() => ({ frlgDraft: { request, runOptions, entry, calibration, imageDir, packageDir, supervision, plan } }));
    }
  }, [session, connected, options, request, runOptions, entry, calibration, imageDir, packageDir, supervision, plan]);

  useEffect(() => {
    // 连接（含重连）后旧方案编号在后端可能已失效：断开就作废方案并让迟到的搜索结果失效（FR-41）。
    revision.current += 1;
    if (!connected) { setPlan(null); return; }
    let active = true;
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
  }, [connected, attempt]);
  // 离开本页时取消还在进行的搜索，后台不再白算。
  useEffect(() => () => { if (planningNow.current && current()) void api().request('frlg.cancelPlan', {}).catch(() => {}); }, []);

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
    if (!alive() || packageCheck.current !== check.at || !current()) return;
    setPkgState({ seq: check.at, info });
    if (remember && !info.problem) persist({ packageDir: trimmed });
  }

  const edit = (patch: Partial<FrlgPlanRequest>) => {
    revision.current += 1;
    setPlan(null);
    setPlanError('');
    setRunError(null);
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
    setTopic('');
    setRunError(null);
    setPlanning(true);
    setPlanError('');
    setPlan(null);
    try {
      const result = await api().request('frlg.plan', { request: submittedRequest(request) });
      if (revision.current === at) setPlan(result);
    } catch (error) {
      if (revision.current === at) setPlanError(frlgSay(errorText(error)));
    } finally {
      setPlanning(false);
    }
  };
  const cancel = () => { void api().request('frlg.cancelPlan', {}).catch(() => {}); };

  const running = script.status !== 'idle' && script.status !== 'error';
  const devicesReady = devices.easycon.status === 'connected' && devices.video.status === 'connected';
  const native = entry === 'native';
  // FR-68：资格检查和启动提交同一份内容。路线支持来自方案；脚本自己的搜索下界、本机识图库是否齐全由资格检查回答。
  const submitted = plan ? {
    request: submittedRequest(request), planId: plan.planId,
    ...(native ? {
      packageDir: '', entry: 'formal' as const, nativeCalibration: true, verifyCalibration: calibration === 'verify', continuousCalibration: calibration === 'continuous',
      options: { recordShinyVideo: !!runOptions.recordShinyVideo, debugLogOutput: runOptions.debugLogOutput ?? 1 },
    } : { packageDir: packageDir.trim(), entry, options: applicableOptions(runOptions, plan.runSupport) }),
  } : null;
  // FR-68：将包检序号纳入组合键，并在组合变更（含 A→B→A）时同步推进检查序号作废旧结果，仅接收本次序号回执。
  // 导入识图资源期间没有键，结束后（含失败）按新序号重查，旧库的回执不会放行新库。
  const eligibilityKey = submitted && (native ? !importing : pkgState && !pkgState.info.problem)
    ? JSON.stringify([native ? 'native' : pkgState?.seq, submitted]) : '';
  if (eligibilityRef.current.key !== eligibilityKey) {
    eligibilityRef.current = { key: eligibilityKey, seq: eligibilityRef.current.seq + 1 };
  }
  const eligibilitySeq = eligibilityRef.current.seq;
  useEffect(() => {
    if (!eligibilityKey || !submitted) return;
    let active = true;
    const seq = eligibilitySeq;
    api().request('frlg.eligibility', submitted).then((result) => {
      if (!active || eligibilityRef.current.seq !== seq) return;
      setEligibility({ seq, key: eligibilityKey, reason: result.canRun ? null : result.reason });
      // 识图库已经能用，来源框就不再默认填脚本包目录；玩家自己填的留着。
      if (native && result.canRun) setImageDir((dir) => dir ?? '');
    })
      .catch((error: unknown) => {
        if (active && eligibilityRef.current.seq === seq) setEligibility({ seq, key: eligibilityKey, reason: errorText(error) });
      });
    return () => { active = false; };
  }, [eligibilityKey, eligibilitySeq]);
  const imagesReady = native && !!eligibilityKey && eligibility?.seq === eligibilitySeq && eligibility.key === eligibilityKey && !eligibility.reason;
  const imagePath = imageDir ?? packageDir;
  const importImages = async () => {
    if (!imagePath.trim() || importing || running || starting) return;
    setImporting(true);
    setImported(null);
    try {
      const result = await api().request('frlg.importImages', { packageDir: imagePath.trim() });
      setImageDir('');
      setImported({ ok: true, text: `已导入 ${result.labels} 个标签，共 ${result.images} 张图像` });
    } catch (error) {
      setImported({ ok: false, text: errorText(error) });
    } finally {
      setImporting(false);
    }
  };
  const exportDiagnostics = async () => {
    try {
      const { file } = await api().request('frlg.exportDiagnostics', {});
      toast(`诊断已导出至日志目录：${file}`, 'good', 6000);
      await api().request('logs.openFolder', {});
    } catch (error) { toast(errorText(error), 'error'); }
  };
  const blocker = runBlocker({ plan, pkg, entry, importing, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running });
  const stopping = script.status === 'stopping';
  const start = async () => {
    if (!plan || !submitted || blocker || starting) return;
    // 请求发出到后端登记准备期之间，侧栏锁住游戏切换，切页返回后也据此保留停止按钮（FR-34、FR-57）。
    const now = getState(), previous = now.frlgRun && { ...now.frlgRun, closed: true };
    const pokemonKey = plan.target?.pokemon ?? request.pokemon;
    const run = {
      project: '', pokemon: zhSpecies(pokemonKey), pokemonKey, seed: plan.initial_seed.seed, advances: plan.initial_seed.advances, entry, save: save?.name ?? '', target: plan.target,
      no: now.frlgRuns + 1, logFrom: now.logs.at(-1)?.id ?? 0, capture: plan.runSupport.captureOptions,
    };
    setTopic('');
    setState(() => ({ frlgStarting: true, frlgRun: run }));
    setRunError(null);
    const { saved } = startOptions(runOptions, plan.runSupport);
    try {
      // 运行沿用搜索得到的方案（按编号），不改写成指定 Seed 重新规划。
      const result = await api().request('frlg.run', { ...submitted, supervision: !native && supervision });
      if (!current()) return;
      // 回执可能晚于运行事件，只补上工程目录，不盖掉期间记下的停止。
      setState((s) => (s.frlgRun?.no === run.no ? { frlgRun: { ...s.frlgRun, project: result.project } } : {}));
      // FR-75：原生校准只保存实际用到的公共选项，脚本包目录和入口属于另外两个入口。
      persist(entry === 'native' ? { request: submitted.request, options: submitted.options } : { packageDir: submitted.packageDir, request: submitted.request, options: saved, entry, supervision });
    } catch (error) {
      if (!current()) return;
      const code = (error as { code?: unknown } | null)?.code;
      // 没能启动时，上次生成的工程路径仍然有效，继续显示。
      setState(() => ({ frlgRun: previous }));
      // 准备期间自己点的停止不当成出错。
      const text = frlgSay(errorText(error));
      setRunError({ text, tone: code === 'STOPPED' ? 'dim' : 'bad' });
      // FR-75：请求发出后离开了本页，原因没有地方写，改用全局提示。
      if (!open.current && code !== 'STOPPED') toast(text, 'error', 6000);
      // 方案在后端已经过期或对不上：留着它只会每次都启动失败，清掉后主按钮就是重新搜索。
      if (code === 'PLAN_EXPIRED' || code === 'PLAN_STALE') setPlan(null);
    } finally {
      if (current()) setState(() => ({ frlgStarting: false }));
    }
  };
  const stop = () => { void api().request('scripts.stop', {}).catch((error: unknown) => toast(errorText(error), 'error')); };
  const close = () => setState((s) => ({ frlgRun: s.frlgRun && { ...s.frlgRun, closed: true } }));
  const opt = (patch: Partial<FrlgRunOptions>) => setRunOptions((current) => ({ ...current, ...patch }));

  // FR-57：准备中切页返回，即使选项仍在加载或读取失败，也要保留可点击的停止入口。
  if (loadError || !options) return (
    <>
      <DeskPending title="一键乱数" what="火红叶绿选项" error={loadError} onRetry={() => { setLoadError(''); setAttempt((value) => value + 1); }}>
        {(running || starting) && (
          <>
            {starting && <span className="dim">正在准备，此时停止则不会启动。</span>}
            <button className="btn danger lg" data-testid="frlg-stop" disabled={stopping} onClick={stop}>{stopping ? <><Spinner />正在停止…</> : '停止'}</button>
          </>
        )}
      </DeskPending>
      {log}
    </>
  );

  const idOf = (name: string) => Math.max(0, options.species.indexOf(name));
  // 搜索要等当前存档写入请求，否则会按旧的游戏或 ID 计算。
  const noSeed = !!request.directMode && !request.directSeed?.trim();
  const searchBlocked = !request.pokemon ? '请先选择目标' : !saveSynced ? '正在读取存档…' : noSeed ? '请先填写初始 Seed' : '';
  const checks = runChecks({ plan, pkg, entry, importing, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running });
  const waiting = checks.find((check) => check.status === 'missing' || check.status === 'pending');
  const target = plan?.target?.pid ? plan.target : undefined;

  // 三句话：目标与条件、方案、运行方式。只有出问题的半句标橙。
  const conds = request.directMode ? [] : frlgFilterParts(request, natureZh, options.abilityZh);
  const targetSay: Word[] = [targetPlace(options, request), ...conds.flatMap((c, i): Word[] => [i ? '、' : '，',
    c.k === 'shiny' && request.shiny !== 'Any' ? { text: c.text, tone: 'gold' } : c.k === 'iv' || c.k === 'hiddenType' ? `${c.label} ${c.text}` : c.text])];
  const planSay = planning ? [request.directMode ? '正在生成方案' : '正在搜索方案'] : plan ? [...planWords(plan.initial_seed.seed, plan.initial_seed.advances), ...(plan.runSupport.canRun ? [] : ['，', { text: '无法自动运行', tone: 'no' as const }])] : rangeWords(request);
  const pkgSay: Word[] = native ? [] : pkg?.problem ? [{ text: '脚本包不可用', tone: 'no' }, '，'] : pkg ? [] : packageDir.trim() ? ['正在检查脚本包，'] : [{ text: '尚未选择脚本包', tone: 'no' }, '，'];
  const says = [
    { id: request.directMode ? 'species' as const : 'conds' as const, words: targetSay },
    { id: 'plan' as const, words: planSay, testId: plan && !planning ? 'frlg-result' : undefined },
    ...(target && !planning ? [{ id: 'plan' as const, words: [{ text: SHINY_RESULT_LABEL[target.shiny] ?? target.shiny, tone: target.shiny === 'None' ? 'dim' : 'gold' }, `、${natureZh[target.nature] ?? target.nature}，${ivList(target.ivs).join(' ')}`] as Word[] }] : []),
    { id: 'run' as const, words: [...pkgSay, (native ? nativeWords(calibration, runOptions) : runWords(entry, runOptions, support, supervision)).join('，')] },
  ];

  // 主按钮永远是下一步。脚本活动时（包括别处启动的）只能停止。
  const act: FrlgAct = running || starting ? { kind: 'stop', label: stopping ? '正在停止' : '停止', off: stopping, go: stop }
    : planning ? { kind: 'cancel', label: request.directMode ? '取消' : '取消搜索', go: cancel }
    : !plan ? { kind: 'search', label: request.directMode ? '生成方案' : '搜索方案', off: !!searchBlocked, why: searchBlocked, go: () => void search() }
    : { kind: 'start', label: '开始', off: !!blocker, why: blocker, go: () => void start() };
  const note: FrlgNote | null = starting ? { text: `${(launched?.entry ?? entry) === 'native' ? '正在准备校准' : '正在生成工程'}，此时停止则不会启动。`, tone: 'dim', busy: true, id: 'frlg-live' }
    : running ? { text: `另有脚本${script.file ? `「${fileName(script.file)}」` : ''}正在运行，停止后方可开始。`, tone: 'dim', id: 'frlg-live' }
    : planning ? null
    // 现在不能开始的原因排在上次为什么没启动之前，它才说得清按钮为什么点不动。
    : plan && waiting ? checkNote(waiting, { topic: setTopic, device: devices.video.status === 'connected' ? 'easycon' : 'video', searchOnly: japanese(request.game) })
    : runError ? runError
    : planError ? { text: planError, tone: 'bad' }
    : searchBlocked ? { text: searchBlocked, tone: 'dim', fix: noSeed ? () => setTopic('plan') : undefined }
    // 别处启动的火叶流程出错时，本窗口没有结果页可看，写在这里。
    : flowError && !launched ? { text: frlgSay(flowError.message), tone: 'bad', detail: `${flowError.file}:${flowError.line}` } : null;

  // 跑着和跑完时显示启动那一刻的目标；别处启动的运行不知道目标。
  const live = view === 'running' || view === 'ended';
  const shownRun = live && launched && !launched.closed && launched.no === runs ? launched : null;
  // 原生校准只说在哪里看到闪光，是不是目标要拿这次的目标来比。
  const progress = sortShiny(read, (name) => options.species.indexOf(name), shownRun ? idOf(shownRun.pokemonKey) : 0);
  return (
    <>
      <FrlgStage
        view={view} species={live ? (shownRun ? idOf(shownRun.pokemonKey) : 0) : idOf(request.pokemon)} name={request.pokemon ? zhSpecies(request.pokemon) : '尚未选择目标'}
        wantShiny={!request.directMode && request.shiny !== 'Any'} topic={topic} setTopic={setTopic} says={says} act={act} note={note}
        run={shownRun} error={flowError} progress={progress} natureZh={natureZh} dexName={(dex) => zhSpecies(options.species[dex] ?? '') || spName(dex)}
        stopping={stopping} stop={stop} close={close} again={plan && !blocker ? () => void start() : null}
        panel={topic === 'species' || topic === 'conds' ? <FrlgTargetPanel at={topic} setAt={setTopic} value={request} options={options} ver={ver} natureZh={natureZh} onChange={edit} />
          : topic === 'plan' ? <PlanPanel plan={plan} planning={planning} request={request} options={options} natureZh={natureZh} saveText={save ? `「${save.name}」（${frlgGameLabel(save.game)}）` : ''}
              edit={edit} setDirect={(on) => edit(withDirectMode(request, on))} search={() => void search()} searchBlocked={searchBlocked} />
          : topic === 'run' ? <RunPanel entry={entry} setEntry={(next) => { setEntry(next); setRunError(null); }} locked={starting || running || importing} packageDir={packageDir} pkg={pkg}
              setPackageDir={(dir) => { setPackageDir(dir); packageCheck.current += 1; setPkgState(null); }}
              leaveDir={() => { if (packageDir.trim() !== pkg?.dir) void checkPackage(packageDir); }} check={() => void checkPackage(packageDir, () => true, true)}
              options={runOptions} opt={opt} support={support} supervision={supervision} setSupervision={setSupervision} project={launched?.entry === 'native' ? '' : launched?.project ?? ''}
              native={{ calibration, setCalibration, dir: imagePath, setDir: (dir) => { setImageDir(dir); setImported(null); }, ready: imagesReady, importing, imported, run: () => void importImages(), tv: (plan?.initial_seed.advances ?? 0) > 14400, exportDiagnostics: () => void exportDiagnostics() }} />
          : null}
      />
      {log}
    </>
  );
}
