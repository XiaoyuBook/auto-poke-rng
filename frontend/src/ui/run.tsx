import { useEffect, useState, type CSSProperties, type ReactNode } from 'react';
import type { Candidate, ControllerNeutral, StopReport, TimelineItem } from '../contract/types';
import { api, etaNow, isBlinkPhase, navigate, openLog, pastTrigger, projectedAdv, targetEtaNow, taskStopping, type TaskView } from '../store';
import { errorText } from '../lib/frames';
import { fmtClock, fmtDuration, fmtElapsed, fmtInt, tid6 } from '../lib/format';
import { I, Spinner } from './icons';
import { IvCell, Seed, Shiny, Sprite, useNow } from './common';
import { NATURES, STATS_SHORT } from '../data/game';

/** 当前阶段的推进比例：眨眼阶段按已计眨眼，等待触发按已推进的帧，撞闪按触发帧到目标的预计推进；其余阶段没有可量化的进度。 */
export function phaseProgress(task: Pick<TaskView, 'phase' | 'capture' | 'progress'>, now?: number): number | undefined {
  if (isBlinkPhase(task.phase) && task.capture && task.capture.total > 0) return task.capture.done / task.capture.total;
  const p = task.progress;
  if (task.phase === 'shiny' && p && pastTrigger(task)) {
    const span = p.targetAdv - p.triggerAdv;
    return span > 0 ? (projectedAdv(p, now) - p.triggerAdv) / span : 1;
  }
  if ((task.phase === 'waitTrigger' || task.phase === 'starterDialog') && p) {
    const span = p.triggerAdv - p.waitStartAdv;
    return span > 0 ? (p.currentAdv - p.waitStartAdv) / span : 1;
  }
  return undefined;
}

// ───────── Adv 轴 ─────────
// SPEC-03/07/14：进度轴只显示后台上报的帧数。放大短区间只影响绘图，不改倒计时和触发帧。
// SPEC-14：取名按目标 Adv 提前启动，不涉及宝可梦遭遇。条带说明和配置页使用相同含义。
export function AdvAxis({ p, delay, waitFrames, delayLabel = '按键到遭遇的延迟', triggerLabel = '触发帧', targetLabel = '目标 Adv' }: { p: NonNullable<TaskView['progress']>; delay: number; waitFrames: number; delayLabel?: string; triggerLabel?: string; targetLabel?: string }) {
  const start = p.waitStartAdv;
  // SPEC-07/14：顺延后可能只等一帧。两个非空区间各留至少 28% 放标签（最窄窗口也不相碰），
  // 同帧的触发点与端点合并，不能为了显示宽度画出不存在的 delay。
  const lead = Math.max(0, p.triggerAdv - start);
  const tail = p.targetAdv - p.triggerAdv;
  const share = lead / Math.max(1, lead + tail);
  const trigger = !tail ? 1 : !lead ? 0 : Math.max(0.28, Math.min(0.72, share));
  const pos = (a: number) => a < p.triggerAdv
    ? (a - start) / Math.max(1, lead) * trigger
    : trigger + (a - p.triggerAdv) / Math.max(1, tail) * (1 - trigger);
  const cur = Math.min(1, Math.max(0, pos(p.currentAdv)));
  const pct = (x: number) => `${(x * 100).toFixed(3)}%`;
  return (
    <div className="ruler">
      {/* SPEC-14：两段用不同比例绘制时说明一声，避免把条带长短当成等待长短。 */}
      <div className="axis" data-testid="adv-axis" title={lead > 0 && tail > 0 && trigger !== share ? `${trigger > share ? '等待段' : '末段'}已放大显示，长短不代表实际帧数` : undefined}>
        <div className="axis-track">
          {/* 刻度按真实帧数取整步长，放大过的区间刻度自然更疏，一眼能看出两段比例不同。 */}
          <span className="axis-ticks" style={{ left: 0, width: pct(trigger), ...ticks(lead, cur / trigger) }} />
          <span className="axis-ticks" style={{ left: pct(trigger), right: 0, ...ticks(tail, (cur - trigger) / (1 - trigger)) }} />
          {waitFrames > 0 && <div className="axis-seg wait" style={{ left: pct(trigger), width: pct(pos(p.triggerAdv + waitFrames) - trigger) }} title={`撞闪脚本内部等待 _闪帧 ${waitFrames}`} />}
          {delay > 0 && <div className="axis-seg delay" style={{ left: pct(pos(p.triggerAdv + waitFrames)), width: pct(1 - pos(p.triggerAdv + waitFrames)) }} title={`delay ${delay}（${delayLabel}）`} />}
          {(waitFrames > 0 || delay > 0) && <div className="axis-caps" style={{ left: pct(trigger) }}><div>{waitFrames > 0 && <span>闪帧 {waitFrames}</span>}{delay > 0 && <span>delay {delay}</span>}</div></div>}
          <div className="axis-mark bottom" style={{ left: 0, transform: 'none', alignItems: 'flex-start' }}><span className="num">{fmtInt(start)}</span><span className="dim">{trigger === 0 ? `开始等待 · ${triggerLabel}` : '开始等待'}</span></div>
          {lead > 0 && tail > 0 && <div className="axis-mark trig bottom" style={{ left: pct(trigger) }}><span className="num">{fmtInt(p.triggerAdv)}</span><span>{triggerLabel}</span></div>}
          <div className="axis-mark tgt bottom" style={{ left: '100%', transform: 'translateX(-100%)', alignItems: 'flex-end' }}><span className="num">{fmtInt(p.targetAdv)}</span><span>{tail === 0 ? `${triggerLabel} · ${targetLabel}` : targetLabel}</span></div>
          <span className="axis-goal" />
          <span className="axis-needle" style={{ left: pct(cur) }} />
        </div>
      </div>
    </div>
  );
}

