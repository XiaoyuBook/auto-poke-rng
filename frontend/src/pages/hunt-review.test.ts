import { Children, cloneElement, createElement, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { BackendEvent, Commands, HuntConfig, PreflightItem, RoundSummary, SeedConfig, TidConfig } from '../contract/types';
import preflight from '../../../crates/core_scenarios/tests/fixtures/sample-preflight.json';
import { SampleBackend } from '../sample/backend';
import { beginSeedEdit, cancelSeedEdit, connectBackend, getState, missingRequired, navigate, saveSaves, saveSeedEdit, setState, updateSeedEdit } from '../store';
import { DEFAULT_SAVES } from '../lib/saves';
import { SeedEditCard } from '../ui/SeedConfigEditor';
import { SeedPick } from '../ui/SeedPick';
import { SavesModal } from '../ui/Saves';
import { NumInput, Seg } from '../ui/common';
import { SearchMulti, SearchSelect } from '../ui/SearchSelect';
import { RULE_TEXT, emptyGroup, fixedReason, normalizeTargetFilter } from '../lib/target';
import { SPECIES, isStarter, spName } from '../data/game';
import { OUTCOME } from '../ui/RunFlow';
import { HuntConfigView, HuntPage, HuntRun, runChanges } from './Hunt';
import { TargetPanel } from './HuntTarget';
import { SpeciesPicker } from '../ui/SpeciesPicker';
import { applyHuntDelayUpdates, huntDelayUpdates } from '../lib/hunt';
import { editSeedDraft } from '../lib/seed-drafts';
import { HuntDelayModal } from './HuntDelayModal';
import { SeedParams, cleanSeed } from './HuntStage';
import { RecordsPage } from './Records';
import { TidPage } from './Tid';
import { CapturePage } from './Tools';

// 与页面现有测试一致，驱动真实 JSX 事件与预览请求，无需另加浏览器依赖。
type Hook = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({ index: 0, slots: [] as Hook[], effects: [] as Array<() => void> }));
const eyePreview = vi.hoisted(() => vi.fn());
vi.mock('react', async (load) => ({
  ...await load<typeof import('react')>(),
  useCallback: (fn: unknown) => fn,
  useState: (initial: unknown) => {
    const slot = hooks.slots[hooks.index++] ??= { value: typeof initial === 'function' ? initial() : initial };
    return [slot.value, (next: unknown) => { slot.value = typeof next === 'function' ? next(slot.value) : next; }];
  },
  useRef: (current: unknown) => (hooks.slots[hooks.index++] ??= { value: { current } }).value,
  useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && deps.length === slot.deps?.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.effects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
  useMemo: (compute: () => unknown, deps: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (!slot.deps || deps.length !== slot.deps.length || deps.some((dep, i) => !Object.is(dep, slot.deps?.[i]))) {
      slot.value = compute();
      slot.deps = deps;
    }
    return slot.value;
  },
}));
vi.mock('../store', async (load) => {
  const store = await load<typeof import('../store')>();
  return { ...store, useEyePreview: eyePreview, useStore: (select: (state: ReturnType<typeof store.getState>) => unknown) => select(store.getState()) };
});
// 清单和启动按钮放在右侧栏里，测试里直接当作舞台的内容。
vi.mock('../ui/handoff', async (load) => ({ ...await load<typeof import('../ui/handoff')>(), useSideSlot: () => ({}) }));
vi.mock('react-dom', async (load) => ({ ...await load<typeof import('react-dom')>(), createPortal: (children: ReactNode) => children }));

function mount(fn: () => ReactNode) {
  const slots: Hook[] = [];
  const render = () => {
    const parent = { ...hooks };
    Object.assign(hooks, { index: 0, slots, effects: [] });
    try {
      const tree = fn();
      hooks.effects.forEach((effect) => effect());
      return tree;
    } finally {
      Object.assign(hooks, parent);
    }
  };
  // 切换子页或换一项时 React 会卸载整张编辑卡，再次展示时重新创建 Hook。
  return Object.assign(render, { unmount: () => slots.splice(0).forEach((slot) => slot.cleanup?.()) });
}

