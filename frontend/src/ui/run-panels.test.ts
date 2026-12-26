import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { BackendEvent, Candidate, Phase, RoundSummary, TargetFilter } from '../contract/types';
import { SPECIES } from '../data/game';
import { wantsShiny } from '../lib/target';
import { connectBackend, getState, setState, type TaskView } from '../store';
import { HUNT_FLOW, OUTCOME, RecentRounds, RunFlow } from './RunFlow';
import { StopReportCard } from './run';

/** 可重放的伪随机数（mulberry32），失败时按种子复现。 */
const rng = (seed: number) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

describe('运行页「前几轮」', () => {
  const round = (n: number, patch: Partial<RoundSummary> = {}): RoundSummary => ({
    runId: 'r', round: n, kind: 'hunt', outcome: 'notShiny', startedAt: 0, endedAt: 60_000, candidateCount: 0, warnings: [], researchCount: 0,
    frozen: { delay: 80, species: 493, strategy: 'fixed', scriptWaitFrames: 0 }, ...patch,
  });
  const render = (history: RoundSummary[], summary?: RoundSummary) => renderToStaticMarkup(createElement(RecentRounds, { steps: HUNT_FLOW, task: { runId: 'r', history, summary } as unknown as TaskView }));
  const rows = (history: RoundSummary[], summary?: RoundSummary) => {
    const html = render(history, summary);
    return [...html.matchAll(/<button[^>]*class="round"[^>]*>([\s\S]*?)<\/button>/g)].map((m) => m[1]);
  };

  it('最新一轮在最上面，每轮只出现一次；当前轮在流程里，不在这里重复；多出的轮数写明，不悄悄截掉', () => {
    for (let seed = 1; seed <= 60; seed++) {
      const next = rng(seed);
      const count = Math.floor(next() * 70);
      const outcomes = Object.keys(OUTCOME) as RoundSummary['outcome'][];
      const history = Array.from({ length: count }, (_, i) => round(i + 1, { outcome: outcomes[Math.floor(next() * outcomes.length)] }));
      // 当前轮结束后，后端可能已把它写进历史，摘要里还保留着同一轮。
      const live = next() < 0.5 ? round(Math.max(1, count + (next() < 0.5 ? 0 : 1)), { outcome: 'running', endedAt: undefined }) : undefined;
      const all = history.map((r) => r.round).filter((n) => n !== live?.round).sort((a, b) => b - a);
      const html = render(history, live);
      const got = rows(history, live);
      expect(got.map((r) => Number(r.match(/第 (\d+) 轮/)![1])), `seed ${seed}`).toEqual(all.slice(0, 8));
      expect(Number(html.match(/更早的 (\d+) 轮/)?.[1] ?? 0), `seed ${seed}`).toBe(Math.max(0, all.length - 8));
      got.forEach((r, i) => {
        expect(r, `seed ${seed}`).toContain(OUTCOME[history[all[i] - 1].outcome].l);
        // 小格与流程的步骤一一对应，恰好标出一个结束位置。
        expect(r.match(/<i /g), `seed ${seed}`).toHaveLength(HUNT_FLOW.length);
        expect(r.match(/<i class="end[ "]/g), `seed ${seed}`).toHaveLength(1);
      });
    }
  });

  it('有实测 delay 写 delay，只锁定目标的写帧数；两者皆无时分清是未测得 Seed 还是未锁定目标', () => {
    const [measured, locked, unlocked, seedless] = rows([
      round(1), round(2, { seed0: 'A' }), round(3, { seed0: 'A', lockedAdv: 1491 }), round(4, { seed0: 'A', lockedAdv: 1491, actualDelay: 81 }),
    ], round(5, { outcome: 'running', endedAt: undefined }));
    expect(seedless).toContain('未测得 Seed');
    expect(unlocked).toContain('未锁定目标');
    expect(locked).toMatch(/Adv 1\D?491/);
    expect(measured).toContain('实测 delay 81');
  });
});

