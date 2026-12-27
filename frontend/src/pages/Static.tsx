import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import type { Backend, StaticPage as StaticPageResponse, StaticQuery, StaticSort, StaticSortKey } from '../contract/types';
import { currentBackend, getState, setState, useStore, toast } from '../store';
import { isTauri } from '../desktop/backend';
import { errorText } from '../lib/frames';
import { I, Spinner } from '../ui/icons';
import { IvCell, NumInput, rowKey, Seg, Shiny, TargetTint } from '../ui/common';
import { spName, STATS } from '../data/game';
import { SearchSelect, natureOptions, speciesOptions } from '../ui/SearchSelect';
import { SpeciesPicker } from '../ui/SpeciesPicker';
import { openSaves, useSaves } from '../ui/Saves';
import { Abacus } from '../ui/Abacus';
import { FindBox, GoStatus, Pager, RowLink, SeedRows } from '../ui/desk';
import { TargetTile } from '../ui/handoff';
import { bad, StageSide, useTopic, type StageItem } from '../ui/stage';
import { Specimen } from '../ui/Specimen';
import { Mark } from '../ui/Target';
import { activeSave, profileOf, versionConflict, VERSION_LABELS } from '../lib/saves';
import { ABILITY_TEXT, GENDER_TEXT, groupParts } from '../lib/target';
import { fmtInt, normSeed } from '../lib/format';
import './static.css';

const SEED_RE = /^[0-9a-fA-F]{1,16}$/;
const PAGE_SIZE = 200;
const IV_COLUMNS = [['iv0', 'HP'], ['iv1', '攻'], ['iv2', '防'], ['iv3', '特攻'], ['iv4', '特防'], ['iv5', '速']] as const;
/** 清单里点得开的几项。Seed 直接在右侧填写。 */
type StaticTopic = 'species' | 'range' | 'lead' | 'filter';
/** 跨卸载单调递增的提交序号，防止旧挂载实例迟到的 static.generate 回执覆盖更新的查询绑定（R.4）。 */
let submitSeq = 0;
/** 按提交给后端的规范化形式生成查询条件键，用于判断当前表单是否偏离已绑定的查询（R.1/R.3）。 */
function queryKeyOf(q: StaticQuery): string {
  return JSON.stringify({
    ...q,
    seed0: SEED_RE.test(q.seed0) ? normSeed(q.seed0) : q.seed0.trim().toUpperCase(),
    seed1: SEED_RE.test(q.seed1) ? normSeed(q.seed1) : q.seed1.trim().toUpperCase(),
  });
}
const DEFAULT_SORT: StaticSort = { key: 'adv', dir: 1 };
const ADV_MAX = isTauri ? 10_000_000 : Number.MAX_SAFE_INTEGER;
const EXTRA_MAX = isTauri ? 1_000_000_000 : 50_000_000;
const OFFSET_MAX = isTauri ? 1_000_000 : Number.MAX_SAFE_INTEGER;
const DEFAULT_QUERY: StaticQuery = {
  seed0: '', seed1: '', initialAdv: 0, extraAdv: 100000, offset: 0, species: 493, lead: 'none', filter: { shiny: 'any' },
};

function loadQuery(): StaticQuery {
  try {
    const saved = JSON.parse(localStorage.getItem('static.q') ?? 'null') as Partial<StaticQuery> | null;
    // 定点数据页已精简掉精确 PID、存档覆写与额外条件组入口，加载旧缓存时主动清理，避免产生隐藏条件。
    return { ...DEFAULT_QUERY, ...saved, pid: undefined, profile: undefined, groups: undefined, filter: { ...DEFAULT_QUERY.filter, ...saved?.filter } };
  } catch {
    return DEFAULT_QUERY;
  }
}

/** 复制查询条件及筛选子对象，防止外部引用修改污染已保存的查询绑定快照（R.1）。 */
function cloneQuery(q: StaticQuery): StaticQuery {
  const { filter } = q;
  return {
    ...q,
    filter: {
      ...filter,
      ...(filter.natures ? { natures: [...filter.natures] } : {}),
      ...(filter.characteristics ? { characteristics: [...filter.characteristics] } : {}),
      ...(filter.characteristicIds ? { characteristicIds: [...filter.characteristicIds] } : {}),
      ...(filter.ivMin ? { ivMin: [...filter.ivMin] } : {}),
      ...(filter.ivMax ? { ivMax: [...filter.ivMax] } : {}),
      ...(filter.statMin ? { statMin: [...filter.statMin] } : {}),
      ...(filter.statMax ? { statMax: [...filter.statMax] } : {}),
      ...(filter.height ? { height: [...filter.height] as [number, number] } : {}),
      ...(filter.weight ? { weight: [...filter.weight] as [number, number] } : {}),
    },
  };
}

/** 核对当前仍处于发起请求时的同一后端实例与会话代次，防止切后端或重连后迟到回执串写新会话（R.4）。 */
const isSameConnection = (reqBackend: Backend, reqSession: number) =>
  currentBackend() === reqBackend && getState().session === reqSession;

const inRange = (value: number, max: number) => Number.isInteger(value) && value >= 0 && value <= max;

