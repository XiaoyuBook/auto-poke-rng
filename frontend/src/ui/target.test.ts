import { Children, createElement, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LoadedSprite } from './common';
import { artShape, heroLayout, plan } from './stage-art';

type Slot = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({
  index: 0,
  slots: [] as Slot[],
  layoutEffects: [] as Array<() => void>,
  passiveEffects: [] as Array<() => void>,
  onUpdate: null as null | (() => void),
}));
const art = vi.hoisted(() => ({ loadArt: vi.fn<(id: number, shiny?: boolean) => Promise<LoadedSprite | null>>() }));

vi.mock('react', async (load) => ({
  ...await load<typeof import('react')>(),
  useState: (initial: unknown) => {
    const slot = hooks.slots[hooks.index++] ??= { value: typeof initial === 'function' ? initial() : initial };
    return [slot.value, (next: unknown) => {
      const resolved = typeof next === 'function' ? next(slot.value) : next;
      if (!Object.is(slot.value, resolved)) {
        slot.value = resolved;
        hooks.onUpdate?.();
      }
    }];
  },
  useRef: (current: unknown) => (hooks.slots[hooks.index++] ??= { value: { current } }).value,
  useId: () => 'tg-id',
  useLayoutEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && slot.deps && deps.length === slot.deps.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.layoutEffects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
  useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && slot.deps && deps.length === slot.deps.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.passiveEffects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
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
      hooks.layoutEffects = [];
      hooks.passiveEffects = [];
      const tree = Target({ species: props.species, shiny: props.shiny, starter: props.starter ?? false, delay: props.delay ?? 100, onOpen: () => {}, children: createElement('i') });
      const root = tree as Element & { ref?: { current: unknown } };
      if (root?.ref && !root.ref.current) root.ref.current = host;
      hooks.layoutEffects.forEach((effect) => effect());
      hooks.passiveEffects.forEach((effect) => effect());
      return tree;
    },
    unmount() {
      for (const slot of slots) slot.cleanup?.();
    },
  };
}

function mountReactiveTarget(box: { w: number; h: number }) {
  const slots: Slot[] = [];
  const host = { clientWidth: box.w, clientHeight: box.h, parentElement: { getBoundingClientRect: () => ({ left: 0, top: 0 }) } };
  let lastProps: { species: number; shiny?: boolean; starter?: boolean; delay?: number } | null = null;
  let lastTree: ReactNode = null;
  let inRender = false;
  let layoutDirty = false;
  let asyncRerenders = 0;
  let active = true;
  let pendingPassive: Array<() => void> = [];

  const flushPassive = () => {
    while (pendingPassive.length > 0) {
      const batch = pendingPassive;
      pendingPassive = [];
      batch.forEach((effect) => effect());
    }
  };

  const commit = (props: { species: number; shiny?: boolean; starter?: boolean; delay?: number }, options?: { deferPassive?: boolean }) => {
    lastProps = props;
    inRender = true;
    layoutDirty = false;
    hooks.onUpdate = () => {
      if (!active) return;
      if (inRender) { layoutDirty = true; return; }
      asyncRerenders += 1;
      if (lastProps) commit(lastProps);
    };
    hooks.index = 0;
    hooks.slots = slots;
    hooks.layoutEffects = [];
    hooks.passiveEffects = [];
    const tree = Target({ species: props.species, shiny: props.shiny, starter: props.starter ?? false, delay: props.delay ?? 100, onOpen: () => {}, children: createElement('i') });
    const root = tree as Element & { ref?: { current: unknown } };
    if (root?.ref && !root.ref.current) root.ref.current = host;
    lastTree = tree;
    const layouts = hooks.layoutEffects;
    const passives = hooks.passiveEffects;
    hooks.layoutEffects = [];
    hooks.passiveEffects = [];
    layouts.forEach((effect) => effect());
    pendingPassive.push(...passives);
    inRender = false;
    if (layoutDirty && lastProps) return commit(lastProps, options);
    if (!options?.deferPassive) flushPassive();
    return lastTree;
  };

  return {
    render: commit,
    flushPassive,
    get tree() { return lastTree; },
    get asyncRerenders() { return asyncRerenders; },
    resetRerenders() { asyncRerenders = 0; },
    unmount() {
      active = false;
      pendingPassive = [];
      hooks.onUpdate = null;
      for (const slot of slots) slot.cleanup?.();
    },
  };
}

