import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import type { Commands, TidRow, TidTableQuery } from '../contract/types';
import { api, toast, useStore } from '../store';
import { errorText } from '../lib/frames';
import { fmtDateTime, fmtDuration, fmtInt, normSeed, tid6 } from '../lib/format';
import { NumInput, Seg } from '../ui/common';
import { Blank, Desk, DeskSide, FindBox, GoStatus, Pager, Row, RowLink, SeedRows } from '../ui/desk';
import { I, Spinner } from '../ui/icons';
import { NumberBalls } from '../ui/NumberBalls';

export interface TidTableSeed {
  seed0: string;
  seed1: string;
  adv?: number;
  measuredAt?: number;
}

type TableSource = { tableId: string } | { runId: string; round: number };
const PAGE_SIZE = 200;
const MAX_RANGE = 1_000_000_000;
const MAX_SORT_ROWS = 2_000_000;
const SEED = /^(?:0x)?[\da-f]{1,16}$/i;
const COLUMNS = [
  ['adv', 'Adv'], ['display', '六位号码'], ['tid', 'TID'], ['sid', 'SID'], ['tsv', 'TSV'],
  ['elapsedMs', '相对用时'], ['arrivalAt', '预计到达'],
] as const;
type Sort = { key: (typeof COLUMNS)[number][0]; dir: 1 | -1 };
const DEFAULT_SORT: Sort = { key: 'adv', dir: 1 };
let seedDraft: TidTableSeed = { seed0: '', seed1: '' };
let rangeDraft = 204;

// SPEC-28：切回自动 TID 会卸载本页，网关却只保留最近一次成功发布的手动表。
// 让重新进入的页面也能接到回执，用提交对象区分同一输入的连续两次请求。
type TableState = {
  completed?: { query: TidTableQuery; result: Commands['tid.table.generate']['res'] };
  pending?: TidTableQuery;
  cancelling?: boolean;
  error?: { query: TidTableQuery; message: string };
};
let tableState: TableState = {};
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
function updateTable(change: Partial<TableState>) {
  tableState = { ...tableState, ...change };
  for (const listener of listeners) listener();
}

// SPEC-28：匹配和「仅目标」均按提交时的号码集合计算，顺序无关。测种位置和时间还会改变到达时间列。
function sameQuery(a: TidTableQuery, b: TidTableQuery) {
  if (a.seed0 !== b.seed0 || a.seed1 !== b.seed1 || a.range !== b.range || a.adv !== b.adv || a.measuredAt !== b.measuredAt) return false;
  if (a.targets === b.targets) return true;
  const left = new Set(a.targets), right = new Set(b.targets);
  return left.size === right.size && [...left].every((id) => right.has(id));
}

const validSeed = (value: TidTableSeed) => [value.seed0, value.seed1].every((word) => SEED.test(word))
  && [value.seed0, value.seed1].some((word) => !/^0+$/.test(normSeed(word)));

