import { Children, cloneElement, createElement, Fragment, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend, BackendEvent, SwshRow, SwshSave, SwshSettings } from '../contract/types';
import { connectBackend, getState, refreshSwsh, saveSwshSaves, setState } from '../store';
import { SAMPLE_SWSH_OPTIONS, SampleSwsh } from '../sample/swsh';
import { draftOf } from '../lib/swsh-search';

type Slot = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({ index: 0, slots: [] as Slot[], effects: [] as Array<() => void> }));

// 与 static-backend.test.ts 同一种驱动方式：真实 store，轻量 Hook 替身。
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
vi.mock('../ui/handoff', async (load) => ({ ...await load<typeof import('../ui/handoff')>(), useSideSlot: () => ({}) }));
vi.mock('react-dom', async (load) => ({ ...await load<typeof import('react-dom')>(), createPortal: (children: ReactNode) => children }));

import { SwshSearchPage } from './SwshSearch';

type Element = ReactElement<Record<string, any>>;
const PARTS = new Set(['Search', 'StageSide', 'Sentence', 'GoStatus', 'RowLink', 'SeedRows', 'Pager', 'DeskPending']);
function mount() {
  const root: Slot[] = [], parts = new Map<string, Slot[]>();
  const draw = (slots: Slot[], body: () => ReactNode) => {
    hooks.index = 0; hooks.slots = slots; hooks.effects = [];
    const tree = body();
    hooks.effects.forEach((effect) => effect());
    return tree;
  };
  const expand = (tree: ReactNode, at: string): ReactNode[] => Children.toArray(tree).map((node) => {
    if (!isValidElement<Record<string, any>>(node)) return node;
    const path = `${at}/${node.key}`, type = node.type;
    if (typeof type !== 'function' || !PARTS.has(type.name)) return node.props.children === undefined ? node : cloneElement(node, {}, ...expand(node.props.children, path));
    const slots = parts.get(path) ?? [];
    parts.set(path, slots);
    return createElement('x-part', { key: node.key }, ...expand(draw(slots, () => (type as (props: Element['props']) => ReactNode)(node.props)), path));
  });
  return Object.assign((): ReactNode => createElement(Fragment, null, ...expand(draw(root, SwshSearchPage), '')), {
    unmount() { for (const slot of [...root, ...[...parts.values()].flat()]) slot.cleanup?.(); },
  });
}
const nodes = (node: ReactNode): Element[] => (isValidElement<Record<string, any>>(node) ? [node, ...Children.toArray(node.props.children).flatMap(nodes)] : []);
const text = (node: ReactNode): string => Children.toArray(node).map((child) => (isValidElement<{ children?: ReactNode }>(child) ? text(child.props.children) : String(child))).join('');
const byId = (tree: ReactNode, id: string) => nodes(tree).find((node) => node.props['data-testid'] === id);
const settle = async (page: () => ReactNode) => { for (let i = 0; i < 6; i += 1) { page(); await Promise.resolve(); await Promise.resolve(); } };
const status = (page: () => ReactNode) => text(nodes(byId(page(), 'swsh-status')).find((node) => node.props.className === 't'));

const SAVE: SwshSave = { id: '1', name: '存档 1', version: 'SW', tid: 12345, sid: 54321, shinyCharm: false, markCharm: false };
const FORM = { ...draftOf({}).form, area: "Giant's Seat", weather: 'Overcast', species: 'Bronzong' };
const SETTINGS: SwshSettings = { saves: { active: '1', saves: [SAVE] }, search: FORM, anchor: { seed0: '0123456789ABCDEF', seed1: 'FEDCBA9876543210', confirmed: false } };
const row = (adv: number, pid: string): SwshRow => ({
  adv, motion: 'physical', step: null, species: 'Bronzong', speciesName: '青铜钟', level: 30, shiny: 'star', gender: 'genderless', natureName: '胆小', ability: 0, abilityName: '漂浮', itemName: null,
  ec: '0000000E', pid, ivs: [1, 2, 3, 4, 5, 6], height: 128, markName: null, brilliant: null, eggMoveName: null, consumed: 1, seed0: '1'.repeat(16), seed1: '2'.repeat(16),
});