beforeEach(() => {
  hooks.onUpdate = null;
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

  // 最小反例（P2-2）：A 首次加载未完成时快速切换 A → B → A（共享同一 pending Promise），
  // 失活的 effect #1 先写入缓存并跳过重绘后，活跃的 effect #3 必须对照本帧已渲染形状触发重绘，
  // 不得被缓存相等判断吞掉；已命中缓存且未变化时则不得触发多余重绘。
  it('最小反例（P2-2）：A → B → A 快速切换共享 pending Promise 后仍触发重绘，命中缓存不重复重绘', async () => {
    const box = { w: 1000, h: 400 };
    const p = plan(box.w, Math.max(0, box.h - 42), []);
    const heroOf = (tree: ReactNode) => nodes(tree).find((n) => n.props.className === 'tg-hero')!.props.style as { width: number; height: number; top: number };
    const spriteA = sprite(68, 56, { x: 20, y: 27, w: 28, h: 27 }, true);
    const spriteB = sprite(512, 512, { x: 180, y: 120, w: 152, h: 200 }, false);
    let resolveA!: (value: LoadedSprite | null) => void;
    let resolveB!: (value: LoadedSprite | null) => void;
    const sharedA = new Promise<LoadedSprite | null>((resolve) => { resolveA = resolve; });
    const sharedB = new Promise<LoadedSprite | null>((resolve) => { resolveB = resolve; });
    art.loadArt.mockImplementation((id, shiny) => {
      if (id === 150 && !shiny) return sharedA;
      if (id === 150 && shiny) return sharedB;
      return Promise.resolve(null);
    });

    const mounted = mountReactiveTarget(box);
    // 1. 首次渲染 A，尚未命中缓存，展示默认占位尺寸。
    mounted.render({ species: 150, shiny: false });
    const defaultSize = heroLayout(box.w, p.y[0], { w: 0.9, h: 0.92, low: 0.04 }).size;
    expect(heroOf(mounted.tree).width).toBeCloseTo(defaultSize, 6);

    // 2. 加载完成前快速切到 B 再切回 A（effect #1 失活，effect #3 活跃，共享 sharedA）。
    mounted.render({ species: 150, shiny: true });
    mounted.render({ species: 150, shiny: false });
    expect(heroOf(mounted.tree).width).toBeCloseTo(defaultSize, 6);

    // 3. sharedA 兑现：活跃的 effect #3 必须触发重绘并收敛到真实 artShape。
    mounted.resetRerenders();
    resolveA(spriteA);
    await flush();
    const expectedA = heroLayout(box.w, p.y[0], artShape(spriteA.bounds, 68, 56, true));
    expect(mounted.asyncRerenders).toBe(1);
    expect(heroOf(mounted.tree).width).toBeCloseTo(expectedA.size, 6);

    // 4. B 随后解析不得污染当前激活的 A；已命中缓存后再切 B → A 时不得触发多余重绘。
    resolveB(spriteB);
    await flush();
    expect(heroOf(mounted.tree).width).toBeCloseTo(expectedA.size, 6);
    mounted.render({ species: 150, shiny: true });
    mounted.render({ species: 150, shiny: false });
    mounted.resetRerenders();
    await flush();
    expect(mounted.asyncRerenders).toBe(0);
    expect(heroOf(mounted.tree).width).toBeCloseTo(expectedA.size, 6);
    mounted.unmount();
  });

  // 属性测试（P2-2）：多物种/闪光快速折返切换（含跨物种 A → B → A、多跳 A → B → C → A）与任意兑现顺序下，
  // 最终激活变体必定以真实形状完成重绘，且缓存命中后再次访问不产生多余重绘。
  it('属性（P2-2）：任意共享 Promise 折返切换序列下最终均以真实形状重绘且缓存命中不冗余重绘', async () => {
    const box = { w: 960, h: 420 };
    const p = plan(box.w, Math.max(0, box.h - 42), []);
    const heroOf = (tree: ReactNode) => nodes(tree).find((n) => n.props.className === 'tg-hero')!.props.style as { width: number; height: number; top: number };
    const cases: Array<{ key: string; species: number; shiny: boolean; loaded: LoadedSprite }> = [
      { key: '151:0', species: 151, shiny: false, loaded: sprite(68, 56, { x: 16, y: 22, w: 32, h: 28 }, true) },
      { key: '151:1', species: 151, shiny: true, loaded: sprite(512, 512, { x: 120, y: 100, w: 260, h: 290 }, false) },
      { key: '250:0', species: 250, shiny: false, loaded: sprite(68, 56, { x: 12, y: 18, w: 40, h: 30 }, true) },
      { key: '250:1', species: 250, shiny: true, loaded: sprite(512, 512, { x: 80, y: 60, w: 340, h: 370 }, false) },
    ];
    const resolvers = new Map<string, (value: LoadedSprite | null) => void>();
    const pending = new Map<string, Promise<LoadedSprite | null>>();
    for (const item of cases) {
      pending.set(item.key, new Promise<LoadedSprite | null>((resolve) => { resolvers.set(item.key, resolve); }));
    }
    art.loadArt.mockImplementation((id, shiny) => pending.get(`${id}:${shiny ? 1 : 0}`) ?? Promise.resolve(null));

    const mounted = mountReactiveTarget(box);
    // 快速往返序列：151:0 → 250:0 → 151:1 → 151:0 → 250:1 → 151:0（151:0 多次进出均在兑现前）
    for (const idx of [0, 2, 1, 0, 3, 0]) {
      mounted.render({ species: cases[idx].species, shiny: cases[idx].shiny });
    }
    mounted.resetRerenders();
    // 先兑现非当前激活项，再兑现当前激活项 151:0。
    resolvers.get('250:0')!(cases[2].loaded);
    resolvers.get('151:1')!(cases[1].loaded);
    await flush();
    expect(mounted.asyncRerenders).toBe(0);

    resolvers.get('151:0')!(cases[0].loaded);
    await flush();
    const expected0 = heroLayout(box.w, p.y[0], artShape(cases[0].loaded.bounds, 68, 56, true));
    expect(mounted.asyncRerenders).toBe(1);
    expect(heroOf(mounted.tree).width).toBeCloseTo(expected0.size, 6);

    // 切到仍未兑现的 250:1（此前已进出过一次），再兑现 250:1，也必须触发重绘。
    mounted.render({ species: 250, shiny: true });
    mounted.resetRerenders();
    resolvers.get('250:1')!(cases[3].loaded);
    await flush();
    const expected3 = heroLayout(box.w, p.y[0], artShape(cases[3].loaded.bounds, 512, 512, false));
    expect(mounted.asyncRerenders).toBe(1);
    expect(heroOf(mounted.tree).width).toBeCloseTo(expected3.size, 6);

    // 全部已缓存后再遍历切换，均不应触发额外异步重绘。
    for (const item of cases) {
      mounted.render({ species: item.species, shiny: item.shiny });
      mounted.resetRerenders();
      await flush();
      expect(mounted.asyncRerenders, item.key).toBe(0);
    }
    mounted.unmount();
  });

  // 最小反例（P2-B）：React 18 被动 useEffect 在提交后异步执行。
  // 渲染 #3（A）已按默认占位提交 DOM 后、被动 effect #3 执行前，失活回调 cb1 兑现并写入缓存；
  // 随后执行 effect #3 仍必须对照渲染 #3 提交时的视图快照触发重绘，收敛到真实 artShape。
  it('最小反例（P2-B）：渲染 #3 提交后、被动 effect #3 执行前失活回调写入缓存，仍须触发重绘', async () => {
    const box = { w: 1000, h: 400 };
    const p = plan(box.w, Math.max(0, box.h - 42), []);
    const heroOf = (tree: ReactNode) => nodes(tree).find((n) => n.props.className === 'tg-hero')!.props.style as { width: number; height: number; top: number };
    const spriteA = sprite(68, 56, { x: 20, y: 27, w: 28, h: 27 }, true);
    const spriteB = sprite(512, 512, { x: 180, y: 120, w: 152, h: 200 }, false);
    let resolveA!: (value: LoadedSprite | null) => void;
    let resolveB!: (value: LoadedSprite | null) => void;
    const sharedA = new Promise<LoadedSprite | null>((resolve) => { resolveA = resolve; });
    const sharedB = new Promise<LoadedSprite | null>((resolve) => { resolveB = resolve; });
    art.loadArt.mockImplementation((id, shiny) => {
      if (id === 249 && !shiny) return sharedA;
      if (id === 249 && shiny) return sharedB;
      return Promise.resolve(null);
    });

    const mounted = mountReactiveTarget(box);
    const defaultSize = heroLayout(box.w, p.y[0], { w: 0.9, h: 0.92, low: 0.04 }).size;

    // 1. 渲染 #1（A）→ 渲染 #2（B），effect #1 失活但 cb1 挂在 sharedA 上。
    mounted.render({ species: 249, shiny: false });
    mounted.render({ species: 249, shiny: true });

    // 2. 渲染 #3（A）提交占位 DOM，但延迟执行被动 effect #3（模拟 React 18 提交与被动 effect 间隙）。
    mounted.render({ species: 249, shiny: false }, { deferPassive: true });
    expect(heroOf(mounted.tree).width).toBeCloseTo(defaultSize, 6);

    // 3. 在被动 effect #3 执行前，sharedA 兑现，失活回调 cb1 写入 shapes.set('249:0', nextA) 并跳过 seen()。
    mounted.resetRerenders();
    resolveA(spriteA);
    await flush();
    expect(mounted.asyncRerenders).toBe(0);
    expect(heroOf(mounted.tree).width).toBeCloseTo(defaultSize, 6);

    // 4. 随后被动 effect #3 执行：必须依据渲染 #3 捕获的未命中快照触发重绘并收敛到真实尺寸。
    mounted.flushPassive();
    await flush();
    const expectedA = heroLayout(box.w, p.y[0], artShape(spriteA.bounds, 68, 56, true));
    expect(mounted.asyncRerenders).toBe(1);
    expect(heroOf(mounted.tree).width).toBeCloseTo(expectedA.size, 6);

    // 5. 缓存已命中后再次经延迟被动 effect 切回 A，不应触发多余重绘。
    resolveB(spriteB);
    await flush();
    mounted.render({ species: 249, shiny: true });
    mounted.render({ species: 249, shiny: false }, { deferPassive: true });
    mounted.resetRerenders();
    mounted.flushPassive();
    await flush();
    expect(mounted.asyncRerenders).toBe(0);
    expect(heroOf(mounted.tree).width).toBeCloseTo(expectedA.size, 6);
    mounted.unmount();
  });

  // 属性测试（P2-B）：任意物种/闪光在“提交前兑现 / 提交后被动 effect 前兑现 / 被动 effect 后兑现”三种时序下，
  // 最终布局均收敛到真实 artShape，且提交时已命中缓存时不触发多余重绘。
  it.each(['beforeCommit', 'betweenCommitAndPassive', 'afterPassive'] as const)(
    '属性（P2-B）：A → B → A 在时序 %s 下均收敛到真实形状且无多余重绘', async (timing) => {
      const box = { w: 960, h: 420 };
      const p = plan(box.w, Math.max(0, box.h - 42), []);
      const heroOf = (tree: ReactNode) => nodes(tree).find((n) => n.props.className === 'tg-hero')!.props.style as { width: number; height: number; top: number };
      const baseSpecies = timing === 'beforeCommit' ? 380 : timing === 'betweenCommitAndPassive' ? 381 : 382;
      const variants: Array<{ shiny: boolean; loaded: LoadedSprite }> = [
        { shiny: false, loaded: sprite(68, 56, { x: 14, y: 20, w: 34, h: 28 }, true) },
        { shiny: true, loaded: sprite(512, 512, { x: 90, y: 70, w: 330, h: 360 }, false) },
      ];
      for (const idx of [0, 1] as const) {
        const other = (1 - idx) as 0 | 1;
        const species = baseSpecies + idx * 10;
        let resolveMain!: (value: LoadedSprite | null) => void;
        const mainPromise = new Promise<LoadedSprite | null>((resolve) => { resolveMain = resolve; });
        const otherPromise = new Promise<LoadedSprite | null>(() => {});
        art.loadArt.mockImplementation((id, shiny) => {
          if (id === species && !!shiny === variants[idx].shiny) return mainPromise;
          return otherPromise;
        });

        const mounted = mountReactiveTarget(box);
        const expected = heroLayout(
          box.w,
          p.y[0],
          artShape(variants[idx].loaded.bounds, variants[idx].loaded.image.naturalWidth, variants[idx].loaded.image.naturalHeight, !!variants[idx].loaded.pixel),
        );

        // A → B
        mounted.render({ species, shiny: variants[idx].shiny });
        mounted.render({ species, shiny: variants[other].shiny });

        if (timing === 'beforeCommit') {
          // 失活回调在渲染 #3 之前已写入缓存：渲染 #3 直接以真实形状提交，被动 effect 不应多余重绘。
          resolveMain(variants[idx].loaded);
          await flush();
          mounted.resetRerenders();
          mounted.render({ species, shiny: variants[idx].shiny }, { deferPassive: true });
          expect(heroOf(mounted.tree).width).toBeCloseTo(expected.size, 6);
          mounted.flushPassive();
          await flush();
          expect(mounted.asyncRerenders).toBe(0);
        } else if (timing === 'betweenCommitAndPassive') {
          // 渲染 #3 以占位提交 → 失活回调在被动 effect 前写缓存 → 被动 effect 必须补发 1 次重绘。
          mounted.render({ species, shiny: variants[idx].shiny }, { deferPassive: true });
          mounted.resetRerenders();
          resolveMain(variants[idx].loaded);
          await flush();
          mounted.flushPassive();
          await flush();
          expect(mounted.asyncRerenders).toBe(1);
          expect(heroOf(mounted.tree).width).toBeCloseTo(expected.size, 6);
        } else {
          // 渲染 #3 提交并运行被动 effect → 之后 Promise 兑现，触发 1 次重绘。
          mounted.render({ species, shiny: variants[idx].shiny });
          mounted.resetRerenders();
          resolveMain(variants[idx].loaded);
          await flush();
          expect(mounted.asyncRerenders).toBe(1);
          expect(heroOf(mounted.tree).width).toBeCloseTo(expected.size, 6);
        }
        mounted.unmount();
      }
    },
  );
});