type Node = ReactElement<Record<string, any>>;
// 运行页的流程把各步结果、展开的步骤和报告放在属性里，查找时一并展开。
const slotted = (props: Record<string, any>) => [props.active, props.report, props.count, props.facts, props.tile, props.meta, props.lead, props.head, props.notice, props.now, isValidElement(props.delay) && props.delay, props.optsEl, props.statusEl, props.startEl, props.modals, ...Object.values(props.results ?? {}) as ReactNode[]];
function nodes(tree: ReactNode): Node[] {
  return Children.toArray(tree).flatMap((node) => isValidElement<Record<string, any>>(node) ? [node, ...nodes(node.props.children), ...slotted(node.props).flatMap(nodes)] : []);
}
const find = (tree: ReactNode, name: string) => nodes(tree).find((node) => node.props['data-testid'] === name)!;
const text = (tree: ReactNode): string => Children.toArray(tree).map((node) => isValidElement<{ children?: ReactNode }>(node) ? text(node.props.children) : String(node)).join('');
const button = (tree: ReactNode, name: string) => nodes(tree).find((node) => node.type === 'button' && text(node.props.children) === name)!;
// 配置页的内容按所在位置展开，每个子组件各自保管 Hook。点哪一项就只出现哪一项，和页面上看到的一样。
const PARTS = new Set(['HuntStage', 'StageSide', 'LaunchCheck', 'EyeStage', 'ScriptStage', 'SlotString', 'ScriptFiles', 'LoadError', 'TransitionPart', 'TimingStage', 'SeedStage', 'SyncRow', 'Sentence', 'SeedPick', 'SeedMatch', 'SeedParams', 'TargetPanel']);
const stubDocument = () => Object.assign(new EventTarget(), { querySelector: () => null, body: {} });
interface Part { node: Node; draw: ReturnType<typeof mount> }
function openStage(props: () => Parameters<typeof HuntConfigView>[0]) {
  vi.stubGlobal('document', stubDocument());
  const root = mount(() => HuntConfigView(props()));
  const parts = new Map<string, Part>();
  const expand = (tree: ReactNode, at: string, seen: Set<string>): ReactNode[] => Children.toArray(tree).map((node) => {
    if (!isValidElement<Record<string, any>>(node)) return node;
    const path = `${at}/${node.key}`;
    if (typeof node.type !== 'function' || !PARTS.has(node.type.name)) return node.props.children === undefined ? node : cloneElement(node, {}, ...expand(node.props.children, path, seen));
    const id = path + node.type.name, part: Part = parts.get(id) ?? { node, draw: mount((): ReactNode => (part.node.type as (p: Node['props']) => ReactNode)(part.node.props)) };
    part.node = node;
    parts.set(id, part);
    seen.add(id);
    return createElement('x-part', { key: node.key }, ...expand(part.draw(), id, seen));
  });
  const render = () => {
    const seen = new Set<string>(), tree = expand(root(), '', seen);
    for (const [id, part] of parts) if (!seen.has(id)) { part.draw.unmount(); parts.delete(id); }
    return tree;
  };
  // 点击后的状态要经过页面、舞台和子组件几层才落到界面上。
  const view = () => { render(); render(); return render(); };
  /** 点清单里的一项，再点一次会收起。 */
  const go = (topic: string) => { nodes(find(view(), 'stage-list')).find((node) => node.type === 'button' && node.props['data-topic'] === topic)!.props.onClick({ detail: 1 }); return view(); };
  return Object.assign(view, { go, slot: (name: string) => { nodes(view()).find((node) => node.props['data-slot'] === name)!.props.onClick(); return view(); } });
}
const listed = (tree: ReactNode, topic: string) => nodes(find(tree, 'stage-list')).find((node) => node.props['data-topic'] === topic)!;
const pickOf = (tree: ReactNode, testId: string) => nodes(tree).find((node) => node.type === SearchSelect && node.props.testId === testId)!;
const initial = getState();
let disconnect: (() => void) | undefined;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('Image', class {});
  vi.stubGlobal('document', stubDocument());
  vi.stubGlobal('window', { setTimeout, setInterval });
});
afterEach(() => {
  disconnect?.();
  disconnect = undefined;
  setState(() => initial);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function settle<T>(promise: Promise<T>) {
  await vi.advanceTimersByTimeAsync(160);
  return promise;
}

function readyHunt(backend: SampleBackend): HuntConfig {
  return { ...backend.hunt, loop: { kind: 'once' }, scripts: { ...backend.hunt.scripts, shiny: '阿尔宙斯.txt', reverse: null } };
}

// 回放网关检查项时保留页面发出的请求号与草稿修订号，其他操作仍通过样例公开接口。
function replayHuntChecks(backend: SampleBackend, checks: (config: HuntConfig) => PreflightItem[]) {
  const request = backend.request.bind(backend);
  vi.spyOn(backend, 'request').mockImplementation(async (command, payload) => {
    if (command !== 'hunt.preflight') return request(command, payload);
    const { config, requestId, configRevision } = payload as Commands['hunt.preflight']['req'];
    return { requestId, configRevision, items: checks(config) };
  });
}

// SPEC-03/05/10：实际执行输入控件的失焦提交。既要能输入原版允许的值，也不能只点一下就改写旧档。
it.each([
  { original: [900000, 2, 1], edited: [0, 11, 6] },
  { original: [900000, 2, 1], edited: [1000000, 2147483647, 2147483647] },
  { original: [1001000, 11, 6], edited: [1001000, 11, 6] },
  { original: [0, 0, 0], edited: [0, 0, 0] },
])('校正与补救按原版范围编辑和保留已有值 $edited', ({ original, edited }) => {
  const cfg = readyHunt(new SampleBackend());
  cfg.correction = { maxAdv: original[0], attempts: original[1], onFail: 'reseed', reseedAttempts: original[2] };
  const setCfg = vi.fn();
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
  view.go('more');
  nodes(view()).find((node) => node.type === 'button' && text(node).startsWith('上限 '))!.props.onClick();
  const dialog = nodes(view()).find(({ props }) => props.cfg === cfg && props.onClose && props.onChange)!;
  const render = mount(() => (dialog.type as (props: Node['props']) => ReactNode)(dialog.props));
  for (const [index, value] of edited.entries()) {
    const field = nodes(render()).filter(({ type }) => type === NumInput)[index];
    const control = mount(() => NumInput(field.props as Parameters<typeof NumInput>[0]));
    const input = () => nodes(control()).find(({ type }) => type === 'input')!.props;
    if (value !== original[index]) input().onChange({ target: { value: String(value) } });
    input().onBlur({});
  }
  expect(setCfg).not.toHaveBeenCalled();
  button((render() as Node).props.footer, '确定').props.onClick();
  expect(setCfg.mock.calls[0][0].correction).toEqual({ maxAdv: edited[0], attempts: edited[1], onFail: 'reseed', reseedAttempts: edited[2] });
});

// SPEC-15：正式网关只在 why 中返回尺寸差。一个或多个缺项时，具体原因都要出现在对应行。
it.each(['宽度', '高度'].flatMap((axis) => [true, false].map((more) => ({ axis, more }))))(
  '启动检查显示模板$axis超出 1 像素，同时缺少脚本 $more', async ({ axis, more }) => {
    const backend = new SampleBackend();
    disconnect = connectBackend(backend);
    setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
    const cfg = readyHunt(backend);
    const why = `眼睛模板的${axis}（16 像素）大于眼睛范围的${axis}（15 像素）`;
    const checks: PreflightItem[] = [
      { id: 'video', label: '视频源', group: 'device', required: true, status: 'ok', why: '视频源未就绪，或已更换' },
      { id: 'seedConfig', label: '测种配置', group: 'seed', required: true, status: 'missing', why,
        fix: { kind: 'editSeedConfig', configId: cfg.seedConfigId } },
    ];
    if (more) checks.push({ id: 'shiny', label: '撞闪脚本', group: 'script', required: true, status: 'missing', why: '脚本未选定或无法编译', detail: '脚本第一行无效' });
    replayHuntChecks(backend, () => checks);
    const view = openStage(() => ({ cfg, savedConfig: cfg, dirty: false, setCfg: vi.fn(), applySaved: vi.fn() }));
    view();
    await vi.advanceTimersByTimeAsync(300);
    const tree = view();
    const panel = find(tree, 'preflight');
    expect(text(panel)).toContain(why);
    expect(text(panel)).not.toContain('视频源未就绪');
    if (more) expect(text(panel)).toContain('脚本第一行无效');
    expect(text(find(tree, 'blocker'))).not.toContain(why);
    expect(nodes(panel).find((node) => node.props['data-fix'] === 'seedConfig')?.props.children).toBe('补齐');
    expect(find(tree, 'start').props.disabled).toBe(true);
  });

// SPEC-03/05/19：缺撞闪和已移走的脚本均能从两处补齐。补齐时直接翻到对应的那个脚本，收起后再点另一处仍会翻过去。
it.each(['shiny', 'transition', 'escape'] as const)('从两个入口重复补齐 %s 脚本', async (slot) => {
  const backend = new SampleBackend();
  const row = preflight[slot];
  replayHuntChecks(backend, () => [row as PreflightItem]);
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
  const cfg = readyHunt(backend);
  cfg.escapeContinue = true;
  cfg.scripts[slot] = slot === 'shiny' ? null : '已移走.txt';
  const setCfg = vi.fn();
  const view = openStage(() => ({ cfg, savedConfig: cfg, dirty: false, setCfg, applySaved: vi.fn() }));
  view();
  await vi.advanceTimersByTimeAsync(300);
  expect(text(find(view(), 'preflight'))).toContain('detail' in row ? row.detail : row.why);
  expect(text(find(view(), 'blocker'))).toContain(row.label);
  expect(find(view(), 'start').props.disabled).toBe(true);
  for (const entry of ['row', 'blocker']) {
    expect(find(view(), 'stage-scripts')).toBeUndefined();
    const fix = entry === 'row' ? nodes(view()).find((node) => node.props['data-fix'] === slot)! : find(view(), 'blocker-fix');
    fix.props.onClick();
    const at = nodes(find(view(), 'stage-scripts')).filter((node) => node.props['aria-current'] === true);
    expect(at.map(({ props }) => props['data-slot'])).toEqual([slot]);
    expect(at[0].props.className).toContain('bad');
    expect(getState().fixRequest).toBeNull();
    find(view(), 'stage-home').props.onClick();
  }
  expect(setCfg).not.toHaveBeenCalled();
});

// SPEC-09：托管沿用普通策略时两桶估值仍不同。跨窗口的固定值更新也要优先于挂载时读到的策略。
it.each([387, 390, 393].flatMap((species) => (['fixed', 'last'] as const).map((strategy) => ({ species, strategy }))))(
  '下轮预计从冻结值起步并跟随本桶的更新 $species / $strategy', async ({ species, strategy }) => {
    let emit!: (event: BackendEvent) => void;
    disconnect = connectBackend({ request: async () => undefined as never, subscribe(fn) { emit = fn; return () => {}; } });
    const cfg = readyHunt(new SampleBackend());
    const delay = strategy === 'last' ? 71 : 72;
    cfg.target = { ...cfg.target, species };
    cfg.delaysBySpecies = { [species]: { strategy, base: 72, nextEstimate: strategy === 'last' ? 75 : 72, window: 5 } };
    cfg.starterDelaysBySpecies = {};
    const runId = `frozen-${species}-${strategy}`;
    emit({ type: 'run.started', runId, kind: 'starter', startPoint: 'script', loop: cfg.loop, startedAt: 1 });
    emit({ type: 'round.started', summary: { runId, kind: 'starter', round: 1, startedAt: 1, outcome: 'running', candidateCount: 0, warnings: [], researchCount: 0,
      frozen: { species, strategy, delay, scriptWaitFrames: 0, target: cfg.target } } });
    const saved = { ...cfg, starterDelaysBySpecies: { [species]: { strategy: 'fixed' as const, base: 73, nextEstimate: 73, window: 5 } } };
    const view = mount(() => HuntRun({ cfg, scripts: cfg.scripts, onConfig: vi.fn(), saveDelay: async () => saved }));
    const card = () => nodes(view()).find((node) => typeof node.type === 'function' && node.type.name === 'FrozenCard')!.props;
    expect(card().nextEstimate).toBe(delay);
    emit({ type: 'delay.estimate', species, starter: true, nextEstimate: 74, reason: 'strategy' });
    expect(card().nextEstimate).toBe(74);
    card().onOpenDelay();
    const modal = nodes(view()).find((node) => node.type === HuntDelayModal)!;
    await modal.props.onChange(saved.starterDelaysBySpecies[species]);
    expect(card().nextEstimate).toBe(73);
    emit({ type: 'delay.estimate', species, starter: true, nextEstimate: 76, reason: 'strategy' });
    expect(card().nextEstimate).toBe(76);
    expect(getState().task?.summary?.frozen.delay).toBe(delay);
  },
);

// SPEC-09：已确认反例为首轮冻结 73、收到同桶预计 76 后进入第二轮，第二轮实际冻结仍为 73，
// 运行页却继续显示 76。上一轮的估算到新一轮开始即失效，新一轮的事件与回执照常生效。
it.each([387, 390, 393, 483].flatMap((species) => (['fixed', 'last'] as const).map((strategy) => ({ species, strategy }))))(
  '新一轮按实际冻结值重置下轮预计 $species / $strategy', async ({ species, strategy }) => {
    let emit!: (event: BackendEvent) => void;
    disconnect = connectBackend({ request: async () => undefined as never, subscribe(fn) { emit = fn; return () => {}; } });
    const kind = species === 483 ? 'hunt' as const : 'starter' as const;
    const starter = kind === 'starter';
    const cfg = readyHunt(new SampleBackend());
    cfg.target = { ...cfg.target, species };
    cfg.starterAuto = starter;
    cfg.delaysBySpecies = { [species]: { strategy, base: 73, nextEstimate: 73, window: 5 } };
    cfg.starterDelaysBySpecies = {};
    const round = (runId: string, n: number, delay: number) => emit({ type: 'round.started', summary: { runId, kind, round: n, startedAt: n, outcome: 'running',
      candidateCount: 0, warnings: [], researchCount: 0, frozen: { species, strategy, delay, scriptWaitFrames: 0, target: cfg.target } } });
    const estimate = (nextEstimate: number, other: Partial<{ species: number; starter: boolean }> = {}) =>
      emit({ type: 'delay.estimate', species, starter, nextEstimate, reason: 'sample', ...other });
    const saved = { ...cfg, delaysBySpecies: { [species]: { strategy, base: 75, nextEstimate: 75, window: 5 } } };
    const view = mount(() => HuntRun({ cfg, scripts: cfg.scripts, onConfig: vi.fn(), saveDelay: async () => saved }));
    const next = () => nodes(view()).find((node) => typeof node.type === 'function' && node.type.name === 'FrozenCard')!.props.nextEstimate;
    const runId = `rounds-${species}-${strategy}`;
    emit({ type: 'run.started', runId, kind, startPoint: 'script', loop: { kind: 'infinite' }, startedAt: 1 });
    estimate(70); // 首轮冻结前收到的事件已被冻结值吸收。
    round(runId, 1, 73);
    expect(next()).toBe(73);
    estimate(76);
    expect(next()).toBe(76);
    round(runId, 2, 73);
    expect(next()).toBe(73);
    expect(getState().task?.summary?.frozen.delay).toBe(73);
    // 新一轮的有效事件照常生效，同一轮的重复快照不会清掉它；其他物种和模式的事件不影响本页。
    estimate(77);
    round(runId, 2, 73);
    estimate(90, { species: species === 387 ? 390 : 387 });
    estimate(91, { starter: !starter });
    expect(next()).toBe(77);
    // 回执只属于保存时的轮次：先到的回执被同轮新事件取代，跨轮后回到冻结值。
    const card = () => nodes(view()).find((node) => typeof node.type === 'function' && node.type.name === 'FrozenCard')!.props;
    card().onOpenDelay();
    const modal = nodes(view()).find((node) => node.type === HuntDelayModal)!;
    await modal.props.onChange(saved.delaysBySpecies[species]);
    expect(next()).toBe(75);
    estimate(74);
    expect(next()).toBe(74);
    round(runId, 3, 74);
    expect(next()).toBe(74);
    estimate(78);
    // 重连回放：网关只重放当前轮开始后的估算，按轮次顺序回放后与断线前一致。
    emit({ type: 'run.started', runId, kind, startPoint: 'script', loop: { kind: 'infinite' }, startedAt: 1 });
    round(runId, 2, 73);
    round(runId, 3, 74);
    estimate(78);
    expect(next()).toBe(78);
    // 上一任务结束后立即启动新任务，不继承旧任务的估算。
    emit({ type: 'run.started', runId: `${runId}-next`, kind, startPoint: 'script', loop: { kind: 'infinite' }, startedAt: 2 });
    round(`${runId}-next`, 1, 72);
    expect(next()).toBe(72);
  },
);

// SPEC-09：冻结后、摘要前收到的新估算不消失；被冻住的版本迟到也不覆盖它。
it.each([
  ['old', 'new', 'round'], ['old', 'round', 'new'], ['new', 'old', 'round'],
  ['new', 'round', 'old'], ['round', 'old', 'new'], ['round', 'new', 'old'],
])('换轮广播顺序 %s %s %s 不会丢失新版估算', (...order) => {
  let emit!: (event: BackendEvent) => void;
  disconnect = connectBackend({ request: async () => undefined as never, subscribe(fn) { emit = fn; return () => {}; } });
  const runId = 'revision-run';
  const round = (n: number, delayRevision: number) => emit({ type: 'round.started', summary: {
    runId, kind: 'starter', round: n, startedAt: n, outcome: 'running', candidateCount: 0, warnings: [], researchCount: 0,
    frozen: { species: 387, strategy: 'fixed', delay: 73, scriptWaitFrames: 0, delayRevision },
  } });
  const estimate = (nextEstimate: number, delayRevision: number) =>
    emit({ type: 'delay.estimate', species: 387, starter: true, nextEstimate, reason: 'strategy', delayRevision });
  emit({ type: 'run.started', runId, kind: 'starter', startPoint: 'script', loop: { kind: 'infinite' }, startedAt: 1 });
  round(1, 9);
  for (const step of order) {
    if (step === 'round') round(2, 10);
    if (step === 'old') estimate(73, 10);
    if (step === 'new') estimate(76, 11);
  }
  expect(getState().delayEstimate?.nextEstimate).toBe(76);
  round(2, 10);
  expect(getState().delayEstimate?.nextEstimate).toBe(76);
  round(3, 11);
  estimate(76, 11);
  expect(getState().delayEstimate).toBeNull();
});

// SPEC-09：首轮摘要前同一修订可广播多个物种。枚举顺序及同桶迟到值，首轮必须选回自己的最新估算。
it.each([387, 390, 393, 483])('首轮摘要前按物种保留 Delay 估算 %i', (species) => {
  let emit!: (event: BackendEvent) => void;
  disconnect = connectBackend({ request: async () => undefined as never, subscribe(fn) { emit = fn; return () => {}; } });
  const starter = species !== 483;
  const kind = starter ? 'starter' as const : 'hunt' as const;
  const other = species === 390 ? 393 : 390;
  const cfg = readyHunt(new SampleBackend());
  cfg.target = { ...cfg.target, species };
  cfg.starterAuto = starter;
  const view = mount(() => HuntRun({ cfg, scripts: cfg.scripts, onConfig: vi.fn(), saveDelay: vi.fn() }));
  const next = () => nodes(view()).find((node) => typeof node.type === 'function' && node.type.name === 'FrozenCard')!.props.nextEstimate;
  for (const order of [[species, other], [other, species], [species, other, species]]) {
    const runId = order.join('-');
    const run = { runId, kind, startPoint: 'capture' as const, loop: { kind: 'infinite' as const }, startedAt: 1 };
    // 准备阶段取消后换一个任务，即便旧任务收到过更高的修订号也不能串到本次。
    emit({ type: 'run.preparing', ...run, runId: `${runId}-old` });
    emit({ type: 'delay.estimate', species, starter, nextEstimate: 70, reason: 'strategy', delayRevision: 15 });
    emit({ type: 'run.preparing', ...run });
    order.forEach((id, i) => emit({ type: 'delay.estimate', species: id, starter,
      nextEstimate: i === 2 ? 74 : id === species ? 76 : 71, reason: 'strategy', delayRevision: i === 2 ? 10 : 11 }));
    emit({ type: 'delay.estimate', species, starter: !starter, nextEstimate: 72, reason: 'strategy', delayRevision: 12 });
    emit({ type: 'run.started', ...run });
    const round = (n: number, delayRevision: number) => emit({ type: 'round.started', summary: {
      runId, kind, round: n, startedAt: n, outcome: 'running', candidateCount: 0, warnings: [], researchCount: 0,
      frozen: { species, strategy: 'fixed', delay: 73, scriptWaitFrames: 0, delayRevision },
    } });
    round(1, 10);
    expect(getState().delayEstimate).toMatchObject({ species, starter, nextEstimate: 76, delayRevision: 11 });
    expect(next()).toBe(76);
    round(2, 11);
    expect(getState().delayEstimate).toBeNull();
    expect(next()).toBe(73);
  }
});

// SPEC-08/09: 同物种普通和托管共用策略时，陈旧窗口发来的另一桶估算也不能覆盖运行页。
it.each([387, 390, 393].flatMap((species) => [true, false].map((starter) => ({ species, starter }))))(
  '下轮估算只接收当前物种和模式 $species / $starter', ({ species, starter }) => {
    let emit!: (event: BackendEvent) => void;
    disconnect = connectBackend({ request: async () => undefined as never, subscribe(fn) { emit = fn; return () => {}; } });
    const cfg = readyHunt(new SampleBackend());
    cfg.target = { ...cfg.target, species };
    cfg.starterAuto = !starter; // 模拟另一窗口已切换配置，运行上下文仍以本轮冻结为准。
    cfg.delaysBySpecies = { [species]: { strategy: 'last', base: 66, nextEstimate: 66, window: 5 } };
    cfg.starterDelaysBySpecies = {};
    const start = (kind: 'hunt' | 'starter') => {
      const runId = `estimate-${kind}`;
      emit({ type: 'run.started', runId, kind, startPoint: 'script', loop: cfg.loop, startedAt: 1 });
      emit({ type: 'round.started', summary: { runId, kind, round: 1, startedAt: 1, outcome: 'running', candidateCount: 0, warnings: [], researchCount: 0,
        frozen: { species, strategy: 'last', delay: 66, scriptWaitFrames: 0, target: cfg.target } } });
      const view = mount(() => HuntRun({ cfg, scripts: cfg.scripts, onConfig: vi.fn(), saveDelay: vi.fn() }));
      return () => nodes(view()).find((node) => typeof node.type === 'function' && node.type.name === 'FrozenCard')!.props.nextEstimate;
    };
    const next = start(starter ? 'starter' : 'hunt');
    expect(next()).toBe(66);
    emit({ type: 'delay.estimate', species, starter: !starter, nextEstimate: 100, reason: 'strategy' });
    expect(next()).toBe(66);
    emit({ type: 'delay.estimate', species, starter, nextEstimate: 72, reason: 'sample' });
    expect(next()).toBe(72);
    emit({ type: 'delay.estimate', species: 483, starter, nextEstimate: 90, reason: 'strategy' });
    emit({ type: 'delay.estimate', species, starter: !starter, nextEstimate: 100, reason: 'sample' });
    expect(next()).toBe(72);
    // 旧版事件没有模式字段，沿用本次运行模式，下一任务不得继承旧事件。
    emit({ type: 'delay.estimate', species, nextEstimate: 74, reason: 'sample' });
    expect(next()).toBe(74);
    expect(getState().task?.summary?.frozen.delay).toBe(66);
    expect(start(starter ? 'hunt' : 'starter')()).toBe(66);
  },
);

// SPEC-15/18：试测可能继续占用控制器并发保活键。覆盖切子页、取消编辑和跨页时启动回执与进度的不同次序。
it.each((['tid', 'transition'] as const).flatMap((kind) =>
  ['切子页', '取消', '迟到开始', '迟到进度', '先到进度', '已结束'].map((step) => ({ kind, step }))))(
  '$kind 编辑器只停止本次试测，迟到回执不影响手动采集 $step', async ({ kind, step }) => {
    const source = new SampleBackend();
    const cfg = source.seedConfigs.find((item) => item.kind === kind)!;
    const mode = kind === 'tid' ? 'tid' : 'correction';
    const scope = kind === 'tid' ? 'tid.seed' : 'hunt.transition';
    let push!: (event: BackendEvent) => void;
    let accept!: () => void;
    const request = vi.fn(async (command: string) => {
      if (command === 'capture.start' || command === 'capture.correct') await new Promise<void>((resolve) => { accept = resolve; });
      return undefined as never;
    });
    disconnect = connectBackend({ request, subscribe(listener) { push = listener; return () => {}; } });
    const progress = { type: 'capture.progress', mode, done: 0, total: kind === 'tid' ? 64 : 7, test: true } as const;
    const terminal = { type: 'capture.result', mode, ok: false, message: '已停止', test: true } as const;
    const stops = () => request.mock.calls.filter(([command]) => command === 'capture.stop').length;
    setState(() => ({ nav: { page: kind === 'tid' ? 'tid' : 'hunt', seq: 1 }, seedConfigs: [cfg],
      devices: { ...source.devices, video: { ...source.devices.video, status: 'connected' } }, lastSuccessfulSeed: { source: 'manual', seed0: 'A', seed1: 'B' } }));
    await beginSeedEdit('edit', cfg.id, scope);
    const editor = mount(() => SeedEditCard({ testId: 'test' }));
    const start = find(editor(), 'seed-test');
    expect(start.props.disabled).toBe(false);
    const pending = start.props.onClick();
    expect(request).toHaveBeenCalledWith(kind === 'tid' ? 'capture.start' : 'capture.correct',
      { configId: cfg.id, test: true, ...(kind === 'tid' ? { mode } : { seed0: 'A', seed1: 'B' }) });
    if (step === '切子页' || step === '取消' || step === '已结束') {
      push(progress);
      expect(button(editor(), '停止试测')).toBeDefined();
    }
    const late = step === '迟到开始' || step === '先到进度' || step === '已结束';
    if (!late) { accept(); await pending; }
    if (step === '已结束') {
      push(terminal);
      push({ type: 'capture.progress', mode: 'seed', done: 0, total: 40 });
    }
    if (step === '取消') cancelSeedEdit();
    if (step === '迟到开始' || step === '已结束') navigate('capture');
    editor.unmount();
    if (step === '先到进度') {
      expect(stops()).toBe(0);
      push(progress);
      expect(stops()).toBe(1);
    }
    if (late) { accept(); await pending; }
    if (step === '迟到开始' || step === '迟到进度') push(progress);
    expect(stops(), step).toBe(step === '已结束' ? 0 : 1);
    if (stops()) expect(request).toHaveBeenCalledWith('capture.stop', { test: true });
    if (step === '切子页') {
      // 未收到终态前再切回来仍能停止，且不会把旧试测当作可取消的普通草稿。
      expect(button(editor(), '停止试测')).toBeDefined();
      expect(find(editor(), 'seed-cancel').props.disabled).toBe(true);
    }
    push(step === '已结束' ? { type: 'capture.result', mode: 'seed', ok: false, message: '已停止' } : terminal);
    if (step === '切子页') {
      find(editor(), 'seed-cancel').props.onClick();
      editor.unmount();
      expect(stops()).toBe(1);
    }
    expect(getState().capture).toBeNull();
  },
);

// SPEC-15/18：停止命令到达宿主时可能已经是另一种捕获。保留旧调用，但新页面要带上来源。
it.each([false, true])('手动与试测不接受另一入口迟到的停止 test=$0', async (test) => {
  const source = new SampleBackend();
  disconnect = connectBackend(source);
  await source.request('capture.start', { configId: 'config_cave.json', mode: 'seed', test });
  await source.request('capture.stop', { test: !test });
  expect(getState().capture).toMatchObject({ done: 0, test });
  await source.request('capture.stop', { test });
  expect(getState().capture).toBeNull();
});

// SPEC-15/18：启动被拒绝后可以重试，停止被拒绝后返回同一试测仍能再次停止。
it('试测请求失败可恢复且不会静默吞掉失败原因', async () => {
  const source = new SampleBackend();
  const cfg = source.seedConfigs[0];
  let push!: (event: BackendEvent) => void;
  const request = vi.fn(async (command: string) => undefined as never);
  disconnect = connectBackend({ request, subscribe(listener) { push = listener; return () => {}; } });
  setState(() => ({ seedConfigs: [cfg], devices: { ...source.devices, video: { ...source.devices.video, status: 'connected' } } }));
  await beginSeedEdit('edit', cfg.id);
  const editor = mount(() => SeedEditCard({ testId: 'test' }));
  request.mockRejectedValueOnce(new Error('模拟启动失败'));
  await find(editor(), 'seed-test').props.onClick();
  expect(getState().toasts.at(-1)?.text).toContain('模拟启动失败');
  await find(editor(), 'seed-test').props.onClick();
  expect(request.mock.calls.filter(([command]) => command === 'capture.start')).toHaveLength(2);
  push({ type: 'capture.progress', test: true, mode: 'seed', done: 0, total: 40 });
  request.mockRejectedValueOnce(new Error('模拟停止失败'));
  button(editor(), '停止试测').props.onClick();
  await vi.advanceTimersByTimeAsync(0);
  expect(getState().toasts.at(-1)?.text).toContain('模拟停止失败');
  button(editor(), '停止试测').props.onClick();
  expect(request.mock.calls.filter(([command]) => command === 'capture.stop')).toHaveLength(2);
});

// 原反例：打开软件后直接进 TID 页，没有别的页面替它读过列表，选好的测种配置显示成「配置文件不存在」。
// 后端重启时「会话重建」和「已连上」两个事件在同一拍里到，页面看到的连接状态没变过，也要重读。
it.each((['定点', 'TID', '测种与校正'] as const).flatMap((name) => ['断开重连', '同一拍重建'].map((how) => ({ name, how }))))('直接打开$name页就能读到测种配置，$how后会再读一次', async ({ name, how }) => {
  const backend = new SampleBackend(), raw = backend.request.bind(backend);
  // 样例后端要等示例画面解码完才给列表，测试里没有图片，直接回。
  const request = vi.spyOn(backend, 'request').mockImplementation(async (command, payload) => (command === 'config.listSeed' ? structuredClone(backend.seedConfigs) as never : raw(command, payload)));
  let emit!: (event: BackendEvent) => void;
  disconnect = connectBackend({ request: (command, payload) => backend.request(command, payload), subscribe: (listener) => { emit = listener; return () => {}; } });
  setState(() => ({ connected: true, seedConfigs: [] }));
  const page = mount(() => (name === 'TID' ? TidPage() : CapturePage()));
  if (name === 'TID') { page(); await vi.advanceTimersByTimeAsync(200); }
  const config = mount(() => { const { type, props } = page() as Node; return (type as (p: Node['props']) => ReactNode)(props); });
  const cfg = readyHunt(backend);
  const view = name === '定点' ? openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() })) : name === 'TID' ? config : page;
  for (const times of [1, 2]) {
    view();
    await vi.advanceTimersByTimeAsync(400);
    view();
    expect(request.mock.calls.filter(([command]) => command === 'config.listSeed')).toHaveLength(times);
    expect(getState().seedConfigs.map((c) => c.id)).toEqual(backend.seedConfigs.map((c) => c.id));
    if (how === '断开重连') {
      setState(() => ({ connected: false, seedConfigs: [] }));
      view();
      setState(() => ({ connected: true }));
    } else {
      emit({ type: 'sync.reset' });
      emit({ type: 'hello', sample: false } as BackendEvent);
    }
  }
});