/** 读取类命令有固定答复，其余交给用例。 */
function fake(answer: (command: string, payload: any) => unknown, settings = SETTINGS) {
  const listeners = new Set<(event: BackendEvent) => void>();
  const request = vi.fn(async (command: string, payload: any) => {
    if (command === 'swsh.options') return SAMPLE_SWSH_OPTIONS;
    if (command === 'swsh.settings') return structuredClone(settings);
    return answer(command, payload) ?? null;
  });
  const backend: Backend = { request: request as unknown as Backend['request'], subscribe: (listener) => { listeners.add(listener); return () => listeners.delete(listener); } };
  return { backend, request, emit: (event: BackendEvent) => listeners.forEach((listener) => listener(event)) };
}
const progress = (jobId: string, patch: Record<string, unknown> = {}) =>
  ({ type: 'swsh.search.progress', jobId, scanned: 100_000, range: 100_000, done: true, matched: 0, truncated: false, cancelled: false, ...patch }) as BackendEvent;
/** 搜索立刻受理的后端。 */
const quick = (more: (command: string, payload: any) => unknown = () => null) => fake((command, payload) => (command === 'swsh.search' ? { jobId: 'job' } : more(command, payload)));

const initial = getState(), cleanups: Array<() => void> = [];
beforeEach(() => { vi.stubGlobal('Image', class {}); });
afterEach(() => { while (cleanups.length) cleanups.pop()!(); setState(() => initial); vi.useRealTimers(); vi.unstubAllGlobals(); });
async function open(host: ReturnType<typeof fake>) {
  cleanups.push(connectBackend(host.backend));
  setState(() => ({ connected: true }));
  await refreshSwsh();
  const page = mount();
  cleanups.push(() => page.unmount());
  await settle(page);
  return page;
}
const search = async (page: () => ReactNode) => { await byId(page(), 'swsh-run')!.props.onClick(); await settle(page); };

