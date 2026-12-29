import { act, createElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { Backend, FrlgOptions, FrlgPlan, FrlgPlanRequest, FrlgRunOptions, FrlgRunRequest, FrlgSettings } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { frlgRunning, connectBackend, getState, handleVirtualPadShortcut, saveFrlgSound, setState } from '../store';
import { VirtualPad } from '../ui/Shell';
import { Modal, Popover } from '../ui/common';
import { FrlgPage, restoredOptions, restoredRequest, runBlocker, serialSaver, submittedRequest, withDirectMode, withGame } from './Frlg';

const request: FrlgPlanRequest = {
  game: 'fr_nx', tid: 1, sid: 2, method: 'All Wild Methods', category: 'Grass', location: 'Cerulean Cave 1F', pokemon: 'Golbat',
  maxAdvances: 100000, minAdvances: 3000, ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31],
  shiny: 'Star/Square', nature: 'Any', gender: 'Any', ability: 'Any', hiddenType: 'Any', seedMode: null,
};
/** 移除 2.0 脚本入口之前的版本写在设置里的运行选项，后端原样保留在文件里，不能再提交。 */
const LEGACY_OPTIONS = {
  paralysis: true, falseSwipe: true, itemRngMode: true, partyEmptySlots: 3, frameParityScheme: 0, stopOnNonTargetShiny: false, continueCaptureAfterShiny: true,
  seedCalibrationScheme: 1, seedStartupScheme: 1, homeBufferAdaptiveThreshold: true, updatePrecalibration: true,
  reverseExpansion: { layers: 1, seedTolerances: [1, 2, 3], frameHalfWidths: [4, 5, 6] }, nxModel: 2, japaneseStarter: true, future: { x: 1 },
};
const LEGACY_SETTINGS = { packageDir: 'D:\\pkg', entry: 'timeline', supervision: true, images: { labels: 1 }, future: 'v2' };
const OPTION_KEYS = ['debugLogOutput', 'mysteryGiftEnabled', 'recordShinyVideo', 'soundDevice'];
const RUN_KEYS = ['continuousCalibration', 'options', 'planId', 'request', 'verifyCalibration'];

const fullOptions: FrlgOptions = {
  games: ['fr_nx'], methods: ['Static 1'], natures: ['Hardy'], shinyFilters: ['Any', 'Star', 'Square', 'Star/Square'],
  shininess: ['Star', 'Square'], abilities: [[], ['Pressure']], abilityZh: {},
  genders: ['-'], hiddenTypes: ['Dragon'], statics: { fr: { Legend: ['Mewtwo'] }, lg: {} }, wild: { fr: [], lg: [] },
  species: ['', 'Bulbasaur'], speciesZh: {}, locationZh: {},
};

it('英文 → 日文 → 英文：切到日版时清掉隐藏的非零 Seed 模式', () => {
  const jp = withGame({ ...request, seedMode: 5 }, 'fr_jpn_nx');
  expect(jp.seedMode).toBeNull();
  expect(withGame({ ...request, seedMode: 0 }, 'lg_jpn_nx2').seedMode).toBe(0);
  expect(withGame(jp, 'fr_nx').seedMode).toBeNull();
});