const seedPick = (props: Partial<Parameters<typeof SeedPick>[0]>) =>
  SeedPick({ scope: 'hunt.seed', kinds: ['normal'], list: getState().seedConfigs, testId: 'seed-config', label: '测种配置', onPick: () => {}, ...props });
// SPEC-03/15：临时隐藏只收起当前卡的匹配框。切回时保留 ROI、阈值和未保存模板，切走后取消才丢弃。
it.each(['暂时隐藏', '另一个槽已打开'] as const)('Seed 编辑器预览交接 %s', async (step) => {
  const source = new SampleBackend();
  const cfg = source.seedConfigs.find((item) => item.kind === 'starter')!;
  const request = vi.fn(async (command: string, payload: unknown) => undefined as never);
  disconnect = connectBackend({ request, subscribe: () => () => {} });
  setState(() => ({ seedConfigs: source.seedConfigs }));
  let fixedId: string | undefined = cfg.id;
  const field = mount(() => seedPick({ id: fixedId ?? 'config_bebe.json', fixed: !!fixedId }));
  find(field(), 'seed-config-edit').props.onClick();
  await vi.advanceTimersByTimeAsync(0);
  const roi = { ...cfg.roi, x: cfg.roi.x + 3 };
  updateSeedEdit({ threshold: 0.62, roi });
  setState(({ seedEdit }) => ({ seedEdit: { ...seedEdit!, template: { draftId: 'eye', rect: roi, frameId: 1, url: 'draft/eye' } } }));
  const draft = getState().seedEdit;
  const editor = mount(() => SeedEditCard({ testId: 'test' }));
  const preview = { configId: cfg.id, threshold: 0.62, roi, templateDraftId: 'eye' };
  editor();
  await vi.advanceTimersByTimeAsync(100);
  expect(request).toHaveBeenLastCalledWith('config.previewRoi', preview);
  fixedId = undefined;
  expect(nodes(field()).some((node) => node.type === SeedEditCard)).toBe(false);
  if (step === '另一个槽已打开') await beginSeedEdit('edit', 'config_transition.json', 'hunt.transition');
  editor.unmount();
  if (step === '另一个槽已打开') {
    expect(request).toHaveBeenCalledTimes(1);
    expect(getState().seedEdit?.scope).toBe('hunt.transition');
    return;
  }
  expect(request).toHaveBeenLastCalledWith('config.previewRoi', { clear: true, keepDrafts: true });
  expect(getState().seedEdit).toBe(draft);
  fixedId = cfg.id;
  expect(nodes(field()).some((node) => node.type === SeedEditCard)).toBe(true);
  editor();
  await vi.advanceTimersByTimeAsync(100);
  expect(request).toHaveBeenLastCalledWith('config.previewRoi', preview);
  find(editor(), 'seed-cancel').props.onClick();
  editor.unmount();
  expect(request).toHaveBeenLastCalledWith('config.previewRoi', { clear: true });
  expect(getState().seedEdit).toBeNull();
});

// 原反例：点「新增一份」后什么都没改，点右上角的叉却被当成有改动，只能点「放弃修改」才关得掉。
// 任意一串操作之后：和刚打开时一样就直接关掉；真改过才先问一句，选「继续编辑」改动还在。页面上没保存的参数两种情况都不受影响。
const CLOSE_CASES = (['create', 'edit'] as const).flatMap((mode) => [false, true].flatMap((carried) => [
  { mode, carried, seed: 0 }, ...[3, 11, 29, 20261224].map((seed) => ({ mode, carried, seed })),
]));
it.each(CLOSE_CASES)('关闭测种配置弹窗：没动过直接关，动过才问 $mode / 带页面草稿 $carried / seed=$seed', async ({ mode, carried, seed }) => {
  const source = new SampleBackend(), id = 'config_cave.json';
  const request = vi.fn(async () => undefined as never);
  disconnect = connectBackend({ request, subscribe: () => () => {} });
  setState((s) => ({ seedConfigs: source.seedConfigs, ui: { ...s.ui, popover: null } }));
  const base = source.seedConfigs.find((item) => item.id === id)!;
  if (carried) editSeedDraft(base, { npc: base.npc + 2, threshold: 0.71 });
  const drafts = getState().seedDrafts;
  expect(Object.keys(drafts)).toEqual(carried ? [id] : []);
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  const field = mount(() => seedPick({ id }));
  // 种子 0 就是原反例：打开后什么都不做。
  for (let round = 0; round < (seed ? 25 : 1); round += 1) {
    find(field(), mode === 'edit' ? 'seed-config-edit' : 'seed-config-new').props.onClick();
    await vi.advanceTimersByTimeAsync(0);
    const opened = structuredClone(getState().seedEdit!.cfg);
    expect(opened).toMatchObject(carried ? { npc: base.npc + 2, threshold: 0.71 } : { npc: base.npc, threshold: base.threshold });
    let template = false;
    for (let i = seed ? n(4) : 0; i > 0; i -= 1) {
      const cfg = getState().seedEdit!.cfg;
      const step = [
        () => updateSeedEdit({ threshold: n(2) ? opened.threshold : 0.42 }),
        () => updateSeedEdit({ npc: n(2) ? opened.npc : opened.npc + 1 }),
        () => updateSeedEdit({ roi: n(2) ? { ...opened.roi } : { ...opened.roi, w: opened.roi.w + 1 } }),
        () => updateSeedEdit({ onePkNpc: !cfg.onePkNpc }),
        () => updateSeedEdit({ advanced: { ...cfg.advanced, timelineNpc: n(2) ? opened.advanced.timelineNpc : 7 } }),
        () => { if (mode === 'create') updateSeedEdit({ id: n(2) ? opened.id : 'other.json' }); },
        () => { template = !!n(2); setState(({ seedEdit }) => ({ seedEdit: { ...seedEdit!, template: template ? { draftId: 'eye', rect: opened.roi, frameId: 1, url: 'draft/eye' } : null } })); },
      ][n(7)];
      step();
    }
    const now = getState().seedEdit!.cfg, touched = template || JSON.stringify(now) !== JSON.stringify(opened), ctx = `第 ${round} 次`;
    const editor = mount(() => SeedEditCard({ testId: 'test' }));
    const close = () => (editor() as Node).props.onClose();
    expect(text(find(editor(), 'seed-cancel')), ctx).toBe(touched ? '取消' : '关闭');
    close();
    expect(getState().seedEdit === null, ctx).toBe(!touched);
    if (touched) {
      expect(find(editor(), 'seed-discard'), ctx).toBeDefined();
      button(editor(), '继续编辑').props.onClick();
      expect(find(editor(), 'seed-discard'), ctx).toBeUndefined();
      expect(getState().seedEdit!.cfg, ctx).toBe(now);
      close();
      find(editor(), 'seed-discard-ok').props.onClick();
      expect(getState().seedEdit, ctx).toBeNull();
    }
    editor.unmount();
    expect(getState().seedDrafts, ctx).toBe(drafts);
  }
  expect(request).not.toHaveBeenCalledWith('config.saveSeed', expect.anything());
});

// SPEC-03/15：托管固定配置与普通槽共用选择器，切换方式或更换配置都不能接收先前编辑的回执。
it.each(['切换后编辑', '托管回执迟到', '普通回执迟到', '普通新增', '重开同槽'] as const)('Seed 绑定隔离 %s', async (step) => {
  const source = new SampleBackend();
  const fixed = 'config_starter.json';
  const normal = 'config_bebe.json';
  let starter = step === '切换后编辑' || step === '托管回执迟到';
  let selected = normal;
  let accept!: () => void;
  disconnect = connectBackend({ subscribe: () => () => {}, async request(command, payload) {
    if (command !== 'config.saveSeed') return undefined as never;
    await new Promise<void>((resolve) => { accept = resolve; });
    return (payload as { config: unknown }).config as never;
  } });
  setState(() => ({ seedConfigs: source.seedConfigs }));
  const field = mount(() => seedPick({ id: starter ? fixed : selected, fixed: starter, onPick: (id) => { selected = id; } }));
  find(field(), starter ? 'seed-config-edit' : 'seed-config-new').props.onClick();
  await vi.advanceTimersByTimeAsync(0);
  updateSeedEdit({ threshold: 0.62 });
  const draft = getState().seedEdit!.cfg;
  expect(nodes(field()).some((node) => node.type === SeedEditCard)).toBe(true);
  if (step === '切换后编辑') {
    starter = false;
    expect(nodes(field()).some((node) => node.type === SeedEditCard)).toBe(false);
    expect(pickOf(field(), 'seed-config').props.value).toBe(normal);
    return;
  }
  const saved = saveSeedEdit();
  if (step === '托管回执迟到') starter = false;
  if (step === '普通回执迟到') selected = 'config_cave.json';
  if (step === '重开同槽') await beginSeedEdit('edit', normal, 'hunt.seed');
  field();
  accept();
  await saved;
  field();
  expect(getState().seedConfigs.find((item) => item.id === draft.id)?.threshold).toBe(0.62);
  expect(selected).toBe(step === '普通新增' ? draft.id : step === '普通回执迟到' ? 'config_cave.json' : normal);
  if (step === '重开同槽') expect(getState().seedEdit?.baseId).toBe(normal);
});

// SPEC-03: 两个配置独立选择，直接编辑和预检编辑都只回写自己的槽。
it.each(['direct', 'preflight'] as const)('通过 %s 编辑、取消并重开普通与过场配置', async (entry) => {
  const backend = new SampleBackend();
  disconnect = connectBackend(backend);
  const normalId = 'config_cave.json';
  const transitionId = 'config_transition.json';
  if (entry === 'preflight') backend.seedConfigs.forEach((config) => { config.hasTemplate = false; });
  setState(() => ({ nav: { page: 'hunt', seq: 1 }, seedConfigs: structuredClone(backend.seedConfigs), connected: true, devices: backend.devices }));
  const initialConfig = readyHunt(backend);
  initialConfig.scripts.transition = '达克莱伊过场.txt';
  initialConfig.transitionConfigId = undefined;
  let config: HuntConfig = initialConfig;
  const setCfg = (next: HuntConfig) => { config = next; };
  const request = vi.spyOn(backend, 'request');
  const view = openStage(() => ({ cfg: config, savedConfig: initialConfig, setCfg, dirty: true, applySaved: vi.fn() }));
  pickOf(view.go('eye'), 'seed-config').props.onChange(normalId);
  view.go('scripts');
  view.slot('transition');
  pickOf(view(), 'transition-config').props.onChange(transitionId);
  expect(pickOf(view(), 'transition-config').props.value).toBe(transitionId);
  expect(text(find(view(), 'seed-params'))).toContain('过场后有宝可梦走动时开启，记录 20 次眨眼；关闭时记录 7 次');
  await vi.advanceTimersByTimeAsync(300);

  for (const [id, scope, check, testId] of [[normalId, 'hunt.seed', 'seedConfig', 'seed-config'], [transitionId, 'hunt.transition', 'transitionConfig', 'transition-config']] as const) {
    const open = async () => {
      if (entry === 'preflight') nodes(view()).find((node) => node.props['data-fix'] === check)!.props.onClick();
      else {
        if (!find(view(), testId + '-edit')) view.go(check === 'seedConfig' ? 'eye' : 'scripts');
        find(view(), testId + '-edit').props.onClick();
      }
      await vi.advanceTimersByTimeAsync(0);
    };
    if (entry === 'direct' && check === 'transitionConfig') { view.go('scripts'); view.slot('transition'); }
    await open();
    expect(getState().seedEdit).toMatchObject({ scope, baseId: id });
    // 编辑窗只开在发起它的那一处。
    const editorNode = nodes(view()).filter((node) => node.type === SeedEditCard);
    expect(editorNode.map((node) => node.props.testId)).toEqual([testId]);
    const editor = mount(() => SeedEditCard({ testId }));
    find(editor(), 'seed-onepk').props.onChange({ target: { checked: true } });
    find(editor(), 'seed-cancel').props.onClick();
    expect(getState().seedEdit).toBeNull();
    expect(getState().seedConfigs.find((item) => item.id === id)?.onePkNpc).toBe(false);
    await open();
    find(editor(), 'seed-onepk').props.onChange({ target: { checked: true } });
    // 测试无浏览器画布，用一份有效模板代替人工框选并走预览保存流程。
    backend['templates'].set(id, { rect: { x: 0, y: 0, w: 2, h: 2 }, url: '', data: new Float32Array(4), w: 2, h: 2, norm: 1 });
    await settle(find(editor(), 'seed-save').props.onClick());
    expect(getState().seedSaved?.scope).toBe(scope);
    view();
    expect(config).toMatchObject({ seedConfigId: normalId, transitionConfigId: transitionId });
  }
  await settle(find(view(), 'save-config').props.onClick());
  const reopened = await settle(backend.request('hunt.getConfig', {}));
  expect(reopened).toMatchObject({ seedConfigId: normalId, transitionConfigId: transitionId });
  expect(backend.seedConfigs.find((item) => item.id === transitionId)?.onePkNpc).toBe(true);
  const result = await backend.request('hunt.preflight', { config: reopened });
  const items = Array.isArray(result) ? result : result.items;
  expect(items.filter((item) => item.id === 'seedConfig' || item.id === 'transitionConfig').map(({ id, status }) => [id, status]))
    .toEqual([['seedConfig', 'ok'], ['transitionConfig', 'ok']]);
  expect(missingRequired(items)).toEqual([]);
  view();
  await vi.advanceTimersByTimeAsync(300);
  // 已就绪的两项写出各自选用的配置，启动前不必逐项点开核对。
  for (const [id, name] of [['seedConfig', 'config_cave'], ['transitionConfig', 'config_transition']]) {
    expect(text(nodes(find(view(), 'preflight')).find((node) => node.key?.endsWith(id))!)).toContain(name);
  }
  expect(find(view(), 'start').props.disabled).toBe(false);
  const started = find(view(), 'start').props.onClick();
  await vi.advanceTimersByTimeAsync(350);
  await started;
  for (const command of ['hunt.preflight', 'hunt.start']) {
    expect(request).toHaveBeenCalledWith(command, expect.objectContaining({ config: expect.objectContaining({ seedConfigId: normalId, transitionConfigId: transitionId }) }));
  }
});

