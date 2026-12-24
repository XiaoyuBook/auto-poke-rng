import { useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { api, navigate, type TaskView } from '../store';
import { fmtElapsed } from '../lib/format';
import { screenState, watchScreen } from '../lib/screen';
import { loadArt } from './common';
import { recentStand } from './Target';
import { sampleValues } from './stage-art';
import { leaveFrom, recentBox, TargetTile, useDomLayoutEffect } from './handoff';
import { OUTCOME, stepStates, type FlowStep } from './RunFlow';
import { BeadScene } from './bead-scene';
import { beadState, finishedRounds, type Box } from './bead-model';

/** 动效时长倍率；系统要求减少动效时为 0。 */
export const motionScale = () => (matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : Number(getComputedStyle(document.documentElement).getPropertyValue('--motion-scale')) || 0);
/** 底部一轮占的宽度，与样式里的 `.bd-round` 一致，单位 px。 */
const ROUND_W = 76;

/** 轮次多到三四位数时缩小字号，不挤出圆圈。 */
const RoundNo = ({ n }: { n: number }) => <i className="num" style={n > 99 ? { fontSize: n > 999 ? 9.5 : 11.5 } : undefined}>{n}</i>;

/** 换内容时旧的往上走、新的从下面上来。`v` 不变时不动。 */
export function Swap({ v }: { v: string }) {
  const [pair, setPair] = useState({ now: v, old: '', n: 0 });
  if (pair.now !== v) setPair({ now: v, old: pair.now, n: pair.n + 1 });
  return (
    <span className="swap">
      <span key={pair.n} className={pair.n ? 'swap-in' : undefined}>{v}</span>
      {pair.n > 0 && <span key={`o${pair.n}`} className="swap-out" aria-hidden="true">{pair.old}</span>}
    </span>
  );
}

/** 舞台上方的大数字和说明。`roll` 为假时数字直接改写，用于每秒变很多次的倒数。 */
export function BeadCount({ value, unit, roll, title, children }: { value: string; unit?: string; roll?: boolean; title: string; children?: ReactNode }) {
  return (
    <section className="bd-now" data-tour="run-hero">
      {value && (
        <span className="bd-n num" data-testid="count">
          {roll ? <><span className="sr">{value}</span><span aria-hidden="true">{[...value].map((c, i) => <Swap key={value.length - i} v={c} />)}</span></> : value}
        </span>
      )}
      {value && unit && <span className="bd-unit num">{unit}</span>}
      <div className="bd-text">
        <h2 data-testid="headline"><Swap v={title} /></h2>
        {children}
      </div>
    </section>
  );
}

/** 七步一行：做完的写用时，当前一步标出进行中，后面一步标出是下一步。 */
function BeadSteps({ task, steps, skipBefore, pending, stoppedAt }: { stoppedAt?: TaskView['phase']; task: TaskView; steps: FlowStep[]; skipBefore: number; pending: string[] }) {
  // 停机后任务的阶段已经清空，停在哪一步以报告为准。
  const phase = stoppedAt ?? task.phase, at = steps.findIndex((s) => s.phases.includes(phase));
  const states = stepStates(steps.length, at, { skipBefore, pending: pending.map((key) => steps.findIndex((s) => s.key === key)) });
  const next = stoppedAt ? -1 : states.findIndex((state, i) => i !== at && state === 'todo');
  return (
    <ol className="bd-steps" data-tour="run-timeline" aria-label="本轮步骤">
      {steps.map((s, i) => {
        // 其中有一段不知道多久时整步不写，不能拿剩下的几段当全程。
        const known = states[i] === 'done' && s.phases.every((p) => task.phaseTimes?.[p] !== null);
        const took = known ? s.phases.reduce((sum, p) => sum + (task.phaseTimes?.[p] ?? 0), 0) : 0;
        const note = states[i] === 'skip' ? '跳过' : states[i] === 'cur' ? (stoppedAt ? '停在这里' : '进行中') : i === next ? '下一步' : took >= 1000 ? fmtElapsed(took) : '';
        return <li key={s.key} className={states[i] + (i === next ? ' next' : '')} data-step={s.key} aria-current={i === at ? 'step' : undefined}><span>{s.label}</span><small className="num">{note}</small></li>;
      })}
    </ol>
  );
}

/** 跑完的轮次排成一行，最新的在右，后面接着正在跑的这一轮。放不下时只留最近几轮。 */
function BeadRounds({ task, width }: { task: TaskView; width: number }) {
  const past = finishedRounds(task);
  const last = past.at(-1)?.round ?? 0;
  // 刚跑完的那一轮等球落到位再出现，其余的始终显示。
  const [landed, setLanded] = useState(last);
  const shown = past.slice(-Math.max(1, Math.floor(width / ROUND_W) - 1));
  const from = past.length - shown.length;
  // 多出一轮把最旧的挤走时整行左移补位；只是改窗口宽度时不动。
  const [row, setRow] = useState({ last, from, slides: 0 });
  if (row.last !== last || row.from !== from) setRow({ last, from, slides: row.slides + (row.last !== last && from > row.from ? 1 : 0) });
  return (
    <div className="bd-rounds" data-testid="past-rounds">
      {/* 两个名字轮换才能连着重播，换 key 重建会丢掉键盘焦点。 */}
      <div className={'bd-string' + (row.slides ? ` slide-${row.slides % 2}` : '')}>
        {shown.map((r) => {
          const o = OUTCOME[r.outcome], time = fmtElapsed(Math.max(0, (r.endedAt ?? r.startedAt) - r.startedAt));
          return (
            <button key={r.round} className={`bd-round ${o.tone}${r.round === last && last > landed ? ' fresh' : ''}`} data-round={r.round} onAnimationEnd={() => setLanded(last)} title={[`第 ${r.round} 轮：${o.l}，用时 ${time}`, ...r.warnings].join('\n')}
              onClick={() => navigate('records', { runId: r.runId, round: r.round })}>
              <RoundNo n={r.round} />
              <span className="num">{r.outcome !== 'notShiny' ? o.l : r.actualDelay !== undefined ? `delay ${r.actualDelay}` : o.l}</span>
            </button>
          );
        })}
        {task.round > 0 && <div className="bd-round now"><RoundNo n={task.round} /><span>这一轮</span></div>}
      </div>
    </div>
  );
}

/**
 * 运行页的舞台：同一批精灵球贯穿一轮，搜索选中的那颗由画布一直演到落在台子上，再收进底部那一排。
 * 画布铺满整个窗口、垫在侧栏和监看栏后面，文字和按钮仍是普通页面元素。停机后换成左边报告、右边精灵。
 */
export function RunBeads({ task, species, shiny, bad, need, steps, skipBefore, pending, head, notice, facts, now, delay, report, ended }: {
  /** 停机后放在步骤下面的本次小结。 */ ended?: ReactNode;
  task: TaskView; species: number; shiny?: boolean; bad: boolean; need: number; steps: FlowStep[]; skipBefore: number; pending: string[];
  head: ReactNode; notice?: ReactNode; facts: ReactNode; now: ReactNode; delay: ReactNode; report?: ReactNode;
}) {
  const root = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null), field = useRef<HTMLDivElement>(null), scene = useRef<BeadScene>();
  const [shell, setShell] = useState<HTMLElement | null>(null);
  const [width, setWidth] = useState(0);
  const stopped = task.status === 'stopped';

  useDomLayoutEffect(() => {
    const el = root.current!.closest<HTMLElement>('.shell')!;
    setShell(el);
    el.classList.add('beads-on');
    return () => el.classList.remove('beads-on', 'beads-ink', 'beads-lit');
  }, []);

  useDomLayoutEffect(() => {
    if (!shell || !canvas.current) return;
    const page = root.current!;
    const box = (el?: Element | null): Box | null => {
      const r = el?.getBoundingClientRect(), o = page.getBoundingClientRect();
      return r?.width ? { x: r.left - o.left, y: r.top - o.top, w: r.width, h: r.height } : null;
    };
    const s = (scene.current = new BeadScene(canvas.current, {
      stage: () => { const r = page.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; },
      field: () => box(field.current) ?? { x: 0, y: 0, w: 1, h: 1 },
      dock: () => box(page.querySelector('.bd-tile')),
      slot: (round) => box(page.querySelector(`[data-round="${round}"] i`)),
      away: (on) => { page.dataset.away = String(on); },
      ink: (dark, light = false) => { shell.classList.toggle('beads-ink', dark); shell.classList.toggle('beads-lit', light); },
    }));
    s.theme(true);
    const from = recentBox('target'), o = page.getBoundingClientRect(), stand = recentStand();
    // 配置页的台子从原处接过来，散成测种那一团球。
    if (stand && !stopped) s.welcome({ ...stand, x: stand.x - o.left, y: stand.y.map((v) => v - o.top), balls: stand.balls.map((q) => ({ ...q, x: q.x - o.left, y: q.y - o.top })) });
    // 停机版面的精灵靠右停，监看栏出现后还会移位，不能用页面元素按旧宽度算出的入场动画，改由画布飞过去。
    if (from && stopped) page.querySelector('.bd-tile')?.getAnimations().forEach((a) => a.cancel());
    if (from) s.arrive({ x: from.left - o.left, y: from.top - o.top, w: from.width, h: from.height }, !!shiny && task.status !== 'stopped');
    const themed = new MutationObserver(() => s.theme(true));
    themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-base', 'data-card', 'style'] });
    const fit = () => {
      setWidth(field.current!.clientWidth);
      s.resize(innerWidth, innerHeight, Math.min(2, devicePixelRatio || 1));
    };
    const observer = new ResizeObserver(fit);
    observer.observe(page);
    observer.observe(field.current!);
    addEventListener('resize', fit);
    fit();
    s.pace(screenState());
    const unwatch = watchScreen((state) => s.pace(state));
    return () => {
      unwatch();
      observer.disconnect();
      themed.disconnect();
      removeEventListener('resize', fit);
      const at = s.targetBox(), page0 = page.getBoundingClientRect();
      if (at) leaveFrom('target', new DOMRect(page0.left + at.x, page0.top + at.y, at.w, at.h));
      s.destroy();
      scene.current = undefined;
    };
  }, [shell]);

  useEffect(() => {
    let alive = true;
    void Promise.all([loadArt(species), loadArt(species, true)]).then(([art, shiny]) => { if (alive) scene.current?.setArt(art, shiny); });
    return () => { alive = false; };
  }, [species, shell]);

  // 台子上以前的落点和配置页是同一份。只取开跑前的，这次跑出来的由舞台按轮次自己加，不会算两遍。
  useEffect(() => {
    let alive = true;
    api().request('hunt.delaySamples', { species, starter: task.kind === 'starter', offset: 0, limit: 60 })
      .then(({ rows }) => { if (alive && scene.current) scene.current.samples = sampleValues(rows, task.startedAt).reverse(); })
      // 读不到只是台子上少几颗旧球，运行不受影响。
      .catch(() => {});
    return () => { alive = false; };
  }, [species, shell, task.kind, task.startedAt]);

  const state = beadState(task, { bad, need });
  useEffect(() => { scene.current?.update(state, motionScale()); });

  const past = finishedRounds(task), missed = past.filter((r) => r.outcome === 'notShiny').length;
  return (
    <div ref={root} className={'bd' + (stopped ? ' ended' : '')} data-away="false">
      {shell && createPortal(<canvas ref={canvas} className="bd-canvas" aria-hidden="true" />, shell)}
      {/* 只占位：配置页的精灵卡从原处移到这里，画布里的精灵跟着它走。 */}
      <TargetTile className="bd-tile" id={species} />
      {head}
      {notice}
      {!stopped && <div className="bd-facts" data-tour="run-locked">{facts}</div>}
      {!stopped && now}
      {!stopped && <BeadSteps task={task} steps={steps} skipBefore={skipBefore} pending={pending} />}
      <div ref={field} className="bd-field" />
      {stopped ? (
        // 出闪和出错时球会落满底部，要给它们留地方；其余停机用底部放跑过的轮次，位置和运行时一样。
        <div className="bd-end" data-end={state.seg === 'stopShiny' ? 'shiny' : state.seg === 'stopGuard' ? 'guard' : undefined} data-pile={state.seg === 'stopShiny' || state.seg === 'stopError'}>
          {report}
          <div className="bd-sum">
            <BeadSteps task={task} steps={steps} skipBefore={skipBefore} pending={pending} stoppedAt={task.report?.phase ?? 'idle'} />
            {ended}
            {width > 0 && <div className="bd-past"><BeadRounds task={task} width={width} /></div>}
          </div>
        </div>
      ) : (
        <footer className="bd-foot">
          <div className="bd-foot-h"><span>{!past.length ? '跑完的轮次会排在这里' : missed === past.length ? `前 ${missed} 轮未出闪` : `已跑完 ${past.length} 轮`}</span>{delay}</div>
          {width > 0 && <BeadRounds task={task} width={width} />}
        </footer>
      )}
    </div>
  );
}