describe('火红叶绿表单与启动（FR-41）', () => {
  const dunsparce = { ...request, location: 'Dark Cave', pokemon: 'Dunsparce', dunsparceThreeSegment: true };

  it('打开指定 Seed 时清掉隐藏的三节形态筛选，帧数从显示的 0 开始而不是 null；关闭时保留已填的值', () => {
    const on = withDirectMode(dunsparce, true);
    expect(on).toMatchObject({ directMode: true, dunsparceThreeSegment: false, directAdvances: 0 });
    expect(withDirectMode({ ...dunsparce, directAdvances: 4321 }, true).directAdvances).toBe(4321);
    const off = withDirectMode({ ...on, directSeed: 'ABCD', directAdvances: 5000 }, false);
    expect(off).toMatchObject({ directMode: false, directSeed: 'ABCD', directAdvances: 5000 });
  });

  it('读回已保存的请求：直连模式下不留隐藏字段，非野生土龙弟弟不带三节形态，旧筛选项回到不限', () => {
    const filters = ['Any', 'Star', 'Square', 'Star/Square'];
    expect(restoredRequest({ ...dunsparce, directMode: true, directAdvances: null }, filters))
      .toMatchObject({ directMode: true, dunsparceThreeSegment: false, directAdvances: 0 });
    expect(restoredRequest({ ...dunsparce, method: 'Static 1' }, filters).dunsparceThreeSegment).toBe(false);
    expect(restoredRequest(dunsparce, filters).dunsparceThreeSegment).toBe(true);
    expect(restoredRequest({ shiny: 'None' }, filters).shiny).toBe('Any');
  });

  it('性质：任何开关序列之后，直连模式下三节形态为假且帧数不是 null', () => {
    let seed = 7;
    const next = () => { seed = (seed * 1103515245 + 12345) % 2 ** 31; return seed; };
    for (let run = 0; run < 200; run += 1) {
      let current: FrlgPlanRequest = { ...dunsparce, directAdvances: next() % 2 ? null : next() % 10000 };
      for (let step = 0; step < 8; step += 1) {
        current = next() % 3 === 0 ? { ...current, dunsparceThreeSegment: !current.directMode } : withDirectMode(current, next() % 2 === 0);
        if (current.directMode) {
          expect(current.dunsparceThreeSegment).toBe(false);
          expect(current.directAdvances).not.toBeNull();
        }
      }
    }
  });

  const plan = { planId: 1, runSupport: { canRun: true, reason: null }, route_support: { level: 'full', summary: '', can_start: true } } as unknown as FrlgPlan;
  const ready = { plan, devicesReady: true, running: false };

  it('资格检查还没返回当前组合或当前序号时不能启动；返回通过后才放行，旧组合与旧序号的结论不算数', () => {
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 2, eligibility: null })).toBe('正在检查能否自动运行…');
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 2, eligibility: { seq: 1, key: 'k1', reason: null } })).toBe('正在检查能否自动运行…');
    // 同 key 不同 seq（A→B→A 切回后新请求尚未返回）也必须继续阻塞（FR-68）。
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 3, eligibility: { seq: 1, key: 'k2', reason: null } })).toBe('正在检查能否自动运行…');
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 3, eligibility: { seq: 3, key: 'k2', reason: null } })).toBe('');
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 3, eligibility: { seq: 3, key: 'k2', reason: '目标帧低于 100' } })).toBe('目标帧低于 100');
    expect(runBlocker({ ...ready, plan: null, eligibilityKey: '', eligibilitySeq: 0, eligibility: null })).toBe('请先搜索方案');
  });

  it('性质：保存按调用顺序逐个发出，前一次没返回不发下一次，失败不打断后面的保存', async () => {
    for (let trial = 0; trial < 20; trial += 1) {
      const sent: number[] = [];
      const settle: Array<(ok: boolean) => void> = [];
      let inFlight = 0;
      const errors: unknown[] = [];
      const save = serialSaver((patch: FrlgSettings) => {
        inFlight += 1;
        expect(inFlight).toBe(1);
        sent.push(patch.request!.tid!);
        return new Promise((resolve, reject) => settle.push((ok) => { inFlight -= 1; if (ok) resolve(null); else reject(new Error('x')); }));
      }, (error) => errors.push(error));
      const count = 2 + (trial % 5);
      const done = Array.from({ length: count }, (_, i) => save({ request: { ...request, tid: i } }));
      for (let i = 0; i < count; i += 1) {
        await Promise.resolve(); await Promise.resolve();
        expect(sent).toEqual(Array.from({ length: i + 1 }, (_, j) => j));
        settle[i]((trial + i) % 3 !== 0);
        await done[i];
      }
      expect(errors.length).toBe(Array.from({ length: count }, (_, i) => (trial + i) % 3 === 0).filter(Boolean).length);
    }
  });

  it('FR-51 / FR-60：旧设置里的脚本选项与未知字段在恢复表单时就剥离，已知字段不丢', () => {
    const filters = ['Any', 'Star', 'Square', 'Star/Square'];
    const formRequest = restoredRequest({ ...request, initialSeedResultCount: 3, maxIvCombinations: 1000, future: 'v2' } as unknown as FrlgPlanRequest, filters);
    for (const obj of [formRequest, submittedRequest(formRequest)]) {
      expect(obj).not.toHaveProperty('future');
      expect(obj).toMatchObject({ initialSeedResultCount: 3, maxIvCombinations: 1000 });
    }
    expect(restoredOptions(LEGACY_OPTIONS as unknown as FrlgRunOptions)).toEqual({ debugLogOutput: 1, mysteryGiftEnabled: false, recordShinyVideo: false, soundDevice: '' });
    const kept = { debugLogOutput: 0, mysteryGiftEnabled: true, recordShinyVideo: true, soundDevice: '{mic}' };
    expect(restoredOptions({ ...LEGACY_OPTIONS, ...kept } as unknown as FrlgRunOptions)).toEqual(kept);
  });

  it('FR-54：关闭指定模式时在界面草稿里保留直连输入，提交时隔离隐藏的空值、无效值或有效值', () => {
    for (const draft of [
      { directSeed: null, directAdvances: null },
      { directSeed: '', directAdvances: 0 },
      { directSeed: 'ZZ', directAdvances: -1 },
      { directSeed: 'ABCD', directAdvances: 5000 },
    ]) {
      const enabled = withDirectMode({ ...request, ...draft }, true);
      const disabled = withDirectMode(enabled, false);
      // 开关往返：界面草稿保留原值，关闭后提交给搜索、资格、运行与保存的对象不含隐藏直连字段。
      expect(withDirectMode(disabled, true).directSeed).toBe(draft.directSeed);
      const sent = submittedRequest(disabled);
      expect(sent.directMode).toBe(false);
      expect(sent).not.toHaveProperty('directSeed');
      expect(sent).not.toHaveProperty('directAdvances');
      // 重新开启后仍完整提交，由统一校验判定合法性。
      expect(submittedRequest(enabled)).toMatchObject({
        directMode: true,
        directSeed: draft.directSeed,
        directAdvances: draft.directAdvances ?? 0,
      });
    }
  });

  it('FR-57：准备中卸载再挂载（加载中、读取失败、已加载）都保留可点击的停止按钮并发送 scripts.stop', async () => {
    const initial = getState();
    const scenarios = [
      { name: '加载中', mode: 'pending' as const },
      { name: '读取失败', mode: 'error' as const },
      { name: '已加载', mode: 'loaded' as const },
    ];
    for (const scenario of scenarios) {
      const { root, nodes, dispatch } = mountSurface();
      const stopped: string[] = [];
      const request = vi.fn((command: string) => {
        if (command === 'scripts.stop') {
          stopped.push(command);
          return Promise.resolve(null);
        }
        if (command === 'frlg.settings') return Promise.resolve({});
        if (command === 'frlg.options') {
          if (scenario.mode === 'pending') return new Promise(() => {});
          if (scenario.mode === 'error') return Promise.reject(new Error('选项读取失败'));
          return Promise.resolve(fullOptions);
        }
        if (command === 'frlg.targets') return Promise.resolve([]);
        return Promise.resolve({});
      });
      const disconnect = connectBackend({ request, subscribe: () => () => {} } as unknown as Backend);
      try {
        setState(() => ({
          connected: true,
          frlgStarting: true,
          activity: { busy: true, mode: 'normal', blockers: [{ id: 'interactive', kind: 'script', label: '火红叶绿准备中', stage: 'preparing', cancellable: true }] },
        }));
        await act(async () => root.render(createElement(FrlgPage)));
        // 模拟切到脚本页（卸载）再切回一键乱数页（重新挂载）。
        await act(async () => root.render(null));
        nodes.length = 0;
        await act(async () => root.render(createElement(FrlgPage)));
        const attached = (node: HTMLElement) => {
          let cur: ParentNode | null | undefined = node;
          while (cur && cur.parentNode) cur = cur.parentNode;
          return cur?.parentNode !== null;
        };
        const mounted = () => nodes.filter((node) => node.getAttribute('data-testid') === 'frlg-stop' && attached(node));
        const stopBtn = mounted().at(-1);
        expect(stopBtn, scenario.name).toBeTruthy();
        await act(async () => { dispatch(stopBtn!, 'click'); });
        expect(stopped, scenario.name).toEqual(['scripts.stop']);
        // 准备期结束后停止按钮消失。
        await act(async () => setState(() => ({
          frlgStarting: false,
          activity: { busy: false, mode: 'normal', blockers: [] },
        })));
        expect(mounted(), scenario.name).toHaveLength(0);
      } finally {
        await act(async () => root.render(null));
        disconnect();
        setState(() => initial);
      }
    }
  });

  // 只有火叶流程占用整页；脚本页启动的普通脚本运行时，配置必须仍可查看，两种情况都能停止。
  it('性质：运行页只在火叶流程运行时替换配置，任何运行状态都保留停止入口', async () => {
    const initial = getState();
    const { root, nodes } = mountSurface();
    const request = vi.fn((command: string) => Promise.resolve(command === 'frlg.options' ? fullOptions : command === 'frlg.targets' ? [] : {}));
    const disconnect = connectBackend({ request, subscribe: () => () => {} } as unknown as Backend);
    const attached = (node: HTMLElement) => {
      let cur: ParentNode | null | undefined = node;
      while (cur && cur.parentNode) cur = cur.parentNode;
      return cur?.parentNode !== null;
    };
    const shown = (id: string) => nodes.some((node) => node.getAttribute('data-testid') === id && attached(node));
    try {
      setState(() => ({ connected: true }));
      for (const status of ['idle', 'running', 'pausing', 'paused', 'stopping', 'error'] as const) {
        for (const canPause of [true, false, undefined]) {
          await act(async () => root.render(null));
          nodes.length = 0;
          setState(() => ({ script: { status, canPause, recording: 'off' } }));
          await act(async () => root.render(createElement(FrlgPage)));
          const active = status !== 'idle' && status !== 'error';
          const flow = active && canPause === false;
          expect({ status, canPause, flow: frlgRunning(getState()), config: shown('frlg-actionbar'), stop: shown('frlg-stop') })
            .toEqual({ status, canPause, flow, config: !flow, stop: active });
        }
      }
    } finally {
      await act(async () => root.render(null));
      disconnect();
      setState(() => initial);
    }
  });

  const samplePlan = {
    planId: 7, initial_seed: { seed: '7422', advances: 25296, total_time: '00:10' }, seedMode: 0, target: null, warnings: [],
    route_support: { level: 'full', summary: '支持自动运行', can_start: true }, runSupport: { canRun: true, reason: null },
  } as unknown as FrlgPlan;
  type Verdict = { canRun: boolean; reason: string | null };

  /** 真实页面加一个逐次扣住资格回执的后端。 */
  async function openPage(settings: unknown = {}) {
    const initial = getState(), { root, nodes, dispatch } = mountSurface();
    const checks: { payload: FrlgRunRequest; settle: (verdict: Verdict) => void }[] = [];
    const backend = vi.fn((command: string, payload?: unknown): Promise<unknown> => {
      switch (command) {
        case 'frlg.options': return Promise.resolve(fullOptions);
        case 'frlg.settings': return Promise.resolve(settings);
        case 'frlg.plan': return Promise.resolve(samplePlan);
        case 'frlg.exportDiagnostics': return Promise.resolve({ file: 'frlg-failure-1.json' });
        case 'frlg.exportScript': return Promise.resolve({ path: '火叶复现-1-第2轮.ecs', run: '1', round: 2 });
        case 'frlg.eligibility': return new Promise((settle) => checks.push({ payload: payload as FrlgRunRequest, settle }));
        case 'frlg.run': return Promise.resolve({ project: 'D:\\out' });
        case 'frlg.targets': case 'frlg.runs': return Promise.resolve([]);
        default: return Promise.resolve({});
      }
    });
    let emit!: Parameters<Backend['subscribe']>[0];
    const disconnect = connectBackend({ request: backend, subscribe: (fn: typeof emit) => { emit = fn; return () => {}; } } as unknown as Backend);
    const attached = (node: HTMLElement) => {
      let cur: ParentNode | null | undefined = node;
      while (cur && cur.parentNode) cur = cur.parentNode;
      return cur?.parentNode !== null;
    };
    const last = (ok: (n: HTMLElement) => boolean) => nodes.filter((n) => ok(n) && attached(n)).at(-1);
    const click = (node: HTMLElement | undefined) => act(async () => { dispatch(node!, 'click'); });
    const mount = () => act(async () => root.render(createElement(FrlgPage))), unmount = () => act(async () => root.render(null));
    setState(() => ({
      connected: true,
      devices: { ...initial.devices, video: { ...initial.devices.video, status: 'connected' }, easycon: { ...initial.devices.easycon, status: 'connected' } },
    }));
    await mount();
    const find = (id: string) => last((n) => n.getAttribute('data-testid') === id);
    return {
      backend, checks, find, mount, unmount, initial,
      emit: (...events: Parameters<typeof emit>[0][]) => act(async () => events.forEach((event) => emit(event))),
      click: (id: string) => click(find(id)),
      press: (text: string) => click(last((n) => n.tagName === 'BUTTON' && n.textContent?.trim() === text)),
      /** 拨一下开关，`id` 是整行的标记。假节点的 `type` 只有属性、没有字段，React 要靠字段认出是勾选框 */
      toggle: (id: string) => {
        const input = last((n) => n.tagName === 'INPUT' && (n.parentNode as HTMLElement | null) === find(id)) as HTMLInputElement;
        return act(async () => { Object.assign(input, { type: 'checkbox', checked: !input.checked }); dispatch(input, 'click'); });
      },
      /** 点「运行方式」那句话，让它上台 */
      openRun: () => click(last((n) => n.getAttribute('data-say') === 'run')),
      settle: (at: number, verdict: Verdict = { canRun: true, reason: null }) => act(async () => checks.at(at)!.settle(verdict)),
      locked: () => { const el = find('frlg-run')!; return el.getAttribute('disabled') !== null || !!(el as HTMLButtonElement).disabled; },
      sent: (command: string) => backend.mock.calls.filter(([name]) => name === command).map(([, payload]) => payload),
      async close() { await unmount(); disconnect(); setState(() => initial); },
    };
  }
  const MODES = { 单轮: { verifyCalibration: false, continuousCalibration: false }, 复测一次: { verifyCalibration: true, continuousCalibration: false }, 连续: { verifyCalibration: false, continuousCalibration: true } };
  type Mode = keyof typeof MODES;

  it('FR-68：快速来回切换校准方式（A→B→A）时作废旧资格，只认最新一次检查的回执', async () => {
    const page = await openPage();
    try {
      await page.click('frlg-plan');
      expect(page.checks).toHaveLength(1);
      await page.settle(0);
      expect(page.locked()).toBe(false);
      await page.openRun();
      await page.press('连续');
      await page.press('单轮');
      expect(page.checks.map((c) => c.payload.continuousCalibration)).toEqual([false, true, false]);
      // 切回来的组合和第一次一样，第一次的通过也不算数。
      expect(page.locked()).toBe(true);
      await page.click('frlg-run');
      expect(page.sent('frlg.run')).toHaveLength(0);
      await page.settle(1);
      expect(page.locked()).toBe(true);
      await page.settle(2, { canRun: false, reason: '目标帧低于 100' });
      expect(page.locked()).toBe(true);

      // 性质：校准方式、神秘礼物任意切换，回执任意乱序，只有最新一次检查通过时才能开始。
      let state = 0x13579bdf;
      const next = (n: number) => { state ^= state << 13; state ^= state >>> 17; state ^= state << 5; return (state >>> 0) % n; };
      let mode: Mode = '单轮', gift = false, ok = false;
      const open = new Set<number>(), seen = { stalePass: 0, staleFail: 0, sameKey: 0, pass: 0, fail: 0 };
      for (let step = 0; step < 80; step++) {
        const pending = [...open];
        if (!pending.length || next(3) === 0) {
          if (next(4) === 0) { gift = !gift; await page.toggle('frlg-gift'); }
          else { mode = (Object.keys(MODES) as Mode[]).filter((m) => m !== mode)[next(2)]; await page.press(mode); }
          open.add(page.checks.length - 1);
          ok = false;
          expect(page.checks.at(-1)!.payload, `step ${step}`).toMatchObject({ ...MODES[mode], options: { mysteryGiftEnabled: gift } });
        } else {
          const at = pending[next(pending.length)], canRun = next(2) === 0, latest = page.checks.length - 1;
          open.delete(at);
          await page.settle(at, { canRun, reason: canRun ? null : `fail-${at}` });
          if (at === latest) { ok = canRun; seen[canRun ? 'pass' : 'fail']++; }
          else {
            seen[canRun ? 'stalePass' : 'staleFail']++;
            if (JSON.stringify(page.checks[at].payload) === JSON.stringify(page.checks[latest].payload)) seen.sameKey++;
          }
        }
        expect(page.locked(), `step ${step}`).toBe(!ok);
      }
      for (const [kind, count] of Object.entries(seen)) expect(count, kind).toBeGreaterThan(0);
    } finally { await page.close(); }
  });

  it('性质：不论旧设置里留着什么，资格检查、启动和保存都只含后端认识的字段；检查和启动提交的是同一份', async () => {
    let state = 0x2468ace1;
    const flip = () => { state ^= state << 13; state ^= state >>> 17; state ^= state << 5; return (state & 4) === 0; };
    const some = (all: object) => Object.fromEntries(Object.entries(all).filter(flip));
    for (let n = 0; n < 24; n++) {
      // 第一份带齐全部旧字段，其余随机取一部分。
      const pick = n ? some : (all: object) => all;
      const known = pick({ debugLogOutput: 0, mysteryGiftEnabled: true, recordShinyVideo: true, soundDevice: '{mic}' });
      const page = await openPage({ ...pick(LEGACY_SETTINGS), options: { ...pick(LEGACY_OPTIONS), ...known }, request: { ...request, ...pick({ future: 'v2' }) } });
      try {
        await page.click('frlg-plan');
        await page.settle(0);
        await page.click('frlg-run');
        const [run] = page.sent('frlg.run') as FrlgRunRequest[], [saved] = page.sent('frlg.saveSettings') as { settings: FrlgSettings }[];
        expect(page.checks[0].payload, `n=${n}`).toEqual(run);
        expect(Object.keys(run).sort(), `n=${n}`).toEqual(RUN_KEYS);
        expect(Object.keys(run.options!).sort(), `n=${n}`).toEqual(OPTION_KEYS);
        expect(run.options, `n=${n}`).toMatchObject(known);
        expect(run.request, `n=${n}`).not.toHaveProperty('future');
        // #36：声音来源由视频源弹窗单独保存，启动时不重复写，免得盖掉启动期间的改选。
        const { soundDevice: _, ...kept } = run.options!;
        expect(saved.settings, `n=${n}`).toEqual({ request: run.request, options: kept });
      } finally { await page.close(); }
    }
  });

  it('没有选声音来源时写明只用画面判闪，选了的设备随检查一起提交', async () => {
    for (const soundDevice of [undefined, ' ', '{mic}']) {
      const page = await openPage({ request, ...(soundDevice === undefined ? {} : { options: { soundDevice } }) });
      try {
        await page.click('frlg-plan');
        await page.openRun();
        expect(page.find('frlg-sound')?.textContent).toBe(soundDevice?.trim() ? '同时用画面和声音判闪。' : '没有选声音来源，只用画面判闪。');
        expect(page.checks.at(-1)!.payload.options?.soundDevice).toBe(soundDevice ?? '');
      } finally { await page.close(); }
    }
  });

  it('页面开着时在弹窗里改选声音来源，之后的检查和启动都用新的', async () => {
    const page = await openPage({ request, options: { soundDevice: '{old}' } });
    try {
      await page.click('frlg-plan');
      expect(page.checks.at(-1)!.payload.options?.soundDevice).toBe('{old}');
      await act(async () => saveFrlgSound('{new}'));
      expect(page.checks.at(-1)!.payload.options?.soundDevice).toBe('{new}');
      expect(page.locked()).toBe(true);
      await page.settle(-1);
      await page.click('frlg-run');
      expect(page.sent('frlg.run')).toMatchObject([{ options: { soundDevice: '{new}' } }]);
    } finally { await page.close(); }
  });

  it('FR-75：三种校准方式各跑一次，提交与所选一致，只在受理后保存；离开再回来方案和所选方式还在，资格重新检查', async () => {
    const page = await openPage();
    try {
      await page.click('frlg-plan');
      await page.settle(0);
      await page.openRun();
      for (const [n, label] of (['连续', '复测一次', '单轮'] as const).entries()) {
        await page.press(label);
        expect(page.locked()).toBe(true);
        await page.settle(-1);
        expect(page.sent('frlg.saveSettings')).toHaveLength(n);
        await page.click('frlg-run');
        await page.emit({ type: 'script.state', state: { status: 'running', canPause: false, recording: 'off' } });
        expect(page.find('frlg-run-rows')).toBeUndefined();
        expect(page.find('frlg-stop')).toBeDefined();
        await page.emit({ type: 'script.state', state: { status: 'idle', recording: 'off' } });
        await page.click('frlg-close');
        expect(page.sent('frlg.run').at(-1)).toMatchObject({ planId: 7, ...MODES[label] });
        expect(page.sent('frlg.saveSettings')).toHaveLength(n + 1);

        const count = page.checks.length;
        await page.unmount();
        await page.mount();
        expect(page.checks).toHaveLength(count + 1);
        expect(page.checks.at(-1)!.payload).toMatchObject({ planId: 7, ...MODES[label] });
        expect(page.locked()).toBe(true);
        await page.settle(-1);
        expect(page.locked()).toBe(false);
        await page.openRun();
      }
      await page.press('导出最近一次失败诊断');
      expect(page.backend.mock.calls.slice(-2).map(([name]) => name)).toEqual(['frlg.exportDiagnostics', 'logs.openFolder']);
      // SPEC-FRLG：缺省导出最近一轮，提示写明脚本页里的文件名。
      await page.press('导出最近一轮复现脚本');
      expect(page.backend.mock.calls.at(-1)).toEqual(['frlg.exportScript', {}]);
      expect(getState().toasts.at(-1)?.text).toContain('「火叶复现-1-第2轮.ecs」');
    } finally { await page.close(); }
  });

  it('FR-75：启动后离开页面才失败，原因改用全局提示，不保存；换了连接就作废方案，保留编辑内容', async () => {
    const page = await openPage();
    try {
      await page.click('frlg-plan');
      await page.settle(0);
      let fail!: (error: Error) => void;
      page.backend.mockImplementationOnce(() => new Promise((_, reject) => { fail = reject; }));
      await page.click('frlg-run');
      expect(getState().frlgStarting).toBe(true);
      await page.unmount();
      await act(async () => fail(new Error('启动前校验失败')));
      expect(getState().frlgStarting).toBe(false);
      expect(getState().toasts.at(-1)?.text).toContain('启动前校验失败');
      expect(page.sent('frlg.saveSettings')).toHaveLength(0);

      await page.mount();
      const before = getState().frlgDraft!;
      expect(before.plan?.planId).toBe(7);
      // 同步重置和 hello 同批抵达也须作废方案。
      await page.emit({ type: 'sync.reset' }, { type: 'hello', version: '1', sample: false });
      expect(getState().frlgDraft).toEqual({ ...before, plan: null });
      await page.openRun();
      await page.press('复测一次');
      expect(getState().frlgDraft).toMatchObject({ calibration: 'verify', plan: null });
      // 没有方案时下一步是搜索，没有「开始」可点。
      expect(page.find('frlg-run')).toBeUndefined();
      expect(page.find('frlg-plan')).toBeDefined();
    } finally { await page.close(); }
  });

  it('存档开启神秘礼物时不能开始，写明原因', async () => {
    const page = await openPage();
    try {
      await page.click('frlg-plan');
      await page.settle(0);
      await page.openRun();
      await page.toggle('frlg-gift');
      expect(page.checks.at(-1)!.payload.options).toMatchObject({ mysteryGiftEnabled: true });
      await page.settle(-1, { canRun: false, reason: '后端给出的原因' });
      expect(page.locked()).toBe(true);
      expect(page.find('frlg-run')!.getAttribute('title')).toBe('后端给出的原因');
    } finally { await page.close(); }
  });
});

