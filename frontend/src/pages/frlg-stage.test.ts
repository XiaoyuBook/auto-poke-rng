import { act, createElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { Backend, BackendEvent, FrlgPlanRequest, FrlgRunOptions, FrlgSettings, ScriptRunState } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { sampleFrlgNative, sampleFrlgOptions, sampleFrlgPackage, sampleFrlgPlan, sampleFrlgRun, SAMPLE_FRLG_SETTINGS } from '../sample/frlg';
import { connectBackend, frlgView, getState, setState } from '../store';
import { setSideSlot } from '../ui/handoff';
import { FrlgPage } from './Frlg';
import { runWords } from './FrlgPanels';
import { clauses, type Word } from './FrlgStage';

/** 可重放的伪随机数。 */
function random(seed: number) {
  let s = seed;
  return (n: number) => { s = (Math.imul(s, 1103515245) + 12345) >>> 0; return Math.floor((s / 2 ** 32) * n); };
}

/** 主按钮的四种身份。同一时刻只该有一个。 */
const MAIN = ['frlg-plan', 'frlg-cancel', 'frlg-run', 'frlg-stop'];

/** 日志编号跨页面接着往下数：页面记着读到哪一条，编号和时刻都重复会被当成同一份日志。 */
let logs = 0;

/** 真实页面加一个能逐条发事件、能扣住启动回执的后端。`options` 是选项的回执，不给就立刻读到。 */
async function open(settings: FrlgSettings = SAMPLE_FRLG_SETTINGS, options: Promise<unknown> = Promise.resolve(sampleFrlgOptions())) {
  const initial = getState(), { root, nodes, dispatch } = mountSurface();
  // 一段话里夹着别的内容时，文字是单独的节点。
  const loose: Text[] = [], make = document.createTextNode;
  document.createTextNode = (text) => { const node = make(text); loose.push(node); return node; };
  const runs: { resolve: (value: unknown) => void; reject: (error: unknown) => void }[] = [];
  let send: (event: BackendEvent) => void = () => {}, plans = 0;
  const request = vi.fn((command: string, payload?: unknown): Promise<unknown> => {
    switch (command) {
      case 'frlg.options': return options;
      case 'frlg.settings': return Promise.resolve(settings);
      case 'frlg.package': return Promise.resolve(sampleFrlgPackage((payload as { packageDir: string }).packageDir));
      case 'frlg.plan': return Promise.resolve(sampleFrlgPlan((payload as { request: FrlgPlanRequest }).request, ++plans));
      case 'frlg.eligibility': return Promise.resolve({ canRun: true, reason: null });
      case 'frlg.run': return new Promise((resolve, reject) => runs.push({ resolve, reject }));
      default: return Promise.resolve({});
    }
  });
  const disconnect = connectBackend({ request, subscribe: (listener: (event: BackendEvent) => void) => { send = listener; return () => {}; } } as unknown as Backend);
  const attached = (node: Node) => {
    let cur: Node | null | undefined = node;
    while (cur?.parentNode) cur = cur.parentNode;
    return cur?.parentNode !== null;
  };
  const find = (id: string, attr = 'data-testid') => nodes.filter((n) => n.getAttribute(attr) === id && attached(n)).at(-1);
  setState(() => ({ connected: true, devices: { ...initial.devices, video: { ...initial.devices.video, status: 'connected' }, easycon: { ...initial.devices.easycon, status: 'connected' } } }));
  // 监看栏里视频下面那一格，右侧日志放在这里。
  setSideSlot(document.createElement('div'));
  await act(async () => root.render(createElement(FrlgPage)));
  return {
    runs, request, find,
    /** `detail` 是连点的第几下，与浏览器的 click 事件一致 */
    click: (id: string, detail = 1) => act(async () => dispatch(find(id)!, 'click', { detail })),
    count: (attr: string) => nodes.filter((n) => n.getAttribute(attr) !== null && attached(n)).length,
    script: (state: Partial<ScriptRunState>) => act(async () => send({ type: 'script.state', state: { status: 'idle', canPause: true, recording: 'off', ...state } })),
    preparing: (on: boolean) => act(async () => setState(() => ({ activity: { busy: on, mode: 'normal', blockers: on ? [{ id: 'frlg', kind: 'script', label: '火红叶绿准备中', stage: 'preparing', cancellable: true }] : [] } }))),
    say: (...texts: (string | { text: string; source: 'frlg' })[]) => act(async () => { for (const line of texts) send({ type: 'log', entry: { id: ++logs, ts: logs * 1000, level: 'info', ...(typeof line === 'string' ? { source: 'script', text: line } : line) } }); }),
    /** 点一句话，让那一项上台 */
    pick: (id: string) => act(async () => dispatch(find(id, 'data-say')!, 'click', { detail: 1 })),
    press: (text: string) => act(async () => dispatch(nodes.filter((n) => n.tagName === 'BUTTON' && n.textContent?.trim() === text && attached(n)).at(-1)!, 'click', { detail: 1 })),
    main: () => MAIN.filter((id) => find(id)),
    disabled: (id: string) => find(id)!.getAttribute('disabled') !== null || !!(find(id) as HTMLButtonElement).disabled,
    texts: () => [...nodes.filter(attached).map((n) => n.textContent), ...loose.filter(attached).map((n) => n.nodeValue)].filter((t): t is string => !!t),
    alert: () => nodes.filter((n) => n.getAttribute('role') === 'alert' && attached(n)).length,
    async close() { await act(async () => root.render(null)); setSideSlot(null); disconnect(); setState(() => initial); },
  };
}
type Page = Awaited<ReturnType<typeof open>>;
const planned = async (page: Page) => { await page.click('frlg-plan'); await page.click('frlg-run'); };

/** 几路各自有先后的消息，任意穿插的全部排法。 */
function weave<T>(lanes: T[][]): T[][] {
  const left = lanes.filter((lane) => lane.length);
  if (!left.length) return [[]];
  return left.flatMap((lane) => weave(left.map((l) => (l === lane ? l.slice(1) : l))).map((rest) => [lane[0], ...rest]));
}

describe('火叶页面走到哪一幕', () => {
  // 启动回执、脚本状态和准备登记走三条不同的通道，谁先到都可能，还可能一启动就结束。
  // 每种结局各开一页：假 DOM 不回收卸下的节点，全挤在一页里会越跑越慢，在慢机器上超时。
  it.each([['idle', 180], ['error', 180], ['stopped', 420]] as const)('性质：三路消息任意先后，页面都从准备到运行再到结果（%s），不闪回配置，只要还在忙就停得下来', async (ending, steps) => {
    const page = await open();
    try {
      await page.click('frlg-plan');
      let checked = 0;
      for (const order of weave([['回执'], ['跑起来', ...(ending === 'stopped' ? ['停止中'] : []), '跑完'], ['登记准备', '准备结束']])) {
        await page.click('frlg-run');
        let answered = false, preparing = false, ran = false, ended = false;
        for (const step of ['点开始', ...order]) {
          if (step === '回执') { answered = true; await act(async () => page.runs.pop()!.resolve({ project: 'x' })); }
          if (step === '跑起来') { ran = true; await page.script({ status: 'running', canPause: false }); }
          if (step === '停止中') await page.script({ status: 'stopping', canPause: false });
          if (step === '跑完') { ended = true; await page.script(ending === 'error' ? { status: 'error', error: { line: 3, file: 'main.ecs', message: '视频断开' } } : {}); }
          if (step === '登记准备') { preparing = true; await page.preparing(true); }
          if (step === '准备结束') { preparing = false; await page.preparing(false); }
          const at = `${ending}：${order.join('→')}，到「${step}」`;
          const view = ran && !ended ? 'running' : !answered || preparing || !ran ? 'starting' : 'ended';
          expect(frlgView(getState()), at).toBe(view);
          expect(page.main(), at).toEqual(view === 'ended' ? [] : ['frlg-stop']);
          expect(!!page.find('frlg-close'), at).toBe(view === 'ended');
          checked++;
        }
        expect(page.texts()).toContain({ idle: '脚本已结束', error: '脚本出错', stopped: '已停止' }[ending]);
        await page.click('frlg-close');
        expect(frlgView(getState())).toBe('config');
        expect(page.main()).toEqual(['frlg-run']);
      }
      // 每种排法的每一步都看过。
      expect(checked).toBe(steps);
    } finally { await page.close(); }
  }, 20_000);

  it('主按钮原地换用途：双击的第二下不会从搜索一路点到开始；刚点开始又急着连点，第三下就停', async () => {
    const page = await open(), sent = (command: string) => page.request.mock.calls.filter(([name]) => name === command).length;
    try {
      await page.click('frlg-plan', 1);
      expect(page.main()).toEqual(['frlg-run']);
      for (const detail of [2, 3]) await page.click('frlg-run', detail);
      expect(sent('frlg.run')).toBe(0);
      await page.click('frlg-run', 1);
      expect(page.main()).toEqual(['frlg-stop']);
      await page.click('frlg-stop', 2);
      expect(sent('scripts.stop')).toBe(0);
      await page.click('frlg-stop', 3);
      expect(sent('scripts.stop')).toBe(1);
      // 跑起来以后，单独点一下就停。
      await page.script({ status: 'running', canPause: false });
      await page.click('frlg-stop', 1);
      expect(sent('scripts.stop')).toBe(2);
    } finally { await page.close(); }
  });

  it('不是在本窗口启动的运行如实说没有方案信息，不套用上一次的', async () => {
    const page = await open();
    try {
      await planned(page);
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
      const seed = getState().frlgRun!.seed;
      expect(page.texts()).toContain(seed);
      await page.script({});
      expect(page.texts()).toContain(seed);
      await page.script({ status: 'running', canPause: false });
      expect(page.texts()).not.toContain(seed);
      expect(page.texts()).toContain('本次运行并非由此页启动，故无方案信息。');
      expect(page.main()).toEqual(['frlg-stop']);
    } finally { await page.close(); }
  });

  it('跑了很多轮，场上只留最近的一批球，最后一轮的那颗总在', async () => {
    const page = await open();
    try {
      await planned(page);
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
      let last = 0;
      for (const rounds of [3, 20, 60]) {
        for (; last < rounds;) { last++; await page.say(`第${last}轮开始`, `本轮结果: Seed 20E4（偏差 ${last % 7 + 1}），消耗帧 23296（偏差 ${last % 5}）`); }
        expect(page.count('data-age')).toBe(Math.min(rounds, 24));
        expect(page.find('0', 'data-age')!.getAttribute('title')).toContain(`第 ${rounds} 轮`);
      }
    } finally { await page.close(); }
  });

  it('上一次的结果不会被之后别的脚本改写：别的脚本在跑时回到配置并能停止，它出错也不算到火叶头上', async () => {
    const page = await open();
    try {
      await planned(page);
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
      await page.script({ status: 'error', error: { line: 7, file: 'lib/tv.ecs', message: '标签读不到' } });
      expect(page.texts()).toContain('标签读不到');
      await page.script({ status: 'running', canPause: true, file: '过帧.txt' });
      expect(frlgView(getState())).toBe('config');
      expect(page.main()).toEqual(['frlg-stop']);
      await page.script({ status: 'error', error: { line: 1, file: '过帧.txt', message: '别的脚本的错' } });
      expect(page.texts()).toContain('标签读不到');
      expect(page.texts()).not.toContain('别的脚本的错');
      // 回到配置以后也不拿别的脚本的错误来提示。
      await page.click('frlg-close');
      expect(page.texts()).not.toContain('别的脚本的错');
      expect(page.alert()).toBe(0);
    } finally { await page.close(); }
  });

  it('没能启动：自己点的停止只是一句说明；方案过期或对不上就清掉，主按钮变回搜索；其余原因标红，方案留着', async () => {
    for (const [code, alert, main] of [['STOPPED', 0, 'frlg-run'], ['PLAN_EXPIRED', 1, 'frlg-plan'], ['PLAN_STALE', 1, 'frlg-plan'], [undefined, 1, 'frlg-run']] as const) {
      const page = await open();
      try {
        await planned(page);
        await act(async () => page.runs.pop()!.reject(Object.assign(new Error('没能启动的原因'), { code })));
        expect(frlgView(getState()), code).toBe('config');
        expect({ alert: page.alert(), main: page.main() }, code).toEqual({ alert, main: [main] });
        expect(page.texts(), code).toContain('没能启动的原因');
        // 再走一次就不再提上次的原因。
        await page.click(main);
        expect(page.texts(), code).not.toContain('没能启动的原因');
      } finally { await page.close(); }
    }
  });

  it('样例回放走完五轮并命中，每一步都有名字；命中后只剩「完成」', async () => {
    const page = await open();
    try {
      await planned(page);
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
      const steps = new Set<string>();
      for (const beat of sampleFrlgRun(true)) {
        if (beat.say.length) await page.say(...beat.say);
        for (const step of ['open', 'wait', 'catch', 'check']) if (page.find(step, 'data-step')?.getAttribute('aria-current') === 'step') steps.add(step);
      }
      expect([...steps]).toEqual(['open', 'wait', 'catch', 'check']);
      await page.script({});
      expect(page.texts()).toEqual(expect.arrayContaining(['命中目标', '第 5 轮：Seed 与帧均命中', '命中目标，已停止']));
      expect(page.find('frlg-again')).toBeUndefined();
      expect(page.texts().some((t) => t.includes('FRLG_STAGE'))).toBe(false);
      await page.click('frlg-close');
      expect(page.main()).toEqual(['frlg-run']);
    } finally { await page.close(); }
  });

  it('再次开始、脚本尚无日志时按准备阶段显示：不带出上一次的轮次和结果，也不说未能识别进度；真有读不懂的日志才退回看日志', async () => {
    const page = await open(), lost = '未能识别脚本进度，请查看右侧日志。';
    const go = async () => {
      await page.click('frlg-run');
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
    };
    try {
      await page.click('frlg-plan');
      await go();
      expect(page.texts()).not.toContain(lost);
      for (const beat of sampleFrlgRun(true)) if (beat.say.length) await page.say(...beat.say);
      expect(page.count('data-age')).toBeGreaterThan(0);
      await page.script({});
      expect(page.texts()).toContain('命中目标');
      await page.click('frlg-close');

      await go();
      // 脚本开头先打空行和分隔线，不算日志。
      for (const text of [undefined, '', '========================']) {
        if (text !== undefined) await page.say(text);
        expect(page.texts(), text).toContain('准备阶段');
        expect(page.texts(), text).not.toContain(lost);
        expect(page.count('data-age'), text).toBe(0);
      }
      await page.script({ status: 'error', error: { line: 1, file: 'main.ecs', message: '视频断开' } });
      expect(page.texts()).toEqual(expect.arrayContaining(['脚本出错', '视频断开', '尚未进入第 1 轮']));
      expect(page.texts()).not.toContain('命中目标');
      await page.click('frlg-close');

      await go();
      await page.say('第三方版本的一句话');
      expect(page.texts()).toEqual(expect.arrayContaining(['正在运行', '脚本正在运行', lost, '第三方版本的一句话']));
      expect(page.main()).toEqual(['frlg-stop']);
    } finally { await page.close(); }
  });

  it('从进页面到离开，右栏一直是本页的日志：选项没读完、读取失败、配置、运行、结果都一样，不会先换成带标题的那种再换回来', async () => {
    for (const fail of [false, true]) {
      let settle: () => void = () => {};
      const page = await open(SAMPLE_FRLG_SETTINGS, new Promise((resolve, reject) => { settle = () => (fail ? reject(new Error('读不到')) : resolve(sampleFrlgOptions())); }));
      const same = (when: string) => expect([!!getState().ui.cfgDock, !!page.find('frlg-log')], `${fail ? '读取失败' : '读到了'}，${when}`).toEqual([true, true]);
      try {
        expect(page.main(), '选项没读完时还没有主按钮').toEqual([]);
        same('选项没读完');
        await act(async () => settle());
        expect(page.main()).toEqual(fail ? [] : ['frlg-plan']);
        same('有了结果');
        if (!fail) {
          await planned(page);
          await page.script({ status: 'running', canPause: false });
          await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
          same('运行');
          await page.script({});
          same('跑完');
        }
      } finally { await page.close(); }
      expect(!!getState().ui.cfgDock, '离开后还给别的页面').toBe(false);
    }
  });

  it('选项读取失败可重新读取：每次只发一次请求，读到后即可搜索', async () => {
    const page = await open(SAMPLE_FRLG_SETTINGS, Promise.reject(new Error('资源包不完整')));
    // 存档列表也要读一次选项，只看按下以后多出来的。
    const asked = () => page.request.mock.calls.filter(([command]) => command === 'frlg.options').length;
    try {
      for (const n of [1, 2, 3]) {
        const before = asked();
        expect(page.texts()).toEqual(expect.arrayContaining(['资源包不完整', '重新读取']));
        expect(page.main()).toEqual([]);
        if (n === 3) page.request.mockImplementation((command: string) => Promise.resolve(command === 'frlg.options' ? sampleFrlgOptions() : command === 'frlg.settings' ? SAMPLE_FRLG_SETTINGS : {}));
        await page.press('重新读取');
        expect(asked()).toBe(before + 1);
      }
      expect(page.texts()).not.toContain('重新读取');
      expect(page.main()).toEqual(['frlg-plan']);
    } finally { await page.close(); }
  });

  // 后端把不能运行的原因同时写进路线、运行支持和提醒；原文是给开发者看的说法。
  it.each([
    ['2.0 主脚本明确暂不支持碎岩；只允许搜索，不开放自动运行。', '碎岩遭遇仅能搜索方案，暂不能自动运行。'],
    ['2.0 未把狩猎区冲浪列入已声明范围；只允许生成计划，不开放运行。', '狩猎区冲浪仅能生成方案，暂不能自动运行。'],
    ['后端新增的一句说明', '后端新增的一句说明'],
  ])('方案面板与主按钮下方都用界面用语，同一个原因只写一遍：%s', async (raw, said) => {
    const page = await open(), usual = page.request.getMockImplementation()!;
    page.request.mockImplementation(async (command, payload) => {
      const reply = await usual(command, payload);
      if (command !== 'frlg.plan') return reply;
      const plan = reply as ReturnType<typeof sampleFrlgPlan>;
      return { ...plan, route_support: { level: 'unsupported', summary: raw, can_start: false }, runSupport: { ...plan.runSupport, canRun: false, reason: raw }, warnings: [raw, ...plan.warnings] };
    });
    try {
      await page.click('frlg-plan');
      expect(page.texts().filter((text) => text === said), '主按钮下方').toHaveLength(1);
      await page.pick('plan');
      expect(page.texts().filter((text) => text === said), '方案面板').toHaveLength(1);
      if (raw !== said) expect(page.texts().join('\n')).not.toContain(raw);
      expect(page.texts().join('\n')).toContain('已自动选定 Seed 模式 2。');
    } finally { await page.close(); }
  });

  it('搜索、启动和运行出错的说明都用界面用语', async () => {
    const page = await open(), usual = page.request.getMockImplementation()!;
    try {
      page.request.mockImplementation((command, payload) => (command === 'frlg.plan' ? Promise.reject(new Error('找到了 1204 个个体结果，但没有初始 Seed 方案落在 Advance 3000-50000')) : usual(command, payload)));
      await page.click('frlg-plan');
      expect(page.texts()).toContain('符合条件的个体共 1\u2009204 个，但第 3\u2009000 至 50\u2009000 帧之内均无法抵达，请放宽帧数范围后重新搜索。');
      page.request.mockImplementation(usual);
      await page.click('frlg-plan');
      await page.click('frlg-run');
      await act(async () => page.runs.pop()!.reject(new Error('目标帧低于反查下界 100')));
      expect(page.texts()).toContain('目标帧低于 100，无法反查，请调高最小帧数后重新搜索。');
      await page.click('frlg-run');
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
      await page.script({ status: 'error', error: { line: 1, file: 'main.ecs', message: '当前设备实测固定耗时超过目标帧预算' } });
      // 结果页的长句按分句折行，文字分在几个节点里。
      expect(page.texts().join('')).toContain('按本机实测，固定操作的用时已超出目标帧，请选择更靠后的目标帧。');
    } finally { await page.close(); }
  });

  /** 原生校准的一段输出，来源是火叶。 */
  const nativeSay = async (page: Page, ...texts: string[]) => page.say(...texts.map((text) => ({ text, source: 'frlg' as const })));
  const nativeRun = async () => {
    const page = await open();
    await page.click('frlg-plan');
    await page.pick('run');
    await page.press('原生校准');
    await page.click('frlg-run');
    await page.script({ status: 'running', canPause: false });
    await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
    return page;
  };

  it('原生校准连续运行至命中：四步都走到，每轮一颗球，最后是命中目标；不给「再次运行」', async () => {
    const page = await nativeRun();
    try {
      expect(page.request.mock.calls.filter(([name]) => name === 'frlg.run').at(-1)![1]).toMatchObject({ nativeCalibration: true, packageDir: '' });
      const steps = new Set<string>();
      for (const beat of sampleFrlgNative('continuous', 150, 'Mewtwo')) {
        if (beat.say.length) await nativeSay(page, ...beat.say);
        for (const step of ['open', 'wait', 'catch', 'check']) if (page.find(step, 'data-step')?.getAttribute('aria-current') === 'step') steps.add(step);
      }
      expect([...steps]).toEqual(['open', 'wait', 'catch', 'check']);
      expect(page.count('data-age')).toBe(4);
      await page.script({});
      expect(page.texts()).toEqual(expect.arrayContaining(['命中目标', '第 5 轮：Seed 与帧均命中']));
      expect(page.find('frlg-again')).toBeUndefined();
      expect(page.texts().some((t) => /原生第|初始化|索引偏差|能力值 \[/.test(t))).toBe(false);
    } finally { await page.close(); }
  });

  // 闪光还在战斗里时，「再次运行」会从 HOME 重启游戏，把它丢掉。
  it.each([
    ['目标在战斗里', ['原生校准在Mewtwo 精灵图检测到闪光，保留现场'], ['出闪', '请自行捕捉。'], ['命中目标']],
    ['别的宝可梦在战斗里', ['原生校准在Rattata 精灵图检测到闪光，保留现场'], ['遇到闪光', '小拉达'], ['出闪', '命中目标']],
    ['别的宝可梦，只看时差', ['精灵和名称一致，Rattata（19）', '原生校准在战斗时差检测到闪光，保留现场'], ['遇到闪光', '小拉达'], ['出闪']],
    ['目标在能力页', ['精灵和名称一致，Mewtwo（150）', '原生校准在能力页检测到闪光，保留现场'], ['出闪', '请于游戏内保存进度。'], ['请自行捕捉。']],
    ['按 ID 推算', ['精灵和名称一致，Mewtwo（150）', '按表里 ID 复算候选含闪光，保留现场', '首轮校准完成，结果已写入 result.json'], ['疑似出闪'], ['命中目标', '校准已完成']],
  ])('原生校准遇闪：%s，说清是谁、是否已捕捉，不给「再次运行」', async (_, say, shown, hidden) => {
    const page = await nativeRun();
    try {
      await nativeSay(page, '原生第 0 轮，模式 0，Seed 7422，请求 1 ms', '原生第 1 轮，模式 0，Seed 7422，请求 1 ms', ...say);
      await page.script({});
      const all = page.texts();
      for (const text of shown) expect(all, text).toContain(text);
      for (const text of hidden) expect(all, text).not.toContain(text);
      expect({ again: !!page.find('frlg-again'), close: !!page.find('frlg-close') }).toEqual({ again: false, close: true });
    } finally { await page.close(); }
  });

  it('原生校准按选好的轮数跑完、反查有多解、出错和手动停止，各有说明，都能再次运行', async () => {
    const rounds = ['原生第 0 轮，模式 0，Seed 7422，请求 1 ms', '原生第 1 轮，模式 0，Seed 7422，请求 1 ms'], done = '首轮校准完成，结果已写入 result.json';
    const drop = '反查 Seed 9748 / 25932，索引偏差 -2，帧偏差 +14，IV [1, 2, 3, 4, 5, 6]';
    for (const [say, stopping, title] of [
      [['原生反查 1 个候选，耗时 9 微秒', drop, '校正后预计等待 1 ms，TV 0，F2 1，菜单 false', done], false, '校准已完成'],
      [['原生反查 1 个候选，耗时 9 微秒', drop, done], true, '已停止'],
      [['原生反查 2 个候选，耗时 9 微秒', drop, drop, '候选有多解，保留全部帧位', done], false, '校准已停止'],
      [['第 1 轮反查无解，连续 1 轮', done, '原生校准停止，本轮反查无解，已保留现场'], false, '校准已停止'],
    ] as const) {
      const page = await nativeRun();
      try {
        await nativeSay(page, ...rounds, ...say);
        if (stopping) await page.script({ status: 'stopping', canPause: false });
        await page.script({});
        expect(page.texts()).toContain(title);
        expect(page.count('data-age'), title).toBe(say[0].startsWith('原生反查 1') ? 1 : 0);
        expect(!!page.find('frlg-again')).toBe(true);
      } finally { await page.close(); }
    }
  });

  it('遇到的不是目标的闪光：写出是哪只，不给「再次运行」，免得误点把它丢掉', async () => {
    const page = await open();
    try {
      await planned(page);
      await page.script({ status: 'running', canPause: false });
      await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
      await page.say('启动前检测', '第1轮', '遇到非目标闪光：图鉴19，目标150；按配置停止脚本');
      await page.script({});
      expect(page.texts()).toEqual(expect.arrayContaining(['遇到闪光', '小拉达']));
      expect({ again: !!page.find('frlg-again'), close: !!page.find('frlg-close') }).toEqual({ again: false, close: true });
    } finally { await page.close(); }
  });
});

describe('火叶指定 Seed 与帧数', () => {
  it('Seed 没填时不能生成方案，并说明要先填；填了就能生成', async () => {
    const direct = (directSeed: string | null): FrlgSettings => ({ ...SAMPLE_FRLG_SETTINGS, request: { directMode: true, directSeed, directAdvances: 5000, pokemon: 'Mewtwo', category: 'Legend', method: 'Static 1' } as FrlgPlanRequest });
    for (const seed of [null, '', '  ']) {
      const page = await open(direct(seed));
      try {
        expect({ main: page.main(), off: page.disabled('frlg-plan') }).toEqual({ main: ['frlg-plan'], off: true });
        expect(page.texts()).toContain('请先填写初始 Seed');
        await page.click('frlg-plan');
        expect(page.request.mock.calls.filter(([command]) => command === 'frlg.plan')).toHaveLength(0);
      } finally { await page.close(); }
    }
    const page = await open(direct('20E4'));
    try {
      expect(page.disabled('frlg-plan')).toBe(false);
      await page.click('frlg-plan');
      expect(page.main()).toEqual(['frlg-run']);
      expect(page.find('frlg-result')).toBeTruthy();
    } finally { await page.close(); }
  });
});

describe('火叶的几句话', () => {
  it('性质：切成小段后一字不差，每段都在逗号或顿号后面断开，标点不会跑到行首', () => {
    const pieces = ['第 12,345 帧', '，', '、', '星闪', 'Seed 20E4', '30 31 31', ''];
    for (let seed = 1; seed <= 200; seed++) {
      const pick = random(seed);
      const words: Word[] = Array.from({ length: 1 + pick(6) }, () => {
        const text = Array.from({ length: pick(5) }, () => pieces[pick(pieces.length)]).join('');
        return pick(2) ? text : { text, tone: 'gold' as const };
      });
      const flat = (list: Word[]) => list.map((w) => (typeof w === 'string' ? w : w.text)).join('');
      const parts = clauses(words).map(flat), whole = flat(words);
      expect(parts.join(''), `seed=${seed}`).toBe(whole);
      parts.slice(0, -1).forEach((part) => expect(part, `seed=${seed}`).toMatch(/[，、]$/));
      parts.forEach((part) => expect(part.slice(0, -1), `seed=${seed}`).not.toMatch(/[，、]/));
    }
  });

  it('性质：运行设置只点出调整过的项，调整得多就写另有几项；这个目标用不上的不提', () => {
    const changes: { patch?: Partial<FrlgRunOptions>; supervision?: boolean; needs?: 'captureOptions' | 'itemRngMode' }[] = [
      { patch: { stopOnNonTargetShiny: false } }, { patch: { continueCaptureAfterShiny: true } }, { patch: { recordShinyVideo: true } },
      { patch: { paralysis: true }, needs: 'captureOptions' }, { patch: { falseSwipe: true }, needs: 'captureOptions' }, { patch: { itemRngMode: true }, needs: 'itemRngMode' },
      { patch: { seedCalibrationScheme: 1 } }, { patch: { seedStartupScheme: 1 } }, { patch: { frameParityScheme: 0 } }, { patch: { homeBufferAdaptiveThreshold: true } },
      { patch: { updatePrecalibration: true } }, { patch: { debugLogOutput: 0 } }, { supervision: true },
    ];
    for (let seed = 1; seed <= 300; seed++) {
      const pick = random(seed), entry = pick(2) ? 'formal' as const : 'timeline' as const;
      const support = { canRun: true, reason: null, captureOptions: !!pick(2), itemRngMode: !!pick(2) };
      const chosen = changes.filter(() => pick(seed % 2 ? 2 : 6) === 0);
      const words = runWords(entry, Object.assign({}, ...chosen.map((c) => c.patch ?? {})) as FrlgRunOptions, support, chosen.some((c) => c.supervision));
      const count = chosen.filter((c) => !c.needs || support[c.needs]).length;
      expect(words[0]).toBe(entry === 'formal' ? '正式版' : '时间轴版');
      if (!count) expect(words, `seed=${seed}`).toEqual([words[0], '其余为默认设置']);
      else if (count <= 4) expect(words, `seed=${seed}`).toHaveLength(1 + count);
      else { expect(words, `seed=${seed}`).toHaveLength(5); expect(words[4]).toBe(`另有 ${count - 3} 项已调整`); }
    }
  });
});
