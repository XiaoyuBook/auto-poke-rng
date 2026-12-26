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
  return {
    ...actual,
    getState: () => wire.state ?? actual.getState(),
    api: () => ({ request: wire.request }),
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
  return (runEffects = true): ReactNode => {
    const tree = expand(draw(root, runEffects, component), '', runEffects);
    return tree.length === 1 ? tree[0] : createElement(Fragment, null, ...tree);
  };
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
    const n = seeded(seed), files = ['测种甲', '测种乙', '过帧甲', '过帧乙', '取名甲'].map((name, i) => file(`${name}.txt`, i < 2 ? 'seed' : i < 4 ? 'advance' : 'naming'));
    for (const none of [true, false]) {
      let value: string | null = null;
      const pick = vi.fn((path: string | null) => { value = path; });
      const render = mount(() => ScriptFiles({ load: { files, loading: false, error: '', reload() {} }, value, category: 'advance', label: '过帧脚本', none, onPick: pick }));
      const input = () => nodes(render()).find((node) => node.type === 'input')!.props;
      const options = () => nodes(render()).filter((node) => node.props.role === 'option');
      const names = (query: string) => ['过帧甲', '过帧乙', '测种甲', '测种乙', '取名甲'].filter((name) => name.includes(query)).map((name) => `${name}.txt` as string | null);
      let query = '', at = -1;
      for (let round = 0; round < 80; round += 1) {
        const op = n(6), list = [...(!query && none ? [null] : []), ...names(query)], ctx = `第 ${round} 步 操作 ${op}`;
        const key = (name: string, isComposing = false) => input().onKeyDown({ key: name, nativeEvent: { isComposing }, preventDefault() {}, stopPropagation() {} });
        pick.mockClear();
        if (op === 0) { query = ['', '甲', '过帧', '没有'][n(4)]; at = query ? 0 : -1; input().onChange({ target: { value: query } }); }
        if (op === 1) { key('ArrowDown'); at = Math.max(0, Math.min(list.length - 1, at + 1)); }
        if (op === 2) { key('ArrowUp'); at = Math.max(0, at - 1); }
        if (op === 3) { key('Escape'); if (query) { query = ''; at = -1; } }
        // 输入法选字时的回车不算数。
        if (op === 4) { key('Enter', true); expect(pick, ctx).not.toHaveBeenCalled(); }
        if (op === 5) {
          key('Enter');
          if (names(query).length) expect(pick.mock.calls, ctx).toEqual([[at in list ? list[at] : names(query)[0]]]);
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
  // 右侧那一行状态只有一句话的位置：操作失败最要紧，其次是进度，再次是条件是否改过。
  // 原反例：推算途中取消失败，那一行仍写着进度，玩家看不到原因；后一次取消后退回前一次的结果，也不提示条件已经改过。
  it.each([0, 13, 77, 20261227])('属性：操作失败不被进度盖住；展示哪一次的结果，就与哪一次的条件比较 seed=%i', async (seed) => {
    let x = seed;
    const n = (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
    type Job = { id: string; seed1: string; done: boolean; cancelled: boolean };
    const jobs: Job[] = [];
    let refuse = false;
    const put = (job: Job) => { wire.state = { ...wire.state, staticProgress: { ...wire.state.staticProgress, [job.id]: { type: 'static.progress', jobId: job.id, scanned: 50, range: 100, matched: 3, done: job.done, cancelled: job.cancelled } } }; };
    wire.state = { ...wire.state, saves: { ...DEFAULT_SAVES }, staticProgress: {} };
    wire.request.mockImplementation(async (command, payload) => {
      if (command === 'static.page') return { jobId: payload.jobId, total: 3, rows: [] };
      if (command === 'static.generate') { const job = { id: `${seed}-${jobs.length}`, seed1: payload.query.seed1, done: false, cancelled: false }; jobs.push(job); put(job); return { jobId: job.id }; }
      if (command === 'static.cancel') {
        if (refuse) throw new Error('网关没有响应');
        const job = jobs.find((item) => item.id === payload.jobId)!;
        if (!job.done) { job.done = job.cancelled = true; put(job); }
      }
    });
    const render = mount(StaticPage);
    const byId = (id: string) => nodes(render()).find((node) => node.props['data-testid'] === id)!;
    const status = () => byId('static-status');
    const type = (value: string) => byId('seed1').props.onChange({ target: { value } });
    const settle = async () => { for (let i = 0; i < 8; i += 1) { render(); await flush(); } };
    let seed1 = '1';
    byId('seed0').props.onChange({ target: { value: 'A' } });
    type(seed1);
    let failed = false;
    // 种子 0 重放原反例：生成并完成 A，改条件后生成 B，取消先失败一次，再取消成功。
    const script = [0, 1, 2, 0, 3, 4];
    for (let round = 0; round < (seed ? 90 : script.length); round += 1) {
      const op = seed ? n(5) : script[round], last = jobs.at(-1), ctx = `第 ${round} 步 操作 ${op}`;
      if (op === 0) { refuse = false; failed = false; await byId('generate').props.onClick(); }
      if (op === 1 && last && !last.done) { last.done = true; put(last); }
      if (op === 2) { seed1 = String(1 + n(3)); if (!seed) seed1 = '2'; type(seed1); }
      if (op >= 3 && last && !last.done) {
        refuse = op === 3;
        await button(status(), '取消')!.props.onClick();
        failed = refuse;
      }
      await settle();
      const now = jobs.at(-1);
      if (!now) continue;
      const shown = [...jobs].reverse().find((job) => job.done && !job.cancelled) ?? now;
      const want = !now.done ? failed ? '取消失败：网关没有响应' : '正在推算 50%，已得 3 只'
        : shown.seed1 !== seed1.padStart(16, '0') ? '条件已变更，请重新生成' : shown.cancelled ? '已取消，仅列出已得部分' : '候选已生成';
      expect(text(nodes(status()).find((node) => node.props.className === 't')), ctx).toBe(want);
      // 失败后推算仍在继续，须能再次取消。
      expect(!!button(status(), '取消'), ctx).toBe(!now.done);
    }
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
