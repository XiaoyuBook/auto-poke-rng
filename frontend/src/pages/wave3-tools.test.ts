import { Children, cloneElement, createElement, Fragment, isValidElement, type ReactElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CaptureMode, OcrRegion, RoundSummary, ScriptFile, TidConfig } from '../contract/types';
import { getState, type AppState } from '../store';
import { SampleBackend } from '../sample/backend';
import { RecordsPage } from './Records';
import { StaticPage } from './Static';
import { TidPage } from './Tid';
import { TidIdTable, TidRows } from './TidIdTable';
import { CapturePage, OcrPage, ScriptPage } from './Tools';
import { LabelPage } from './LabelEditor';
import { ScriptFiles } from '../ui/stage';
import { Pager } from '../ui/desk';
import { TargetTile } from '../ui/handoff';
import { fmtInt } from '../lib/format';
import { emptyLabel } from '../lib/labels';
import { DEFAULT_SAVES } from '../lib/saves';
import calibrationCases from '../../../crates/core_scenarios/tests/fixtures/shiny-calibration.json';

type Slot = { value: unknown; deps?: readonly unknown[]; cleanup?: void | (() => void) };
const hooks = vi.hoisted(() => ({ index: 0, slots: [] as Slot[], effects: [] as Array<() => void> }));
const wire = vi.hoisted(() => ({ request: vi.fn(), state: undefined as unknown as AppState }));

// 用与虚拟手柄测试相同的轻量 Hook 替身驱动页面事件，保留真实 JSX 和请求参数。
vi.mock('react', async (load) => ({
  ...await load<typeof import('react')>(),
  useState: (initial: unknown) => {
    const slot = hooks.slots[hooks.index++] ??= { value: typeof initial === 'function' ? initial() : initial };
    return [slot.value, (next: unknown) => { slot.value = typeof next === 'function' ? next(slot.value) : next; }];
  },
  useRef: (current: unknown) => (hooks.slots[hooks.index++] ??= { value: { current } }).value,
  useMemo: (calculate: () => unknown) => calculate(),
  useCallback: (run: unknown) => run,
  // 页面在每一步操作后显式重绘，重挂载也读取同一份网关作业快照。
  useSyncExternalStore: (_subscribe: unknown, read: () => unknown) => read(),
  useEffect: (effect: () => void | (() => void), deps?: readonly unknown[]) => {
    const slot = hooks.slots[hooks.index++] ??= { value: null };
    if (deps && slot.deps && deps.length === slot.deps.length && deps.every((dep, i) => Object.is(dep, slot.deps?.[i]))) return;
    slot.deps = deps;
    hooks.effects.push(() => { slot.cleanup?.(); slot.cleanup = effect(); });
  },
}));
vi.mock('../store', async (load) => {
  const actual = await load<typeof import('../store')>();
  const mockBackend = { request: wire.request };
  return {
    ...actual,
    getState: () => wire.state ?? actual.getState(),
    setState: (fn: (s: AppState) => Partial<AppState> | AppState) => {
      wire.state = { ...wire.state, ...fn(wire.state) };
    },
    api: () => mockBackend,
    currentBackend: () => mockBackend,
    useStore: (select: (state: AppState) => unknown) => select(wire.state),
    usePreviewFrame: (enabled = true) => enabled ? wire.state.frame : null,
  };
});
vi.mock('../desktop/backend', () => ({ isTauri: true }));
// 右侧栏的内容直接当作页面的一部分。
vi.mock('../ui/handoff', async (load) => ({ ...await load<typeof import('../ui/handoff')>(), useSideSlot: () => ({}) }));
vi.mock('react-dom', async (load) => ({ ...await load<typeof import('react-dom')>(), createPortal: (children: ReactNode) => children }));

/** 各页共用的版面组件，内容分放在标题、主区、右侧栏和底部等属性里，查找前一并展开。 */
const PARTS = new Set(['Desk', 'DeskSide', 'CanvasFrame', 'Row', 'RowLink', 'SeedRows', 'TextIn', 'GoStatus', 'Blank', 'StageSide', 'LaunchCheck', 'Sentence']);
function mount(component: () => ReactNode) {
  const root: Slot[] = [], parts = new Map<string, Slot[]>();
  const draw = (slots: Slot[], runEffects: boolean, body: () => ReactNode) => {
    hooks.index = 0;
    hooks.slots = slots;
    hooks.effects = [];
    const tree = body();
    if (runEffects) hooks.effects.forEach((effect) => effect());
    return tree;
  };
  // 每个组件按所在位置各自保管 Hook，和真实挂载一致。
  const expand = (tree: ReactNode, at: string, runEffects: boolean): ReactNode[] => Children.toArray(tree).map((node) => {
    if (!isValidElement<Record<string, any>>(node)) return node;
    const path = `${at}/${node.key}`, type = node.type;
    if (typeof type !== 'function' || !PARTS.has(type.name)) return node.props.children === undefined ? node : cloneElement(node, {}, ...expand(node.props.children, path, runEffects));
    const slots = parts.get(path) ?? [];
    parts.set(path, slots);
    return createElement('x-part', { key: node.key }, ...expand(draw(slots, runEffects, () => (type as (props: Element['props']) => ReactNode)(node.props)), path, runEffects));
  });
  return Object.assign((runEffects = true): ReactNode => {
    const tree = expand(draw(root, runEffects, component), '', runEffects);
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
const flush = async () => { await Promise.resolve(); await Promise.resolve(); };
const frame = { frameId: 3, sourceId: '1', ts: 0, url: '', sourceWidth: 1920, sourceHeight: 1080 };
const defaultState = getState();
const tidConfig: TidConfig = { targets: [42, 123456], delay: 8, range: 1_000_000, seedConfigId: 'id.json', start: 'capture', scripts: { naming: 'name.txt' }, loop: { kind: 'once' } };

beforeEach(() => {
  wire.request.mockReset();
  wire.state = { ...defaultState, connected: true, frame };
});
afterEach(() => vi.unstubAllGlobals());

function region(id: string, isDefault = false, width = 1): OcrRegion {
  return { id, group: 'pokemon', label: id, isDefault, rect: { x: 0, y: 0, w: width, h: 1 } };
}

it.each(['off', 'paused'] as const)('SPEC-LOCK/29 自动任务预留期间不允许从 %s 开始或继续录制', async (recording) => {
  // 活动、任务和设备状态可能分批抵达。各自已知占用时都应禁用录制，静态查询仍可并行。
  wire.request.mockImplementation(async (command) => command === 'scripts.list' ? [{ path: 'test.ecs' }] : { text: 'A 100' });
  const base: AppState = { ...wire.state, script: { ...wire.state.script, recording },
    nav: { page: 'script', seq: 1 }, devices: { ...wire.state.devices, easycon: { status: 'connected', port: 'VIRTUAL-EASYCON' } } };
  wire.state = base;
  const render = mount(ScriptPage);
  render();
  await flush();
  render();
  await flush();
  const check = (blocked: boolean) => {
    const tree = render();
    expect(button(tree, recording === 'off' ? '开始录制' : '继续录制')?.props.disabled).toBe(blocked);
    if (recording === 'paused') expect(button(tree, '停止录制')?.props.disabled).toBe(false);
  };
  check(false);
  for (const kind of ['hunt', 'starter', 'tid'] as const) {
    for (const status of ['preparing', 'running', 'cancelling', 'releasing', 'stopped'] as const) {
      wire.state = { ...base, task: { kind, status } as AppState['task'] };
      check(status !== 'stopped');
    }
  }
  for (const busyBy of ['hunt', 'tid', 'editor', 'ocr'] as const) {
    wire.state = { ...base, devices: { ...base.devices, easycon: { ...base.devices.easycon, busyBy } } };
    check(true);
  }
  for (const kind of ['prepare', 'run', 'staticQuery'] as const) {
    wire.state = { ...base, activity: { busy: true, mode: 'normal', blockers: [
      { id: kind, label: kind, kind, stage: 'saving', cancellable: false },
    ] } };
    check(kind !== 'staticQuery');
  }
  wire.state = base;
  check(false);
});

async function ocrPage(regions: OcrRegion[], {
  species = 25, controller = false, intervalMs = 4000,
  starterAuto = false, before = calibrationCases[0].before,
} = {}) {
  const initialHunt = { target: { species }, starterAuto: !starterAuto, ...before, seedConfigId: 'old.json' };
  const currentHunt = { ...initialHunt, starterAuto, seedConfigId: 'new.json' };
  let hunt = initialHunt;
  wire.state = { ...wire.state, devices: { ...wire.state.devices, easycon: { status: controller ? 'connected' : 'disconnected' } } };
  wire.request.mockImplementation(async (command, payload) => {
    if (command === 'ocr.regions') return regions;
    if (command === 'devices.beginFrameEdit') return { sessionId: '1' };
    if (command === 'devices.endFrameEdit') return;
    if (command === 'ocr.test') return { ok: true, text: '勤奋' };
    if (command === 'hunt.getConfig') return hunt;
    if (command === 'ocr.calibrateShiny') return { intervalMs, suggestedThresholdSec: intervalMs / 1000 * 1.2, mode: payload.starter ? 'starter' : 'normal' };
    if (command === 'hunt.saveConfig') {
      // SPEC-26：让实际预览后端按写入时模式合并，再同时核对发出的命令和返回的整份配置。
      vi.stubGlobal('Image', class {});
      const backend = new SampleBackend();
      backend.hunt = { ...backend.hunt, ...hunt, target: { ...backend.hunt.target, ...hunt.target } };
      return backend.request('hunt.saveConfig', payload);
    }
    if (command === 'ocr.testAll') return { results: { hp: { text: '36', ok: true } } };
    throw new Error(`未预期的请求 ${command}`);
  });
  const render = mount(OcrPage);
  render();
  await flush();
  const show = (group: 'pokemon' | 'shiny') => {
    const tree = render();
    nodes(tree).find((node) => node.props.options?.some((option: { v: string }) => option.v === 'pokemon'))!.props.onChange(group);
    return render();
  };
  // OCR 只能读取实际显示帧的身份，模拟 VideoStage 的公开句柄。
  const stage = nodes(render()).find((node) => node.props.ariaLabel === 'OCR 框选画面') as Element & { ref: { current: unknown } };
  stage.ref.current = { displayedFrame: () => frame };
  return { render, show, stage, currentHunt, updateSavedHunt: () => { hunt = currentHunt; } };
}

it('SPEC-27：首帧未绘出时提示等待，同一显示帧可重复识别', async () => {
  const { render, stage } = await ocrPage([region('nature')]);
  const recognize = async () => {
    button(render(), '识别')!.props.onClick({ stopPropagation() {} });
    await flush();
  };
  stage.ref.current = { displayedFrame: () => null };
  await recognize();
  expect(text(render())).toContain('画面尚未显示，请待画面出现后再测试');
  expect(wire.request).not.toHaveBeenCalledWith('ocr.test', expect.anything());
  stage.ref.current = { displayedFrame: () => ({ ...frame, frameId: '2' }) };
  await recognize();
  await recognize();
  expect(wire.request.mock.calls.filter(([name]) => name === 'ocr.test')).toEqual(
    Array(2).fill(['ocr.test', { id: 'nature', frameId: '2', sourceId: '1' }]));
});

it('搜图截取、重新截取和试匹配都只用按钮点击时实际绘制的原图', async () => {
  vi.stubGlobal('document', new EventTarget());
  const rect = { x: 30, y: 40, w: 50, h: 60 };
  const label = { ...emptyLabel('图标'), target: rect, range: rect };
  wire.request.mockImplementation(async (command, payload) => {
    if (command === 'labels.list') return [label];
    if (command === 'labels.captureTemplate') return { draftId: 'D', ...payload, url: 'png' };
    if (command === 'labels.test') return { score: 97 };
    throw new Error(`未预期的请求 ${command}`);
  });
  const render = mount(LabelPage);
  render();
  await flush();
  const stage = nodes(render()).find(node => node.props.ariaLabel === '搜图标签框选画面') as Element & { ref: { current: unknown } };
  stage.ref.current = { displayedFrame: () => null };
  await button(render(), '截取')!.props.onClick();
  expect(text(render())).toContain('画面尚未显示，请待画面出现后再截取');
  for (const [action, frameId] of [['截取', '1'], ['重新截取', '2'], ['测试当前画面', '2']]) {
    stage.ref.current = { displayedFrame: () => ({ ...frame, frameId }) };
    await button(render(), action)!.props.onClick();
    expect(wire.request).toHaveBeenLastCalledWith(action === '测试当前画面' ? 'labels.test' : 'labels.captureTemplate',
      expect.objectContaining({ frameId, sourceId: '1' }));
  }
  expect(wire.request.mock.calls.map(([name]) => name)).toEqual(['labels.list', 'labels.captureTemplate', 'labels.captureTemplate', 'labels.test']);
});

describe('SPEC-27 手动测试全部', () => {
  it.each([
    { ids: ['nature'], controller: false, allowed: true },
    { ids: ['characteristic'], controller: false, allowed: true },
    { ids: ['hp'], controller: true, allowed: true },
    { ids: ['hp'], controller: false, allowed: false },
    { ids: ['nature', 'spe'], controller: false, allowed: false },
    { ids: ['nature', 'spe'], controller: true, allowed: true },
    { ids: [], controller: true, allowed: false },
  ])('仅按已保存区域决定测试与翻页 $ids / $controller', async ({ ids, controller, allowed }) => {
    // 默认框和空框都只是参考。即使视频已连接，也不能触发无有效区域的批量测试。
    const { render } = await ocrPage([region('def', true), region('spd', false, 0), ...ids.map((id) => region(id))], { controller });
    const testAll = button(render(), '测试全部');
    expect(testAll?.props.disabled).toBe(!allowed);
    if (allowed) {
      await testAll!.props.onClick();
      expect(wire.request.mock.calls.filter(([command]) => command.startsWith('ocr.test'))).toEqual([
        ['ocr.testAll', { frameId: 3, sourceId: '1' }],
      ]);
    }
  });
});

describe('SPEC-26 判闪校准', () => {
  it.each([true, false])('校准写入前另一窗口改为托管 %s 并保存新脚本，不能回写旧配置', async (starterAuto) => {
    // SPEC-26/9C：让另一个保存恰好发生在请求入队之后、执行之前，仍须基于最新模式只改一个字段。
    vi.stubGlobal('Image', class {});
    const { render, show } = await ocrPage([], { species: 387, intervalMs: 4000 });
    show('shiny');
    await flush();
    await button(render(), '校准闪光间隔')!.props.onClick();
    const backend = new SampleBackend();
    const base = { ...backend.hunt, target: { ...backend.hunt.target, species: 387 }, starterAuto: !starterAuto,
      shinyThresholdSec: 7.5, starterShinyThresholdSec: 6, seedConfigId: 'old.json' };
    const latest = { ...base, starterAuto, seedConfigId: 'new.json', scripts: { ...base.scripts, reverse: 'reverse.txt' } };
    backend.hunt = structuredClone(base);
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'hunt.saveConfig') backend.hunt = structuredClone(latest);
      return backend.request(command, payload);
    });
    await button(render(), '应用建议阈值')!.props.onClick();
    expect(backend.hunt).toEqual({ ...latest, [starterAuto ? 'starterShinyThresholdSec' : 'shinyThresholdSec']: 4.8 });
  });

  it.each([25, 387, 390, 393])('按物种 %i 默认选模式且允许手动反选', async (species) => {
    const { render, show } = await ocrPage([], { species });
    show('shiny');
    await flush();
    const mode = () => nodes(render()).find((node) => node.type === 'input' && node.props.type === 'checkbox')!;
    expect(mode().props.checked).toBe(species !== 25);
    mode().props.onChange({ target: { checked: species === 25 } });
    expect(mode().props.checked).toBe(species === 25);
  });

  it('SPEC-26 4 秒校准由真实页面响应展示 4.8 秒建议', async () => {
    const { render, show } = await ocrPage([], { intervalMs: 4000 });
    show('shiny');
    await flush();
    await button(render(), '校准闪光间隔')!.props.onClick();
    expect(wire.request).toHaveBeenCalledWith('ocr.calibrateShiny', { frameId: 3, sourceId: '1', starter: false });
    expect(text(render())).toContain('实测闪光间隔 4.000 秒');
    expect(text(render())).toContain('建议判闪阈值 4.800 秒');
  });

  const cases = calibrationCases.flatMap((sample) => [false, true].map((manual) => ({ ...sample, manual })));
  it.each(cases)(
    '托管 $starterAuto / 手动切换 $manual 时按应用时的任务配置写回', async ({ manual, after, ...sample }) => {
      const { intervalMs } = sample;
      const { render, show, currentHunt, updateSavedHunt } = await ocrPage([], { ...sample, species: 387 });
      show('shiny');
      await flush();
      const mode = nodes(render()).find((node) => node.type === 'input' && node.props.type === 'checkbox')!;
      expect(mode.props.checked).toBe(true);
      if (manual) mode.props.onChange({ target: { checked: false } });
      await button(render(), '校准闪光间隔')!.props.onClick();
      const seconds = intervalMs / 1000 * 1.2;
      expect(text(render())).toContain(`实测闪光间隔 ${(intervalMs / 1000).toFixed(3)} 秒`);
      expect(text(render())).toContain(`建议判闪阈值 ${seconds.toFixed(3)} 秒`);
      expect(wire.request).toHaveBeenCalledWith('ocr.calibrateShiny', { frameId: 3, sourceId: '1', starter: !manual });
      expect(wire.request.mock.calls.some(([command]) => command === 'hunt.saveConfig')).toBe(false);
      expect(text(render())).toContain('已保存的托管开关');
      updateSavedHunt();
      await button(render(), '应用建议阈值')!.props.onClick();
      expect(wire.request).toHaveBeenLastCalledWith('hunt.saveConfig', { calibrationThresholdSec: seconds });
      expect(wire.request.mock.calls.filter(([cmd]) => cmd === 'hunt.getConfig')).toHaveLength(1);
      await expect(wire.request.mock.results.at(-1)?.value).resolves.toMatchObject({ ...currentHunt, ...after });
    },
  );
});

