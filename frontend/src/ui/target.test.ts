import { Children, createElement, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LoadedSprite } from './common';
import { artShape, heroLayout, plan } from './stage-art';

type Slot = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({ index: 0, slots: [] as Slot[], effects: [] as Array<() => void> }));
const art = vi.hoisted(() => ({ loadArt: vi.fn<(id: number, shiny?: boolean) => Promise<LoadedSprite | null>>() }));

vi.mock('react', async (load) => ({
  ...await load<typeof import('react')>(),
  useState: (initial: unknown) => {
    const slot = hooks.slots[hooks.index++] ??= { value: typeof initial === 'function' ? initial() : initial };
    return [slot.value, (next: unknown) => { slot.value = typeof next === 'function' ? next(slot.value) : next; }];
  },
  useRef: (current: unknown) => (hooks.slots[hooks.index++] ??= { value: { current } }).value,
  useId: () => 'tg-id',
  useLayoutEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && slot.deps && deps.length === slot.deps.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.effects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
  useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && slot.deps && deps.length === slot.deps.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.effects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
}));
vi.mock('./common', () => ({ loadArt: art.loadArt }));
vi.mock('./handoff', () => ({ useDomLayoutEffect: () => {} }));
vi.mock('../store', () => ({
  api: () => ({ request: vi.fn().mockResolvedValue({ rows: [] }) }),
  useStore: (select: (s: { delayEstimate: null; connected: boolean }) => unknown) => select({ delayEstimate: null, connected: false }),
}));

import { Target } from './Target';

type Element = ReactElement<Record<string, any>>;
function nodes(node: ReactNode): Element[] {
  if (!isValidElement<Record<string, any>>(node)) return [];
  return [node, ...Children.toArray(node.props.children).flatMap(nodes)];
}
const flush = async () => { await Promise.resolve(); await Promise.resolve(); };
const sprite = (w: number, h: number, bounds: { x: number; y: number; w: number; h: number }, pixel?: boolean): LoadedSprite => ({
  image: { naturalWidth: w, naturalHeight: h } as HTMLImageElement,
  bounds,
  tint: null,
  ...(pixel ? { pixel: true } : {}),
});

function mountTarget(box: { w: number; h: number }) {
  const slots: Slot[] = [];
  const host = { clientWidth: box.w, clientHeight: box.h, parentElement: { getBoundingClientRect: () => ({ left: 0, top: 0 }) } };
  return {
    render(props: { species: number; shiny?: boolean; starter?: boolean; delay?: number }) {
      hooks.index = 0;
      hooks.slots = slots;
      hooks.effects = [];
      const tree = Target({ species: props.species, shiny: props.shiny, starter: props.starter ?? false, delay: props.delay ?? 100, onOpen: () => {}, children: createElement('i') });
      const root = tree as Element & { ref?: { current: unknown } };
      if (root?.ref && !root.ref.current) root.ref.current = host;
      hooks.effects.forEach((effect) => effect());
      return tree;
    },
    unmount() {
      for (const slot of slots) slot.cleanup?.();
    },
  };
}

beforeEach(() => {
  art.loadArt.mockReset();
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    disconnect() {}
  });
});
afterEach(() => vi.unstubAllGlobals());

