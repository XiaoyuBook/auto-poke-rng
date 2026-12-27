import { expect, it } from 'vitest';
import { fmtFrames } from './format';

const UNIT: Record<string, number> = { '': 1, 万: 1e4, 亿: 1e8 };
/** 把写出来的帧数读回去。 */
const read = (text: string) => {
  const [, digits, unit = ''] = /^([\d\u2009.]+) (万|亿)?帧$/.exec(text)!;
  return Math.round(Number(digits.replace(/\u2009/g, '')) * UNIT[unit]);
};

// 清单与启动检查据此核对搜索上限和等待上限。原反例：123,456 写成「12.35 万帧」，10 亿写成「100000 万帧」。
it.each([1, 17, 20261226])('帧数写成万或亿后读回来分毫不差，能用大单位时不用小单位 seed=%i', (seed) => {
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return x % max; };
  const fixed = [0, 1, 300, 9_999, 10_000, 10_001, 100_000, 123_456, 900_000, 99_990_000, 99_999_999, 100_000_000, 100_000_001, 123_000_000, 1_000_000_000];
  const random = Array.from({ length: 2_000 }, () => n(1_000_000_001)).flatMap((v) => [v, v - v % 100, v - v % 10_000, v - v % 1_000_000]);
  for (const frames of [...fixed, ...random]) {
    const text = fmtFrames(frames);
    expect(read(text), text).toBe(frames);
    expect(text.includes('万'), text).toBe(frames >= 1e4 && frames % 100 === 0 && !text.includes('亿'));
    expect(text.includes('亿'), text).toBe(frames >= 1e8 && frames % 1e6 === 0);
  }
  expect([100_000, 1_000_000_000].map(fmtFrames)).toEqual(['10 万帧', '10 亿帧']);
});
