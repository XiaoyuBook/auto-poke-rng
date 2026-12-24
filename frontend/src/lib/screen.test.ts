import { act, createElement } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { mountSurface } from '../desktop/tests/surface';
import { useNow } from '../ui/common';

afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

it('窗口看不见时倒计时不再重绘，回来立刻补一次并接着走', async () => {
  vi.useFakeTimers();
  const { root } = mountSurface();
  let draws = 0, shown = 0;
  const Probe = () => { draws += 1; shown = useNow(100); return null; };
  await act(async () => root.render(createElement(Probe)));
  const wait = async (ms: number, step = 100) => { for (let t = 0; t < ms; t += step) await act(async () => { await vi.advanceTimersByTimeAsync(step); }); };
  const show = (hidden: boolean) => act(async () => { Object.assign(document, { hidden }); document.dispatchEvent(new Event('visibilitychange')); });
  await wait(1_000);
  expect(draws).toBe(11);
  for (let i = 0; i < 3; i += 1) {
    await show(true);
    draws = 0;
    await wait(60_000, 60_000);
    expect(draws).toBe(0);
    await show(false);
    expect(draws).toBe(1);
    expect(shown).toBe(Date.now());
    // 反复切换也只有一个计时器在走。
    await show(false);
    draws = 0;
    await wait(1_000);
    expect(draws).toBe(10);
  }
  await act(async () => root.unmount());
  draws = 0;
  await wait(1_000);
  expect(draws).toBe(0);
});
