import { Children, cloneElement, createElement, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Commands, PreflightItem, TidConfig } from '../contract/types';
import { clearFix, connectBackend, getState, type AppState, type TaskView } from '../store';
import preflight from '../../../crates/core_scenarios/tests/fixtures/sample-preflight.json';
import { TidPage } from './Tid';

// SPEC-22：沿用页面回归的轻量 Hook 替身，点击真实按钮并核对 IPC 次序和草稿状态。
type Slot = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({ index: 0, slots: [] as Slot[], effects: [] as Array<() => void> }));
const request = vi.hoisted(() => vi.fn());
const running = vi.hoisted(() => ({ task: null as AppState['task'] }));
vi.mock('react', async (load) => ({
  ...await load<typeof import('react')>(),
  useState: (initial: unknown) => {
    const slot = hooks.slots[hooks.index++] ??= { value: typeof initial === 'function' ? initial() : initial };
    return [slot.value, (next: unknown) => { slot.value = typeof next === 'function' ? next(slot.value) : next; }];
  },
  useRef: (current: unknown) => (hooks.slots[hooks.index++] ??= { value: { current } }).value,
  useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && deps.length === slot.deps?.length && deps.every((v, i) => Object.is(v, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.effects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
}));
vi.mock('../store', async (load) => {
  const store = await load<typeof import('../store')>();
  const state = { ...store.getState(), connected: true };
  return { ...store, useStore: (select: (s: AppState) => unknown) => select({ ...state, task: running.task }), api: () => ({ request }), toast: vi.fn() };
});
// 清单、启动检查和主按钮放在右侧栏里，测试里直接当作页面的内容。
vi.mock('../ui/handoff', async (load) => ({ ...await load<typeof import('../ui/handoff')>(), useSideSlot: () => ({}) }));
vi.mock('react-dom', async (load) => ({ ...await load<typeof import('react-dom')>(), createPortal: (children: ReactNode) => children }));

type Element = ReactElement<Record<string, any>>;
function render(slots: Slot[], component: () => ReactNode) {
  Object.assign(hooks, { index: 0, slots, effects: [] });
  const tree = component() as Element;
  hooks.effects.forEach((effect) => effect());
  return tree;
}
// 运行页的流程把各步结果、展开的步骤和报告放在属性里，查找时一并展开。停机报告卡的 `report` 是数据，不是界面。
const slotted = (props: Record<string, any>) => [props.active, props.report, props.count, props.facts, props.now, props.head, props.notice, props.delay, props.ended, props.tile, props.meta, props.lead, ...Object.values(props.results ?? {}) as ReactNode[]].filter((v) => typeof v !== 'object' || isValidElement(v) || Array.isArray(v));
function nodes(tree: ReactNode): Element[] {
  return Children.toArray(tree).flatMap((n) => isValidElement<Record<string, any>>(n) ? [n, ...nodes(n.props.children), ...slotted(n.props).flatMap(nodes)] : []);
}
const text = (tree: ReactNode): string => Children.toArray(tree).map((n) => isValidElement<{ children?: ReactNode }>(n) ? text(n.props.children) : String(n)).join('');
/** 展开页面。右侧栏、启动检查和号码池按所在位置各自保管 Hook，和真实挂载一致。舞台的宽高在浏览器里才量得到，这里给定值。 */
const PARTS = new Set(['StageSide', 'LaunchCheck', 'TidPool', 'NumberEntry']);
function open(component: () => ReactNode) {
  const root: Slot[] = [], parts = new Map<string, Slot[]>();
  const expand = (tree: ReactNode, at: string): ReactNode[] => Children.toArray(tree).map((node) => {
    if (!isValidElement<Record<string, any>>(node)) return node;
    const path = `${at}/${node.key}`, type = node.type;
    if (typeof type === 'function' && type.name === 'PoolStage') return createElement('x-part', { key: node.key }, ...expand(node.props.children({ w: 600, h: 500 }), path));
    if (typeof type !== 'function' || !PARTS.has(type.name)) return node.props.children === undefined ? node : cloneElement(node, {}, ...expand(node.props.children, path));
    const slots = parts.get(path) ?? [];
    parts.set(path, slots);
    return createElement('x-part', { key: node.key }, ...expand(render(slots, () => (type as (p: Element['props']) => ReactNode)(node.props)), path));
  });
  return () => nodes(expand(render(root, component), ''));
}

let disconnect: (() => void) | undefined;
beforeEach(() => { disconnect = connectBackend({ request, subscribe: () => () => {} }); });
afterEach(() => { disconnect?.(); running.task = null; request.mockReset(); vi.useRealTimers(); vi.unstubAllGlobals(); });

it('SPEC-22 启动只提交一次，拒绝时保留未保存草稿，主动保存和成功启动各自确认', async () => {
  vi.useFakeTimers();
  vi.stubGlobal('window', { setTimeout });
  const original: TidConfig = { targets: [123456], seedConfigId: 'id.json', range: 13, delay: 2,
    start: 'capture', loop: { kind: 'once' }, scripts: { naming: 'naming.ecs' } };
  let persisted = original;
  let accept = false;
  request.mockImplementation(async (command, payload) => {
    if (command === 'tid.getConfig') return persisted;
    if (command === 'config.listSeed' || command === 'scripts.list') return [];
    // 空池时按网关的真实回执列出缺项，其余情况条件齐备。
    if (command === 'tid.preflight') return { requestId: payload.requestId, configRevision: payload.configRevision, items: payload.config.targets.length ? [] : [preflight.targets] };
    if (command === 'tid.start' && !accept) throw new Error('模拟键盘接管失败');
    persisted = payload.config;
    if (command === 'tid.start') return { runId: 'accepted' };
  });
  const pageSlots: Slot[] = [];
  const page = () => render(pageSlots, TidPage);
  const view = open(() => { const { type, props } = page(); return (type as (p: Element['props']) => ReactNode)(props); });
  const button = (id: string) => view().find((n) => n.props['data-testid'] === id)!.props;
  page();
  await vi.advanceTimersByTimeAsync(0);
  // SPEC-22：真实空池回执应显示原因并提供两处补齐入口，补入目标后再按新修订提交。
  const empty = { ...original, targets: [] };
  page().props.setCfg(empty);
  view();
  await vi.advanceTimersByTimeAsync(150);
  expect(request).toHaveBeenCalledWith('tid.preflight', expect.objectContaining({ config: empty }));
  expect(button('tid-start').disabled).toBe(true);
  expect(view().find((n) => n.props.className === 'issue')?.props.children).toBe(preflight.targets.why);
  const fixes = view().filter((n) => n.type === 'button' && n.props.className.includes('fix'));
  expect(fixes).toHaveLength(2);
  for (const fix of fixes) {
    fix.props.onClick();
    expect(getState().fixRequest?.action).toEqual({ kind: 'addTarget' });
    clearFix();
  }
  expect(persisted).toEqual(original);
  for (const targets of [[456789], [456789, 123456]]) {
    const draft = { ...original, targets };
    page().props.setCfg(draft);
    button('tid-start');
    await vi.advanceTimersByTimeAsync(150);
    const start = button('tid-start');
    expect(start.disabled).toBe(false);
    request.mockClear();
    await start.onClick();
    expect(request.mock.calls).toEqual([['tid.start', { config: draft }]]);
    expect(persisted).toEqual(accept ? draft : original);
    expect(page().props.dirty).toBe(!accept);
    expect(page().props.cfg).toEqual(draft);
    if (!accept) {
      request.mockClear();
      button('tid-save').onClick();
      await vi.advanceTimersByTimeAsync(0);
      expect(request.mock.calls).toEqual([['tid.saveConfig', { config: draft }]]);
      expect(page().props.dirty).toBe(false);
      accept = true;
    }
  }
});

// SPEC-22：目标池只由玩家明确的操作改变。新号码须按回车才加入，键入到一半去点别处时文字留着；
// 就地改写已有号码时离开即收下，Esc 还原。原反例：键入 12 后点「开始」，失焦把 000012 加进目标池，启动随之被挡下。
it.each([0, 11, 42, 20261227])('属性：键入到一半去点「开始」，提交的仍是玩家确认过的目标池 seed=%i', async (seed) => {
  vi.useFakeTimers();
  vi.stubGlobal('window', { setTimeout });
  vi.stubGlobal('document', { activeElement: null });
  const original: TidConfig = { targets: [123456, 7], seedConfigId: 'id.json', range: 13, delay: 2, start: 'capture', loop: { kind: 'once' }, scripts: { naming: 'naming.ecs' } };
  request.mockImplementation(async (command, payload) => {
    if (command === 'tid.getConfig') return original;
    if (command === 'config.listSeed' || command === 'scripts.list') return [];
    if (command === 'tid.preflight') return { requestId: payload.requestId, configRevision: payload.configRevision, items: [] };
    if (command === 'tid.start') return { runId: 'accepted' };
  });
  const pageSlots: Slot[] = [], page = () => render(pageSlots, TidPage);
  page();
  await vi.advanceTimersByTimeAsync(0);
  page().props.setCfg(original);
  const view = open(() => { const { type, props } = page(); return (type as (p: Element['props']) => ReactNode)(props); });
  const inputs = () => view().filter((n) => n.type === 'input' && n.props.className === 'num');
  const entry = () => inputs().find((n) => n.props['data-testid'] === 'tid-input')!.props;
  const rewrite = () => inputs().find((n) => n.props['data-testid'] !== 'tid-input')?.props;
  const type = (input: Record<string, any>, value: string) => input.onChange({ target: { value } });
  const key = (input: Record<string, any>, name: string) => input.onKeyDown({ key: name, nativeEvent: {}, preventDefault: () => {} });
  const blur = (input: Record<string, any>) => input.onBlur({ currentTarget: {} });

  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  let pool = [...original.targets], typed = '', edit: { was: number; text: string } | undefined;
  type(entry(), '');
  const commit = () => {
    if (!edit) return;
    const { was, text: next } = edit;
    if (next !== '' && !pool.includes(+next)) pool = pool.map((t) => (t === was ? +next : t));
    edit = undefined;
  };
  const steps = seed ? 120 : 2;
  for (let round = 0; round < steps; round += 1) {
    // 种子 0 重放原反例：键入 12，随即离开输入框。
    const op = seed ? n(8) : round, ctx = `第 ${round} 步 操作 ${op}`;
    if (op === 0) { typed = seed ? String(n(10 ** (1 + n(6)))) : '12'; type(entry(), typed); }
    if (op === 1) blur(entry());
    if (op === 2) { key(entry(), 'Enter'); if (typed && !pool.includes(+typed)) { pool.push(+typed); typed = ''; } }
    if (op === 3) { key(entry(), 'Escape'); typed = ''; }
    if (op === 4 && pool.length) {
      const at = n(pool.length);
      // 点另一行之前，正在改写的那一行先失去焦点。
      if (edit) { blur(rewrite()!); commit(); }
      view().filter((node) => node.props.className === 'tid-no')[at].props.onClick();
      edit = { was: pool[at], text: String(pool[at]) };
    }
    if (op === 5 && edit) { edit.text = String(n(10 ** (1 + n(6)))); type(rewrite()!, edit.text); }
    if (op === 6 && edit) { if (n(2)) key(rewrite()!, 'Enter'); else blur(rewrite()!); commit(); }
    if (op === 7 && edit) { key(rewrite()!, 'Escape'); edit = undefined; }
    expect(page().props.cfg.targets, ctx).toEqual(pool);
    expect(entry().value, ctx).toBe(typed);
    expect(rewrite()?.value, ctx).toBe(edit?.text);
  }
  if (edit) { blur(rewrite()!); commit(); }
  view();
  await vi.advanceTimersByTimeAsync(150);
  // 真去点「开始」：先是输入框失焦，再是按钮。失焦不能改动目标池，否则启动条件须重新检查，这一下就点空了。
  type(entry(), '12');
  blur(entry());
  const start = view().find((node) => node.props['data-testid'] === 'tid-start')!.props;
  expect(start.disabled).toBe(false);
  request.mockClear();
  await start.onClick();
  expect(request.mock.calls).toEqual([['tid.start', { config: { ...original, targets: pool } }]]);
  expect(entry().value).toBe('12');
});

// SPEC-22：Seed 1111111122222222 / 3333333344444444，目标池 [905180]、Delay 8190。
// 搜索到 2,000,000 时首次命中 Adv 8193，行表只保留 Adv 0–8191 和锁定行，锁定行偏移为 8192。
const hit = { adv: 8193, display: 905180, tid: 64988, sid: 3797, tsv: 3888, elapsedMs: null };
function tidTask(runId: string, round: number, lockedAdv = hit.adv): TaskView {
  return { runId, round, kind: 'tid', status: 'running', phase: 'waitTrigger', phaseLabel: '等待取名帧',
    startPoint: 'capture', loop: { kind: 'once' }, startedAt: 1, phaseSince: 1, timeline: [], history: [], tidMatches: [lockedAdv],
    summary: { runId, round, kind: 'tid', startedAt: 1, outcome: 'running', lockedAdv, seed0: '1111111122222222', seed1: '3333333344444444',
      frozen: { delay: Math.min(8190, lockedAdv), species: 0, strategy: 'fixed', scriptWaitFrames: 0 }, candidateCount: 1, warnings: [], researchCount: 0 } };
}
function targetCard(rows: (query: Commands['tid.rows']['req']) => Promise<Commands['tid.rows']['res']>) {
  request.mockImplementation(async (command, payload) => command === 'tid.rows' ? rows(payload) : undefined);
  const { type, props } = render([], TidPage);
  const slots: Slot[] = [];
  return () => nodes(render(slots, () => (type as (p: Element['props']) => ReactNode)(props)))
    .find((node) => node.props['data-testid'] === 'tid-target')?.props.children;
}

// SPEC-14：运行页可能已等了整段捕获时间。首份进度立即按采样时刻展示，归零后不能改写原预计到达时间。
it('等待页迟激活时立即显示剩余时间，跨日仍保留取名预计到达时刻', () => {
  const at = new Date(2026, 0, 1, 23, 59, 58, 800).getTime();
  vi.useFakeTimers({ now: at - 60_000 });
  request.mockResolvedValue({ total: 0, rows: [] });
  const task = running.task = tidTask('eta', 1);
  const { type, props } = render([], TidPage);
  const slots: Slot[] = [];
  const card = (id: string) => nodes(render(slots, () => (type as (p: Element['props']) => ReactNode)(props))).find((n) => n.props['data-testid'] === id)!;
  const countdown = () => text(card('countdown').props.children);
  const arrival = () => card('arrive').props.title;
  expect(card('countdown')).toBeUndefined();
  vi.advanceTimersByTime(60_400);
  task.progress = { runId: 'eta', round: 1, at, receivedAt: Date.now(), waitStartAdv: 2, baseAdv: 0, currentAdv: 2,
    triggerAdv: 3, targetAdv: hit.adv, etaMs: 900 };
  expect.soft(countdown()).toBe('00:00.5');
  expect.soft(arrival()).toBe('2026.01.01 23:59:59');
  vi.advanceTimersByTime(2_000);
  expect(countdown()).toBe('00:00.0');
  expect(arrival()).toBe('2026.01.01 23:59:59');
});

// SPEC-22：停在搜索时没有锁定行，玩家要靠这一轮的 ID 表核对为什么没有可达目标。运行中的结果区停机后不再显示，入口要另有一处。
it('属性：SPEC-22 生成过 ID 表的一轮，运行中、停机后和本轮详情里都能打开它，没有生成时不给入口', () => {
  request.mockResolvedValue({ total: 0, rows: [] });
  for (const status of ['running', 'stopped'] as const) for (const locked of [true, false]) for (const matches of [undefined, [], [hit.adv], [2, 900, hit.adv]]) {
    const at = `${status} ${locked ? '已锁定' : '未锁定'} ${matches?.length ?? '无表'}`;
    const task = running.task = { ...tidTask('table', 3), status, tidMatches: matches };
    if (!locked) task.summary = { ...task.summary!, lockedAdv: undefined };
    if (status === 'stopped') task.report = { runId: 'table', round: 3, code: 'noCandidate', outcome: 'noCandidate', title: '未找到可达的目标号码', detail: '', phase: 'search', suggestions: [], candidateIds: [], evidence: [] };
    const { type, props } = render([], TidPage);
    const slots: Slot[] = [];
    const view = () => nodes(render(slots, () => (type as (p: Element['props']) => ReactNode)(props)));
    const byId = (tree: Element[], id: string) => tree.find((n) => n.props['data-testid'] === id);
    // 舞台在停机后换成报告和小结，结果区、大数字和页脚都不再显示。
    const shown = () => { const p = view().find((n) => typeof n.type === 'function' && n.type.name === 'RunBeads')!.props; return (status === 'stopped' ? [p.head, p.report, p.ended] : [p.head, p.facts, p.now, p.delay]).flatMap(nodes); };
    expect(!!byId(shown(), 'round-table'), at).toBe(!!matches);
    // 停机后也能去看配置和独立 ID 表。原反例：停机后只剩「返回配置」，点下去本轮结果随之收起。
    for (const id of ['to-config', 'to-table']) expect(!!byId(shown(), id), `${at} ${id}`).toBe(true);
    byId(shown(), 'run-detail')!.props.onClick();
    const flow = view().find((n) => typeof n.type === 'function' && n.type.name === 'RunFlow')!;
    expect(!!byId(nodes(flow.props.results.search), 'round-table'), `${at} 详情`).toBe(!!matches);
    if (!matches) continue;
    const table = () => view().find((n) => n.props.className === 'tid-modal');
    expect(table(), at).toBeUndefined();
    byId(shown(), 'round-table')!.props.onClick();
    expect(table()?.props.title, at).toBe('第 3 轮的 ID 表');
  }
});

it('SPEC-22 范围 200 万的稀疏运行表按锁定 Adv 找实际偏移，运行卡显示该号码', async () => {
  running.task = tidTask('sparse', 1);
  const target = targetCard(async ({ targetAdv, offset, limit }) => ({ total: 8193,
    rows: offset === 8192 && limit ? [hit] : [], foundIndex: targetAdv === 8193 ? 8192 : undefined }));
  target();
  await vi.waitFor(() => expect(target()).toBe('905180'));
  expect(request).toHaveBeenCalledWith('tid.rows', expect.objectContaining({ runId: 'sparse', round: 1, targetAdv: 8193, onlyTargets: false }));
  expect(request).toHaveBeenCalledWith('tid.rows', expect.objectContaining({ runId: 'sparse', round: 1, offset: 8192, limit: 1, onlyTargets: false }));
});

it.each([0, 8191, 8192, 1_999_999])('SPEC-22 密集表 Adv %i 直接读取并核对目标，无须全表定位', async (adv) => {
  running.task = tidTask('dense', 1, adv);
  const target = targetCard(async ({ offset }) => ({ total: adv + 1, rows: [{ ...hit, adv: offset, display: 7 }] }));
  target();
  await vi.waitFor(() => expect(target()).toBe('000007'));
  expect(request.mock.calls.filter(([command]) => command === 'tid.rows')).toEqual([
    ['tid.rows', { runId: 'dense', round: 1, offset: adv, limit: 1, onlyTargets: false }],
  ]);
});

it.each(['零偏移', '缺失', '错行', '失败'])('SPEC-22 目标定位返回%s时只接受锁定 Adv 对应的行', async (result) => {
  running.task = tidTask('fallback', 1);
  const target = targetCard(async ({ targetAdv, offset }) => {
    if (targetAdv !== undefined) {
      if (result === '失败') throw new Error('定位失败');
      return { total: 1, rows: [], foundIndex: result === '缺失' ? undefined : 0 };
    }
    return { total: 1, rows: offset === 0 ? [{ ...hit, adv: result === '错行' ? hit.adv - 1 : hit.adv }] : [] };
  });
  target();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(target()).toBe(result === '零偏移' ? '905180' : undefined);
});

it.each(['任务', '轮次', '锁定帧'])('SPEC-22 切换%s首帧隐藏旧号码，忽略上一次定位的迟到回执', async (change) => {
  let finish!: (result: Commands['tid.rows']['res']) => void;
  running.task = tidTask('old', 1);
  const target = targetCard(async ({ runId, round, targetAdv, offset }) => {
    if (targetAdv !== undefined) return new Promise((resolve) => { finish = resolve; });
    if (runId === 'old' && round === 1) return { total: 8194, rows: [hit] };
    // 第二个任务的直读偏移上恰好有别的行。只接受 Adv 一致的行，定位回执不能跨轮触发补读。
    if (runId !== 'last') return { total: 8194, rows: [{ ...hit, adv: offset + 1 }] };
    return { total: 8194, rows: [{ ...hit, display: 123 }] };
  });
  target();
  await vi.waitFor(() => expect(target()).toBe('905180'));
  running.task = change === '任务' ? tidTask('new', 1) : change === '轮次' ? tidTask('old', 2) : tidTask('old', 1, 8194);
  expect(target()).toBeUndefined();
  await vi.waitFor(() => expect(finish).toBeTypeOf('function'));
  running.task = tidTask('last', 1);
  target();
  await vi.waitFor(() => expect(target()).toBe('000123'));
  const before = request.mock.calls.length;
  finish({ total: 8194, rows: [], foundIndex: 8192 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(request).toHaveBeenCalledTimes(before);
  expect(target()).toBe('000123');
});

it.each(['宽度', '高度'].flatMap((axis) => [true, false].map((scriptMissing) => ({ axis, scriptMissing }))))(
  'SPEC-15 启动条件直接显示模板$axis超出 1 像素的原因，脚本同时缺失 $scriptMissing', async ({ axis, scriptMissing }) => {
    vi.useFakeTimers();
    vi.stubGlobal('window', { setTimeout });
    const why = `眼睛模板的${axis}（16 像素）大于眼睛范围的${axis}（15 像素）`;
    const items: PreflightItem[] = [
      { id: 'video', label: '视频源', group: 'device', required: true, status: 'ok', why: '视频源未就绪，或已更换' },
      { id: 'seedConfig', label: '测种配置', group: 'seed', required: true, status: 'missing', why },
    ];
    if (scriptMissing) items.push({ id: 'tidNaming', label: '取名脚本', group: 'script', required: true, status: 'missing',
      why: '脚本未选定或无法编译', detail: '脚本第一行无效' });
    const config: TidConfig = { targets: [1], seedConfigId: 'id.json', range: 0, delay: 0,
      start: 'capture', loop: { kind: 'once' }, scripts: { naming: 'naming.ecs' } };
    request.mockImplementation(async (command, payload) => command === 'tid.getConfig' ? config
      : command === 'config.listSeed' || command === 'scripts.list' ? [] : { requestId: payload.requestId, configRevision: payload.configRevision, items });
    const pageSlots: Slot[] = [];
    const page = () => render(pageSlots, TidPage);
    page();
    await vi.advanceTimersByTimeAsync(0);
    const { type, props } = page();
    const view = open(() => (type as (p: Element['props']) => ReactNode)(props));
    view();
    await vi.advanceTimersByTimeAsync(150);
    const tree = view();
    const details = tree.filter((node) => node.props.className === 'check')
      .map((row) => nodes(row).find((node) => node.type === 'small')!.props);
    // 待补齐的排在前面。已就绪的视频源不能再写出未就绪时的原因。
    expect(details[0]).toMatchObject({ children: why, title: why, className: 'issue' });
    if (scriptMissing) expect(details[1]).toMatchObject({ children: '脚本第一行无效', title: '脚本第一行无效', className: 'issue' });
    expect(details).toHaveLength(items.length);
    expect(details.at(-1)!.className).toBeUndefined();
    expect(details.at(-1)!.children).not.toContain('未就绪');
    expect(tree.find((node) => node.props['data-testid'] === 'tid-start')?.props.disabled).toBe(true);
  },
);

// SPEC-24/36：读到的 ID 与目标不符时不能显示成功，并照任务报告写明 delay 应改为多少。脚本取名没有读数，仍请玩家核对。
it.each([
  { readTid: 905180, tone: 'good', title: '号码与目标一致' },
  { readTid: 481871, tone: 'warn', title: '号码与目标不符' },
  { readTid: null, tone: 'good', title: '取名脚本已执行完毕' },
])('SPEC-36 取名结果页按读到的 ID $readTid 显示 $title', ({ readTid, tone, title }) => {
  const detail = '该号码位于 Adv 8190，请将 delay 改为 115。';
  running.task = { ...tidTask('named', 1), status: 'stopped', phase: 'naming',
    naming: { runId: 'named', round: 1, status: 'done', targetTid: 905180, targetAdv: 8193, triggerAdv: 8075, actualAdv: 8075, waitedMs: 1, readTid },
    report: { runId: 'named', round: 1, phase: 'naming', code: 'completed', outcome: 'named', title, detail, inputsStopped: true, evidence: [], candidateIds: [], suggestions: [] } } as TaskView;
  request.mockResolvedValue({ total: 0, rows: [] });
  const { type, props } = render([], TidPage);
  const view = nodes(render([], () => (type as (p: Element['props']) => ReactNode)(props)));
  const card = view.find((n) => n.props['data-testid'] === 'naming-result')!;
  expect(card.props.className).toBe(`report ${tone}`);
  expect(text(card)).toContain(title);
  expect(text(card).includes(detail)).toBe(readTid !== null);
  expect(view.find((n) => n.props['data-testid'] === 'read-tid')?.props.children).toBe(readTid === null ? undefined : String(readTid));
});

// SPEC-36：会自动重开的组合要在开始前就写明，会删除存档的另行写明，不会的不写。
it.each([
  ['script', undefined, undefined, 'infinite', '删除本轮存档'],
  ['script', undefined, undefined, 'once', null],
  ['script', 'seed.ecs', undefined, 'infinite', null],
  ['script', undefined, 'naming.ecs', 'infinite', '错过触发时自动重开'],
  ['capture', undefined, undefined, 'infinite', null],
] as const)('SPEC-36 起点 %s、测种脚本 %s、取名脚本 %s、轮次 %s 时的重开提示：%s', async (start, seed, naming, kind, shown) => {
  vi.useFakeTimers();
  vi.stubGlobal('window', { setTimeout });
  vi.stubGlobal('document', { addEventListener: () => {}, removeEventListener: () => {}, activeElement: null });
  const original: TidConfig = { targets: [1], seedConfigId: 'id.json', range: 0, delay: 0, start, loop: { kind }, scripts: { seed, naming } };
  request.mockImplementation(async (command, payload) => command === 'tid.getConfig' ? original
    : command === 'config.listSeed' || command === 'scripts.list' ? []
      : { requestId: payload.requestId, configRevision: payload.configRevision, items: [] });
  const pageSlots: Slot[] = [];
  const page = () => render(pageSlots, TidPage);
  const view = open(() => { const { type, props } = page(); return (type as (p: Element['props']) => ReactNode)(props); });
  page();
  await vi.advanceTimersByTimeAsync(0);
  // 页面草稿在模块里跨用例保留，先换成本例的配置。
  page().props.setCfg(original);
  const note = view().find((n) => n.props['data-testid'] === 'tid-reopen-note');
  expect(note?.props.children ?? null).toEqual(shown && expect.stringContaining(shown));
  // 使用取名脚本时不删存档，不能写成会删。
  if (naming) expect(note?.props.children).not.toContain('存档');
});

// SPEC-37：命中后接着刷御三家要靠程序读出的 ID，脚本取名没有读数，不给开关。御三家没就绪时不能启动，并写明要去哪里补。
it.each([[true, true], [true, false], [false, false]])('SPEC-37 内置取名 %s、御三家已就绪 %s 时的接续开关与启动条件', async (naming, ready) => {
  vi.useFakeTimers();
  vi.stubGlobal('window', { setTimeout });
  vi.stubGlobal('document', { addEventListener: () => {}, removeEventListener: () => {}, activeElement: null });
  const why = '请先在自动定点选定御三家，并打开「御三家全自动」';
  const original: TidConfig = { targets: [1], seedConfigId: 'id.json', range: 0, delay: 0, start: 'capture', loop: { kind: 'once' },
    scripts: naming ? {} : { naming: 'naming.ecs' } };
  request.mockImplementation(async (command, payload) => command === 'tid.getConfig' ? original
    : command === 'config.listSeed' || command === 'scripts.list' ? []
      : { requestId: payload.requestId, configRevision: payload.configRevision, items: payload.config.starterAfter && !ready
        ? [{ id: 'starterAfter', label: '御三家', group: 'config', required: true, status: 'missing', why }] : [] });
  const pageSlots: Slot[] = [];
  const page = () => render(pageSlots, TidPage);
  const view = open(() => { const { type, props } = page(); return (type as (p: Element['props']) => ReactNode)(props); });
  const byId = (id: string) => view().find((n) => n.props['data-testid'] === id);
  page();
  await vi.advanceTimersByTimeAsync(0);
  // 页面草稿在模块里跨用例保留，先换成本例的配置。
  page().props.setCfg(original);
  view().find((n) => n.props['data-tour'] === 'tid-item-more')!.props.onClick({ detail: 1 });
  view();
  expect(!!byId('tid-starter-after')).toBe(naming);
  if (!naming) return;
  expect(byId('tid-starter-after')!.props.checked).toBe(false);
  byId('tid-starter-after')!.props.onChange({ target: { checked: true } });
  view();
  await vi.advanceTimersByTimeAsync(150);
  expect(request).toHaveBeenLastCalledWith('tid.preflight', expect.objectContaining({ config: { ...original, starterAfter: true } }));
  expect(byId('tid-starter-after')!.props.checked).toBe(true);
  expect(byId('tid-start')!.props.disabled).toBe(!ready);
  expect(view().some((n) => n.type === 'p' && text(n) === why)).toBe(!ready);
});