/** 一段刻度：每段约 12–48 格，步长取 1、2、5 的十进倍数，单位帧。`on` 是这一段已走过的比例，走过的刻度点亮。 */
function ticks(frames: number, on: number): CSSProperties {
  if (frames < 1) return { display: 'none' };
  let step = 1;
  for (let i = 0; frames / step > 48; i += 1) step = [1, 2, 5][(i + 1) % 3] * 10 ** Math.floor((i + 1) / 3);
  return { '--tick': `${(100 * step) / frames}%`, '--on': `${Math.min(1, Math.max(0, on)) * 100}%` } as CSSProperties;
}

/** 眨眼计数：每次眨眼一格，已测到的点亮。与帧尺占同一位置，捕获和等待之间不跳版。 */
export function BlinkTrack({ done, total }: { done: number; total: number }) {
  return (
    <div className="blinks" role="img" aria-label={`眨眼 ${done}/${total}`}>
      {Array.from({ length: total }, (_, i) => <span key={i} className={i < done ? 'on' : i === done ? 'next' : ''} />)}
    </div>
  );
}

// ───────── 倒计时 ─────────
/** 右侧的大数字。前导的零和分、秒之后的零头压暗缩小，一眼先看到正在变的那一位。 */
export function BigNum({ label, text, soon, testid }: { label: ReactNode; text: string; soon?: boolean; testid?: string }) {
  const [, lead, main, rest] = text.match(/^((?:0+:)*0?(?=\d))?([^./]*)(.*)$/)!;
  return <div className={'big mono' + (soon ? ' soon' : '')} data-testid={testid}><small>{label}</small>{lead && <i>{lead}</i>}{main}{rest && <em>{rest}</em>}</div>;
}
/** 大号倒计时；下方的帧数等数据（`Metrics`）由页面另放。 */
export function Countdown({ task, label, toTarget }: { task: TaskView; label: string; toTarget?: boolean }) {
  // SPEC-03/14：定时器只触发重绘，首份进度和后续采样都要在渲染时读钟。
  useNow(100, !!task.progress && task.status === 'running');
  const eta = toTarget ? targetEtaNow(task.progress) : etaNow(task.progress);
  // 最后 10 秒点亮，提醒马上要动作
  const soon = !!task.progress && task.status === 'running' && eta < 10_000;
  return (
    <BigNum testid="countdown" label={label} soon={soon} text={task.progress ? fmtDuration(eta) : '—'} />
  );
}

