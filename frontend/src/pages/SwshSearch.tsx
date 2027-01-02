import { useEffect, useMemo, useRef, useState } from 'react';
import type { Backend, SwshForm, SwshOptions, SwshPage } from '../contract/types';
import { currentBackend, getState, refreshSwsh, setSwsh, toast, useStore } from '../store';
import { errorText } from '../lib/frames';
import { fmtInt } from '../lib/format';
import { activeSwshSave, SWSH_VERSION_LABELS } from '../lib/swsh-saves';
import {
  areaName, beforeParts, filterParts, kindLabel, leadParts, problemsOf, rangeParts, requestOf, seedOk, seedProblem, shinyLocked, speciesName, targetParts, type SwshDraft, type SwshTopic,
} from '../lib/swsh-search';
import { loadArt, TargetTint } from '../ui/common';
import { DeskPending, GoStatus, Pager, RowLink, SeedRows } from '../ui/desk';
import { TargetTile } from '../ui/handoff';
import { I, Spinner } from '../ui/icons';
import { openSaves, useSwshSaves } from '../ui/Saves';
import { bad, StageSide, useTopic, type StageItem } from '../ui/stage';
import { Mark } from '../ui/Target';
import { columnsOf, SwshSpecimen } from './SwshTable';
import { BeforePanel, FilterPanel, LeadPanel, RangePanel, TargetPanel, type PanelProps } from './SwshTopics';
import './static.css';
import './swsh.css';

const PAGE_SIZE = 200;
const PANELS: Record<SwshTopic, (props: PanelProps) => JSX.Element> = { target: TargetPanel, lead: LeadPanel, before: BeforePanel, range: RangePanel, filter: FilterPanel };
/** 跨卸载递增的提交序号：切页后迟到的受理回执不能盖掉更新的搜索（R.4）。 */
let submitSeq = 0;
/** R.4：回执到达时仍是发起请求的那个后端和会话。 */
const sameLink = (from: Backend, session: number) => currentBackend() === from && getState().session === session;

/** 这只宝可梦有没有图可画。图标只覆盖一部分图鉴，没有的页面只写名字。 */
function useHasArt(dex: number | undefined) {
  const [has, setHas] = useState<{ dex: number; ok: boolean } | null>(null);
  useEffect(() => {
    if (!dex) return;
    let live = true;
    void loadArt(dex).then((art) => { if (live) setHas({ dex, ok: !!art }); });
    return () => { live = false; };
  }, [dex]);
  return !!dex && has?.dex === dex && has.ok;
}

/** 剑盾旷野搜索：由一对 Seed 推算往后每一帧会遇到什么，不需要连接设备。 */
export function SwshSearchPage() {
  const saves = useSwshSaves();
  const options = useStore((s) => s.swsh.options), draft = useStore((s) => s.swsh.draft), error = useStore((s) => s.swsh.error);
  if (!options || !draft || !saves) {
    return <DeskPending title="旷野搜索" what="剑盾设置" error={error} onRetry={() => { setSwsh({ error: '' }); refreshSwsh().catch(() => undefined); }} />;
  }
  return <Search options={options} draft={draft} />;
}

