import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BackendEvent, Phase, StopReport } from '../contract/types';
import { connectBackend, getState, setState, type TaskView } from '../store';
import { beadSeg, beadState, finishedRounds, type BeadSeg, type BeadState } from './bead-model';
import { BeadScene, MESS } from './bead-scene';
import { Shot } from './shot';
import { churn, plan, REACH, RIM, sampleValues, TAKE } from './stage-art';
import { fmtInt } from '../lib/format';
import type { DelaySample } from '../contract/types';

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

const PHASES: Phase[] = ['idle', 'seedScript', 'capture', 'reseed', 'search', 'advance', 'correction', 'waitTrigger', 'starterDialog', 'shiny', 'naming', 'ocr', 'reverse', 'escape'];
const progress = (left: number) => ({
  runId: 'r', round: 1, at: 1_000, receivedAt: 1_000, currentAdv: 700, baseAdv: 0, targetAdv: 760, triggerAdv: 700, waitStartAdv: 600, etaMs: 0, targetEtaMs: left,
}) as unknown as TaskView['progress'];
const task = (over: Partial<TaskView>) => ({ status: 'running', phase: 'idle', ...over }) as TaskView;

describe('阶段对应到哪一场', () => {
  it('属性：任何阶段在有无眨眼和帧数时都有对应的一场，不会自己走到过场', () => {
    for (const phase of PHASES) for (const p of [undefined, progress(30_000), progress(0)]) for (const capture of [undefined, { mode: 'seed', done: 3, total: 40 }]) {
      const seg = beadSeg(task({ phase, progress: p, capture: capture as TaskView['capture'] }), false, 1_000);
      expect(['seed', 'capture', 'search', 'advance', 'wait', 'shiny', 'naming', 'ocr', 'reverse'], phase).toContain(seg);
      // 没有帧数就不能摆倒数的球，否则会画出不存在的帧。
      if (!p) expect(['wait', 'shiny'], phase).not.toContain(seg);
      if (!capture) expect(seg, phase).not.toBe('capture');
    }
  });
  it('判闪先于目标开始时先走完剩余的帧', () => {
    expect(beadSeg(task({ phase: 'ocr', progress: progress(30_000) }), false, 1_000)).toBe('shiny');
    expect(beadSeg(task({ phase: 'ocr', progress: progress(30_000) }), false, 32_000)).toBe('ocr');
  });
  it('SPEC-24：取名脚本运行期间只表示正在进行，预计时间过了、停机后都不当作命中', () => {
    for (const p of [undefined, progress(30_000), progress(0)]) for (const now of [1_000, 32_000]) expect(beadSeg(task({ kind: 'tid', phase: 'naming', progress: p }), false, now)).toBe('naming');
    for (const code of ['tidNamed', 'noCandidate', 'roundDone']) expect(beadSeg(task({ kind: 'tid', status: 'stopped', phase: 'naming', report: { code } as StopReport }), false)).toBe('stopOther');
  });
  it('SPEC-22：自动 TID 只上报锁定的 Adv 时已算锁定，号码随后查到再补上；重新搜索期间不沿用上一次的', () => {
    const summary = { round: 1, lockedAdv: 340, frozen: {} } as TaskView['summary'], tid = task({ kind: 'tid', round: 1, phase: 'waitTrigger', summary, history: [] });
    expect(beadState(tid, { bad: false, need: 0 })).toMatchObject({ locked: true, number: '', target: 340 });
    expect(beadState(tid, { bad: false, need: 0, number: '000123' })).toMatchObject({ locked: true, number: '000123' });
    expect(beadState({ ...tid, summary: { ...summary, lockedAdv: undefined } as TaskView['summary'] }, { bad: false, need: 0 }).locked).toBe(false);
    const again = { ...tid, phase: 'search', searchFrom: 'one', searchSnapshot: { snapshotId: 'one', rawCount: 6 } } as TaskView;
    expect(beadState(again, { bad: false, need: 0 })).toMatchObject({ locked: false, found: 0 });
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

describe('台子和落点', () => {
  it('属性：每颗球都在自己那一层、早的在左晚的在右，不出台子，歪斜有限', () => {
    for (let seed = 1; seed <= 300; seed += 1) {
      const r = rng(seed), w = 300 + r() * 900, h = 200 + r() * 700, diffs = Array.from({ length: Math.floor(r() * (TAKE + 1)) }, () => Math.floor(r() * 7) - 3), p = plan(w, h, diffs), ctx = `seed ${seed}`;
      expect(p.spots.map((s) => s.d), ctx).toEqual(diffs);
      expect(p.tilt, ctx).toBeLessThanOrEqual(0.36);
      for (let k = 1; k <= REACH; k += 1) expect(p.y[k], ctx).toBeGreaterThan(p.y[k - 1]);
      expect(p.y[REACH] + p.wall[REACH] + p.rx * RIM[REACH] * p.tilt, ctx).toBeLessThanOrEqual(h + 0.01);
      for (const s of p.spots) {
        const dx = s.x - p.cx, k = Math.abs(s.d);
        if (k) expect(Math.sign(dx), ctx).toBe(Math.sign(s.d));
        expect(Math.abs(dx), ctx).toBeLessThanOrEqual(p.rx * RIM[k]);
        expect(s.x - s.r > 0 && s.x + s.r < w && s.r > 0, ctx).toBe(true);
      }
    }
  });
  it('只算没有排除、能确定到一个值、并且在给定时刻之前的样本，最多取最近 24 轮', () => {
    const row = (at: number, over: Partial<DelaySample> = {}) => ({ round: at, observedAt: new Date(at * 1000).toISOString(), candidates: [100 + at], excluded: false, ...over }) as DelaySample;
    expect(sampleValues([row(9), row(8, { excluded: true }), row(7, { candidates: [1, 2] }), row(6, { candidates: [] }), row(5)])).toEqual([109, 105]);
    // 这次跑出来的轮次由舞台自己加，读回来的那份不能再算一遍。
    expect(sampleValues([row(9), row(5), row(4)], 5_000)).toEqual([104]);
    expect(sampleValues(Array.from({ length: 60 }, (_, i) => row(60 - i)))).toHaveLength(TAKE);
  });
  it('属性：翻涌的速度场在边界外总是往里推，球不会跑丢', () => {
    for (let seed = 1; seed <= 400; seed += 1) {
      const r = rng(seed), b = { x: 20, y: 200, w: 100 + r() * 900, h: 80 + r() * 500 }, side = pick(r, [-1, 1]), x = b.x + b.w / 2 + side * b.w * 0.56, [u] = churn(x, b.y + b.h * (0.3 + 0.4 * r()), r() * 60, b, 0);
      expect(Math.sign(u), `seed ${seed}`).toBe(-side);
    }
  });
});

describe('出手的那颗球', () => {
  const box = { x: 18, y: 200, w: 600, h: 320 };
  const fly = (shot: Shot, ms: number) => { for (let i = 0; i < ms; i += 16) shot.step(0.016, false); };
  it('属性：不管闪帧和 delay 多长，走到目标帧时台子正好放到最大，球正好落在目标脚下', () => {
    for (let seed = 1; seed <= 120; seed += 1) {
      const r = rng(seed), flash = Math.floor(r() * 60), delay = Math.floor(r() * 150), trigger = 200, target = trigger + Math.max(1, flash + delay), s = { trigger, target, flash, delay }, shot = new Shot(), ctx = `seed ${seed}`;
      shot.place(box, r() < 0.3);
      shot.aim({ ...s, cur: trigger - 5 }, [], false);
      fly(shot, 1_500);
      const wait = shot.zoom;
      let zoom = wait;
      for (let cur = trigger; cur <= target; cur += 1) {
        shot.set({ ...s, cur });
        fly(shot, 17);
        // 离目标帧越近台子越大，不会忽大忽小。
        expect(shot.zoom, ctx).toBeGreaterThanOrEqual(zoom - 1e-6);
        zoom = shot.zoom;
      }
      fly(shot, 2_000);
      const hero = shot.hero(), foot = hero.y + hero.tall / 2;
      expect(wait, ctx).toBeLessThan(0.7);
      expect(shot.zoom, ctx).toBeCloseTo(1, 3);
      expect(Math.abs(shot.ball.x - hero.x), ctx).toBeLessThan(1);
      expect(Math.abs(shot.ball.y - foot), ctx).toBeLessThan(box.h * 0.12);
      expect(shot.step(0.016, false), `${ctx} 落地后停下`).toBe(false);
    }
  });
  it('SPEC-24：取名期间后端不报剩余帧数，球飞到台子上方后绕着转，一直不落下', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), trigger = 200, delay = Math.floor(r() * 200), shot = new Shot(), s = { trigger, target: trigger + delay, flash: 0, delay, cur: trigger }, ctx = `seed ${seed}`;
      shot.place(box, r() < 0.3);
      // 一半从等待接过来，一半是中途打开页面。
      if (r() < 0.5) { shot.aim({ ...s, cur: trigger - 5 }, [], false); fly(shot, 1_500); }
      shot.launch(s);
      fly(shot, 3_000);
      for (let i = 0; i < 5; i += 1) {
        fly(shot, 700);
        const foot = shot.hero();
        expect(shot.mode, ctx).toBe('hover');
        expect(shot.landed || shot.fell, ctx).toBe(false);
        expect(shot.ball.y, ctx).toBeLessThan(foot.y + foot.tall / 2);
      }
    }
  });
  it('属性：查出早几帧落在左边、晚几帧落在右边，正好就落在中间那一层', () => {
    for (let d = -20; d <= 20; d += 1) {
      const shot = new Shot(), s = { cur: 340, trigger: 200, target: 340, flash: 36, delay: 104 };
      shot.place(box, false);
      shot.hover(s, [0, -1, 1, 0]);
      fly(shot, 700);
      expect(shot.fell).toBe(false);
      shot.land(d);
      fly(shot, 2_000);
      const off = shot.ball.x - (box.x + box.w / 2), rx = plan(Math.min(box.w, (box.h - shot.foot) * 1.9), box.h - shot.foot, []).rx, k = Math.min(3, Math.abs(d));
      expect(shot.fell, `差 ${d}`).toBe(true);
      if (d) expect(Math.sign(off), `差 ${d}`).toBe(Math.sign(d));
      expect(Math.abs(off), `差 ${d}`).toBeLessThanOrEqual(rx * RIM[k]);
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
    vi.stubGlobal('Path2D', class { arc() {} ellipse() {} closePath() {} });
    vi.stubGlobal('document', { createElement: () => ({ getContext: () => new Proxy({}, { get: () => () => {}, set: () => true }) }) });
  });
  afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); });

  const base: BeadState = { seg: 'seed', round: 1, done: 0, total: 0, seed: '', found: 0, locked: false, number: '', cur: 0, trigger: 0, target: 0, flash: 0, delay: 0, need: 5, rounds: [] };
  const SEED = '52894F4C57C832DDFB09215F46310E06';
  function rig(size = { w: 436, h: 660 }) {
    let paints = 0;
    const box = { ...size }, inks: boolean[] = [], negative: string[] = [], texts: string[] = [], placed: { text: string; x: number; w: number }[] = [];
    // 数字约占字号的六成宽，窄空格约两成。
    const wide = (text: string) => [...text].reduce((sum, c) => sum + (c === '\u2009' ? 0.2 : 0.6), 0) * Number(/([\d.]+)px/.exec(String(g.font))![1]);
    // 真实画布收到负半径会抛错并让整块画面停住。
    const check = (name: string, ...v: number[]) => { if (v.some((x) => !Number.isFinite(x)) || (name !== 'at' && v.some((x) => x < 0))) negative.push(`${name} ${v}`); };
    // 一帧要画几千笔，用普通对象，不用 Proxy，整组测试才跑得快。
    const none = () => {}, g: Record<string, unknown> = Object.fromEntries(['beginPath', 'closePath', 'moveTo', 'lineTo', 'rect', 'clip', 'fill', 'stroke', 'save', 'restore', 'translate', 'rotate', 'scale', 'drawImage', 'fillRect'].map((k) => [k, none]));
    Object.assign(g, {
      setTransform: () => { texts.length = 0; placed.length = 0; paints += 1; },
      measureText: (text: string) => ({ width: wide(text) }),
      fillText: (text: string, x: number) => { if (!(Number(g.globalAlpha) < 0.01)) { texts.push(text); placed.push({ text, x, w: wide(text) }); } },
      arc: (x: number, y: number, r: number) => { check('at', x, y); check('arc', r); },
      ellipse: (x: number, y: number, a: number, b: number) => { check('at', x, y); check('ellipse', a, b); },
    });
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
    return { scene, box, inks, negative, texts, placed, run, painted: () => paints, send: (s: Partial<BeadState>, scale = 1) => scene.update({ ...base, ...s }, scale) };
  }
  const sane = (scene: BeadScene, ctx: string) => {
    const bad = scene.beads.find((p) => ![p.x, p.y, p.r, p.alpha, ...p.color].every(Number.isFinite) || p.r < 0);
    expect(bad, ctx).toBeUndefined();
    expect([scene.target.x, scene.target.y, scene.target.r].every(Number.isFinite), ctx).toBe(true);
  };

  const SEGS: BeadSeg[] = ['seed', 'capture', 'search', 'advance', 'wait', 'shiny', 'naming', 'ocr', 'reverse', 'stopShiny', 'stopGuard', 'stopError', 'stopOther'];
  it('属性：任意顺序的阶段、尺寸和动效倍率下，画面数值有效，并在 4 秒内追上后端', () => {
    for (let seed = 1; seed <= 24; seed += 1) {
      const r = rng(seed), ctx = `seed ${seed}`, t = rig({ w: 380 + r() * 900, h: 400 + r() * 700 }), scale = pick(r, [0, 1, 1, 2]);
      let round = 1;
      for (let i = 0; i < 9; i += 1) {
        const seg = pick(r, SEGS), cur = Math.floor(r() * 200), locked = r() < 0.6, target = r() < 0.8 ? 340 : 0;
        if (r() < 0.25) round += 1;
        t.send({ seg, round, done: Math.floor(r() * 41), total: pick(r, [0, 7, 40, 900]), seed: r() < 0.5 ? SEED : '', found: Math.floor(r() * 90), locked, number: r() < 0.3 ? String(Math.floor(r() * 1e6)).padStart(6, '0') : '', cur, trigger: 200, target, flash: Math.floor(r() * 90), delay: Math.floor(r() * 140), need: r() * 12, diff: r() < 0.3 ? Math.floor(r() * 40) - 20 : undefined, rounds: Array.from({ length: round - 1 }, (_, k) => ({ round: k + 1, actual: r() < 0.7 ? Math.floor(r() * 140) : undefined })) }, scale);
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
      // 报告出现会改变球活动区的大小，触发重摆。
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

  it('出错停机时球只掉一次，改窗口大小不会重新弹起', () => {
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

  it('属性：中途打开页面时球就在原位，不从角落飞进来', () => {
    for (const seg of ['capture', 'search', 'wait', 'shiny', 'reverse'] as const) {
      const t = rig();
      t.send({ seg, done: 12, total: 40, cur: 150, trigger: 200, target: 340, delay: 100, flash: 36, locked: true });
      for (const p of t.scene.beads) if (p.toAlpha > 0 && !p.free) expect(Math.hypot(p.x - p.tx, p.y - p.ty), seg).toBeLessThan(1);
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

  const SKY = '77,200,255';
  const toned = (scene: BeadScene, ...colors: string[]) => scene.beads.filter((p) => p.toAlpha > 0 && colors.includes(p.toColor.join()));
  const tidy = (scene: BeadScene) => scene.beads.slice(0, MESS).filter((p) => !p.free);

  it('属性：归位的颗数始终按已测到的次数算，测满才全部排齐，重试从 0 重来、换总数时也一样', () => {
    for (let seed = 1; seed <= 8; seed += 1) {
      const r = rng(seed), t = rig(), scale = pick(r, [0, 1]);
      let total = 7, done = 0;
      for (let i = 0; i < 12; i += 1) {
        // 原始反例：校正数满 7 次没匹配上，后端不换阶段，直接从 0/7 重新数。
        if (seed === 1) done = [0, 7, 0, 3][i % 4];
        else if (r() < 0.25) { total = pick(r, [7, 20, 40]); done = 0; } else done = Math.floor(r() * (total + 1));
        t.send({ seg: 'capture', done, total }, scale);
        t.run(r() < 0.3 ? 16 : 500, 40);
        t.run(32);
        const ctx = `seed ${seed} #${i} ${done}/${total}`;
        expect(tidy(t.scene), ctx).toHaveLength(Math.ceil((done * MESS) / total));
        expect(toned(t.scene, SKY).filter((p) => !p.free), ctx).toHaveLength(tidy(t.scene).length);
      }
    }
  });

  it('属性：翻涌的球不出画布区域，掉帧时也一样', () => {
    for (const seg of ['seed', 'capture'] as const) for (const step of [8, 16, 50, 300]) {
      const t = rig(), f = { x: 18, y: t.box.h * 0.4, w: t.box.w - 36, h: t.box.h * 0.42 };
      t.send({ seg, done: 11, total: 40 });
      for (let i = 0; i < 5; i += 1) {
        t.run(700, step);
        for (const p of t.scene.beads) if (p.free === 'swarm' && p.wait <= 0) expect(p.x >= f.x - 1 && p.x <= f.x + f.w + 1 && p.y >= f.y - 1 && p.y <= f.y + f.h + 1, `${seg} 每帧 ${step} ms`).toBe(true);
      }
    }
  });

  it('属性：等待时写的目标和帧号跟着后端走，换了目标也不留旧的', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), t = rig(), delay = Math.floor(r() * 150), flash = Math.floor(r() * 60);
      let target = 336;
      for (let i = 0; i < 5; i += 1) {
        // 错过触发帧后顺延到下一个目标：阶段还是等待，只有帧数变了。
        if (i) target += 1 + Math.floor(r() * 900);
        const trigger = target - delay - flash, cur = Math.max(0, trigger - Math.floor(r() * 60)), ctx = `seed ${seed} #${i}`;
        t.send({ seg: 'wait', cur, trigger, target, delay, flash, locked: true });
        t.run(2_500);
        expect(t.texts.filter((x) => x.startsWith('目标')), ctx).toEqual([`目标 ${fmtInt(target)}`]);
        // 前面每颗球是一帧，最前面那颗就是现在这一帧。
        const queue = t.texts.filter((x) => /^[\d\u2009]+$/.test(x)).map((x) => Number(x.replace(/\u2009/g, ''))).filter((n) => n >= cur && n < trigger).sort((a, b) => a - b);
        if (trigger > cur) expect(queue[0], ctx).toBe(cur);
        queue.forEach((n, k) => expect(n, ctx).toBe(cur + k));
      }
    }
  });

  it('属性：排队的帧号互不重叠，位数多、窗口小时只留近处的，眼前这一帧总在', () => {
    for (let seed = 1; seed <= 60; seed += 1) {
      // 第一份是实测会叠字的情形：1000×620 的窗口，七位帧号。
      const r = rng(seed), first = seed === 1, t = rig(first ? { w: 460, h: 560 } : { w: 380 + r() * 900, h: 360 + r() * 760 });
      const cur = first ? 1_234_567 : Math.floor(10 ** (r() * 8)), trigger = cur + 1 + Math.floor(r() * 300), ctx = `seed ${seed}`;
      t.send({ seg: 'wait', cur, trigger, target: trigger + 116, delay: 80, flash: 36, locked: true });
      t.run(2_500);
      const row = t.placed.filter((p) => /^[\d\u2009]+$/.test(p.text)).map((p) => ({ ...p, n: Number(p.text.replace(/\u2009/g, '')) })).filter((p) => p.n >= cur && p.n < trigger).sort((a, b) => a.x - b.x);
      expect(row[0].n, ctx).toBe(cur);
      row.slice(1).forEach((p, i) => expect(p.x - row[i].x, `${ctx} ${row[i].text}|${p.text}`).toBeGreaterThanOrEqual((p.w + row[i].w) / 2));
    }
  });

  it('属性：锁定的六位号码逐位写在台子上方，换了号码跟着换；还没查到号码、或停机后没有地方放时收起', () => {
    for (let seed = 1; seed <= 16; seed += 1) {
      const r = rng(seed), t = rig(), s = { trigger: 200, target: 300, delay: 100, locked: true }, ctx = `seed ${seed}`;
      const some = () => String(Math.floor(r() * 1e6)).padStart(6, '0'), shown = () => t.scene.digits.filter((p) => p.toAlpha > 0);
      t.send({ ...s, seg: 'wait', cur: 150 });
      t.run(1_500);
      expect(shown(), ctx).toEqual([]);
      for (const seg of ['wait', 'naming', pick(r, ['wait', 'naming'] as const)] as const) {
        const number = some();
        t.send({ ...s, seg, cur: 150 + Math.floor(r() * 50), number });
        t.run(1_800);
        expect(shown().map((p) => p.label).join(''), ctx).toBe(number);
        for (let i = 1; i < 6; i += 1) expect(t.scene.digits[i].x, `${ctx} 第 ${i} 位`).toBeGreaterThan(t.scene.digits[i - 1].x + t.scene.digits[i].r);
        for (const p of t.scene.digits) expect(p.x - p.r > 0 && p.x + p.r < t.box.w && p.y > 0, ctx).toBe(true);
      }
      t.send({ ...s, seg: pick(r, ['stopOther', 'stopError'] as const), cur: 200, number: some() });
      t.run(2_000);
      expect(shown(), ctx).toEqual([]);
    }
  });

  it('属性：撞闪时写的剩余帧数和后端一致，改窗口大小后也不变', () => {
    for (let seed = 1; seed <= 40; seed += 1) {
      const r = rng(seed), t = rig(), flash = 1 + Math.floor(r() * 40), delay = 20 + Math.floor(r() * 120), trigger = 200, s = { trigger, target: trigger + flash + delay, flash, delay, locked: true };
      let cur = trigger + Math.floor(r() * (flash + delay));
      if (r() < 0.5) { t.send({ ...s, seg: 'wait', cur: trigger }); t.run(1_500); }
      for (let i = 0; i < 5; i += 1) {
        t.send({ ...s, seg: 'shiny', cur });
        if (r() < 0.5) { t.run(200); t.box.w += 30; t.scene.resize(1000, 720, 1); }
        t.run(2_500);
        const ctx = `seed ${seed} #${i}`, gone = cur - trigger, near = t.texts.filter((x) => /^(闪帧|delay)/.test(x)), rest = Math.min(delay, trigger + flash + delay - cur);
        // 快落到台上时这两行收起，写着的一定是对的。
        if (near.length) expect(near, ctx).toEqual([...(gone < flash ? [`闪帧 ${flash}${gone ? `，尚余 ${flash - gone}` : ''}`] : []), `delay ${delay}${rest < delay ? `，尚余 ${rest}` : ''}`]);
        if (gone < flash) expect(near.length, ctx).toBe(2);
        cur = Math.min(trigger + flash + delay, cur + Math.floor(r() * 40));
      }
    }
  });

  it('属性：反查没结果时不写实测值，查出后写明早晚几帧；实测值和换轮同时到也不漏', () => {
    for (const diff of [-20, -4, -3, -1, 0, 1, 2, 3, 4, 18]) for (const late of [false, true]) {
      const t = rig(), s = { target: 340, locked: true, delay: 101 }, says = diff ? `实测 delay ${101 + diff}，${diff < 0 ? '早' : '晚'} ${Math.abs(diff)} 帧` : '实测 delay 101，恰好命中';
      t.send({ ...s, seg: 'reverse' });
      t.run(1_500, 40);
      expect(t.texts.filter((x) => x.startsWith('实测'))).toEqual([]);
      if (late) t.send({ seg: 'seed', round: 2, delay: 0, rounds: [{ round: 1, actual: 101 + diff }] });
      else t.send({ ...s, seg: 'reverse', diff });
      let seen = false;
      for (let i = 0; i < 40; i += 1) { t.run(40, 40); seen ||= t.texts.includes(says); }
      expect(seen, `偏差 ${diff}，${late ? '换轮时' : '反查时'}才到`).toBe(true);
    }
  });

  it('按真实后端的事件顺序：球变成刚测出的 Seed，重新搜索时不拿上一次的结果充数', () => {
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
      if (seg === 'capture') expect(tidy(t.scene).every((p) => Math.hypot(p.x - p.tx, p.y - p.ty) < 0.01)).toBe(true);
      if (seg === 'stopShiny') expect(t.inks.at(-1)).toBe(true);
    }
  });
});
