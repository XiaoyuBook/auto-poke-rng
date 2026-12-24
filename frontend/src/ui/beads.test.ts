import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BackendEvent, Phase, StopReport } from '../contract/types';
import { connectBackend, getState, setState, type TaskView } from '../store';
import { BELT, LANE_COLS, LANE_FIT, LANE_ROWS, beadSeg, beadState, beltFrom, finishedRounds, laneCol, layLane, nextOnBelt, type BeadSeg, type BeadState, type Box } from './bead-model';
import { BEADS, BeadScene } from './bead-scene';

// 可重放的伪随机数（mulberry32）。失败时按断言里打印的种子重放。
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
const pick = <T,>(r: () => number, list: readonly T[]) => list[Math.floor(r() * list.length)];

const PHASES: Phase[] = ['idle', 'seedScript', 'capture', 'reseed', 'search', 'advance', 'correction', 'waitTrigger', 'starterDialog', 'shiny', 'ocr', 'reverse', 'escape'];
const progress = (left: number) => ({
  runId: 'r', round: 1, at: 1_000, receivedAt: 1_000, currentAdv: 700, baseAdv: 0, targetAdv: 760, triggerAdv: 700, waitStartAdv: 600, etaMs: 0, targetEtaMs: left,
}) as unknown as TaskView['progress'];
const task = (over: Partial<TaskView>) => ({ status: 'running', phase: 'idle', ...over }) as TaskView;

describe('阶段对应到哪一场', () => {
  it('属性：任何阶段在有无眨眼和帧数时都有对应的一场，不会自己走到过场', () => {
    for (const phase of PHASES) for (const p of [undefined, progress(30_000), progress(0)]) for (const capture of [undefined, { mode: 'seed', done: 3, total: 40 }]) {
      const seg = beadSeg(task({ phase, progress: p, capture: capture as TaskView['capture'] }), false, 1_000);
      expect(['seed', 'capture', 'search', 'advance', 'wait', 'shiny', 'ocr', 'reverse'], phase).toContain(seg);
      // 没有帧数就不能摆倒数的珠子，否则会画出不存在的帧。
      if (!p) expect(['wait', 'shiny'], phase).not.toContain(seg);
      if (!capture) expect(seg, phase).not.toBe('capture');
    }
  });
  it('判闪先于目标开始时先走完剩余的帧', () => {
    expect(beadSeg(task({ phase: 'ocr', progress: progress(30_000) }), false, 1_000)).toBe('shiny');
    expect(beadSeg(task({ phase: 'ocr', progress: progress(30_000) }), false, 32_000)).toBe('ocr');
  });
  it('停机只按报告代码区分，出闪优先于好坏配色', () => {
    const stop = (code: string, bad: boolean) => beadSeg(task({ status: 'stopped', phase: 'ocr', report: { code } as StopReport }), bad);
    for (const bad of [true, false]) {
      expect(stop('shinyFound', bad)).toBe('stopShiny');
      expect(stop('starterShiny', bad)).toBe('stopShiny');
      expect(stop('reverseGuard', bad)).toBe('stopGuard');
      expect(stop('scriptError', bad)).toBe(bad ? 'stopError' : 'stopOther');
    }
  });
  it('正在跑的这一轮不算进已跑完的轮次，旧的在前', () => {
    const round = (n: number) => ({ round: n }) as TaskView['history'][number];
    expect(finishedRounds({ history: [round(3), round(2), round(1)], summary: round(3) }).map((r) => r.round)).toEqual([1, 2]);
  });
});

