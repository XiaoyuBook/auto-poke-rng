import { Children, cloneElement, createElement, Fragment, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend, BackendEvent } from '../contract/types';
import { connectBackend, getState, setState } from '../store';
import { DEFAULT_SAVES } from '../lib/saves';

type Slot = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({ index: 0, slots: [] as Slot[], effects: [] as Array<() => void> }));

// 使用真实 store.ts（connectBackend / getState / setState / useStore），仅用轻量 Hook 替身驱动 StaticPage。
vi.mock('react', async (load) => ({
  ...await load<typeof import('react')>(),
  useState: (initial: unknown) => {
    const slot = hooks.slots[hooks.index++] ??= { value: typeof initial === 'function' ? initial() : initial };
    return [slot.value, (next: unknown) => { slot.value = typeof next === 'function' ? next(slot.value) : next; }];
  },
  useRef: (current: unknown) => (hooks.slots[hooks.index++] ??= { value: { current } }).value,
  useMemo: (calculate: () => unknown) => calculate(),
  useCallback: (run: unknown) => run,
  useSyncExternalStore: (_subscribe: unknown, read: () => unknown) => read(),
  useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && slot.deps && deps.length === slot.deps.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.effects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
}));
vi.mock('../desktop/backend', () => ({ isTauri: true }));
vi.mock('../ui/handoff', async (load) => ({ ...await load<typeof import('../ui/handoff')>(), useSideSlot: () => ({}) }));
vi.mock('react-dom', async (load) => ({ ...await load<typeof import('react-dom')>(), createPortal: (children: ReactNode) => children }));

import { StaticPage } from './Static';

const PARTS = new Set(['Desk', 'DeskSide', 'CanvasFrame', 'Row', 'RowLink', 'SeedRows', 'TextIn', 'GoStatus', 'Blank', 'StageSide', 'LaunchCheck', 'Sentence']);
function mountStatic() {
  const root: Slot[] = [], parts = new Map<string, Slot[]>();
  const draw = (slots: Slot[], runEffects: boolean, body: () => ReactNode) => {
    hooks.index = 0;
    hooks.slots = slots;
    hooks.effects = [];
    const tree = body();
    if (runEffects) hooks.effects.forEach((effect) => effect());
    return tree;
  };
  const expand = (tree: ReactNode, at: string, runEffects: boolean): ReactNode[] => Children.toArray(tree).map((node) => {
    if (!isValidElement<Record<string, any>>(node)) return node;
    const path = `${at}/${node.key}`, type = node.type;
    if (typeof type !== 'function' || !PARTS.has(type.name)) return node.props.children === undefined ? node : cloneElement(node, {}, ...expand(node.props.children, path, runEffects));
    const slots = parts.get(path) ?? [];
    parts.set(path, slots);
    return createElement('x-part', { key: node.key }, ...expand(draw(slots, runEffects, () => (type as (props: Element['props']) => ReactNode)(node.props)), path, runEffects));
  });
  return Object.assign((runEffects = true): ReactNode => {
    const tree = expand(draw(root, runEffects, StaticPage), '', runEffects);
    return tree.length === 1 ? tree[0] : createElement(Fragment, null, ...tree);
  }, {
    unmount() {
      for (const slot of root) slot.cleanup?.();
      for (const slots of parts.values()) for (const slot of slots) slot.cleanup?.();
    },
  });
}

type Element = ReactElement<Record<string, any>>;
function nodes(node: ReactNode): Element[] {
  if (!isValidElement<Record<string, any>>(node)) return [];
  return [node, ...Children.toArray(node.props.children).flatMap(nodes)];
}
function text(node: ReactNode): string {
  return Children.toArray(node).map((child) => isValidElement<{ children?: ReactNode }>(child) ? text(child.props.children) : String(child)).join('');
}
const button = (tree: ReactNode, label: string) => nodes(tree).find((node) => node.type === 'button' && text(node.props.children) === label);
const byId = (tree: ReactNode, id: string) => nodes(tree).find((node) => node.props['data-testid'] === id);
const flush = async () => { await Promise.resolve(); await Promise.resolve(); };
const settle = async (render: () => ReactNode) => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };

const staticRow = (adv: number, pid: string, ec: string) => ({
  adv, species: 493, shiny: 'star' as const, nature: '胆小', characteristic: '喜欢胡闹',
  ivs: [31, 0, 31, 31, 31, 31], ability: 0 as const, gender: 'genderless' as const,
  ec, pid, height: 128, weight: 128, stats: [381, 248, 276, 276, 276, 303],
});

