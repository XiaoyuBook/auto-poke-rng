import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import type { Backend, FrlgOptions, FrlgPlan, FrlgPlanRequest, FrlgRunOptions, FrlgRunRequest, FrlgSettings } from '../contract/types';
import { fileName } from '../lib/format';
import { errorText } from '../lib/frames';
import { frlgGift } from '../lib/frlg-gift';
import { frlgSay } from '../lib/frlg-words';
import { api, currentBackend, frlgView, getState, setState, shallow, toast, useStore } from '../store';
import { Spinner } from '../ui/icons';
import { DeskPending } from '../ui/desk';
import { NATURES, spName } from '../data/game';
import { activeFrlgSave, frlgGameLabel } from '../lib/frlg-saves';
import { NO_PROGRESS, readFrlg, sortShiny, type FrlgProgress } from '../lib/frlg-progress';
import { useFrlgSaves } from '../ui/Saves';
import { FrlgReady, useFrlgTargets } from './FrlgReady';
import { useSideSlot } from '../ui/handoff';
import { frlgFilterParts, FrlgTargetPanel, isWild, targetPlace } from './FrlgTarget';
import { japanese, ivList, PlanPanel, RunPanel, runWords, SHINY_RESULT_LABEL, type Calibration } from './FrlgPanels';
import { checkNote, FrlgLog, FrlgStage, planWords, rangeWords, type FrlgAct, type FrlgNote, type FrlgTopic, type Word } from './FrlgStage';
import './frlg.css';

/** 火红·叶绿一键乱数：选目标、搜方案，再由程序识别画面、操作主机并逐轮校准。这里管状态和请求，界面在 `FrlgStage`。 */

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
const DEFAULT_OPTIONS: FrlgRunOptions = { debugLogOutput: 1, mysteryGiftEnabled: false, recordShinyVideo: false, soundDevice: '' };

const version = (game: string): 'fr' | 'lg' => (game.startsWith('lg') ? 'lg' : 'fr');

