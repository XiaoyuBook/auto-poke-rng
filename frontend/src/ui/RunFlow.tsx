import { useState, type CSSProperties, type ReactNode } from 'react';
import type { Phase, RoundSummary, TimelineItem } from '../contract/types';
import { navigate, openLog, stopTask, taskStopping, type TaskView } from '../store';
import { fmtClock, fmtDuration, fmtElapsed, fmtInt } from '../lib/format';
import { phaseLabel } from '../lib/phase';
import { I, Spinner } from './icons';
import { FlowMotion } from './flow-motion';
import { useNow } from './common';
import { TONE_ICON, type ReportTone } from './run';

/** 流程里的一步。`phases` 是后端阶段，几个连续阶段可以合成一步。 */
export interface FlowStep { key: string; label: string; phases: Phase[] }

const SEED: FlowStep = { key: 'seed', label: '测种捕获', phases: ['seedScript', 'capture', 'reseed'] };
const SEARCH: FlowStep = { key: 'search', label: '搜索', phases: ['search'] };
const OCR: FlowStep = { key: 'ocr', label: '判闪', phases: ['ocr'] };
const REVERSE: FlowStep = { key: 'reverse', label: '反查', phases: ['reverse', 'escape'] };
export const HUNT_FLOW: FlowStep[] = [
  SEED, SEARCH,
  { key: 'advance', label: '过帧校正', phases: ['advance', 'transition', 'correction'] },
  { key: 'wait', label: '等待触发', phases: ['waitTrigger'] },
  { key: 'shiny', label: '撞闪', phases: ['shiny'] },
  OCR, REVERSE,
];
export const STARTER_FLOW: FlowStep[] = [
  SEED, SEARCH,
  { key: 'wait', label: '对话推进', phases: ['starterDialog', 'waitTrigger'] },
  { key: 'shiny', label: '选择精灵', phases: ['shiny'] },
  OCR, REVERSE,
];
export const TID_FLOW: FlowStep[] = [
  SEED, SEARCH,
  { key: 'wait', label: '等待触发', phases: ['waitTrigger'] },
  { key: 'naming', label: '取名', phases: ['naming'] },
];

export type StepState = 'done' | 'cur' | 'stop' | 'skip' | 'todo';
/** 各步的状态。`current` 为 -1 时还没开始；`pending` 列出排在当前步骤前面、但这一轮还没做的步骤；`skipBefore` 之前的步骤由起点跳过，补救重测回到其中一步时那一步照常点亮。 */
export function stepStates(count: number, current: number, { stopped, skipBefore = 0, pending = [] }: { stopped?: boolean; skipBefore?: number; pending?: number[] } = {}): StepState[] {
  return Array.from({ length: count }, (_, i) => i === current ? (stopped ? 'stop' : 'cur') : i < skipBefore ? 'skip' : i < current && !pending.includes(i) ? 'done' : 'todo');
}

/** 当前阶段的进度环周长（r = 10.5 的圆）。 */
const RING = 2 * Math.PI * 10.5;
/** 每一步最多直接列出的经过条数，更早的在本轮日志里看。 */
const NOTE_LIMIT = 2;

/**
 * 一轮的流程：每走完一步，结果留在那一步后面；正在进行的一步展开成 `active`，停机时在停下的一步展开 `report`。
 * `results` 按步骤 key 给出结果，未到的步骤也可以先给要用的参数。`notes` 是后端记下的经过，按阶段归到对应步骤。
 */