export function StaticPage() {
  const session = useStore((s) => s.session);
  const storedBinding = useStore((s) => s.staticBinding);
  const latestJob = useStore((s) => {
    if (!isTauri) return undefined;
    const ids = Object.keys(s.staticProgress);
    return ids[ids.length - 1];
  });
  // R.1/R.4：本页提交的查询绑定保存在会话级 store 中，跨切页卸载重挂载仍优先锚定当前绑定；
  // 无论提交中、等待首条进度、运行中、失败、取消或提交失败，均绝不静默回退到旧作业；
  // 仅在本会话尚未发起过查询且处于桌面端时恢复最新作业。
  const activeBinding = storedBinding?.session === session ? storedBinding : null;
  // R.1/R.4：若本会话已有查询绑定（含提交在途），重挂载优先以绑定快照初始化表单，避免回读旧本机存储导致永久 stale。
  const [q, setQ] = useState<StaticQuery>(() => (activeBinding ? cloneQuery(activeBinding.query) : loadQuery()));
  const job = activeBinding ? (activeBinding.jobId ?? undefined) : latestJob;
  const starting = !!activeBinding?.submitting;
  const activity = useStore((s) => s.activity);
  const [transferId, setTransferId] = useState<string>();
  const saving = activity.blockers.some((item) => item.id === transferId && item.stage === 'saving');
  const prog = useStore((s) => (job ? s.staticProgress[job] : undefined));
  const lastSeed = useStore((s) => s.captureResult);
  const nav = useStore((s) => s.nav);
  const [result, setResult] = useState<{ session: number; key: string; data: StaticPageResponse } | null>(null);
  const [page, setPage] = useState(0);
  const [sort, setSort] = useState<StaticSort>(DEFAULT_SORT);
  const [sel, setSel] = useState<number | null>(null);
  const [find, setFind] = useState('');
  const stage = useTopic<StaticTopic>(), { topic, setTopic, back } = stage;
  const [cancellingJob, setCancellingJob] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  const [copying, setCopying] = useState(false);
  const [actionError, setActionError] = useState<{ session: number; jobId: string | null; message: string } | null>(null);
  /** 取消失败的原因（按作业编号隔离，推算结束后或切换作业自动失效，R.1）。 */
  const [cancelError, setCancelError] = useState<{ jobId: string; message: string } | null>(null);
  const [pageError, setPageError] = useState<{ key: string; message: string } | null>(null);
  const mounted = useRef(false);
  const activeJobRef = useRef<string | undefined>(undefined);
  activeJobRef.current = job;
  const runningJobRef = useRef<string | undefined>(undefined);
  const viewRevision = useRef(0);
  const findRevision = useRef(0);
  const cancellation = useRef<{ backend: Backend; session: number; jobId: string; promise: Promise<void> } | null>(null);
  const tableBody = useRef<HTMLTableSectionElement>(null);
  const ivBarRef = useRef<HTMLDivElement>(null);
  const scrollTarget = useRef<number | null>(null);
  const tableKey = `${session}:${job ?? ''}:${page}:${sort.key}:${sort.dir}`;
  const sameResultJob = !starting && !!job && !prog?.error && result?.session === session && result.data.jobId === job;
  const rows = sameResultJob && result?.key === tableKey ? result.data.rows : [];
  const total = sameResultJob ? result?.data.total ?? 0 : 0;
  const requestSort = sort.key === 'adv' && sort.dir === 1 ? undefined : sort;
  const hasProgress = !!prog;
  const progressMatched = prog?.matched;
  const progressDone = prog?.done;
  const progressError = prog?.error;
  const cancelling = !!job && cancellingJob === job;
  const awaitingProgress = !!activeBinding?.jobId && !prog;
  const busy = starting || awaitingProgress || (!!job && !!prog && !prog.done);
  const currentQueryKey = queryKeyOf(q);
  const boundQueryKey = activeBinding?.queryKey;
  const stale = !!boundQueryKey && boundQueryKey !== currentQueryKey;
  // R.1：条件已偏离当前绑定作业（stale）时禁用翻页、排序、查找、复制与导出；
  // 已取消且保留部分结果的作业在条件未变时仍允许翻页浏览，仅禁用排序、查找、复制与导出。
  const canPage = !starting && !stale && !!job && !!prog?.done && !prog.error;
  const canSort = canPage && !prog.cancelled;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  // 从测种页带着 Seed 过来时直接填好，其余条件照旧。
  useEffect(() => { const { seed0, seed1 } = nav.params ?? {}; if (seed0 && seed1) setQ((was) => ({ ...was, seed0, seed1 })); }, [nav.seq]);

  const spOpts = useMemo(() => speciesOptions(), []);
  const natAny = useMemo(() => natureOptions({ value: '', label: '不限' }), []);
  const natSync = useMemo(() => natureOptions(), []);

  const s0ok = SEED_RE.test(q.seed0);
  const s1ok = SEED_RE.test(q.seed1);
  const validRange = inRange(q.initialAdv, ADV_MAX) && inRange(q.extraAdv, EXTRA_MAX) && inRange(q.offset, OFFSET_MAX);
  // 玩家存档决定版本与展示 PID 用的 TID/SID；另一版本的独占目标不能生成。
  const current = activeSave(useSaves());
  const versionNote = current ? versionConflict(q.species, current.version) : null;
  const ready = s0ok && s1ok && validRange && !!current && !versionNote;

  function requestCancel(jobId: string, reqBackend: Backend, reqSession: number) {
    if (cancellation.current?.backend === reqBackend && cancellation.current.session === reqSession && cancellation.current.jobId === jobId) {
      return cancellation.current.promise;
    }
    setCancellingJob(jobId);
    const promise = reqBackend.request('static.cancel', { jobId }).finally(() => {
      if (cancellation.current?.backend === reqBackend && cancellation.current.session === reqSession && cancellation.current.jobId === jobId) {
        cancellation.current = null;
        if (mounted.current && isSameConnection(reqBackend, reqSession)) {
          setCancellingJob((currentJob) => (currentJob === jobId ? null : currentJob));
        }
      }
    });
    cancellation.current = { backend: reqBackend, session: reqSession, jobId, promise };
    return promise;
  }

  const cancel = async () => {
    const reqBackend = currentBackend();
    if (!job || !reqBackend) return;
    const targetJob = job;
    const reqSession = getState().session;
    setActionError(null);
    setCancelError((currentErr) => (currentErr?.jobId === targetJob ? null : currentErr));
    const revision = viewRevision.current;
    try {
      await requestCancel(targetJob, reqBackend, reqSession);
    } catch (error) {
      // R.4：仅当页面仍绑定在原作业、原后端与原会话时展示取消失败，避免旧作业迟到报错污染新查询。
      if (mounted.current && revision === viewRevision.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession)) {
        setCancelError({ jobId: targetJob, message: `取消失败：${errorText(error)}` });
      }
    }
  };

  const run = async () => {
    const reqBackend = currentBackend();
    const reqSession = getState().session;
    const currentBinding = getState().staticBinding;
    if (!ready || !reqBackend || (currentBinding?.session === reqSession && currentBinding.submitting)) return;
    const reqKey = queryKeyOf(q);
    const submittedQuery = cloneQuery(q);
    const seq = ++submitSeq;
    const previousRunning = runningJobRef.current ?? (job && !getState().staticProgress[job]?.done ? job : undefined);
    viewRevision.current += 1;
    findRevision.current += 1;
    scrollTarget.current = null;
    // R.1/R.4：发起新查询时立刻在会话 store 中切入提交中绑定与条件快照并清空旧表与选中项，
    // 即使在提交完成前或首条 progress 到达前切页重挂载，也绝不回退展示旧作业或回读旧表单条件。
    setState(() => ({ staticBinding: { session: reqSession, jobId: null, queryKey: reqKey, query: submittedQuery, submitting: true } }));
    setResult(null);
    setPage(0);
    setSel(null);
    setPageError(null);
    setActionError(null);
    setCancelError(null);
    try {
      const query = { ...submittedQuery, seed0: normSeed(submittedQuery.seed0), seed1: normSeed(submittedQuery.seed1), profile: current ? profileOf(current) : undefined };
      if (previousRunning && !getState().staticProgress[previousRunning]?.done) {
        runningJobRef.current = previousRunning;
        await requestCancel(previousRunning, reqBackend, reqSession);
        if (runningJobRef.current === previousRunning) runningJobRef.current = undefined;
      } else if (runningJobRef.current === previousRunning) {
        runningJobRef.current = undefined;
      }
      if (seq !== submitSeq || !isSameConnection(reqBackend, reqSession)) return;
      const response = await reqBackend.request('static.generate', { query });
      if (seq !== submitSeq || !isSameConnection(reqBackend, reqSession)) return;
      try { localStorage.setItem('static.q', JSON.stringify(submittedQuery)); } catch { /* 查询不依赖本机存储。 */ }
      setState(() => ({ staticBinding: { session: reqSession, jobId: response.jobId, queryKey: reqKey, query: submittedQuery, submitting: false } }));
      if (mounted.current) back();
    } catch (error) {
      if (seq === submitSeq && isSameConnection(reqBackend, reqSession)) {
        setState(() => ({ staticBinding: { session: reqSession, jobId: null, queryKey: reqKey, query: submittedQuery, submitting: false, submitError: `生成失败：${errorText(error)}` } }));
      }
    }
  };

  useEffect(() => {
    // R.1/R.4：会话或后端切换时重置本页局部异步状态，防止旧连接的表格、报错或进行中按钮残留。
    runningJobRef.current = undefined;
    cancellation.current = null;
    setResult(null);
    setCancellingJob(null);
    setCancelError(null);
    setActionError(null);
    setCopying(false);
    setExporting(false);
    setTransferId(undefined);
  }, [session]);

  useEffect(() => {
    viewRevision.current += 1;
    findRevision.current += 1;
    scrollTarget.current = null;
    setPage(0);
    setSel(null);
    setPageError(null);
  }, [session, job]);

  useEffect(() => {
    const reqBackend = currentBackend();
    if (!reqBackend || !job || !hasProgress || progressError || starting || (isTauri && !progressDone)) return;
    let active = true;
    const revision = viewRevision.current;
    const targetJob = job;
    const reqSession = session;
    const reqKey = tableKey;
    reqBackend.request('static.page', { jobId: targetJob, offset: page * PAGE_SIZE, limit: PAGE_SIZE, sort: requestSort }).then((data) => {
      // R.4：丢弃切作业、翻页、重排或换后端/会话后迟到的旧分页回执。
      if (!mounted.current || !active || revision !== viewRevision.current || activeJobRef.current !== targetJob || !isSameConnection(reqBackend, reqSession) || data.jobId !== targetJob) return;
      setResult({ session: reqSession, key: reqKey, data });
      setPageError(null);
    }).catch((error: unknown) => {
      if (mounted.current && active && revision === viewRevision.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession)) {
        setPageError({ key: reqKey, message: `读取结果失败：${errorText(error)}` });
      }
    });
    return () => { active = false; };
  }, [session, job, page, hasProgress, isTauri ? undefined : progressMatched, progressDone, progressError, requestSort, starting, tableKey]);

  useEffect(() => {
    if (scrollTarget.current === null || result?.key !== tableKey) return;
    const row = tableBody.current?.querySelector(`[data-i="${scrollTarget.current}"]`);
    if (!row) return;
    row.scrollIntoView({ block: 'center' });
    scrollTarget.current = null;
  }, [result, tableKey, sel]);
  // 结果一到就先看这一页的第一只，上方的详情不必空着等人去点。
  useEffect(() => { if (sel === null && sameResultJob && result?.key === tableKey && result.data.rows.length) setSel(page * PAGE_SIZE); }, [sameResultJob, result, tableKey, sel, page]);

  const doFind = async () => {
    const reqBackend = currentBackend();
    const prefix = find.trim();
    if (!reqBackend || !job || !prefix || !canSort) return;
    const revision = ++findRevision.current;
    const targetJob = job;
    const reqSession = getState().session;
    setActionError(null);
    try {
      const response = await reqBackend.request('static.page', { jobId: targetJob, offset: 0, limit: 0, sort: requestSort, findPrefix: prefix });
      // R.4：丢弃切作业、改查询或换后端/会话后迟到的定位回执。
      if (!mounted.current || revision !== findRevision.current || activeJobRef.current !== targetJob || !isSameConnection(reqBackend, reqSession) || response.jobId !== targetJob) return;
      if (response.foundIndex === undefined) {
        toast(`没有以 ${prefix} 开头的 Adv、PID 或 EC`, 'warn');
        return;
      }
      const nextPage = Math.floor(response.foundIndex / PAGE_SIZE);
      if (nextPage !== page) viewRevision.current += 1;
      scrollTarget.current = response.foundIndex;
      setPage(nextPage);
      setSel(response.foundIndex);
    } catch (error) {
      if (mounted.current && revision === findRevision.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession)) {
        setActionError({ session: reqSession, jobId: targetJob, message: `查找失败：${errorText(error)}` });
      }
    }
  };

  const doCopy = async (adv?: number) => {
    const reqBackend = currentBackend();
    if (!reqBackend || !job || !canSort || copying || exporting) return;
    const targetJob = job;
    const reqSession = getState().session;
    setCopying(true);
    setActionError(null);
    try {
      const response = await reqBackend.request('static.copy', { jobId: targetJob, adv });
      if (mounted.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession) && !response.cancelled) {
        toast(`已复制 ${fmtInt(response.rows)} 条`, 'good');
      }
    } catch (error) {
      if (mounted.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession)) {
        setActionError({ session: reqSession, jobId: targetJob, message: `复制失败：${errorText(error)}` });
      }
    } finally {
      if (mounted.current && isSameConnection(reqBackend, reqSession)) setCopying(false);
    }
  };

  const doExport = async (format: 'csv' | 'txt') => {
    const reqBackend = currentBackend();
    if (!reqBackend || !job || !canSort || exporting || activity.mode !== 'normal') return;
    const targetJob = job;
    const reqSession = getState().session;
    const operationId = crypto.randomUUID();
    setTransferId(operationId);
    setExporting(true);
    setActionError(null);
    try {
      const response = await reqBackend.request('static.export', { jobId: targetJob, format, operationId });
      if (mounted.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession) && 'path' in response) {
        toast(`已导出 ${fmtInt(response.rows)} 条至 ${response.path}`, 'good', 5000);
      }
    } catch (error) {
      if (mounted.current && activeJobRef.current === targetJob && isSameConnection(reqBackend, reqSession)) {
        setActionError({ session: reqSession, jobId: targetJob, message: `导出失败：${errorText(error)}` });
      }
    } finally {
      if (mounted.current && isSameConnection(reqBackend, reqSession)) { setExporting(false); setTransferId(undefined); }
    }
  };

  const changePage = (next: number) => {
    if (!canPage) return;
    viewRevision.current += 1;
    findRevision.current += 1;
    scrollTarget.current = null;
    setSel(null);
    setPage(next);
  };

  const th = (key: StaticSortKey, label: string, cls?: string) => (
    <th key={key} className={cls} aria-sort={sort.key === key ? sort.dir === 1 ? 'ascending' : 'descending' : 'none'}>
      <button disabled={!canSort} onClick={() => {
        if (!canSort) return;
        changePage(0);
        setSort((current) => ({ key, dir: current.key === key ? (current.dir === 1 ? -1 : 1) : key === 'adv' ? 1 : -1 }));
      }}>
        {label}{sort.key === key && <i className="arr" />}
      </button>
    </th>
  );

  const pct = prog && prog.range > 0 ? Math.min(100, (prog.scanned / prog.range) * 100) : 0;
  const profile = sameResultJob ? result?.data.appliedProfile ?? prog?.appliedProfile : prog?.appliedProfile;
  // 右栏已写明当前存档；只有这份结果用的是另一份存档时，才在表格上方另行注明。
  // 存档的 TID 与 SID 只用来换算所示的 PID，是否异色由这一帧的随机数自行决定。
  const basis = profile && (!current || profile.version !== current.version || profile.tid !== current.tid || profile.sid !== current.sid) ? profile : null;
  // R.1：提交失败与旧作业操作失败只属于发起时的条件快照；表单已偏离绑定条件（stale）时退让给当前条件的校验或变更提示。
  const submitError = !stale && activeBinding?.jobId === null ? (activeBinding.submitError ?? '') : '';
  const activeActionError = submitError || (!stale && actionError && actionError.session === session && actionError.jobId === (job ?? null) ? actionError.message : '');
  const activeCancelError = busy && cancelError && cancelError.jobId === job ? cancelError.message : '';
  const failed = activeActionError || activeCancelError;
  const error = failed || prog?.errorDetails?.guidance || prog?.error || (pageError?.key === tableKey ? pageError.message : '');
  const selectedRow = sel === null ? undefined : rows[sel - page * PAGE_SIZE];
  const ivMin = q.filter.ivMin ?? [0, 0, 0, 0, 0, 0];
  const ivMax = q.filter.ivMax ?? [31, 31, 31, 31, 31, 31];
  const setIv = (min: number[], max: number[]) => setQ({ ...q, filter: { ...q.filter,
    ivMin: min.some((v) => v > 0) ? min : undefined, ivMax: max.some((v) => v < 31) ? max : undefined } });
  // 保持每项下限不超过上限，避免提交到后端时触发 ivMin > ivMax 校验失败；全部为默认 0–31 时回落为 undefined。
  const updateIvBound = (index: number, which: 'min' | 'max', value: number) => {
    const nextMin = [...ivMin];
    const nextMax = [...ivMax];
    if (which === 'min') {
      nextMin[index] = value;
      if (value > nextMax[index]) nextMax[index] = value;
    } else {
      nextMax[index] = value;
      if (value < nextMin[index]) nextMin[index] = value;
    }
    setIv(nextMin, nextMax);
  };
  // 在 12 个 IV 格之间按回车顺移或按 ← / → 跳转；渲染后再全选一次，避免上下限联动改值后光标落到末尾。
  const moveIvSlot = (slot: number, delta: -1 | 1) => {
    const inputs = ivBarRef.current?.querySelectorAll<HTMLInputElement>('input');
    const target = inputs?.[slot + delta];
    if (!target) return false;
    target.focus();
    target.select();
    requestAnimationFrame(() => {
      if (document.activeElement === target) target.select();
    });
    return true;
  };
  const handleIvKeyDown = (slot: number) => (event: KeyboardEvent<HTMLInputElement>) => {
    const input = event.currentTarget;
    if (event.key === 'Enter') {
      event.preventDefault();
      if (!moveIvSlot(slot, 1)) input.blur();
      return;
    }
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      const start = input.selectionStart ?? 0;
      const end = input.selectionEnd ?? 0;
      const len = input.value.length;
      const allSelected = start === 0 && end === len;
      const atEdge = event.key === 'ArrowLeft' ? start === 0 && end === 0 : start === len && end === len;
      if (allSelected || atEdge) {
        event.preventDefault();
        moveIvSlot(slot, event.key === 'ArrowLeft' ? -1 : 1);
      }
    }
  };

  const locked = exporting || copying || activity.mode !== 'normal', shown = isTauri && !prog?.cancelled ? prog?.matched ?? 0 : total;
  const parts = groupParts(q.filter).filter((part) => part.k !== 'shiny' || (q.filter.shiny ?? 'any') !== 'any');
  const items: StageItem<StaticTopic>[] = [
    { id: 'species', label: '目标', say: [spName(q.species), !!versionNote && bad('与存档版本不符')] },
    { id: 'range', label: '范围', say: [validRange ? `Adv ${fmtInt(q.initialAdv)} 至 ${fmtInt(q.initialAdv + q.extraAdv)}` : bad('数值超出范围'), q.offset > 0 && `offset ${fmtInt(q.offset)}`] },
    { id: 'lead', label: '队首', say: [q.lead === 'synchronize' ? `同步特性，性格${q.syncNature ?? '胆小'}` : q.lead === 'cuteCharm' ? `迷人之躯，${GENDER_TEXT[q.leadGender ?? 'female']}` : '不作限定'] },
    { id: 'filter', label: '筛选', say: parts.length ? parts.map((part) => (part.k === 'iv' ? `个体值 ${part.text}` : part.text)) : ['不限，全部列出'] },
  ];
  const wrong: Record<StaticTopic, boolean> = { species: !!versionNote, range: !validRange, lead: false, filter: false };
  for (const item of items) { item.bad = wrong[item.id]; item.tour = `static-item-${item.id}`; }
  // 操作失败须立刻看到：取消、复制或导出失败时推算可能仍在继续，不能被进度盖住。
  // 推算途中若表单条件已被改动，须同步提示条件已变更，同时保留取消入口。
  const status = failed || (error && !busy) ? { tone: 'bad', text: error } as const
    : starting ? { tone: 'busy', text: stale ? '条件已变更，正在提交上一组条件…' : '正在提交…' } as const
      : busy ? stale
        ? { tone: 'warn', text: `条件已变更，当前仍在推算旧条件（${pct.toFixed(0)}%，已得 ${fmtInt(prog?.matched ?? 0)} 只）` } as const
        : { tone: 'busy', text: `正在推算 ${pct.toFixed(0)}%，已得 ${fmtInt(prog?.matched ?? 0)} 只` } as const
        : !current ? { tone: 'warn', text: '尚缺玩家存档' } as const
          : versionNote ? { tone: 'warn', text: versionNote } as const
            : !validRange ? { tone: 'warn', text: '范围须为整数，且不超过上限' } as const
              : !s0ok || !s1ok ? { tone: 'warn', text: q.seed0 && q.seed1 ? 'Seed 不可用' : '尚缺 Seed' } as const
                : stale ? { tone: 'warn', text: '条件已变更，请重新生成' } as const
                  : prog?.done ? { tone: 'ok', text: prog.cancelled ? '已取消，仅列出已得部分' : '候选已生成' } as const : { tone: 'ok', text: '条件已齐备' } as const;

  // R.1：非编辑态展示旧作业选中标本时，页首立绘物种与该标本保持一致，避免修改目标未重算时头像与标本脱节。
  const tileSpecies = !topic && selectedRow ? (selectedRow.species || activeBinding?.query.species || q.species) : q.species;

  return (
    <div className={'dk st' + (!topic && job ? ' one' : '')} data-topic={topic || (job ? 'rows' : 'rest')}>
      <TargetTint id={q.species} />
      <header className="dk-head">
        {(topic || job) && <button className="dk-tile" onClick={() => (topic ? back() : setTopic('species'))} aria-label={topic ? '收起' : '更换目标'} title={topic ? '收起（Esc）' : '更换目标'}><Mark /><TargetTile className="hs-tile" id={tileSpecies} shiny={!topic && !!selectedRow && selectedRow.shiny !== 'none'} /></button>}
        <div className="dk-title"><h1>定点数据</h1></div>
        {topic && <div className="hs-acts"><button className="btn hs-done" onClick={back} data-testid="stage-done">完成</button></div>}
        {topic ? <p className="dk-lead">{spName(q.species)}</p>
          : job ? selectedRow ? <Specimen row={selectedRow} stats={selectedRow.stats} testId="static-one" tour="static-one"
            acts={<button className="btn ghost icon" disabled={!canSort || copying || exporting} onClick={() => void doCopy(selectedRow.adv)} aria-label="复制选中" title="复制此行"><I.copy s={15} /></button>} /> : <p className="dk-lead">{spName(q.species)}</p>
            : <p className="dk-lead">由一对 Seed 逐帧推算性格、个体值与异色，无须连接设备</p>}
      </header>

      {topic ? (
        <section ref={stage.body} key={topic} tabIndex={-1} className={'hs-body at-' + topic} data-testid={'stage-' + topic} data-tour="static-stage">
          {topic === 'species' && <div className="hs-tgt">
            {versionNote && <div className="callout warn" role="alert" data-testid="version-conflict"><I.warn s={14} /><span>{versionNote}</span><button className="btn sm" onClick={openSaves}>切换存档</button></div>}
            <SpeciesPicker value={q.species} options={spOpts} onChange={(species) => setQ({ ...q, species })} label="目标宝可梦" testId="static-species" />
          </div>}
          {topic === 'range' && <><h2>推算范围</h2><div className="hs-rows">
            <div className="lrow">{rowKey(<label htmlFor="st-from">初始帧</label>, '自此帧起推算。')}<NumInput id="st-from" className="soft" width="var(--ctl-w)" value={q.initialAdv} min={0} max={ADV_MAX} onChange={(v) => setQ({ ...q, initialAdv: v })} /></div>
            <div className="lrow">{rowKey(<label htmlFor="st-extra">追加帧数</label>, '自初始帧起继续推算的帧数。符合条件的候选至多保留 5,000,000 条，超出时请缩小范围或收紧筛选。')}<NumInput id="st-extra" className="soft" width="var(--ctl-w)" value={q.extraAdv} min={0} max={EXTRA_MAX} step={10000} onChange={(v) => setQ({ ...q, extraAdv: v })} /></div>
            <div className="lrow">{rowKey(<label htmlFor="st-offset">offset</label>, '推算时额外跳过的帧数，不计入表中的 Adv。')}<NumInput id="st-offset" className="soft" width="var(--ctl-w)" value={q.offset} min={0} max={OFFSET_MAX} onChange={(v) => setQ({ ...q, offset: v })} /></div>
          </div></>}
          {topic === 'lead' && <><h2>队首</h2>
            <div className="st-leads" role="radiogroup" aria-label="队首">
              {([['none', '不作限定', '性格与性别皆由随机数决定。'], ['synchronize', '同步', '对手的性格必与队首一致。'], ['cuteCharm', '迷人之躯', '对手有三分之二的概率与队首性别相异。']] as const).map(([v, name, note]) => (
                <button key={v} type="button" role="radio" aria-checked={q.lead === v} className={q.lead === v ? 'on' : undefined} data-lead={v}
                  onClick={() => setQ({ ...q, lead: v, syncNature: v === 'synchronize' ? q.syncNature ?? '胆小' : undefined })}><i /><span><b>{name}</b><small>{note}</small></span></button>
              ))}
            </div>
            {q.lead === 'synchronize' && <div className="lrow st-extra">{rowKey('队首性格')}<SearchSelect value={q.syncNature ?? '胆小'} options={natSync} onChange={(v) => setQ({ ...q, syncNature: v })} width={160} placeholder="按名称查找" testId="static-sync" ariaLabel="同步性格" /></div>}
            {q.lead === 'cuteCharm' && <div className="lrow st-extra">{rowKey('队首性别')}<Seg value={q.leadGender ?? 'female'} onChange={(leadGender) => setQ({ ...q, leadGender })} options={[{ v: 'female', l: '雌性' }, { v: 'male', l: '雄性' }]} /></div>}
          </>}
          {topic === 'filter' && <><h2>筛选</h2>
            <div className="st-filter">
              <div className="lrow">{rowKey('异色')}<Seg value={q.filter.shiny ?? 'any'} label="异色" onChange={(v) => setQ({ ...q, filter: { ...q.filter, shiny: v } })} options={[{ v: 'any', l: '不限' }, { v: 'none', l: '非闪' }, { v: 'either', l: '闪光' }, { v: 'star', l: '星闪' }, { v: 'square', l: '方闪' }]} /></div>
              <div className="lrow">{rowKey('性格')}<SearchSelect value={q.filter.natures?.[0] ?? ''} options={natAny} onChange={(v) => setQ({ ...q, filter: { ...q.filter, natures: v ? [v] : undefined } })} width={160} placeholder="按名称查找" testId="static-nature" ariaLabel="筛选性格" /></div>
              <div className="st-ivh">个体值<small>划过珠子即可划定范围，亦可直接填写</small><span className="sp" />
                {(q.filter.ivMin || q.filter.ivMax) && <button type="button" className="btn link" onClick={() => setQ({ ...q, filter: { ...q.filter, ivMin: undefined, ivMax: undefined } })}>全部不限</button>}</div>
              <div ref={ivBarRef}>
                <Abacus label="个体值范围" tour="static-iv" onRange={(i, lo, hi) => setIv(ivMin.map((v, k) => (k === i ? lo : v)), ivMax.map((v, k) => (k === i ? hi : v)))}
                  rows={STATS.map((name, i) => ({ label: name, lit: (v) => v >= ivMin[i] && v <= ivMax[i], sure: ivMin[i] === ivMax[i], end: <>
                    <NumInput value={ivMin[i]} min={0} max={31} aria-label={`${name}个体值下限`} onFocus={(e) => e.currentTarget.select()} onKeyDown={handleIvKeyDown(i * 2)} onChange={(v) => updateIvBound(i, 'min', v)} />
                    <span className="dim">至</span>
                    <NumInput value={ivMax[i]} min={0} max={31} aria-label={`${name}个体值上限`} onFocus={(e) => e.currentTarget.select()} onKeyDown={handleIvKeyDown(i * 2 + 1)} onChange={(v) => updateIvBound(i, 'max', v)} />
                  </> }))} />
              </div>
            </div>
          </>}
        </section>
      ) : !job ? (
        <div className="st-rest">
          <button className="st-hero" onClick={() => setTopic('species')} aria-label="更换目标" tabIndex={-1}><Mark /><TargetTile className="hs-tile" id={q.species} /></button>
          <button className="hs-name" onClick={(e) => { stage.mark(e); setTopic('species'); }} title="更换目标" data-testid="change-target"><span>{spName(q.species)}</span><I.sliders s={17} /></button>
        </div>
      ) : (
        <section className="sh sh-cand" data-tour="static-rows">
          <div className="sh-bar">
            {prog?.error ? <b>推算未能完成</b> : <b className="num" data-testid={prog?.done ? 'result-count' : undefined}>{prog?.done ? `共 ${fmtInt(shown)} 只候选` : `已得 ${fmtInt(prog?.matched ?? 0)} 只`}</b>}
            {prog && <span className="dim num">已推算 {fmtInt(prog.scanned)} 帧{basis && `，PID 依 ${VERSION_LABELS[basis.version]} ${basis.tid} / ${basis.sid} 换算`}{profile?.pid && `，PID ${profile.pid}`}</span>}
            <span className="sp" />
            <FindBox value={find} label="查找 Adv、PID 或 EC" placeholder="Adv、PID 或 EC" disabled={!canSort} onChange={(value) => { findRevision.current += 1; setFind(value); }} onFind={() => void doFind()} />
          </div>
          <div className="sh-wrap">
            <table data-testid="static-table">
              <thead>
                <tr>
                  {th('adv', 'Adv')}
                  {th('shiny', '异色')}
                  {th('nature', '性格')}
                  {IV_COLUMNS.map(([key, label]) => th(key, label, 'r'))}
                  <th>特性</th>
                  <th>性别</th>
                  <th>PID</th>
                  <th>EC</th>
                  <th>个性</th>
                  {th('ivsum', '总和', 'r')}
                  <th title="捕获等级、努力值为 0 时的能力值，依次为 HP、攻击、防御、特攻、特防、速度">能力值</th>
                  {th('height', '身高', 'r')}
                  {th('weight', '体重', 'r')}
                </tr>
              </thead>
              <tbody ref={tableBody}>
                {rows.map((r, i) => {
                  const gi = page * PAGE_SIZE + i;
                  return (
                    <tr key={r.adv + ':' + i} title={r.matchedGroups?.length ? `命中条件组 ${r.matchedGroups.map((index) => index + 1).join('、')}` : undefined} data-i={gi} tabIndex={0} aria-selected={sel === gi} className={r.shiny !== 'none' ? 'hl-gold' : undefined} onClick={() => setSel(gi)}
                      onKeyDown={(event) => {
                        const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0, next = step > 0 ? event.currentTarget.nextElementSibling : step ? event.currentTarget.previousElementSibling : null;
                        if (event.key !== 'Enter' && event.key !== ' ' && !step) return;
                        event.preventDefault();
                        if (!step) setSel(gi); else if (next) { (next as HTMLElement).focus(); setSel(gi + step); }
                      }}>
                      <td>{fmtInt(r.adv)}</td>
                      <td><Shiny v={r.shiny} /></td>
                      <td>{r.nature}</td>
                      {r.ivs.map((v, k) => <td key={k} className="r"><IvCell v={v} /></td>)}
                      <td>{ABILITY_TEXT[r.ability]}</td>
                      <td>{GENDER_TEXT[r.gender]}</td>
                      <td>{r.pid}</td>
                      <td>{r.ec}</td>
                      <td>{r.characteristic}</td>
                      <td className="r">{r.ivs.reduce((a, b) => a + b, 0)}</td>
                      <td>{r.stats?.join(' / ') ?? '—'}</td>
                      <td className="r">{r.height}</td>
                      <td className="r">{r.weight}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {result?.key === tableKey && !rows.length && prog?.done && !prog.cancelled && !prog.error && <p className="sh-none">范围内没有符合条件的候选。可放宽筛选，或增加追加帧数。</p>}
          </div>
          <footer className="sh-foot">
            <Pager page={page} size={PAGE_SIZE} total={total} onPage={changePage} unit="只" counted busy={!canPage} />
            <span className="sp" />
            {exporting && (saving ? <span role="status" className="dim">正在保存…</span> : transferId && <button className="btn ghost" onClick={() => {
              const reqBackend = currentBackend();
              const reqSession = getState().session;
              const targetJob = job ?? null;
              if (!reqBackend) return;
              void reqBackend.request('transfer.cancel', { operationId: transferId }).catch((err: unknown) => {
                if (mounted.current && isSameConnection(reqBackend, reqSession)) {
                  setActionError({ session: reqSession, jobId: targetJob, message: errorText(err) });
                }
              });
            }}><Spinner s={13} />取消导出</button>)}
            <button className="btn ghost" disabled={!total || !canSort || copying || exporting} onClick={() => void doCopy()}>{copying && <Spinner s={13} />}复制全部</button>
            <button className="btn ghost" disabled={!canSort || prog?.cancelled || locked} onClick={() => doExport('txt')}>导出 TXT</button>
            <button className="btn" disabled={!canSort || prog?.cancelled || locked} onClick={() => doExport('csv')} data-testid="export-csv">{exporting && <Spinner s={13} />}导出 CSV</button>
          </footer>
        </section>
      )}

      <StageSide items={items} stage={stage} tail={<RowLink label="存档" tour="static-save" bad={!current} onClick={openSaves} title="依此存档的版本核对目标，并以其 TID 与 SID 换算所示的 PID">{current ? `${VERSION_LABELS[current.version]}，${current.tid} / ${current.sid}` : '尚未建立'}</RowLink>}
        top={<SeedRows value={q} valid={(word) => SEED_RE.test(word)} onChange={(pair) => setQ({ ...q, ...pair })} ids={['seed0', 'seed1']} tour="static-seed" />}>
        <GoStatus tone={status.tone} testId="static-status" action={busy ? <button className="btn" disabled={starting || cancelling} onClick={cancel}>{cancelling ? '正在取消…' : '取消'}</button>
          : lastSeed?.seed0 && lastSeed.seed0 !== q.seed0 ? <button className="btn" onClick={() => setQ({ ...q, seed0: lastSeed.seed0!, seed1: lastSeed.seed1! })} title="填入「测种与校正」最近一次求得的 Seed">填入测种结果</button> : undefined}>{status.text}</GoStatus>
        <button className="btn primary lg" disabled={!ready || starting || locked} onClick={run} data-testid="generate" data-tour="static-generate">{starting ? <Spinner /> : <I.play s={15} />}生成候选</button>
      </StageSide>
    </div>
  );
}
