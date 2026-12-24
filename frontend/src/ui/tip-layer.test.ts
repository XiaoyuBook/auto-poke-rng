import { expect, it } from 'vitest';
import { tipPlace } from './TipLayer';

it('属性：说明气泡整个留在窗口里，上方放得下就在图标上方，不盖住图标', () => {
  let x = 20261224;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  for (let i = 0; i < 2_000; i += 1) {
    const win = { w: 854 + n(1_100), h: 480 + n(700) }, tip = { width: 40 + n(300), height: 24 + n(140) };
    const left = n(win.w - 16), top = n(win.h - 16), at = { left, top, bottom: top + 16 }, p = tipPlace(at, tip, win), ctx = JSON.stringify({ i, win, tip, at });
    expect(p.left >= 8 && p.left + tip.width <= win.w - 8, ctx).toBe(true);
    expect(p.top >= 8 && p.top + tip.height <= win.h - 8, ctx).toBe(true);
    if (top - 16 - tip.height >= 0) expect(p.top + tip.height, ctx).toBeLessThan(top);
    else if (at.bottom + 16 + tip.height <= win.h) expect(p.top, ctx).toBeGreaterThan(at.bottom);
  }
});