const seeded = (seed: number) => { let x = seed; return (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; }; };

describe('测种与校正', () => {
  // 原反例：TID 测种途中去别的页面再回来，测完后页签跳回「测种」，结果和失败原因都不在台上。
  it.each((['seed', 'tid', 'correction'] as const).flatMap((mode) => [true, false].flatMap((ok) => ['途中回来', '结束后回来'].map((when) => ({ mode, ok, when })))))(
    '$mode 测种（成功 $ok）$when，台上仍是这一次的结果', async ({ mode, ok, when }) => {
      wire.request.mockResolvedValue({});
      const other: CaptureMode = mode === 'seed' ? 'tid' : 'seed';
      // 上一次成功的是另一种，页签不能被它带走。
      const before = { mode: other, seed0: '1', seed1: '2', adv: 0, measuredAt: 1 };
      // 测种配置与预览由状态库直接读取网关，这里不接网关。
      const running = { connected: false, capture: { done: 3, total: 64, mode }, captureResult: null, acceptedCapture: before };
      const ended = { capture: null, captureResult: { type: 'capture.result', mode, ok, message: '未能求解 Seed', at: 2 }, acceptedCapture: ok ? { ...before, mode } : before };
      const put = (part: object) => { wire.state = { ...wire.state, ...part } as AppState; };
      put(running);
      let render = mount(CapturePage);
      if (when === '结束后回来') { put(ended); render = mount(CapturePage); }
      const stage = () => nodes(render()).find((node) => node.props['data-testid'] === 'capture-stage')!.props;
      stage();
      if (when === '途中回来') { expect(stage()['data-mode']).toBe(mode); put(ended); }
      stage();
      expect(stage()).toMatchObject({ 'data-mode': mode, 'data-state': ok ? 'done' : 'fail' });
    });
});

describe('脚本', () => {
  const file = (path: string, category: ScriptFile['category'] = 'seed'): ScriptFile => ({ path, category, builtin: true, params: {} } as unknown as ScriptFile);
  // 换脚本只靠键盘也要能完成：键入后先指着第一个结果，上下键移动，回车选中所指的一项。
  it.each([4, 31, 20261227])('属性：查找脚本时回车选中的，正是上下键所指的那一项 seed=%i', (seed) => {
    const n = seeded(seed), full = ['测种甲', '测种乙', '过帧甲', '过帧乙', '取名甲'].map((name, i) => file(`${name}.txt`, i < 2 ? 'seed' : i < 4 ? 'advance' : 'naming'));
    for (const files of [full, [] as ScriptFile[]]) for (const none of [true, false]) {
      let value: string | null = null;
      const pick = vi.fn((path: string | null) => { value = path; });
      const render = mount(() => ScriptFiles({ load: { files, loading: false, error: '', reload() {} }, value, category: 'advance', label: '过帧脚本', none, onPick: pick }));
      const input = () => nodes(render()).find((node) => node.type === 'input')!.props;
      const options = () => nodes(render()).filter((node) => node.props.role === 'option');
      const names = (query: string) => (files.length ? ['过帧甲', '过帧乙', '测种甲', '测种乙', '取名甲'] : []).filter((name) => name.includes(query)).map((name) => `${name}.txt` as string | null);
      let query = '', at = -1;
      for (let round = 0; round < 80; round += 1) {
        const op = n(6), list = [...(!query && none ? [null] : []), ...names(query)], ctx = `files=${files.length} none=${none} 第 ${round} 步 操作 ${op}`;
        const key = (name: string, isComposing = false) => input().onKeyDown({ key: name, nativeEvent: { isComposing }, preventDefault() {}, stopPropagation() {} });
        pick.mockClear();
        if (op === 0) { query = ['', '甲', '过帧', '没有'][n(4)]; at = query ? 0 : -1; input().onChange({ target: { value: query } }); }
        if (op === 1) { key('ArrowDown'); at = list.length > 0 ? Math.max(0, Math.min(list.length - 1, at + 1)) : -1; }
        if (op === 2) { key('ArrowUp'); at = list.length > 0 ? Math.max(0, Math.min(list.length - 1, at - 1)) : -1; }
        if (op === 3) { key('Escape'); if (query) { query = ''; at = -1; } }
        // 输入法选字时的回车不算数。
        if (op === 4) { key('Enter', true); expect(pick, ctx).not.toHaveBeenCalled(); }
        if (op === 5) {
          key('Enter');
          const matched = names(query);
          if (list.length > 0) expect(pick.mock.calls, ctx).toEqual([[at in list ? list[at] : matched.length > 0 ? matched[0] : list[0]]]);
          else expect(pick, ctx).not.toHaveBeenCalled();
        }
        const shown = options(), marked = shown.filter((node) => node.props.className.split(' ').includes('at'));
        const now = [...(!query && none ? [null] : []), ...names(query)];
        expect(shown, ctx).toHaveLength(now.length);
        expect(marked.map((node) => node.props.id), ctx).toEqual(at in now ? [`script-${at}`] : []);
        expect(input()['aria-activedescendant'], ctx).toBe(at in now ? `script-${at}` : undefined);
      }
    }
  });

  // 最小反例（P3-4）：脚本目录为空且允许「不使用」时，方向键高亮「不使用」后回车须生效；
  // 列表完全为空（shown = []）时方向键不得把高亮下标越界置为 0。
  it('最小反例：空脚本列表下「不使用」可用键盘确认，空展示列表方向键不越界', () => {
    const pick = vi.fn();
    let files: ScriptFile[] = [];
    const keyEvent = (name: string) => ({ key: name, nativeEvent: { isComposing: false }, preventDefault() {}, stopPropagation() {} });

    // 1. files = [] 且 none = true：ArrowDown 高亮「不使用」后 Enter 选中 null；未按方向键直接 Enter 也选中 null。
    const withNone = mount(() => ScriptFiles({ load: { files: [], loading: false, error: '', reload() {} }, value: '旧脚本.txt', category: 'advance', label: '过帧脚本', none: true, onPick: pick }));
    const noneInput = () => nodes(withNone()).find((node) => node.type === 'input')!.props;
    noneInput().onKeyDown(keyEvent('ArrowDown'));
    expect(noneInput()['aria-activedescendant']).toBe('script-0');
    noneInput().onKeyDown(keyEvent('Enter'));
    expect(pick).toHaveBeenLastCalledWith(null);
    pick.mockClear();
    noneInput().onBlur();
    noneInput().onKeyDown(keyEvent('Enter'));
    expect(pick).toHaveBeenLastCalledWith(null);

    // 2. files = [] 且 none = false（shown = []）：方向键不越界，后续加载出脚本时不会莫名高亮第 0 项。
    pick.mockClear();
    const empty = mount(() => ScriptFiles({ load: { files, loading: false, error: '', reload() {} }, value: null, category: 'advance', label: '过帧脚本', none: false, onPick: pick }));
    const emptyInput = () => nodes(empty()).find((node) => node.type === 'input')!.props;
    emptyInput().onKeyDown(keyEvent('ArrowDown'));
    emptyInput().onKeyDown(keyEvent('ArrowUp'));
    emptyInput().onKeyDown(keyEvent('Enter'));
    expect(emptyInput()['aria-activedescendant']).toBeUndefined();
    expect(pick).not.toHaveBeenCalled();
    files = [file('过帧甲.txt', 'advance')];
    expect(emptyInput()['aria-activedescendant']).toBeUndefined();
    expect(nodes(empty()).filter((node) => node.props.role === 'option' && node.props.className.split(' ').includes('at'))).toEqual([]);
  });

  it('读取失败时说明原因并可重新读取；展开脚本清单时编辑器只是收起，内容与撤销记录都留着', async () => {
    let broken: 'list' | 'read' | '' = 'list';
    wire.state = { ...wire.state, nav: { page: 'script', seq: 1 }, devices: { ...wire.state.devices, easycon: { status: 'connected', port: 'COM3' } } };
    wire.request.mockImplementation(async (command) => {
      if (command === 'scripts.list') { if (broken === 'list') throw new Error('脚本目录不可用'); return [file('甲.txt')]; }
      if (broken === 'read') throw new Error('文件被占用');
      return { text: 'A 100' };
    });
    const render = mount(ScriptPage), settle = async () => { for (let i = 0; i < 4; i += 1) { render(); await flush(); } };
    const status = () => text(nodes(render()).find((node) => node.props['data-testid'] === 'script-status'));
    for (const [step, said, why] of [['list', '脚本清单读取失败', '脚本目录不可用'], ['read', '脚本读取失败', '文件被占用']] as const) {
      broken = step;
      if (step === 'read') button(render(), '重新读取')!.props.onClick();
      await settle();
      expect(status()).toContain(said);
      expect(text(render())).toContain(why);
      expect(text(render())).not.toContain('正在读取');
    }
    broken = '';
    button(render(), '重新读取')!.props.onClick();
    await settle();
    expect(status()).toContain('可以运行');
    expect(button(render(), '重新读取')).toBeUndefined();
    const editor = () => nodes(render()).find((node) => node.props.testId === 'script-editor')!.props;
    editor().onChange('B 100');
    nodes(render()).find((node) => node.props['data-testid'] === 'script-name')!.props.onClick();
    expect(editor()).toMatchObject({ hidden: true, value: 'B 100' });
    nodes(render()).find((node) => node.props['data-testid'] === 'script-name')!.props.onClick();
    expect(editor()).toMatchObject({ hidden: false, value: 'B 100' });
  });
});

