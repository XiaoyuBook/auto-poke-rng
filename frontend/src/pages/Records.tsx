import { Fragment, useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from 'react';
import type { Candidate, FrlgRound, Phase, RecordScope, ReverseEvidence, RoundKind, RoundSummary, SearchSnapshot, StopReport, TimelineItem } from '../contract/types';
import { api, getState, openLog, toast, useStore } from '../store';
import { I } from '../ui/icons';
import { IvCell, Modal, Seed, Seg, Shiny, TargetTint, useNow } from '../ui/common';
import { Blank, Desk, DeskSide, FindBox, GoStatus, Pager } from '../ui/desk';
import { TargetTile } from '../ui/handoff';
import { ControllerNeutralInfo, Timeline, phaseName } from '../ui/run';
import { endStep, HUNT_FLOW, outcomeOf, STARTER_FLOW, TID_FLOW } from '../ui/RunFlow';
import { Specimen } from '../ui/Specimen';
import { ViewTabs } from '../ui/stage';
import { Mark } from '../ui/Target';
import { ABILITY_TEXT, GENDER_TEXT } from '../lib/target';
import { fmtClock, fmtElapsed, fmtInt } from '../lib/format';
import { errorText } from '../lib/frames';
import { spName } from '../data/game';
import { FRLG_VERSION_LABELS, frlgGameLabel, frlgGameParts } from '../lib/frlg-saves';
import { WILD_LABEL, STATIC_LABEL } from './FrlgTarget';
import './records.css';

const PER_PAGE = 100;

type RoundKey = Pick<RoundSummary, 'runId' | 'round'>;
/** 一轮的两个视图：结果与经过，或候选表。自动 TID 没有候选。 */
type View = 'sum' | 'cands';
const SNAPSHOT_LABELS = { initial: '首次搜索', refilter: '重新筛选', reseed: '更换 Seed 后', legacy: '本轮候选' };
const REVERSE_LABELS = { none: '反查无匹配', unique: '反查唯一匹配', multiple: '反查多重匹配' };
const KIND_LABELS: Record<RoundKind, string> = { hunt: '定点乱数', starter: '御三家', tid: 'TID 乱数', frlg: '火红叶绿' };
/** 按游戏筛选。两类都有时才显示。 */
type Game = 'all' | 'bdsp' | 'frlg';
const gameOf = ({ kind }: RoundSummary): Game => (kind === 'frlg' ? 'frlg' : 'bdsp');
const SOUND_TEXT: Record<NonNullable<FrlgRound['sound']>, string> = { heard: '听到闪光音效', notHeard: '未听到闪光音效', unclear: '未能听清' };
const LAG_TEXT: Record<NonNullable<FrlgRound['lag']>, string> = { shiny: '出现时差，判为闪光', clear: '未见时差', unused: '声音已有结论，未采用', unreliable: '出场推迟，不作依据' };
/** 如常结束的结果，不列入「需关注」。 */
const USUAL: ReadonlySet<string> = new Set(['notShiny', 'running', 'named']);

const titleOf = ({ kind, frozen }: RoundSummary) => (kind === 'tid' || !frozen.species ? KIND_LABELS[kind] : spName(frozen.species));

// SPEC-19：反查和锁定行可能同 Adv。有快照时用行号，旧轮次和缺省行号兼容候选 ID。
function recordRowKey(row: Candidate, snapshotId?: string) {
  return snapshotId ? row.rowId ?? row.id : row.id;
}

export function RecordsPage() {
  const nav = useStore((s) => s.nav);
  const { runId, round, candidate, snapshotId, view } = nav.params ?? {};
  return <RecordsView key={nav.seq} initialRun={typeof runId === 'string' ? runId : undefined}
    initialRound={typeof round === 'number' ? round : undefined} initialSnapshot={typeof snapshotId === 'string' ? snapshotId : undefined}
    initialCandidate={typeof candidate === 'string' ? candidate : undefined} initialView={view === 'cands' || typeof candidate === 'string' ? 'cands' : 'sum'} />;
}

function RecordsView({ initialRun, initialRound, initialCandidate, initialSnapshot, initialView }: { initialRun?: string; initialRound?: number; initialCandidate?: string; initialSnapshot?: string; initialView: View }) {
  const task = useStore((s) => s.task, (a, b) => a?.status === b?.status && a?.summary === b?.summary && a?.locked === b?.locked && a?.searchSnapshot === b?.searchSnapshot && a?.phase === b?.phase);
  const connected = useStore((s) => s.connected);
  const hasStoppedTidRows = useStore((s) => s.task?.kind === 'tid' && s.task.status === 'stopped' && s.task.tidMatches !== undefined);
  const recordsRevision = useStore((s) => s.recordsRevision), recordsAdded = useStore((s) => s.recordsAdded);
  const initialRevision = useRef(recordsRevision);
  const [roundList, setRoundList] = useState<{ revision: number; rows: RoundSummary[] }>();
  const rounds = roundList?.revision === recordsRevision ? roundList.rows : [];
  const [picked, setPicked] = useState<RoundKey | undefined>(
    initialRun !== undefined && initialRound !== undefined ? { runId: initialRun, round: initialRound } : undefined,
  );
  // 换一轮时视图不变，便于逐轮对照同一处。
  const [view, setView] = useState<View>(initialView);
  const [filter, setFilter] = useState<'all' | 'issue'>('all');
  const [game, setGame] = useState<Game>('all');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [refresh, setRefresh] = useState(0);
  const [busy, setBusy] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [asking, setAsking] = useState(false);
  const clearRevision = useRef(0);
  const activity = useStore((s) => s.activity);
  const [operationId, setOperationId] = useState<string>();
  const saving = activity.blockers.some((item) => item.id === operationId && item.stage === 'saving');
  const pickedRound = rounds.find(({ runId, round }) => runId === picked?.runId && round === picked?.round);
  const current = pickedRound ?? (picked ? undefined : rounds.find((r) => r.runId === initialRun) ?? rounds[0]);
  const mixed = new Set(rounds.map(gameOf)).size > 1;
  // 清空后可能只剩一类，此时不显示游戏筛选，也不再按它隐藏。
  const ofGame = mixed && game !== 'all' ? rounds.filter((r) => gameOf(r) === game) : rounds;
  const visibleRounds = filter === 'all' ? ofGame : ofGame.filter((r) => !USUAL.has(r.outcome));
  const groupedRounds = new Map<string, RoundSummary[]>();
  for (const row of visibleRounds) {
    const group = groupedRounds.get(row.runId) ?? [];
    if (!groupedRounds.has(row.runId)) groupedRounds.set(row.runId, group);
    group.push(row);
  }

  useEffect(() => {
    if (!connected || clearing) return;
    let active = true;
    const revision = clearRevision.current;
    const isCurrent = () => active && revision === clearRevision.current && getState().recordsRevision === recordsRevision;
    api().request('records.rounds', {}).then((rows) => {
      if (!isCurrent()) return;
      setRoundList({ revision: recordsRevision, rows: [...rows].sort((a, b) => b.startedAt - a.startedAt || b.round - a.round) });
      if (recordsRevision !== initialRevision.current) {
        setPicked((previous) => previous && rows.some((row) => row.runId === previous.runId && row.round === previous.round) ? previous : undefined);
      }
    }).catch((err: unknown) => { if (isCurrent()) setError(errorText(err)); });
    return () => { active = false; };
  }, [connected, task?.summary, task?.status, recordsRevision, recordsAdded, refresh, clearing]);

  const transfer = async (kind: 'copy' | 'export', scope: RecordScope) => {
    const id = crypto.randomUUID();
    setOperationId(id);
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const result = await api().request(kind === 'copy' ? 'records.copy' : 'records.export', { ...scope, operationId: id });
      if (!result.cancelled) toast(`已${kind === 'copy' ? '复制' : '导出'} ${fmtInt(result.rows)} 条记录`, 'good');
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
      setOperationId(undefined);
    }
  };

  const clearRecords = async () => {
    // SPEC-LOOP：清理范围是整个会话的已结束轮次，筛选条件不缩小范围，运行中的一轮仍需反查和停机保护。
    setAsking(false);
    if (busy) return;
    setBusy(true);
    setClearing(true);
    setError('');
    setNotice('');
    try {
      const result = await api().request('records.clear', {});
      clearRevision.current++;
      setRoundList(undefined);
      setPicked(undefined);
      setNotice(`已清空 ${fmtInt(result.cleared)} 轮`);
      setRefresh((value) => value + 1);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setClearing(false);
      setBusy(false);
    }
  };

  const locked = busy || !rounds.length || activity.mode !== 'normal';
  // SPEC-LOOP/9C：进入保存阶段的导出不能再取消，此时只说明进度。
  const status = saving ? { tone: 'busy', text: '正在保存…' } as const
    : clearing ? { tone: 'busy', text: '正在清空…' } as const
      : operationId ? { tone: 'busy', text: '正在整理记录…' } as const
        : error ? { tone: 'bad', text: error } as const
          : notice ? { tone: 'ok', text: notice } as const
            : { tone: rounds.length ? 'ok' : '', text: rounds.length ? `本次会话共 ${fmtInt(rounds.length)} 轮` : '尚无轮次记录' } as const;
  return (
    <>
      <TargetTint id={current?.frozen.species || undefined} />
      {current ? <RoundDetails key={JSON.stringify([refresh, recordsRevision, current.runId, current.round])} round={current} taskStatus={task?.status} taskPhase={task?.phase}
        activeSummary={task?.summary} activeSnapshot={task?.searchSnapshot} busy={busy || activity.mode !== 'normal'} transfer={transfer} view={view} setView={setView}
        initialSnapshot={!refresh && recordsRevision === initialRevision.current && current.runId === initialRun && current.round === initialRound ? initialSnapshot : undefined}
        initialCandidate={!refresh && recordsRevision === initialRevision.current && current.runId === initialRun && current.round === initialRound ? initialCandidate : undefined} />
        : <Desk title="轮次记录" className="rec" testId="records">
          {picked && rounds.length ? <Blank art={<Thread />} title="此轮记录已清除">请于右侧另选一轮。</Blank>
            : <Blank art={<Thread />} title="尚无轮次记录">定点乱数、TID 乱数与火红叶绿每运行一轮，Seed、候选与结果皆列于此处。</Blank>}
        </Desk>}
      <DeskSide go={<>
        <GoStatus tone={status.tone} alert={status.tone === 'bad'} testId="records-status" action={operationId ? !saving && <button className="btn" onClick={() => {
          void api().request('records.cancelTransfer', { operationId }).catch((err: unknown) => setError(errorText(err)));
        }}>取消</button> : <>
          <button className="btn" disabled={locked} onClick={() => transfer('copy', { scope: 'session' })} aria-label="复制全部记录" title="复制本次会话的全部轮次">复制</button>
          <button className="btn" disabled={busy || (!rounds.length && !hasStoppedTidRows)} onClick={() => setAsking(true)} aria-label="清空轮次记录" title="清除已结束的全部轮次">清空</button>
        </>}>{status.text}</GoStatus>
        <button className="btn primary lg" disabled={locked} onClick={() => transfer('export', { scope: 'session' })} data-testid="records-export" data-tour="records-export"><I.download s={16} />导出全部记录</button>
      </>}>
        {rounds.length > 0 && <div className="rec-filter" data-tour="records-filter">
          <Seg value={filter} onChange={setFilter} label="轮次筛选" options={[{ v: 'all', l: '全部' }, { v: 'issue', l: '需关注' }]} />
          {mixed && <Seg value={game} onChange={setGame} label="游戏筛选" options={[{ v: 'all', l: '全部' }, { v: 'bdsp', l: '珍钻' }, { v: 'frlg', l: '火叶' }]} />}
          {filter === 'issue' && visibleRounds.length > 0 && <span className="num">{fmtInt(visibleRounds.length)} 轮</span>}
        </div>}
        <div className="rec-list" data-testid="round-list" data-tour="records-rounds">
          {[...groupedRounds].map(([runId, rows]) => (
            <section key={runId}>
              <h3 className="num" title={`运行 ${runId}`}>{titleOf(rows[0])}{rows[0].frlg && <span className="rec-game">{frlgVersion(rows[0].frlg.game)}</span>}{rows[0].frlg?.unverified && <span className="rec-game">未经实机验证</span>}<small>{fmtClock(rows[rows.length - 1].startedAt, false)} 起</small></h3>
              <div className="rec-string">
                {rows.map((r) => {
                  const outcome = outcomeOf(r), selected = current?.runId === r.runId && current.round === r.round, time = fmtClock(r.startedAt, false);
                  return (
                    <button key={r.round} type="button" className={'rec-round' + (outcome.tone ? ` ${outcome.tone}` : '') + (selected ? ' on' : '')} aria-pressed={selected} title={(r.frlg?.detail ?? r.warnings.join('\n')) || undefined}
                      aria-label={`第 ${r.round} 轮，${outcome.l}，${time}`} onClick={() => setPicked({ runId: r.runId, round: r.round })} onKeyDown={stepRow}>
                      <i className="num" data-long={r.round > 99 || undefined}>{r.round}</i><span className="ellipsis">{outcome.l}</span>
                      <small className="num">{r.frlg?.retries ? `重开 ${r.frlg.retries} 次` : r.kind !== 'tid' && r.actualDelay !== undefined ? `实测 ${r.actualDelay}` : ''}</small><time className="num">{time}</time>
                    </button>
                  );
                })}
              </div>
            </section>
          ))}
          {rounds.length > 0 && !visibleRounds.length && <p className="rec-none">各轮均如常结束</p>}
        </div>
      </DeskSide>
      {asking && <Modal title="清空轮次记录" width={440} onClose={() => setAsking(false)}
        footer={<><span className="sp" /><button className="btn" onClick={() => setAsking(false)}>保留</button><button className="btn danger" onClick={() => void clearRecords()} data-testid="records-clear">清空</button></>}>
        <p className="rec-ask">本次会话中已结束的全部轮次，连同候选、经过与自动 TID 的号码表，将一并清除。</p>
        <p className="rec-ask dim">正在进行的一轮、独立生成的 ID 表，以及已进入保存阶段的导出不受影响。</p>
      </Modal>}
    </>
  );
}