export function RunFlow({ steps, phase, stopped, tone = '', skipBefore, pending = [], progress, results = {}, times, active, report, notes = [] }: {
  steps: FlowStep[]; phase: Phase; stopped?: boolean; tone?: ReportTone; skipBefore?: number; pending?: string[]; progress?: number;
  results?: Record<string, ReactNode>; times?: TaskView['phaseTimes']; active?: ReactNode; report?: ReactNode; notes?: TimelineItem[];
}) {
  const current = steps.findIndex((s) => s.phases.includes(phase));
  const states = stepStates(steps.length, current, { stopped, skipBefore, pending: pending.map((key) => steps.findIndex((s) => s.key === key)) });
  const ratio = progress === undefined || !Number.isFinite(progress) ? undefined : Math.min(1, Math.max(0, progress));
  const Stop = TONE_ICON[tone];
  // 阶段对不上任何一步的经过不能丢，归到当前这一步（还没开始时归到第一步）。
  const home = (n: TimelineItem) => { const i = steps.findIndex((s) => s.phases.includes(n.phase)); return i < 0 ? Math.max(0, current) : i; };
  return (
    <>
      {/* 准备阶段就停下时没有对应的步骤，报告放在最前面。 */}
      {stopped && current < 0 && report}
      <FlowMotion stage={`${current}:${phase}:${stopped ? 'stopped' : ''}`} current={current} stopped={!!stopped}>
        {steps.map((s, i) => {
          const state = states[i];
          // 其中有一段不知道多久时整步不写，不能拿剩下的几段当全程。
          const known = state === 'done' && s.phases.every((p) => times?.[p] !== null);
          const took = known ? s.phases.reduce((sum, p) => sum + (times?.[p] ?? 0), 0) : 0;
          const own = notes.filter((n) => home(n) === i);
          const body = state === 'cur' ? active : state === 'stop' ? report : undefined;
          return (
            <li key={s.key} className={`step ${state}${state === 'stop' && tone ? ' ' + tone : ''}`} data-step={s.key} data-tour={s.key === 'search' ? 'run-locked' : undefined}
              aria-current={state === 'cur' || state === 'stop' ? 'step' : undefined} style={{ '--i': i } as CSSProperties}>
              <span className="step-dot">
                {state === 'done' && <I.check s={11} />}
                {state === 'stop' && <Stop s={12} />}
                {/* 没有可量化进度的阶段用一段转动的弧表示仍在进行 */}
                {state === 'cur' && ratio === undefined && <svg className="ph-ring ph-spin" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10.5" /></svg>}
                {state === 'cur' && ratio !== undefined && (
                  <svg className="ph-ring" viewBox="0 0 24 24" aria-hidden="true">
                    <circle cx="12" cy="12" r="10.5" />
                    {ratio > 0 && <circle cx="12" cy="12" r="10.5" className="ph-ring-v" strokeDasharray={RING} strokeDashoffset={RING * (1 - ratio)} />}
                  </svg>
                )}
              </span>
              <div className="step-b">
                {body && <div className="step-open">{body}</div>}
                <div className="step-r">
                  {!body && <span className="step-l">{s.label}{state === 'skip' && <small>已跳过</small>}</span>}
                  {results[s.key] && <div className="step-v">{results[s.key]}</div>}
                  {!body && took >= 1000 && <span className="step-t num" title="这一步在本轮的用时">{fmtElapsed(took)}</span>}
                </div>
                {own.length > 0 && (
                  <ul className="step-n">
                    {own.length > NOTE_LIMIT && <li><button className="btn link" onClick={() => openLog({ runId: own[0].runId, round: own[0].round })}>更早的 {own.length - NOTE_LIMIT} 条在本轮日志里</button></li>}
                    {own.slice(-NOTE_LIMIT).map((n) => <li key={n.id} className={n.kind}><time>{fmtClock(n.ts)}</time><span>{n.text}</span></li>)}
                  </ul>
                )}
              </div>
            </li>
          );
        })}
      </FlowMotion>
    </>
  );
}

// ───────── 页首 ─────────
/** 运行页页首：正在做什么任务、第几轮，停止按钮固定在右上，页面滚到哪里都能停。 */
export function RunHead({ task, tile, title, meta, lead }: { task: TaskView; tile?: ReactNode; title: ReactNode; meta: ReactNode; lead?: ReactNode }) {
  const stopping = taskStopping(task);
  const live = task.status !== 'stopped';
  return (
    <header className={'run-head' + (stopping ? ' stopping' : '')}>
      {lead}
      <div className="run-head-r">
        {tile}
        <div className="run-head-t"><h1>{title}</h1><div className="run-meta">{meta}</div></div>
        {live && (
          <button className="btn danger lg" onClick={stopTask} disabled={stopping} data-testid="stop" data-tour="run-actionbar">
            {stopping ? <Spinner /> : <I.stop s={13} />}
            {stopping ? '正在停止…' : task.status === 'preparing' ? '取消准备' : '停止'}
          </button>
        )}
      </div>
    </header>
  );
}

/** 正在进行的一步：标题、说明、右侧大数字，下面放进度。一步里先后有几个阶段时，`trail` 列出已走过的。 */
export function ActiveStep({ title, sub, count, facts, trail, children }: { title: ReactNode; sub?: ReactNode; count?: ReactNode; facts?: ReactNode; trail?: ReactNode; children?: ReactNode }) {
  return (
    <section className="now" data-tour="run-hero">
      <div className="now-h">
        <div className="now-t"><h2 data-testid="headline">{title}</h2>{sub && <p>{sub}</p>}{facts}</div>
        {count}
      </div>
      {children}
      {trail}
    </section>
  );
}

/** 当前一步里已经走过的阶段和用时，例如先运行测种脚本、再捕获 Seed。只有一个阶段时不显示。 */
export function PhaseTrail({ task, steps }: { task: TaskView; steps: FlowStep[] }) {
  const step = steps.find((s) => s.phases.includes(task.phase));
  const past = step?.phases.filter((p) => p !== task.phase && task.phaseTimes?.[p] !== undefined) ?? [];
  if (!past.length) return null;
  return <ul className="trail">{past.map((p) => <li key={p}><I.check s={11} />{phaseLabel(p)}{typeof task.phaseTimes![p] === 'number' && <span className="num">{fmtElapsed(task.phaseTimes![p]!)}</span>}</li>)}</ul>;
}

/**
 * 没有倒计时的阶段：已用时间，和本次运行里上次走这一阶段的用时对照。条到头不代表结束，超过上次后上次的位置往回缩。
 * 中途接上的任务不知道真正的开始时刻，只画活动条，不报时间。
 */
export function phasePace(elapsed: number, last?: number): { fill: number; mark?: number } {
  const e = Math.max(0, elapsed);
  if (!last || last < 1000) return { fill: 0 };
  const full = Math.max(last * 1.15, e * 1.05);
  return { fill: e / full, mark: last / full };
}
/** 过帧要推进多少由本轮目标决定，和上次比没有意义。 */
const VARIES: ReadonlySet<Phase> = new Set(['advance']);
/** 本次运行里上次走当前阶段的用时，单位毫秒。没有走过或不能比时为空。 */
export const lastPhaseTime = (task: Pick<TaskView, 'phase' | 'lastPhaseTimes'>) => (VARIES.has(task.phase) ? undefined : task.lastPhaseTimes?.[task.phase]);
export function PhaseClock({ since }: { since?: number | null }) {
  useNow(250, typeof since === 'number');
  if (typeof since !== 'number') return null;
  return <div className="big mono"><small>已用</small>{fmtDuration(Math.max(0, Date.now() - since), false)}</div>;
}
export function PhasePace({ task }: { task: TaskView }) {
  const since = task.phaseSince, last = lastPhaseTime(task);
  useNow(250, typeof since === 'number');
  const { fill, mark } = typeof since === 'number' ? phasePace(Date.now() - since, last) : { fill: 0, mark: undefined };
  return (
    <div className={'pace' + (mark === undefined ? ' free' : '')}>
      <div className="pace-bar"><i style={mark === undefined ? undefined : { transform: `scaleX(${fill})` }} />{mark !== undefined && <b style={{ left: `${mark * 100}%` }} />}</div>
      {mark !== undefined && <span className="pace-l num" style={{ right: `${(1 - mark) * 100}%` }}>上次 {fmtElapsed(last!)}</span>}
    </div>
  );
}

// ───────── 前几轮 ─────────
export const OUTCOME: Record<RoundSummary['outcome'], { l: string; tone: string }> = {
  running: { l: '进行中', tone: 'sig' },
  notShiny: { l: '未出闪', tone: '' },
  shiny: { l: '出闪', tone: 'gold' },
  noCandidate: { l: '无候选', tone: '' },
  captureExhausted: { l: '测种耗尽', tone: 'bad' },
  missedTrigger: { l: '错过触发帧', tone: 'warn' },
  userStopped: { l: '用户停止', tone: '' },
  deviceLost: { l: '设备断开', tone: 'bad' },
  scriptError: { l: '脚本失败', tone: 'bad' },
  missed: { l: '未命中', tone: 'warn' },
  // SPEC-11/12: 没有判闪证据时提醒人工核对，保留与明确未闪不同的视觉状态。
  unknown: { l: '未判定／待人工核对', tone: 'warn' },
  stopped: { l: '已停止', tone: '' },
  reverseGuard: { l: '反查保护', tone: 'gold' },
  named: { l: '已取名', tone: 'good' },
  starterMissed: { l: '错过选择时机', tone: 'warn' },
};

/** 结果直接说明走到哪一步的轮次。 */
const END_STEP: Partial<Record<RoundSummary['outcome'], string>> = {
  captureExhausted: 'seed', noCandidate: 'search', missedTrigger: 'wait', starterMissed: 'wait',
  shiny: 'ocr', notShiny: 'ocr', unknown: 'ocr', reverseGuard: 'reverse', named: 'naming',
};
/** 判过闪之后可能还跑了反查，没算出唯一 delay 时不留下痕迹。 */
const MAYBE_LATER: ReadonlySet<RoundSummary['outcome']> = new Set(['notShiny', 'unknown']);
/**
 * 一轮结束在第几步（从 0 起）。后端不记录结束阶段：未命中可能是没测出 Seed、校正失败或没赶上，
 * 脚本失败、断开和手动停止也一样，只能由留下的结果推出至少走到哪里。此时 `exact` 为 false，界面只说「至少」。
 */
export function endStep(r: Pick<RoundSummary, 'outcome' | 'seed0' | 'lockedAdv' | 'actualDelay' | 'candidateCount'>, steps: FlowStep[]): { index: number; exact: boolean } {
  const at = (key: string) => steps.findIndex((s) => s.key === key);
  const reverse = at('reverse');
  if (r.actualDelay !== undefined && reverse >= 0) return { index: reverse, exact: true };
  const key = END_STEP[r.outcome];
  // 关掉判闪时没有这一步，用它前面的撞闪代替。
  if (key) return { index: at(key) >= 0 ? at(key) : at('shiny') >= 0 ? at('shiny') : steps.length - 1, exact: reverse < 0 || !MAYBE_LATER.has(r.outcome) };
  return { index: r.lockedAdv !== undefined || r.candidateCount > 0 ? at('search') : r.seed0 ? at('seed') : 0, exact: false };
}

/** 直接列出的轮数，其余点开再看。 */
const ROUND_LIMIT = 8;

/** 本次运行已经跑完的轮次，最新的在最上面，用同一套步骤缩成一行。点一行打开该轮记录。 */
export function RecentRounds({ task, steps }: { task: TaskView; steps: FlowStep[] }) {
  const [all, setAll] = useState(false);
  // 打开页面时已经在的轮次直接显示，之后跑完的才播放挤入动画。
  const [opened] = useState(() => Math.max(0, ...task.history.map((r) => r.round)));
  const past = task.history.filter((r) => r.round !== task.summary?.round).sort((a, b) => b.round - a.round);
  const shown = all ? past : past.slice(0, ROUND_LIMIT);
  return (
    <section className="past" data-testid="past-rounds">
      <h2>前几轮<button className="btn link sm" onClick={() => navigate('records', { runId: task.runId })}>全部记录</button></h2>
      {!past.length && <p className="dim">跑完一轮后在这里列出结果。</p>}
      {shown.map((r) => {
        const o = OUTCOME[r.outcome];
        const end = endStep(r, steps);
        const time = fmtElapsed(Math.max(0, (r.endedAt ?? r.startedAt) - r.startedAt));
        const where = `${end.exact ? '走到' : '至少走到'}「${steps[end.index].label}」`;
        return (
          <button key={r.round} className={'round' + (r.round > opened ? ' fresh' : '')} onClick={() => navigate('records', { runId: r.runId, round: r.round })}
            title={[`第 ${r.round} 轮：${o.l}，${where}`, `用时 ${time}`, ...r.warnings].join('\n')}>
            <span className="dim num">第 {r.round} 轮</span>
            <span className={'round-s ' + o.tone} role="img" aria-label={where} style={{ gridTemplateColumns: `repeat(${steps.length}, 1fr)` }}>
              {steps.map((s, i) => <i key={s.key} className={i < end.index ? 'on' : i === end.index ? (end.exact ? 'end' : 'end open') : ''} />)}
            </span>
            <span className={'round-o ' + o.tone}>{o.l}</span>
            <span className="round-d ellipsis num">
              {r.actualDelay !== undefined ? `实测 delay ${r.actualDelay}` : r.lockedAdv !== undefined ? `Adv ${fmtInt(r.lockedAdv)}` : r.seed0 ? '没有锁定目标' : '没有测出 Seed'}
            </span>
            {r.warnings.length > 0 && <I.warn s={12} className="warn-t" />}
            <span className="round-t dim num">{time}</span>
          </button>
        );
      })}
      {past.length > shown.length && <button className="btn link sm past-more" onClick={() => setAll(true)}>再列出更早的 {past.length - shown.length} 轮</button>}
    </section>
  );
}