export function TidIdTable({ tabs, targets, handoff, consumeHandoff, onTargets }: {
  tabs: ReactNode;
  targets?: number[];
  handoff?: TidTableSeed;
  consumeHandoff: () => void;
  /** 去改目标号码。目标池归自动 TID 保管，这里只借用。 */
  onTargets?: () => void;
}) {
  const [seed, setSeed] = useState(seedDraft);
  const [range, setRange] = useState(rangeDraft);
  const { completed, pending, cancelling = false, error } = useSyncExternalStore(subscribe, () => tableState);
  const handledHandoff = useRef<TidTableSeed>();
  const valid = validSeed(seed) && Number.isInteger(range) && range >= 0 && range <= MAX_RANGE;
  const queryFor = (value: TidTableSeed): TidTableQuery => ({
    ...value, seed0: normSeed(value.seed0), seed1: normSeed(value.seed1), range, targets,
  });
  const query = valid && targets !== undefined ? queryFor(seed) : undefined;
  const generated = query && completed && sameQuery(query, completed.query) ? completed.result : undefined;
  const generating = !!(query && pending && sameQuery(query, pending));

  const editSeed = (value: TidTableSeed) => {
    seedDraft = value;
    setSeed(value);
  };
  const generate = async (request: TidTableQuery) => {
    if (tableState.cancelling) return;
    const previous = tableState.completed;
    updateTable({ pending: request, error: undefined });
    try {
      const result = await api().request('tid.table.generate', request);
      // SPEC-28：成功发布已替换旧表，即使回执晚于取消确认也不能沿用旧 ID。后续请求已发布的表不受影响。
      if (tableState.pending !== request) {
        if (previous && tableState.completed === previous) updateTable({ completed: undefined });
        return;
      }
      updateTable({ completed: tableState.cancelling ? undefined : { query: request, result }, pending: undefined, error: undefined });
    } catch (err) {
      if (tableState.pending !== request) return;
      updateTable({ pending: undefined, error: tableState.cancelling ? undefined : { query: request, message: errorText(err) } });
    }
  };
  const cancel = async (request: TidTableQuery) => {
    // SPEC-28：取消命令没有表 ID，等网关确认再允许下一次生成，防止切页后误取消新作业。
    if (tableState.pending !== request || tableState.cancelling) return;
    updateTable({ cancelling: true, error: undefined });
    try {
      await api().request('tid.table.cancelGeneration', {});
      updateTable({ pending: undefined, cancelling: false });
    } catch (err) {
      // 取消发送失败时原作业仍可能在跑，保留等待和再次取消的入口。
      updateTable({ cancelling: false, error: { query: request, message: errorText(err) } });
    }
  };

  useEffect(() => {
    // SPEC-28：配置加载中不等同于空池，测种交接须等实际号码就绪再消费。
    if (!handoff || targets === undefined || cancelling || handledHandoff.current === handoff) return;
    handledHandoff.current = handoff;
    editSeed(handoff);
    consumeHandoff?.();
    if (validSeed(handoff)) void generate(queryFor(handoff));
  }, [handoff, targets, cancelling]);

  const stale = !!query && !!completed && !generated && !generating;
  const failed = query && error && sameQuery(query, error.query) ? error.message : '';
  const status = cancelling ? { tone: 'busy', text: '正在取消…' } as const
    : failed ? { tone: 'bad', text: failed } as const // 取消请求失败时推算仍在进行，先说明失败，「取消生成」照常可用
      : pending ? { tone: 'busy', text: '正在推算…' } as const
        : !validSeed(seed) ? { tone: 'warn', text: seed.seed0 && seed.seed1 ? 'Seed 不可用' : '尚缺 Seed' } as const
          : stale ? { tone: 'warn', text: '条件已变更，请重新生成' } as const
            : generated ? { tone: 'ok', text: 'ID 表已生成' } as const : { tone: 'ok', text: '条件已齐备' } as const;
  const hits = generated ? generated.matchCount ?? generated.matches.length : 0, first = generated && (generated.targetAdv ?? generated.matches[0]);
  return (
    <Desk title="TID 乱数" tabs={tabs} testId="tid-id-table" className="idt"
      lead={generated ? <>自 Adv 0 起，共 <b>{fmtInt(generated.total)}</b> 帧{targets?.length ? hits ? <>，目标号码出现 <b>{fmtInt(hits)}</b> 次{first !== undefined && `，最早于 Adv ${fmtInt(first)}`}</> : '，其中没有目标号码' : ''}</> : '由一对 Seed 推算此后每一帧的 TID 与 SID'}>
      {generated ? <TidRows key={generated.tableId} source={{ tableId: generated.tableId }} matches={generated.matches}
        matchCount={generated.matchCount} target={first} />
        : <Blank art={<Column busy={generating} />} title={generating ? '正在推算每一帧的号码' : stale ? '条件已变更' : '尚未生成'}>
          {generating ? '范围较大时需稍候片刻，期间可以离开此页。' : stale ? '重新生成后，此处列出新的号码。' : '在右侧填入 Seed0 与 Seed1，再点「生成 ID 表」。'}
        </Blank>}
      <DeskSide go={<>
        <GoStatus tone={status.tone} testId="tid-table-status" action={pending && <button className="btn" disabled={cancelling} onClick={() => void cancel(pending)}>取消生成</button>}>{status.text}</GoStatus>
        <button className="btn primary lg" data-testid="tid-table-generate" data-tour="idt-generate" disabled={!query || generating || cancelling} onClick={() => query && void generate(query)}>
          {generating ? <Spinner /> : <I.play s={15} />}生成 ID 表
        </button>
      </>}>
        <SeedRows value={seed} valid={(word) => SEED.test(word)} onChange={editSeed} ids={['tid-table-seed0', 'tid-table-seed1']} tour="idt-seed" />
        <Row as="label" label="范围" tour="idt-range">
          <span className="nowrap">Adv 0 至</span>
          <NumInput aria-label="ID 表搜索范围" className="dk-in" width={128} value={range} min={0} max={MAX_RANGE} onChange={(value) => { rangeDraft = value; setRange(value); }} />
        </Row>
        <RowLink label="目标" tour="idt-targets" onClick={() => onTargets?.()} title="前往自动 TID 修改目标号码">{targets?.length ? `${fmtInt(targets.length)} 个号码，取自自动 TID` : '自动 TID 尚未设定号码'}</RowLink>
        <Row label="计时">{seed.measuredAt !== undefined ? `Adv ${fmtInt(seed.adv ?? 0)} 测于 ${fmtDateTime(seed.measuredAt)}` : '手填 Seed，仅计相对用时'}</Row>
      </DeskSide>
    </Desk>
  );
}