// SPEC-09/9C：历史表只供未提交显式更新列表的旧客户端使用，校准提交空列表不得带回旧值。
it.each(['empty', 'explicit', 'legacy'] as const)('同传旧托管表时按显式 Delay 更新保存 %s', async (mode) => {
  const backend = new SampleBackend();
  const fixed = (base: number) => ({ ...backend.hunt.delay, base, nextEstimate: base });
  backend.hunt.starterDelaysBySpecies = { 387: fixed(72) };
  const config = await settle(backend.request('hunt.saveConfig', {
    config: backend.hunt, starterDelayUpdates: { 387: fixed(70) },
    ...(mode === 'legacy' ? {} : { delayUpdates: mode === 'empty' ? [] : [{ species: 387, starter: true, delay: fixed(74) }] }),
  }));
  expect(config.starterDelaysBySpecies?.[387]?.base).toBe(mode === 'legacy' ? 70 : mode === 'empty' ? 72 : 74);
});

// SPEC-21：搜索上限在「其他」里，清单上直接给出这个数，打开后注明从 Seed 第 0 帧起算、含两端。
it.each([[0, '搜索上限 0 帧'], [1, '搜索上限 1 帧'], [100_000, '搜索上限 10 万帧'], [1_000_000_000, '搜索上限 10 亿帧']] as const)('搜索上限 %i 从 Seed 第 0 帧起算', (range, shown) => {
  const cfg = { ...readyHunt(new SampleBackend()), range };
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  expect(nodes(view()).some((node) => node.props.id === 'hunt-search-range')).toBe(false);
  expect(text(listed(view(), 'more'))).toContain(shown);
  const tree = view.go('more');
  expect(listed(tree, 'more').props['aria-expanded']).toBe(true);
  expect(nodes(tree).find((node) => node.props.id === 'hunt-search-range')!.props.value).toBe(range);
  expect(text(tree)).toContain('搜索上限');
  expect(text(tree)).toContain('自 Seed 第 0 帧起算，含首尾两帧。校正后沿用同一份候选表。');
});

// 检查没过的那一项标在清单里能改它的那一行上，点开就是要改的地方。
// SPEC-12/19：后端把阈值、范围和次数合成一项「运行参数」，阈值 0 又开着逃跑续搜时要改的是判闪阈值，在「时机」里。
it.each([
  { id: 'parameters', threshold: 4, escape: true, bad: 'more' }, { id: 'parameters', threshold: 0, escape: false, bad: 'more' }, { id: 'parameters', threshold: 0, escape: true, bad: 'timing' },
  { id: 'delay', threshold: 4, escape: false, bad: 'timing' }, { id: 'seedConfig', threshold: 4, escape: false, bad: 'eye' },
  { id: 'transitionConfig', threshold: 4, escape: false, bad: 'scripts' }, { id: 'reverse', threshold: 4, escape: false, bad: 'scripts' }, { id: 'syncMode', threshold: 4, escape: false, bad: 'target' },
].flatMap((c) => (['missing', 'ok'] as const).filter((status) => status === 'missing' || c.bad !== 'timing' || c.id === 'delay').map((status) => ({ ...c, status }))))('检查项 $id $status（阈值 $threshold，续搜 $escape）标在 $bad 上', async ({ id, status, threshold, escape, bad }) => {
  const backend = new SampleBackend();
  replayHuntChecks(backend, () => [{ id, label: id, group: 'target', required: true, status, why: '请核对起点、搜索范围、运行次数与判闪阈值' }]);
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
  const cfg: HuntConfig = { ...readyHunt(backend), escapeContinue: escape, shinyThresholdSec: threshold };
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view();
  await vi.advanceTimersByTimeAsync(300);
  const marked = ['eye', 'scripts', 'timing', 'more'].filter((topic) => listed(view(), topic).props.className.includes('bad'));
  if (find(view(), 'change-target').props.className.includes('bad')) marked.push('target');
  expect(marked).toEqual(status === 'missing' ? [bad] : []);
  if (bad === 'timing' && id === 'parameters') expect(text(listed(view(), 'timing'))).toContain('判闪阈值须大于 0');
});

// 清单里一项是一句话：缺的那半句单独标橙，没缺的只说例外，过场和逃跑续搜用了才提。
it.each(Array.from({ length: 64 }, (_, i) => i))('「脚本」那句话和选了哪些脚本一致 组合 %i', async (mask) => {
  const backend = new SampleBackend(), on = (bit: number) => !!(mask & (1 << bit));
  const picked = { seed: on(0), advance: on(1), reverse: on(2), shiny: on(3), transition: on(4) }, escape = on(5);
  replayHuntChecks(backend, () => (['seed', 'shiny'] as const).map((id) => ({ id, label: id, group: 'script' as const, required: true, status: picked[id] ? 'ok' as const : 'missing' as const, why: '脚本未选定或无法编译' })));
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
  const base = readyHunt(backend), cfg: HuntConfig = { ...base, escapeContinue: escape };
  cfg.scripts = { ...base.scripts, ...Object.fromEntries(Object.entries(picked).map(([slot, yes]) => [slot, yes ? `${slot}用.txt` : null])) };
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view();
  await vi.advanceTimersByTimeAsync(300);
  const item = listed(view(), 'scripts'), lost = [!picked.seed && '测种脚本', !picked.shiny && '撞闪脚本'].filter(Boolean);
  // SPEC-43：没选过帧脚本时由程序过帧，启用过场后除外。
  const auto = !picked.advance && !picked.transition, off = [!picked.advance && !auto && '过帧', !picked.reverse && '反查'].filter(Boolean);
  expect(text(item)).toBe('脚本' + [lost.length && `尚缺${lost.join('、')}`, auto && '过帧由程序完成', picked.shiny && '撞闪「shiny用」', off.length ? `未启用${off.join('、')}` : '其余均已就绪', picked.transition && '含过场', escape && '逃跑续搜'].filter(Boolean).join('，'));
  expect(nodes(item).filter((node) => node.props.className === 'no').map((node) => text(node).replace('，', ''))).toEqual(lost.length ? [`尚缺${lost.join('、')}`] : []);
});

// 原反例：选好的脚本文件被移走后，那一格写成「尚缺测种配置」，标题仍说正在用它。
it.each(['advance', 'shiny', 'reverse'] as const)('选好的 %s 脚本不能用时写明是哪个文件和原因', async (slot) => {
  const backend = new SampleBackend(), why = '脚本文件不存在';
  replayHuntChecks(backend, () => [{ id: slot, label: slot, group: 'script', required: true, status: 'missing', why, detail: '已移走' }]);
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
  const cfg = readyHunt(backend);
  for (const picked of [true, false]) {
    const now: HuntConfig = { ...cfg, scripts: { ...cfg.scripts, [slot]: picked ? '旧脚本.txt' : null } };
    const view = openStage(() => ({ cfg: now, savedConfig: now, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
    view();
    await vi.advanceTimersByTimeAsync(300);
    view.go('scripts');
    const tree = view.slot(slot), item = nodes(tree).find((node) => node.props['data-slot'] === slot)!;
    expect(item.props.className).toContain('bad');
    expect(text(item)).toContain(picked ? '旧脚本（不可用）' : '尚未选择');
    expect(text(item)).not.toContain('测种配置');
    const title = text(nodes(tree).find((node) => node.type === 'h2')!);
    expect(title).toContain(picked ? '「旧脚本」不可用' : '尚未选择');
    expect(text(tree).includes('已移走')).toBe(true);
  }
});

// SPEC-15：开始只看这次要用的测种配置。原反例：过场脚本已经换成「不使用」，过场配置里没填好的时间延迟仍挡住开始，而且看不到是哪里的问题。
// SPEC-02：预留是 0 时选了脚本也不过场，过场配置同样用不上。
it.each((['不使用', '预留 0', '要过场'] as const).flatMap((via) => ['normal', 'transition', 'unused', ''].map((which) => ({ via, which }))))('过场脚本 $via，$which 的时间延迟没填好', async ({ via, which }) => {
  const transition = via === '要过场';
  const backend = new SampleBackend(), order: string[] = [], raw = backend.request.bind(backend);
  vi.spyOn(backend, 'request').mockImplementation(async (command, payload) => {
    if (command === 'hunt.preflight') return { items: [], requestId: (payload as { requestId: string }).requestId, configRevision: (payload as { configRevision: number }).configRevision } as never;
    if (command === 'config.saveSeed') order.push((payload as { config: SeedConfig }).config.id);
    if (command === 'hunt.start') { order.push(command); return { runId: 'x', config: (payload as { config: HuntConfig }).config } as never; }
    return raw(command, payload);
  });
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: structuredClone(backend.seedConfigs), devices: backend.devices }));
  const ids: Record<string, string> = { normal: 'config_cave.json', transition: 'config_transition.json', unused: 'config_bebe.json' };
  const cfg: HuntConfig = { ...readyHunt(backend), seedConfigId: ids.normal, transitionConfigId: ids.transition, transitionReserve: via === '预留 0' ? 0 : 500_000 };
  cfg.scripts = { ...cfg.scripts, transition: via === '不使用' ? null : '达克莱伊过场.txt' };
  for (const [key, id] of Object.entries(ids)) {
    const c = getState().seedConfigs.find((item) => item.id === id)!;
    editSeedDraft(c, key === which ? { advanced: { ...c.advanced, timeDelay: NaN } } : { npc: c.npc + 1 });
  }
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view();
  await vi.advanceTimersByTimeAsync(300);
  const used = ['normal', ...(transition ? ['transition'] : [])], blocked = used.includes(which);
  expect(find(view(), 'start').props.disabled).toBe(blocked);
  for (const [key, topic, words] of [['normal', 'eye', '时间延迟无效'], ['transition', 'scripts', '过场的时间延迟']] as const) {
    const item = listed(view(), topic), on = blocked && which === key;
    expect(item.props.className.includes('bad'), topic).toBe(on);
    expect(text(item).includes(words), topic).toBe(on);
  }
  if (blocked) return;
  await settle(find(view(), 'start').props.onClick());
  // 只写这次要用的几份，换下来的草稿不动。
  expect(order).toEqual([...used.map((key) => ids[key]), 'hunt.start']);
  expect(Object.keys(getState().seedDrafts).sort()).toEqual(Object.keys(ids).filter((key) => !used.includes(key)).map((key) => ids[key]).sort());
});

// 原反例：收起视频画面后点「测种配置」，匹配分数一直是空的，因为没有人请求预览。
it('打开「测种配置」时请求识别预览，离开后不再请求', () => {
  const cfg = readyHunt(new SampleBackend());
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view();
  eyePreview.mockClear();
  view.go('eye');
  expect(eyePreview).toHaveBeenLastCalledWith(true);
  view.go('eye');
  eyePreview.mockClear();
  view();
  expect(eyePreview).not.toHaveBeenCalled();
});

// 原反例：粘贴带 0x 或空格的 Seed 时先截到 16 位再去掉多余字符，末尾几位丢了。
it.each([1, 17, 20261224])('粘贴的 Seed 带前缀、空格或小写时十六位一位不少 seed=%i', (seed) => {
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  for (let i = 0; i < 300; i += 1) {
    const digits = Array.from({ length: i ? n(17) : 16 }, () => '0123456789ABCDEF'[n(16)]).join('');
    let raw = ['', '0x', '0X'][i ? n(3) : 1];
    for (const c of digits) raw += (n(5) ? '' : [' ', '\t', '\n', '\u00a0'][n(4)]) + (n(2) ? c.toLowerCase() : c);
    raw = ' '.repeat(n(3)) + raw + ' '.repeat(n(3));
    const got = cleanSeed(raw);
    expect(got, JSON.stringify(raw)).toBe(digits);
    expect(cleanSeed(got), JSON.stringify(raw)).toBe(got);
  }
  expect(cleanSeed('0x1234567890ABCDEF99')).toBe('1234567890ABCDEF');
});

// 测种脚本只在从它开始时必选。其余槽除了撞闪都能退回「不使用」，能由程序完成的退回「由程序完成」。原反例：测种脚本选过以后清不掉。
it.each(([493, 491] as const).flatMap((species) => (['seed', 'advance', 'shiny', 'reverse'] as const).flatMap((slot) => (['script', 'capture', 'correction'] as const).map((start) => ({ species, slot, start })))))('目标 $species 起点 $start 时 $slot 脚本能不能清掉', ({ species, slot, start }) => {
  const base = readyHunt(new SampleBackend()), cfg: HuntConfig = { ...base, start, target: { ...base.target, species } };
  cfg.scripts = { ...cfg.scripts, [slot]: '某个脚本.txt' };
  const setCfg = vi.fn(), view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  const auto = species === 493 && (slot === 'seed' || slot === 'advance');
  const none = button(view.slot(slot), auto ? '由程序完成' : '不使用'), free = auto || (slot !== 'shiny' && !(slot === 'seed' && start === 'script'));
  expect(!!none).toBe(free);
  if (!free) return;
  none.props.onClick();
  expect(setCfg).toHaveBeenLastCalledWith(expect.objectContaining({ scripts: expect.objectContaining({ [slot]: null }) }));
});

// 原反例：点进「delay」大数字按 Esc，数值退回了，却给这只精灵留下一条没改过的固定 delay，「保存」亮起。
it.each(['delay-num', 'shiny-num'].flatMap((id) => [3, 8, 20261224].map((seed) => ({ id, seed }))))('$id 按 Esc 后整份配置和聚焦时一样，没动过不产生改动 seed=$seed', async ({ id, seed }) => {
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  vi.stubGlobal('requestAnimationFrame', () => 0);
  const saved: HuntConfig = { ...readyHunt(new SampleBackend()), shinyThresholdSec: 4.8 };
  let cfg = saved;
  const setCfg = vi.fn((next: HuntConfig) => { cfg = next; }), view = openStage(() => ({ cfg, savedConfig: saved, setCfg, dirty: false, applySaved: vi.fn() }));
  view.go('timing');
  const num = mount(() => { const { type, props } = nodes(view()).find((node) => node.props.testId === id)!; return (type as (p: Node['props']) => ReactNode)(props); });
  const field = () => (num() as Node).props;
  for (let round = 0; round < 30; round += 1) {
    const before = cfg, shown = field().value, calls = setCfg.mock.calls.length, typed = round ? 1 + n(3) : 0;
    field().onFocus({ currentTarget: { select() {} } });
    for (let i = 0; i < typed; i += 1) field().onChange({ target: { value: ['', '5.25', '7', '999', '6.', shown][n(6)] } });
    const esc = !!n(3) || !typed;
    field().onKeyDown({ key: esc ? 'Escape' : 'Enter', nativeEvent: {}, preventDefault() {}, stopPropagation() {}, currentTarget: { blur() {} } });
    field().onBlur();
    if (!esc) continue;
    expect(cfg, `第 ${round} 次`).toBe(before);
    expect(field().value, `第 ${round} 次`).toBe(shown);
    if (!typed) expect(setCfg, `第 ${round} 次`).toHaveBeenCalledTimes(calls);
  }
});

// 原反例：脚本列表还没读回来就写「没有名称含「」的脚本」，读失败也没有原因和重试。
it('脚本列表读取中、失败、重试和重新连上时各说各的，每次切到「脚本」都重读', async () => {
  const backend = new SampleBackend(), raw = backend.request.bind(backend), files = await settle(raw('scripts.list', {}));
  let mode: 'wait' | 'fail' | 'ok' = 'wait', reads = 0, release = () => {};
  vi.spyOn(backend, 'request').mockImplementation(async (command, payload) => {
    if (command !== 'scripts.list') return raw(command, payload);
    reads += 1;
    if (mode === 'fail') throw new Error('脚本目录打不开');
    if (mode === 'wait') await new Promise<void>((resolve) => { release = resolve; });
    return files as never;
  });
  let emit!: (event: BackendEvent) => void;
  disconnect = connectBackend({ request: (command, payload) => backend.request(command, payload), subscribe: (listener) => { emit = listener; return () => {}; } });
  setState(() => ({ connected: true, seedConfigs: structuredClone(backend.seedConfigs) }));
  const cfg = readyHunt(backend), view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  const panel = () => text(find(view(), 'stage-scripts'));
  expect(panel()).toContain('正在读取脚本…');
  expect(panel()).not.toContain('没有名称含');
  release();
  await vi.advanceTimersByTimeAsync(0);
  expect(panel()).not.toContain('正在读取脚本…');
  mode = 'fail';
  view.go('scripts');
  const before = reads;
  view.go('scripts');
  await vi.advanceTimersByTimeAsync(0);
  expect(reads).toBeGreaterThan(before);
  expect(panel()).toContain('脚本列表读取失败：脚本目录打不开');
  // 过场那一格同样给出原因和重试，读不到时不把选好的脚本说成找不到。
  view.slot('transition');
  expect(panel()).toContain('脚本列表读取失败：脚本目录打不开');
  expect(JSON.stringify(pickOf(view(), 'pick-transition').props.options)).not.toContain('未找到');
  mode = 'ok';
  button(view(), '重试').props.onClick();
  view();
  await vi.advanceTimersByTimeAsync(0);
  expect(panel()).not.toContain('读取失败');
  const again = reads;
  emit({ type: 'sync.reset' });
  emit({ type: 'hello', sample: false } as BackendEvent);
  view();
  await vi.advanceTimersByTimeAsync(0);
  expect(reads).toBe(again + 1);
});