describe('等待时的珠子', () => {
  it('属性：上排连续、都在触发帧以内，走过的才会补到队尾', () => {
    for (let seed = 1; seed <= 300; seed += 1) {
      const r = rng(seed), ctx = `seed ${seed}`, trigger = 20 + Math.floor(r() * 5_000);
      let cur = Math.max(0, trigger - Math.floor(r() * 400)), belt = Array.from({ length: BELT }, (_, i) => beltFrom(cur, trigger) + i);
      while (true) {
        const before = belt, now = cur;
        belt = belt.map((adv) => nextOnBelt(adv, now, trigger));
        const from = beltFrom(cur, trigger);
        expect([...belt].sort((a, b) => a - b), `${ctx} cur ${cur}`).toEqual(Array.from({ length: BELT }, (_, i) => from + i));
        belt.forEach((adv, i) => { if (before[i] > now) expect(adv, ctx).toBe(before[i]); });
        if (cur >= trigger) break;
        cur = Math.min(trigger, cur + 1 + Math.floor(r() * r() * 40));
      }
    }
  });
  it('属性：下排一颗一帧，珠子大小不随总帧数变，不越出给定区域、不压到精灵', () => {
    for (let seed = 1; seed <= 500; seed += 1) {
      const r = rng(seed), b: Box = { x: 18, y: 200, w: 300 + r() * 700, h: 110 + r() * 400 }, small = b.h < 190, frames = Math.floor(r() * r() * 3_000), L = layLane(b, frames, small), ctx = `seed ${seed}`;
      expect(L.n, ctx).toBe(Math.max(1, frames));
      expect(L.cols, ctx).toBe(Math.ceil(L.n / LANE_ROWS));
      expect(L.p, ctx).toBeGreaterThan(0);
      expect(L.p, ctx).toBe(layLane(b, 1, small).p);
      expect(b.x + L.p * LANE_COLS, ctx).toBeLessThanOrEqual(L.tx - L.tr + 0.01);
      expect(L.y0 + L.p * LANE_ROWS, ctx).toBeLessThanOrEqual(b.y + b.h + 0.01);
      expect(L.tx + L.tr, ctx).toBeLessThanOrEqual(b.x + b.w + 0.01);
    }
  });
  it('属性：下排只往前卷，正要走的那一帧始终看得见，剩下的放得下就停住', () => {
    for (let seed = 1; seed <= 300; seed += 1) {
      const r = rng(seed), n = 1 + Math.floor(r() * r() * 3_000), cols = Math.ceil(n / LANE_ROWS), ctx = `seed ${seed} 共 ${n} 帧`;
      let last = 0;
      for (let gone = 0; gone < n; gone += 1) {
        const from = laneCol(gone, cols), col = Math.floor(gone / LANE_ROWS);
        expect(from, `${ctx} 走过 ${gone}`).toBeGreaterThanOrEqual(last);
        expect(col >= from && col < from + LANE_COLS, `${ctx} 走过 ${gone}`).toBe(true);
        if (cols - col <= LANE_COLS) expect(from, `${ctx} 走过 ${gone}`).toBe(Math.max(0, cols - LANE_COLS));
        last = from;
      }
    }
  });
});