describe('定点数据', () => {
  const staticRow = (adv: number, pid: string, ec: string, species = 493) => ({
    adv, species, shiny: 'star' as const, nature: '胆小', characteristic: '喜欢胡闹',
    ivs: [31, 0, 31, 31, 31, 31], ability: 0 as const, gender: 'genderless' as const,
    ec, pid, height: 128, weight: 128, stats: [381, 248, 276, 276, 276, 303],
  });

  // 最小反例（P1）：A 完成后改条件启动 B，在 B 运行中/失败/取消/提交失败时，
  // 页面表格、选中标本、表头计数及复制/导出目标绝不得静默回退到旧作业 A。
  it.each(['running', 'error', 'cancelled', 'submitError'] as const)(
    '最小反例：A 完成后改条件启动 B（%s），绝不展示或操作旧作业 A 的结果', async (outcome) => {
      const rowA = staticRow(100, 'AAAAAAAA', 'EC00000A', 493);
      const copyCalls: unknown[] = [];
      const exportCalls: unknown[] = [];
      let next = 0;
      const put = (jobId: string, patch: Partial<Extract<import('../contract/types').BackendEvent, { type: 'static.progress' }>>) => {
        wire.state = {
          ...wire.state,
          staticProgress: {
            ...wire.state.staticProgress,
            [jobId]: { type: 'static.progress', jobId, scanned: 40, range: 100, matched: 0, done: false, ...patch },
          },
        };
      };
      wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {} };
      wire.request.mockImplementation(async (command, payload) => {
        if (command === 'static.generate') {
          next += 1;
          if (next === 1) {
            put('job-A', { scanned: 100, matched: 1, done: true });
            return { jobId: 'job-A' };
          }
          if (outcome === 'submitError') throw new Error('后端拒绝');
          if (outcome === 'error') {
            put('job-B', {
              scanned: 40, matched: 0, done: true,
              error: '候选超过 5,000,000 只，本次结果未予保留。请缩小范围或收紧筛选条件。',
              errorDetails: { code: 'STATIC_RESULT_CAP_EXCEEDED', limit: 5_000_000, guidance: '请缩小范围或收紧筛选条件。' },
            });
          } else {
            put('job-B', { scanned: 40, matched: 0, done: false });
          }
          return { jobId: 'job-B' };
        }
        if (command === 'static.page') {
          return payload.jobId === 'job-A'
            ? { jobId: 'job-A', total: 1, scanned: 100, offset: 0, rows: [rowA] }
            : { jobId: payload.jobId, total: 0, scanned: 40, offset: 0, rows: [] };
        }
        if (command === 'static.cancel') {
          put(payload.jobId, { scanned: 40, matched: 0, done: true, cancelled: true });
          return undefined;
        }
        if (command === 'static.copy') { copyCalls.push(payload); return { rows: 1 }; }
        if (command === 'static.export') { exportCalls.push(payload); return { path: 'a.csv', rows: 1 }; }
        throw new Error(`未预期的请求 ${command}`);
      });

      const render = mount(StaticPage);
      const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id);
      const settle = async () => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };
      byId('seed0')!.props.onChange({ target: { value: 'A' } });
      byId('seed1')!.props.onChange({ target: { value: '1' } });
      await byId('generate')!.props.onClick();
      await settle();

      // 先确认 A 已完整展示且可复制/导出。
      expect(text(byId('static-table'))).toContain('AAAAAAAA');
      expect(nodes(render()).find((node) => node.props.testId === 'static-one')?.props.row?.pid).toBe('AAAAAAAA');
      expect(button(render(), '复制全部')?.props.disabled).toBe(false);
      expect(byId('export-csv')?.props.disabled).toBe(false);

      // 修改条件并启动查询 B。
      byId('seed1')!.props.onChange({ target: { value: '2' } });
      await settle();
      expect(text(nodes(byId('static-status')).find((node) => node.props.className === 't'))).toBe('条件已变更，请重新生成');
      await byId('generate')!.props.onClick();
      await settle();
      if (outcome === 'cancelled') {
        await button(byId('static-status'), '取消')!.props.onClick();
        await settle();
      }

      const tree = render();
      const tableNode = nodes(tree).find((node) => node.props['data-testid'] === 'static-table');
      const specimen = nodes(tree).find((node) => node.props.testId === 'static-one');
      const statusText = text(nodes(byId('static-status')).find((node) => node.props.className === 't'));
      // 核心不变式：绝不展示 A 的行、A 的标本或 A 的计数；复制与导出不得指向 A。
      expect(tableNode ? text(tableNode) : '').not.toContain('AAAAAAAA');
      expect(tableNode ? text(tableNode) : '').not.toContain('EC00000A');
      expect(specimen).toBeUndefined();
      expect(text(tree)).not.toContain('共 1 只候选');
      const copyBtn = button(tree, '复制全部');
      const exportCsv = nodes(tree).find((node) => node.props['data-testid'] === 'export-csv');
      if (copyBtn) expect(copyBtn.props.disabled).toBe(true);
      if (exportCsv) expect(exportCsv.props.disabled).toBe(true);
      await copyBtn?.props.onClick?.();
      await exportCsv?.props.onClick?.();
      expect(copyCalls).toEqual([]);
      expect(exportCalls).toEqual([]);

      const expectedStatus = {
        running: '正在推算 40%，已得 0 只',
        error: '请缩小范围或收紧筛选条件。',
        cancelled: '已取消，仅列出已得部分',
        submitError: '生成失败：后端拒绝',
      }[outcome];
      expect(statusText).toBe(expectedStatus);
    },
  );

  // R.4：连续发起两次查询且旧请求的 static.page、static.find 与 static.progress 乱序晚到，
  // 绝不能覆盖新查询 B 的表格、选中项、页码、状态或复制/导出目标。
  it.each(['resolve', 'reject'] as const)('连续两次查询与乱序回执（旧请求迟到 %s）不得污染新查询状态', async (lateMode) => {
    const rowA = staticRow(10, 'AAAAAAAA', 'EC00000A', 493);
    const rowB = staticRow(20, 'BBBBBBBB', 'EC00000B', 493);
    let resolveLatePage!: (v: unknown) => void;
    let rejectLatePage!: (e: Error) => void;
    let resolveLateFind!: (v: unknown) => void;
    let rejectLateFind!: (e: Error) => void;
    let pageCallsA = 0;
    const copyCalls: unknown[] = [];
    const exportCalls: unknown[] = [];
    let genCount = 0;
    const put = (jobId: string, patch: Partial<Extract<import('../contract/types').BackendEvent, { type: 'static.progress' }>>) => {
      wire.state = {
        ...wire.state,
        staticProgress: {
          ...wire.state.staticProgress,
          [jobId]: { type: 'static.progress', jobId, scanned: 100, range: 100, matched: 1, done: true, ...patch },
        },
      };
    };
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {} };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.generate') {
        genCount += 1;
        const jobId = genCount === 1 ? 'ord-A' : 'ord-B';
        put(jobId, { matched: 1, done: true });
        return { jobId };
      }
      if (command === 'static.page') {
        if (payload.jobId === 'ord-A' && payload.findPrefix) {
          return new Promise((resolve, reject) => { resolveLateFind = resolve; rejectLateFind = reject; });
        }
        if (payload.jobId === 'ord-A') {
          pageCallsA += 1;
          if (pageCallsA === 1) return { jobId: 'ord-A', total: 1, scanned: 100, offset: 0, rows: [rowA] };
          return new Promise((resolve, reject) => { resolveLatePage = resolve; rejectLatePage = reject; });
        }
        return { jobId: 'ord-B', total: 1, scanned: 100, offset: 0, rows: [rowB] };
      }
      if (command === 'static.copy') { copyCalls.push(payload); return { rows: 1 }; }
      if (command === 'static.export') { exportCalls.push(payload); return { path: 'b.csv', rows: 1 }; }
      throw new Error(`未预期的请求 ${command}`);
    });

    const render = mount(StaticPage);
    const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id)!;
    const settle = async () => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };
    byId('seed0').props.onChange({ target: { value: 'A' } });
    byId('seed1').props.onChange({ target: { value: '1' } });
    await byId('generate')!.props.onClick();
    await settle();
    expect(text(byId('static-table'))).toContain('AAAAAAAA');

    // 在 A 上触发一次尚未返回的查找和一次尚未返回的排序分页请求。
    const findBox = nodes(render()).find((node) => node.props.label === '查找 Adv、PID 或 EC')!;
    findBox.props.onChange('EC');
    render();
    const pendingFind = nodes(render()).find((node) => node.props.label === '查找 Adv、PID 或 EC')!.props.onFind();
    button(render(), '总和')!.props.onClick();
    render();

    // 未等 A 的查找与分页返回，立刻改条件发起查询 B 并完成。
    byId('seed1').props.onChange({ target: { value: '2' } });
    await byId('generate').props.onClick();
    await settle();
    expect(text(byId('static-table'))).toContain('BBBBBBBB');

    // 迟到的 A 的 static.page、static.find 与 static.progress 乱序抵达。
    if (lateMode === 'resolve') {
      resolveLatePage({ jobId: 'ord-A', total: 500, scanned: 100, offset: 0, rows: [rowA] });
      resolveLateFind({ jobId: 'ord-A', total: 500, scanned: 100, offset: 0, rows: [], foundIndex: 405 });
    } else {
      rejectLatePage(new Error('旧分页失败'));
      rejectLateFind(new Error('旧查找失败'));
    }
    await pendingFind;
    put('ord-A', { matched: 99, error: '旧作业迟到报错', done: true });
    await settle();

    // B 的展示、选中标本、状态及复制/导出均不受 A 的迟到回执影响。
    expect(text(byId('static-table'))).toContain('BBBBBBBB');
    expect(text(byId('static-table'))).not.toContain('AAAAAAAA');
    expect(nodes(render()).find((node) => node.props.testId === 'static-one')?.props.row?.pid).toBe('BBBBBBBB');
    const statusText = text(nodes(byId('static-status')).find((node) => node.props.className === 't'));
    expect(statusText).toBe('候选已生成');
    await button(render(), '复制全部')!.props.onClick();
    await byId('export-csv').props.onClick();
    expect(copyCalls).toEqual([{ jobId: 'ord-B', adv: undefined }]);
    expect(exportCalls).toEqual([expect.objectContaining({ jobId: 'ord-B', format: 'csv' })]);
  });

  // R.1 / R.4：状态优先级与结果-条件绑定属性测试。
  // 覆盖多组条件（seed1、species、extraAdv、shiny）、运行中改条件、取消失败、失败、取消、提交失败等操作序列。
  it.each([0, 13, 77, 20261227])('属性：页面结果、选中项、复制导出与状态始终与所绑定查询一致 seed=%i', async (seed) => {
    vi.stubGlobal('document', new EventTarget());
    let x = seed;
    const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
    type Job = { id: string; tag: string; condKey: string; done: boolean; cancelled: boolean; error?: string };
    const jobs: Job[] = [];
    let refuseCancel = false;
    let refuseSubmit = false;
    let submitFailed = false;
    let submitFailedKey = '';
    const put = (job: Job) => {
      wire.state = {
        ...wire.state,
        staticProgress: {
          ...wire.state.staticProgress,
          [job.id]: {
            type: 'static.progress', jobId: job.id, scanned: 50, range: 100, matched: job.error ? 0 : 3,
            done: job.done, cancelled: job.cancelled, error: job.error,
          },
        },
      };
    };
    const copyTargets: string[] = [];
    const exportTargets: string[] = [];
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {} };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.page') {
        const job = jobs.find((item) => item.id === payload.jobId);
        if (!job || !job.done || job.cancelled || job.error) return { jobId: payload.jobId, total: 0, scanned: 50, offset: 0, rows: [] };
        return { jobId: job.id, total: 3, scanned: 100, offset: 0, rows: [staticRow(100, job.tag, `EC${job.tag}`, 493)] };
      }
      if (command === 'static.generate') {
        if (refuseSubmit) throw new Error('提交被拒');
        const id = `p-${seed}-${jobs.length}`;
        const tag = `PID${seed}_${jobs.length}`;
        const condKey = `${payload.query.seed1}|${payload.query.species}|${payload.query.extraAdv}|${payload.query.filter.shiny}`;
        const job: Job = { id, tag, condKey, done: false, cancelled: false };
        jobs.push(job);
        put(job);
        return { jobId: job.id };
      }
      if (command === 'static.cancel') {
        if (refuseCancel) throw new Error('网关没有响应');
        const job = jobs.find((item) => item.id === payload.jobId)!;
        if (!job.done) { job.done = job.cancelled = true; put(job); }
        return undefined;
      }
      if (command === 'static.copy') { copyTargets.push(payload.jobId); return { rows: 3 }; }
      if (command === 'static.export') { exportTargets.push(payload.jobId); return { path: 'x.csv', rows: 3 }; }
      throw new Error(`未预期的请求 ${command}`);
    });

    const render = mount(StaticPage);
    const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id);
    const status = () => byId('static-status')!;
    const settle = async () => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };

    let seed1 = '1';
    let species = 493;
    let extraAdv = 100000;
    let shiny: 'any' | 'either' | 'square' = 'any';
    const currentKey = () => `${seed1.padStart(16, '0')}|${species}|${extraAdv}|${shiny}`;

    byId('seed0')!.props.onChange({ target: { value: 'A' } });
    byId('seed1')!.props.onChange({ target: { value: seed1 } });

    const editCondition = (which: number) => {
      if (which === 0) {
        seed1 = String(1 + (seed ? n(3) : (seed1 === '1' ? 1 : 2)));
        byId('seed1')!.props.onChange({ target: { value: seed1 } });
      } else if (which === 1) {
        species = species === 493 ? 483 : 493;
        const item = nodes(render()).find((node) => node.props['data-topic'] === 'species' && node.type === 'button')!;
        item.props.onClick({ detail: 1 });
        nodes(render()).find((node) => node.props.testId === 'static-species')!.props.onChange(species);
        byId('stage-done')!.props.onClick();
      } else if (which === 2) {
        extraAdv = extraAdv === 100000 ? 200000 : 100000;
        const item = nodes(render()).find((node) => node.props['data-topic'] === 'range' && node.type === 'button')!;
        item.props.onClick({ detail: 1 });
        nodes(render()).find((node) => node.props.id === 'st-extra')!.props.onChange(extraAdv);
        byId('stage-done')!.props.onClick();
      } else {
        shiny = shiny === 'any' ? 'either' : shiny === 'either' ? 'square' : 'any';
        const item = nodes(render()).find((node) => node.props['data-topic'] === 'filter' && node.type === 'button')!;
        item.props.onClick({ detail: 1 });
        nodes(render()).find((node) => node.props.label === '异色')!.props.onChange(shiny);
        byId('stage-done')!.props.onClick();
      }
    };

    let cancelFailed = false;
    let boundJob: Job | null = null;
    // 种子 0 重放关键序列：A 生成并完成 → 改条件 → B 生成 → 运行中再改条件 → 取消 B 失败 → 取消 B 成功 → C 生成并失败 → D 提交失败。
    const script = [0, 1, 3, 0, 3, 4, 5, 0, 2, 6];
    const rounds = seed ? 60 : script.length;
    for (let round = 0; round < rounds; round += 1) {
      const op = seed ? n(7) : script[round];
      const ctx = `第 ${round} 步 操作 ${op}`;
      if (op === 0) {
        refuseCancel = false;
        refuseSubmit = false;
        cancelFailed = false;
        submitFailed = false;
        await byId('generate')!.props.onClick();
        boundJob = jobs.at(-1) ?? null;
      } else if (op === 1 && boundJob && !boundJob.done) {
        boundJob.done = true;
        cancelFailed = false;
        put(boundJob);
      } else if (op === 2 && boundJob && !boundJob.done) {
        boundJob.done = true;
        boundJob.error = '推算发生错误';
        cancelFailed = false;
        put(boundJob);
      } else if (op === 3) {
        editCondition(seed ? n(4) : (round === 2 ? 0 : 1));
      } else if ((op === 4 || op === 5) && boundJob && !boundJob.done) {
        refuseCancel = op === 4;
        await button(status(), '取消')!.props.onClick();
        cancelFailed = refuseCancel;
      } else if (op === 6) {
        refuseCancel = false;
        refuseSubmit = true;
        cancelFailed = false;
        await byId('generate')!.props.onClick();
        submitFailed = true;
        submitFailedKey = currentKey();
        boundJob = null;
        refuseSubmit = false;
      }
      await settle();

      const tree = render();
      const tableNode = nodes(tree).find((node) => node.props['data-testid'] === 'static-table');
      const tbodyNode = tableNode ? nodes(tableNode).find((node) => node.type === 'tbody') : undefined;
      const tableText = tbodyNode ? text(tbodyNode) : '';
      const specimen = nodes(tree).find((node) => node.props.testId === 'static-one');
      const statusText = text(nodes(status()).find((node) => node.props.className === 't'));
      const copyBtn = button(tree, '复制全部');
      const exportBtn = nodes(tree).find((node) => node.props['data-testid'] === 'export-csv');

      if (submitFailed) {
        expect(statusText, ctx).toBe(currentKey() === submitFailedKey ? '生成失败：提交被拒' : '条件已变更，请重新生成');
        expect(tableText, ctx).toBe('');
        expect(specimen, ctx).toBeUndefined();
        expect(copyBtn, ctx).toBeUndefined();
        expect(exportBtn, ctx).toBeUndefined();
        continue;
      }
      if (!boundJob) continue;

      const stale = boundJob.condKey !== currentKey();
      const completedOk = boundJob.done && !boundJob.cancelled && !boundJob.error;

      // 任何历史作业的行都绝不能出现在当前表格或标本中。
      for (const old of jobs) {
        if (old.id !== boundJob.id) {
          expect(tableText, `${ctx} 不得包含旧作业 ${old.id}`).not.toContain(old.tag);
          expect(specimen?.props.row?.pid, `${ctx} 标本不得属于旧作业 ${old.id}`).not.toBe(old.tag);
        }
      }

      if (completedOk) {
        expect(tableText, ctx).toContain(boundJob.tag);
        expect(specimen?.props.row?.pid, ctx).toBe(boundJob.tag);
        // 条件已偏离已绑定作业时（stale），必须禁用排序/复制/导出，防止在未匹配条件下误操作旧结果。
        expect(copyBtn?.props.disabled, ctx).toBe(stale);
        expect(exportBtn?.props.disabled, ctx).toBe(stale);
        copyTargets.length = 0;
        exportTargets.length = 0;
        await copyBtn!.props.onClick();
        await exportBtn!.props.onClick();
        expect(copyTargets, ctx).toEqual(stale ? [] : [boundJob.id]);
        expect(exportTargets, ctx).toEqual(stale ? [] : [boundJob.id]);
      } else {
        expect(tableText, ctx).not.toContain('PID');
        expect(specimen, ctx).toBeUndefined();
        if (copyBtn) expect(copyBtn.props.disabled, ctx).toBe(true);
        if (exportBtn) expect(exportBtn.props.disabled, ctx).toBe(true);
      }

      if (!boundJob.done) {
        if (cancelFailed) expect(statusText, ctx).toBe('取消失败：网关没有响应');
        else if (stale) expect(statusText, ctx).toContain('条件已变更');
        else expect(statusText, ctx).toBe('正在推算 50%，已得 3 只');
        expect(!!button(status(), '取消'), ctx).toBe(true);
      } else {
        expect(!!button(status(), '取消'), ctx).toBe(false);
        if (boundJob.error) expect(statusText, ctx).toBe(boundJob.error);
        else if (stale) expect(statusText, ctx).toBe('条件已变更，请重新生成');
        else if (boundJob.cancelled) expect(statusText, ctx).toBe('已取消，仅列出已得部分');
        else expect(statusText, ctx).toBe('候选已生成');
      }
    }
  });

  // 最小反例（P1 复审）：A 完成后改条件启动 B（含已拿 jobId 但首条 progress 未到、提交中未返 jobId、失败/取消/提交失败），
  // 此时切页卸载再重挂载 StaticPage，绝不得回退到旧作业 A 或允许对 A 排序/复制/导出。
  it.each(['awaitingProgress', 'submitting', 'error', 'cancelled', 'submitError'] as const)(
    '最小反例（跨切页重挂载）：启动 B（%s）后卸载重挂，绝不回退加载或操作旧作业 A', async (phase) => {
      const rowA = staticRow(100, 'AAAAAAAA', 'EC00000A', 493);
      const rowB = staticRow(200, 'BBBBBBBB', 'EC00000B', 493);
      const pageJobsAfterRemount: string[] = [];
      const copyCalls: unknown[] = [];
      const exportCalls: unknown[] = [];
      let remounted = false;
      let genCount = 0;
      let resolveSubmitB!: (v: { jobId: string }) => void;
      const put = (jobId: string, patch: Partial<Extract<import('../contract/types').BackendEvent, { type: 'static.progress' }>>) => {
        wire.state = {
          ...wire.state,
          staticProgress: {
            ...wire.state.staticProgress,
            [jobId]: { type: 'static.progress', jobId, scanned: 40, range: 100, matched: 0, done: false, ...patch },
          },
        };
      };
      wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {} };
      wire.request.mockImplementation(async (command, payload) => {
        if (command === 'static.generate') {
          genCount += 1;
          if (genCount === 1) {
            put('job-A', { scanned: 100, matched: 1, done: true });
            return { jobId: 'job-A' };
          }
          if (phase === 'submitError') throw new Error('后端拒绝');
          if (phase === 'submitting') {
            return new Promise<{ jobId: string }>((resolve) => { resolveSubmitB = resolve; });
          }
          if (phase === 'error') {
            put('job-B', { scanned: 40, matched: 0, done: true, error: '推算失败' });
          } else if (phase === 'cancelled') {
            put('job-B', { scanned: 40, matched: 0, done: true, cancelled: true });
          }
          // awaitingProgress 场景刻意不推送 job-B 的任何 static.progress，staticProgress 仍只有 job-A。
          return { jobId: 'job-B' };
        }
        if (command === 'static.page') {
          if (remounted) pageJobsAfterRemount.push(payload.jobId);
          if (payload.jobId === 'job-A') return { jobId: 'job-A', total: 1, scanned: 100, offset: 0, rows: [rowA] };
          const prog = wire.state.staticProgress[payload.jobId];
          if (!prog || prog.cancelled || prog.error || !prog.matched) {
            return { jobId: payload.jobId, total: 0, scanned: prog?.scanned ?? 0, offset: 0, rows: [] };
          }
          return { jobId: payload.jobId, total: 1, scanned: 100, offset: 0, rows: [rowB] };
        }
        if (command === 'static.copy') { copyCalls.push(payload); return { rows: 1 }; }
        if (command === 'static.export') { exportCalls.push(payload); return { path: 'a.csv', rows: 1 }; }
        throw new Error(`未预期的请求 ${command}`);
      });

      const first = mount(StaticPage);
      const settle = async (r: () => ReactNode) => { for (let i = 0; i < 6; i += 1) { r(); await flush(); } };
      const byId = (r: () => ReactNode, id: string) => nodes(r()).find((node) => node.props['data-testid'] === id);

      // 1. A 完成并展示。
      byId(first, 'seed0')!.props.onChange({ target: { value: 'A' } });
      byId(first, 'seed1')!.props.onChange({ target: { value: '1' } });
      await byId(first, 'generate')!.props.onClick();
      await settle(first);
      expect(text(byId(first, 'static-table'))).toContain('AAAAAAAA');

      // 2. 修改条件并启动 B。
      byId(first, 'seed1')!.props.onChange({ target: { value: '2' } });
      const pendingRun = byId(first, 'generate')!.props.onClick();
      if (phase !== 'submitting') await pendingRun;
      await settle(first);

      // 3. 模拟切页（卸载）再返回定点数据页（重新挂载）。
      first.unmount();
      remounted = true;
      const second = mount(StaticPage);
      await settle(second);

      const tree = second();
      const tableNode = nodes(tree).find((node) => node.props['data-testid'] === 'static-table');
      const specimen = nodes(tree).find((node) => node.props.testId === 'static-one');
      const copyBtn = button(tree, '复制全部');
      const exportCsv = nodes(tree).find((node) => node.props['data-testid'] === 'export-csv');
      const statusText = text(nodes(byId(second, 'static-status')).find((node) => node.props.className === 't'));

      // 核心不变式：重挂载后绝不请求、展示或操作旧作业 A。
      expect(pageJobsAfterRemount).not.toContain('job-A');
      expect(tableNode ? text(tableNode) : '').not.toContain('AAAAAAAA');
      expect(tableNode ? text(tableNode) : '').not.toContain('EC00000A');
      expect(specimen).toBeUndefined();
      expect(text(tree)).not.toContain('共 1 只候选');
      if (copyBtn) expect(copyBtn.props.disabled).toBe(true);
      if (exportCsv) expect(exportCsv.props.disabled).toBe(true);
      await copyBtn?.props.onClick?.();
      await exportCsv?.props.onClick?.();
      expect(copyCalls).toEqual([]);
      expect(exportCalls).toEqual([]);

      if (phase === 'submitting') {
        expect(statusText).toContain('正在提交');
        expect(byId(second, 'generate')?.props.disabled).toBe(true);
        // B 的 static.generate 返回后仍无进度，依旧不得回退到 A；直到 B 进度完成才展示 B。
        resolveSubmitB({ jobId: 'job-B' });
        await pendingRun;
        await settle(second);
        expect(pageJobsAfterRemount).not.toContain('job-A');
        expect(text(second())).not.toContain('AAAAAAAA');
        put('job-B', { scanned: 100, matched: 1, done: true });
        await settle(second);
        expect(text(byId(second, 'static-table'))).toContain('BBBBBBBB');
      } else if (phase === 'awaitingProgress') {
        expect(statusText).toContain('推算');
        put('job-B', { scanned: 100, matched: 1, done: true });
        await settle(second);
        expect(text(byId(second, 'static-table'))).toContain('BBBBBBBB');
      } else if (phase === 'error') {
        expect(statusText).toBe('推算失败');
      } else if (phase === 'submitError') {
        expect(statusText).toBe('生成失败：后端拒绝');
      }
      second.unmount();
    },
  );

  // 属性测试（R.1 / R.4）：跨切页重挂载与会话重建随机序列下，启动新查询后绝不泄露旧作业，换会话自动解除旧绑定。
  it.each([11, 97, 20261227])('属性：跨切页重挂载与会话切换序列下绑定严格隔离 seed=%i', async (seed) => {
    const n = seeded(seed);
    let seq = 0;
    const jobs = new Map<string, { tag: string; done: boolean; error?: string }>();
    const put = (jobId: string, patch: Partial<Extract<import('../contract/types').BackendEvent, { type: 'static.progress' }>>) => {
      wire.state = {
        ...wire.state,
        staticProgress: {
          ...wire.state.staticProgress,
          [jobId]: { type: 'static.progress', jobId, scanned: 50, range: 100, matched: 1, done: false, ...patch },
        },
      };
    };
    const copyTargets: string[] = [];
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {} };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.generate') {
        const id = `m-${seed}-${++seq}`;
        const tag = `MPID${seed}_${seq}`;
        jobs.set(id, { tag, done: false });
        return { jobId: id };
      }
      if (command === 'static.page') {
        const job = jobs.get(payload.jobId);
        return { jobId: payload.jobId, total: job?.done && !job.error ? 1 : 0, scanned: 100, offset: 0,
          rows: job?.done && !job.error ? [staticRow(10, job.tag, `EC${job.tag}`, 493)] : [] };
      }
      if (command === 'static.cancel') return undefined;
      if (command === 'static.copy') { copyTargets.push(payload.jobId); return { rows: 1 }; }
      throw new Error(`未预期的请求 ${command}`);
    });

    let page = mount(StaticPage);
    const settle = async () => { for (let i = 0; i < 4; i += 1) { page(); await flush(); } };
    const byId = (id: string) => nodes(page()).find((node) => node.props['data-testid'] === id);
    let currentJobId: string | null = null;
    let seed1 = '1';
    const fillSeeds = () => {
      byId('seed0')!.props.onChange({ target: { value: 'A' } });
      byId('seed1')!.props.onChange({ target: { value: seed1 } });
    };
    fillSeeds();

    for (let step = 0; step < 30; step += 1) {
      const op = step === 0 ? 0 : n(5);
      const ctx = `seed=${seed} step=${step} op=${op}`;
      if (op === 0) {
        // 发起新查询（先不发 progress，直接测试等待态与跨挂载）。
        seed1 = String(1 + (step % 4));
        fillSeeds();
        await byId('generate')!.props.onClick();
        currentJobId = `m-${seed}-${seq}`;
      } else if (op === 1 && currentJobId) {
        // 让当前绑定作业完成或报错。
        const job = jobs.get(currentJobId)!;
        job.done = true;
        if (n(3) === 0) job.error = '推算中断';
        put(currentJobId, { scanned: 100, matched: job.error ? 0 : 1, done: true, error: job.error });
      } else if (op === 2) {
        // 切页卸载再重挂载。
        page.unmount();
        page = mount(StaticPage);
        fillSeeds();
      } else if (op === 3) {
        // 仅修改条件不重生成（触发 stale）。
        seed1 = String(10 + (step % 4));
        fillSeeds();
      } else if (op === 4) {
        // 会话重置：递增 session 并清空 staticProgress，旧会话绑定必须立即失效。
        wire.state = { ...wire.state, session: wire.state.session + 1, staticProgress: {} };
        currentJobId = null;
      }
      await settle();

      const tree = page();
      const tbody = nodes(tree).find((node) => node.type === 'tbody');
      const tableText = tbody ? text(tbody) : '';
      for (const [id, info] of jobs) {
        if (id !== currentJobId) {
          expect(tableText, `${ctx} 不得泄露旧作业 ${id}`).not.toContain(info.tag);
        }
      }
      if (currentJobId) {
        const cur = jobs.get(currentJobId)!;
        if (!cur.done || cur.error) {
          expect(tableText, ctx).not.toContain('MPID');
          copyTargets.length = 0;
          await button(tree, '复制全部')?.props.onClick?.();
          expect(copyTargets, ctx).toEqual([]);
        }
      }
    }
    page.unmount();
  });

  it('所示 PID 依存档换算，结果用的是另一份存档时在表格上方注明', async () => {
    const applied = { version: 'SP', tid: 1, sid: 2 };
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: { other: { type: 'static.progress', jobId: 'other', scanned: 9, range: 9, matched: 0, done: true, appliedProfile: applied as never } } };
    wire.request.mockResolvedValue({ jobId: 'other', total: 0, rows: [], appliedProfile: applied });
    const render = mount(StaticPage);
    render();
    await flush();
    const shown = text(render());
    expect(shown).toContain('PID 依 明亮珍珠 1 / 2 换算');
    // 是否异色由这一帧的随机数决定，与存档无关。
    expect(shown).not.toContain('异色按');
  });

  // 最小反例（P2-1）：存在旧 localStorage["static.q"] = q1 时，改条件为 q2 提交并在 cancel 或 generate 在途时切页重挂载，
  // 挂载必须优先恢复 activeBinding.query（q2），绝不回退读 q1 导致新作业永久锁定 stale；同时保留 nav.params 覆盖行为。
  it.each(['duringGenerate', 'duringCancel'] as const)(
    '最小反例（P2-1）：提交在途（%s）切页重挂载时恢复已提交条件 q2，不永久锁定 stale', async (inflight) => {
      vi.stubGlobal('document', new EventTarget());
      const storage = new Map<string, string>();
      vi.stubGlobal('localStorage', {
        getItem: (key: string) => storage.get(key) ?? null,
        setItem: (key: string, val: string) => { storage.set(key, val); },
        removeItem: (key: string) => { storage.delete(key); },
      });
      const q1 = {
        seed0: 'AAAA', seed1: '1111', initialAdv: 0, extraAdv: 100000, offset: 0,
        species: 493, lead: 'none', filter: { shiny: 'any' },
      };
      storage.set('static.q', JSON.stringify(q1));

      let resolveCancel!: () => void;
      let resolveGenerate!: (value: { jobId: string }) => void;
      let genCalls = 0;
      const put = (jobId: string, patch: Partial<Extract<import('../contract/types').BackendEvent, { type: 'static.progress' }>>) => {
        wire.state = {
          ...wire.state,
          staticProgress: {
            ...wire.state.staticProgress,
            [jobId]: { type: 'static.progress', jobId, scanned: 50, range: 100, matched: 1, done: false, ...patch },
          },
        };
      };
      wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {}, staticBinding: null };
      wire.request.mockImplementation(async (command, payload) => {
        if (command === 'static.generate') {
          genCalls += 1;
          if (inflight === 'duringCancel' && genCalls === 1) {
            put('job-1', { scanned: 20, matched: 0, done: false });
            return { jobId: 'job-1' };
          }
          if (inflight === 'duringGenerate') {
            return new Promise((resolve) => { resolveGenerate = resolve; });
          }
          return { jobId: 'job-2' };
        }
        if (command === 'static.cancel') {
          return new Promise<void>((resolve) => { resolveCancel = resolve; });
        }
        if (command === 'static.page') {
          return { jobId: payload.jobId, total: 1, scanned: 100, offset: 0, rows: [staticRow(200, '22222222', 'EC000002', 483)] };
        }
        if (command === 'static.copy') return { rows: 1 };
        if (command === 'static.export') return { path: 'q2.csv', rows: 1 };
        throw new Error(`未预期的请求 ${command}`);
      });

      const first = mount(StaticPage);
      const settle = async (r: () => ReactNode) => { for (let i = 0; i < 6; i += 1) { r(); await flush(); } };
      const byId = (r: () => ReactNode, id: string) => nodes(r()).find((node) => node.props['data-testid'] === id);

      if (inflight === 'duringCancel') {
        await byId(first, 'generate')!.props.onClick();
        await settle(first);
      }

      // 将条件从 q1 修改为 q2（改 seed1、物种 493 → 483、筛选异色）。
      byId(first, 'seed1')!.props.onChange({ target: { value: '2222' } });
      nodes(first()).find((node) => node.props['data-topic'] === 'species' && node.type === 'button')!.props.onClick({ detail: 1 });
      nodes(first()).find((node) => node.props.testId === 'static-species')!.props.onChange(483);
      byId(first, 'stage-done')!.props.onClick();
      nodes(first()).find((node) => node.props['data-topic'] === 'filter' && node.type === 'button')!.props.onClick({ detail: 1 });
      nodes(first()).find((node) => node.props.label === '异色')!.props.onChange('either');
      byId(first, 'stage-done')!.props.onClick();

      // 发起提交但不等待完成，立刻卸载再重挂载模拟切页返回。
      const pendingRun = byId(first, 'generate')!.props.onClick();
      await flush();
      first.unmount();

      const second = mount(StaticPage);
      await settle(second);

      // 兑现在途请求并推送 job-2 完成进度。
      if (inflight === 'duringCancel') {
        put('job-1', { scanned: 20, matched: 0, done: true, cancelled: true });
        resolveCancel();
      } else {
        resolveGenerate({ jobId: 'job-2' });
      }
      await pendingRun;
      put('job-2', { scanned: 100, matched: 1, done: true });
      await settle(second);

      const tree = second();
      expect(byId(second, 'seed0')?.props.value).toBe('AAAA');
      expect(byId(second, 'seed1')?.props.value).toBe('2222');
      expect(text(nodes(byId(second, 'static-status')).find((node) => node.props.className === 't'))).toBe('候选已生成');
      expect(text(byId(second, 'static-table'))).toContain('22222222');
      // 排序、查找、复制、导出按钮均应解锁可用。
      expect(button(tree, 'Adv')?.props.disabled).toBe(false);
      expect(nodes(tree).find((node) => node.props.label === '查找 Adv、PID 或 EC')?.props.disabled).toBe(false);
      expect(button(tree, '复制全部')?.props.disabled).toBe(false);
      expect(byId(second, 'export-csv')?.props.disabled).toBe(false);
      expect(button(tree, '导出 TXT')?.props.disabled).toBe(false);

      // 验证测种页带 Seed 跳转（nav.seq 变化）仍正常覆盖 Seed，且不污染已保存的 binding.query 快照。
      wire.state = { ...wire.state, nav: { page: 'static', params: { seed0: 'CAFE', seed1: 'BEEF' }, seq: wire.state.nav.seq + 1 } };
      await settle(second);
      expect(byId(second, 'seed0')?.props.value).toBe('CAFE');
      expect(byId(second, 'seed1')?.props.value).toBe('BEEF');
      expect(wire.state.staticBinding?.query.seed1).toBe('2222');
      second.unmount();
    },
  );

  // 最小反例（P2-3）：提交失败（submitError）或旧作业操作失败（actionError）后，
  // 修改表单为无效或有效新条件时，旧失败文案须退让，不再遮蔽当前表单校验或变更提示；改回原条件时恢复如实展示。
  it('最小反例（P2-3）：submitError 与 actionError 在条件变更后退让给当前状态提示', async () => {
    vi.stubGlobal('document', new EventTarget());
    let failMode: 'submit' | 'copy' | 'none' = 'submit';
    const put = (jobId: string) => {
      wire.state = {
        ...wire.state,
        staticProgress: {
          ...wire.state.staticProgress,
          [jobId]: { type: 'static.progress', jobId, scanned: 100, range: 100, matched: 1, done: true },
        },
      };
    };
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {}, staticBinding: null };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.generate') {
        if (failMode === 'submit') throw new Error('后端拒绝');
        put('job-ok');
        return { jobId: 'job-ok' };
      }
      if (command === 'static.page') {
        return { jobId: payload.jobId, total: 1, scanned: 100, offset: 0, rows: [staticRow(10, 'AAAAAAAA', 'EC00000A', 493)] };
      }
      if (command === 'static.copy') {
        if (failMode === 'copy') throw new Error('剪贴板不可用');
        return { rows: 1 };
      }
      throw new Error(`未预期的请求 ${command}`);
    });

    const render = mount(StaticPage);
    const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id);
    const statusText = () => text(nodes(byId('static-status')).find((node) => node.props.className === 't'));
    const settle = async () => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };

    // 1. 触发 submitError。
    byId('seed0')!.props.onChange({ target: { value: 'A' } });
    byId('seed1')!.props.onChange({ target: { value: '1' } });
    await byId('generate')!.props.onClick();
    await settle();
    expect(statusText()).toBe('生成失败：后端拒绝');

    const verifyYield = async (expectedWhenRestored: string) => {
      // 清空 Seed → 尚缺 Seed
      byId('seed0')!.props.onChange({ target: { value: '' } });
      await settle();
      expect(statusText()).toBe('尚缺 Seed');
      byId('seed0')!.props.onChange({ target: { value: 'A' } });

      // 版本冲突（BD 存档下选珍珠独占 484）→ 与存档版本不符提示
      nodes(render()).find((node) => node.props['data-topic'] === 'species' && node.type === 'button')!.props.onClick({ detail: 1 });
      nodes(render()).find((node) => node.props.testId === 'static-species')!.props.onChange(484);
      byId('stage-done')!.props.onClick();
      await settle();
      expect(statusText()).toContain('明亮珍珠');
      expect(statusText()).not.toContain(expectedWhenRestored);
      nodes(render()).find((node) => node.props['data-topic'] === 'species' && node.type === 'button')!.props.onClick({ detail: 1 });
      nodes(render()).find((node) => node.props.testId === 'static-species')!.props.onChange(493);
      byId('stage-done')!.props.onClick();

      // 范围越界 → 范围须为整数，且不超过上限
      nodes(render()).find((node) => node.props['data-topic'] === 'range' && node.type === 'button')!.props.onClick({ detail: 1 });
      nodes(render()).find((node) => node.props.id === 'st-extra')!.props.onChange(-1);
      byId('stage-done')!.props.onClick();
      await settle();
      expect(statusText()).toBe('范围须为整数，且不超过上限');
      nodes(render()).find((node) => node.props['data-topic'] === 'range' && node.type === 'button')!.props.onClick({ detail: 1 });
      nodes(render()).find((node) => node.props.id === 'st-extra')!.props.onChange(100000);
      byId('stage-done')!.props.onClick();

      // 有效新条件 q2 → 条件已变更，请重新生成
      byId('seed1')!.props.onChange({ target: { value: '2' } });
      await settle();
      expect(statusText()).toBe('条件已变更，请重新生成');

      // 改回原条件 q1（stale === false）→ 如实恢复该条件的失败文案
      byId('seed1')!.props.onChange({ target: { value: '1' } });
      await settle();
      expect(statusText()).toBe(expectedWhenRestored);
    };

    await verifyYield('生成失败：后端拒绝');

    // 2. 触发已绑定作业上的 actionError（复制失败），同样验证改条件后退让。
    failMode = 'copy';
    await byId('generate')!.props.onClick();
    await settle();
    await button(render(), '复制全部')!.props.onClick();
    await settle();
    expect(statusText()).toBe('复制失败：剪贴板不可用');
    await verifyYield('复制失败：剪贴板不可用');
    render.unmount();
  });

  // 最小反例（P3-1）：stale 状态下 <Pager> 须禁用且不发出翻页请求；
  // 非编辑态修改目标物种后，页首 <TargetTile> 物种须与选中标本保持一致，进入编辑态才显示新物种。
  it('最小反例（P3-1）：stale 下分页禁用且页首立绘物种与选中标本一致', async () => {
    vi.stubGlobal('document', new EventTarget());
    const pageOffsets: number[] = [];
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {}, staticBinding: null };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.generate') {
        wire.state = {
          ...wire.state,
          staticProgress: {
            'job-p3': { type: 'static.progress', jobId: 'job-p3', scanned: 500, range: 500, matched: 500, done: true },
          },
        };
        return { jobId: 'job-p3' };
      }
      if (command === 'static.page') {
        pageOffsets.push(payload.offset);
        return {
          jobId: payload.jobId, total: 500, scanned: 500, offset: payload.offset,
          rows: [staticRow(100 + payload.offset, `PID_${payload.offset}`, `EC_${payload.offset}`, 493)],
        };
      }
      throw new Error(`未预期的请求 ${command}`);
    });

    const render = mount(StaticPage);
    const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id);
    const settle = async () => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };
    const pagerEl = () => nodes(render()).find((node) => node.type === Pager)!;
    const pagerButtons = () => nodes(Pager(pagerEl().props as Parameters<typeof Pager>[0])).filter((node) => node.type === 'button');
    const tileEl = () => nodes(render()).find((node) => node.type === TargetTile)!;

    byId('seed0')!.props.onChange({ target: { value: 'A' } });
    byId('seed1')!.props.onChange({ target: { value: '1' } });
    await byId('generate')!.props.onClick();
    await settle();

    // 1. 非 stale 状态：分页可用，点击下一页触发 static.page(offset: 200)，页首立绘为 493（闪光）。
    expect(pagerEl().props.busy).toBe(false);
    const nextBtn = pagerButtons().find((node) => node.props['aria-label'] === '下一页')!;
    expect(nextBtn.props.disabled).toBe(false);
    expect(tileEl().props).toMatchObject({ id: 493, shiny: true });
    nextBtn.props.onClick();
    await settle();
    expect(pageOffsets).toContain(200);

    // 2. 切目标物种 493 → 483（不重新生成 → stale）：
    //    编辑态时立绘预览新物种 483；收起后展示旧标本（493），立绘必须仍为 493，且分页全部禁用不再发请求。
    nodes(render()).find((node) => node.props['data-topic'] === 'species' && node.type === 'button')!.props.onClick({ detail: 1 });
    nodes(render()).find((node) => node.props.testId === 'static-species')!.props.onChange(483);
    expect(tileEl().props).toMatchObject({ id: 483, shiny: false });
    byId('stage-done')!.props.onClick();
    await settle();

    expect(nodes(render()).find((node) => node.props.testId === 'static-one')?.props.row?.species).toBe(493);
    expect(tileEl().props).toMatchObject({ id: 493, shiny: true });
    expect(pagerEl().props.busy).toBe(true);
    expect(pagerButtons().every((node) => node.props.disabled === true)).toBe(true);
    const beforeCalls = pageOffsets.length;
    pagerEl().props.onPage(0);
    await settle();
    expect(pageOffsets.length).toBe(beforeCalls);
    render.unmount();
  });

  // 最小反例（P2-A）：已取消且保留部分结果（total > 200）的作业，未改条件时允许翻阅已得页，
  // 排序/查找/复制/导出仍保持禁用；改条件进入 stale 后分页立即禁用且不再发翻页请求。
  it.each([400, 40_000])('最小反例（P2-A）：已取消作业保留 %i 条部分结果时未改条件可翻页，stale 后禁用', async (partialTotal) => {
    const pageOffsets: number[] = [];
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {}, staticBinding: null };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.generate') {
        wire.state = {
          ...wire.state,
          staticProgress: {
            'job-cancelled': {
              type: 'static.progress', jobId: 'job-cancelled',
              scanned: partialTotal, range: 200_000, matched: partialTotal, done: true, cancelled: true,
            },
          },
        };
        return { jobId: 'job-cancelled' };
      }
      if (command === 'static.page') {
        pageOffsets.push(payload.offset);
        return {
          jobId: payload.jobId, total: partialTotal, scanned: partialTotal, offset: payload.offset,
          rows: [staticRow(100 + payload.offset, `CPID_${payload.offset}`, `CEC_${payload.offset}`, 493)],
        };
      }
      throw new Error(`未预期的请求 ${command}`);
    });

    const render = mount(StaticPage);
    const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id);
    const settle = async () => { for (let i = 0; i < 6; i += 1) { render(); await flush(); } };
    const pagerEl = () => nodes(render()).find((node) => node.type === Pager)!;
    const pagerButtons = () => nodes(Pager(pagerEl().props as Parameters<typeof Pager>[0])).filter((node) => node.type === 'button');
    const statusText = () => text(nodes(byId('static-status')).find((node) => node.props.className === 't'));

    byId('seed0')!.props.onChange({ target: { value: 'A' } });
    byId('seed1')!.props.onChange({ target: { value: '1' } });
    await byId('generate')!.props.onClick();
    await settle();

    // 1. 未改条件（stale === false）：提示已取消但仍可翻阅已得页，排序/查找/复制/导出保持禁用。
    expect(statusText()).toBe('已取消，仅列出已得部分');
    expect(text(byId('static-table'))).toContain('CPID_0');
    expect(pagerEl().props.busy).toBe(false);
    const nextBtn = pagerButtons().find((node) => node.props['aria-label'] === '下一页')!;
    expect(nextBtn.props.disabled).toBe(false);
    expect(button(render(), 'Adv')?.props.disabled).toBe(true);
    expect(nodes(render()).find((node) => node.props.label === '查找 Adv、PID 或 EC')?.props.disabled).toBe(true);
    expect(button(render(), '复制全部')?.props.disabled).toBe(true);
    expect(button(render(), '导出 TXT')?.props.disabled).toBe(true);
    expect(byId('export-csv')?.props.disabled).toBe(true);

    // 翻至第 2 页：发起 static.page(offset: 200) 并展示新页内容。
    nextBtn.props.onClick();
    await settle();
    expect(pageOffsets).toContain(200);
    expect(text(byId('static-table'))).toContain('CPID_200');

    // 2. 改条件进入 stale：分页按钮全部禁用，changePage 不再发起请求。
    byId('seed1')!.props.onChange({ target: { value: '2' } });
    await settle();
    expect(statusText()).toBe('条件已变更，请重新生成');
    expect(pagerEl().props.busy).toBe(true);
    expect(pagerButtons().every((node) => node.props.disabled === true)).toBe(true);
    const callsBeforeStalePage = pageOffsets.length;
    pagerEl().props.onPage(0);
    await settle();
    expect(pageOffsets.length).toBe(callsBeforeStalePage);

    // 3. 改回原条件（stale === false）：恢复允许翻回首页。
    byId('seed1')!.props.onChange({ target: { value: '1' } });
    await settle();
    expect(pagerEl().props.busy).toBe(false);
    pagerButtons().find((node) => node.props['aria-label'] === '首页')!.props.onClick();
    await settle();
    expect(pageOffsets.at(-1)).toBe(0);
    expect(text(byId('static-table'))).toContain('CPID_0');
    render.unmount();
  });
});