it('停机报告的实测值与阈值：数字和单位之间隔开，与其余页面同一写法', () => {
  const next = rng(20261227);
  for (let i = 0; i < 100; i += 1) {
    const [measured, threshold] = [next() * 20, next() * 20].map((value) => Number(value.toFixed(2))), unit = ['秒', '帧', '毫秒'][i % 3];
    const html = renderToStaticMarkup(createElement(StopReportCard, { onBackToConfig: () => {}, report: { runId: 'r', round: 1, phase: 'ocr', code: 'shinyFound', title: '', detail: '', candidateIds: [], suggestions: [],
      evidence: [{ label: '对话间隔', value: '', compare: { measured, threshold, unit, higherMeans: '高于阈值即为疑似闪光' } }] } }));
    const said = html.replace(/<!-- -->/g, '');
    expect(said).toContain(`测得 ${measured} ${unit}<`);
    expect(said).toContain(`阈值 ${threshold} ${unit}，高于阈值即为疑似闪光`);
  }
});

it('只有每组条件都要求异色、且精灵不锁闪时才显示闪光配色', () => {
  const values: Array<TargetFilter['shiny']> = [undefined, 'any', 'none', 'star', 'square', 'either'];
  const want = (v: TargetFilter['shiny']) => v === 'star' || v === 'square' || v === 'either';
  const group = (shiny: TargetFilter['shiny']) => ({ shiny }) as TargetFilter;
  for (const { id, shinyRule } of SPECIES) {
    const open = shinyRule !== 'locked';
    expect(wantsShiny(id, []), String(id)).toBe(false);
    for (const a of values) {
      expect(wantsShiny(id, [group(a)]), `${id} ${a}`).toBe(open && want(a));
      for (const b of values) expect(wantsShiny(id, [group(a), group(b)]), `${id} ${a} ${b}`).toBe(open && want(a) && want(b));
    }
  }
});

// 后端停机固定按 round.updated（已写结束时间）→ target.cleared → progress.clear → run.stopped 发送。
// 收尾的 target.cleared 只表示不再执行，玩家仍要看到这一轮追的是哪只；运行中重搜无果的清除照常生效。
describe('停机后保留本轮锁定的目标', () => {
  afterEach(() => setState(() => ({ task: null })));
  const start = (kind: 'hunt' | 'tid', outcome: RoundSummary['outcome'], cleared: number) => {
    let push!: (event: BackendEvent) => void;
    const off = connectBackend({ request: async () => undefined as never, subscribe(fn) { push = fn; return () => {}; } });
    const summary: RoundSummary = { runId: 'r', round: 1, kind, outcome: 'running', startedAt: 1, candidateCount: 1, warnings: [], researchCount: 0, seed0: 'A',
      frozen: { delay: 80, species: 493, strategy: 'fixed', scriptWaitFrames: 0 } };
    const lock = (adv: number) => {
      push({ type: 'round.updated', summary: { ...summary, lockedAdv: adv } });
      push({ type: 'target.locked', runId: 'r', round: 1, candidate: { id: String(adv), adv, shiny: 'square' } as Candidate, researched: adv > 1000 });
    };
    push({ type: 'run.started', runId: 'r', kind, startPoint: 'script', loop: { kind: 'infinite' }, startedAt: 1 });
    push({ type: 'round.started', summary });
    lock(1000);
    for (let i = 0; i < cleared; i++) {
      push({ type: 'target.cleared', runId: 'r', round: 1 });
      expect(getState().task?.locked, '重搜无果时清掉旧目标').toBeUndefined();
      expect(getState().task?.summary?.lockedAdv).toBeUndefined();
      lock(1001 + i);
    }
    const adv = 1000 + cleared;
    push({ type: 'round.updated', summary: { ...summary, outcome, endedAt: 2, lockedAdv: adv } });
    push({ type: 'target.cleared', runId: 'r', round: 1 });
    push({ type: 'progress.clear', runId: 'r' });
    push({ type: 'run.stopped', report: { runId: 'r', round: 1, phase: 'ocr', code: 'user', title: '', detail: '', evidence: [], candidateIds: [], suggestions: [] } });
    off();
    return adv;
  };

  it('每种结果停机后，个体、重搜标记和本轮摘要里的帧数都还在', () => {
    for (const kind of ['hunt', 'tid'] as const) for (const outcome of Object.keys(OUTCOME) as RoundSummary['outcome'][]) for (const cleared of [0, 1, 3]) {
      const adv = start(kind, outcome, cleared);
      const task = getState().task!;
      const tag = `${kind} ${outcome} 重搜 ${cleared} 次`;
      expect(task.status, tag).toBe('stopped');
      expect(task.progress, tag).toBeUndefined();
      expect(task.locked?.adv, tag).toBe(adv);
      expect(task.researched, tag).toBe(cleared > 0);
      expect(task.summary?.lockedAdv, tag).toBe(adv);
    }
  });
});