describe('火红叶绿主窗 Esc 与页面停止（FR-74 / FR-87）', () => {

  function phaseState(initial: ReturnType<typeof getState>, phase: 'preparing' | 'running') {
    if (phase === 'preparing') {
      return {
        connected: true,
        ui: { ...initial.ui, pad: false, game: 'frlg' as const },
        frlgStarting: true,
        script: { ...initial.script, status: 'idle' as const, canPause: false },
        activity: { busy: true, mode: 'normal' as const, blockers: [{ id: 'interactive', kind: 'script' as const, label: '火红叶绿准备中', stage: 'preparing' as const, cancellable: true }] },
      };
    }
    return {
      connected: true,
      ui: { ...initial.ui, pad: false, game: 'frlg' as const },
      frlgStarting: false,
      script: { ...initial.script, status: 'running' as const, canPause: false },
      activity: { busy: true, mode: 'normal' as const, blockers: [{ id: 'interactive', kind: 'script' as const, label: '火红叶绿运行中', stage: 'running' as const, cancellable: true }] },
    };
  }

  it('浮窗关闭时，火叶准备期与运行期在主窗口按 Esc 均不发送停止命令', async () => {
    const initial = getState();
    for (const phase of ['preparing', 'running'] as const) {
      const { root } = mountSurface();
      const req = vi.fn((command: string) => {
        if (command === 'frlg.settings') return Promise.resolve({});
        if (command === 'frlg.options') return Promise.resolve(fullOptions);
        if (command === 'frlg.targets') return Promise.resolve([]);
        return Promise.resolve({});
      });
      const disconnect = connectBackend({ request: req, subscribe: () => () => {} } as unknown as Backend);
      try {
        setState(() => phaseState(initial, phase));
        await act(async () => root.render(createElement(FrlgPage)));
        req.mockClear();
        for (const repeat of [false, true]) {
          const event = Object.assign(new Event('keydown', { cancelable: true }), {
            key: 'Escape', repeat, ctrlKey: false, altKey: false, metaKey: false, shiftKey: false, isComposing: false,
          }) as unknown as KeyboardEvent;
          expect(handleVirtualPadShortcut(event), `${phase}/${repeat}`).toBe(false);
          await act(async () => { document.dispatchEvent(event as unknown as Event); });
        }
        const stopCalls = req.mock.calls.filter(([cmd]) => cmd === 'frlg.stop' || cmd === 'scripts.stop');
        expect(stopCalls, phase).toEqual([]);
      } finally {
        await act(async () => root.render(null));
        disconnect();
        setState(() => initial);
      }
    }
  });

  it.each([
    ['modal', 'Modal'],
    ['popover', 'Popover'],
  ] as const)('SPEC-LOCK：运行期间浮窗与真实 %s 同时开着，首按 Esc 只关浮窗，连发与输入法组合不穿透，松开再按才关 %s', async (overlay, _name) => {
    const initial = getState();
    const { root } = mountSurface();
    // 运行灯用窗口计时器，测试画布没有提供。
    Object.assign(window, { setInterval, clearInterval });
    // 浏览器先执行文档的捕获监听再到冒泡，Node 的 EventTarget 只按注册次序；同一次按键共用同一个 Event 实例以真实透传 defaultPrevented。
    const capture = new EventTarget();
    const [add, remove] = [document.addEventListener.bind(document), document.removeEventListener.bind(document)];
    document.addEventListener = ((type: string, fn: EventListener, phase?: boolean) => (
      phase === true ? capture.addEventListener(type, fn) : add(type, fn))) as typeof document.addEventListener;
    document.removeEventListener = ((type: string, fn: EventListener, phase?: boolean) => (
      phase === true ? capture.removeEventListener(type, fn) : remove(type, fn))) as typeof document.removeEventListener;
    const req = vi.fn((_command: string) => Promise.resolve({}));
    const onClose = vi.fn();
    const disconnect = connectBackend({ request: req, subscribe: () => () => {} } as unknown as Backend);
    try {
      const running = phaseState(initial, 'running');
      // 同时写入真实 store 状态 ui.modal / ui.popover，守住 handleVirtualPadShortcut 占用分支必须先于弹窗/浮层判定（#115 ①）。
      setState(() => ({
        ...running,
        ui: {
          ...running.ui,
          pad: true,
          ...(overlay === 'modal' ? { modal: 'log' as const } : { popover: 'easycon' as const }),
        },
        devices: { ...initial.devices, easycon: { status: 'connected' as const, busyBy: 'editor' as const } },
      }));
      const layer = overlay === 'modal'
        ? createElement(Modal, { title: '说明弹窗', onClose, children: '内容' })
        : createElement(Popover, { open: true, onClose, children: '浮层内容' });
      await act(async () => root.render(createElement('div', null, layer, createElement(VirtualPad))));
      req.mockClear();
      let reached = false;
      capture.addEventListener('keydown', () => { reached = true; });
      const pressEscape = (opts: { repeat?: boolean; isComposing?: boolean } = {}) => act(async () => {
        reached = false;
        const event = Object.assign(new Event('keydown', { cancelable: true }), {
          key: 'Escape',
          repeat: opts.repeat ?? false,
          ctrlKey: false,
          altKey: false,
          metaKey: false,
          shiftKey: false,
          isComposing: opts.isComposing ?? false,
        });
        capture.dispatchEvent(event);
        if (reached) document.dispatchEvent(event);
      });

      // 首按 Esc：捕获阶段先关只看浮窗并阻止冒泡，Modal / Popover 均保持打开。
      await pressEscape();
      expect(getState().ui.pad, overlay).toBe(false);
      expect(onClose, `${overlay}:first`).not.toHaveBeenCalled();

      // 长按自动连发与输入法组合期间的 Esc 均不得穿透收起 Modal / Popover（#115 ③）。
      for (let i = 0; i < 3; i += 1) await pressEscape({ repeat: true });
      await pressEscape({ isComposing: true });
      expect(onClose, `${overlay}:repeat-or-composing`).not.toHaveBeenCalled();

      // 松开后再次按下 Esc 才关闭 Modal / Popover 恰一次。
      await pressEscape();
      expect(onClose, `${overlay}:second`).toHaveBeenCalledTimes(1);

      // 流程始终保持运行，不发任何停止命令，仅发送一次关浮窗请求。
      expect(frlgRunning(getState()), overlay).toBe(true);
      expect(req.mock.calls.map(([command]) => command), overlay).toEqual(['controller.closeGamepad']);
    } finally {
      await act(async () => root.render(null));
      document.addEventListener = add;
      document.removeEventListener = remove;
      disconnect();
      setState(() => initial);
    }
  });

  it('准备期与运行期打开弹窗时按 Esc 仅关闭弹窗，不发送停止命令', async () => {
    const initial = getState();
    for (const phase of ['preparing', 'running'] as const) {
      const { root } = mountSurface();
      const req = vi.fn((command: string) => {
        if (command === 'frlg.settings') return Promise.resolve({});
        if (command === 'frlg.options') return Promise.resolve(fullOptions);
        if (command === 'frlg.targets') return Promise.resolve([]);
        return Promise.resolve({});
      });
      const onClose = vi.fn();
      const disconnect = connectBackend({ request: req, subscribe: () => () => {} } as unknown as Backend);
      try {
        setState(() => phaseState(initial, phase));
        await act(async () => root.render(createElement(
          'div',
          null,
          createElement(FrlgPage),
          createElement(Modal, { title: '说明弹窗', onClose, children: '内容' }),
        )));
        req.mockClear();
        const event = Object.assign(new Event('keydown', { cancelable: true }), {
          key: 'Escape', repeat: false, ctrlKey: false, altKey: false, metaKey: false, shiftKey: false, isComposing: false,
        }) as unknown as KeyboardEvent;
        expect(handleVirtualPadShortcut(event), phase).toBe(false);
        await act(async () => { document.dispatchEvent(event as unknown as Event); });
        expect(onClose, phase).toHaveBeenCalledTimes(1);
        const stopCalls = req.mock.calls.filter(([cmd]) => cmd === 'frlg.stop' || cmd === 'scripts.stop');
        expect(stopCalls, phase).toEqual([]);
      } finally {
        await act(async () => root.render(null));
        disconnect();
        setState(() => initial);
      }
    }
  });

  it('页面「停止」按钮在准备期与运行期均发送 scripts.stop', async () => {
    const initial = getState();
    for (const phase of ['preparing', 'running'] as const) {
      const { root, nodes, dispatch } = mountSurface();
      const stopped: string[] = [];
      const req = vi.fn((command: string) => {
        if (command === 'scripts.stop') {
          stopped.push(command);
          return Promise.resolve(null);
        }
        if (command === 'frlg.settings') return Promise.resolve({});
        if (command === 'frlg.options') return Promise.resolve(fullOptions);
        if (command === 'frlg.targets') return Promise.resolve([]);
        return Promise.resolve({});
      });
      const disconnect = connectBackend({ request: req, subscribe: () => () => {} } as unknown as Backend);
      try {
        setState(() => phaseState(initial, phase));
        await act(async () => root.render(createElement(FrlgPage)));
        const attached = (node: HTMLElement) => {
          let cur: ParentNode | null | undefined = node;
          while (cur && cur.parentNode) cur = cur.parentNode;
          return cur?.parentNode !== null;
        };
        const stopBtn = nodes.filter((node) => node.getAttribute('data-testid') === 'frlg-stop' && attached(node)).at(-1);
        expect(stopBtn, phase).toBeTruthy();
        await act(async () => { dispatch(stopBtn!, 'click'); });
        expect(stopped, phase).toEqual(['scripts.stop']);
      } finally {
        await act(async () => root.render(null));
        disconnect();
        setState(() => initial);
      }
    }
  });
});
