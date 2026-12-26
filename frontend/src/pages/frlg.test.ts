import { act, createElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { Backend, FrlgOptions, FrlgPackageInfo, FrlgPlan, FrlgPlanRequest, FrlgRunOptions, FrlgSettings } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { frlgRunning, connectBackend, getState, handleVirtualPadShortcut, setState } from '../store';
import { Modal } from '../ui/common';
import { applicableOptions, FrlgPage, localRunSupport, restoredOptions, restoredRequest, runBlocker, serialSaver, startOptions, submittedRequest, withDirectMode, withGame } from './Frlg';

const request: FrlgPlanRequest = {
  game: 'fr_nx', tid: 1, sid: 2, method: 'All Wild Methods', category: 'Grass', location: 'Cerulean Cave 1F', pokemon: 'Golbat',
  maxAdvances: 100000, minAdvances: 3000, ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31],
  shiny: 'Star/Square', nature: 'Any', gender: 'Any', ability: 'Any', hiddenType: 'Any', seedMode: null,
};
const species = ['', 'Bulbasaur', 'Ivysaur', 'Venusaur', 'Charmander'];
species[42] = 'Golbat';
species[150] = 'Mewtwo';
const catalog = { species, captureSpecies: [97, 101, 143, 150, 175, 243, 244, 245, 249, 250, 386] };
const stale: FrlgRunOptions = { paralysis: true, falseSwipe: true, itemRngMode: true, partyEmptySlots: 3, frameParityScheme: 0 };