describe('剑盾搜索页', () => {
  it('受理后记住条件与 Seed，且标为未确认；记不住只提示，搜索照常', async () => {
    const host = quick((command) => { if (command === 'swsh.saveSettings') throw new Error('磁盘已满'); });
    const page = await open(host);
    expect(status(page)).toBe('条件已齐备');
    expect(text(byId(page(), 'seed-unconfirmed'))).toContain('未经本程序确认');
    await search(page);
    expect(host.request).toHaveBeenCalledWith('swsh.saveSettings', { settings: { search: FORM, anchor: { seed0: '0123456789ABCDEF', seed1: 'FEDCBA9876543210', confirmed: false } } });
    expect(getState().toasts.map((item) => item.text).join()).toContain('搜索条件未能保存');
    expect(getState().swsh.binding).toMatchObject({ jobId: 'job' });
    expect(status(page)).toContain('正在搜索');
  });

  it('前提不成立时按钮不可用并写明原因，不发出搜索', async () => {
    const host = quick(), page = await open(host);
    const edit = (patch: object) => setState((s) => ({ swsh: { ...s.swsh, draft: { ...s.swsh.draft!, ...patch } } }));
    for (const [patch, reason] of [
      [{ seed0: '0'.repeat(16), seed1: '0'.repeat(16) }, '不能都是 0'], [{ seed0: '12' }, '16 位'],
      [{ seed0: '1'.repeat(16), seed1: '1'.repeat(16), form: { ...FORM, weather: null } }, '天气'],
    ] as const) {
      edit(patch);
      expect(status(page)).toContain(reason);
      expect(byId(page(), 'swsh-run')!.props.disabled).toBe(true);
      await search(page);
    }
    setState((s) => ({ swsh: { ...s.swsh, saves: { active: '', saves: [] } } }));
    expect(status(page)).toBe('尚未建立存档');
    expect(host.request.mock.calls.some(([command]) => command === 'swsh.search')).toBe(false);
  });

  it('没有命中、被取消、已截断三种结局各有说法', async () => {
    const host = quick((command, payload) => (command === 'swsh.page' ? { jobId: 'job', offset: payload.offset, scanned: 1, total: 1, rows: [row(7, 'AAAAAAAA')] } : null));
    const page = await open(host);
    const finish = async (patch: Record<string, unknown>) => {
      setState((s) => ({ swsh: { ...s.swsh, binding: null, progress: {} } }));
      await search(page); host.emit(progress('job', patch)); await settle(page);
      return { status: status(page), empty: !!byId(page(), 'swsh-empty'), cancelled: text(byId(page(), 'swsh-cancelled')), truncated: text(byId(page(), 'swsh-truncated')) };
    };
    expect(await finish({})).toEqual({ status: '搜索完成，没有符合条件的', empty: true, cancelled: '', truncated: '' });
    const stopped = await finish({ cancelled: true, scanned: 5000 });
    expect(stopped).toMatchObject({ status: '搜索已取消', empty: false, truncated: '' });
    expect(stopped.cancelled).toContain('不代表后面没有');
    const cut = await finish({ matched: 100_000, truncated: true });
    expect(cut).toMatchObject({ status: '搜索完成，结果已截断', empty: false, cancelled: '' });
    expect(cut.truncated).toContain('推进数最小的');
    expect(await finish({ matched: 1 })).toMatchObject({ status: '搜索完成', empty: false, cancelled: '', truncated: '' });
    expect(text(byId(page(), 'swsh-table'))).toContain('AAAAAAAA');
  });

  it('后端拒绝时写明原因，条件改动后旧原因消失', async () => {
    const page = await open(fake((command) => { if (command === 'swsh.search') throw new Error('后端说明的原因'); }));
    await search(page);
    expect(status(page)).toBe('未能开始搜索：后端说明的原因');
    setState((s) => ({ swsh: { ...s.swsh, draft: { ...s.swsh.draft!, seed0: '1'.repeat(16) } } }));
    expect(status(page)).toBe('条件已变更，请重新搜索');
  });

  // R.4：旧后端的回执不能写进新连接。
  it.each(['resolve', 'reject'] as const)('换后端之后迟到的受理（%s）不影响新后端', async (late) => {
    let reply!: { resolve: (value: unknown) => void; reject: (error: Error) => void };
    const page = await open(fake((command) => (command === 'swsh.search' ? new Promise((resolve, reject) => { reply = { resolve, reject }; }) : null)));
    const pending = byId(page(), 'swsh-run')!.props.onClick();
    await settle(page);
    expect(status(page)).toBe('正在提交…');
    const next = quick();
    cleanups.push(connectBackend(next.backend));
    setState(() => ({ connected: true }));
    await refreshSwsh();
    if (late === 'resolve') reply.resolve({ jobId: 'old' }); else reply.reject(new Error('旧后端失败'));
    await pending; await settle(page);
    expect(getState().swsh.binding).toBeNull();
    expect(next.request.mock.calls.some(([command]) => command === 'swsh.saveSettings' || command === 'swsh.page')).toBe(false);
    expect(status(page)).toBe('条件已齐备');
  });

  it('迟到的分页不能盖掉后来翻到的页', async () => {
    const waiting: Array<() => void> = [];
    const page = await open(quick((command, { offset }) => (command === 'swsh.page' ? new Promise((resolve) => waiting.push(() => resolve({ jobId: 'job', offset, scanned: 1, total: 500, rows: [row(offset, `PID${offset}`)] }))) : null)));
    await search(page);
    setState((s) => ({ swsh: { ...s.swsh, progress: { job: progress('job', { matched: 500 }) as never } } }));
    await settle(page);
    nodes(page()).find((node) => node.props['aria-label'] === '下一页')!.props.onClick();
    await settle(page);
    expect(waiting).toHaveLength(2);
    waiting[1](); await settle(page); waiting[0](); await settle(page);
    expect(text(byId(page(), 'swsh-table'))).toContain('PID200');
    expect(text(byId(page(), 'swsh-table'))).not.toMatch(/PID0/);
  });

  it('终态之后和往回退的进度都不采用', async () => {
    const host = quick(); await open(host);
    host.emit(progress('job', { scanned: 500, done: false })); host.emit(progress('job', { scanned: 100, done: false }));
    expect(getState().swsh.progress.job.scanned).toBe(500);
    host.emit(progress('job', { matched: 3 })); host.emit(progress('job', { scanned: 900, done: false })); host.emit(progress('job', { matched: 9 }));
    expect(getState().swsh.progress.job).toMatchObject({ done: true, matched: 3 });
  });

  it('设置读取失败可以重试，不显示成没有存档', async () => {
    let broken = true;
    const host = fake(() => null), request = host.backend.request;
    host.backend.request = ((command: never, payload: never) => (broken && command === 'swsh.settings' ? Promise.reject(new Error('swsh.json 损坏')) : request(command, payload))) as Backend['request'];
    cleanups.push(connectBackend(host.backend));
    setState(() => ({ connected: true }));
    await expect(refreshSwsh()).rejects.toThrow('损坏');
    const page = mount(); cleanups.push(() => page.unmount());
    expect(text(page())).toContain('swsh.json 损坏');
    expect(getState().swsh.saves).toBeNull();
    broken = false;
    await refreshSwsh();
    expect(status(page)).toBe('条件已齐备');
  });

  it('保存存档失败时保留原来的列表', async () => {
    await open(quick((command) => { if (command === 'swsh.saveSettings') throw new Error('磁盘已满'); }));
    await expect(saveSwshSaves({ active: '', saves: [] })).rejects.toThrow('磁盘已满');
    expect(getState().swsh).toMatchObject({ savesBusy: false, saves: { active: '1' } });
  });
});