describe('Target 精灵形状缓存隔离（R.1）', () => {
  // 最小反例（P2 #1）：同一物种存在普通 HOME 立绘、但闪光回退到像素图标时，
  // 切换到闪光必须按 loadArt(species, true) 的真实像素回退比例计算布局，绝不能复用普通 HOME 的缓存 bounds。
  it('最小反例：普通 HOME 立绘与闪光像素回退图共存/切换时不串用缓存', async () => {
    const box = { w: 1000, h: 400 };
    const normalHome = sprite(512, 512, { x: 180, y: 120, w: 152, h: 200 }, false);
    const shinyPixel = sprite(68, 56, { x: 20, y: 27, w: 28, h: 27 }, true);
    art.loadArt.mockImplementation(async (_id, shiny) => (shiny ? shinyPixel : normalHome));

    const mounted = mountTarget(box);
    const heroOf = (tree: ReactNode) => nodes(tree).find((n) => n.props.className === 'tg-hero')!.props.style as { width: number; height: number; top: number };

    // 1. 先渲染普通配色（HOME 立绘）。
    mounted.render({ species: 493, shiny: false });
    await flush();
    const normalStyle = heroOf(mounted.render({ species: 493, shiny: false }));
    const p = plan(box.w, Math.max(0, box.h - 42), []);
    const expectedNormal = heroLayout(box.w, p.y[0], artShape(normalHome.bounds, 512, 512, false));
    expect(normalStyle.width).toBeCloseTo(expectedNormal.size, 6);
    expect(art.loadArt).toHaveBeenCalledWith(493, false);

    // 2. 切到闪光配色（回退像素图）：必须单独调用 loadArt(493, true) 并使用像素回退的形状。
    mounted.render({ species: 493, shiny: true });
    await flush();
    const shinyStyle = heroOf(mounted.render({ species: 493, shiny: true }));
    const expectedShiny = heroLayout(box.w, p.y[0], artShape(shinyPixel.bounds, 68, 56, true));
    expect(art.loadArt).toHaveBeenCalledWith(493, true);
    expect(shinyStyle.width).toBeCloseTo(expectedShiny.size, 6);
    expect(Math.abs(shinyStyle.width - normalStyle.width)).toBeGreaterThan(5);

    // 3. 切回普通配色：普通缓存未被闪光覆盖。
    const backNormal = heroOf(mounted.render({ species: 493, shiny: false }));
    expect(backNormal.width).toBeCloseTo(expectedNormal.size, 6);
    mounted.unmount();
  });

  // 失败不缓存错误值 + 多物种普通/闪光切换属性测试。
  it('属性：多物种普通/闪光变体互不污染，且 loadArt 失败不写入错误缓存', async () => {
    const box = { w: 960, h: 420 };
    const p = plan(box.w, Math.max(0, box.h - 42), []);
    const variants: Record<string, LoadedSprite> = {
      '483:0': sprite(512, 512, { x: 100, y: 80, w: 312, h: 350 }, false),
      '483:1': sprite(68, 56, { x: 18, y: 20, w: 30, h: 24 }, true),
      '484:0': sprite(512, 512, { x: 140, y: 110, w: 230, h: 260 }, false),
      '484:1': sprite(512, 512, { x: 60, y: 40, w: 390, h: 420 }, false),
    };
    let failFirst484Shiny = true;
    art.loadArt.mockImplementation(async (id, shiny) => {
      const key = `${id}:${shiny ? 1 : 0}`;
      if (key === '484:1' && failFirst484Shiny) {
        failFirst484Shiny = false;
        return null;
      }
      return variants[key] ?? null;
    });

    const mounted = mountTarget(box);
    const heroOf = (tree: ReactNode) => nodes(tree).find((n) => n.props.className === 'tg-hero')!.props.style as { width: number; height: number; top: number };

    // 484:1 首次加载失败时不缓存，仍保持默认占位；切换后再加载可正常落入真实形状。
    mounted.render({ species: 484, shiny: true });
    await flush();
    const fallbackStyle = heroOf(mounted.render({ species: 484, shiny: true }));
    const defaultShape = { w: 0.9, h: 0.92, low: 0.04 };
    expect(fallbackStyle.width).toBeCloseTo(heroLayout(box.w, p.y[0], defaultShape).size, 6);

    const sequence: Array<[number, boolean]> = [
      [483, false], [483, true], [484, false], [484, true], [483, false], [484, true], [483, true],
    ];
    for (const [species, shiny] of sequence) {
      mounted.render({ species, shiny });
      await flush();
      const style = heroOf(mounted.render({ species, shiny }));
      const loaded = variants[`${species}:${shiny ? 1 : 0}`];
      const shape = artShape(loaded.bounds, loaded.image.naturalWidth, loaded.image.naturalHeight, !!loaded.pixel);
      const expected = heroLayout(box.w, p.y[0], shape);
      expect(style.width, `${species}:${shiny}`).toBeCloseTo(expected.size, 6);
    }
    mounted.unmount();
  });
});
