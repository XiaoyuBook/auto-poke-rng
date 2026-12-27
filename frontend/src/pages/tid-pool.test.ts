import { expect, it } from 'vitest';
import { BALL_MAX, BALL_MIN, POOL_GAP, POOL_LINE, POOL_ROW, poolLayout } from './Tid';

const seeded = (seed: number) => { let x = seed; return (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; }; };

/** 在宽 `w`、高 `h`（像素）的舞台上放 `count` 个号码，核对排法的各条不变量。 */
function check(w: number, h: number, count: number, grow = [1, 1]) {
  const { cols, side, ball } = poolLayout(w, h, count), at = `${w}×${h} 放 ${count} 个`;
  // 不横向溢出：每行号码、右侧的提示或移除按钮、列间距都在舞台之内。
  expect(cols * (POOL_ROW * ball + side) + (cols - 1) * POOL_GAP * ball, at).toBeLessThanOrEqual(w + 1e-6);
  // 数字始终看得清，球也不会大得离谱。
  expect(ball, at).toBeGreaterThanOrEqual(BALL_MIN);
  expect(ball, at).toBeLessThanOrEqual(BALL_MAX);
  // 只有缩到最小仍放不下时才须滚动。
  if (ball > BALL_MIN) expect((Math.ceil(count / cols) + 1) * POOL_LINE * ball, at).toBeLessThanOrEqual(h + 1e-6);
  // 舞台变大，球不会变小；再添一个号码，球不会变大。
  expect(poolLayout(w + grow[0], h + grow[1], count).ball, `${at}，舞台变大`).toBeGreaterThanOrEqual(ball - 1e-9);
  expect(poolLayout(w, h, count + 1).ball, `${at}，再添一个`).toBeLessThanOrEqual(ball + 1e-9);
}

// 原反例：窗口 1000×720 与 854×480 里放 6 个以上的号码，右侧一列和移除按钮被裁掉，首行滚不出来。
it('号码池：小窗口里放多个号码不溢出', () => {
  for (const [w, h] of [[460, 482], [426, 254]]) for (const count of [6, 14, 24, 40]) check(w, h, count);
});

it.each([7, 43, 20261227])('属性：任何舞台与数量下，号码池都不横向溢出，球径在上下限之间，且随舞台与数量单调变化 seed=%i', (seed) => {
  const n = seeded(seed);
  for (let round = 0; round < 3000; round += 1) check(290 + n(2600), 90 + n(1900), n(80), [n(400), n(400)]);
});

it('号码池：数量少时单列排开，多时才分列', () => {
  expect(poolLayout(600, 500, 0).cols).toBe(1);
  expect(poolLayout(1000, 500, 2).cols).toBe(1);
  expect(poolLayout(600, 500, 14).cols).toBe(2);
  expect(poolLayout(1200, 600, 40).cols).toBe(3);
});