/** 上下键在相邻两行之间移动。 */
function stepRow(event: KeyboardEvent<HTMLElement>) {
  if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
  const near = event.key === 'ArrowDown' ? event.currentTarget.nextElementSibling : event.currentTarget.previousElementSibling;
  event.preventDefault();
  (near as HTMLElement | null)?.focus();
  (near as HTMLElement | null)?.click();
}

/** 尚无记录时的小图：一串还没点亮的珠子。 */
const Thread = () => <div className="rec-thread" aria-hidden="true">{Array.from({ length: 7 }, (_, i) => <i key={i} />)}</div>;

/** 这一轮花了多久。进行中的一轮每秒走一次，只重绘这几个字。 */
function Took({ since, until }: { since: number; until?: number }) {
  useNow(1000, until === undefined);
  return <>{fmtElapsed(Math.max(0, (until ?? Date.now()) - since))}</>;
}

/** 一轮的步骤串成一线：走过的点亮，止步处按结果着色。 */
function RoundSteps({ round, phase, live }: { round: RoundSummary; /** 停机报告或正在运行的任务给出的确切阶段。 */ phase?: Phase; live: boolean }) {
  // 关掉判闪的一轮没有这一步，与运行页一致。
  const flow = round.kind === 'tid' ? TID_FLOW : round.kind === 'starter' ? STARTER_FLOW : round.frozen.shinyThresholdSec === 0 ? HUNT_FLOW.filter((step) => step.key !== 'ocr') : HUNT_FLOW;
  const at = phase ? flow.findIndex((step) => step.phases.includes(phase)) : -1, end = at >= 0 ? { index: at, exact: true } : endStep(round, flow);
  const { tone } = outcomeOf(round), note = live ? '进行中' : end.exact ? '止于此步' : '至少进行至此';
  return (
    <ol className="rec-steps" aria-label="本轮步骤" data-tour="record-steps">
      {flow.map((step, i) => (
        <li key={step.key} data-step={step.key} className={i < end.index ? 'done' : i === end.index ? `end ${tone}` : undefined} style={{ '--i': i } as CSSProperties} aria-current={i === end.index ? 'step' : undefined}>
          <i /><span>{step.label}</span>{i === end.index && <small>{note}</small>}
        </li>
      ))}
    </ol>
  );
}

