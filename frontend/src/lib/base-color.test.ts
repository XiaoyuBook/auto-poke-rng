import { afterEach, expect, it, vi } from 'vitest';
import { BASES } from './base-color';
import { ownBase, plateColor, rgbToOklch } from './target-tint';

/** 每次用全新的模块模拟重新打开软件。 */
async function open(data: Map<string, string>, broken = false) {
  const style = new Map<string, string>(), root = { dataset: {} as Record<string, string>, style: { setProperty: (k: string, v: string) => { style.set(k, v); } } };
  const fail = () => { throw new Error('denied'); };
  vi.stubGlobal('document', { documentElement: root });
  vi.stubGlobal('localStorage', broken ? { getItem: fail, setItem: fail } : { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => { data.set(k, v); } });
  vi.resetModules();
  const base = await import('./base-color');
  base.initBase();
  return { ...base, look: () => ({ id: root.dataset.base, ...Object.fromEntries(style) }) };
}
afterEach(() => { vi.unstubAllGlobals(); });

it('选过的底色和自己调的颜色重开后原样恢复，换成别的也记得上次调的', async () => {
  const data = new Map<string, string>();
  for (const id of [...BASES.map((b) => b.id), 'mine' as const]) for (const [h, k] of [[0, 0], [212, 1.4]]) {
    const app = await open(data);
    app.setBase({ id: 'mine', h, k });
    app.setBase({ id });
    app.setOwnBase({ h: 42, k: 0.3, l: -0.02 });
    const before = app.look();
    expect(before).toMatchObject({ id, '--my-h': String(h), '--my-k': String(k), '--own-h': '42' });
    expect((await open(data)).look()).toEqual(before);
  }
});

it.each(['', '{', 'null', '1', '"navy"', '{"id":"nope"}', '{"h":3}'])('存下的内容是 %s 时按默认底色启动', async (text) => {
  const app = await open(new Map([['ui.base', text]]));
  expect(app.look().id).toBe('own');
});

it('本机存储不可用时照样能换', async () => {
  const app = await open(new Map(), true);
  app.setBase({ id: 'pearl' });
  app.setOwnBase({ h: 1, k: 1, l: 0 });
  expect(app.look().id).toBe('pearl');
});

it('属性：精灵背后的圆片和跟着目标走的底色始终隔得开', () => {
  for (let h = 0; h < 360; h += 1) {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(plateColor(h).slice(i, i + 2), 16)), plate = rgbToOklch(r, g, b).h;
    expect(Math.abs(((ownBase(h).h - plate + 540) % 360) - 180), `色相 ${h}`).toBeGreaterThan(40);
  }
});