// ───────── 时间线 ─────────
export function Timeline({ items, emptyText = '本轮尚无事件' }: { items: TimelineItem[]; emptyText?: string }) {
  const [el, setEl] = useState<HTMLUListElement | null>(null);
  useEffect(() => {
    if (el) el.scrollTop = el.scrollHeight;
  }, [el, items.length]);
  return (
    <ul className="tl" ref={setEl} data-testid="timeline">
      {items.map((t) => (
        <li key={t.id} className={t.kind}>
          <time>{fmtClock(t.ts)}</time>
          <span className="bul" />
          <span>{t.text}</span>
        </li>
      ))}
      {!items.length && <li><span /><span /><span className="dim">{emptyText}</span></li>}
    </ul>
  );
}

// ───────── 本轮目标 ─────────
/** 本轮锁定的个体：性格、个性与六项个体值。 */
export function LockedTarget({ c, note }: { c: Candidate; note?: ReactNode }) {
  return (
    <div className="lockt">
      <p>
        <Shiny v={c.shiny} />
        <b>{c.nature}</b>
        {c.characteristic && <span>{c.characteristic}</span>}
        <span>Adv <b className="num">{fmtInt(c.adv)}</b></span>
        {note}
      </p>
      <div className="ivs">
        {c.ivs.map((v, i) => (
          <div key={i}>
            <span>{STATS_SHORT[i]}</span>
            <b><IvCell v={v} /></b>
          </div>
        ))}
      </div>
    </div>
  );
}

// ───────── 本轮冻结 ─────────
/** 撞闪这一步要用的 delay：本轮冻结值、下轮预计，以及调整入口。 */
export function FrozenCard({ task, nextEstimate, nextReason, onOpenDelay }: { task: TaskView; nextEstimate?: number; nextReason?: string; onOpenDelay?: () => void }) {
  const s = task.summary;
  if (!s) return null;
  return (
    <div className="step-facts" data-testid="frozen">
      <span title="轮次开始时冻结，本轮重搜、续搜、补救测种都沿用此值">本轮 delay <b className="num">{s.frozen.delay}</b></span>
      <span title={nextReason ?? '新反查样本只影响下轮'}>下轮预计 <b className={'num' + (nextEstimate !== undefined && nextEstimate !== s.frozen.delay ? ' link-t' : '')}>{nextEstimate ?? '—'}</b></span>
      {onOpenDelay && <button className="btn link sm" onClick={onOpenDelay} title="调整 delay 策略，下轮生效">调整 delay</button>}
    </div>
  );
}

/** 本次运行已经过的时间，单独成组件，每秒只重绘这几个字。 */
export function Elapsed({ since }: { since: number }) {
  useNow(1000, true);
  return <span>已运行 {fmtElapsed(Date.now() - since)}</span>;
}

// ───────── 停机报告 ─────────
const TONE: Record<string, string> = { reverseGuard: 'warn', shinyFound: 'warn', starterShiny: 'warn', starterUnknown: 'bad', deviceLost: 'bad', scriptError: 'bad', sameSeedNoCandidate: 'bad', missedTrigger: 'bad', captureExhausted: 'bad', completed: 'good', user: '' };

export function ControllerNeutralInfo({ receipt }: { receipt?: ControllerNeutral }) {
  if (!receipt || receipt.status === 'notNeeded') return null;
  const label = { pending: '正在确认控制器释放', confirmed: '已确认控制器回到中性',
    unconfirmed: '控制器中性状态未确认', failed: '控制器释放失败' }[receipt.status];
  const warn = receipt.status === 'unconfirmed' || receipt.status === 'failed';
  return <div className={warn ? 'callout warn' : 'dim'} role={warn ? 'status' : undefined}>
    <b>{label}</b>{receipt.reason && <div>{receipt.reason}</div>}
    {receipt.cleanupError && <div>{receipt.cleanupError}</div>}
    {receipt.guidance && <div>{receipt.guidance}</div>}
  </div>;
}

