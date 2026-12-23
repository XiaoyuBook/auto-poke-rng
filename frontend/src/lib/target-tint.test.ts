import { describe, expect, it } from 'vitest';
import { dominantTint, rgbToOklch } from './target-tint';

/** 可重放的伪随机数（mulberry32），失败时按断言里的种子重放。 */
function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), a | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const hueGap = (a: number, b: number) => Math.abs(((a - b + 540) % 360) - 180);
const pixels = (list: number[][]) => list.flat();

describe('目标色', () => {
  it('参考色的色相与 OKLCH 定义一致', () => {
    expect(rgbToOklch(255, 0, 0).h).toBeCloseTo(29.23, 1);
    expect(rgbToOklch(0, 0, 255).h).toBeCloseTo(264.05, 1);
    expect(rgbToOklch(128, 128, 128).c).toBeLessThan(1e-4);
  });

  it('任意像素都给出有限的色相与 0–1 的浓度；全透明没有结果', () => {
    for (let seed = 0; seed < 200; seed += 1) {
      const next = rng(seed);
      const data = Array.from({ length: 4 * Math.floor(next() * 60) }, () => Math.floor(next() * 256));
      const tint = dominantTint(data);
      const opaque = data.some((v, i) => i % 4 === 3 && v >= 128);
      expect(tint !== null, `seed ${seed}`).toBe(opaque);
      if (!tint) continue;
      expect(tint.h >= 0 && tint.h < 360 && tint.c > 0 && tint.c <= 1, `seed ${seed}: ${JSON.stringify(tint)}`).toBe(true);
    }
  });

  it('主体颜色占优时，描边、高光和小面积点缀不改变色相', () => {
    for (let seed = 0; seed < 120; seed += 1) {
      const next = rng(seed);
      // 主体取一种足够鲜艳的颜色，另加黑描边、白高光与不到主体一成的点缀。
      const base = [next(), next(), next()].map((v) => Math.round(v * 255));
      const main = rgbToOklch(base[0], base[1], base[2]);
      if (main.c < 0.1 || main.l < 0.35) continue;
      const accent = [255 - base[0], 255 - base[1], 255 - base[2], 255];
      const list = [
        ...Array.from({ length: 100 }, () => [...base, 255]),
        ...Array.from({ length: 60 }, () => [8, 8, 10, 255]),
        ...Array.from({ length: 40 }, () => [250, 250, 250, 255]),
        ...Array.from({ length: 8 }, () => accent),
        ...Array.from({ length: 300 }, () => [255, 0, 0, 0]),
      ];
      const tint = dominantTint(pixels(list))!;
      // 黄色段会向橙色收，另有断言；其余色相应与主体一致。
      if (main.h > 65 && main.h < 130) continue;
      expect(hueGap(tint.h, main.h), `seed ${seed} ${base}`).toBeLessThan(2);
    }
  });

  it('属性：橙黄色主体的底色浓度低于同样鲜艳的其他颜色，且随色相平滑变化', () => {
    // OKLCH 转 sRGB 只用于造样本，超出色域的截断后按实际颜色比较。
    const at = (h: number) => {
      const L = 0.72, C = 0.1, a = C * Math.cos((h * Math.PI) / 180), b = C * Math.sin((h * Math.PI) / 180);
      const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3, m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3, s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
      const rgb = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s];
      return rgb.map((v) => Math.round(255 * Math.min(1, Math.max(0, v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055)))) as [number, number, number];
    };
    const c = Array.from({ length: 360 }, (_, h) => dominantTint(pixels(Array(20).fill([...at(h), 255])))!.c);
    for (let h = 0; h < 360; h += 1) expect(Math.abs(c[h] - c[(h + 1) % 360]), `色相 ${h}`).toBeLessThan(0.08);
    for (let h = 60; h <= 105; h += 1) expect(c[h], `色相 ${h}`).toBeLessThan(0.6 * Math.min(c[200], c[320]));
  });

  it('黄色压暗后取暖金而不是橄榄绿，且色相随主体单调连续', () => {
    // 阿尔宙斯的金色：原始色相约 100 度，直接压暗会发绿。
    expect(dominantTint(pixels(Array(50).fill([214, 189, 49, 255])))!.h).toBeLessThan(80);
    let last = -1;
    for (let g = 60; g <= 235; g += 1) {
      // 固定红与蓝、逐级加绿，色相从橙红走到黄绿。
      const { h } = dominantTint(pixels(Array(10).fill([235, g, 30, 255])))!;
      if (last >= 0) expect(h - last, `g ${g}`).toBeGreaterThan(-0.01);
      if (last >= 0) expect(h - last, `g ${g}`).toBeLessThan(4);
      last = h;
    }
  });

  it('灰阶精灵只给低浓度的冷灰，不凑颜色', () => {
    const gray = Array.from({ length: 256 }, (_, i) => [i, i, i, 255]);
    expect(dominantTint(pixels(gray))!.c).toBeLessThan(0.3);
  });

  it('跨 0 度的红色按环形平均，不会落到青色', () => {
    const tint = dominantTint(pixels([...Array(20).fill([235, 60, 90, 255]), ...Array(20).fill([235, 60, 130, 255])]))!;
    expect(hueGap(tint.h, 8)).toBeLessThan(20);
  });
});