/** 列表里的版本名，认不出的键照写原文。 */
const frlgVersion = (game: string) => { const parts = frlgGameParts(game); return parts ? FRLG_VERSION_LABELS[parts.version] : game; };
/** 火红叶绿一轮的概要。它没有 Delay、Adv 与 64 位 Seed，步骤也不同，不套用珍钻的版式。 */
function FrlgSummary({ round, frlg }: { round: RoundSummary; frlg: FrlgRound }) {
  // 地点译名随火叶选项给出，没有连上或读不到时写英文原名。
  const [places, setPlaces] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!frlg.location) return;
    let current = true;
    api().request('frlg.options', {}).then((options) => { if (current) setPlaces(options.locationZh); }).catch(() => {});
    return () => { current = false; };
  }, [frlg.location]);
  const place = frlg.location ? `${places[frlg.location] ?? frlg.location}${WILD_LABEL[frlg.category] ?? frlg.category}` : STATIC_LABEL[frlg.category] ?? frlg.category;
  const facts: [string, ReactNode][] = [
    ['游戏', frlgGameLabel(frlg.game)],
    ['目标', place],
    ...(frlg.unverified ? [['验证情况', '未经实机验证'] as [string, ReactNode]] : []),
    ['声音判闪', frlg.sound ? SOUND_TEXT[frlg.sound] : '无结论'],
    ['时差判闪', frlg.lag ? LAG_TEXT[frlg.lag] : '未进行'],
    ...(frlg.retries ? [['作废重开', `${fmtInt(frlg.retries)} 次${frlg.retryReason ? `，最近一次：${frlg.retryReason}` : ''}`] as [string, ReactNode]] : []),
    ['结果文件', frlg.resultFile ? <span title="只保留最近几轮，较早的可能已被清理">{frlg.resultFile}</span> : '未写入'],
  ];
  return <>
    <dl className="rec-nums num" data-tour="record-numbers">
      <div><dt>目标 Seed</dt><dd>{frlg.targetSeed}</dd></div>
      <div><dt>目标帧数</dt><dd>{fmtInt(frlg.targetAdvances)}</dd></div>
      <div><dt>反查 Seed</dt><dd>{frlg.seed ?? '—'}</dd></div>
      <div><dt>反查帧数</dt><dd>{fmtInt(frlg.advances)}</dd></div>
      <div><dt>候选</dt><dd>{fmtInt(round.candidateCount)}<small>只</small></dd></div>
      <div className="took"><dt>历时</dt><dd><Took since={round.startedAt} until={round.endedAt} /></dd></div>
    </dl>
    <section className="rec-report" data-testid="record-frlg">
      <h2>{outcomeOf(round).l}</h2>
      <p>{frlg.detail}</p>
      <dl>{facts.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
    </section>
  </>;
}