export type ReportTone = '' | 'good' | 'warn' | 'bad';
/** 停机报告的语气，流程里停下的那一步用同一个图标和颜色。 */
export const reportTone = (report: Pick<StopReport, 'outcome' | 'code'>): ReportTone =>
  report.outcome === 'named' || report.outcome === 'noCandidate' ? 'good' : (TONE[report.outcome ?? report.code] ?? '') as ReportTone;
export const TONE_ICON = { good: I.check, warn: I.star, bad: I.warn, '': I.stop } as const;

/** 星光在立绘周围的位置（百分比）和大小（像素）。 */
const SPARKS = [[14, 30, 20], [84, 16, 26], [92, 62, 16], [22, 78, 24], [58, 4, 15], [66, 88, 18], [4, 56, 13]];
/** 停在闪光上时的立绘。登场动画由换步动画驱动，重新打开页面时直接显示。 */
function ShinyArt({ id }: { id: number }) {
  return (
    <div className="shiny-art" aria-hidden="true">
      <Sprite id={id} size="lg" shiny />
      {SPARKS.map(([x, y, s], i) => <svg key={i} className="spark" viewBox="-10 -10 20 20" style={{ left: `${x}%`, top: `${y}%`, width: s, height: s }}><path d="M0-10C.9-2.6 2.6-.9 10 0 2.6.9.9 2.6 0 10-.9 2.6-2.6.9-10 0-2.6-.9-.9-2.6 0-10Z" /></svg>)}
    </div>
  );
}