// SPEC-15/22：TID 页的测种参数和任务配置占同一把提交锁。
// 原反例：先点「保存配置」紧接着点「开始」，开始拿到的是保存那一次的结果，没有发出 tid.start 却切到了运行页。
it.each((['保存', '开始', '先保存再开始'] as const).flatMap((step) => ['', '参数写不进去', '提交被拒'].map((fail) => ({ step, fail }))))('TID $step：测种参数先写回文件再提交，$fail', async ({ step, fail }) => {
  const backend = new SampleBackend(), order: string[] = [], gates: Array<() => void> = [];
  const config: TidConfig = { targets: [123456], seedConfigId: backend.seedConfigs.find((c) => c.kind === 'tid')!.id, range: 10, delay: 2, start: 'capture', loop: { kind: 'once' }, scripts: { naming: 'naming.ecs' } };
  const request = vi.fn(async (command: string, payload: unknown) => {
    if (command === 'tid.getConfig') return config;
    if (command === 'tid.preflight') return { items: [], requestId: (payload as { requestId: string }).requestId, configRevision: (payload as { configRevision: number }).configRevision };
    if (command === 'config.listSeed') return structuredClone(backend.seedConfigs);
    if (!['config.saveSeed', 'tid.start', 'tid.saveConfig'].includes(command)) return undefined;
    order.push(command);
    await new Promise<void>((resolve) => { gates.push(resolve); });
    if (command === 'config.saveSeed' ? fail === '参数写不进去' : fail === '提交被拒') throw new Error('模拟失败');
    return command === 'config.saveSeed' ? (payload as { config: SeedConfig }).config : undefined;
  });
  disconnect = connectBackend({ request: request as never, subscribe: () => () => {} });
  setState(() => ({ connected: true, seedConfigs: structuredClone(backend.seedConfigs), devices: backend.devices }));
  const page = mount(() => TidPage());
  page();
  await vi.advanceTimersByTimeAsync(0);
  const form = mount(() => { const { type, props } = page() as Node; return (type as (p: Node['props']) => ReactNode)(props); });
  const base = getState().seedConfigs.find((c) => c.id === config.seedConfigId)!;
  editSeedDraft(base, { npc: base.npc + 2 });
  if (step !== '开始') (page() as Node).props.setCfg({ ...config, delay: 9 });
  form();
  await vi.advanceTimersByTimeAsync(200);
  // 两次点击在同一次渲染里发生，按钮还没来得及变灰。
  const save = find(form(), 'tid-save').props, start = find(form(), 'tid-start').props;
  expect(start.disabled).toBe(false);
  if (step !== '开始') save.onClick();
  if (step !== '保存') void start.onClick();
  while (gates.length) { gates.shift()!(); await vi.advanceTimersByTimeAsync(0); }
  const first = step === '开始' ? 'tid.start' : 'tid.saveConfig';
  expect(order).toEqual(fail === '参数写不进去' ? ['config.saveSeed'] : ['config.saveSeed', first]);
  expect(Object.keys(getState().seedDrafts)).toEqual(fail === '参数写不进去' ? [base.id] : []);
  // 没发出开始请求就仍留在配置页，提交锁也已经放开，可以再点一次。
  const again = find(form(), 'tid-start').props;
  if (step === '先保存再开始' && !fail) {
    await vi.advanceTimersByTimeAsync(200);
    order.length = 0;
    void find(form(), 'tid-start').props.onClick();
    while (gates.length) { gates.shift()!(); await vi.advanceTimersByTimeAsync(0); }
    expect(order).toEqual(['tid.start']);
  } else expect(again).toBeDefined();
});

// SPEC-19: 正式网关没有为未选逃跑脚本返回必需项，表单也应提示按反查配置收尾。
it.each([false, true])('空逃跑槽不标为必需，反查脚本已选 %s', (reverse) => {
  const cfg = readyHunt(new SampleBackend());
  cfg.escapeContinue = true;
  cfg.scripts.reverse = reverse ? '捕捉反查脚本.txt' : null;
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  const tree = view.slot('escape');
  expect(text(tree)).toContain('不选则未出闪时以反查脚本收尾。');
  expect(nodes(tree).find((node) => node.props['data-slot'] === 'escape')!.props.className).not.toContain('bad');
  expect(find(tree, 'start').props.title).toBeUndefined();
});

// SPEC-09: 两种起始队首都用现有的六个脚本槽，旧版的两个同步槽不显示。队首在条件下面选，托管时整块没有。
it.each((['off', 'noSync', 'sync'] as const).flatMap((syncMode) => [false, true].flatMap((starterAuto) => [false, true].map((legacy) => ({ syncMode, starterAuto, legacy })))))(
  '队首 $syncMode、御三家托管 $starterAuto、留有旧槽 $legacy 时按有效模式显示性格', ({ syncMode, starterAuto, legacy }) => {
    const cfg = readyHunt(new SampleBackend());
    Object.assign(cfg, { syncMode, starterAuto, target: { ...cfg.target, species: 393 }, scripts: { ...cfg.scripts, ...(legacy ? { sync_switch: 'old-switch.txt', sync_shiny: 'old-shiny.txt' } : {}) } });
    const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
    find(view(), 'target-group').props.onClick({ detail: 1 });
    const tree = view(), words = text(tree), visible = !starterAuto && syncMode !== 'off';
    expect(nodes(tree).some((node) => node.props.id === 'hunt-sync-mode')).toBe(!starterAuto);
    expect(nodes(tree).some((node) => node.props['aria-label'] === '同步性格')).toBe(visible);
    for (const part of ['游戏重开后以此为准', '$精灵切换开关 = 1', '_瞬移精灵槽位']) expect(words.includes(part), part).toBe(!starterAuto);
    expect(nodes(tree).filter((node) => node.props.className === 'hs-cond').some((node) => text(node).startsWith(syncMode === 'sync' ? '队首同步特性（尚未选择性格）' : '队首为普通特性，双表查询'))).toBe(visible);
    expect(words.includes('配置文件中仍留有旧版同步脚本')).toBe(!starterAuto && legacy);
    const slots = nodes(view.go('scripts')).flatMap((node) => node.props['data-slot'] ?? []);
    expect(slots).toEqual(starterAuto ? [] : ['seed', 'advance', 'transition', 'shiny', 'reverse', 'escape']);
    expect(text(view())).not.toMatch(/old-(switch|shiny)/);
  });

// SPEC-20: 普通和托管共用一个「出闪自动录像」开关。
it.each([false, true].flatMap((starterAuto) => [false, true].map((enabled) => ({ starterAuto, enabled }))))(
  '御三家托管 $starterAuto 时共用一个出闪自动录像开关，状态 $enabled', ({ starterAuto, enabled }) => {
    const cfg = readyHunt(new SampleBackend());
    Object.assign(cfg, { starterAuto, autoRecordOnShiny: enabled, target: { ...cfg.target, species: 393 } });
    const setCfg = vi.fn();
    const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
    expect(text(listed(view(), 'more'))).toContain(enabled ? '出闪自动录像' : '出闪不录像');
    const inputs = nodes(view.go('more')).filter((node) => node.props.id === 'hunt-auto-record-on-shiny');
    expect(inputs.map((node) => node.props.checked)).toEqual([enabled]);
    inputs[0].props.onChange({ target: { checked: !enabled } });
    expect(setCfg).toHaveBeenCalledWith(expect.objectContaining({ autoRecordOnShiny: !enabled }));
  });

// SPEC-09: 旧槽字段兼容往返，两种队首状态均只用六个脚本槽通过预检。
it.each((['sync', 'noSync'] as const).flatMap((mode) => [false, true].map((legacy) => ({ mode, legacy }))))('预检与重开 $mode / 旧槽 $legacy', async ({ mode, legacy }) => {
  const backend = new SampleBackend();
  const config = readyHunt(backend);
  const scripts = { ...config.scripts, reverse: '捕捉反查脚本.txt', transition: '达克莱伊过场.txt', escape: '我的/逃跑.txt',
    ...(legacy ? { sync_switch: 'old-switch.txt', sync_shiny: 'old-shiny.txt' } : {}) };
  await settle(backend.request('hunt.saveConfig', { config: { ...config, scripts, syncMode: mode, syncNature: '固执' } }));
  const reopened = await settle(backend.request('hunt.getConfig', {}));
  expect(reopened.scripts).toEqual(scripts);
  const result = await backend.request('hunt.preflight', { config: reopened });
  const items = Array.isArray(result) ? result : result.items;
  expect(missingRequired(items)).toEqual([]);
  expect(items.some(({ id }) => id === 'sync_switch' || id === 'sync_shiny')).toBe(false);
});

// SPEC-12: 自定义脚本刷御三家仍看战斗按钮，但阈值取普通模式并允许关闭。
it.each([
  ...[387, 390, 393].flatMap((species) => [false, true].map((managed) => ({ species, managed, battle: true }))),
  ...[483, 493].map((species) => ({ species, managed: false, battle: false })),
])('判闪提示按物种、阈值按模式 $species / $managed', ({ species, managed, battle }) => {
  const backend = new SampleBackend();
  const cfg = readyHunt(backend);
  cfg.target = { ...cfg.target, species };
  cfg.starterAuto = managed;
  cfg.shinyThresholdSec = 4.5;
  cfg.starterShinyThresholdSec = 5.5;
  const setCfg = vi.fn();
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
  const tree = view.go('timing');
  const input = nodes(tree).find((node) => node.props.testId === 'shiny-num')!;
  expect(input.props.value).toBe(managed ? 5.5 : 4.5);
  expect(input.props.min).toBe(managed ? 0.05 : 0);
  input.props.onChange(6.5);
  expect(setCfg).toHaveBeenCalledWith(expect.objectContaining({
    shinyThresholdSec: managed ? 4.5 : 6.5, starterShinyThresholdSec: managed ? 6.5 : 5.5,
  }));
  expect(text(tree)).toContain(`${battle ? '自放出宝可梦至战斗按钮出现' : '两段出场文字'}的间隔达到此值即停机`);
  expect(text(tree).includes('设为 0 则关闭')).toBe(!managed);
  expect(text(listed(tree, 'timing'))).toContain(`判闪阈值 ${managed ? '5.50' : '4.50'} 秒`);
  if (!managed) {
    cfg.shinyThresholdSec = 0;
    expect(text(find(view(), 'stage-timing'))).toContain('自动判闪已关闭');
    expect(text(listed(view(), 'timing'))).toContain('自动判闪已关闭');
  }
});

// SPEC-11/12: 历史结果依据判闪证据，未识别与关闭判闪都需要人工核对。
it.each([
  { threshold: 0, recognized: true, outcome: 'unknown' },
  { threshold: 5, recognized: true, outcome: 'notShiny' },
  { threshold: 4.71, recognized: true, outcome: 'notShiny' },
  { threshold: 5, recognized: false, outcome: 'unknown' },
  { threshold: 4, recognized: false, outcome: 'unknown' },
] as const)('历史结果 $threshold 秒 / 识别成功 $recognized → $outcome', async ({ threshold, recognized, outcome }) => {
  // 使用固定历史回执核对展示与筛选；判闪阈值和识别状态的判定由 Rust 场景测试覆盖。
  const runId = 'history';
  const record: RoundSummary = { runId, round: 1, kind: 'hunt', startedAt: 1, endedAt: 2, outcome,
    frozen: { species: 493, strategy: 'fixed', delay: 80, scriptWaitFrames: 36, shinyThresholdSec: threshold },
    candidateCount: 0, warnings: recognized ? [] : ['未识别到判闪对话'], researchCount: 0 };
  const request = vi.fn(async (command: string) => command === 'records.rounds' ? [record] : []);
  disconnect = connectBackend({ request: request as never, subscribe: () => () => {} });
  setState(() => ({ connected: true }));
  const label = outcome === 'unknown' ? '未判定，待人工核对' : '未出闪';
  expect(OUTCOME[outcome].l).toBe(label);
  expect(OUTCOME.unknown.tone).not.toBe(OUTCOME.notShiny.tone);
  const page = RecordsPage() as Node;
  const view = mount(() => (page.type as (props: Node['props']) => ReactNode)(page.props));
  view();
  await vi.advanceTimersByTimeAsync(160);
  expect(request).toHaveBeenCalledWith('records.rounds', expect.any(Object));
  expect(text(view())).toContain(label);
  nodes(view()).find((node) => node.props.options?.some(({ v }: { v: string }) => v === 'issue'))!.props.onChange('issue');
  expect(text(view()).includes(label)).toBe(outcome === 'unknown');
});

// SPEC-03：原反例：「1 PK NPC 校正」关着、时间延迟空着，补填 2.5 时敲完 2 就算填好，输入框当场收走，写进文件的是 2。
// 台面和弹窗两处都一样：敲字期间输入框一直在，焦点离开后才收起，存下的是敲完的数。
it.each((['台面', '弹窗'] as const).flatMap((where) => [2, 11, 20261224].map((seed) => ({ where, seed }))))('$where 关着校正开关补填时间延迟，逐字输入不丢数 seed=$seed', async ({ where, seed }) => {
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  const backend = new SampleBackend();
  disconnect = connectBackend(backend);
  const base = { ...backend.seedConfigs.find(({ id }) => id === 'config_cave.json')!, onePkNpc: false };
  setState(() => ({ connected: true, seedConfigs: [base] }));
  for (let round = 0; round < 12; round += 1) {
    const typed = round ? `${n(3) ? n(30) : ''}${n(4) ? `.${n(100)}` : ''}` || '0' : '2.5';
    if (where === '台面') editSeedDraft(base, { advanced: { ...base.advanced, timeDelay: NaN } });
    else { await beginSeedEdit('edit', base.id, 'hunt.seed'); updateSeedEdit({ advanced: { ...base.advanced, timeDelay: NaN } }); }
    const draw = mount(() => (where === '台面' ? SeedParams({ c: base }) : SeedEditCard({ testId: 'test' })));
    const field = () => nodes(draw()).find((node) => node.type === 'input' && (node.props.id === 'seed-time-delay' || node.props['data-testid'] === 'par-time'));
    field()!.props.onFocus();
    for (let i = 1; i <= typed.length; i += 1) {
      const text = typed.slice(0, i);
      expect(field(), `「${typed}」敲到第 ${i} 个字`).toBeDefined();
      field()!.props.onChange({ currentTarget: { valueAsNumber: text === '.' ? NaN : Number(text) } });
    }
    const saved = () => (where === '台面' ? getState().seedDrafts[base.id] ?? base : getState().seedEdit!.cfg).advanced.timeDelay;
    expect(saved(), typed).toBe(Number(typed));
    field()!.props.onBlur();
    expect(field(), `「${typed}」填好离开后收起`).toBeUndefined();
    draw.unmount();
    cancelSeedEdit();
  }
});

// SPEC-03/15: 时间延迟只能保存非负有限秒数，Timeline NPC 的 -1 继续表示历史哨兵。
it.each([-1, -0.01, 0, 0.25, 1000, Number.NaN, Number.POSITIVE_INFINITY])('时间延迟 %s 的输入约束与预览保存一致', async (timeDelay) => {
  const backend = new SampleBackend();
  disconnect = connectBackend(backend);
  const base = backend.seedConfigs.find(({ id }) => id === 'config_transition.json')!;
  const config = { ...base, advanced: { ...base.advanced, timeDelay, timelineNpc: -1 } };
  setState(() => ({ seedConfigs: backend.seedConfigs, seedEdit: { mode: 'edit', baseId: base.id, cfg: { ...structuredClone(base), onePkNpc: true }, opened: base, page: 'hunt', scope: 'hunt.seed', seq: 1, template: null } }));
  const field = mount(() => seedPick({ id: base.id, kinds: undefined }));
  const editorNode = nodes(field()).find((node) => typeof node.type === 'function' && node.type.name === 'SeedEditCard')!;
  const editor = mount(() => (editorNode.type as (p: Node['props']) => ReactNode)(editorNode.props));
  const input = nodes(editor()).find((node) => node.props.id === 'seed-time-delay');
  expect(input?.props).toMatchObject({ min: 0, step: 'any' });
  input!.props.onChange({ currentTarget: { valueAsNumber: timeDelay } });
  const valid = Number.isFinite(timeDelay) && timeDelay >= 0;
  expect(find(editor(), 'seed-save').props.disabled).toBe(!valid);
  expect(getState().seedEdit?.cfg.advanced).toMatchObject({ timeDelay, timelineNpc: base.advanced.timelineNpc });
  const request = backend.request('config.saveSeed', { config, mode: 'update' });
  const check = valid ? expect(request).resolves.toMatchObject({ advanced: { timeDelay, timelineNpc: -1 } })
    : expect(request).rejects.toThrow('时间延迟须为不小于 0 的秒数。');
  await vi.advanceTimersByTimeAsync(160);
  await check;
});