/** 还没有表时的示意：一帧一串号码，往下渐隐。推算期间自上而下依次亮起。 */
function Column({ busy }: { busy: boolean }) {
  return <div className={'idt-col' + (busy ? ' busy' : '')} aria-hidden="true">{[0, 1, 2, 3].map((i) => <NumberBalls key={i} text="000000" lit={0} />)}</div>;
}

export function TidRows({ source, matches, matchCount, target, currentAdv, defaultOnly = false }: {
  source: TableSource;
  matches: number[];
  matchCount?: number;
  target?: number;
  currentAdv?: number;
  defaultOnly?: boolean;
}) {
  const [only, setOnly] = useState(defaultOnly);
  const [page, setPage] = useState(0);
  const [selectedSort, setSort] = useState<Sort>(DEFAULT_SORT);
  const [fullTotal, setFullTotal] = useState<number>();
  const viewTotal = only ? matchCount ?? matches.length : fullTotal;
  const overSortLimit = (viewTotal ?? 0) > MAX_SORT_ROWS;
  const sort = overSortLimit && selectedSort.key !== 'adv' ? DEFAULT_SORT : selectedSort;
  const [result, setResult] = useState<{ key: string; total: number; rows: TidRow[] }>();
  const [selected, setSelected] = useState<number>();
  const [prefix, setPrefix] = useState('');
  const [error, setError] = useState('');
  const [transfer, setTransfer] = useState<{ id: string; copy: boolean }>();
  /** 这张表带有预计到达时间。读下一页时沿用上一页的判断，这一列不会忽隐忽现。 */
  const [timed, setTimed] = useState(false);
  const activity = useStore((s) => s.activity);
  const saving = activity.blockers.some((item) => item.id === transfer?.id && item.stage === 'saving');
  const [locating, setLocating] = useState(false);
  const view = useRef(0);
  const table = useRef<HTMLTableSectionElement>(null);
  const scrollTo = useRef<number>();
  const tableId = 'tableId' in source ? source.tableId : undefined;
  const runId = 'runId' in source ? source.runId : undefined;
  const round = 'round' in source ? source.round : undefined;
  const key = `${tableId}:${runId}:${round}:${only}:${page}:${sort.key}:${sort.dir}`;
  useEffect(() => {
    let active = true;
    setFullTotal(undefined);
    api().request('tid.rows', { tableId, runId, round, offset: 0, limit: 0, onlyTargets: false }).then(({ total }) => {
      if (active) setFullTotal(total);
    }).catch(() => {});
    return () => { active = false; };
  }, [tableId, runId, round]);
  const total = result?.total ?? 0;
  const rows = result?.key === key ? result.rows : [];
  const selectedRow = rows.find((row) => row.adv === selected);
  const hasData = total > 0 || (only && !!result);

  useEffect(() => {
    let current = true;
    setError('');
    api().request('tid.rows', { tableId, runId, round, offset: page * PAGE_SIZE, limit: PAGE_SIZE, onlyTargets: only, sort })
      .then((response) => { if (current) { setResult({ ...response, key }); if (response.rows.some((row) => row.arrivalAt !== undefined)) setTimed(true); } })
      .catch((err: unknown) => { if (current) setError(errorText(err)); });
    return () => { current = false; };
  }, [tableId, runId, round, only, page, sort, key]);

  useEffect(() => {
    if (result?.key !== key || scrollTo.current === undefined) return;
    const row = table.current?.querySelector(`[data-adv="${scrollTo.current}"]`);
    if (row) {
      row.scrollIntoView({ block: 'center' });
      scrollTo.current = undefined;
    }
  }, [result, key, selected]);

  const changeView = () => {
    view.current += 1;
    setLocating(false);
    setSelected(undefined);
    scrollTo.current = undefined;
  };
  const locate = async (query: { findPrefix: string } | { targetAdv: number }) => {
    const revision = ++view.current;
    const targeting = 'targetAdv' in query;
    const targetsOnly = !targeting && only;
    const locateSort = !targetsOnly && (fullTotal ?? 0) > MAX_SORT_ROWS ? DEFAULT_SORT : sort;
    setLocating(true);
    setError('');
    try {
      const response = await api().request('tid.rows', { ...source, ...query, offset: 0, limit: 0, sort: locateSort, onlyTargets: targetsOnly });
      if (revision !== view.current) return;
      if (response.foundIndex === undefined) {
        toast('没有哪一列以此开头', 'warn');
        return;
      }
      const offset = response.foundIndex;
      const found = await api().request('tid.rows', { ...source, offset, limit: 1, sort: locateSort, onlyTargets: targetsOnly });
      if (revision !== view.current || !found.rows[0]) return;
      scrollTo.current = found.rows[0].adv;
      setSelected(found.rows[0].adv);
      setOnly(targetsOnly);
      setSort(locateSort);
      setPage(Math.floor(offset / PAGE_SIZE));
    } catch (err) {
      if (revision === view.current) setError(errorText(err));
    } finally {
      if (revision === view.current) setLocating(false);
    }
  };
  const send = async (command: 'tid.table.copy' | 'tid.table.export', adv?: number) => {
    const operationId = crypto.randomUUID();
    setTransfer({ id: operationId, copy: command === 'tid.table.copy' });
    setError('');
    try {
      const response = await api().request(command, { ...source, adv, operationId });
      if (response.cancelled) return;
      const action = command === 'tid.table.copy' ? '复制' : '导出';
      toast(`已${action} ${fmtInt(response.rows)} 行`, 'good');
    } catch (err) {
      setError(errorText(err));
    } finally {
      setTransfer(undefined);
    }
  };
  const cancel = () => void api().request('tid.table.cancelTransfer', { operationId: transfer?.id }).catch((err: unknown) => setError(errorText(err)));
  const find = () => { if (prefix.trim()) void locate({ findPrefix: prefix.trim() }); };
  const go = (value: number) => { changeView(); setPage(value); };
  const matched = new Set(matches);
  // 手填 Seed 没有测种时刻，整列都是空的，不占地方。
  const columns = COLUMNS.filter(([id]) => id !== 'arrivalAt' || timed);
  const locked = Boolean(transfer) || activity.mode !== 'normal', hits = matchCount ?? matches.length;

  return (
    <section className="sh" data-testid="tid-rows" data-tour="idt-rows">
      <div className="sh-bar">
        <Seg value={only ? 'targets' : 'all'} label="显示范围" onChange={(value) => { changeView(); setOnly(value === 'targets'); setPage(0);
          if (value === 'all' && (fullTotal ?? 0) > MAX_SORT_ROWS) setSort(DEFAULT_SORT); }}
          options={[{ v: 'all', l: '全部' }, { v: 'targets', l: `仅目标 ${fmtInt(hits)}` }]} />
        <FindBox value={prefix} label="按任意一列的开头查找" placeholder="任意一列的开头" busy={locating} onFind={() => { if (!locating) find(); }}
          onChange={(value) => { view.current += 1; setLocating(false); setPrefix(value); }} />
        <button className="btn ghost" disabled={target === undefined || locating} onClick={() => target !== undefined && void locate({ targetAdv: target })}><I.target s={15} />定位目标</button>
      </div>
      {overSortLimit && <p className="hs-p">超过 2,000,000 行时仅能按 Adv 排序，可改看目标或缩小范围。</p>}
      {error && <div className="callout warn" role="alert">{error}</div>}
      <div className="sh-wrap">
        <table data-testid="tid-table">
          <thead><tr>{columns.map(([id, label]) => (
            <th key={id} aria-sort={sort.key === id ? sort.dir === 1 ? 'ascending' : 'descending' : 'none'}>
              <button disabled={id !== 'adv' && (overSortLimit || viewTotal === undefined)} onClick={() => {
                changeView(); setPage(0); setSort({ key: id, dir: sort.key === id && sort.dir === 1 ? -1 : 1 });
              }}>{label}{sort.key === id && <i className="arr" />}</button>
            </th>
          ))}</tr></thead>
          <tbody ref={table}>
            {rows.map((row) => {
              const hit = row.adv === target ? 'gold' : matched.has(row.adv) ? 'sky' : undefined;
              return (
                <tr key={row.adv} tabIndex={0} aria-selected={selected === row.adv} data-adv={row.adv}
                  className={[hit === 'gold' ? 'hl-gold' : hit && 'hl', currentAdv !== undefined && row.adv < currentAdv && 'past'].filter(Boolean).join(' ')}
                  onClick={() => setSelected(row.adv)} onKeyDown={(event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setSelected(row.adv); } }}>
                  <td>{fmtInt(row.adv)}</td>
                  <td className="idt-no" title={hit === 'gold' ? runId === undefined ? '最先出现的目标号码' : '本轮锁定的目标号码' : hit ? '目标号码' : undefined}>{hit ? <><NumberBalls text={tid6(row.display)} tone={hit} thread={false} /><span className="sr">{tid6(row.display)}</span></> : tid6(row.display)}</td>
                  <td>{row.tid}</td><td>{row.sid}</td><td>{row.tsv}</td>
                  <td>{row.elapsedMs == null ? '—' : fmtDuration(row.elapsedMs)}</td>
                  {timed && <td>{row.arrivalAt === undefined ? '—' : fmtDateTime(row.arrivalAt)}</td>}
                </tr>
              );
            })}
          </tbody>
        </table>
        {result?.key === key && !rows.length && <p className="sh-none">{only ? '范围内没有目标号码。' : '没有可显示的号码。'}</p>}
      </div>
      <footer className="sh-foot">
        {result?.key === key ? <Pager page={page} size={PAGE_SIZE} total={total} onPage={go} /> : <Spinner />}
        <span className="sp" />
        {transfer && (saving ? <span role="status" className="dim">正在保存…</span> : <button className="btn ghost" onClick={cancel}><Spinner s={13} />{transfer.copy ? '取消复制' : '取消导出'}</button>)}
        <button className="btn ghost" disabled={!selectedRow || locked} onClick={() => selectedRow && void send('tid.table.copy', selectedRow.adv)}>复制选中</button>
        <button className="btn ghost" disabled={!hasData || locked} onClick={() => void send('tid.table.copy')}>复制全部</button>
        <button className="btn" disabled={!hasData || locked} onClick={() => void send('tid.table.export')}>导出 CSV</button>
      </footer>
    </section>
  );
}