export function StopReportCard({ report, species, onBackToConfig, onFix }: { report: StopReport; species?: number; onBackToConfig: () => void; onFix?: (a: StopReport['suggestions'][number]['action']) => void }) {
  const [cands, setCands] = useState<Candidate[]>([]);
  const [error, setError] = useState('');
  useEffect(() => {
    let active = true;
    setCands([]);
    setError('');
    const refs = report.candidateRefs?.length ? report.candidateRefs : report.candidateIds.map((candidateId) => ({ candidateId }));
    if (!refs.length) return;
    Promise.all(refs.map((ref) =>
      api().request('records.candidates', { runId: report.runId, round: report.round, offset: 0, limit: 1, ...ref })
    )).then((results) => {
      if (active) setCands(results.flatMap((result) => result.rows));
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, [report]);
  const tone = reportTone(report);
  const Ic = TONE_ICON[tone];
  const art = tone === 'warn' && species !== undefined;
  return (
    <section className={'report ' + tone + (art ? ' has-art' : '')} data-testid="stop-report" aria-live="polite">
      {/* SPEC-11/19：出闪停机和反查保护都以闪光为停机原因，目标没有限定闪光时也用闪光配色 */}
      {art && <ShinyArt id={species} />}
      <div className="report-h">
        <div className="report-ic"><Ic s={18} /></div>
        <div className="grow">
          <h2>{report.title}</h2>
          <p>{report.detail}</p>
          <div className="report-m">
            运行 <span className="mono">{report.runId}</span> · 第 {report.round} 轮 · 停在「{phaseName(report.phase)}」
            {report.inputsStopped === true && <> · <span>已停止后续输入</span></>}
            {report.framePath && <> · <span className="gold" title={report.framePath}>已保存停机帧</span></>}
          </div>
        </div>
      </div>
      <ControllerNeutralInfo receipt={report.controllerNeutral} />
      {(report.outcome === 'named' || report.code === 'named') && <div className="callout">请在游戏中核对实际 TID。</div>}
      {report.evidence.length > 0 && (
        <dl className="evidence" style={{ margin: 0 }}>
          {report.evidence.map((e) => (
            <div key={e.label} className={'ev ' + (e.tone ?? '')}>
              <dt>{e.label}</dt>
              <dd>{e.value}</dd>
              {e.compare && <Compare c={e.compare} />}
            </div>
          ))}
        </dl>
      )}
      {error && <div className="callout warn" role="alert">{error}</div>}
      {cands.length > 0 && (
        <div className="report-c">
          {cands.map((c) => (
            <div key={c.id} className="report-cand" data-testid="guard-candidate">
              {/* 报告里已经画了同一只时不重复 */}
              {c.species !== species && <Sprite id={c.species} shiny={c.shiny !== 'none'} />}
              <LockedTarget c={c} note={<span className="dim">PID {c.pid}</span>} />
              <button className="btn link sm" onClick={() => navigate('records', { runId: report.runId, round: report.round, candidate: c.rowId ?? c.id, snapshotId: c.snapshotId })}>在本轮候选中查看</button>
            </div>
          ))}
        </div>
      )}
      <div className="report-f">
        <button className="btn" onClick={() => openLog({ runId: report.runId, round: report.round })} data-testid="open-round-log"><I.log s={14} />本轮日志</button>
        <button className="btn" onClick={() => navigate('records', { runId: report.runId, round: report.round, candidate: report.candidateRefs?.[0]?.rowId ?? report.candidateIds[0], snapshotId: report.candidateRefs?.[0]?.snapshotId })}><I.history s={14} />轮次记录</button>
        {report.suggestions
          .filter((s) => s.action.kind !== 'openRecord')
          .map((s) => (
            <button key={s.label} className="btn" onClick={() => onFix?.(s.action)}>{s.label}</button>
          ))}
        <span className="sp" />
        <button className="btn primary" onClick={onBackToConfig}>返回配置</button>
      </div>
    </section>
  );
}

function Compare({ c }: { c: NonNullable<StopReport['evidence'][number]['compare']> }) {
  const max = Math.max(1, c.threshold, c.measured) * 1.3;
  const th = (c.threshold / max) * 100;
  const me = (c.measured / max) * 100;
  return (
    <div>
      <div className="cmp" style={{ '--th': `${th}%`, '--me': `${me}%` } as CSSProperties}>
        <div className="ticks" />
        <b />
      </div>
      <div className="cmp-l" style={{ '--th': `${th}%` } as CSSProperties}><span>阈值 {c.threshold} {c.unit}</span><span>{c.higherMeans}</span></div>
    </div>
  );
}

const PH: Record<string, string> = { seedScript: '测种脚本', capture: '捕获 Seed', search: '搜索', advance: '过帧', transition: '过场', correction: '校正', reseed: '补救重测', waitTrigger: '等待触发帧', shiny: '撞闪', ocr: 'OCR 判闪', reverse: '自动反查', escape: '逃跑续搜', starterDialog: '御三家对话', naming: '取名', idle: '空闲', stopping: '停止' };
export const phaseName = (p: string) => PH[p] ?? p;

// ───────── 运行头部 ─────────
export function StoppingNote({ task }: { task: TaskView }) {
  // 任务已开始、第一个阶段还没到时（首轮 OCR 预热、缩放检查），流程里还没有正在进行的一步
  if (task.status === 'preparing' || (task.status === 'running' && task.phase === 'idle')) return <div className="callout" role="status"><Spinner />正在准备</div>;
  if (!taskStopping(task)) return null;
  const now = Date.now();
  return (
    <div className="callout warn" data-testid="stopping">
      <Spinner />
      <span>
        {task.status === 'releasing' ? '正在释放控制器和其他资源…' : '正在取消，等待任务确认…'}
        {task.stopRequestedAt && <span className="dim"> 已等待 {((now - task.stopRequestedAt) / 1000).toFixed(0)} 秒</span>}
      </span>
    </div>
  );
}

export function SeedLine({ s0, s1 }: { s0?: string; s1?: string }) {
  if (!s0) return <span className="dim">尚未捕获</span>;
  return (
    <span className="seed-line">
      <Seed v={s0} label="Seed0" />
      <Seed v={s1} label="Seed1" />
    </span>
  );
}

export { NATURES, tid6 };
