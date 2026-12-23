import { describe, expect, it } from 'vitest';
import { area, clampPan, fitContain, followRange, rangeAround, rectFromPoints, rectToScreen, resizeRect, toScreen, toSource, zoomAt, hitHandle, intersect } from './geometry';

describe('viewport geometry', () => {
  const SW = 1920;
  const SH = 1080;

  it('fits 16:9 source into a tall viewport with letterbox', () => {
    const v = fitContain(SW, SH, 400, 600);
    expect(v.scale).toBeCloseTo(400 / 1920);
    expect(v.ox).toBeCloseTo(0);
    expect(v.oy).toBeCloseTo((600 - 1080 * v.scale) / 2);
  });

  it('round-trips screen ↔ source at any size', () => {
    for (const [vw, vh] of [
      [854, 480],
      [1150, 900],
      [333, 211],
      [2560, 1440],
    ]) {
      const v = fitContain(SW, SH, vw, vh, 8);
      const s = { x: 884.25, y: 430.75 };
      const back = toSource(v, toScreen(v, s));
      expect(back.x).toBeCloseTo(s.x, 9);
      expect(back.y).toBeCloseTo(s.y, 9);
    }
  });

  it('drag rect includes both end pixels and is integer', () => {
    const r = rectFromPoints({ x: 10.2, y: 20.9 }, { x: 4.6, y: 30.1 }, SW, SH);
    expect(r).toEqual({ x: 4, y: 20, w: 7, h: 11 });
  });

  it('drag rect is clamped to the frame', () => {
    const r = rectFromPoints({ x: -30, y: -5 }, { x: 5000, y: 2000 }, SW, SH);
    expect(r).toEqual({ x: 0, y: 0, w: SW, h: SH });
  });

  it('same physical drag yields same source rect at different window sizes', () => {
    const target = { x: 882, y: 426, w: 51, h: 63 };
    const sizes = [
      [520, 300],
      [1100, 700],
    ];
    const out = sizes.map(([vw, vh]) => {
      const v = fitContain(SW, SH, vw, vh);
      const s = rectToScreen(v, target);
      // 用户在屏幕上从左上角拖到右下角（落在像素内部）
      const a = toSource(v, { x: s.x + 0.1 * v.scale, y: s.y + 0.1 * v.scale });
      const b = toSource(v, { x: s.x + s.w - 0.1 * v.scale, y: s.y + s.h - 0.1 * v.scale });
      return rectFromPoints(a, b, SW, SH);
    });
    expect(out[0]).toEqual(target);
    expect(out[1]).toEqual(target);
  });

  it('zoom keeps the anchor point fixed', () => {
    const v = fitContain(SW, SH, 800, 450);
    const anchor = { x: 377, y: 201 };
    const before = toSource(v, anchor);
    const z = zoomAt(v, 3.7, anchor, 0.1, 40);
    const after = toSource(z, anchor);
    expect(after.x).toBeCloseTo(before.x, 9);
    expect(after.y).toBeCloseTo(before.y, 9);
  });

  it('pan clamp never shows empty space when zoomed', () => {
    const v = { scale: 2, ox: 500, oy: -99999 };
    const c = clampPan(v, SW, SH, 800, 450);
    expect(c.ox).toBe(0);
    expect(c.oy).toBe(450 - SH * 2);
  });

  it('resize keeps the opposite edge fixed', () => {
    const r = { x: 100, y: 100, w: 50, h: 40 };
    const n = resizeRect(r, 'nw', { x: 90.4, y: 95.6 }, SW, SH);
    expect(n.x + n.w).toBe(150);
    expect(n.y + n.h).toBe(140);
    expect(n).toEqual({ x: 90, y: 96, w: 60, h: 44 });
  });

  it('handle hit-testing works in screen space', () => {
    const v = fitContain(SW, SH, 960, 540);
    const r = { x: 400, y: 200, w: 200, h: 100 };
    const s = rectToScreen(v, r);
    expect(hitHandle(v, r, { x: s.x, y: s.y })).toBe('nw');
    expect(hitHandle(v, r, { x: s.x + s.w / 2, y: s.y + s.h / 2 })).toBe('move');
    expect(hitHandle(v, r, { x: s.x + s.w + 30, y: s.y })).toBe(null);
  });
});

// SPEC-15：框完眼睛后的搜索范围。固定种子生成，失败时按打印的输入重放。
it.each([3, 11, 20261223])('范围总能包住眼睛框且不出画面，已包住时原样保留，部分超出时不缩小 seed=%i', (seed) => {
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return x % (max + 1); };
  // 只超出 1 像素也不能把玩家留的余量缩掉。
  expect(followRange({ x: 100, y: 100, w: 400, h: 200 }, { x: 460, y: 150, w: 41, h: 30 }, 1920, 1080)).toEqual({ x: 100, y: 100, w: 422, h: 200 });
  for (let i = 0; i < 400; i++) {
    const sw = 320 + n(1600);
    const sh = 180 + n(900);
    const rect = () => { const w = 2 + n(sw - 2); const h = 2 + n(sh - 2); return { x: n(sw - w), y: n(sh - h), w, h }; };
    const eye = rect();
    const roi = rect();
    const inside = (a: typeof eye, b: typeof eye) => a.x >= b.x && a.y >= b.y && a.x + a.w <= b.x + b.w && a.y + a.h <= b.y + b.h;
    const next = followRange(roi, eye, sw, sh);
    const label = JSON.stringify({ sw, sh, eye, roi });
    expect(inside(eye, next), label).toBe(true);
    expect(inside(next, { x: 0, y: 0, w: sw, h: sh }), label).toBe(true);
    if (inside(eye, roi)) expect(next, label).toBe(roi);
    else if (area(intersect(eye, roi)) > 0) expect(inside(roi, next), label).toBe(true);
    else expect(next, label).toEqual(rangeAround(eye, sw, sh));
  }
});