// 用假画布驱动真实的舞台代码：时间由测试推进，不依赖浏览器的动画帧。
describe('舞台', () => {
  let frames: FrameRequestCallback[] = [];
  let clock = 0;
  beforeEach(() => {
    frames = [];
    clock = 0;
    vi.stubGlobal('requestAnimationFrame', (fn: FrameRequestCallback) => frames.push(fn));
    vi.stubGlobal('cancelAnimationFrame', () => { frames = []; });
    vi.spyOn(performance, 'now').mockImplementation(() => clock);
  });
  afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); });

  const base: BeadState = { seg: 'seed', round: 1, done: 0, total: 0, seed: '', found: 0, locked: false, cur: 0, trigger: 0, target: 0, flash: 0, delay: 0, need: 5, rounds: [] };
  const SEED = '52894F4C57C832DDFB09215F46310E06';
  function rig(size = { w: 436, h: 660 }) {
    let paints = 0;
    const box = { ...size }, inks: boolean[] = [], negative: string[] = [], texts: string[] = [];
    // 真实画布收到负半径会抛错并让整块画面停住。
    const check = (name: string, ...v: number[]) => { if (v.some((x) => !Number.isFinite(x)) || (name !== 'at' && v.some((x) => x < 0))) negative.push(`${name} ${v}`); };
    const g = new Proxy({} as Record<string, unknown>, { get: (o, k: string) => o[k] ?? (k === 'fillRect' ? () => { texts.length = 0; paints += 1; } : k === 'fillText' ? (text: string) => { texts.push(text); } : k === 'arc' ? (x: number, y: number, r: number) => { check('at', x, y); check('arc', r); } : k === 'ellipse' ? (x: number, y: number, a: number, b: number) => { check('at', x, y); check('ellipse', a, b); } : () => {}) });
    const scene = new BeadScene({ width: 0, height: 0, getContext: () => g } as unknown as HTMLCanvasElement, {
      stage: () => ({ x: 160, y: 40, w: box.w, h: box.h }), field: () => ({ x: 18, y: box.h * 0.4, w: box.w - 36, h: box.h * 0.42 }),
      dock: () => ({ x: 10, y: 12, w: 108, h: 108 }), slot: (round) => ({ x: 18 + round * 76, y: box.h - 60, w: 31, h: 31 }), away: () => {}, ink: (dark) => { inks.push(dark); },
    });
    /** 按真实路径跑动画帧，返回实际画了多少帧。 */
    const run = (ms: number, step = 16) => {
      let drawn = 0;
      for (const end = clock + ms; clock < end;) {
        clock += step;
        const due = frames;
        frames = [];
        due.forEach((fn) => { drawn += 1; fn(clock); });
      }
      return drawn;
    };
    scene.resize(1000, 720, 1);
    return { scene, box, inks, negative, texts, run, painted: () => paints, send: (s: Partial<BeadState>, scale = 1) => scene.update({ ...base, ...s }, scale) };
  }
  const sane = (scene: BeadScene, ctx: string) => {
    const bad = scene.beads.find((p) => ![p.x, p.y, p.r, p.alpha, p.squash, ...p.color].every(Number.isFinite) || p.r < 0);
    expect(bad, ctx).toBeUndefined();
    expect([scene.target.x, scene.target.y, scene.target.r].every(Number.isFinite), ctx).toBe(true);
  };

  const SEGS: BeadSeg[] = ['seed', 'capture', 'search', 'advance', 'wait', 'shiny', 'ocr', 'reverse', 'stopShiny', 'stopGuard', 'stopError', 'stopOther'];
  it('属性：任意顺序的阶段、尺寸和动效倍率下，画面数值有效，并在 4 秒内追上后端', () => {
    for (let seed = 1; seed <= 24; seed += 1) {
      const r = rng(seed), ctx = `seed ${seed}`, t = rig({ w: 380 + r() * 900, h: 400 + r() * 700 }), scale = pick(r, [0, 1, 1, 2]);
      let round = 1;
      for (let i = 0; i < 9; i += 1) {
        const seg = pick(r, SEGS), cur = Math.floor(r() * 200), locked = r() < 0.6, target = r() < 0.8 ? 340 : 0;
        if (r() < 0.25) round += 1;
        t.send({ seg, round, done: Math.floor(r() * 41), total: pick(r, [0, 7, 40, 900]), seed: r() < 0.5 ? SEED : '', found: Math.floor(r() * 90), locked, cur, trigger: 200, target, flash: Math.floor(r() * 90), delay: Math.floor(r() * 140), need: r() * 12, diff: r() < 0.3 ? Math.floor(r() * 40) - 20 : undefined, rounds: Array.from({ length: round - 1 }, (_, k) => ({ round: k + 1 })) }, scale);
        if (r() < 0.2) { t.box.w = 380 + r() * 900; t.scene.resize(1000, 720, 1); }
        t.run(r() * 1_500, pick(r, [8, 16, 40, 200]));
        sane(t.scene, `${ctx} #${i} ${seg}`);
        if (i < 8) continue;
        // 锁定目标前搜索停在原地是后端的状态，其余都要跟上。
        t.run(4_000 * (scale || 1));
        expect(t.scene.seg, `${ctx} 末尾`).toBe(seg);
      }
      expect(t.negative, ctx).toEqual([]);
      t.scene.destroy();
    }
  });

  it('属性：停机后画面静止就停画，挂在后台不占用；重复的数据不会把它叫醒', () => {
    for (const seg of ['stopShiny', 'stopGuard', 'stopError', 'stopOther'] as const) for (const from of ['seed', 'wait', 'ocr'] as const) {
      const t = rig(), s = { round: 1, cur: 150, trigger: 200, target: 340, delay: 100, flash: 36, locked: true };
      t.send({ ...s, seg: from });
      t.run(900);
      t.send({ ...s, seg });
      t.run(8_000);
      expect(t.run(1_000), `${from} → ${seg}`).toBe(0);
      t.send({ ...s, seg });
      expect(t.run(500), `${from} → ${seg} 重复数据`).toBe(0);
    }
  });

  it('等待和捕获的数据不变时停画，来了新的一帧再动', () => {
    const t = rig(), s = { seg: 'wait' as const, cur: 150, trigger: 200, target: 340, delay: 100, flash: 36, locked: true };
    t.send(s);
    t.run(4_000);
    expect(t.run(1_000)).toBe(0);
    t.send({ ...s, cur: 151 });
    expect(t.run(1_000)).toBeGreaterThan(5);
  });

  it('属性：停机版面变化时出闪动画照样播完，之后再改窗口大小不重放', () => {
    for (const at of [0, 40, 120, 250, 270, 600]) {
      const t = rig();
      t.send({ seg: 'ocr', round: 1, target: 340, locked: true });
      t.run(1_000);
      t.send({ seg: 'stopShiny', round: 1, target: 340, locked: true });
      let peak = 0;
      const watch = (ms: number) => { for (let i = 0; i < ms; i += 16) { t.run(16); peak = Math.max(peak, t.scene.beads.filter((p) => p.free === 'fall' && p.vy < -50).length); } };
      watch(at);
      // 报告出现会改变珠子活动区的大小，触发重摆。
      t.box.h += 90;
      t.scene.resize(1000, 720, 1);
      watch(1_300);
      expect(peak, `停机后 ${at} ms 重摆`).toBeGreaterThan(20);
      expect(t.inks.at(-1), `停机后 ${at} ms 重摆`).toBe(true);
      t.run(7_000);
      const still = t.scene.beads.map((p) => p.x);
      t.box.w += 40;
      t.scene.resize(1000, 720, 1);
      t.run(300);
      expect(t.scene.beads.map((p) => p.x)).toEqual(still);
    }
  });

  it('出错停机时珠子只掉一次，改窗口大小不会重新弹起', () => {
    const t = rig(), s = { round: 1, done: 20, total: 40 };
    t.send({ ...s, seg: 'capture' });
    t.run(1_000);
    t.send({ ...s, seg: 'stopError' });
    t.run(3_000);
    t.box.w += 40;
    t.scene.resize(1000, 720, 1);
    t.run(16);
    expect(t.scene.beads.filter((p) => p.free === 'fall' && p.vy < -30).length).toBeLessThan(10);
  });

  it('属性：每秒只画几帧时过场仍按真实时间走完，不落后于后端', () => {
    for (const step of [16, 60, 150, 400]) {
      const t = rig();
      t.send({ seg: 'reverse', round: 1, target: 340, locked: true });
      t.run(1_000, step);
      t.send({ seg: 'seed', round: 2, rounds: [{ round: 1 }] });
      t.run(2_400, step);
      expect(t.scene.seg, `每帧 ${step} ms`).toBe('seed');
      sane(t.scene, `每帧 ${step} ms`);
    }
  });

  it('属性：中途打开页面时珠子就在原位，不从角落飞进来', () => {
    for (const seg of ['capture', 'search', 'wait', 'shiny', 'reverse'] as const) {
      const t = rig();
      t.send({ seg, done: 12, total: 40, cur: 150, trigger: 200, target: 340, delay: 100, flash: 36, locked: true });
      for (const p of t.scene.beads) if (p.toAlpha > 0) expect(Math.hypot(p.x - p.tx, p.y - p.ty), seg).toBeLessThan(1);
    }
  });

  it('属性：窗口看不见时一帧不画、数据来了也不醒，回来时直接是后端现在的那一场', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), t = rig(), ctx = `seed ${seed}`;
      const some = (round: number, seg: BeadSeg): Partial<BeadState> => ({ seg, round, done: Math.floor(r() * 41), total: 40, seed: SEED, found: 9, locked: seg !== 'capture', cur: 150 + Math.floor(r() * 180), trigger: 200, target: 340, delay: 100, flash: 36, rounds: Array.from({ length: round - 1 }, (_, k) => ({ round: k + 1 })) });
      let round = 1;
      t.send(some(round, pick(r, SEGS)));
      t.run(r() * 1_500);
      t.scene.pace('hidden');
      let seg: BeadSeg = 'seed';
      for (let i = 0; i < 4; i += 1) {
        if (r() < 0.5) round += 1;
        seg = pick(r, SEGS);
        t.send(some(round, seg));
        expect(t.run(1_000), ctx).toBe(0);
      }
      t.scene.pace(pick(r, ['front', 'back'] as const));
      // 不经过「变成 Seed」「收进前几轮」这类过场，第一帧就是现在的样子。
      expect(t.scene.seg, ctx).toBe(seg);
      t.run(60);
      expect(t.scene.seg, ctx).toBe(seg);
      sane(t.scene, ctx);
      expect(t.negative, ctx).toEqual([]);
    }
  });

  it('属性：焦点在别的窗口时每秒约 30 帧，动画走的时间不变', () => {
    for (const hz of [60, 120, 144]) {
      const draws = (screen: 'front' | 'back') => {
        const t = rig();
        t.send({ seg: 'reverse', round: 1, target: 340, locked: true });
        t.scene.pace(screen);
        t.run(1_000, 1000 / hz);
        t.send({ seg: 'seed', round: 2, rounds: [{ round: 1 }] });
        const from = t.painted();
        t.run(2_400, 1000 / hz);
        expect(t.scene.seg, `${hz} Hz ${screen}`).toBe('seed');
        return (t.painted() - from) / 2.4;
      };
      expect(draws('front')).toBeGreaterThan(hz * 0.95);
      const slow = draws('back');
      expect(slow, `${hz} Hz`).toBeGreaterThan(25);
      expect(slow, `${hz} Hz`).toBeLessThan(33.5);
    }
  });

  it('动画帧的时间戳早于唤醒时刻时不倒着走', () => {
    const t = rig();
    t.run(16);
    clock = 1_000;
    t.send({ seg: 'wait', cur: 10, trigger: 30, target: 60 });
    const due = frames;
    frames = [];
    const before = JSON.stringify([t.scene.beads, t.scene.target]);
    due.forEach((fn) => fn(clock - 400));
    expect(JSON.stringify([t.scene.beads, t.scene.target])).toBe(before);
    expect(t.negative).toEqual([]);
    sane(t.scene, '时间戳倒退');
  });

  const SKY = '77,200,255', MINT = '79,224,171', CORAL = '255,123,90';
  const toned = (scene: BeadScene, ...colors: string[]) => scene.beads.filter((p) => p.toAlpha > 0 && colors.includes(p.toColor.join()));

  it('属性：点亮的颗数始终等于已数到的眨眼，重试从 0 重来、换总数时也一样', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), t = rig(), scale = pick(r, [0, 1]);
      let total = 7, done = 0;
      for (let i = 0; i < 12; i += 1) {
        // 原始反例：校正数满 7 次没匹配上，后端不换阶段，直接从 0/7 重新数。
        if (seed === 1) done = [0, 7, 0, 3][i % 4];
        else if (r() < 0.25) { total = pick(r, [7, 20, 40]); done = 0; } else done = Math.floor(r() * (total + 1));
        t.send({ seg: 'capture', done, total }, scale);
        t.run(r() < 0.3 ? 16 : 900);
        t.run(32);
        expect(toned(t.scene, SKY), `seed ${seed} #${i} ${done}/${total}`).toHaveLength(done);
        expect(t.scene.beads.filter((p) => p.toAlpha > 0), `seed ${seed} #${i} ${done}/${total}`).toHaveLength(total);
      }
    }
  });

  it('属性：等待和撞闪时画面写的帧号跟着后端走，换了目标也不留旧的', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), t = rig(), delay = Math.floor(r() * 150), flash = Math.floor(r() * 60);
      let target = 336;
      for (let i = 0; i < 5; i += 1) {
        // 错过触发帧后顺延到下一个目标：阶段还是等待，只有帧数变了。
        if (i) target += 1 + Math.floor(r() * 900);
        const trigger = target - delay - flash, cur = Math.max(0, trigger - Math.floor(r() * 60)), ctx = `seed ${seed} #${i}`;
        t.send({ seg: 'wait', cur, trigger, target, delay, flash, locked: true });
        t.run(2_500);
        expect(t.texts.filter((x) => x.startsWith('目标')), ctx).toEqual([`目标 ${target}`]);
        expect(t.scene.beads.slice(0, BELT).filter((p) => p.r > 6).map((p) => Number(p.label)).sort((a, b) => a - b), ctx).toEqual(Array.from({ length: Math.min(BELT, trigger - cur) }, (_, k) => cur + 1 + k));
        expect(toned(t.scene, MINT, CORAL), ctx).toHaveLength(Math.min(LANE_FIT, Math.max(1, delay + flash)));
      }
    }
  });

  it('属性：撞闪时画面上的珠子就是还没走的帧（放不下时是卷到的那一屏），改窗口大小或中途打开都不把走过的重飞一遍', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), t = rig(), frames = 20 + Math.floor(r() * 300), s = { seg: 'shiny' as const, trigger: 200, target: 200 + frames, delay: frames, locked: true };
      let cur = 200 + Math.floor(r() * frames);
      if (r() < 0.5) { t.send({ ...s, seg: 'wait', cur: 200 }); t.run(1_500); }
      for (let i = 0; i < 5; i += 1) {
        t.send({ ...s, cur });
        t.run(1_800);
        expect(toned(t.scene, MINT), `seed ${seed} #${i}`).toHaveLength(Math.min(frames, (laneCol(cur - 200, Math.ceil(frames / LANE_ROWS)) + LANE_COLS) * LANE_ROWS) - (cur - 200));
        if (r() < 0.6) {
          t.box.w += 30;
          t.scene.resize(1000, 720, 1);
          t.run(32);
          expect(t.scene.beads.filter((p) => p.fly && p.alpha > 0.05), `seed ${seed} #${i} 改尺寸`).toHaveLength(0);
          expect(Math.abs(t.scene.target.vr), `seed ${seed} #${i} 改尺寸`).toBeLessThan(40);
        }
        cur = Math.min(200 + frames, cur + Math.floor(r() * 40));
      }
    }
  });

  it('属性：反查查出偏差后，精灵站到实际命中的那一帧', () => {
    for (const diff of [-20, -4, -3, -1, 0, 1, 2, 3, 4, 18]) {
      const t = rig();
      t.send({ seg: 'reverse', target: 340, locked: true });
      t.run(1_500);
      expect(t.texts).toContain('预计');
      t.send({ seg: 'reverse', target: 340, locked: true, diff });
      t.run(2_000);
      const under = t.scene.beads.slice(0, 7).reduce((a, b) => (Math.abs(b.x - t.scene.target.x) < Math.abs(a.x - t.scene.target.x) ? b : a));
      expect(Number(under.label), `偏差 ${diff}`).toBe(340 + diff);
      expect(t.texts, `偏差 ${diff}`).toContain(diff ? '实际' : '和预计一致');
    }
  });

  it('按真实后端的事件顺序：珠子变成刚测出的 Seed，重新搜索时不拿上一次的结果充数', () => {
    const initial = getState();
    let push: (event: BackendEvent) => void = () => {};
    const close = connectBackend({ request: vi.fn(async () => undefined as never), subscribe(listener) { push = listener; return () => {}; } });
    const t = rig(), key = { runId: 'r', round: 1 }, seen: string[] = [];
    const watch = (ms: number) => { for (let i = 0; i < ms; i += 16) { t.scene.update(beadState(getState().task!, { bad: false, need: 5 }), 1); t.run(16); if (seen.at(-1) !== t.scene.seg) seen.push(t.scene.seg); } };
    const shown = () => t.scene.beads.slice(0, 32).map((p) => p.label).join('');
    const golden = () => toned(t.scene, '255,210,63').length;
    const phase = (name: Phase) => push({ type: 'phase', ...key, phase: name, label: name });
    const measure = (name: Phase, seed0: string, seed1: string) => {
      phase(name);
      for (let i = 0; i <= 40; i += 1) { push({ type: 'capture.progress', ...key, done: i, total: 40, mode: 'seed' }); watch(32); }
      // 后端算出 Seed 时先发这一条，随后进入搜索；本轮摘要要到搜索结束才写入 Seed。
      push({ type: 'capture.lastSuccessfulSeed', lastSuccessfulSeed: { seed0, seed1, source: 'hunt' } });
    };
    const found = (snapshotId: string, adv: number) => {
      push({ type: 'search.snapshot', snapshot: { ...key, snapshotId, rawCount: 6, status: 'locked', lockedAdv: adv } } as unknown as BackendEvent);
      push({ type: 'target.locked', ...key, candidate: { id: 'a', adv }, researched: false, snapshotId } as unknown as BackendEvent);
    };
    push({ type: 'run.started', runId: 'r', kind: 'hunt', startPoint: 'script', loop: { kind: 'once' }, startedAt: 1 });
    push({ type: 'round.started', summary: { ...key, kind: 'hunt', outcome: 'running', startedAt: 1, frozen: { delay: 50, species: 493, strategy: 'fixed', scriptWaitFrames: 10 }, candidateCount: 0, warnings: [], researchCount: 0 } });
    measure('capture', SEED.slice(0, 16), SEED.slice(16));
    phase('search');
    watch(600);
    expect(shown()).toBe(SEED);
    watch(3_000);
    expect(golden()).toBe(0);
    found('one', 340);
    watch(300);
    expect(golden()).toBeGreaterThan(0);
    phase('correction');
    watch(2_500);
    expect(seen).toEqual(['capture', 'seedout', 'search', 'advance']);
    // 校正不测新的 Seed，数完直接回到搜索。
    push({ type: 'capture.progress', ...key, done: 7, total: 7, mode: 'correction' });
    watch(600);
    phase('search');
    watch(2_500);
    expect(seen.slice(4)).toEqual(['capture', 'search']);
    expect(golden()).toBe(0);
    found('two', 340);
    watch(100);
    expect(golden()).toBeGreaterThan(0);
    // 刚选中又接着搜索：已经亮起的要收回，等新结果。
    phase('search');
    watch(100);
    expect(golden()).toBe(0);
    found('three', 340);
    watch(1_600);
    // 同一轮补救重测：显示的是新测出的 Seed，旧目标也不会提前亮起来。
    const NEXT = 'E4C1A9077B2D53F019A0BC77D3E2F481';
    measure('reseed', NEXT.slice(0, 16), NEXT.slice(16));
    phase('search');
    watch(600);
    expect(shown()).toBe(NEXT);
    watch(3_000);
    expect(golden()).toBe(0);
    close();
    setState(() => initial);
  });

  it('捕获、Seed、搜索、锁定依次看得见，停机不等过场', () => {
    const t = rig(), seen: string[] = [], watch = (ms: number) => { for (let i = 0; i < ms; i += 16) { t.run(16); if (seen.at(-1) !== t.scene.seg) seen.push(t.scene.seg); } };
    t.send({ seg: 'capture', done: 39, total: 40 });
    watch(100);
    t.send({ seg: 'capture', done: 40, total: 40, seed: SEED });
    watch(500);
    // 搜索在一帧之内完成，后端已经在过帧。
    t.send({ seg: 'search', seed: SEED });
    watch(32);
    t.send({ seg: 'advance', seed: SEED, locked: true, found: 13, target: 340 });
    watch(5_000);
    expect(seen).toEqual(['capture', 'seedout', 'search', 'advance']);
    t.send({ seg: 'seed', round: 2, rounds: [{ round: 1 }] });
    watch(100);
    expect(t.scene.seg).toBe('next');
    t.send({ seg: 'stopError', round: 2, rounds: [{ round: 1 }] });
    watch(16);
    expect(t.scene.seg).toBe('stopError');
  });

  it('关闭动效时每一场都直接到位，不留下还在走的动画', () => {
    for (const seg of SEGS) {
      const t = rig(), s = { round: 1, done: 12, total: 40, seed: SEED, cur: 150, trigger: 200, target: 340, delay: 100, flash: 36, locked: true };
      t.send({ ...s, seg }, 0);
      t.run(200);
      expect(t.scene.seg).toBe(seg);
      if (seg !== 'advance') expect(t.run(500), seg).toBe(0);
      if (seg === 'capture') expect(t.scene.beads.filter((p) => p.alpha > 0.5)).toHaveLength(40);
      if (seg === 'wait') expect(t.scene.beads.slice(0, BELT).every((p) => Math.abs(p.x - p.tx) < 0.01)).toBe(true);
      if (seg === 'stopShiny') expect(t.inks.at(-1)).toBe(true);
    }
    expect(BEADS).toBeGreaterThanOrEqual(BELT + LANE_FIT);
  });
});