/** 实测与本轮所用 delay 的差距。 */
const drift = (used: number, seen: number) => (seen === used ? '恰合' : `${seen > used ? '迟' : '早'} ${fmtInt(Math.abs(seen - used))} 帧`);

function RoundDetails({ round, taskStatus, taskPhase, activeSummary, activeSnapshot, initialCandidate, initialSnapshot, busy, transfer, view: asked, setView }: {
  round: RoundSummary;
  taskStatus?: string;
  taskPhase?: Phase;
  activeSummary?: RoundSummary;
  activeSnapshot?: SearchSnapshot;
  initialCandidate?: string;
  initialSnapshot?: string;
  busy: boolean;
  transfer: (kind: 'copy' | 'export', scope: RecordScope) => void;
  view: View;
  setView: (view: View) => void;
}) {
  const { runId, round: roundNumber } = round;
  const active = activeSummary?.runId === runId && activeSummary.round === roundNumber;
  const activeRevision = active ? activeSummary : undefined;
  const [timeline, setTimeline] = useState<TimelineItem[]>();
  const [report, setReport] = useState<StopReport | null>(null);
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const [snapshots, setSnapshots] = useState<SearchSnapshot[]>([]);
  const [pickedSnapshot, setPickedSnapshot] = useState(initialSnapshot);
  const [evidence, setEvidence] = useState<{ snapshotId: string; rows: ReverseEvidence[] }>();
  const snapshotId = pickedSnapshot ?? round.snapshotId ?? snapshots.at(-1)?.snapshotId;
  const snapshot = snapshots.find((item) => item.snapshotId === snapshotId);
  const evidenceRows = evidence?.snapshotId === snapshotId ? evidence?.rows : undefined;
  const snapshotRevision = active && activeSnapshot?.runId === runId && activeSnapshot.round === roundNumber ? activeSnapshot : undefined;
  const [page, setPage] = useState(0);
  const [results, setResults] = useState<{ total: number; rows: Candidate[] }>({ total: 0, rows: [] });
  const [loadedKey, setLoadedKey] = useState('');
  const [loading, setLoading] = useState(true);
  const [selection, setSelection] = useState<string | undefined>(initialCandidate);
  const [locate, setLocate] = useState<string | undefined>(initialCandidate);
  const [scrollTarget, setScrollTarget] = useState<string>();
  const table = useRef<HTMLTableElement>(null);
  const resultKey = JSON.stringify([snapshotId, query.trim(), page]);
  const visibleRows = loadedKey === resultKey ? results.rows : [];
  // 自动 TID 与火红叶绿没有候选快照，火红叶绿的候选在结果文件里。
  const plain = round.kind === 'tid' || round.kind === 'frlg';
  const view = plain ? 'sum' : asked;
  // 尚未点选时先看锁定目标，它不在这一页就看第一只。页首写的、表里亮着的、复制与导出的始终是同一只。
  const shown = visibleRows.find((row) => recordRowKey(row, snapshotId) === selection) ?? visibleRows.find((row) => row.tags?.includes('locked')) ?? visibleRows[0];
  const shownKey = shown && recordRowKey(shown, snapshotId);
  // 翻页和查找期间页首保留上一只，不闪回标题。
  const held = useRef<Candidate>();
  if (shown) held.current = shown;
  const outcome = outcomeOf(round);
  const key = { runId, round: roundNumber };
  const snapshotScope: RecordScope = snapshotId ? { ...key, snapshotId, scope: 'snapshot' } : key;
  const selectedScope = snapshotId ? { ...snapshotScope, rowId: shownKey } : { ...key, candidateId: shownKey };

  useEffect(() => {
    if (plain) return;
    let current = true;
    api().request('records.snapshots', { runId, round: roundNumber }).then((items) => {
      if (current) setSnapshots(items);
    }).catch((err: unknown) => { if (current) setError(errorText(err)); });
    return () => { current = false; };
  }, [runId, roundNumber, plain, round.snapshotId, snapshotRevision, taskStatus]);

  useEffect(() => {
    if (!snapshotId) return;
    let current = true;
    api().request('records.reverseEvidence', { snapshotId }).then((rows) => {
      if (current) setEvidence({ snapshotId, rows });
    }).catch((err: unknown) => { if (current) setError(errorText(err)); });
    return () => { current = false; };
  }, [snapshotId, snapshot, snapshotRevision, taskStatus]);

  useEffect(() => {
    let current = true;
    const payload = { runId, round: roundNumber };
    api().request('records.timeline', payload).then((entries) => { if (current) setTimeline(entries); })
      .catch((err: unknown) => { if (current) { setError(errorText(err)); setTimeline((was) => was ?? []); } });
    api().request('records.stopReport', payload).then((value) => { if (current) setReport(value); })
      .catch((err: unknown) => { if (current) setError(errorText(err)); });
    return () => { current = false; };
  }, [runId, roundNumber, activeRevision, taskStatus]);

  useEffect(() => {
    if (!locate || plain) return;
    let current = true;
    api().request('records.candidates', { runId, round: roundNumber, offset: 0, limit: 1, ...(snapshotId ? { snapshotId, rowId: locate } : { candidateId: locate }) }).then(({ foundIndex, rows }) => {
      if (!current) return;
      if (foundIndex !== undefined) {
        setPage(Math.floor(foundIndex / PER_PAGE));
        // SPEC-19：旧停机报告传候选 ID，按网关返回的快照行号统一高亮、滚动和导出。
        const selected = rows[0] ? recordRowKey(rows[0], snapshotId) : locate;
        setSelection(selected);
        setScrollTarget(selected);
      } else if (!rows.length) {
        setSelection(undefined);
        setError('该候选已不在本轮记录中。');
      }
      setLocate(undefined);
    }).catch((err: unknown) => { if (current) { setError(errorText(err)); setLocate(undefined); } });
    return () => { current = false; };
  }, [runId, roundNumber, locate, plain, snapshotId]);

  useEffect(() => {
    if (plain || locate) return;
    let current = true;
    setLoading(true);
    api().request('records.candidates', { runId, round: roundNumber, offset: page * PER_PAGE, limit: PER_PAGE, snapshotId, q: query.trim() || undefined }).then((result) => {
      if (!current) return;
      const lastPage = Math.max(0, Math.ceil(result.total / PER_PAGE) - 1);
      if (page > lastPage) {
        setPage(lastPage);
        return;
      }
      setResults(result);
      setLoadedKey(resultKey);
      setLoading(false);
    }).catch((err: unknown) => { if (current) { setError(errorText(err)); setLoading(false); } });
    return () => { current = false; };
  }, [runId, roundNumber, query, page, resultKey, locate, activeRevision, round.candidateCount, round.outcome, plain, snapshotId, snapshot, snapshotRevision]);

  useEffect(() => {
    if (!scrollTarget || loadedKey !== resultKey || !table.current) return;
    const target = Array.from(table.current.querySelectorAll('tr[data-cid]')).find((row) => (row as HTMLElement).dataset.cid === scrollTarget);
    if (!target) return;
    target.scrollIntoView({ block: 'center', behavior: 'smooth' });
    setScrollTarget(undefined);
  }, [scrollTarget, loadedKey, resultKey, results, view]);

  const showCandidate = (candidateId: string, candidateSnapshot?: string) => {
    if (candidateSnapshot) setPickedSnapshot(candidateSnapshot);
    setQuery('');
    setSelection(candidateId);
    setLocate(candidateId);
    setError('');
    setView('cands');
  };
  const pending = loading || !!locate || loadedKey !== resultKey, one = shown ?? (pending ? held.current : undefined);
  const isTid = round.kind === 'tid';
  // 提醒多半也写进了经过，那里带有时刻，只补上经过里没有的几条。
  const warnings = timeline ? round.warnings.filter((text) => !timeline.some((item) => item.text === text)) : [];
  const tabs = !plain && <ViewTabs value={view} onChange={setView} label="查看本轮的" options={[{ v: 'sum', l: '概要' }, { v: 'cands', l: '候选' }]} />;
  const tile = !!round.frozen.species && <div className="dk-tile"><Mark /><TargetTile className="hs-tile" id={round.frozen.species} shiny={view === 'cands' ? !!one && one.shiny !== 'none' : round.outcome === 'shiny'} /></div>;
  const tags = (row?: Candidate) => {
    if (!row?.tags?.length) return undefined;
    // SPEC-19：桌面端唯一命中只带 unique，多重命中才带 matched。
    const unique = row.tags?.includes('unique'), matched = unique || row.tags?.includes('matched'), lock = row.tags?.includes('locked');
    return <>{matched && <span className={unique ? 'gold' : 'sig'}>{unique ? '反查唯一匹配' : '反查匹配'}</span>}{lock && <span className="sig">锁定目标</span>}</>;
  };

  return (
    <Desk className="rec" testId="records" tile={tile} tabs={tabs || undefined}
      title={<span data-testid="record-round" title={`运行 ${runId}`}>第 {roundNumber} 轮</span>}
      // 火红叶绿的日志不带轮次，按轮次筛选会一条都没有，打开全部日志。
      acts={<button className="btn" onClick={() => openLog(round.kind === 'frlg' ? undefined : key)} data-testid="record-log" data-tour="record-log"><I.log s={14} />{round.kind === 'frlg' ? '运行日志' : '本轮日志'}</button>}
      one={view !== 'cands' ? undefined : one ? <Specimen row={one} note={tags(one)} testId="record-one" tour="record-one" acts={<>
        <button className="btn ghost icon" disabled={busy || !shown} onClick={() => transfer('copy', selectedScope)} aria-label="复制所选" title="复制此行"><I.copy s={15} /></button>
        <button className="btn ghost icon" disabled={busy || !shown} onClick={() => transfer('export', selectedScope)} aria-label="导出所选" title="导出此行"><I.download s={15} /></button>
      </>} /> : pending ? <div className="dk-one wait" /> : undefined}
      lead={<><b className={'rec-out ' + outcome.tone}>{outcome.l}</b><span>{titleOf(round)}</span><span>{fmtClock(round.startedAt)} 开始</span>{round.researchCount > 0 && <span>同轮重搜 {round.researchCount} 次</span>}</>}>
      {error && <div className="callout warn" role="alert">{error}</div>}
      {view === 'sum' ? (
        <div className="rec-body" data-tour="record-summary">
          {round.frlg ? <FrlgSummary round={round} frlg={round.frlg} /> : <>
          <RoundSteps round={round} phase={report?.phase ?? (active && round.outcome === 'running' ? taskPhase : undefined)} live={active && round.outcome === 'running'} />
          <dl className="rec-nums num" data-tour="record-numbers">
            <div><dt>目标 Adv</dt><dd>{fmtInt(round.lockedAdv)}</dd></div>
            <div><dt>本轮 delay</dt><dd>{fmtInt(round.frozen.delay)}<small>帧</small></dd></div>
            {!isTid && round.actualDelay !== undefined && <div><dt>实测 delay</dt><dd>{fmtInt(round.actualDelay)}<small>{drift(round.frozen.delay, round.actualDelay)}</small></dd></div>}
            <div><dt>{isTid ? '表内命中' : '候选'}</dt><dd>{fmtInt(round.candidateCount)}<small>{isTid ? '处' : '只'}</small></dd></div>
            <div className="took"><dt>历时</dt><dd><Took since={round.startedAt} until={round.endedAt} /></dd></div>
          </dl>
          <dl className="rec-seeds" data-tour="record-seed">
            <div><dt>Seed0</dt><dd><Seed v={round.seed0} label="Seed0" /></dd></div>
            <div><dt>Seed1</dt><dd><Seed v={round.seed1} label="Seed1" /></dd></div>
          </dl>
          </>}
          {/* SPEC-24/36: 轮次没有停机报告时也要提醒玩家核对训练家卡片。程序已读出号码的一轮，结果写在「经过」里。 */}
          {isTid && round.outcome === 'named' && !report && !timeline?.some((item) => item.text.startsWith('号码与目标不符')) && <div className="callout">取名脚本已执行完毕，请于游戏内核对训练家卡片上的号码。</div>}
          {warnings.length > 0 && <div className="callout warn"><I.warn s={14} />{warnings.join('；')}</div>}
          {report && <RecordStopEvidence report={report} showCandidate={showCandidate} />}
          {!!timeline?.length && <section className="rec-past" data-tour="record-timeline"><h2>经过</h2><Timeline items={timeline} /></section>}
        </div>
      ) : (
        <section className="sh sh-cand" data-tour="record-rows" aria-label="候选快照">
          <div className="sh-bar">
            <b className="num">{pending ? '正在查找…' : `共 ${fmtInt(results.total)} 只候选`}</b>
            {snapshot && <span className="dim num">可触发 {fmtInt(snapshot.reachableCount)} 只</span>}
            <span className="sp" />
            {snapshots.length > 0 && <select className="sel sm" aria-label="候选快照" title="每次搜索各留一份候选" value={snapshotId ?? ''} onChange={(event) => {
              setPickedSnapshot(event.target.value);
              setPage(0);
              setSelection(undefined);
              setLocate(undefined);
              setScrollTarget(undefined);
            }}>
              {snapshots.map((item, index) => <option key={item.snapshotId} value={item.snapshotId}>{snapshots.length > 1 ? `${index + 1}. ` : ''}{SNAPSHOT_LABELS[item.kind] ?? item.kind}，{fmtInt(item.rawCount)} 只</option>)}
            </select>}
            <FindBox value={query} label="查找本轮候选" placeholder="Adv、PID 或性格" busy={!!query && pending} onFind={() => {}} onChange={(value) => {
              setQuery(value);
              setPage(0);
              setLocate(undefined);
              setScrollTarget(undefined);
              setError('');
            }} />
          </div>
          {snapshot && <div className="rec-snap">
            {/* 兼容嵌套 seed 对象与历史顶层 seed0/seed1，避免快照结构缺省时触发渲染异常导致黑屏。 */}
            <Seed label="Seed0" v={snapshot.seed?.seed0 ?? snapshot.seed0} /><Seed label="Seed1" v={snapshot.seed?.seed1 ?? snapshot.seed1} />
            <span className="sp" />
            {snapshot.lockedRowId && <button className="btn link" aria-pressed={shownKey === snapshot.lockedRowId} title={snapshot.lockedAdv !== undefined ? `Adv ${fmtInt(snapshot.lockedAdv)}` : undefined} onClick={() => showCandidate(snapshot.lockedRowId!, snapshotId)}>锁定目标</button>}
            {evidenceRows?.map((item) => <Fragment key={item.evidenceId}>
              {!item.rows?.length && <span className="dim">{REVERSE_LABELS[item.matchKind] ?? item.matchKind}</span>}
              {item.rows?.map((row) => {
                const id = recordRowKey(row, snapshotId);
                return <button className="btn link" key={id} aria-pressed={shownKey === id} title={`Adv ${fmtInt(row.adv)}，PID ${row.pid}`}
                  onClick={() => showCandidate(id, item.snapshotId)}>{REVERSE_LABELS[item.matchKind] ?? item.matchKind}{item.rows!.length > 1 ? ` Adv ${fmtInt(row.adv)}` : ''}</button>;
              })}
            </Fragment>)}
          </div>}
          <div className="sh-wrap">
            <table data-testid="record-cands" ref={table}>
              <thead><tr><th>Adv</th><th>异色</th><th>标记</th><th>性格</th>
                {['HP', '攻', '防', '特攻', '特防', '速'].map((name) => <th key={name} className="r">{name}</th>)}
                <th>特性</th><th>性别</th><th>PID</th><th>EC</th><th>个性</th><th>条件组</th><th>来源</th>
              </tr></thead>
              <tbody>{visibleRows.map((candidate) => {
                const id = recordRowKey(candidate, snapshotId);
                return <tr key={id} data-cid={id} tabIndex={0} aria-selected={shownKey === id} className={candidate.shiny !== 'none' ? 'hl-gold' : undefined} onClick={() => setSelection(id)}
                  onKeyDown={(event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setSelection(id); } else stepRow(event); }}>
                  <td>{fmtInt(candidate.adv)}</td><td><Shiny v={candidate.shiny} /></td><td className="rec-tags">{tags(candidate)}</td>
                  <td>{candidate.nature}</td>
                  {candidate.ivs.map((v, i) => <td key={i} className="r"><IvCell v={v} /></td>)}
                  <td>{ABILITY_TEXT[candidate.ability]}</td><td>{GENDER_TEXT[candidate.gender]}</td><td>{candidate.pid}</td><td>{candidate.ec}</td>
                  <td>{candidate.characteristic}</td>
                  <td>{candidate.matchedGroups?.map((index) => index + 1).join('、') || '—'}</td>
                  <td>{sourceOf(candidate)}</td>
                </tr>;
              })}</tbody>
            </table>
            {!pending && !visibleRows.length && <p className="sh-none">{query.trim() ? `没有与「${query.trim()}」相符的候选` : '本轮未搜得候选'}</p>}
          </div>
        </section>
      )}
      <footer className="sh-foot">
        {view === 'cands' && !pending && results.total > PER_PAGE && <Pager page={page} size={PER_PAGE} total={results.total} onPage={setPage} unit="只" counted />}
        <span className="sp" />
        {view === 'cands' && snapshotId
          ? <TransferButtons scope={snapshotScope} label="快照" disabled={busy} transfer={transfer} />
          : <TransferButtons scope={{ ...key, scope: 'round' }} label="本轮" disabled={busy} transfer={transfer} />}
      </footer>
    </Desk>
  );
}

