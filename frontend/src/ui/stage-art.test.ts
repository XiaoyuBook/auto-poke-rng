import { expect, it } from 'vitest';
import { artShape, heroLayout, plan } from './stage-art';

const seeded = (seed: number) => {
  let x = seed;
  return (max: number) => {
    x = (Math.imul(x, 1664525) + 1013904223) >>> 0;
    return (x >>> 8) % max;
  };
};

// 定点配置页落点台上的精灵排布属性：
// 1. 像素图标经 PixelSprite 裁边后按 0.92 居中绘制，artShape 须返回裁后实际占比，不得按 68×56 原图留白放大画框；
// 2. 任意常见窗口尺寸与精灵外接矩形下，画框尺寸不超 440px，且画框顶边与可见精灵顶边均不得压到上方标题与条件。
it('最小反例：无本地 HOME 立绘时，493 像素图标在 2600×560 与 854×480 下不压住条件', () => {
  // 实测 public/sprites/493.png：68×56，非透明区域 28×27（y=27）。
  const shape = artShape({ y: 27, w: 28, h: 27 }, 68, 56, true);
  // 像素图标裁边后接近正方形，高占比应接近 0.92 * 27 / 28 ≈ 0.887，而非 27 / 68 ≈ 0.397。
  expect(shape.h).toBeGreaterThan(0.85);
  for (const [boxW, boxH] of [[1878, 367], [460, 260]]) {
    const p = plan(boxW, Math.max(0, boxH - 42), []);
    const { size, up } = heroLayout(boxW, p.y[0], shape);
    const tileTop = p.y[0] + p.rx * 0.03 - size * (1 - shape.low) - up;
    // verify-hunt-config 约束 tile.t >= who.b - tile.w * 0.12（相对 .hs-scene 即 tileTop >= -size * 0.12）。
    expect(tileTop).toBeGreaterThanOrEqual(-size * 0.12);
    expect(size).toBeLessThanOrEqual(440);
  }
});

it.each([7, 42, 20261227])('属性：任意窗口尺寸与精灵比例（像素/HOME）下均不超限、不压住上方条件 seed=%i', (seed) => {
  const next = seeded(seed);
  for (let i = 0; i < 400; i += 1) {
    const pixel = next(2) === 1;
    const nw = pixel ? 68 : 256 + next(257);
    const nh = pixel ? 56 : 256 + next(257);
    const bw = 8 + next(nw - 8);
    const bh = 8 + next(nh - 8);
    const by = next(nh - bh + 1);
    const shape = artShape({ y: by, w: bw, h: bh }, nw, nh, pixel);

    // 任意合理舞台尺寸（含极宽极矮如 2600×560 与极小如 854×480）。
    const boxW = 360 + next(2200);
    const boxH = 220 + next(1400);
    const p = plan(boxW, Math.max(0, boxH - 42), []);
    if (p.y[0] <= 12) continue;

    const { size, up } = heroLayout(boxW, p.y[0], shape);
    const tileTop = p.y[0] + p.rx * 0.03 - size * (1 - shape.low) - up;
    const visibleTop = tileTop + size * (1 - shape.low - shape.h);

    expect(size).toBeGreaterThan(0);
    expect(size).toBeLessThanOrEqual(440);
    // 可见精灵顶部与点击热区顶边均不得压到上方标题与条件。
    expect(visibleTop).toBeGreaterThanOrEqual(5);
    expect(tileTop).toBeGreaterThanOrEqual(-size * 0.12);
  }
});