// 各阶段用时只由收到阶段事件的时刻得出，后端不上报。页面中途接上时，补发的旧阶段会在一瞬间到齐，不能当成刚开始。
describe('阶段用时', () => {
  afterEach(() => { vi.useRealTimers(); setState(() => ({ task: null })); });
  const PHASES: Phase[] = ['seedScript', 'capture', 'search', 'advance', 'waitTrigger', 'shiny', 'ocr', 'reverse'];
  const open = () => {
    let push!: (event: BackendEvent) => void;
    const off = connectBackend({ request: async () => undefined as never, subscribe(fn) { push = fn; return () => {}; } });
    const round = (n: number) => push({ type: 'round.started', summary: { runId: 'r', round: n, kind: 'hunt', outcome: 'running', startedAt: 1, candidateCount: 0, warnings: [], researchCount: 0,
      frozen: { delay: 80, species: 493, strategy: 'fixed', scriptWaitFrames: 0 } } });
    const phase = (p: Phase, n = 1) => push({ type: 'phase', runId: 'r', round: n, phase: p, label: p });
    return { push, off, round, phase };
  };

  it('属性：重复上报不清零，同一阶段走几次就累加到本轮；「上次」是最近走完的那一次，不是合计', () => {
    for (let seed = 1; seed <= 80; seed++) {
      const next = rng(seed);
      vi.useFakeTimers({ now: 1_000_000 });
      setState(() => ({ task: null }));
      const { push, off, round, phase } = open();
      push({ type: 'run.started', runId: 'r', kind: 'hunt', startPoint: 'script', loop: { kind: 'infinite' }, startedAt: Date.now() });
      const last: Record<string, number> = {};
      let running: { phase: string; ms: number } | undefined;
      const settle = () => { if (running) last[running.phase] = running.ms; running = undefined; };
      for (let n = 1; n <= 3; n++) {
        round(n);
        settle();
        const sum: Record<string, number> = {};
        const times = 1 + Math.floor(next() * 8);
        for (let i = 0; i < times; i++) {
          const p = PHASES[Math.floor(next() * PHASES.length)];
          for (let again = next() < 0.4 ? 2 : 1; again > 0; again--) {
            phase(p, n);
            if (running?.phase !== p) settle();
            const ms = Math.floor(next() * 90_000);
            vi.advanceTimersByTime(ms);
            running = { phase: p, ms: (running?.ms ?? 0) + ms };
            sum[p] = (sum[p] ?? 0) + ms;
          }
        }
        expect(getState().task?.lastPhaseTimes ?? {}, `seed ${seed} 第 ${n} 轮`).toEqual(last);
        if (n === 3) {
          push({ type: 'run.stopped', report: { runId: 'r', round: n, phase: 'ocr', code: 'user', title: '', detail: '', evidence: [], candidateIds: [], suggestions: [] } });
          expect(getState().task?.phaseTimes, `seed ${seed} 停机`).toEqual(sum);
        }
      }
      off();
    }
  });

  it('中途接上正在跑的任务：补发的阶段不报用时，之后真正开始的阶段照常计时', () => {
    vi.useFakeTimers({ now: 10_000_000 });
    const { push, off, round, phase } = open();
    push({ type: 'run.started', runId: 'r', kind: 'hunt', startPoint: 'script', loop: { kind: 'infinite' }, startedAt: Date.now() - 600_000 });
    round(1);
    // 重连只补发最新一个阶段
    phase('seedScript');
    expect(getState().task?.phaseSince).toBeNull();
    vi.advanceTimersByTime(20_000);
    phase('seedScript');
    expect(getState().task?.phaseSince).toBeNull();
    phase('capture');
    vi.advanceTimersByTime(4000);
    phase('search');
    vi.advanceTimersByTime(3000);
    phase('advance');
    const { phaseTimes, lastPhaseTimes } = getState().task!;
    expect(phaseTimes).toEqual({ seedScript: null, capture: 4000, search: 3000 });
    expect(lastPhaseTimes).toEqual({ capture: 4000, search: 3000 });
    // 测种脚本跑了多久不知道，整步不能只写捕获的 4 秒。
    const html = renderToStaticMarkup(createElement(RunFlow, { steps: HUNT_FLOW, phase: 'advance', times: phaseTimes }));
    expect([...html.matchAll(/class="step-t[^>]*>([^<]*)</g)].map((m) => m[1])).toEqual(['3 秒']);
    off();
  });
});