// SPEC-32：档案取自 BDSP 共享存档。磁盘上的档案只是副本，页面按当前存档展示和提交；
// 切换存档立即生效，不算定点配置的未保存修改。
it.each([
  { version: 'BD', tid: 0, sid: 65535 },
  { version: 'SP', tid: 65535, sid: 0 },
  { version: 'SP', tid: 32123, sid: 54321 },
] as const)('切换到存档 $version/$tid/$sid 后预检、保存都提交该档案', async (profile) => {
  const backend = new SampleBackend();
  backend.hunt = { ...readyHunt(backend), profile: { version: 'SP', tid: 1, sid: 2 } };
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs, devices: backend.devices }));
  const request = vi.spyOn(backend, 'request');
  const page = await reopenHunt();
  expect(page().cfg.profile).toEqual({ version: 'BD', tid: 12345, sid: 54321 });
  expect(page().dirty).toBe(false);
  await settle(saveSaves({ active: '2', saves: [...DEFAULT_SAVES.saves, { id: '2', name: '新存档', ...profile, layout: {} }] }));
  expect(page().cfg.profile).toEqual(profile);
  expect(page().dirty).toBe(false);
  const view = mount(() => HuntConfigView(page()));
  view();
  await vi.advanceTimersByTimeAsync(300);
  expect(request).toHaveBeenCalledWith('hunt.preflight', expect.objectContaining({ config: expect.objectContaining({ profile }) }));
  page().setCfg({ ...page().cfg, range: 54321 });
  await settle(saveOf(view()).run());
  expect(backend.hunt.profile).toEqual(profile);
  expect(page().dirty).toBe(false);
});

// SPEC-08: 同物种两个桶可有相同轮号，未保存的物种/模式草稿必须随操作明确传输。
it.each([387, 390, 393].flatMap((species) => [true, false].map((starter) => ({ species, starter }))))(
  '划除第 1 轮明确指向物种 $species 的 starter=$starter 桶', async ({ species, starter }) => {
    const delay = { strategy: 'fixed', base: 72, window: 5, nextEstimate: 72 } as const;
    const request = vi.fn(async (command: string) => command === 'hunt.delaySamples'
      ? { delay, total: 1, rows: [{ round: 1, observedAt: '', candidates: [72], excluded: false, status: 'fixed_strategy' }] }
      : { ok: true });
    disconnect = connectBackend({ request: request as never, subscribe: () => () => {} });
    const onChange = vi.fn();
    const view = mount(() => HuntDelayModal({ delay, species, starter, onClose: vi.fn(), onSamplesChanged: vi.fn(), onChange }));
    view();
    await vi.advanceTimersByTimeAsync(160);
    button(view(), '划除').props.onClick();
    await vi.advanceTimersByTimeAsync(160);
    expect(request).toHaveBeenCalledWith('hunt.setDelaySampleExcluded', { species, starter, round: 1, excluded: true });
    expect(onChange).not.toHaveBeenCalled();
  },
);

// SPEC-08: 预检的有效估算只影响显示。反复选择物种、切换托管和保存阈值不会创建 Delay 草稿。
it.each([[387, 390, 393, 493, 387], [393, 493, 390, 387, 393]].map((sequence) => ({ sequence })))(
  '界面在 $sequence 间交替显示预检估算，保存不提交策略', async ({ sequence }) => {
    const backend = new SampleBackend();
    const saved = readyHunt(backend);
    let cfg = saved;
    backend.hunt = saved;
    const display: Record<number, number> = { 387: 71, 390: 73, 393: 77, 493: 101 };
    // 夹具刻意让有效估算与配置默认值不同，检查表单实际消费预检响应。
    replayHuntChecks(backend, (config) => [{
      id: 'delay', group: 'target', label: 'delay 策略', status: 'ok', required: true,
      delay: { ...saved.delay, strategy: 'last', nextEstimate: display[config.target.species] },
    }]);
    disconnect = connectBackend(backend);
    setState(() => ({ seedConfigs: backend.seedConfigs, connected: true, devices: backend.devices }));
    const applySaved = vi.fn((draft: HuntConfig, _saved: HuntConfig) => draft);
    const view = openStage(() => ({ cfg, savedConfig: saved, setCfg: (next) => { cfg = next; }, dirty: true, applySaved }));
    for (const species of sequence) {
      find(view(), 'change-target').props.onClick({ detail: 1 });
      nodes(view()).find(({ type }) => type === SpeciesPicker)!.props.onChange(species);
      view();
      if (species !== 493) nodes(find(view(), 'starter-toggle')).find((node) => node.type === 'input')!.props.onChange({ target: { checked: true } });
      const timing = view.go('timing');
      nodes(timing).find(({ props }) => props.testId === 'shiny-num')!.props.onChange(6.25);
      view();
      await vi.advanceTimersByTimeAsync(160);
      expect(nodes(view()).find(({ props }) => props.testId === 'delay-num')!.props.value).toBe(display[species]);
      expect(text(listed(view(), 'timing'))).toContain(`delay ${display[species]}`);
      await find(view(), 'save-config').props.onClick();
      const submitted = applySaved.mock.calls.at(-1)![0];
      expect(submitted.target.species).toBe(species);
      expect(submitted.starterAuto).toBe(species !== 493);
      expect(huntDelayUpdates(submitted, saved)).toEqual([]);
      expect(submitted.delay).toEqual(saved.delay);
    }
  },
);

/** 顶栏的保存与放弃，没有改动时为空。 */
const saveOf = (tree: ReactNode) => (tree as Node).props.save as { run: () => Promise<void>; drop: () => void; off: boolean };
// SPEC-26/27/9C：每次用全新的 Hook 实例模拟返回定点页，保留真实的跨页草稿。
async function reopenHunt() {
  const page = mount(() => HuntPage());
  page();
  await vi.advanceTimersByTimeAsync(160);
  return () => (page() as Node).props as Parameters<typeof HuntConfigView>[0];
}

// SPEC-08/9C：物种和托管开关决定实际执行的配方。切页后两处各改其中一项，不能拼出
// 493 托管、从校正开始托管，或把 387 的托管开关套到另一只御三家上。
it.each(([493, 390, 'correction'] as const).flatMap((change) => [false, true].map((savedMode) => ({ change, savedMode }))))(
  '切页时另一处保存托管=$savedMode，冲突项 $change 随最新配置，独立编辑保留', async ({ change, savedMode }) => {
    const backend = new SampleBackend();
    backend.hunt = { ...readyHunt(backend), target: { ...backend.hunt.target, species: 387 }, starterAuto: false, start: 'capture' };
    disconnect = connectBackend(backend);
    setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
    const request = vi.spyOn(backend, 'request');
    const { cfg, setCfg } = (await reopenHunt())();
    const managed = { ...cfg, starterAuto: true };
    const other: HuntConfig = change === 'correction' ? { ...cfg, start: 'correction' }
      : { ...cfg, target: { ...cfg.target, species: change }, start: 'script' };
    const [edited, saved] = savedMode ? [other, managed] : [managed, other];
    const target = { ...edited.target, groups: [...edited.target.groups, ...edited.target.groups] };
    setCfg({ ...edited, target, shinyThresholdSec: 7.5 });
    backend.hunt = { ...saved, range: 54321 };
    const current = await reopenHunt();
    expect(current().cfg).toMatchObject({
      target: change === 'correction' ? target : saved.target,
      starterAuto: saved.starterAuto, start: change === 'correction' ? saved.start : 'script',
      shinyThresholdSec: 7.5, range: 54321,
    });
    const view = mount(() => HuntConfigView(current()));
    view();
    await vi.advanceTimersByTimeAsync(300);
    expect(request).toHaveBeenCalledWith('hunt.preflight', expect.objectContaining({ config: current().cfg }));
    expect(request.mock.calls.some(([cmd]) => cmd === 'hunt.saveConfig')).toBe(false);
    saveOf(view()).drop();
    expect(current().cfg).toEqual(current().savedConfig);
  },
);

// SPEC-26/27/9C：未保存的阈值、脚本、档案与显式策略须重新预检。
it.each([false, true].flatMap((starter) => [false, true].map((conflict) => ({ starter, conflict }))))(
  '定点草稿在切页后保留未冲突的编辑并按桶合并策略 托管=$starter 冲突=$conflict', async ({ starter, conflict }) => {
    const backend = new SampleBackend();
    const species = starter ? 387 : 493;
    const threshold = starter ? 'starterShinyThresholdSec' : 'shinyThresholdSec';
    backend.hunt = { ...readyHunt(backend), starterAuto: starter, target: { ...backend.hunt.target, species } };
    disconnect = connectBackend(backend);
    setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
    const request = vi.spyOn(backend, 'request');
    const page = await reopenHunt();
    const { cfg, setCfg } = page();
    const update = (id: number, base: number) => ({ species: id, starter, delay: { ...cfg.delay, base, nextEstimate: base } });
    const updates = [update(species, 71), update(390, 70)];
    await backend.request('scripts.save', { path: 'reverse.txt', text: 'A 1' });
    setCfg(applyHuntDelayUpdates({ ...cfg, [threshold]: 7.5, scripts: { ...cfg.scripts, reverse: 'reverse.txt' } }, updates));
    expect(request.mock.calls.some(([cmd]) => cmd === 'hunt.saveConfig')).toBe(false);
    // 另一处改了不同脚本和档案副本。只有同一字段及同一物种/模式的策略发生冲突时，以最新保存为准；
    // 档案始终跟随当前存档（SPEC-32）。
    backend.hunt = applyHuntDelayUpdates({ ...cfg, [threshold]: conflict ? 4.8 : cfg[threshold], range: 54321,
      scripts: { ...cfg.scripts, shiny: '达克莱伊.txt' }, profile: { ...cfg.profile!, sid: 111 } },
    [{ ...update(387, 73), starter: !starter }, ...(conflict ? [update(species, 74)] : [])]);
    const restored = await reopenHunt();
    const view = mount(() => HuntConfigView(restored()));
    expect(restored().dirty).toBe(true);
    expect(restored().cfg).toMatchObject({ [threshold]: conflict ? 4.8 : 7.5, range: 54321, profile: { version: 'BD', tid: 12345, sid: 54321 },
      scripts: { shiny: '达克莱伊.txt', reverse: 'reverse.txt' } });
    const expected = applyHuntDelayUpdates(restored().savedConfig, conflict ? updates.slice(1) : updates);
    expect(restored().cfg.delaysBySpecies).toEqual(expected.delaysBySpecies);
    expect(restored().cfg.starterDelaysBySpecies).toEqual(expected.starterDelaysBySpecies);
    view();
    await vi.advanceTimersByTimeAsync(300);
    expect(request).toHaveBeenCalledWith('hunt.preflight', expect.objectContaining({ config: restored().cfg,
      delayUpdates: huntDelayUpdates(expected, restored().savedConfig) }));
    if (conflict) saveOf(view()).drop();
    else await settle(saveOf(view()).run());
    expect(restored().dirty).toBe(false);
    const final = await reopenHunt();
    expect(final().dirty).toBe(false);
    expect(final().cfg.scripts.reverse).toBe(conflict ? null : 'reverse.txt');
    expect(final().cfg[threshold]).toBe(conflict ? 4.8 : 7.5);
  },
);

// 运行中改配置：每轮只重读同一只精灵的筛选、判闪阈值和 delay，其余在开始时冻结。逐个改一项，说明的生效时机要和后端一致。
it.each([false, true].flatMap((starter) => [387, 393].map((running) => ({ starter, running }))))('运行中改每一项都归到正确的生效时机 托管=$starter 本次精灵=$running', ({ starter, running }) => {
  const before = readyHunt(new SampleBackend());
  Object.assign(before, { target: { species: 387, groups: [{}] }, starterAuto: starter });
  const same = running === 387, delay = { ...before.delay, strategy: 'fixed' as const, base: 9, nextEstimate: 9 };
  const cases: [Partial<HuntConfig>, 'next' | 'restart', string][] = [
    [{ target: { species: 387, groups: [{ shiny: 'star' }] } }, same ? 'next' : 'restart', same ? '目标条件' : '目标宝可梦'],
    [{ target: { species: 493, groups: [{}] } }, 'restart', '目标宝可梦'],
    [{ shinyThresholdSec: 8 }, starter ? 'restart' : 'next', '判闪阈值'],
    [{ starterShinyThresholdSec: 8 }, starter ? 'next' : 'restart', '判闪阈值'],
    [{ delaysBySpecies: { 387: delay } }, same && !starter ? 'next' : 'restart', 'delay'],
    [{ starterDelaysBySpecies: { 387: delay } }, same && starter ? 'next' : 'restart', 'delay'],
    [{ scripts: { ...before.scripts, shiny: '别的.txt' } }, 'restart', '脚本'],
    [{ seedConfigId: 'other.json' }, 'restart', '测种配置'],
    [{ range: 3 }, 'restart', '搜索与校正'],
    [{ loop: { kind: 'infinite' } }, 'restart', '运行次数'],
    [{ escapeContinue: true }, 'restart', '逃跑续搜'],
    [{ autoRecordOnShiny: false }, 'restart', '出闪录像'],
  ];
  expect(runChanges(before, structuredClone(before), running, starter)).toEqual({ next: [], restart: [] });
  for (const [patch, when, name] of cases) expect(runChanges(before, { ...before, ...patch }, running, starter), JSON.stringify(patch)).toEqual({ next: [], restart: [], [when]: [name] });
});

// SPEC-19：逃跑续搜要靠判闪结论，运行中把阈值存成 0 会让下一轮直接停机，保存前就要拦住。
it.each([false, true].flatMap((escape) => [false, true].flatMap((starter) => [0, 4].map((threshold) => ({ escape, starter, threshold })))))(
  '运行中保存判闪阈值 $threshold，逃跑续搜=$escape 托管=$starter', async ({ escape, starter, threshold }) => {
    const backend = new SampleBackend(), request = vi.spyOn(backend, 'request');
    disconnect = connectBackend(backend);
    setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
    const saved = { ...readyHunt(backend), escapeContinue: escape, starterAuto: starter, shinyThresholdSec: 5 };
    saved.target = { ...saved.target, species: 387 };
    const run = { runId: `r-${escape}-${starter}-${threshold}`, kind: starter ? 'starter' : 'hunt', status: 'running', phase: 'search', phaseLabel: '搜索', round: 1 } as never;
    const applySaved = vi.fn();
    const view = openStage(() => ({ cfg: { ...saved, shinyThresholdSec: threshold }, savedConfig: saved, dirty: true, setCfg: vi.fn(), applySaved, run }));
    const blocked = escape && !starter && threshold === 0;
    expect(find(view(), 'save-config').props.disabled).toBe(blocked);
    expect(text(view()).includes('本次运行已开启逃跑续搜，判闪阈值须大于 0')).toBe(blocked);
    await settle(find(view(), 'save-config').props.onClick());
    expect(request.mock.calls.some(([cmd]) => cmd === 'hunt.saveConfig')).toBe(!blocked);
    expect(applySaved).toHaveBeenCalledTimes(blocked ? 0 : 1);
    expect(find(view(), 'start')).toBeUndefined();
    expect(text(find(view(), 'to-run'))).toContain('返回运行页');
  });

// SPEC-15/9C：运行读的是磁盘上的测种配置。页面上改过的参数在启动前写回文件；写不进去就不启动，启动被拒时任务配置仍是草稿。
it.each(['都成功', '参数写不进去', '启动被拒'] as const)('点开始前先写回页面上改过的测种参数：%s', async (step) => {
  const backend = new SampleBackend(), raw = backend.request.bind(backend), order: string[] = [];
  vi.spyOn(backend, 'request').mockImplementation(async (command, payload) => {
    if (command === 'config.saveSeed' || command === 'hunt.start' || command === 'hunt.saveConfig') order.push(command);
    if (command === 'hunt.preflight') return { items: [], requestId: (payload as { requestId: string }).requestId, configRevision: (payload as { configRevision: number }).configRevision } as never;
    if (command === 'config.saveSeed' && step === '参数写不进去') throw new Error('磁盘已满');
    if (command === 'hunt.start') { if (step === '启动被拒') throw new Error('设备被占用'); return { runId: 'x', config: (payload as { config: HuntConfig }).config } as never; }
    return raw(command, payload);
  });
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: structuredClone(backend.seedConfigs), devices: backend.devices }));
  const cfg = readyHunt(backend), applySaved = vi.fn(), base = getState().seedConfigs.find((c) => c.id === cfg.seedConfigId)!;
  const view = openStage(() => ({ cfg, savedConfig: cfg, dirty: false, setCfg: vi.fn(), applySaved }));
  view();
  editSeedDraft(base, { npc: base.npc + 1 });
  view();
  await vi.advanceTimersByTimeAsync(300);
  expect(find(view(), 'start').props.disabled).toBe(false);
  await settle(find(view(), 'start').props.onClick());
  expect(order).toEqual(step === '参数写不进去' ? ['config.saveSeed'] : ['config.saveSeed', 'hunt.start']);
  expect(applySaved).toHaveBeenCalledTimes(step === '都成功' ? 1 : 0);
  expect(Object.keys(getState().seedDrafts)).toEqual(step === '参数写不进去' ? [base.id] : []);
  expect(getState().toasts.at(-1)?.text ?? '').toContain({ 都成功: '', 参数写不进去: '磁盘已满', 启动被拒: '设备被占用' }[step]);
});