function Search({ options, draft }: { options: SwshOptions; draft: SwshDraft }) {
  const { form } = draft;
  const session = useStore((s) => s.session), activity = useStore((s) => s.activity);
  const save = activeSwshSave(useStore((s) => s.swsh.saves));
  const binding = useStore((s) => s.swsh.binding), job = binding?.jobId ?? null;
  const progress = useStore((s) => (job ? s.swsh.progress[job] : undefined));
  const stage = useTopic<SwshTopic>(), { topic, setTopic, back } = stage;
  const [page, setPage] = useState(0);
  const [selected, setSelected] = useState(0);
  const [result, setResult] = useState<{ key: string; data: SwshPage } | null>(null);
  /** 操作失败的原因，只属于当时的那次搜索。 */
  const [failure, setFailure] = useState<{ job: string | null; text: string } | null>(null);
  const [cancelling, setCancelling] = useState<string | null>(null);
  const [copying, setCopying] = useState(false);
  const [transfer, setTransfer] = useState<string | null>(null);
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);

  // ───────── 条件 ─────────
  const version = save?.version ?? 'SW';
  const change = (patch: Partial<SwshForm>) => setSwsh({ draft: { ...draft, form: { ...form, ...patch } } });
  const problems = problemsOf(options, version, form), seedWrong = seedProblem(draft);
  // 条件还没填全时也要用请求来写摘要，存档只影响其中的档案部分。
  const request = useMemo(() => requestOf(options, draft, save ?? { id: '', name: '', version, tid: 0, sid: 0, shinyCharm: false, markCharm: false }), [options, draft, save, version]);
  const key = JSON.stringify(request), stale = !!binding && JSON.stringify(binding.request) !== key;
  const problem = !save ? '尚未建立存档' : seedWrong || Object.values(problems)[0] || '';
  const locked = shinyLocked(options, version, form);

  // ───────── 搜索 ─────────
  const submitting = !!binding?.submitting, done = !!progress?.done;
  const busy = submitting || (!!job && !done);
  const run = async () => {
    const from = currentBackend(), since = getState().session;
    if (!from || problem || getState().swsh.binding?.submitting) return;
    const seq = ++submitSeq, current = () => seq === submitSeq && sameLink(from, since);
    setFailure(null);
    setSwsh({ binding: { jobId: null, request, submitting: true } });
    try {
      const { jobId } = await from.request('swsh.search', { request });
      if (!current()) return;
      setSwsh({ binding: { jobId, request } });
      if (live.current) back();
      // 受理了才记住，下次打开沿用。记不住不影响这次搜索，只提示一声。
      const { seed0, seed1 } = draft;
      from.request('swsh.saveSettings', { settings: { search: form, anchor: { seed0, seed1, confirmed: false } } })
        .catch((cause: unknown) => { if (sameLink(from, since)) toast(`搜索条件未能保存，下次打开须重新填写：${errorText(cause)}`, 'warn'); });
    } catch (cause) {
      if (current()) setSwsh({ binding: { jobId: null, request, error: errorText(cause) } });
    }
  };
  /** 对当前这次搜索做一件事，失败时写明原因。作业或会话换了就不再提示。 */
  const act = async (what: string, work: (from: Backend, jobId: string) => Promise<unknown>) => {
    const from = currentBackend(), since = getState().session;
    if (!from || !job) return;
    const here = () => live.current && sameLink(from, since) && getState().swsh.binding?.jobId === job;
    setFailure(null);
    try {
      return await work(from, job);
    } catch (cause) {
      if (here()) setFailure({ job, text: `${what}失败：${errorText(cause)}` });
    }
  };
  const cancel = async () => {
    setCancelling(job);
    await act('取消', (from, jobId) => from.request('swsh.cancelSearch', { jobId }));
    if (live.current) setCancelling(null);
  };

  // ───────── 结果 ─────────
  const pageKey = `${session}:${job}:${page}`, at = result?.key === pageKey ? result.data : null;
  const rows = at?.rows ?? [], total = progress?.matched ?? 0;
  useEffect(() => { setPage(0); setSelected(0); }, [session, job]);
  useEffect(() => {
    const from = currentBackend();
    if (!from || !job || !done) return;
    let on = true;
    from.request('swsh.page', { jobId: job, offset: page * PAGE_SIZE, limit: PAGE_SIZE }).then((data) => {
      if (on && sameLink(from, session)) setResult({ key: pageKey, data });
    }, (cause: unknown) => {
      if (on && sameLink(from, session)) setFailure({ job, text: `读取结果失败：${errorText(cause)}` });
    });
    return () => { on = false; };
  }, [session, job, done, page]);
  const turn = (next: number) => { setPage(next); setSelected(0); };
  const row = rows[selected];

  const copy = async (adv?: number) => {
    setCopying(true);
    const reply = await act('复制', (from, jobId) => from.request('swsh.copy', { jobId, adv })) as { rows: number; cancelled?: boolean } | undefined;
    if (!live.current) return;
    setCopying(false);
    if (reply && !reply.cancelled) toast(`已复制 ${fmtInt(reply.rows)} 条`, 'good');
  };
  const exportAs = async (format: 'csv' | 'txt') => {
    const operationId = crypto.randomUUID();
    setTransfer(operationId);
    const reply = await act('导出', (from, jobId) => from.request('swsh.export', { jobId, format, operationId })) as { path: string; rows: number } | { cancelled: true } | undefined;
    if (!live.current) return;
    setTransfer(null);
    if (reply && 'path' in reply) toast(`已导出 ${fmtInt(reply.rows)} 条至 ${reply.path}`, 'good', 5000);
  };
  const saving = activity.blockers.some((item) => item.id === transfer && item.stage === 'saving');
  const idle = total > 0 && !copying && !transfer && activity.mode === 'normal';

  // ───────── 文字 ─────────
  const percent = progress && progress.range > 0 ? Math.floor((progress.scanned / progress.range) * 100) : 0;
  const failed = failure && failure.job === job ? failure.text : !stale && binding?.error ? `未能开始搜索：${binding.error}` : '';
  const status = failed ? { tone: 'bad', text: failed } as const
    : submitting ? { tone: 'busy', text: '正在提交…' } as const
      : busy ? { tone: stale ? 'warn' : 'busy', text: `${stale ? '条件已变更，仍在搜索先前的条件' : '正在搜索'}（${percent}%）` } as const
        : problem ? { tone: 'warn', text: problem } as const
          : done && !stale ? total === 0 && !progress.cancelled && locked ? { tone: 'warn', text: `没有结果，${speciesName(options, form.species)}不会出闪` } as const
            : { tone: progress.cancelled || progress.truncated ? 'warn' : 'ok', text: progress.cancelled ? '搜索已取消' : progress.truncated ? '搜索完成，结果已截断' : total ? '搜索完成' : '搜索完成，没有符合条件的' } as const
            : locked ? { tone: 'warn', text: `${speciesName(options, form.species)}不会出闪，只找闪光不会有结果` } as const
              : stale ? { tone: 'warn', text: '条件已变更，请重新搜索' } as const : { tone: 'ok', text: '条件已齐备' } as const;
  const say = (id: SwshTopic, parts: string[]) => (problems[id] ? [...(id === 'target' ? [kindLabel(form.kind)] : []), bad(problems[id]!)] : parts);
  const items: StageItem<SwshTopic>[] = [
    { id: 'target', label: '目标', say: say('target', targetParts(options, { ...form, species: form.species })) },
    { id: 'lead', label: '队首', say: say('lead', leadParts(options, request)) },
    { id: 'before', label: '遇敌前', say: say('before', beforeParts(request)) },
    { id: 'range', label: '范围', say: say('range', rangeParts(form)) },
    { id: 'filter', label: '筛选', say: say('filter', filterParts(options, request.filter)) },
  ];
  for (const item of items) { item.bad = !!problems[item.id]; if (!item.say.length) item.say = ['不限，全部列出']; }

  const shownKey = !topic && row ? row.species : form.species;
  const dex = options.species.find((item) => item.key === shownKey)?.dex ?? undefined, hasArt = useHasArt(dex);
  const title = form.species ? speciesName(options, form.species) : form.area ? areaName(options, form.area) : '选择目标';
  const columns = binding ? columnsOf(binding.request.kind) : [], Panel = topic && PANELS[topic];
  return (
    <div className={'dk st sw' + (!topic && row ? ' one' : '')} data-topic={topic || (job ? 'rows' : 'rest')} data-testid="swsh-search">
      <TargetTint id={dex} />
      <header className="dk-head">
        {(topic || job) && hasArt && <button className="dk-tile" onClick={() => (topic ? back() : setTopic('target'))} aria-label={topic ? '收起' : '更换目标'} title={topic ? '收起（Esc）' : '更换目标'}><Mark /><TargetTile className="hs-tile" id={dex!} label={speciesName(options, shownKey)} shiny={!topic && !!row && row.shiny !== 'none'} /></button>}
        <div className="dk-title"><h1>旷野搜索</h1></div>
        {topic && <div className="hs-acts"><button className="btn hs-done" onClick={back} data-testid="stage-done">完成</button></div>}
        {!topic && row ? <SwshSpecimen row={row} acts={<button className="btn ghost icon" disabled={!idle} onClick={() => void copy(row.adv)} aria-label="复制选中" title="复制此行"><I.copy s={15} /></button>} />
          : <p className="dk-lead">{topic ? targetParts(options, form).join('，') : job ? targetParts(options, binding!.request).join('，') : '填入 Seed，推算往后每一帧会遇到什么，无须连接设备'}</p>}
      </header>

      {Panel ? (
        <section ref={stage.body} key={topic} tabIndex={-1} className={'hs-body at-' + topic} data-testid={'stage-' + topic}>
          <Panel options={options} version={version} draft={draft} onChange={change} problem={problems[topic as SwshTopic]} />
        </section>
      ) : !job ? (
        <div className="st-rest">
          {hasArt && <button className="st-hero" onClick={() => setTopic('target')} aria-label="更换目标" tabIndex={-1}><Mark /><TargetTile className="hs-tile" id={dex!} label={title} /></button>}
          <button className="hs-name" onClick={(e) => { stage.mark(e); setTopic('target'); }} title="更换目标" data-testid="change-target"><span>{title}</span><I.sliders s={17} /></button>
        </div>
      ) : (
        <section className="sh sh-cand">
          <div className="sh-bar">
            <b className="num" data-testid={done ? 'result-count' : undefined}>{done ? `共 ${fmtInt(total)} 条` : '正在搜索'}</b>
            {progress && <span className="dim num">已搜索 {fmtInt(progress.scanned)}{progress.scanned < progress.range && ` / ${fmtInt(progress.range)}`} 帧{stale && '，表中是条件变更前的结果'}</span>}
          </div>
          {progress?.truncated && <div className="callout warn" role="status" data-testid="swsh-truncated"><I.warn s={14} /><span>结果已截断：符合条件的太多，只列出推进数最小的 {fmtInt(total)} 条。请收紧筛选，或减少帧数。</span></div>}
          {progress?.cancelled && <div className="callout warn" role="status" data-testid="swsh-cancelled"><I.warn s={14} /><span>搜索已取消：只搜了前 {fmtInt(progress.scanned)} 帧，{total ? '下面是其中符合条件的。' : '其中没有符合条件的，不代表后面没有。'}</span></div>}
          <div className="sh-wrap">
            {total > 0 && <table data-testid="swsh-table">
              <thead><tr>{columns.map((column) => <th key={column.key} className={column.right ? 'r' : undefined} title={column.title}>{column.label}</th>)}</tr></thead>
              <tbody>
                {rows.map((item, i) => (
                  <tr key={item.adv} tabIndex={0} aria-selected={selected === i} className={item.shiny !== 'none' ? 'hl-gold' : undefined} onClick={() => setSelected(i)}
                    onKeyDown={(event) => {
                      const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
                      if (event.key !== 'Enter' && event.key !== ' ' && !step) return;
                      event.preventDefault();
                      const next = step > 0 ? event.currentTarget.nextElementSibling : step ? event.currentTarget.previousElementSibling : null;
                      if (!step) setSelected(i); else if (next) { (next as HTMLElement).focus(); setSelected(i + step); }
                    }}>
                    {columns.map((column) => <td key={column.key} className={column.right ? 'r' : undefined}>{column.cell(item)}</td>)}
                  </tr>
                ))}
              </tbody>
            </table>}
            {done && !total && !progress.cancelled && <p className="sh-none" data-testid="swsh-empty">已搜完这 {fmtInt(progress.range)} 帧，没有符合条件的宝可梦。可放宽筛选、增加帧数，或换一个 Seed。</p>}
          </div>
          <footer className="sh-foot">
            <Pager page={page} size={PAGE_SIZE} total={total} onPage={turn} unit="条" counted busy={!done} />
            <span className="sp" />
            {transfer && (saving ? <span role="status" className="dim">正在保存…</span> : <button className="btn ghost" onClick={() => void act('取消导出', (from) => from.request('transfer.cancel', { operationId: transfer }))}><Spinner s={13} />取消导出</button>)}
            <button className="btn ghost" disabled={!idle} onClick={() => void copy()}>{copying && <Spinner s={13} />}复制全部</button>
            <button className="btn ghost" disabled={!idle} onClick={() => void exportAs('txt')}>导出 TXT</button>
            <button className="btn" disabled={!idle} onClick={() => void exportAs('csv')} data-testid="export-csv">{transfer && <Spinner s={13} />}导出 CSV</button>
          </footer>
        </section>
      )}

      <StageSide items={items} stage={stage}
        tail={<RowLink label="存档" bad={!save} onClick={openSaves} title="依此存档的版本取遭遇表，依内部 TID、SID 与护符判定闪光和证章">{save ? `${SWSH_VERSION_LABELS[save.version]}，${save.tid} / ${save.sid}` : '尚未建立'}</RowLink>}
        top={<>
          <SeedRows full value={draft} valid={seedOk} onChange={(pair) => setSwsh({ draft: { ...draft, ...pair } })} ids={['seed0', 'seed1']} />
          {/* SPEC-SWSH：手动填的 Seed 程序没有测过，要一直写明。 */}
          <p className="dk-note" data-testid="seed-unconfirmed">手动填写，未经本程序确认</p>
        </>}>
        <GoStatus tone={status.tone} testId="swsh-status" alert={!!failed} action={busy ? <button className="btn" disabled={submitting || cancelling === job} onClick={() => void cancel()}>{cancelling === job && job ? '正在取消…' : '取消'}</button>
          : !save ? <button className="btn" onClick={openSaves}>新建存档</button> : undefined}>{status.text}</GoStatus>
        <button className="btn primary lg" disabled={!!problem || submitting || activity.mode !== 'normal'} onClick={() => void run()} data-testid="swsh-run">{submitting ? <Spinner /> : <I.play s={15} />}搜索</button>
      </StageSide>
    </div>
  );
}