describe('剑盾样例后端', () => {
  it('四种目标都能搜到结果，推进数从近到远，取消保留已得到的', async () => {
    vi.useFakeTimers();
    const events: Extract<BackendEvent, { type: 'swsh.search.progress' }>[] = [], sample = new SampleSwsh((event) => events.push(event as never));
    cleanups.push(() => sample.dispose());
    const ask = (patch: object) => ({
      ...SETTINGS.anchor, confirmed: undefined, start: 0, count: 100_000, profile: SAVE, kind: 'static', area: FORM.area, weather: FORM.weather, species: FORM.species, lead: null, recommended: [null, null, null, null], kos: 0,
      menuClose: { npcs: 0, holding: false }, rain: null, fly: null, filter: FORM.filter, ...patch,
    });
    const wild = { area: 'Bridge Field', weather: 'Raining', species: null };
    for (const patch of [{}, { kind: 'symbol', ...wild }, { kind: 'hidden', ...wild }, { kind: 'fishing', ...wild }]) {
      const { jobId } = await sample.request('swsh.search', { request: ask(patch) }) as { jobId: string };
      await vi.runAllTimersAsync();
      expect(events.at(-1)).toMatchObject({ jobId, done: true, cancelled: false, truncated: false });
      const { rows, total } = await sample.request('swsh.page', { jobId, offset: 0, limit: 200 }) as { rows: SwshRow[]; total: number };
      expect(total).toBeGreaterThan(0);
      expect(rows.every((item, i) => item.shiny !== 'none' && (!i || item.adv > rows[i - 1].adv))).toBe(true);
    }
    const { jobId } = await sample.request('swsh.search', { request: ask({ count: 1_000_000 }) }) as { jobId: string };
    await vi.advanceTimersByTimeAsync(100);
    await sample.request('swsh.cancelSearch', { jobId });
    expect(events.at(-1)).toMatchObject({ jobId, done: true, cancelled: true });
    await expect(sample.request('swsh.search', { request: ask({ weather: 'Hail' }) })).rejects.toThrow();
    await expect(sample.request('swsh.page', { jobId: 'gone', offset: 0, limit: 1 })).rejects.toMatchObject({ code: 'SEARCH_EXPIRED' });
  });
});