describe('火红叶绿运行选项', () => {
  it('野生 → 定点 → 野生：隐藏的选项只在提交时清掉，切回后仍保留玩家的选择', () => {
    const wild = localRunSupport(request, catalog);
    expect(wild).toEqual({ canRun: true, reason: null, captureOptions: true, itemRngMode: true });
    expect(applicableOptions(stale, wild)).toEqual(stale);

    const starter = { ...request, method: 'Static 1', category: 'Starter', location: '', pokemon: 'Charmander' };
    const fixed = localRunSupport(starter, catalog);
    expect(fixed).toEqual({ canRun: true, reason: null, captureOptions: false, itemRngMode: false });
    expect(applicableOptions(stale, fixed)).toEqual({ paralysis: false, falseSwipe: false, itemRngMode: false, partyEmptySlots: 1, frameParityScheme: 0 });

    // 需要捕捉准备的定点目标保留麻痹与点到为止，道具乱数仍只限野生。
    const mewtwo = localRunSupport({ ...starter, category: 'Legend', pokemon: 'Mewtwo' }, catalog);
    expect(applicableOptions(stale, mewtwo)).toMatchObject({ paralysis: true, falseSwipe: true, itemRngMode: false, partyEmptySlots: 1 });

    expect(applicableOptions(stale, localRunSupport(request, catalog))).toEqual(stale);
  });

  it('神秘礼物开启时帧奇偶固定为菜单方案', () => {
    expect(applicableOptions({ frameParityScheme: 0, mysteryGiftEnabled: true }, localRunSupport(request, catalog)).frameParityScheme).toBe(1);
  });

  it('英文 → 日文 → 英文：日版只开放搜索，并清掉隐藏的非零 Seed 模式', () => {
    const english = { ...request, seedMode: 5 };
    const jp = withGame(english, 'fr_jpn_nx');
    expect(jp.seedMode).toBeNull();
    expect(withGame({ ...request, seedMode: 0 }, 'lg_jpn_nx2').seedMode).toBe(0);
    const support = localRunSupport(jp, catalog);
    expect(support.canRun).toBe(false);
    expect(support.reason).toContain('日版目前只支持搜索');
    const back = withGame(jp, 'fr_nx');
    expect(back.seedMode).toBeNull();
    expect(localRunSupport(back, catalog).canRun).toBe(true);
  });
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

  const plan = { planId: 1, runSupport: { canRun: true, reason: null, captureOptions: true, itemRngMode: true }, route_support: { level: 'full', summary: '', can_start: true } } as unknown as FrlgPlan;
  const pkg: FrlgPackageInfo = { dir: 'pkg', formal: true, timeline: true, libraries: 33, labels: 10, problem: null };
  const ready = { plan, pkg, entry: 'formal' as const, devicesReady: true, running: false };

  it('资格检查还没返回当前组合或当前序号时不能启动；返回通过后才放行，旧组合与旧序号的结论不算数', () => {
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 2, eligibility: null })).toBe('正在检查脚本包能否运行此方案…');
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 2, eligibility: { seq: 1, key: 'k1', reason: null } })).toBe('正在检查脚本包能否运行此方案…');
    // 同 key 不同 seq（A→B→A 切回后新请求尚未返回）也必须继续阻塞（FR-68）。
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 3, eligibility: { seq: 1, key: 'k2', reason: null } })).toBe('正在检查脚本包能否运行此方案…');
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 3, eligibility: { seq: 3, key: 'k2', reason: null } })).toBe('');
    expect(runBlocker({ ...ready, eligibilityKey: 'k2', eligibilitySeq: 3, eligibility: { seq: 3, key: 'k2', reason: '目标帧低于 100' } })).toBe('所选脚本包无法运行此方案：目标帧低于 100');
    expect(runBlocker({ ...ready, plan: null, eligibilityKey: '', eligibilitySeq: 0, eligibility: null })).toBe('请先搜索方案');
  });

  it('启动提交适用的选项，保存的是玩家完整的选择', () => {
    const starter = localRunSupport({ ...request, method: 'Static 1', category: 'Starter', location: '', pokemon: 'Charmander' }, catalog);
    const { run, saved } = startOptions(stale, starter);
    expect(run).toEqual(applicableOptions(stale, starter));
    expect(saved).toEqual(stale);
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
        sent.push(Number(patch.packageDir));
        return new Promise((resolve, reject) => settle.push((ok) => { inFlight -= 1; if (ok) resolve(null); else reject(new Error('x')); }));
      }, (error) => errors.push(error));
      const count = 2 + (trial % 5);
      const done = Array.from({ length: count }, (_, i) => save({ packageDir: String(i) }));
      for (let i = 0; i < count; i += 1) {
        await Promise.resolve(); await Promise.resolve();
        expect(sent).toEqual(Array.from({ length: i + 1 }, (_, j) => j));
        settle[i]((trial + i) % 3 !== 0);
        await done[i];
      }
      expect(errors.length).toBe(Array.from({ length: count }, (_, i) => (trial + i) % 3 === 0).filter(Boolean).length);
    }
  });

  it('FR-51：老配置里的未知扩展字段在恢复表单、搜索、资格与保存时都被剥离', () => {
    const filters = ['Any', 'Star', 'Square', 'Star/Square'];
    const rawRequest = { ...request, future: 'v2' } as unknown as FrlgPlanRequest;
    const rawOptions = {
      ...stale,
      future: { x: 1 },
      reverseExpansion: { layers: 1, seedTolerances: [1, 2, 3], frameHalfWidths: [4, 5, 6], future: true },
    } as unknown as FrlgRunOptions;
    const formRequest = restoredRequest(rawRequest, filters);
    const formOptions = restoredOptions(rawOptions);
    const wild = localRunSupport(formRequest, catalog);
    const planRequest = submittedRequest(formRequest);
    const eligOptions = applicableOptions(rawOptions, wild);
    const { run, saved } = startOptions(rawOptions, wild);
    for (const obj of [formRequest, planRequest]) {
      expect(obj).not.toHaveProperty('future');
    }
    for (const opts of [formOptions, eligOptions, run, saved]) {
      expect(opts).not.toHaveProperty('future');
      expect(opts.reverseExpansion).toEqual({ layers: 1, seedTolerances: [1, 2, 3], frameHalfWidths: [4, 5, 6] });
      expect(opts.reverseExpansion).not.toHaveProperty('future');
    }
    // 往返：保存对象中不出现任何未知键，也不丢失已知嵌套字段。
    expect(saved.reverseExpansion?.frameHalfWidths).toEqual([4, 5, 6]);
    expect(restoredRequest({ ...request, initialSeedResultCount: 3, maxIvCombinations: 1000 }, filters))
      .toMatchObject({ initialSeedResultCount: 3, maxIvCombinations: 1000 });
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

  it('FR-60：旧设置中的隐藏机型 nxModel 与日版开关 japaneseStarter 不再随资格、运行和保存提交', () => {
    for (const legacy of [
      { nxModel: 2 },
      { japaneseStarter: true },
      { nxModel: 2, japaneseStarter: true, future: { keep: 1 } },
    ]) {
      const raw = { ...stale, ...legacy } as unknown as FrlgRunOptions;
      const restored = restoredOptions(raw);
      const support = localRunSupport(request, catalog);
      const eligible = applicableOptions(raw, support);
      const { run, saved } = startOptions(raw, support);
      for (const obj of [restored, eligible, run, saved]) {
        expect(obj).not.toHaveProperty('nxModel');
        expect(obj).not.toHaveProperty('japaneseStarter');
        expect(obj).not.toHaveProperty('future');
      }
      expect(saved.falseSwipe).toBe(true);
    }
  });

  it('FR-57：准备中卸载再挂载（加载中、读取失败、已加载）都保留可点击的停止按钮并发送 scripts.stop', async () => {
    const initial = getState();
    const fullOptions: FrlgOptions = {
      games: ['fr_nx'], methods: ['Static 1'], natures: ['Hardy'], shinyFilters: ['Any', 'Star', 'Square', 'Star/Square'],
      shininess: ['Star', 'Square'], abilities: [[], ['Pressure']], abilityZh: {}, captureSpecies: [150],
      genders: ['-'], hiddenTypes: ['Dragon'], statics: { fr: { Legend: ['Mewtwo'] }, lg: {} }, wild: { fr: [], lg: [] },
      species: ['', 'Bulbasaur'], speciesZh: {}, locationZh: {},
    };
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
    const fullOptions: FrlgOptions = {
      games: ['fr_nx'], methods: ['Static 1'], natures: ['Hardy'], shinyFilters: ['Any', 'Star', 'Square', 'Star/Square'],
      shininess: ['Star', 'Square'], abilities: [[], ['Pressure']], abilityZh: {}, captureSpecies: [150],
      genders: ['-'], hiddenTypes: ['Dragon'], statics: { fr: { Legend: ['Mewtwo'] }, lg: {} }, wild: { fr: [], lg: [] },
      species: ['', 'Bulbasaur'], speciesZh: {}, locationZh: {},
    };
    const { root, nodes } = mountSurface();
    const request = vi.fn((command: string) => Promise.resolve(command === 'frlg.options' ? fullOptions : {}));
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

  it('FR-68：快速切回入口（A→B→A）与同目录重查脚本包时作废旧资格，按本次检查序号接收回执', async () => {
    const initial = getState();
    const fullOptions: FrlgOptions = {
      games: ['fr_nx'], methods: ['Static 1'], natures: ['Hardy'], shinyFilters: ['Any', 'Star', 'Square', 'Star/Square'],
      shininess: ['Star', 'Square'], abilities: [[], ['Pressure']], abilityZh: {}, captureSpecies: [150],
      genders: ['-'], hiddenTypes: ['Dragon'], statics: { fr: { Legend: ['Mewtwo'] }, lg: {} }, wild: { fr: [], lg: [] },
      species: ['', 'Bulbasaur'], speciesZh: {}, locationZh: {},
    };
    const samplePlan = {
      planId: 7,
      initial_seed: { seed: '7422', advances: 25296, total_time: '00:10' },
      seedMode: 0,
      target: null,
      warnings: [],
      route_support: { level: 'full', summary: '支持自动运行', can_start: true },
      runSupport: { canRun: true, reason: null, captureOptions: true, itemRngMode: false },
    } as unknown as FrlgPlan;
    const defer = <T,>() => {
      let resolve!: (v: T) => void;
      const promise = new Promise<T>((r) => { resolve = r; });
      return { promise, resolve };
    };

    const { root, nodes, dispatch } = mountSurface();
    const pkgQueue: Array<ReturnType<typeof defer<FrlgPackageInfo>>> = [];
    const eligQueue: Array<{ entry: string; deferred: ReturnType<typeof defer<{ canRun: boolean; reason: string | null }>> }> = [];
    const runCalls: unknown[] = [];
    const imported = defer<{ labels: number; images: number }>();
    const backendRequest = vi.fn((command: string, payload?: unknown) => {
      if (command === 'frlg.options') return Promise.resolve(fullOptions);
      if (command === 'frlg.settings') return Promise.resolve({ packageDir: 'D:\\pkg' });
      if (command === 'frlg.plan') return Promise.resolve(samplePlan);
      if (command === 'frlg.importImages') return imported.promise;
      if (command === 'frlg.exportDiagnostics') return Promise.resolve({ file: 'frlg-failure-1.json' });
      if (command === 'frlg.package') {
        const d = defer<FrlgPackageInfo>();
        pkgQueue.push(d);
        return d.promise;
      }
      if (command === 'frlg.eligibility') {
        const d = defer<{ canRun: boolean; reason: string | null }>();
        eligQueue.push({ entry: (payload as { entry: string }).entry, deferred: d });
        return d.promise;
      }
      if (command === 'frlg.run') {
        runCalls.push(payload);
        return Promise.resolve({ project: 'D:\\out' });
      }
      if (command === 'frlg.saveSettings') return Promise.resolve(null);
      return Promise.resolve({});
    });
    let emit!: Parameters<Backend['subscribe']>[0];
    const disconnect = connectBackend({ request: backendRequest, subscribe: (fn: typeof emit) => { emit = fn; return () => {}; } } as unknown as Backend);
    const attached = (node: HTMLElement) => {
      let cur: ParentNode | null | undefined = node;
      while (cur && cur.parentNode) cur = cur.parentNode;
      return cur?.parentNode !== null;
    };
    const findByTestId = (id: string) => nodes.filter((n) => n.getAttribute('data-testid') === id && attached(n)).at(-1)!;
    const findButton = (text: string) => nodes.filter((n) => n.tagName === 'BUTTON' && n.textContent?.trim() === text && attached(n)).at(-1)!;
    const say = (id: string) => nodes.filter((n) => n.getAttribute('data-say') === id && attached(n)).at(-1)!;
    const isDisabled = (el: HTMLElement) => Boolean(el.getAttribute('disabled') !== null || (el as HTMLButtonElement).disabled);

    try {
      setState(() => ({
        connected: true,
        devices: {
          ...initial.devices,
          video: { ...initial.devices.video, status: 'connected' },
          easycon: { ...initial.devices.easycon, status: 'connected' },
        },
      }));
      await act(async () => root.render(createElement(FrlgPage)));
      // 完成初次包检并搜索方案。
      await act(async () => {
        pkgQueue[0].resolve({ dir: 'D:\\pkg', formal: true, timeline: true, libraries: 31, labels: 10, problem: null, version: '0.0.3' });
      });
      await act(async () => { dispatch(findByTestId('frlg-plan'), 'click'); });
      expect(eligQueue).toHaveLength(1);
      expect(eligQueue[0].entry).toBe('formal');

      // 场景 1：formal 通过 → 切 timeline → 回执前切回 formal，新回执到达前不得解锁或发出 frlg.run。
      await act(async () => { eligQueue[0].deferred.resolve({ canRun: true, reason: null }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(false);

      // 入口与脚本包在「怎么运行」那句话里改。
      await act(async () => { dispatch(say('run'), 'click'); });
      await act(async () => { dispatch(findButton('时间轴版'), 'click'); });
      expect(eligQueue).toHaveLength(2);
      expect(eligQueue[1].entry).toBe('timeline');
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);

      await act(async () => { dispatch(findButton('正式版'), 'click'); });
      expect(eligQueue).toHaveLength(3);
      expect(eligQueue[2].entry).toBe('formal');
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => { dispatch(findByTestId('frlg-run'), 'click'); });
      expect(runCalls).toHaveLength(0);

      // 迟到的第 2 次（timeline）成功回执不能解锁第 3 次（formal）。
      await act(async () => { eligQueue[1].deferred.resolve({ canRun: true, reason: null }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);

      // 第 3 次回执返回失败（模拟旧包下界不通过）。
      await act(async () => { eligQueue[2].deferred.resolve({ canRun: false, reason: '目标帧低于 100' }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);

      // 场景 2：同目录替换脚本包后点「检查」，重查包检在途期间保持阻塞，返回新版本后触发第 4 次资格并解锁。
      await act(async () => { dispatch(findButton('检查'), 'click'); });
      expect(pkgQueue).toHaveLength(2);
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => {
        pkgQueue[1].resolve({ dir: 'D:\\pkg', formal: true, timeline: true, libraries: 31, labels: 10, problem: null, version: '0.0.4' });
      });
      expect(eligQueue).toHaveLength(4);
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => { eligQueue[3].deferred.resolve({ canRun: true, reason: null }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(false);

      // 场景 3：同键（formal）旧资格晚于最新同键成功回执返回失败时，不得重新锁死按钮。
      await act(async () => { dispatch(findButton('检查'), 'click'); });
      const pkgSameKeyIdx = pkgQueue.length - 1;
      await act(async () => {
        pkgQueue[pkgSameKeyIdx].resolve({ dir: 'D:\\pkg', formal: true, timeline: true, libraries: 31, labels: 10, problem: null, version: '0.0.4' });
      });
      const staleSameKeyEligIdx = eligQueue.length - 1;
      expect(eligQueue[staleSameKeyEligIdx].entry).toBe('formal');
      // 再次同目录重查并先结算最新一次同键资格为通过。
      await act(async () => { dispatch(findButton('检查'), 'click'); });
      await act(async () => {
        pkgQueue.at(-1)!.resolve({ dir: 'D:\\pkg', formal: true, timeline: true, libraries: 31, labels: 10, problem: null, version: '0.0.4' });
      });
      const freshSameKeyEligIdx = eligQueue.length - 1;
      expect(eligQueue[freshSameKeyEligIdx].entry).toBe('formal');
      await act(async () => { eligQueue[freshSameKeyEligIdx].deferred.resolve({ canRun: true, reason: null }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(false);
      // 此时旧同键请求迟到返回失败，不能把已通过的最新结果覆盖成禁用。
      await act(async () => { eligQueue[staleSameKeyEligIdx].deferred.resolve({ canRun: false, reason: 'stale-same-key' }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(false);

      // 属性：多步显式+伪随机交错（入口切换、同目录重查与乱序回执）中，
      // 只有最新一次资格请求返回通过且无在途包检时启动按钮才可用，并断言各类事件均被实际覆盖。
      let state32 = 0x13579bdf;
      const nextU32 = () => {
        state32 ^= state32 << 13;
        state32 ^= state32 >>> 17;
        state32 ^= state32 << 5;
        return state32 >>> 0;
      };
      let currentEntry: 'formal' | 'timeline' = 'formal';
      let currentPkgPending = false;
      let latestEligIndex = freshSameKeyEligIdx;
      const settledElig = new Set<number>(eligQueue.map((_, i) => i));
      let latestEligOk = true;
      let entrySwitches = 0;
      let pkgRechecks = 0;
      let stalePassSettled = 0;
      let staleFailSettled = 0;
      let sameKeyLateSettled = 0;
      let latestPassSettled = 0;
      let latestFailSettled = 0;

      // 先执行一段明确覆盖同键迟到、跨键乱序和包检重查的事件表，再接 24 步 xorshift32 交错。
      const scriptedOps: Array<'switch' | 'recheck' | 'resolvePkg' | 'settleOldPass' | 'settleOldFail' | 'settleLatestPass' | 'settleLatestFail'> = [
        'switch', 'switch', 'settleOldPass', 'settleLatestFail',
        'recheck', 'resolvePkg', 'recheck', 'resolvePkg', 'settleLatestPass', 'settleOldFail',
      ];
      for (let step = 0; step < scriptedOps.length + 24; step += 1) {
        const scripted = scriptedOps[step];
        const op = scripted
          ? scripted
          : currentPkgPending
            ? 'resolvePkg'
            : (['switch', 'recheck', 'settleAny', 'settleAny'] as const)[nextU32() % 4];
        if (op === 'switch' && !currentPkgPending) {
          currentEntry = currentEntry === 'formal' ? 'timeline' : 'formal';
          await act(async () => { dispatch(findButton(currentEntry === 'formal' ? '正式版' : '时间轴版'), 'click'); });
          latestEligIndex = eligQueue.length - 1;
          latestEligOk = false;
          entrySwitches += 1;
        } else if (op === 'recheck' && !currentPkgPending) {
          await act(async () => { dispatch(findButton('检查'), 'click'); });
          currentPkgPending = true;
          latestEligOk = false;
          pkgRechecks += 1;
        } else if (op === 'resolvePkg' && currentPkgPending) {
          const pkgReq = pkgQueue.at(-1)!;
          await act(async () => {
            pkgReq.resolve({ dir: 'D:\\pkg', formal: true, timeline: true, libraries: 31, labels: 10, problem: null, version: `0.0.${step}` });
          });
          currentPkgPending = false;
          latestEligIndex = eligQueue.length - 1;
          latestEligOk = false;
        } else {
          const pending = eligQueue.map((_, i) => i).filter((i) => !settledElig.has(i));
          if (pending.length > 0) {
            const stale = pending.filter((i) => i !== latestEligIndex);
            let pick: number;
            let canRun: boolean;
            if (op === 'settleOldPass' && stale.length > 0) {
              pick = stale[0];
              canRun = true;
            } else if (op === 'settleOldFail' && stale.length > 0) {
              pick = stale[0];
              canRun = false;
            } else if (op === 'settleLatestPass') {
              pick = latestEligIndex;
              canRun = true;
            } else if (op === 'settleLatestFail') {
              pick = latestEligIndex;
              canRun = false;
            } else {
              pick = pending[nextU32() % pending.length];
              canRun = (nextU32() & 1) === 0;
            }
            settledElig.add(pick);
            await act(async () => {
              eligQueue[pick].deferred.resolve({ canRun, reason: canRun ? null : `fail-${pick}` });
            });
            if (pick === latestEligIndex) {
              latestEligOk = canRun;
              if (canRun) latestPassSettled += 1;
              else latestFailSettled += 1;
            } else {
              if (canRun) stalePassSettled += 1;
              else staleFailSettled += 1;
              if (eligQueue[pick].entry === eligQueue[latestEligIndex].entry) {
                sameKeyLateSettled += 1;
              }
            }
          }
        }
        expect(isDisabled(findByTestId('frlg-run')), `step ${step}`).toBe(currentPkgPending || !latestEligOk);
      }
      expect(entrySwitches).toBeGreaterThan(0);
      expect(pkgRechecks).toBeGreaterThan(0);
      expect(stalePassSettled).toBeGreaterThan(0);
      expect(staleFailSettled).toBeGreaterThan(0);
      expect(sameKeyLateSettled).toBeGreaterThan(0);
      expect(latestPassSettled).toBeGreaterThan(0);
      expect(latestFailSettled).toBeGreaterThan(0);

      // FRLG-01：脚本目录已失效时也可使用本机图像。替换图像会作废在途的旧资格。
      await act(async () => { dispatch(findButton('检查'), 'click'); });
      await act(async () => {
        pkgQueue.at(-1)!.resolve({ dir: 'D:\\pkg', formal: false, timeline: false, libraries: 0, labels: 0, problem: '目录已移走' });
      });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => { dispatch(findButton('原生校准'), 'click'); });
      const beforeImport = eligQueue.at(-1)!;
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => { dispatch(findByTestId('frlg-import'), 'click'); });
      expect(backendRequest).toHaveBeenCalledWith('frlg.importImages', { packageDir: 'D:\\pkg' });
      await act(async () => { beforeImport.deferred.resolve({ canRun: true, reason: null }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => { imported.resolve({ labels: 1154, images: 848 }); });
      expect(eligQueue.at(-1)).not.toBe(beforeImport);
      expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
      await act(async () => { eligQueue.at(-1)!.deferred.resolve({ canRun: true, reason: null }); });
      expect(isDisabled(findByTestId('frlg-run'))).toBe(false);
      const savedCalls = () => backendRequest.mock.calls.filter(([command]) => command === 'frlg.saveSettings').length;
      const saves = savedCalls();
      /** 点「开始」，跑起来再正常结束，回到配置并重新点开「怎么运行」。 */
      const runOnce = async () => {
        await act(async () => { dispatch(findByTestId('frlg-run'), 'click'); });
        await act(async () => emit({ type: 'script.state', state: { status: 'running', canPause: false, recording: 'off' } }));
        expect(findByTestId('frlg-import')).toBeUndefined();
        expect(findByTestId('frlg-stop')).toBeDefined();
        await act(async () => emit({ type: 'script.state', state: { status: 'idle', recording: 'off' } }));
        await act(async () => { dispatch(findByTestId('frlg-close'), 'click'); });
        await act(async () => { dispatch(say('run'), 'click'); });
      };
      await runOnce();
      expect(runCalls).toHaveLength(1);
      expect(runCalls[0]).toMatchObject({ nativeCalibration: true, verifyCalibration: false, packageDir: '', planId: 7, entry: 'formal', supervision: false });
      expect((runCalls[0] as { options: FrlgRunOptions }).options).toEqual({ debugLogOutput: 1, recordShinyVideo: false });
      // 选项只能单选，切换到自动重开后必须等本次资格回执，切回单轮必须清掉自动重开。
      for (const [index, label] of ['复测一次', '连续', '单轮'].entries()) {
        await act(async () => { dispatch(findButton(label), 'click'); });
        expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
        await act(async () => { eligQueue.at(-1)!.deferred.resolve({ canRun: true, reason: null }); });
        expect(isDisabled(findByTestId('frlg-run'))).toBe(false);
        await runOnce();
        const selected = { nativeCalibration: true, verifyCalibration: index === 0, continuousCalibration: index === 1, packageDir: '' };
        expect(backendRequest.mock.calls.filter(([key]) => key === 'frlg.eligibility').at(-1)?.[1]).toMatchObject(selected);
        expect(runCalls[index + 1]).toMatchObject({ ...selected, supervision: false });
      }
      // FR-75：四次受理均只保存公共参数，不能覆盖其他入口的包目录和捕获配置。
      expect(savedCalls()).toBe(saves + 4);
      const saved = backendRequest.mock.calls.filter(([cmd]) => cmd === 'frlg.saveSettings').at(-1)?.[1] as { settings: FrlgSettings };
      expect(saved.settings).toEqual({ request: (runCalls[0] as {request: FrlgPlanRequest}).request, options: { debugLogOutput: 1, recordShinyVideo: false } });
      for (const label of ['连续', '复测一次', '单轮']) {
        await act(async () => { dispatch(findButton(label), 'click'); });
        const count = eligQueue.length;
        await act(async () => root.render(null));
        await act(async () => root.render(createElement(FrlgPage)));
        expect(eligQueue.length).toBe(count + 1);
        expect(backendRequest.mock.calls.filter(([cmd]) => cmd === 'frlg.eligibility').at(-1)?.[1]).toMatchObject({
          planId: 7, nativeCalibration: true, verifyCalibration: label === '复测一次', continuousCalibration: label === '连续',
        });
        expect(isDisabled(findByTestId('frlg-run'))).toBe(true);
        await act(async () => { eligQueue.at(-1)!.deferred.resolve({ canRun: true, reason: null }); });
        expect(isDisabled(findByTestId('frlg-run'))).toBe(false);
        await act(async () => { dispatch(say('run'), 'click'); });
      }
      await act(async () => { dispatch(findButton('导出最近一次失败诊断'), 'click'); });
      expect(backendRequest.mock.calls.slice(-2).map(([key]) => key)).toEqual(['frlg.exportDiagnostics', 'logs.openFolder']);
      // FR-75：请求已经发出，切页卸载后才收到错误，仍应全局可见并释放准备态。
      const failure = defer<void>();
      backendRequest.mockImplementationOnce(async (): Promise<never> => {
        await failure.promise;
        throw new Error('启动前校验失败');
      });
      await act(async () => { dispatch(findByTestId('frlg-run'), 'click'); });
      expect(getState().frlgStarting).toBe(true);
      await act(async () => root.render(null));
      await act(async () => failure.resolve());
      expect(getState().frlgStarting).toBe(false);
      expect(getState().toasts.at(-1)?.text).toContain('启动前校验失败');
      expect(savedCalls()).toBe(saves + 4);
      await act(async () => root.render(createElement(FrlgPage)));
      // FR-75：同步重置和 hello 同批抵达也须作废方案，保留编辑值。
      const before = getState().frlgDraft!;
      expect(before.plan?.planId).toBe(7);
      await act(async () => {
        emit({ type: 'sync.reset' });
        emit({ type: 'hello', version: '1', sample: false });
      });
      expect(getState().frlgDraft).toEqual({ ...before, plan: null });
      await act(async () => { dispatch(say('run'), 'click'); });
      await act(async () => { dispatch(findButton('复测一次'), 'click'); });
      expect(getState().frlgDraft?.plan).toBeNull();
      await act(async () => { dispatch(findButton('正式版'), 'click'); });
      // 没有方案时下一步是搜索，没有「开始」可点。
      expect(findByTestId('frlg-run')).toBeUndefined();
      expect(findByTestId('frlg-plan')).toBeDefined();
    } finally {
      await act(async () => root.render(null));
      disconnect();
      setState(() => initial);
    }
  });
});

describe('火红叶绿主窗 Esc 与页面停止（FR-74 / FR-87）', () => {
  const fullOptions: FrlgOptions = {
    games: ['fr_nx'], methods: ['Static 1'], natures: ['Hardy'], shinyFilters: ['Any', 'Star', 'Square', 'Star/Square'],
    shininess: ['Star', 'Square'], abilities: [[], ['Pressure']], abilityZh: {}, captureSpecies: [150],
    genders: ['-'], hiddenTypes: ['Dragon'], statics: { fr: { Legend: ['Mewtwo'] }, lg: {} }, wild: { fr: [], lg: [] },
    species: ['', 'Bulbasaur'], speciesZh: {}, locationZh: {},
  };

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

  it('准备期与运行期打开弹窗时按 Esc 仅关闭弹窗，不发送停止命令', async () => {
    const initial = getState();
    for (const phase of ['preparing', 'running'] as const) {
      const { root } = mountSurface();
      const req = vi.fn((command: string) => {
        if (command === 'frlg.settings') return Promise.resolve({});
        if (command === 'frlg.options') return Promise.resolve(fullOptions);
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