/** 日版只有模式 0；切到日版时清掉其他模式，避免隐藏的非零模式进入搜索。 */
export function withGame(request: FrlgPlanRequest, game: string): FrlgPlanRequest {
  const seedMode = japanese(game) && request.seedMode !== 0 ? null : request.seedMode;
  return { ...request, game, seedMode };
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

const OPTION_FIELDS = ['debugLogOutput', 'mysteryGiftEnabled', 'recordShinyVideo', 'soundDevice'] as const satisfies ReadonlyArray<keyof FrlgRunOptions>;

/** 只取对象里已知的字段，值为 undefined 的当作没有。 */
function pick<T extends object>(saved: T, fields: ReadonlyArray<keyof T & string>): Partial<T> {
  return Object.fromEntries(fields.filter((key) => Object.prototype.hasOwnProperty.call(saved, key) && saved[key] !== undefined).map((key) => [key, saved[key]])) as Partial<T>;
}

/** 读回已保存的请求：仅投影已知字段、补齐默认值，去掉界面已不提供的筛选与隐藏后不适用的字段（FR-51）。 */
export function restoredRequest(saved: Partial<FrlgPlanRequest>, shinyFilters: string[]): FrlgPlanRequest {
  const request = { ...DEFAULT_REQUEST, ...pick(saved, REQUEST_FIELDS) };
  // 旧版页面曾把结果分类 None（只要非闪）当作筛选项，现只提供原版的四项。
  if (!shinyFilters.includes(request.shiny)) request.shiny = 'Any';
  if (!isWild(request.method) || request.pokemon !== 'Dunsparce') request.dunsparceThreeSegment = false;
  return request.directMode ? withDirectMode(request, true) : request;
}

/** 读回已保存的运行选项，提交时也只有这几个字段：旧版脚本选项由后端留在原件里，提交上去会被拒绝（FR-51）。 */
export function restoredOptions(saved: Partial<FrlgRunOptions>): FrlgRunOptions {
  return { ...DEFAULT_OPTIONS, ...pick(saved, OPTION_FIELDS) };
}

/** 生成实际提交给后端的请求：剥离未知字段；关闭指定模式时隔离隐藏的直连草稿（FR-51、FR-54）。 */
export function submittedRequest(request: FrlgPlanRequest): FrlgPlanRequest {
  const next = pick(request, REQUEST_FIELDS) as FrlgPlanRequest;
  if (!next.directMode) {
    delete next.directSeed;
    delete next.directAdvances;
  }
  return next;
}

/** 启动判定的输入：方案、资格检查回执与设备、脚本槽状态。 */
export interface RunCheckInput {
  plan: FrlgPlan | null; eligibilityKey: string; eligibilitySeq: number;
  eligibility: { seq: number; key: string; reason: string | null; unverified?: boolean } | null; devicesReady: boolean; running: boolean;
}

/** 启动检查的一项。`ok` 已满足，`missing` 缺项，`pending` 等待回执，`idle` 前面的项满足后才检查。 */
export interface RunCheck {
  id: 'plan' | 'eligibility' | 'devices' | 'slot';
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
  const { plan, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running } = input;
  const planCheck: RunCheck = !plan
    ? { id: 'plan', label: '方案', status: 'missing', detail: '请先搜索方案' }
    : !plan.runSupport.canRun
      ? { id: 'plan', label: '方案', status: 'missing', detail: frlgSay(plan.runSupport.reason ?? plan.route_support.summary) }
      : { id: 'plan', label: '方案', status: 'ok', detail: plan.initial_seed ? `Seed ${plan.initial_seed.seed}，第 ${plan.initial_seed.advances} 帧` : '可以运行' };
  const matched = !!eligibilityKey && eligibility?.key === eligibilityKey && eligibility.seq === eligibilitySeq;
  const base = { id: 'eligibility' as const, label: '能否自动运行' };
  const eligibilityCheck: RunCheck = planCheck.status !== 'ok' ? { ...base, status: 'idle', detail: '取得方案后自动检查' }
    : !matched ? { ...base, status: 'pending', detail: '正在检查能否自动运行…' }
    // 点过去要能解决它：神秘礼物写在「运行方式」里，换目标在「目标」里，Seed 与帧数在「方案」里。
    : eligibility.reason ? { ...base, status: 'missing', at: /^存档开启过神秘礼物/.test(eligibility.reason) ? 'run' : /^(?:物种 |缺少代欧奇希斯|上水途中|原生校准的路线表里没有)/.test(eligibility.reason) ? 'species' : 'plan', detail: frlgSay(eligibility.reason) }
    : { ...base, status: 'ok', detail: eligibility.unverified ? '可以运行，未经实机验证' : '可以运行' };
  return [
    planCheck,
    eligibilityCheck,
    devicesReady
      ? { id: 'devices', label: '视频源与伊机控', status: 'ok', detail: '已连接' }
      : { id: 'devices', label: '视频源与伊机控', status: 'missing', detail: '请先连接视频源与伊机控' },
    running
      ? { id: 'slot', label: '脚本槽', status: 'missing', detail: '已有脚本正在运行' }
      : { id: 'slot', label: '脚本槽', status: 'ok', detail: '空闲' },
  ];
}

/** 当前方案能运行，但目标未经实机验证。结论只取自这次资格检查的回执，换了组合或还没返回时不沿用旧的。 */
export function unverifiedPlan({ plan, eligibilityKey, eligibilitySeq, eligibility }: RunCheckInput): boolean {
  return !!plan && !!eligibility?.unverified && !eligibility.reason && eligibility.key === eligibilityKey && eligibility.seq === eligibilitySeq;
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

/**
 * 按 `(session, frlgSession)` 隔离火叶运行进度缓存（R.1/R.4）：
 * 不写模块级全局变量，也不在渲染期写 ref；同会话切页返回时从 store 续读，
 * 断连、`sync.reset` 或切换后端后双代次失配，立即丢弃旧进度且卸载清理不污染新会话。
 */
function useFrlgProgress(from: number): FrlgProgress {
  const session = useStore((s) => s.session);
  const frlgSession = useStore((s) => s.frlgSession);
  const logs = useStore((s) => s.logs);
  const hasBackend = !!currentBackend();
  const [seed] = useState(() => {
    const saved = getState().frlgProgress;
    return saved && saved.session === session && saved.frlgSession === frlgSession ? saved : null;
  });
  const committed = useRef(seed);
  const read = useMemo(() => {
    if (!hasBackend) return NO_PROGRESS;
    const prev = committed.current && committed.current.session === session && committed.current.frlgSession === frlgSession
      ? committed.current.progress
      : NO_PROGRESS;
    return readFrlg(prev, logs, from);
  }, [hasBackend, session, frlgSession, logs, from]);
  useEffect(() => {
    committed.current = hasBackend ? { session, frlgSession, progress: read } : null;
  }, [hasBackend, session, frlgSession, read]);
  useEffect(() => () => {
    const saved = committed.current;
    const now = getState();
    if (saved && currentBackend() && now.session === saved.session && now.frlgSession === saved.frlgSession) {
      setState(() => ({ frlgProgress: saved }));
    }
  }, []);
  return read;
}

export function FrlgPage() {
  // FR-75：换了连接就整页重来，旧连接的资格、方案和在途回执都留在旧的那一份里。
  const session = useStore((s) => s.frlgSession);
  return <FrlgForm key={session} session={session} />;
}

function FrlgForm({ session }: { session: number }) {
  const connected = useStore((s) => s.connected);
  // 剩余等待每秒更新几十次，这里只取会变的几项，免得整页跟着重绘。
  const script = useStore((s) => ({ status: s.script.status, file: s.script.file, unverified: !!s.script.unverified }), shallow);
  const flowError = useStore((s) => s.frlgError);
  const devices = useStore((s) => s.devices);
  const [options, setOptions] = useState<FrlgOptions | null>(null);
  const [loadError, setLoadError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const frlgSaves = useFrlgSaves();
  const save = activeFrlgSave(frlgSaves);
  /** 声音来源在视频源弹窗里改选并单独保存，这里只读，不进本页的草稿（R.1）。 */
  const soundDevice = useStore((s) => s.frlgSound) ?? '';
  // FR-75：离开页面再回来只恢复编辑内容和同连接的方案。资格重新检查。
  const [draft] = useState(() => getState().frlgDraft);
  const [request, setRequest] = useState<FrlgPlanRequest>(draft?.request ?? DEFAULT_REQUEST);
  const [runOptions, setRunOptions] = useState<FrlgRunOptions>(draft?.runOptions ?? DEFAULT_OPTIONS);
  const [calibration, setCalibration] = useState<Calibration>(draft?.calibration ?? 'single');
  const [plan, setPlan] = useState<FrlgPlan | null>(draft?.plan ?? null);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState('');
  /** 上次没能启动的原因 */
  const [runError, setRunError] = useState<FrlgNote | null>(null);
  // 最近一次启动的方案快照，切页返回后仍可显示；其他窗口启动的流程没有快照，只显示运行状态。
  const launched = useStore((s) => s.frlgRun), runs = useStore((s) => s.frlgRuns);
  const view = useStore(frlgView);
  // 从点「开始」到跑起来：正在准备，或者启动已经成功、运行状态还在路上。这段时间按钮一直是停止。
  const starting = view === 'starting';
  const read = useFrlgProgress(launched?.logFrom ?? 0);
  // 右栏从进页面起就是本页的日志，选项还没读完时也一样。等读完再换，右栏会先闪一下带标题的日志，窄窗口里还会晚一拍才出现。
  const side = useSideSlot(), log = side && createPortal(<FrlgLog lines={read.lines} />, side);
  const [topic, setTopic] = useState<FrlgTopic | ''>('');
  const [eligibility, setEligibility] = useState<{ seq: number; key: string; reason: string | null; unverified?: boolean } | null>(null);
  const eligibilityRef = useRef({ key: '', seq: 0 });
  const revision = useRef(0);
  /** 已保存的设置只在本页第一次读到时填入；重连只刷新选项并作废旧方案，不覆盖正在编辑的草稿。 */
  const restored = useRef(!!draft);
  /** 追踪当前仍在途的搜索编号与所属后端实例（与界面是否已释放忙态解耦，供卸载精准取消）。 */
  const inFlight = useRef<{ at: number; backend: Backend } | null>(null);

  /** 页面还开着，回执也还属于这次连接。 */
  const open = useRef(true);
  useEffect(() => { open.current = true; return () => { open.current = false; }; }, []);
  const current = () => getState().frlgSession === session;

  useEffect(() => {
    if (connected && options && current()) {
      setState(() => ({ frlgDraft: { request, runOptions, calibration, plan } }));
    }
  }, [session, connected, options, request, runOptions, calibration, plan]);

  useEffect(() => {
    // 连接（含重连）后旧方案编号在后端可能已失效：断开就作废方案、同步释放搜索忙态并让迟到的搜索结果失效（FR-41、R.4）。
    revision.current += 1;
    setPlanning(false);
    if (!connected) { setPlan(null); return; }
    let active = true;
    setPlanError('');
    Promise.all([api().request('frlg.options', {}), api().request('frlg.settings', {})]).then(([loaded, settings]) => {
      if (!active) return;
      setOptions(loaded);
      setLoadError('');
      if (restored.current) return;
      restored.current = true;
      if (settings.request) setRequest(restoredRequest(settings.request, loaded.shinyFilters));
      if (settings.options) setRunOptions(restoredOptions(settings.options));
    }).catch((error: unknown) => { if (active) setLoadError(errorText(error)); });
    return () => { active = false; };
  }, [connected, attempt]);
  // 离开本页时仅向仍处于当前连接的在途搜索发送取消，不跨连接误发 frlg.cancelPlan（R.4）。
  useEffect(() => () => {
    const pending = inFlight.current;
    if (pending && current() && currentBackend() === pending.backend) {
      void pending.backend.request('frlg.cancelPlan', {}).catch(() => {});
    }
  }, []);

  // 只在成功启动后保存本次启动用的配置。失败要让玩家看到。声音来源另行保存，这里带上会盖掉启动期间的改选。
  const persist = ({ request, options: { soundDevice: _, ...options } = {} }: FrlgSettings) => { void saveSettings({ request, options }); };

  const edit = (patch: Partial<FrlgPlanRequest>) => {
    // R.4：修改搜索条件即作废在途搜索并立即释放界面忙态，允许玩家直接重搜，旧回执不得回写。
    revision.current += 1;
    setPlanning(false);
    setPlan(null);
    setPlanError('');
    setRunError(null);
    setRequest((current) => ({ ...current, ...patch }));
  };
  const ver = version(request.game);
  const targets = useFrlgTargets(request.game);
  const wild = isWild(request.method);
  const zhSpecies = (name: string) => options?.speciesZh[name] ?? name;

  const natureZh = useMemo(() => frlgNatureZh(options?.natures ?? []), [options]);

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
    const from = api();
    // R.4：每次发起搜索独立编号；旧请求收尾时核对挂载、会话、后端实例与序号，防止清掉新请求的 planning 状态。
    const at = ++revision.current;
    inFlight.current = { at, backend: from };
    setTopic('');
    setRunError(null);
    setPlanning(true);
    setPlanError('');
    setPlan(null);
    const isCurrent = () => open.current && current() && currentBackend() === from && revision.current === at;
    try {
      const result = await from.request('frlg.plan', { request: submittedRequest(request) });
      if (isCurrent()) setPlan(result);
    } catch (error) {
      // 玩家主动点击「取消搜索」触发 frlg.cancelPlan，后端返回结构化 code: 'CANCELLED'（PlanError::Cancelled），不写入红色错误横幅。
      const code = (error as { code?: unknown } | null)?.code;
      if (isCurrent() && code !== 'CANCELLED') setPlanError(frlgSay(errorText(error)));
    } finally {
      if (inFlight.current?.at === at) inFlight.current = null;
      if (isCurrent()) setPlanning(false);
    }
  };
  const cancel = () => { void api().request('frlg.cancelPlan', {}).catch(() => {}); };

  const running = script.status !== 'idle' && script.status !== 'error';
  const devicesReady = devices.easycon.status === 'connected' && devices.video.status === 'connected';
  // FR-68：资格检查和启动提交同一份内容。路线支持来自方案，其余条件由资格检查回答。
  const submitted: FrlgRunRequest | null = plan ? {
    request: submittedRequest(request), planId: plan.planId, options: { ...restoredOptions(runOptions), soundDevice },
    verifyCalibration: calibration === 'verify', continuousCalibration: calibration === 'continuous',
  } : null;
  // FR-68：组合变更（含 A→B→A）时同步推进检查序号作废旧结果，仅接收本次序号的回执。
  const eligibilityKey = submitted ? JSON.stringify(submitted) : '';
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
      setEligibility({ seq, key: eligibilityKey, reason: result.canRun ? null : result.reason, unverified: result.unverified });
    })
      .catch((error: unknown) => {
        if (active && eligibilityRef.current.seq === seq) setEligibility({ seq, key: eligibilityKey, reason: errorText(error) });
      });
    return () => { active = false; };
  }, [eligibilityKey, eligibilitySeq]);
  const exportDiagnostics = async () => {
    try {
      const { file } = await api().request('frlg.exportDiagnostics', {});
      toast(`诊断已导出至日志目录：${file}`, 'good', 6000);
      await api().request('logs.openFolder', {});
    } catch (error) { toast(errorText(error), 'error'); }
  };
  const exportScript = async (at?: { run: string; round: number }) => {
    try {
      const { path, round } = await api().request('frlg.exportScript', at ?? {});
      toast(`第 ${round} 轮的复现脚本已存为「${path}」，可在脚本页打开。`, 'good', 6000);
    } catch (error) { toast(errorText(error), 'error'); }
  };
  const checking = { plan, eligibilityKey, eligibilitySeq, eligibility, devicesReady, running };
  const blocker = runBlocker(checking), unverified = unverifiedPlan(checking);
  const stopping = script.status === 'stopping';
  const start = async () => {
    if (!plan || !submitted || blocker || starting) return;
    // 请求发出到后端登记准备期之间，侧栏锁住游戏切换，切页返回后也据此保留停止按钮（FR-34、FR-57）。
    const now = getState(), previous = now.frlgRun && { ...now.frlgRun, closed: true };
    const pokemonKey = plan.target?.pokemon ?? request.pokemon;
    const run = {
      pokemon: zhSpecies(pokemonKey), pokemonKey, seed: plan.initial_seed.seed, advances: plan.initial_seed.advances, save: save?.name ?? '', target: plan.target,
      no: now.frlgRuns + 1, logFrom: now.logs.at(-1)?.id ?? 0, ...(unverified && { unverified }),
    };
    setTopic('');
    setState(() => ({ frlgStarting: true, frlgRun: run }));
    setRunError(null);
    try {
      // 运行沿用搜索得到的方案（按编号），不改写成指定 Seed 重新规划。
      await api().request('frlg.run', submitted);
      if (!current()) return;
      persist({ request: submitted.request, options: submitted.options });
    } catch (error) {
      if (!current()) return;
      const code = (error as { code?: unknown } | null)?.code;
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
  const checks = runChecks(checking);
  const waiting = checks.find((check) => check.status === 'missing' || check.status === 'pending');
  const target = plan?.target?.pid ? plan.target : undefined;

  // 三句话：目标与条件、方案、运行方式。只有出问题的半句标橙。
  const conds = request.directMode ? [] : frlgFilterParts(request, natureZh, options.abilityZh);
  const targetSay: Word[] = [targetPlace(options, request), ...conds.flatMap((c, i): Word[] => [i ? '、' : '，',
    c.k === 'shiny' && request.shiny !== 'Any' ? { text: c.text, tone: 'gold' } : c.k === 'iv' || c.k === 'hiddenType' ? `${c.label} ${c.text}` : c.text])];
  const planSay = planning ? [request.directMode ? '正在生成方案' : '正在搜索方案'] : plan ? [...planWords(plan.initial_seed.seed, plan.initial_seed.advances), ...(plan.runSupport.canRun ? unverified ? ['，', { text: '未经实机验证', tone: 'no' as const }] : [] : ['，', { text: '无法自动运行', tone: 'no' as const }])] : rangeWords(request);
  const says = [
    { id: request.directMode ? 'species' as const : 'conds' as const, words: targetSay },
    { id: 'plan' as const, words: planSay, testId: plan && !planning ? 'frlg-result' : undefined },
    ...(target && !planning ? [{ id: 'plan' as const, words: [{ text: SHINY_RESULT_LABEL[target.shiny] ?? target.shiny, tone: target.shiny === 'None' ? 'dim' : 'gold' }, `、${natureZh[target.nature] ?? target.nature}，${ivList(target.ivs).join(' ')}`] as Word[] }] : []),
    { id: 'run' as const, words: [runWords(calibration, runOptions).join('，')] },
  ];

  // 主按钮永远是下一步。脚本活动时（包括别处启动的）只能停止。
  const act: FrlgAct = running || starting ? { kind: 'stop', label: stopping ? '正在停止' : '停止', off: stopping, go: stop }
    : planning ? { kind: 'cancel', label: request.directMode ? '取消' : '取消搜索', go: cancel }
    : !plan ? { kind: 'search', label: request.directMode ? '生成方案' : '搜索方案', off: !!searchBlocked, why: searchBlocked, go: () => void search() }
    : { kind: 'start', label: '开始', off: !!blocker, why: blocker, go: () => void start() };
  const note: FrlgNote | null = starting ? { text: '正在准备校准，此时停止则不会启动。', tone: 'dim', busy: true, id: 'frlg-live' }
    : running ? { text: `另有脚本${script.file ? `「${fileName(script.file)}」` : ''}正在运行，停止后方可开始。`, tone: 'dim', id: 'frlg-live' }
    : planning ? null
    // 现在不能开始的原因排在上次为什么没启动之前，它才说得清按钮为什么点不动。
    : plan && waiting ? checkNote(waiting, { topic: setTopic, device: devices.video.status === 'connected' ? 'easycon' : 'video', searchOnly: japanese(request.game) })
    : runError ? runError
    : planError ? { text: planError, tone: 'bad' }
    : searchBlocked ? { text: searchBlocked, tone: 'dim', fix: noSeed ? () => setTopic('plan') : undefined }
    // 别处启动的火叶流程出错时，本窗口没有结果页可看，写在这里。
    : flowError && !launched ? { text: frlgSay(flowError.message), tone: 'bad' }
    // 没有别的话要说时才提醒，现在就能开始。
    : unverified ? { text: '此目标未经实机验证，请使用可以丢弃的存档。', tone: 'warn', id: 'frlg-unverified' } : null;

  const ready = request.pokemon ? <FrlgReady targets={targets.list} error={targets.error} target={request} /> : null;

  // 跑着和跑完时显示启动那一刻的目标；别处启动的运行不知道目标。
  const live = view === 'running' || view === 'ended';
  const shownRun = live && launched && !launched.closed && launched.no === runs ? launched : null;
  // 日志只说在哪里看到闪光，是不是目标要拿这次的目标来比。
  const progress = sortShiny(read, (name) => options.species.indexOf(name), shownRun ? idOf(shownRun.pokemonKey) : 0);
  return (
    <>
      <FrlgStage
        view={view} species={live ? (shownRun ? idOf(shownRun.pokemonKey) : 0) : idOf(request.pokemon)} name={request.pokemon ? zhSpecies(request.pokemon) : '尚未选择目标'}
        wantShiny={!request.directMode && request.shiny !== 'Any'} topic={topic} setTopic={setTopic} says={says} act={act} note={note}
        ready={ready} run={shownRun} unverified={live && script.unverified} error={flowError} progress={progress} natureZh={natureZh} dexName={(dex) => zhSpecies(options.species[dex] ?? '') || spName(dex)}
        stopping={stopping} stop={stop} close={close} again={plan && !blocker ? () => void start() : null}
        panel={topic === 'species' || topic === 'conds' ? <FrlgTargetPanel at={topic} setAt={setTopic} value={request} options={options} ver={ver} natureZh={natureZh} targets={targets.list} ready={ready} onChange={edit} />
          : topic === 'plan' ? <PlanPanel plan={plan} planning={planning} request={request} options={options} natureZh={natureZh} saveText={save ? `「${save.name}」（${frlgGameLabel(save.game)}）` : ''}
              edit={edit} setDirect={(on) => edit(withDirectMode(request, on))} search={() => void search()} searchBlocked={searchBlocked} />
          : topic === 'run' ? <RunPanel calibration={calibration} setCalibration={(next) => { setCalibration(next); setRunError(null); }} locked={starting || running} options={{ ...runOptions, soundDevice }} opt={opt} ready={ready}
              gift={frlgGift(request)} tv={(plan?.initial_seed.advances ?? 0) > 14400} exportDiagnostics={() => void exportDiagnostics()} exportScript={(at) => void exportScript(at)} />
          : null}
      />
      {log}
    </>
  );
}