const sourceOf = ({ syncSource, tags, source }: Candidate) => (syncSource === 'sync' || tags?.includes('synced') ? '同步' : source === 'reverse' ? '反查' : syncSource === 'no_sync' || source === 'normal' ? '未同步' : '—');

function TransferButtons({ scope, label, disabled, transfer }: { transfer: (kind: 'copy' | 'export', scope: RecordScope) => void; disabled: boolean; scope: RecordScope; label: string }) {
  return <>
    <button className="btn" disabled={disabled} onClick={() => transfer('copy', scope)}>复制{label}</button>
    <button className="btn" disabled={disabled} onClick={() => transfer('export', scope)}>导出{label}</button>
  </>;
}

/** 停机时留下的证据。它是档案，不是提示，不用警示色。 */
function RecordStopEvidence({ report, showCandidate }: { report: StopReport; showCandidate: (id: string, snapshotId?: string) => void }) {
  const facts: [string, ReactNode][] = [
    ['停止阶段', phaseName(report.phase)],
    ['后续输入', report.inputsStopped === true ? '已停止' : report.inputsStopped === false ? '未能确认停止' : '未留记录'],
    ['停机帧', report.framePath ? <>已保存至 {report.framePath}</> : '未保存'],
    ...report.evidence.map((item): [string, ReactNode] => [item.label, item.value]),
  ];
  return (
    <section className="rec-report" data-testid="record-report" data-tour="record-report">
      <h2>{report.title}</h2>
      <p>{report.detail}</p>
      <dl>{facts.map(([label, value], i) => <div key={i}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
      <ControllerNeutralInfo receipt={report.controllerNeutral} />
      {report.candidateRefs?.length ? <div className="row wrap">
        {report.candidateRefs.map((ref, index) => <button key={ref.rowId} className="btn" onClick={() => showCandidate(ref.rowId, ref.snapshotId)}>查看反查候选{report.candidateRefs!.length > 1 ? ` ${index + 1}` : ''}</button>)}
      </div> : report.candidateIds.length > 0 && <div className="row wrap">
        {report.candidateIds.map((id) => <button key={id} className="btn" onClick={() => showCandidate(id)}>查看候选 {id}</button>)}
      </div>}
    </section>
  );
}