function createFakeBackend(onRequest: (cmd: string, payload: any) => Promise<any>) {
  const listeners = new Set<(event: BackendEvent) => void>();
  const request = vi.fn(onRequest);
  const backend: Backend = {
    request: request as Backend['request'],
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  const emit = (event: BackendEvent) => { for (const listener of listeners) listener(event); };
  return { backend, request, emit };
}

const cleanups: Array<() => void> = [];
beforeEach(() => {
  setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));
});
afterEach(() => {
  while (cleanups.length) cleanups.pop()!();
  setState(() => ({ staticProgress: {}, staticBinding: null, saves: null }));
});

describe('定点数据页与 connectBackend 后端切换隔离（R.1 / R.4）', () => {
  // 最小反例 1（Agent G P1）：后端 A 发起 static.generate 且回执仍在途 → offA() + connectBackend(B)（无 sync.reset）
  // → A 的 static.generate 迟到返回或抛错，绝不得污染新后端 B 的 staticBinding、错误状态、表格或后续提交。
  it.each(['resolve', 'reject'] as const)(
    '最小反例 1：后端 A 的在途 static.generate 在切到后端 B 后迟到 %s，不得污染 B 的绑定或状态', async (lateOutcome) => {
      let resolveA!: (value: { jobId: string }) => void;
      let rejectA!: (error: Error) => void;
      const a = createFakeBackend(async (cmd) => {
        if (cmd === 'static.generate') {
          return new Promise((resolve, reject) => { resolveA = resolve; rejectA = reject; });
        }
        if (cmd === 'saves.get') return structuredClone(DEFAULT_SAVES);
        throw new Error(`A 未预期命令 ${cmd}`);
      });
      const b = createFakeBackend(async (cmd, payload) => {
        if (cmd === 'static.generate') {
          b.emit({ type: 'static.progress', jobId: 'job-B', scanned: 100, range: 100, matched: 1, done: true });
          return { jobId: 'job-B' };
        }
        if (cmd === 'static.page') {
          return { jobId: payload.jobId, total: 1, scanned: 100, offset: 0, rows: [staticRow(20, 'BBBBBBBB', 'EC00000B')] };
        }
        if (cmd === 'saves.get') return structuredClone(DEFAULT_SAVES);
        throw new Error(`B 未预期命令 ${cmd}`);
      });

      const offA = connectBackend(a.backend);
      setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));
      const page = mountStatic();
      cleanups.push(() => page.unmount());

      byId(page(), 'seed0')!.props.onChange({ target: { value: 'A' } });
      byId(page(), 'seed1')!.props.onChange({ target: { value: '1' } });
      const pendingA = byId(page(), 'generate')!.props.onClick();
      await flush();
      expect(getState().staticBinding).toMatchObject({ jobId: null, submitting: true });

      // 切换到后端 B，且 B 尚未发出 sync.reset（模拟 Tauri 首次连接 epoch === undefined 窗口）。
      offA();
      const offB = connectBackend(b.backend);
      cleanups.push(offB);
      setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));
      await settle(page);

      // 后端 A 的 static.generate 迟到返回或抛错。
      if (lateOutcome === 'resolve') resolveA({ jobId: 'job-A' });
      else rejectA(new Error('旧后端 A 提交失败'));
      await pendingA;
      await settle(page);

      // 核心不变式：新后端 B 的 staticBinding、状态与表格均不受旧后端 A 的迟到回执污染。
      expect(getState().staticBinding).toBeNull();
      expect(getState().staticProgress).toEqual({});
      expect(b.request).not.toHaveBeenCalledWith('static.page', expect.objectContaining({ jobId: 'job-A' }));
      const statusText = text(nodes(byId(page(), 'static-status')).find((node) => node.props.className === 't'));
      expect(statusText).not.toContain('旧后端 A 提交失败');
      expect(statusText).not.toContain('正在提交');
      expect(byId(page(), 'generate')?.props.disabled).toBe(false);

      // 在新后端 B 上正常提交新查询，展示 B 的结果。
      await byId(page(), 'generate')!.props.onClick();
      await settle(page);
      expect(getState().staticBinding?.jobId).toBe('job-B');
      expect(text(byId(page(), 'static-table'))).toContain('BBBBBBBB');
    },
  );

  // 最小反例 2（Agent G P1）：后端 A 已完成作业 A → 切换到后端 B（无 sync.reset，含先断开再连与直接替换两种方式）
  // → 当前页面与重挂载页面均绝不得通过 latestJob 恢复展示或操作旧作业 A。
  it.each(['disconnectThenConnect', 'directSwitch', 'reconnectSameBackend'] as const)(
    '最小反例 2：后端 A 完成作业后经 %s 切换（无 sync.reset），绝不通过 latestJob 恢复或操作 A', async (mode) => {
      const rowA = staticRow(10, 'AAAAAAAA', 'EC00000A');
      const a = createFakeBackend(async (cmd) => {
        if (cmd === 'static.generate') {
          a.emit({ type: 'static.progress', jobId: 'job-A', scanned: 100, range: 100, matched: 1, done: true });
          return { jobId: 'job-A' };
        }
        if (cmd === 'static.page') return { jobId: 'job-A', total: 1, scanned: 100, offset: 0, rows: [rowA] };
        if (cmd === 'saves.get') return structuredClone(DEFAULT_SAVES);
        throw new Error(`A 未预期命令 ${cmd}`);
      });
      const b = createFakeBackend(async (cmd) => {
        if (cmd === 'saves.get') return structuredClone(DEFAULT_SAVES);
        if (cmd === 'static.page') return { jobId: 'job-A', total: 1, scanned: 100, offset: 0, rows: [rowA] };
        if (cmd === 'static.copy') return { rows: 1 };
        if (cmd === 'static.export') return { path: 'a.csv', rows: 1 };
        throw new Error(`B 未预期命令 ${cmd}`);
      });

      const offA = connectBackend(a.backend);
      setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));
      const first = mountStatic();
      byId(first(), 'seed0')!.props.onChange({ target: { value: 'A' } });
      byId(first(), 'seed1')!.props.onChange({ target: { value: '1' } });
      await byId(first(), 'generate')!.props.onClick();
      await settle(first);
      expect(text(byId(first(), 'static-table'))).toContain('AAAAAAAA');
      expect(getState().staticProgress['job-A']?.done).toBe(true);

      // 切换或重连后端（不发送 sync.reset）。
      let offNext: () => void;
      if (mode === 'disconnectThenConnect') {
        offA();
        offNext = connectBackend(b.backend);
      } else if (mode === 'directSwitch') {
        offNext = connectBackend(b.backend);
        cleanups.push(offA);
      } else {
        offA();
        offNext = connectBackend(a.backend);
      }
      cleanups.push(offNext);
      setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));

      // 校验当前已挂载页面与重新挂载页面均已彻底清掉 A。
      expect(getState().staticProgress).toEqual({});
      expect(getState().staticBinding).toBeNull();
      await settle(first);
      expect(text(first())).not.toContain('AAAAAAAA');
      expect(nodes(first()).find((node) => node.props.testId === 'static-one')).toBeUndefined();
      first.unmount();

      const second = mountStatic();
      cleanups.push(() => second.unmount());
      await settle(second);
      expect(b.request).not.toHaveBeenCalledWith('static.page', expect.anything());
      expect(text(second())).not.toContain('AAAAAAAA');
      expect(nodes(second()).find((node) => node.props.testId === 'static-one')).toBeUndefined();
      expect(button(second(), '复制全部')).toBeUndefined();
      expect(byId(second(), 'export-csv')).toBeUndefined();
    },
  );

  // 属性测试（R.1 / R.4）：多后端随机切换、断开、重挂载与迟到回执（generate/page/find/copy/export/cancel）序列下，
  // 任何旧后端的作业进度、结果行、标本、错误或操作均不得泄露到当前后端。
  it.each([5, 42, 20261227])('属性：多后端切换与迟到回执序列下作业状态严格按连接代次隔离 seed=%i', async (seed) => {
    let x = seed;
    const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };

    type Pending = { settle: () => void; owner: number };
    const pending: Pending[] = [];
    let seq = 0;
    const makeBackend = (owner: number) => createFakeBackend(async (cmd, payload) => {
      if (cmd === 'saves.get') return structuredClone(DEFAULT_SAVES);
      if (cmd === 'static.generate') {
        const id = `b${owner}-j${++seq}`;
        return new Promise((resolve, reject) => {
          pending.push({
            owner,
            settle: () => {
              if (n(3) === 0) reject(new Error(`后端${owner}失败`));
              else resolve({ jobId: id });
            },
          });
        });
      }
      if (cmd === 'static.page') {
        return new Promise((resolve, reject) => {
          pending.push({
            owner,
            settle: () => {
              if (n(4) === 0) reject(new Error(`后端${owner}分页失败`));
              else resolve({
                jobId: payload.jobId,
                total: 1,
                scanned: 100,
                offset: 0,
                rows: [staticRow(10 + owner, `PID_B${owner}_`, `EC_B${owner}_`)],
                ...(payload.findPrefix ? { foundIndex: 0 } : {}),
              });
            },
          });
        });
      }
      if (cmd === 'static.cancel' || cmd === 'static.copy' || cmd === 'static.export') {
        return new Promise((resolve, reject) => {
          pending.push({
            owner,
            settle: () => {
              if (n(3) === 0) reject(new Error(`后端${owner}操作失败`));
              else resolve(cmd === 'static.cancel' ? undefined : cmd === 'static.copy' ? { rows: 1 } : { path: 'x.csv', rows: 1 });
            },
          });
        });
      }
      throw new Error(`未预期命令 ${cmd}`);
    });

    const pool = [makeBackend(0), makeBackend(1), makeBackend(2)];
    let activeOwner = 0;
    let off = connectBackend(pool[activeOwner].backend);
    setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));
    let page = mountStatic();
    const fill = () => {
      byId(page(), 'seed0')!.props.onChange({ target: { value: 'A' } });
      byId(page(), 'seed1')!.props.onChange({ target: { value: String(1 + activeOwner) } });
    };
    fill();

    for (let step = 0; step < 36; step += 1) {
      const op = step === 0 ? 0 : n(6);
      const ctx = `seed=${seed} step=${step} op=${op} active=${activeOwner}`;
      if (op === 0) {
        // 发起查询（异步在途）
        fill();
        void byId(page(), 'generate')!.props.onClick();
      } else if (op === 1) {
        // 切换到另一后端（不发 sync.reset）
        const nextOwner = (activeOwner + 1 + n(2)) % pool.length;
        if (n(2) === 0) off();
        activeOwner = nextOwner;
        off = connectBackend(pool[activeOwner].backend);
        setState(() => ({ saves: { ...DEFAULT_SAVES }, connected: true }));
      } else if (op === 2 && pending.length > 0) {
        // 随机兑现一个在途请求（可能是旧后端的迟到回执）
        const item = pending.splice(n(pending.length), 1)[0];
        item.settle();
      } else if (op === 3) {
        // 推送当前后端已绑定作业的完成进度，或试图在旧后端推送迟到进度
        const targetOwner = n(2) === 0 ? activeOwner : (activeOwner + 1) % pool.length;
        const jobId = targetOwner === activeOwner && getState().staticBinding?.jobId
          ? getState().staticBinding!.jobId!
          : `b${targetOwner}-stale-${step}`;
        pool[targetOwner].emit({ type: 'static.progress', jobId, scanned: 100, range: 100, matched: 1, done: true });
      } else if (op === 4) {
        // 卸载再重挂载 StaticPage
        page.unmount();
        page = mountStatic();
        fill();
      } else if (op === 5) {
        // 触发取消/复制/导出（若可用）
        void button(byId(page(), 'static-status'), '取消')?.props.onClick?.();
        void button(page(), '复制全部')?.props.onClick?.();
        void byId(page(), 'export-csv')?.props.onClick?.();
      }
      await settle(page);

      // 不变式：当前 store 与页面中绝不能出现其他后端的 jobId、PID 行或错误文案。
      const stateNow = getState();
      const tree = page();
      const wholeText = text(tree);
      for (let other = 0; other < pool.length; other += 1) {
        if (other === activeOwner) continue;
        expect(stateNow.staticBinding?.jobId ?? '', ctx).not.toContain(`b${other}-`);
        expect(stateNow.staticBinding?.submitError ?? '', ctx).not.toContain(`后端${other}`);
        expect(Object.keys(stateNow.staticProgress).some((id) => id.startsWith(`b${other}-`)), ctx).toBe(false);
        expect(wholeText, ctx).not.toContain(`PID_B${other}_`);
        expect(wholeText, ctx).not.toContain(`后端${other}`);
      }
    }

    page.unmount();
    off();
  });
});