// SPEC-9C：保存期间继续编辑，包括手动改回原值。切页重读到更新的保存后，旧页回执也不得接管新草稿。
it.each([4, 8])('保存 7.5 秒期间改成 %i 秒，回执到达后保留该编辑', async (later) => {
  const backend = new SampleBackend();
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
  const page = mount(() => HuntPage());
  page();
  await vi.advanceTimersByTimeAsync(160);
  const form = () => (page() as Node).props as Parameters<typeof HuntConfigView>[0];
  const submitted = { ...form().cfg, shinyThresholdSec: 7.5 };
  form().setCfg(submitted);
  const receipt = form().applySaved;
  form().setCfg({ ...submitted, shinyThresholdSec: later });
  receipt(submitted, submitted);
  expect(form().savedConfig.shinyThresholdSec).toBe(7.5);
  expect(form().cfg.shinyThresholdSec).toBe(later);
  expect(form().dirty).toBe(true);
  backend.hunt = { ...submitted, shinyThresholdSec: 4.8 };
  const reopened = mount(() => HuntPage());
  reopened();
  await vi.advanceTimersByTimeAsync(160);
  const current = () => (reopened() as Node).props as Parameters<typeof HuntConfigView>[0];
  current().setCfg({ ...current().cfg, range: 3333 });
  receipt(submitted, submitted);
  expect(current().cfg).toMatchObject({ range: 3333, shinyThresholdSec: 4.8 });
  expect(current().savedConfig.shinyThresholdSec).toBe(4.8);
});

// SPEC-9C: 点击启动与单独保存是两条不同事务，启动失败不能先写盘或把编辑中草稿标记为已保存。
it.each([387, 390, 393, 493].flatMap((species) => [false, true].flatMap((accept) => [false, true].map((editDelay) => ({ species, accept, editDelay })))))(
  '启动仅一次提交 $species，接受=$accept，修改策略=$editDelay', async ({ species, accept, editDelay }) => {
    const initial = readyHunt(new SampleBackend());
    const starter = species !== 493;
    const baseline = { ...initial, starterAuto: starter, target: { ...initial.target, species }, shinyThresholdSec: 4 };
    let persisted = structuredClone(baseline);
    const updates = editDelay ? [{ species, starter, delay: { ...initial.delay, base: 72, nextEstimate: 72 } }] : [];
    // 让回执含服务端新值，区分提交的草稿与真正落盘的配置。
    const accepted = applyHuntDelayUpdates({ ...baseline, shinyThresholdSec: 7.5, range: 12345 }, updates);
    const request = vi.fn(async (command: string, payload: Record<string, any>) => {
      if (command === 'hunt.getConfig') return structuredClone(persisted);
      if (command === 'saves.get') return structuredClone(DEFAULT_SAVES);
      if (command === 'hunt.preflight') return { items: [], configRevision: payload.configRevision, requestId: payload.requestId };
      if (command === 'hunt.saveConfig') { persisted = structuredClone(payload.config); return persisted; }
      if (command === 'hunt.start') {
        if (!accept) throw new Error('启动时设备被占用');
        persisted = structuredClone(accepted);
        return { runId: 'accepted', config: persisted };
      }
      return [];
    });
    disconnect = connectBackend({ request: request as never, subscribe: () => () => {} });
    setState(() => ({ connected: true, seedConfigs: new SampleBackend().seedConfigs }));
    const page = mount(() => HuntPage());
    page();
    await vi.advanceTimersByTimeAsync(160);
    const draft = applyHuntDelayUpdates({ ...(page() as Node).props.cfg, shinyThresholdSec: 7.5 }, updates);
    (page() as Node).props.setCfg(draft);
    const view = mount(() => HuntConfigView((page() as Node).props as Parameters<typeof HuntConfigView>[0]));
    view();
    await vi.advanceTimersByTimeAsync(160);
    const start = find(view(), 'start');
    expect(start.props.disabled).toBe(false);
    request.mockClear();
    await start.props.onClick();
    expect(persisted).toEqual(accept ? accepted : baseline);
    expect(request.mock.calls).toEqual([['hunt.start', { config: draft, delayUpdates: updates }]]);
    const state = (page() as Node).props;
    expect(state.savedConfig).toMatchObject(accept ? accepted : baseline);
    expect(state.cfg).toMatchObject(accept ? accepted : draft);
    expect(state.dirty).toBe(!accept);
    if (!accept) {
      request.mockClear();
      await saveOf(view()).run();
      expect(request.mock.calls).toEqual([['hunt.saveConfig', { config: draft, delayUpdates: updates }]]);
      expect((page() as Node).props.dirty).toBe(false);
    }
  },
);

const panel = (species: number, groups: HuntConfig['target']['groups'], onChange: (target: HuntConfig['target']) => void = vi.fn(), at: 'species' | number = 0) =>
  TargetPanel({ value: { species, groups }, at, onChange });
// SPEC-21/9C：旧档含空白的有效名称仍应选中，打开看一眼不能把旧译名或编号改写成不限。
it('定点条件编辑显示实际生效的旧名称，未编辑时保留原值', () => {
  for (const byId of [false, true]) {
    const value = { natures: [' 胆小 '], ...(byId ? { characteristicIds: [15], characteristics: ['无效旧名称'] } : { characteristics: [' 喜欢跑步 '] }) };
    const onChange = vi.fn();
    const render = mount(() => panel(491, [value], onChange)), tree = render();
    const selected = (id: string) => nodes(tree).find((node) => node.props.testId === id)!.props.value;
    expect.soft(selected('nature-multi')).toEqual(['胆小']);
    expect.soft(selected('char-multi')).toEqual(['15']);
    expect(nodes(tree).some((node) => typeof node.type === 'function' && text(node.props.children) === `${RULE_TEXT}。`)).toBe(true);
    render();
    expect(onChange).not.toHaveBeenCalled();
    // 只动别的条件时，旧文字也原样带回去。
    filterKey(render(), 'shiny').props.onClick();
    render();
    expect(onChange).toHaveBeenLastCalledWith({ species: 491, groups: [expect.objectContaining(value)] });
  }
});

// 条件组编辑：每项条件是一个开关，未启用时不显示选项；关闭后该项回到不限。
const filterKey = (tree: ReactNode, k: string) => nodes(tree).find((node) => node.props['data-filter'] === k)!;
const filterSection = (tree: ReactNode, k: string) => nodes(tree).find((node) => node.props['data-sec'] === k);
const inside = (node: Node | undefined, type: unknown) => node && nodes(node.props.children).find((child) => child.type === type);
it('条件项打开后显示选项，关闭后写回的结果里没有这一项', () => {
  const onChange = vi.fn();
  const render = mount(() => panel(393, [{ shiny: 'either', natures: ['胆小'] }], onChange));
  let tree = render();
  expect(filterKey(tree, 'shiny').props['aria-pressed']).toBe(true);
  expect(filterKey(tree, 'gender').props['aria-pressed']).toBe(false);
  expect(filterSection(tree, 'gender')).toBeUndefined();
  filterKey(tree, 'gender').props.onClick();
  tree = render();
  // 波加曼雄雌都有，没有无性别。
  expect(inside(filterSection(tree, 'gender'), Seg)!.props.options.map((o: { v: string }) => o.v)).toEqual(['male', 'female']);
  filterKey(tree, 'shiny').props.onClick();
  tree = render();
  expect(filterSection(tree, 'shiny')).toBeUndefined();
  expect(onChange).toHaveBeenLastCalledWith({ species: 393, groups: [{ natures: ['胆小'], gender: 'male' }] });
});

// 换精灵、增删和修改条件组都立即写回。随机操作与一份简单模型对照：每次写回的都是当下的样子，没变时不写，传入的对象不动，且至少剩一组。
it.each([7, 19, 20261223])('目标面板每一步写回的都和操作序列一致 seed=%i', (seed) => {
  let x = seed;
  const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
  const start = [{ natures: ['胆小'] }, { natures: ['内敛'] }];
  const model = { species: 493, groups: structuredClone(start), act: 0 };
  let last = JSON.stringify({ species: 493, groups: start });
  const onChange = vi.fn();
  const render = mount(() => panel(493, start, onChange, 'species'));
  const pickSpecies = [387, 491, 144, 493];
  const natures = ['固执', '开朗', '慎重'];
  for (let step = 0; step < 60; step++) {
    const tree = render();
    const tabs = nodes(tree).filter((node) => node.props['data-testid'] === 'group-tab');
    expect(tabs, `step=${step}`).toHaveLength(model.groups.length);
    switch (n(5)) {
      case 0: {
        find(tree, 'tab-species').props.onClick();
        const id = pickSpecies[n(4)];
        nodes(render()).find(({ type }) => type === SpeciesPicker)!.props.onChange(id);
        model.species = id;
        break;
      }
      case 1: {
        const multi = nodes(tree).find((node) => node.props.testId === 'nature-multi');
        if (!multi) break;
        const name = natures[n(3)];
        multi.props.onChange([name]);
        model.groups[model.act] = { ...model.groups[model.act], natures: [name] };
        break;
      }
      case 2: { const i = n(model.groups.length); tabs[i].props.onClick(); model.act = i; break; }
      case 3: find(tree, 'add-group').props.onClick(); model.groups.push(emptyGroup(model.species) as never); model.act = model.groups.length - 1; break;
      default: {
        const del = find(tree, 'del-group');
        // 看着精灵墙时没有删除按钮，看着某一组时只要不是最后一组就有。
        if (del) expect(model.groups.length, `step=${step}`).toBeGreaterThan(1);
        else if (!nodes(tree).some(({ type }) => type === SpeciesPicker)) expect(model.groups, `step=${step}`).toHaveLength(1);
        if (!del) break;
        del.props.onClick();
        model.groups.splice(model.act, 1);
        model.act = Math.max(0, model.act - 1);
      }
    }
    const before = onChange.mock.calls.length, now = JSON.stringify({ species: model.species, groups: model.groups.map((g) => normalizeTargetFilter(g)) });
    render();
    render();
    expect(onChange.mock.calls.length - before, `step=${step}`).toBe(now === last ? 0 : 1);
    if (now !== last) expect(JSON.stringify(onChange.mock.lastCall![0]), `step=${step}`).toBe(now);
    last = now;
  }
  expect(start).toEqual([{ natures: ['胆小'] }, { natures: ['内敛'] }]);
});

it.each([
  [493, 'gender'], [380, 'gender'], [144, 'ability'], [151, 'ability'], [151, 'shiny'],
] as const)('#%i 的%s只有一种可能，开关置灰并说明原因', (species, k) => {
  const tree = mount(() => panel(species, [{}]))();
  expect(filterKey(tree, k).props.disabled).toBe(true);
  expect(filterKey(tree, k).props.title).toBe(fixedReason(species, k));
});

it('换精灵后留下的不可能取值仍然显示并标出，可以取消', () => {
  // 达克莱伊保底 3V，只剩 6 种个性；旧条件里的 15（喜欢比谁跑得快）不可能出现。梦幻锁闪，星闪不会满足。
  const tree = mount(() => panel(491, [{ characteristicIds: [15] }]))();
  const multi = inside(filterSection(tree, 'characteristics'), SearchMulti)!;
  expect(multi.props.searchable).toBe(false);
  expect(multi.props.options.map((o: { value: string }) => o.value)).toEqual(['1', '6', '11', '21', '26', '15', '16']);
  expect(multi.props.options.filter((o: { warn?: string }) => o.warn).map((o: { value: string }) => o.value)).toEqual(['15']);
  expect(filterKey(tree, 'characteristics').props.className).toContain('bad');
  const mew = mount(() => panel(151, [{ shiny: 'star' }]))();
  expect(filterKey(mew, 'shiny').props.disabled).toBe(false);
  const seg = inside(filterSection(mew, 'shiny'), Seg)!;
  expect(seg.props.options.map((o: { v: string; attrs?: object }) => [o.v, !!o.attrs])).toEqual([['none', false], ['star', true]]);
});

// 审查反例（b4411bb6）：网关返回空检查项时启动检查区空着、空分组被样式隐藏；补齐与更换按钮的无障碍名称丢了对象。
// 用固定种子生成检查项组合，失败时按 seed/case 重放；第 0 例固定为空列表。
const CHECK_CASES = [5, 17, 20261218].flatMap((seed) => {
  let x = seed;
  const r = () => (x = (Math.imul(x, 1664525) + 1013904223) >>> 0) / 2 ** 32;
  const labels = ['撞闪脚本', '测种配置', '视频源', '伊机控', '测种脚本'];
  return Array.from({ length: 8 }, (_, i) => ({
    seed, i,
    checks: Array.from({ length: i === 0 ? 0 : Math.floor(r() * 5) }, (_, k): PreflightItem => {
      const status = (['ok', 'missing', 'warn'] as const)[Math.floor(r() * 3)];
      return { id: `c${k}`, label: labels[k], group: 'device', required: r() < 0.7, status, why: `原因 ${k}`,
        ...(status === 'missing' ? { fix: { kind: 'editSeedConfig' as const, configId: 'cfg' } } : {}) };
    }),
  }));
});
it.each(CHECK_CASES)('启动检查区始终有行，按钮名称含可见文字与对象 seed=$seed case=$i', async ({ checks }) => {
  const backend = new SampleBackend();
  replayHuntChecks(backend, () => checks);
  disconnect = connectBackend(backend);
  setState(() => ({ connected: true, seedConfigs: backend.seedConfigs }));
  const cfg = readyHunt(backend);
  const view = openStage(() => ({ cfg, savedConfig: cfg, dirty: false, setCfg: vi.fn(), applySaved: vi.fn() }));
  view();
  await vi.advanceTimersByTimeAsync(300);
  const tree = view();
  const rows = nodes(find(tree, 'preflight')).filter((node) => node.props.className === 'check');
  const shown = checks.filter((item) => item.required || item.status !== 'ok');
  expect(rows.length).toBe(Math.max(1, shown.length));
  if (!shown.length) expect(text(rows[0]).length).toBeGreaterThan(0);
  // 改目标的按钮就是精灵名，读屏念出来的名字要包含看得见的字。
  const change = find(tree, 'change-target');
  expect(change.props['aria-label']).toBeUndefined();
  expect(text(change)).toContain(spName(cfg.target.species));
  const miss = missingRequired(checks);
  const fix = find(tree, 'blocker-fix');
  if (miss.length === 1) {
    expect(fix.props['aria-label']).toBe(`补齐：${miss[0].label}`);
    expect(fix.props['aria-label']).toContain(text(fix.props.children));
  } else expect(fix).toBeUndefined();
});