describe('SPEC-22/24/28 自动 TID 与记录', () => {
  it('保留十亿帧搜索上限并从自动 TID 配置和 OCR 页移除屏幕 TID 核对', async () => {
    wire.request.mockResolvedValue(tidConfig);
    const render = mount(TidPage);
    render();
    await flush();
    const config = render() as Element;
    const view = mount(() => (config.type as (props: Element['props']) => ReactNode)(config.props));
    expect(text(view(false))).toContain('取名完成后，请于游戏内核对训练家卡片。');
    nodes(view(false)).find((node) => node.props['data-topic'] === 'more' && node.type === 'button')!.props.onClick({ detail: 1 });
    const configTree = view(false);
    expect(nodes(configTree).find((node) => node.props.id === 'tid-range')?.props.max).toBe(1_000_000_000);
    expect(nodes(configTree).some((node) => node.props['data-testid'] === 'tid-ocr-enabled')).toBe(false);
    const { render: renderOcr } = await ocrPage([]);
    expect(nodes(renderOcr()).flatMap((node) => node.props.options ?? []).some((option) => option.v === 'tid')).toBe(false);
  });

  it.each([0, 57, 1_000_000])('独立 ID 表沿用目标池与 Adv 0 布局（测种位置 %i）', (adv) => {
    const render = mount(() => TidIdTable({ tabs: null, targets: tidConfig.targets, handoff: { seed0: '1', seed1: '2', adv, measuredAt: 1 }, consumeHandoff() {} }));
    wire.request.mockResolvedValue({ tableId: 'table', total: 2, matches: [] });
    const tree = render();
    expect(text(tree)).toContain('Adv 0 至');
    expect(text(tree)).toContain('2 个号码，取自自动 TID');
    expect(nodes(tree).filter((node) => node.type === 'input')).toHaveLength(2);
    expect(wire.request).toHaveBeenCalledWith('tid.table.generate', expect.objectContaining({ adv, targets: tidConfig.targets }));
  });

  const openTable = (targets?: number[]) => mount(() => TidIdTable({ tabs: null, targets, consumeHandoff() {} }));
  const table = (tree: ReactNode) => nodes(tree).find((node) => node.type === TidRows);
  const edit = (tree: ReactNode, key: 'seed0' | 'seed1', value: string) =>
    nodes(tree).find((node) => node.props['data-testid'] === `tid-table-${key}`)!.props.onChange({ target: { value } });
  const editRange = (tree: ReactNode, value: number) =>
    nodes(tree).find((node) => node.props['aria-label'] === 'ID 表搜索范围')!.props.onChange(value);
  const manual = (targets: number[]) => {
    const render = openTable(targets);
    edit(render(), 'seed0', '1');
    edit(render(), 'seed1', '2');
    editRange(render(), 0);
    button(render(), '生成 ID 表')!.props.onClick();
    return render;
  };

  it('SPEC-28 切回自动 TID 将目标池 A 换成等长的 B 后，范围 0 的匹配数和仅目标只取新表', async () => {
    // 范围 0 只有 Adv 0 一行。表 A 命中，表 B 不命中，网关按生成时的目标池筛选。
    wire.request.mockImplementation(async (command, query) => {
      if (command === 'tid.rows') return { total: query.onlyTargets && query.tableId === 'B' ? 0 : 1, rows: [] };
      const matches = query.targets.includes(42) ? [0] : [];
      return { tableId: matches.length ? 'A' : 'B', total: 1, matches, matchCount: matches.length };
    });
    const first = manual([42]);
    await flush();
    expect(table(first())?.props).toMatchObject({ source: { tableId: 'A' }, matchCount: 1, target: 0 });
    const second = openTable([77]);
    expect(text(second())).toContain('1 个号码，取自自动 TID');
    expect(table(second())).toBeUndefined();
    button(second(), '生成 ID 表')!.props.onClick();
    await flush();
    expect(wire.request).toHaveBeenCalledWith('tid.table.generate', expect.objectContaining({ range: 0, targets: [77] }));
    const result = table(second())!;
    expect(result.props).toMatchObject({ source: { tableId: 'B' }, matchCount: 0, target: undefined });
    const rows = mount(() => TidRows(result.props as Parameters<typeof TidRows>[0]));
    const filter = nodes(rows()).find((node) => node.props.options)!;
    expect(filter.props.options[1].l).toBe('仅目标 0');
    filter.props.onChange('targets');
    rows();
    expect(wire.request).toHaveBeenLastCalledWith('tid.rows', expect.objectContaining({ tableId: 'B', onlyTargets: true }));
  });

  // 原反例：翻页或排序的读取期间「预计到达」一列先消失再出现，列宽来回跳动，正在操作的表头也丢了焦点。
  it('SPEC-28 读取下一页期间列数不变；复制时写「取消复制」，导出时写「取消导出」', async () => {
    const row = (adv: number, timed: boolean) => ({ adv, display: 1, tid: 1, sid: 0, tsv: 0, elapsedMs: 5, ...(timed && { arrivalAt: 9 }) });
    for (const timed of [true, false]) {
      let answer = () => {};
      wire.request.mockImplementation((command, query) => command !== 'tid.rows' ? new Promise(() => {}) : query.limit === 0 ? Promise.resolve({ total: 500, rows: [] })
        : new Promise((resolve) => { answer = () => resolve({ total: 500, rows: [row(query.offset, timed)] }); }));
      const render = mount(() => TidRows({ source: { tableId: `timed-${timed}` }, matches: [], matchCount: 0 }));
      const heads = () => nodes(render()).filter((node) => node.type === 'th').map((node) => text(node));
      render();
      answer();
      await flush();
      const full = heads();
      expect(full.includes('预计到达')).toBe(timed);
      for (const label of ['六位号码', 'Adv']) {
        button(render(), label)!.props.onClick();
        expect(heads(), '读取期间').toEqual(full);
        answer();
        await flush();
        expect(heads(), '读取之后').toEqual(full);
      }
      for (const [label, cancel] of [['复制全部', '取消复制'], ['导出 CSV', '取消导出']] as const) {
        const again = mount(() => TidRows({ source: { tableId: `${label}-${timed}` }, matches: [], matchCount: 0 }));
        again();
        answer();
        await flush();
        void button(again(), label)!.props.onClick();
        expect(nodes(again()).filter((node) => node.type === 'button').map((node) => text(node)).filter((name) => name.startsWith('取消'))).toEqual([cancel]);
      }
    }
  });

  it('SPEC-28 改动任一 Seed、范围或池内容立即隐藏表，恢复等价输入时复用有效结果', async () => {
    wire.request.mockResolvedValue({ tableId: 'saved', total: 1, matches: [] });
    const render = manual([3, 4]);
    await flush();
    for (const key of ['seed0', 'seed1'] as const) {
      for (const value of ['3', '', `Z${key === 'seed0' ? '1' : '2'}`]) {
        edit(render(), key, value);
        expect(table(render())).toBeUndefined();
      }
      edit(render(), key, key === 'seed0' ? '0x01' : '002');
      expect(table(render())?.props.source.tableId).toBe('saved');
    }
    for (const range of [1, 1_000_000_000]) {
      editRange(render(), range);
      expect(table(render())).toBeUndefined();
    }
    editRange(render(), 0);
    for (const pool of [[], [3], [3, 5], [3, 4, 5]]) expect(table(openTable(pool)())).toBeUndefined();
    expect(table(openTable([4, 3])())?.props.source.tableId).toBe('saved');
    expect(button(openTable([])(), '生成 ID 表')?.props.disabled).toBe(false);
    expect(button(openTable()(), '生成 ID 表')?.props.disabled).toBe(true);
    expect(wire.request).toHaveBeenCalledTimes(1);
  });

  it.each([{ adv: 0, measuredAt: 2 }, { adv: 1, measuredAt: 1 }])('SPEC-28 交接锚点变化 $adv / $measuredAt 不复用旧到达时间', async (anchor) => {
    const seed = { seed0: 'A', seed1: 'B' };
    let targets: number[] | undefined;
    let handoff = { ...seed, adv: 0, measuredAt: 1 };
    const render = mount(() => TidIdTable({ tabs: null, targets, handoff, consumeHandoff() {} }));
    wire.request.mockResolvedValue({ tableId: 'anchor', total: 1, matches: [] });
    render();
    expect(wire.request).not.toHaveBeenCalled();
    targets = [];
    render();
    await flush();
    expect(table(render())?.props.source.tableId).toBe('anchor');
    handoff = { ...seed, ...anchor };
    render();
    expect(table(render())).toBeUndefined();
    await flush();
    expect(table(render())?.props.source.tableId).toBe('anchor');
    // 手填相同数值也会解除测种锚点，不能再显示实时时间列。
    edit(render(), 'seed0', '0xA');
    expect(table(render())).toBeUndefined();
    expect(wire.request).toHaveBeenCalledTimes(2);
  });

  it.each(['成功', '失败'] as const)('SPEC-28 切页后旧表迟到的%s回执不能覆盖新池结果', async (outcome) => {
    let finish!: () => void;
    wire.request.mockReturnValueOnce(new Promise((resolve, reject) => {
      finish = () => outcome === '成功' ? resolve({ tableId: 'late', total: 1, matches: [0] }) : reject(new Error('旧生成失败'));
    })).mockResolvedValueOnce({ tableId: 'new', total: 1, matches: [] });
    manual([10]);
    const next = openTable([11]);
    expect(button(next(), '生成 ID 表')?.props.disabled).toBe(false);
    button(next(), '生成 ID 表')!.props.onClick();
    await flush();
    finish();
    await flush();
    expect(text(next())).not.toContain('旧生成失败');
    expect(table(openTable([11])())?.props.source.tableId).toBe('new');
    expect(table(openTable([10])())).toBeUndefined();
  });

  it('SPEC-28 切页继续观察同一生成，取消或失败不丢已发布表，迟到回执不覆盖下一次生成', async () => {
    let finish!: (value: unknown) => void;
    wire.request.mockResolvedValueOnce({ tableId: 'previous', total: 1, matches: [] })
      .mockRejectedValueOnce(new Error('生成失败'))
      .mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }))
      .mockResolvedValueOnce(undefined)
      .mockResolvedValueOnce({ tableId: 'current', total: 1, matches: [] });
    const first = manual([20]);
    await flush();
    button(first(), '生成 ID 表')!.props.onClick();
    await flush();
    expect(text(first())).toContain('生成失败');
    expect(table(first())?.props.source.tableId).toBe('previous');
    button(first(), '生成 ID 表')!.props.onClick();
    const next = openTable([20]);
    const cancel = button(next(), '取消生成')!;
    cancel.props.onClick();
    await flush();
    expect(table(next())?.props.source.tableId).toBe('previous');
    button(next(), '生成 ID 表')!.props.onClick();
    cancel.props.onClick();
    finish({ tableId: 'cancelled', total: 1, matches: [0] });
    await flush();
    expect(table(openTable([20])())?.props.source.tableId).toBe('current');
    expect(wire.request.mock.calls.filter(([command]) => command === 'tid.table.cancelGeneration')).toHaveLength(1);
  });

  it('SPEC-28 全局取消未确认时不重复发送，取消失败后仍可等待原生成', async () => {
    let finish!: (value: unknown) => void;
    wire.request.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }))
      .mockRejectedValueOnce(new Error('取消请求失败'));
    const first = manual([30]);
    button(first(), '取消生成')!.props.onClick();
    expect(button(first(), '取消生成')?.props.disabled).toBe(true);
    expect(button(openTable([31])(), '生成 ID 表')?.props.disabled).toBe(true);
    await flush();
    const next = openTable([30]);
    expect(text(next())).toContain('取消请求失败');
    expect(button(next(), '取消生成')?.props.disabled).toBe(false);
    finish({ tableId: 'continued', total: 1, matches: [] });
    await flush();
    expect(table(next())?.props.source.tableId).toBe('continued');
    expect(text(next())).not.toContain('取消请求失败');
  });

  it.each([true, false])('SPEC-28 成功发布和取消确认交错时不再使用已被替换的旧表（先收到取消 %s）', async (cancelFirst) => {
    // 网关已成功发布时，随后发出的取消可能空操作。两条 IPC 回执的抵达顺序不能决定旧表是否有效。
    let publish!: (value: unknown) => void, confirm!: (value?: unknown) => void;
    wire.request.mockResolvedValueOnce({ tableId: 'obsolete', total: 1, matches: [] })
      .mockReturnValueOnce(new Promise((resolve) => { publish = resolve; }))
      .mockReturnValueOnce(new Promise((resolve) => { confirm = resolve; }));
    const render = manual([40]);
    await flush();
    button(render(), '生成 ID 表')!.props.onClick();
    button(render(), '取消生成')!.props.onClick();
    if (cancelFirst) { confirm(); await flush(); }
    publish({ tableId: 'cancelled', total: 1, matches: [] });
    await flush();
    if (!cancelFirst) { confirm(); await flush(); }
    expect(table(render())).toBeUndefined();
    expect(button(render(), '生成 ID 表')?.props.disabled).toBe(false);
  });

  it.each(['named', 'noCandidate', 'missedTrigger'] as const)('历史轮次 %s 仅在完成取名时提示人工核对', async (outcome) => {
    const summary: RoundSummary = {
      runId: 'tid-run', round: 1, kind: 'tid', outcome, startedAt: 1,
      frozen: { delay: 8, species: 0, strategy: 'fixed', scriptWaitFrames: 0 },
      candidateCount: 0, warnings: [], researchCount: 0,
    };
    wire.request.mockResolvedValue([summary]);
    const page = RecordsPage() as Element;
    const view = mount(() => (page.type as (props: Element['props']) => ReactNode)(page.props));
    view();
    await flush();
    const details = nodes(view()).find((node) => node.props.round === summary)!;
    const tree = mount(() => (details.type as (props: Element['props']) => ReactNode)(details.props))(false);
    expect(text(tree).includes('请于游戏内核对训练家卡片上的号码')).toBe(outcome === 'named');
  });

  // SPEC-36：号码不符后自动重开的一轮没有停机报告。程序已经读出号码，不能再说成取名脚本，也不请玩家去核对。
  it('自动重开的轮次写明实际号码，不提示人工核对', async () => {
    const summary: RoundSummary = {
      runId: 'tid-run', round: 1, kind: 'tid', outcome: 'named', startedAt: 1, endedAt: 2,
      frozen: { delay: 8, species: 0, strategy: 'fixed', scriptWaitFrames: 0 },
      candidateCount: 0, warnings: [], researchCount: 0,
    };
    const line = '号码与目标不符：游戏显示 481871，目标为 905180。';
    wire.request.mockImplementation(async (command: string) => command === 'records.timeline'
      ? [{ id: 't', at: 1, kind: 'result', text: line, data: {} }] : [summary]);
    const page = RecordsPage() as Element;
    const view = mount(() => (page.type as (props: Element['props']) => ReactNode)(page.props));
    view();
    await flush();
    const details = nodes(view()).find((node) => node.props.round === summary)!;
    const round = mount(() => (details.type as (props: Element['props']) => ReactNode)(details.props));
    round();
    await flush();
    const tree = round();
    expect(text(tree)).not.toContain('请于游戏内核对训练家卡片上的号码');
    expect(nodes(tree).some((node) => node.props.items?.[0]?.text === line)).toBe(true);
  });

  // Issue #108：珍钻与火叶混在一起时都能打开，一眼看得出属于哪个游戏，并能按游戏筛选。
  // 火叶没有候选快照，不去查候选；没有的判闪结论写明没有，不留空也不当成未闪。
  it('珍钻与火叶记录混在一起时按游戏区分、筛选并显示各自内容', async () => {
    const old: RoundSummary = { runId: '1', round: 1, kind: 'hunt', outcome: 'notShiny', startedAt: 1, endedAt: 2,
      frozen: { delay: 50, species: 481, strategy: 'fixed', scriptWaitFrames: 0 }, candidateCount: 1, warnings: [], researchCount: 0 };
    const fire: RoundSummary = { ...old, runId: '2', round: 3, kind: 'frlg', outcome: 'failed', startedAt: 5, endedAt: 6, candidateCount: 0,
      frozen: { delay: 0, species: 32, strategy: 'fixed', scriptWaitFrames: 0 },
      frlg: { game: 'lg_nx2', unverified: true, category: 'Grass', location: 'Safari Zone Center', targetSeed: 'B744', targetAdvances: 11985, retries: 4, retryReason: '第 3 轮作废，对方逃跑',
        detail: '视频已断开或换源', sound: 'unclear' } };
    const gift: RoundSummary = { ...fire, runId: '3', round: 4, outcome: 'notShiny', startedAt: 7, frlg: { game: 'fr_nx', category: 'Gift', targetSeed: '7422', targetAdvances: 9, retries: 0,
      detail: '普通个体，已重开下一轮', seed: '7421', advances: 12, resultFile: 'native-runs/7/result.json' } };
    const asked: string[] = [];
    wire.request.mockImplementation(async (command) => {
      asked.push(command);
      if (command === 'records.rounds') return [old, fire, gift];
      if (command === 'frlg.options') return { locationZh: { 'Safari Zone Center': '狩猎地带中央' } };
      return command === 'records.stopReport' ? null : [];
    });
    const page = RecordsPage() as Element;
    const view = mount(() => (page.type as (props: Element['props']) => ReactNode)(page.props));
    view();
    await flush();
    const rows = () => nodes(view()).filter((node) => node.type === 'button' && String(node.props.className).startsWith('rec-round')).map((node) => node.props['aria-label'] as string);
    expect(rows()).toHaveLength(3);
    expect(text(view())).toContain('叶绿');
    expect(text(view())).toContain('重开 4 次');
    // 只有带标记的一次运行标出，没有这一项的不能写成未验证。
    expect(text(view()).split('未经实机验证')).toHaveLength(2);
    const seg = nodes(view()).find((node) => node.props.label === '游戏筛选')!;
    seg.props.onChange('bdsp');
    expect(rows()).toHaveLength(1);
    seg.props.onChange('frlg');
    expect(rows().map((label) => label.split('，').slice(0, 2).join('，'))).toEqual(['第 4 轮，未出闪', '第 3 轮，异常停机']);
    asked.length = 0;
    const show = async (round: RoundSummary) => {
      const element = nodes(view()).find((node) => node.props.round !== undefined && typeof node.type === 'function' && node.props.transfer)!;
      const details = mount(() => (element.type as (props: Element['props']) => ReactNode)({ ...element.props, round, view: 'cands' }));
      details();
      await flush();
      const inner = nodes(details(false)).find((node) => node.props.frlg)!;
      const summary = mount(() => (inner.type as (props: Element['props']) => ReactNode)(inner.props));
      summary();
      await flush();
      return text(summary(false));
    };
    const failed = await show(fire);
    for (const part of ['叶绿英文版，Switch 2', '狩猎地带中央', 'B744', fmtInt(11985), '视频已断开或换源', '未能听清', '未进行', '4 次，最近一次：第 3 轮作废，对方逃跑', '未写入', '未经实机验证']) expect(failed).toContain(part);
    const ordinary = await show(gift);
    for (const part of ['火红英文版，Switch', '7421', '无结论', 'native-runs/7/result.json']) expect(ordinary).toContain(part);
    expect(ordinary).not.toContain('作废重开');
    expect(ordinary).not.toContain('未经实机验证');
    expect(asked).not.toContain('records.candidates');
    expect(asked).not.toContain('records.snapshots');
  });

  // 实机反馈回归：运行中或停机后点击轮次记录时，快照缺少嵌套 seed 对象（仅含顶层 seed0/seed1 或缺省）不得抛出渲染异常导致黑屏。
  it.each([
    { outcome: 'running' as const, shape: 'nested' as const, seed0: '0123456789ABCDEF', seed1: 'FEDCBA9876543210' },
    { outcome: 'running' as const, shape: 'flat' as const, seed0: '0123456789abcdef', seed1: 'fedcba9876543210' },
    { outcome: 'userStopped' as const, shape: 'flat' as const, seed0: '0123456789abcdef', seed1: 'fedcba9876543210' },
    { outcome: 'notShiny' as const, shape: 'empty' as const, seed0: undefined, seed1: undefined },
  ])('轮次记录在 $outcome / 快照形态 $shape 下安全渲染不崩溃', async ({ outcome, shape, seed0, seed1 }) => {
    const summary: RoundSummary = {
      runId: 'hunt-run', round: 1, kind: 'hunt', outcome, startedAt: 1,
      seed0, seed1, snapshotId: 'hunt-run:1:s1',
      frozen: { delay: 50, species: 481, strategy: 'fixed', scriptWaitFrames: 0 },
      candidateCount: 1, warnings: [], researchCount: 0,
    };
    const snapshot = shape === 'nested'
      ? { snapshotId: 'hunt-run:1:s1', runId: 'hunt-run', round: 1, searchId: 's1', seedEpoch: 1, kind: 'initial', seed: { seed0, seed1 }, createdAt: 2, status: 'locked', rawCount: 1, reachableCount: 1 }
      : shape === 'flat'
        ? { snapshotId: 'hunt-run:1:s1', runId: 'hunt-run', round: 1, seedEpoch: 1, kind: 'initial', seed0, seed1, createdAt: 2, status: 'locked', rawCount: 1, reachableCount: 1 }
        : { snapshotId: 'hunt-run:1:s1', runId: 'hunt-run', round: 1, seedEpoch: 1, kind: 'initial', createdAt: 2, status: 'empty', rawCount: 0, reachableCount: 0 };
    wire.request.mockImplementation(async (command) => {
      if (command === 'records.rounds') return [summary];
      if (command === 'records.snapshots') return [snapshot];
      if (command === 'records.reverseEvidence') return [];
      if (command === 'records.timeline') return [];
      if (command === 'records.stopReport') return null;
      if (command === 'records.candidates') return { total: 0, rows: [] };
      throw new Error(`未预期的请求 ${command}`);
    });
    const page = RecordsPage() as Element;
    const view = mount(() => (page.type as (props: Element['props']) => ReactNode)(page.props));
    view();
    await flush();
    const detailsEl = nodes(view()).find((node) => node.props.round === summary)!;
    // 概要写本轮的 Seed，候选写快照自己的 Seed，两处都不能因快照缺少嵌套对象而出错。
    for (const shown of ['sum', 'cands'] as const) {
      const details = mount(() => (detailsEl.type as (props: Element['props']) => ReactNode)({ ...detailsEl.props, view: shown }));
      details();
      await flush();
      const rendered = details(false);
      expect(nodes(rendered).some((node) => node.props['aria-label'] === '候选快照'), shown).toBe(shown === 'cands');
      const seedNodes = nodes(rendered).filter((node) => node.props.label === 'Seed0' || node.props.label === 'Seed1');
      expect(seedNodes.map((node) => node.props.v), shown).toEqual([seed0, seed1]);
    }
  });
});
