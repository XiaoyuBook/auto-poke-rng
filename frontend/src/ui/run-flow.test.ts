import { describe, expect, it } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { Phase, RoundSummary, TimelineItem } from '../contract/types';
import { HUNT_FLOW, OUTCOME, RunFlow, STARTER_FLOW, TID_FLOW, endStep, phasePace } from './RunFlow';
import { BigNum, phaseProgress } from './run';
import { fmtDuration, fmtElapsed } from '../lib/format';
import { alphaBounds, fitPixelArt } from '../lib/pixel-sprite';

function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const FLOWS = [HUNT_FLOW, STARTER_FLOW, TID_FLOW, HUNT_FLOW.filter((s) => s.key !== 'ocr')];
/** 按步骤切开渲染结果。 */
const stepsOf = (html: string) => html.split('<li class="step ').slice(1).map((li) => ({
  html: li, cls: li.slice(0, li.indexOf('"')).split(' '), key: li.match(/data-step="([^"]*)"/)![1], current: li.slice(0, li.indexOf('>')).includes('aria-current="step"'),
}));

describe('运行流程', () => {
  it('属性：大数字拆成三种样式后一个字符都不丢，前导部分只有零，主体从正在变的那一位开始', () => {
    const r = rng(7);
    const texts = ['—', '00:00', '00:00.0', '0/40', '40/40', '128', '−00:05.2', '1:00:00.0', ...Array.from({ length: 400 }, () => fmtDuration((r() < 0.2 ? -1 : 1) * r() ** 4 * 9e7, r() < 0.5))];
    for (const text of texts) {
      const [, lead = '', main, rest = ''] = renderToStaticMarkup(createElement(BigNum, { label: '标', text })).match(/<\/small>(?:<i>(.*?)<\/i>)?([^<]*)(?:<em>(.*?)<\/em>)?<\/div>$/)!;
      expect(lead + main + rest, text).toBe(text);
      expect(lead, text).toMatch(/^[0:]*$/);
      expect(main, text).not.toBe('');
      // 时长的主体不能还带着可以退后的零；整个为零时留最后一位。
      if (/^[\d:.]+$/.test(text)) expect(main, text).toMatch(/^([1-9]|0$)/);
    }
  });

  it('属性：走完的步骤保留结果，只有当前一步展开，停机时报告只出现在停下的那一步', () => {
    for (let seed = 1; seed <= 300; seed++) {
      const r = rng(seed);
      const steps = FLOWS[Math.floor(r() * FLOWS.length)];
      const cur = Math.floor(r() * steps.length);
      const phase = steps[cur].phases[Math.floor(r() * steps[cur].phases.length)];
      const skipBefore = r() < 0.5 ? Math.floor(r() * (cur + 1)) : undefined;
      const stopped = r() < 0.3;
      const pending = steps.filter(() => r() < 0.2).map((s) => s.key);
      const progress = r() < 0.5 ? r() : r() < 0.5 ? 0 : undefined;
      const results = Object.fromEntries(steps.filter(() => r() < 0.7).map((s) => [s.key, `结果-${s.key}`]));
      const list = stepsOf(renderToStaticMarkup(createElement(RunFlow, { steps, phase, stopped, skipBefore, pending, progress, results, active: '展开内容', report: '停机报告' })));
      const ctx = `seed ${seed}`;
      expect(list.map((n) => n.key), ctx).toEqual(steps.map((s) => s.key));
      list.forEach((n, i) => {
        const at = `${ctx} ${n.key}`;
        const expected = i === cur ? (stopped ? 'stop' : 'cur') : skipBefore !== undefined && i < skipBefore ? 'skip' : i < cur && !pending.includes(n.key) ? 'done' : 'todo';
        expect(n.cls[0], at).toBe(expected);
        expect(n.current, at).toBe(i === cur);
        expect(n.html.includes('展开内容'), at).toBe(i === cur && !stopped);
        expect(n.html.includes('停机报告'), at).toBe(i === cur && stopped);
        expect(n.html.includes(`结果-${n.key}`), at).toBe(n.key in results);
        // 点亮的一段只出现在进行中的那一步，进度为 0 时不画。
        expect(n.html.includes('step-fill'), at).toBe(i === cur && !stopped && !!progress);
      });
    }
  });

  it('属性：每个阶段都能落到流程的某一步，后端记下的经过不会因为换步或阶段不在流程里而丢失', () => {
    const phases: Phase[] = ['seedScript', 'capture', 'search', 'advance', 'transition', 'correction', 'reseed', 'waitTrigger', 'shiny', 'ocr', 'reverse', 'escape', 'starterDialog', 'naming', 'idle', 'stopping'];
    for (let seed = 1; seed <= 200; seed++) {
      const r = rng(seed);
      const steps = FLOWS[Math.floor(r() * FLOWS.length)];
      const pick = () => phases[Math.floor(r() * phases.length)];
      const phase = pick();
      const notes = Array.from({ length: Math.floor(r() * 9) }, (_, i): TimelineItem => ({ id: i, runId: 'r', round: 1, ts: i, phase: pick(), text: `经过${i}。`, kind: 'info' }));
      const html = renderToStaticMarkup(createElement(RunFlow, { steps, phase, notes }));
      const listed = notes.filter((n) => html.includes(n.text)).length;
      const folded = [...html.matchAll(/更早的 (\d+) 条/g)].reduce((sum, m) => sum + Number(m[1]), 0);
      expect(listed + folded, `seed ${seed}`).toBe(notes.length);
      // 每一步留下的总是最新的几条。
      for (const li of stepsOf(html)) {
        const own = notes.filter((n) => { const i = steps.findIndex((s) => s.phases.includes(n.phase)); return steps[i < 0 ? Math.max(0, steps.findIndex((s) => s.phases.includes(phase))) : i].key === li.key; });
        if (own.length) expect(li.html, `seed ${seed} ${li.key}`).toContain(own.at(-1)!.text);
      }
    }
  });

  it('属性：走完的步骤写出其中各阶段用时之和，不足一秒或还没走完的不写', () => {
    for (let seed = 1; seed <= 200; seed++) {
      const r = rng(seed);
      const steps = FLOWS[Math.floor(r() * FLOWS.length)];
      const cur = Math.floor(r() * steps.length);
      const times = Object.fromEntries(steps.flatMap((s) => s.phases).filter(() => r() < 0.6).map((p) => [p, Math.floor(r() * 70_000)]));
      stepsOf(renderToStaticMarkup(createElement(RunFlow, { steps, phase: steps[cur].phases[0], times }))).forEach((li, i) => {
        const sum = steps[i].phases.reduce((n, p) => n + (times[p] ?? 0), 0);
        expect(li.html.match(/class="step-t[^>]*>([^<]*)</)?.[1], `seed ${seed} ${li.key}`).toBe(i < cur && sum >= 1000 ? fmtElapsed(sum) : undefined);
      });
    }
  });

  it('属性：用时条始终在范围内，超过上次用时后越过标记但不画满', () => {
    expect(phasePace(5000)).toEqual({ fill: 0 });
    for (let seed = 1; seed <= 400; seed++) {
      const r = rng(seed);
      const last = 1000 + r() * 200_000, elapsed = (r() * 3 - 0.1) * last;
      const { fill, mark } = phasePace(elapsed, last);
      expect(fill >= 0 && fill < 1 && mark! > 0 && mark! < 1, `seed ${seed}`).toBe(true);
      expect(fill > mark!, `seed ${seed}`).toBe(elapsed > last);
    }
  });

  it('准备阶段就停机时没有对应的步骤，报告仍然显示且只显示一次', () => {
    for (const steps of FLOWS) for (const phase of ['idle', 'stopping'] as Phase[]) {
      const html = renderToStaticMarkup(createElement(RunFlow, { steps, phase, stopped: true, report: '停机报告' }));
      expect(html.split('停机报告')).toHaveLength(2);
      expect(stepsOf(html).every((n) => n.cls[0] === 'todo')).toBe(true);
    }
  });

  it('属性：每种结果都能标出结束在哪一步；只能由留下的数据推断时不当成确定结论', () => {
    const key = (steps: typeof HUNT_FLOW, r: Partial<RoundSummary>) => { const e = endStep(r as RoundSummary, steps); return [steps[e.index]?.key, e.exact]; };
    for (const steps of FLOWS) for (const outcome of Object.keys(OUTCOME) as RoundSummary['outcome'][]) {
      for (const seed0 of [undefined, 'A']) for (const lockedAdv of [undefined, 0, 900]) for (const candidateCount of [0, 3]) for (const actualDelay of [undefined, 0, 81]) {
        const end = endStep({ outcome, seed0, lockedAdv, actualDelay, candidateCount }, steps);
        expect(steps[end.index], `${outcome} ${steps.length}`).toBeDefined();
        const reverse = steps.findIndex((s) => s.key === 'reverse');
        if (actualDelay !== undefined && reverse >= 0) expect(end).toEqual({ index: reverse, exact: true });
      }
    }
    for (const outcome of ['scriptError', 'deviceLost', 'userStopped', 'stopped', 'missed'] as const) {
      expect(key(HUNT_FLOW, { outcome })).toEqual(['seed', false]);
      expect(key(HUNT_FLOW, { outcome, seed0: 'A' })).toEqual(['seed', false]);
      expect(key(HUNT_FLOW, { outcome, seed0: 'A', lockedAdv: 0 })).toEqual(['search', false]);
      expect(key(HUNT_FLOW, { outcome, seed0: 'A', candidateCount: 2 })).toEqual(['search', false]);
    }
    // 判过闪之后可能还跑了反查却没算出 delay，不能说成停在判闪；没有反查的流程里就是最后一步。
    for (const outcome of ['notShiny', 'unknown'] as const) expect(key(HUNT_FLOW, { outcome })).toEqual(['ocr', false]);
    expect(key(HUNT_FLOW, { outcome: 'shiny' })).toEqual(['ocr', true]);
    expect(key(HUNT_FLOW, { outcome: 'noCandidate', seed0: 'A' })).toEqual(['search', true]);
    expect(key(HUNT_FLOW.filter((s) => s.key !== 'ocr'), { outcome: 'notShiny' })).toEqual(['shiny', false]);
    expect(key(TID_FLOW, { outcome: 'named' })).toEqual(['naming', true]);
  });

  it('眨眼阶段按已计眨眼、等待触发按已推进帧给出进度，其余阶段没有进度', () => {
    expect(phaseProgress({ phase: 'capture', capture: { done: 17, total: 40 } } as any)).toBeCloseTo(17 / 40);
    expect(phaseProgress({ phase: 'correction', capture: { done: 0, total: 7 } } as any)).toBe(0);
    expect(phaseProgress({ phase: 'waitTrigger', progress: { waitStartAdv: 100, currentAdv: 150, triggerAdv: 200 } } as any)).toBe(0.5);
    expect(phaseProgress({ phase: 'waitTrigger', progress: { waitStartAdv: 200, currentAdv: 200, triggerAdv: 200 } } as any)).toBe(1);
    expect(phaseProgress({ phase: 'search' } as any)).toBeUndefined();
    expect(phaseProgress({ phase: 'capture' } as any)).toBeUndefined();
  });
});

describe('精灵图标裁边与整数倍放大', () => {
  it('不透明区域的外接矩形；全透明时为空', () => {
    const w = 5, h = 4;
    const data = new Uint8ClampedArray(w * h * 4);
    expect(alphaBounds(data, w, h)).toBeNull();
    data[(1 * w + 2) * 4 + 3] = 255;
    data[(3 * w + 4) * 4 + 3] = 1;
    expect(alphaBounds(data, w, h)).toEqual({ x: 2, y: 1, w: 3, h: 3 });
  });

  it('属性：放得下时整数倍放大且不越出留白，居中误差不超过 1 像素；放不下时等比缩小进框', () => {
    for (let seed = 1; seed <= 500; seed++) {
      const r = rng(seed);
      const art = { w: 1 + Math.floor(r() * 68), h: 1 + Math.floor(r() * 56) };
      const boxW = 1 + Math.floor(r() * 200), boxH = 1 + Math.floor(r() * 200);
      const fill = 0.5 + r() * 0.5;
      const fit = fitPixelArt(art, boxW, boxH, fill);
      const ctx = `seed ${seed} ${JSON.stringify({ art, boxW, boxH, fill })}`;
      const maxW = Math.max(1, Math.floor(boxW * fill)), maxH = Math.max(1, Math.floor(boxH * fill));
      if (art.w <= maxW && art.h <= maxH) {
        expect(Number.isInteger(fit.scale) && fit.scale >= 1, ctx).toBe(true);
        expect(fit.dw, ctx).toBe(art.w * fit.scale);
        expect(fit.dh, ctx).toBe(art.h * fit.scale);
        expect(fit.dw <= maxW && fit.dh <= maxH, ctx).toBe(true);
        // 再大一倍就放不下：取的是最大整数倍。
        expect(art.w * (fit.scale + 1) > maxW || art.h * (fit.scale + 1) > maxH, ctx).toBe(true);
      } else {
        expect(fit.scale, ctx).toBeLessThan(1);
        expect(fit.dw <= maxW + 1 && fit.dh <= maxH + 1, ctx).toBe(true);
      }
      expect(Math.abs(fit.dx - (boxW - fit.dw - fit.dx)), ctx).toBeLessThanOrEqual(1);
      expect(Math.abs(fit.dy - (boxH - fit.dh - fit.dy)), ctx).toBeLessThanOrEqual(1);
    }
  });

  it('64px 格子里的典型精灵（29×22）在 1 倍和 1.5 倍屏都放大为整数倍并居中', () => {
    expect(fitPixelArt({ w: 29, h: 22 }, 64, 64, 0.92)).toEqual({ scale: 2, dw: 58, dh: 44, dx: 3, dy: 10 });
    expect(fitPixelArt({ w: 29, h: 22 }, 96, 96, 0.92)).toEqual({ scale: 3, dw: 87, dh: 66, dx: 4, dy: 15 });
  });
});