// SPEC-08/9C：托管不能从校正开始，但配置里已经留着这个起点时仍要列出，玩家才看得到当前选择并改掉。
// 原反例：御三家开启托管、起点为「从校正开始」时，起点按钮组没有任何选中项。
it('起点按钮组总包含当前起点，托管时只在已选中时列出「从校正开始」', () => {
  for (const sp of SPECIES) for (const starterAuto of [false, true]) for (const start of ['script', 'capture', 'correction'] as const) {
    const cfg = readyHunt(new SampleBackend());
    Object.assign(cfg, { target: { ...cfg.target, species: sp.id }, starterAuto, start });
    const view = mount(() => HuntConfigView({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
    const seg = nodes(view()).find((node) => node.type === Seg && node.props.label === '起点')!;
    const values = seg.props.options.map((option: { v: string }) => option.v);
    const managed = starterAuto && isStarter(sp.id);
    expect(seg.props.value, `#${sp.id} ${starterAuto} ${start}`).toBe(start);
    expect(values, `#${sp.id} ${starterAuto} ${start}`).toEqual(['script', 'capture', ...(!managed || start === 'correction' ? ['correction'] : [])]);
  }
});

// 启动检查浮层无论悬停展开还是点击固定，Esc 都能收起。原反例：只靠悬停展开时按 Esc 没有反应。
it.each([{ ways: ['hover'] }, { ways: ['pin'] }, { ways: ['hover', 'pin'] }])('启动检查浮层经 $ways 展开后按 Esc 收起', ({ ways }) => {
  const cfg = readyHunt(new SampleBackend());
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  const check = () => find(view(), 'launch-check').props;
  if (ways.includes('hover')) nodes(view()).find((node) => node.props.onPointerEnter && String(node.props.className).startsWith('ab-check'))!.props.onPointerEnter();
  if (ways.includes('pin')) check().onClick();
  expect(check()['aria-expanded']).toBe(true);
  document.dispatchEvent(Object.assign(new Event('keydown'), { key: 'Escape' }));
  expect(check()['aria-expanded']).toBe(false);
  expect(check()['aria-pressed']).toBe(false);
});

// 原反例：切换存档的提交还没返回就关掉编辑框，提交失败后界面没有任何提示，玩家以为已经切换。
it.each([true, false])('存档提交失败时无论编辑框是否已关闭（%s）都能看到原因，当前存档不变', async (closed) => {
  const backend = new SampleBackend();
  const request = backend.request.bind(backend);
  let fail!: (error: Error) => void;
  vi.spyOn(backend, 'request').mockImplementation(async (command, payload) =>
    command === 'saves.save' ? new Promise<never>((_, reject) => { fail = reject; }) : request(command, payload));
  disconnect = connectBackend(backend);
  const two = { active: '1', saves: [...DEFAULT_SAVES.saves, { id: '2', name: '珍珠存档', version: 'SP' as const, tid: 1, sid: 2, layout: {} }] };
  setState((s) => ({ connected: true, saves: two, ui: { ...s.ui, modal: 'saves' } }));
  const view = mount(() => SavesModal());
  nodes(view()).find((node) => node.props.className === 'save-pick' && !node.props['aria-pressed'])!.props.onClick();
  if (closed) setState((s) => ({ ui: { ...s.ui, modal: null } }));
  fail(new Error('磁盘已满'));
  await vi.advanceTimersByTimeAsync(0);
  expect(getState().saves?.active).toBe('1');
  expect(getState().toasts.some((item) => item.text.includes('磁盘已满'))).toBe(closed);
  if (!closed) expect(text(view())).toContain('磁盘已满');
});

// 原反例：切换存档的提交还没返回时关掉编辑框再打开，新编辑框可以立刻再提交一次整表，后返回的一次覆盖前一次。
it.each([0, 1, 2])('存档提交进行中关闭再打开编辑框，第 %i 个存档的操作都不可用，直到提交结束', async (index) => {
  const backend = new SampleBackend();
  const request = backend.request.bind(backend);
  let done!: (value: unknown) => void;
  const save = vi.fn((payload: unknown) => new Promise((resolve) => { done = () => resolve(request('saves.save', payload as never)); }));
  vi.spyOn(backend, 'request').mockImplementation(async (command, payload) => (command === 'saves.save' ? save(payload) : request(command, payload)) as never);
  disconnect = connectBackend(backend);
  const three = { active: '0', saves: [0, 1, 2].map((i) => ({ id: String(i), name: `存档 ${i}`, version: 'BD' as const, tid: i, sid: i, layout: {} })) };
  await request('saves.save', { saves: three });
  setState((s) => ({ connected: true, saves: three, ui: { ...s.ui, modal: 'saves' } }));
  const first = mount(() => SavesModal());
  nodes(first()).find((node) => node.props.className === 'save-pick' && !node.props['aria-pressed'])!.props.onClick();
  first.unmount();
  const reopened = mount(() => SavesModal());
  const row = nodes(reopened()).filter((node) => node.props['data-save'] !== undefined)[index];
  for (const control of nodes(row.props.children).filter((node) => node.type === 'button')) expect(control.props.disabled, `${index} ${text(control)}`).toBe(true);
  expect(find((reopened() as Node).props.footer, 'save-add').props.disabled).toBe(true);
  done(undefined);
  await vi.advanceTimersByTimeAsync(0);
  expect(save).toHaveBeenCalledTimes(1);
  expect(getState().saves?.active).toBe('1');
  expect(nodes(reopened()).find((node) => node.props.className === 'save-pick' && !node.props['aria-pressed'])!.props.disabled).toBe(false);
});

// SPEC-02：选中过场脚本后直接在舞台「脚本 → 过场」编辑过场预留帧数，不再藏进「校正与补救」弹窗；两端编辑互不串改。
// 原反例：选了过场脚本后预留帧数未限制 u32 上界（5000000000 不截断）或被藏进校正弹窗底部。
it('选了过场脚本后直接在过场页编辑预留帧数，校正弹窗不再重复显示也不覆盖预留值', () => {
  const cases = [
    { initial: 500_000, raw: '0', expected: 0 },
    { initial: 500_000, raw: '1', expected: 1 },
    { initial: 0, raw: '500000', expected: 500_000 },
    { initial: 500_000, raw: '12345.9', expected: 12_345 },
    { initial: 500_000, raw: '-50', expected: 0 },
    { initial: 500_000, raw: '4294967295', expected: 4_294_967_295 },
    { initial: 500_000, raw: '5000000000', expected: 4_294_967_295 },
  ];
  for (const { initial, raw, expected } of cases) {
    const cfg = readyHunt(new SampleBackend());
    cfg.scripts = { ...cfg.scripts, transition: '达克莱伊过场.txt' };
    cfg.transitionReserve = initial;
    const setCfg = vi.fn();
    const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
    view.go('scripts');
    view.slot('transition');
    const part = find(view(), 'transition-part');
    expect(part, `raw=${raw}`).toBeDefined();
    expect(nodes(part).find((node) => node.type === 'fieldset')!.props.disabled, `raw=${raw}`).toBe(false);
    const reserveField = nodes(part).find((node) => node.type === NumInput && node.props['data-testid'] === 'transition-reserve');
    expect(reserveField, `raw=${raw}`).toBeDefined();
    const control = mount(() => NumInput(reserveField!.props as Parameters<typeof NumInput>[0]));
    const input = () => nodes(control()).find(({ type }) => type === 'input')!.props;
    input().onChange({ target: { value: raw } });
    input().onBlur({});
    expect(setCfg, `raw=${raw}`).toHaveBeenCalledTimes(1);
    expect(setCfg.mock.calls[0][0].transitionReserve, `raw=${raw}`).toBe(expected);
    expect(setCfg.mock.calls[0][0].correction, `raw=${raw}`).toEqual(cfg.correction);
  }

  // 未选过场脚本时，过场预留与过场测种配置所在的 fieldset 保持禁用。
  {
    const cfg = readyHunt(new SampleBackend());
    cfg.scripts = { ...cfg.scripts, transition: null };
    const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
    view.go('scripts');
    view.slot('transition');
    const part = find(view(), 'transition-part');
    expect(nodes(part).find((node) => node.type === 'fieldset')!.props.disabled).toBe(true);
  }

  // 验证「校正与补救」弹窗不再包含过场预留帧数，确认校正设置时保持原 transitionReserve 不变。
  for (const onFail of ['nextRound', 'reseed'] as const) {
    const cfg = readyHunt(new SampleBackend());
    cfg.scripts = { ...cfg.scripts, transition: '达克莱伊过场.txt' };
    cfg.transitionReserve = 123_456;
    cfg.correction = { maxAdv: 900_000, attempts: 2, onFail, reseedAttempts: 1 };
    const setCfg = vi.fn();
    const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
    view.go('more');
    nodes(view()).find((node) => node.type === 'button' && text(node).startsWith('上限 '))!.props.onClick();
    const dialog = nodes(view()).find(({ props }) => props.cfg === cfg && props.onClose && props.onChange)!;
    const render = mount(() => (dialog.type as (props: Node['props']) => ReactNode)(dialog.props));
    expect(text(render()), onFail).not.toContain('过场预留');
    expect(nodes(render()).filter(({ type }) => type === NumInput), onFail).toHaveLength(onFail === 'reseed' ? 3 : 2);
    button((render() as Node).props.footer, '确定').props.onClick();
    expect(setCfg.mock.calls[0][0].transitionReserve, onFail).toBe(123_456);
    expect(setCfg.mock.calls[0][0].correction, onFail).toEqual(cfg.correction);
  }
});

// #127 ③（R.3）：后端 HuntConfig::default().max_wait 为 500 帧。样例默认配置与「其他」摘要判定基准必须同时对齐 500，
// 避免默认 500 被误标为“已修改”，而玩家显式改成的 300 反而被当成默认值隐藏。
it('狩猎等待上限默认基准与样例默认值统一为 500 帧，普通定点仅 500 隐藏且托管永不显示', async () => {
  const sample = new SampleBackend();
  const initialConfig = await sample.request('hunt.getConfig', {});
  expect(initialConfig.maxWait).toBe(500);

  for (const maxWait of [0, 300, 499, 500, 501]) {
    const normal = { ...readyHunt(sample), maxWait, starterAuto: false };
    const normalView = openStage(() => ({ cfg: normal, savedConfig: normal, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
    const normalMore = text(listed(normalView(), 'more'));
    expect(normalMore.includes('等待上限'), `normal:${maxWait}`).toBe(maxWait !== 500);
    if (maxWait !== 500) expect(normalMore, `normal:${maxWait}`).toContain(String(maxWait));

    const starter = {
      ...readyHunt(sample),
      target: { ...sample.hunt.target, species: 387 },
      maxWait,
      starterAuto: true,
    };
    const starterView = openStage(() => ({ cfg: starter, savedConfig: starter, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
    expect(text(listed(starterView(), 'more')).includes('等待上限'), `starter:${maxWait}`).toBe(false);
  }
});

// #125（PR #119 遗留 ②）：未点选具体轮次时，携带初始 runId 从珍钻运行页跳入「全部记录」且该运行仍有记录，
// 火叶新写一轮触发 records.added 不会抢走当前珍钻运行详情；不带 runId 进入时则跟到全局最新一轮。
it.each([
  { label: '携带珍钻 runId 进入', params: { runId: 'R1' }, expectedAfterFrlg: 'R1' },
  { label: '不带 runId 直接进入', params: undefined, expectedAfterFrlg: 'R2' },
])('火叶新增记录时按入口决定是否跟随全局最新一轮：$label', async ({ params, expectedAfterFrlg }) => {
  let emit!: (event: BackendEvent) => void;
  const bdspR1: RoundSummary = {
    runId: 'R1', round: 1, kind: 'hunt', startedAt: 100, endedAt: 110, outcome: 'notShiny',
    frozen: { species: 493, strategy: 'fixed', delay: 80, scriptWaitFrames: 36, shinyThresholdSec: 4 },
    candidateCount: 0, warnings: [], researchCount: 0,
  };
  const frlgR2: RoundSummary = {
    runId: 'R2', round: 1, kind: 'frlg', startedAt: 200, endedAt: 210, outcome: 'notShiny',
    frozen: { species: 42, strategy: 'fixed', delay: 0, scriptWaitFrames: 0 },
    candidateCount: 1, warnings: [], researchCount: 0,
    frlg: { game: 'fr_nx2', category: 'Grass', location: 'Cerulean Cave 1F', targetSeed: '7422', targetAdvances: 25296, retries: 0, detail: '未出闪' },
  };
  let rows: RoundSummary[] = [bdspR1];
  const request = vi.fn(async (command: string) => (command === 'records.rounds' ? rows : []));
  disconnect = connectBackend({ request: request as never, subscribe: (fn) => { emit = fn; return () => {}; } });
  setState(() => ({ connected: true }));
  navigate('records', params);

  const page = RecordsPage() as Node;
  const view = mount(() => (page.type as (props: Node['props']) => ReactNode)(page.props));
  const shownRunId = () => nodes(view()).find((node) => typeof node.type === 'function' && node.type.name === 'RoundDetails')?.props.round?.runId;

  view();
  await vi.advanceTimersByTimeAsync(160);
  expect(shownRunId(), '初始展示珍钻 R1').toBe('R1');

  rows = [bdspR1, frlgR2];
  emit({ type: 'records.added', runId: 'R2', round: 1 });
  view();
  await vi.advanceTimersByTimeAsync(160);
  expect(shownRunId(), '火叶新增 R2 后').toBe(expectedAfterFrlg);
});

// SPEC-40/41/43：地面定点的测种和过帧、石台宝可梦的撞闪能交给程序，选中后清空脚本，标题和清单都写明由程序完成。
const AUTO_SLOTS = [['seed', '测种'], ['advance', '过帧'], ['shiny', '撞闪']] as const;
it.each(([[249, ['seed', 'advance', 'shiny']], [384, ['seed', 'advance', 'shiny']], [493, ['seed', 'advance']], [481, []], [491, []]] as [number, string[]][]).flatMap(([species, slots]) => AUTO_SLOTS.map(([slot, name]) => ({ species, offered: slots.includes(slot), slot, name }))))('目标 $species 的$name能否由程序完成：$offered', ({ species, offered, slot, name }) => {
  const base = readyHunt(new SampleBackend());
  let cfg: HuntConfig = { ...base, start: 'script', target: { ...base.target, species }, scripts: { ...base.scripts, [slot]: '某个脚本.txt' } };
  const setCfg = vi.fn((next: HuntConfig) => { cfg = next; }), view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  const pick = button(view.slot(slot), '由程序完成');
  expect(!!pick).toBe(offered);
  if (!offered) return;
  pick.props.onClick();
  expect(cfg.scripts[slot]).toBeNull();
  expect(text(view.slot(slot))).toContain(`${name}由程序完成`);
  expect(text(listed(view(), 'scripts'))).toContain(`${name}由程序完成`);
  // 只在玫瑰公园实测过，其他定点要写明。
  if (slot !== 'shiny') expect(text(view.slot(slot)).includes('尚未实机验证')).toBe(species === 493);
});

it('启用过场后，过帧仍须选脚本', () => {
  const base = readyHunt(new SampleBackend());
  const cfg: HuntConfig = { ...base, transitionReserve: 1000, target: { ...base.target, species: 249 }, scripts: { ...base.scripts, advance: null, transition: '过场.txt' } };
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  expect(button(view.slot('advance'), '由程序完成')).toBeFalsy();
});

it.each([[249, []], [493, ['shiny']], [491, ['seed', 'shiny']]] as const)('目标 %s 不选测种和撞闪脚本时，样例预检缺 %j', async (species, missing) => {
  const backend = new SampleBackend(), base = readyHunt(backend);
  const items = await backend['huntPreflight']({ ...base, start: 'script', target: { ...base.target, species }, scripts: { ...base.scripts, seed: null, shiny: null } });
  expect(items.filter((item) => item.group === 'script' && item.status === 'missing').map((item) => item.id)).toEqual(missing);
});

// SPEC-42：石台宝可梦的反查多一项「由程序完成」，「不使用」仍是不反查，两者和脚本互斥。
it('石台宝可梦的反查可在程序、脚本与不使用之间切换', () => {
  const base = readyHunt(new SampleBackend());
  let cfg: HuntConfig = { ...base, target: { ...base.target, species: 249 }, scripts: { ...base.scripts, reverse: '某个脚本.txt' } };
  const setCfg = vi.fn((next: HuntConfig) => { cfg = next; }), view = openStage(() => ({ cfg, savedConfig: cfg, setCfg, dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  button(view.slot('reverse'), '由程序完成')!.props.onClick();
  expect([cfg.reverseAuto, cfg.scripts.reverse]).toEqual([true, null]);
  expect(text(view.slot('reverse'))).toContain('反查由程序完成');
  expect(text(listed(view(), 'scripts'))).toContain('反查由程序完成');
  button(view.slot('reverse'), '不使用')!.props.onClick();
  expect([cfg.reverseAuto, cfg.scripts.reverse]).toEqual([false, null]);
  expect(text(view.slot('reverse'))).toContain('未启用反查脚本');
});

it('其他宝可梦不提供由程序反查，留着开关也不生效', async () => {
  const backend = new SampleBackend(), base = readyHunt(backend);
  const cfg: HuntConfig = { ...base, reverseAuto: true, target: { ...base.target, species: 493 }, scripts: { ...base.scripts, reverse: null } };
  const view = openStage(() => ({ cfg, savedConfig: cfg, setCfg: vi.fn(), dirty: false, applySaved: vi.fn() }));
  view.go('scripts');
  expect(button(view.slot('reverse'), '由程序完成')).toBeFalsy();
  expect(text(view.slot('reverse'))).toContain('未启用反查脚本');
  const status = async (species: number) => (await backend['huntPreflight']({ ...cfg, target: { ...cfg.target, species } })).find((item) => item.id === 'reverse')?.status;
  expect([await status(493), await status(249)]).toEqual(['warn', 'ok']);
});
