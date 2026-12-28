import { act, createElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { Backend, BackendEvent, FrlgPlanRequest, FrlgSettings, ScriptRunState } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { sampleFrlgOptions, sampleFrlgPlan, sampleFrlgRun, SAMPLE_FRLG_SETTINGS } from '../sample/frlg';
import { connectBackend, frlgView, getState, setState } from '../store';
import { setSideSlot } from '../ui/handoff';
import { shotText } from '../lib/frlg-progress';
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
async function open(settings: FrlgSettings = SAMPLE_FRLG_SETTINGS, options: Promise<unknown> = Promise.resolve(sampleFrlgOptions()),
  /** 目标清单、搜索和资格检查改由它回答，缺省时没有清单、都能运行 */
  judge?: (command: string, payload: unknown) => Promise<unknown>) {
  const initial = getState(), { root, nodes, dispatch } = mountSurface();
  // 一段话里夹着别的内容时，文字是单独的节点。
  const loose: Text[] = [], make = document.createTextNode;
  document.createTextNode = (text) => { const node = make(text); loose.push(node); return node; };
  const runs: { resolve: (value: unknown) => void; reject: (error: unknown) => void }[] = [];
  let send: (event: BackendEvent) => void = () => {}, plans = 0;
  const request = vi.fn((command: string, payload?: unknown): Promise<unknown> => {
    if (judge && (command === 'frlg.targets' || command === 'frlg.plan' || command === 'frlg.eligibility')) return judge(command, payload);
    switch (command) {
      case 'frlg.options': return options;
      case 'frlg.settings': return Promise.resolve(settings);
      case 'frlg.plan': return Promise.resolve(sampleFrlgPlan((payload as { request: FrlgPlanRequest }).request, ++plans));
      case 'frlg.eligibility': return Promise.resolve({ canRun: true, reason: null });
      case 'frlg.run': return new Promise((resolve, reject) => runs.push({ resolve, reject }));
      case 'frlg.targets': case 'frlg.runs': return Promise.resolve([]);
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
    runs, request, find, disconnect,
    emit: (...events: BackendEvent[]) => act(async () => { for (const event of events) send(event); }),
    sendRaw: (event: BackendEvent) => send(event),
    unmount: () => act(async () => root.render(null)),
    remount: () => act(async () => root.render(createElement(FrlgPage))),
    /** `detail` 是连点的第几下，与浏览器的 click 事件一致 */
    click: (id: string, detail = 1) => act(async () => dispatch(find(id)!, 'click', { detail })),
    count: (attr: string) => nodes.filter((n) => n.getAttribute(attr) !== null && attached(n)).length,
    script: (state: Partial<ScriptRunState>) => act(async () => send({ type: 'script.state', state: { status: 'idle', canPause: true, recording: 'off', ...state } })),
    preparing: (on: boolean) => act(async () => setState(() => ({ activity: { busy: on, mode: 'normal', blockers: on ? [{ id: 'frlg', kind: 'script', label: '火红叶绿准备中', stage: 'preparing', cancellable: true }] : [] } }))),
    warn: (text: string) => act(async () => send({ type: 'log', entry: { id: ++logs, ts: logs * 1000, level: 'warn', source: 'frlg', text } })),
    say: (...texts: string[]) => act(async () => { for (const text of texts) send({ type: 'log', entry: { id: ++logs, ts: logs * 1000, level: 'info', source: 'frlg', text } }); }),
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
/** 启动已受理，流程跑起来了。 */
const begun = async (page: Page) => {
  await page.script({ status: 'running', canPause: false });
  await act(async () => page.runs.pop()!.resolve({ project: 'x' }));
};
const live = async () => { const page = await open(); await planned(page); await begun(page); return page; };
const golbat = () => sampleFrlgRun('continuous', 42, 'Golbat');
const turn = (n: number) => `原生第 ${n} 轮，模式 0，Seed 7422，请求 1 ms`;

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
          if (step === '跑完') { ended = true; await page.script(ending === 'error' ? { status: 'error', error: { line: 0, file: '', message: '视频断开' } } : {}); }
          if (step === '登记准备') { preparing = true; await page.preparing(true); }
          if (step === '准备结束') { preparing = false; await page.preparing(false); }
          const at = `${ending}：${order.join('→')}，到「${step}」`;
          const view = ran && !ended ? 'running' : !answered || preparing || !ran ? 'starting' : 'ended';
          expect(frlgView(getState()), at).toBe(view);
          expect(page.main(), at).toEqual(view === 'ended' ? [] : ['frlg-stop']);
          expect(!!page.find('frlg-close'), at).toBe(view === 'ended');
          checked++;
        }
        expect(page.texts()).toContain({ idle: '校准已结束', error: '校准出错', stopped: '已停止' }[ending]);
        await page.click('frlg-close');
        expect(frlgView(getState())).toBe('config');
        expect(page.main()).toEqual(['frlg-run']);
      }
      // 每种排法的每一步都看过。
      expect(checked).toBe(steps);
    } finally { await page.close(); }
  }, 20_000);

  // #104：未经实机验证的目标可以开始。标记在配置页、运行中和结束后都看得到，换一次没有标记的运行就消失。
  it.each([[true, true], [false, undefined]])('未经实机验证的标记贯穿配置、运行和结果（%s）', async (shown, unverified) => {
    const page = await open(undefined, undefined, (command, payload) => Promise.resolve(command === 'frlg.targets' ? []
      : command === 'frlg.plan' ? sampleFrlgPlan((payload as { request: FrlgPlanRequest }).request, 1) : { canRun: true, reason: null, ...(unverified && { unverified }) }));
    try {
      await page.click('frlg-plan');
      expect(!!page.find('frlg-unverified')).toBe(shown);
      expect(page.texts().some((text) => text.includes('未经实机验证'))).toBe(shown);
      await page.click('frlg-run');
      await begun(page);
      expect(!!page.find('frlg-run-unverified')).toBe(shown);
      await page.script({});
      expect(!!page.find('frlg-run-unverified')).toBe(shown);
    } finally { await page.close(); }
  });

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

  // #104：别的窗口启动，或本窗口刷新过，都没有启动回执，标记从后端的运行态来。
  it.each([true, undefined])('不是在本窗口启动的运行也标明未经实机验证（%s）', async (unverified) => {
    const page = await open();
    try {
      await page.script({ status: 'running', canPause: false, unverified });
      expect(page.texts()).toContain('本次运行并非由此页启动，故无方案信息。');
      expect(!!page.find('frlg-run-unverified')).toBe(!!unverified);
      await page.script({ status: 'stopping', canPause: false, unverified });
      expect(!!page.find('frlg-run-unverified')).toBe(!!unverified);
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
        for (; last < rounds;) { last++; await page.say(turn(last), '原生反查 1 个候选，耗时 9 微秒', `反查 Seed 9748 / 25932，索引偏差 +${last % 7 + 1}，帧偏差 +${last % 5}，IV []`); }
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
      await page.script({ status: 'error', error: { line: 0, file: '', message: '标签读不到' } });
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

  it('连续校准的样例走到命中：四步都走到，每轮一颗球，内部说法不露出来；命中后只剩「完成」', async () => {
    const page = await live();
    try {
      const steps = new Set<string>();
      for (const beat of golbat()) {
        if (beat.say.length) await page.say(...beat.say);
        for (const step of ['open', 'wait', 'catch', 'check']) if (page.find(step, 'data-step')?.getAttribute('aria-current') === 'step') steps.add(step);
      }
      expect([...steps]).toEqual(['open', 'wait', 'catch', 'check']);
      expect(page.count('data-age')).toBe(4);
      await page.script({});
      expect(page.texts()).toEqual(expect.arrayContaining(['命中目标', '第 5 轮：Seed 与帧均命中', '命中目标，已停止']));
      expect(page.texts().some((t) => /原生第|初始化|索引偏差|能力值 \[/.test(t))).toBe(false);
      expect(page.find('frlg-again')).toBeUndefined();
      await page.click('frlg-close');
      expect(page.main()).toEqual(['frlg-run']);
    } finally { await page.close(); }
  });

  it('再次开始、尚无日志时按准备阶段显示，不带出上一次的轮次和结果；读不懂的日志照原样显示', async () => {
    const page = await live();
    try {
      for (const beat of golbat()) if (beat.say.length) await page.say(...beat.say);
      expect(page.count('data-age')).toBeGreaterThan(0);
      await page.script({});
      expect(page.texts()).toContain('命中目标');
      await page.click('frlg-close');

      await page.click('frlg-run');
      await begun(page);
      for (const text of [undefined, '', '初始化开始 游戏画面 按 Home → HOME']) {
        if (text !== undefined) await page.say(text);
        expect(page.texts(), text).toContain('准备阶段');
        expect(page.count('data-age'), text).toBe(0);
      }
      await page.script({ status: 'error', error: { line: 0, file: '', message: '视频断开' } });
      expect(page.texts()).toEqual(expect.arrayContaining(['校准出错', '视频断开', '尚未进入第 1 轮']));
      expect(page.texts()).not.toContain('命中目标');
      await page.click('frlg-close');

      await page.click('frlg-run');
      await begun(page);
      await page.say('后端新增的一句话');
      expect(page.texts()).toEqual(expect.arrayContaining(['准备阶段', '校准已启动', '后端新增的一句话']));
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
      // 与后端的先后一致：流程写一次、收尾再警告一次，最后是错误状态。
      await page.say(turn(0), '原生校准停止，当前设备实测固定耗时超过目标帧预算');
      await page.warn('原生校准停止：当前设备实测固定耗时超过目标帧预算');
      await page.script({ status: 'error', error: { line: 0, file: '', message: '当前设备实测固定耗时超过目标帧预算' } });
      expect(page.texts().join('')).not.toContain('当前设备实测固定耗时超过目标帧预算');
      expect(page.texts().filter((t) => t.startsWith('已停止：'))).toHaveLength(1);
      expect(page.texts()).not.toContain(':0');
      // 结果页的长句按分句折行，文字分在几个节点里。
      expect(page.texts().join('')).toContain('按本机实测，固定操作的用时已超出目标帧，请选择更靠后的目标帧。');
    } finally { await page.close(); }
  });

  // 闪光还在战斗里时，「再次运行」会从 HOME 重启游戏，把它丢掉。
  it.each([
    ['目标在战斗里', ['原生校准在Golbat 精灵图检测到闪光，保留现场'], ['出闪', '请自行捕捉。'], ['命中目标']],
    ['别的宝可梦在战斗里', ['原生校准在Rattata 精灵图检测到闪光，保留现场'], ['遇到闪光', '小拉达'], ['出闪', '命中目标']],
    ['别的宝可梦，只看时差', ['精灵和名称一致，Rattata（19）', '原生校准在战斗时差检测到闪光，保留现场'], ['遇到闪光', '小拉达'], ['出闪']],
    ['别的宝可梦，只有声音听到', ['精灵和名称一致，Rattata（19）', '声音判闪，听到闪光音效，分数 0.3640，原版 0.7990，位置 9.820 秒，时长 11.600 秒', '原生校准在战斗声音中检测到闪光，保留现场'], ['遇到闪光', '小拉达'], ['出闪']],
    ['停在出闪动画', ['精灵和名称一致，Golbat（42）', '原生校准停止，等待抓捕菜单超时，可能是出闪动画，请先核对当前画面'], ['疑似出闪', '请先核对当前画面。'], ['校准已停止', '依存档的 ID 推算']],
    ['目标在能力页', ['精灵和名称一致，Golbat（42）', '原生校准在能力页检测到闪光，保留现场'], ['出闪', '请于游戏内保存进度。'], ['请自行捕捉。']],
    ['按 ID 推算', ['精灵和名称一致，Golbat（42）', '按表里 ID 复算候选含闪光，保留现场', '首轮校准完成，结果已写入 result.json'], ['疑似出闪'], ['命中目标', '校准已完成']],
  ])('遇闪：%s，说清是谁、是否已捕捉，不给「再次运行」', async (_, say, shown, hidden) => {
    const page = await live();
    try {
      await page.say(turn(0), turn(1), ...say);
      await page.script({});
      const all = page.texts();
      for (const text of shown) expect(all, text).toContain(text);
      for (const text of hidden) expect(all, text).not.toContain(text);
      expect({ again: !!page.find('frlg-again'), close: !!page.find('frlg-close') }).toEqual({ again: false, close: true });
    } finally { await page.close(); }
  });

  it('按选好的轮数跑完、反查有多解、出错和手动停止，各有说明，都能再次运行', async () => {
    const rounds = [turn(0), turn(1)], done = '首轮校准完成，结果已写入 result.json';
    const drop = '反查 Seed 9748 / 25932，索引偏差 -2，帧偏差 +14，IV [1, 2, 3, 4, 5, 6]';
    for (const [say, stopping, title] of [
      [['原生反查 1 个候选，耗时 9 微秒', drop, '校正后预计等待 1 ms，TV 0，F2 1，菜单 false', done], false, '校准已完成'],
      [['原生反查 1 个候选，耗时 9 微秒', drop, done], true, '已停止'],
      [['原生反查 2 个候选，耗时 9 微秒', drop, drop, '候选有多解，保留全部帧位', done], false, '校准已停止'],
      [['第 1 轮反查无解，连续 1 轮', done, '原生校准停止，本轮反查无解，已保留现场'], false, '校准已停止'],
    ] as const) {
      const page = await live();
      try {
        await page.say(...rounds, ...say);
        if (stopping) await page.script({ status: 'stopping', canPause: false });
        await page.script({});
        expect(page.texts()).toContain(title);
        expect(page.count('data-age'), title).toBe(say[0].startsWith('原生反查 1') ? 1 : 0);
        expect(!!page.find('frlg-again')).toBe(true);
      } finally { await page.close(); }
    }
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

  it('运行方式的那句话：校准方式在前，后面只点出与默认不同的项', () => {
    for (const mode of ['single', 'verify', 'continuous'] as const) for (const gift of [true, false]) for (const video of [true, false]) for (const debug of [0, 1]) {
      const words = runWords(mode, { mysteryGiftEnabled: gift, recordShinyVideo: video, debugLogOutput: debug });
      expect(words).toEqual([{ single: '单轮校准', verify: '校准后复测一次', continuous: '连续校准' }[mode], ...(gift ? ['已开启神秘礼物'] : []), ...(video ? ['出闪录像'] : []), ...(debug ? [] : ['精简日志'])]);
    }
  });
});

// #36 / #104：能不能选、能不能搜、能不能运行和显示的原因，四个英文版本各取几个目标，另加日版。
// 英文版本里缺图或另有原因的不可选，其余都能运行，未经实机验证的带标记。只有日版仍有「仅能搜索方案」。
it.each<[string, string, string, string, { pick: boolean; search?: boolean; run: boolean; why: string; mark?: boolean }]>([
  ['fr_nx2', 'Legend', '', 'Mewtwo', { pick: true, run: true, why: '', mark: true }],
  ['fr_nx2', 'Grass', 'Cerulean Cave 1F', 'Golbat', { pick: true, run: true, why: '' }],
  ['fr_nx2', 'Surfing', 'Cerulean Cave 1F', 'Golbat', { pick: true, run: true, why: '', mark: true }],
  ['fr_nx2', 'Event', '', 'Ho-Oh', { pick: false, run: false, why: '尚无识别此宝可梦名称与样貌的图片' }],
  ['fr_nx', 'Legend', '', 'Mewtwo', { pick: true, run: true, why: '', mark: true }],
  ['fr_nx', 'Grass', 'Route 1', 'Pidgey', { pick: true, run: true, why: '', mark: true }],
  ['lg_nx2', 'Legend', '', 'Mewtwo', { pick: true, run: true, why: '', mark: true }],
  ['lg_nx2', 'Event', '', 'Deoxys', { pick: false, run: false, why: '防御形态的代欧奇希斯' }],
  ['fr_jpn_nx', 'Starter', '', 'Charmander', { pick: true, run: false, why: '日版仅能搜索方案' }],
  ['fr_jpn_nx', 'Grass', 'Cerulean Cave 1F', 'Golbat', { pick: true, search: false, run: false, why: '日版仅支持御三家' }],
  ['lg_nx', 'Stationary', '', 'Snorlax', { pick: true, run: true, why: '', mark: true }],
  ['lg_nx', 'Event', '', 'Ho-Oh', { pick: false, run: false, why: '尚无识别此宝可梦名称与样貌的图片' }],
])('目标的分界：%s %s %s %s', async (game, category, location, pokemon, want) => {
  vi.stubGlobal('Image', class { onerror?: () => void; set src(_url: string) { this.onerror?.(); } });
  const { SampleBackend } = await import('../sample/backend');
  const sample = new SampleBackend();
  const page = await open({ request: { method: location ? 'All Wild Methods' : 'Static 1', category, location, pokemon },
    saves: { active: '1', saves: [{ id: '1', name: '存档', game, tid: 1, sid: 2 }] } }, undefined, sample.request.bind(sample) as never);
  try {
    await page.pick('species');
    const icon = page.find(`${category}|${pokemon}`, 'data-value')!;
    expect(icon.getAttribute('disabled') === null).toBe(want.pick);
    const texts = () => page.texts().join('\n');
    if (want.why) {
      expect(texts()).toContain(want.why);
      expect(texts().includes('不能自动运行，仅能搜索方案')).toBe(want.pick && want.search !== false);
    } else expect(texts()).toContain('开始前请准备');
    expect(!!page.find('frlg-target-unverified')).toBe(!!want.mark);
    await page.click('frlg-plan');
    // 样例的搜索要等一会儿，等到它有了回执，再等资格检查。
    const at = page.request.mock.calls.findIndex(([command]) => command === 'frlg.plan');
    await act(async () => { await Promise.allSettled([page.request.mock.results[at].value]); });
    // 日版的非御三家搜不了，按钮仍是搜索。其余已保存的目标不管能不能选，都能搜出方案。
    if (want.search === false) { expect(page.main()).toEqual(['frlg-plan']); return; }
    expect(page.main()).toEqual(['frlg-run']);
    expect(page.disabled('frlg-run')).toBe(!want.run);
    if (want.why) expect(texts()).toContain(want.why);
  } finally { await page.close(); vi.unstubAllGlobals(); }
});

describe('火叶进度缓存跨会话隔离（E-02）', () => {
  const dropLine = (seed: string, frame: string) => `反查 Seed 9748 / 25932，索引偏差 ${seed}，帧偏差 ${frame}，IV []`;
  const makeStubBackend = () => {
    let send: (event: BackendEvent) => void = () => {};
    const request = vi.fn((command: string) => {
      switch (command) {
        case 'frlg.options': return Promise.resolve(sampleFrlgOptions());
        case 'frlg.settings': return Promise.resolve(SAMPLE_FRLG_SETTINGS);
        case 'frlg.targets': case 'frlg.runs': return Promise.resolve([]);
        default: return Promise.resolve({});
      }
    });
    const backend = { request, subscribe: (listener: (event: BackendEvent) => void) => { send = listener; return () => {}; } } as unknown as Backend;
    return { backend, request, emit: (...events: BackendEvent[]) => act(async () => { for (const event of events) send(event); }) };
  };

  it('跨 sync.reset、直接切换后端、断开后复接且复用日志编号三种路径均不残留旧会话进度', async () => {
    // 1) sync.reset 与 hello 同批抵达且日志为空
    {
      const page = await live();
      try {
        await page.say(turn(0), turn(1), turn(2), '原生反查 1 个候选，耗时 9 微秒', dropLine('+1', '-14'), 'Seed、消耗帧与目标物种一致，停止校准');
        const shot = shotText({ seed: 1, frame: -14 });
        expect(page.count('data-age')).toBe(1);
        expect(page.texts()).toEqual(expect.arrayContaining([`第 2 轮：${shot}`, '命中目标，已停止']));

        await page.emit({ type: 'sync.reset' }, { type: 'hello', sample: false, version: '1' });
        await page.script({ status: 'running', canPause: false });
        expect(getState().logs).toEqual([]);
        expect(page.count('data-age')).toBe(0);
        expect(page.texts()).toContain('准备阶段');
        expect(page.texts().join('\n')).not.toContain(shot);
        expect(page.texts().join('\n')).not.toContain('命中目标');
        await page.say(turn(1));
        expect(page.texts()).toContain('第 1 轮开始');
      } finally { await page.close(); }
    }

    // 2) 直接 connectBackend(B)（B 不发 sync.reset 且无日志），A 迟到事件与解绑不污染 B
    {
      const page = await live();
      let disconnectB: (() => void) | undefined;
      try {
        await page.say(turn(0), turn(2), '原生反查 1 个候选，耗时 9 微秒', dropLine('+1', '-14'), 'Seed、消耗帧与目标物种一致，停止校准');
        const shot = shotText({ seed: 1, frame: -14 });
        expect(page.count('data-age')).toBe(1);

        const b = makeStubBackend();
        await act(async () => { disconnectB = connectBackend(b.backend); });
        await b.emit({ type: 'script.state', state: { status: 'running', canPause: false, recording: 'off' } });
        expect(getState().logs).toEqual([]);
        expect(page.count('data-age')).toBe(0);
        expect(page.texts()).toContain('准备阶段');
        expect(page.texts().join('\n')).not.toContain(shot);
        expect(page.texts().join('\n')).not.toContain('命中目标');

        // 旧后端 A 迟到日志与解绑均不得影响新会话 B。
        await act(async () => {
          page.sendRaw({ type: 'log', entry: { id: ++logs, ts: logs * 1000, level: 'info', source: 'frlg', text: '旧连接迟到日志' } });
          page.disconnect();
        });
        expect(getState().logs).toEqual([]);
        expect(page.texts().join('\n')).not.toContain('旧连接迟到日志');

        await b.emit({ type: 'log', entry: { id: 1, ts: 1000, level: 'info', source: 'frlg', text: '新后端第一行' } });
        expect(page.texts()).toContain('新后端第一行');
      } finally {
        disconnectB?.();
        await page.close();
      }
    }

    // 3) disconnectA() 后 connectBackend(B)，且 B 首行复用 A 的 id/ts 但内容不同
    {
      const page = await live();
      let disconnectB: (() => void) | undefined;
      try {
        await page.say(turn(0), turn(2), '原生反查 1 个候选，耗时 9 微秒', dropLine('+1', '-14'), 'Seed、消耗帧与目标物种一致，停止校准');
        const shot = shotText({ seed: 1, frame: -14 });
        const reused = getState().logs.at(-1)!;
        expect(page.count('data-age')).toBe(1);

        await act(async () => { page.disconnect(); });
        const b = makeStubBackend();
        await act(async () => { disconnectB = connectBackend(b.backend); });
        await b.emit({ type: 'script.state', state: { status: 'running', canPause: false, recording: 'off' } });
        expect(page.count('data-age')).toBe(0);
        expect(page.texts()).toContain('准备阶段');
        expect(page.texts().join('\n')).not.toContain(shot);
        expect(page.texts().join('\n')).not.toContain('命中目标');

        await b.emit({ type: 'log', entry: { id: reused.id, ts: reused.ts, level: 'info', source: 'frlg', text: '新会话复用编号首行' } });
        expect(page.texts()).toContain('新会话复用编号首行');
        expect(page.count('data-age')).toBe(0);
        expect(page.texts().join('\n')).not.toContain('命中目标');
      } finally {
        disconnectB?.();
        await page.close();
      }
    }
  });

  it('正对照：同会话 log.reset 空窗与切页卸载重挂载后仍保留早期落点且不重复计数', async () => {
    const page = await live();
    try {
      await page.say(turn(0), turn(1), '原生反查 1 个候选，耗时 9 微秒', dropLine('+1', '-14'));
      expect(page.count('data-age')).toBe(1);

      // 同会话 log.reset([]) 空窗后补发新行，早期落点不丢。
      await page.emit({ type: 'log.reset', entries: [] });
      expect(page.count('data-age')).toBe(1);
      await page.say(turn(2), '原生反查 1 个候选，耗时 9 微秒', dropLine('+2', '-3'));
      expect(page.count('data-age')).toBe(2);

      // 切页卸载期间旧日志被挤出窗口，重新挂载后应从会话缓存续读，保留前两轮且第 3 轮仅计一次。
      await page.unmount();
      const baseId = logs + 100;
      await page.emit({
        type: 'log.reset',
        entries: [
          { id: baseId + 1, ts: (baseId + 1) * 1000, level: 'info', source: 'frlg', text: turn(3) },
          { id: baseId + 2, ts: (baseId + 2) * 1000, level: 'info', source: 'frlg', text: '原生反查 1 个候选，耗时 9 微秒' },
          { id: baseId + 3, ts: (baseId + 3) * 1000, level: 'info', source: 'frlg', text: dropLine('+3', '-1') },
        ],
      });
      logs = baseId + 3;
      await page.remount();
      expect(page.count('data-age')).toBe(3);
      expect(page.find('0', 'data-age')!.getAttribute('title')).toContain('第 3 轮');
    } finally { await page.close(); }
  });
});

describe('火叶主动取消搜索不报红字与请求序号守卫（E-03）', () => {
  type Deferred = {
    request: FrlgPlanRequest;
    resolve: (value: ReturnType<typeof sampleFrlgPlan>) => void;
    reject: (error: unknown) => void;
  };
  const openControlled = async () => {
    const plans: Deferred[] = [];
    const eligibilityPlans: number[] = [];
    const page = await open(undefined, undefined, (command, payload) => {
      if (command === 'frlg.targets') return Promise.resolve([]);
      if (command === 'frlg.eligibility') {
        eligibilityPlans.push((payload as { planId?: number }).planId ?? -1);
        return Promise.resolve({ canRun: true, reason: null });
      }
      if (command === 'frlg.plan') {
        return new Promise((resolve, reject) => {
          plans.push({ request: (payload as { request: FrlgPlanRequest }).request, resolve, reject });
        });
      }
      return Promise.resolve({});
    });
    return { page, plans, eligibilityPlans };
  };

  it('点击取消搜索收到 code=CANCELLED 不报红字并恢复可搜；非取消错误与仅文案含“取消”仍报红字', async () => {
    const { page, plans } = await openControlled();
    try {
      await page.click('frlg-plan');
      expect(page.main()).toEqual(['frlg-cancel']);
      await page.click('frlg-cancel');
      expect(page.request.mock.calls.filter(([cmd]) => cmd === 'frlg.cancelPlan')).toHaveLength(1);
      await act(async () => plans.shift()!.reject(Object.assign(new Error('已取消'), { code: 'CANCELLED' })));
      expect(page.alert()).toBe(0);
      expect(page.main()).toEqual(['frlg-plan']);

      // 负对照 1：WORK_LIMIT 仍报红字。
      await page.click('frlg-plan');
      await act(async () => plans.shift()!.reject(Object.assign(new Error('搜索工作量超限'), { code: 'WORK_LIMIT' })));
      expect(page.alert()).toBe(1);
      expect(page.texts()).toContain('搜索工作量超限');
      expect(page.main()).toEqual(['frlg-plan']);

      // 负对照 2：仅消息文本包含“取消”但无结构化 code='CANCELLED'，不得误判为主动取消。
      await page.click('frlg-plan');
      await act(async () => plans.shift()!.reject(new Error('后端任务被取消')));
      expect(page.alert()).toBe(1);
      expect(page.texts()).toContain('后端任务被取消');
      expect(page.main()).toEqual(['frlg-plan']);

      // 再次正常搜索成功并清除先前报错。
      await page.click('frlg-plan');
      const req = plans[0].request;
      await act(async () => plans.shift()!.resolve(sampleFrlgPlan(req, 10)));
      expect(page.alert()).toBe(0);
      expect(page.main()).toEqual(['frlg-run']);
    } finally { await page.close(); }
  });

  it('竞态矩阵：搜索 A 未决时编辑立即释放忙态并重搜 B，A 无论先于/晚于 B 且无论何种结局均不破坏 B', async () => {
    const aOutcomes = ['ok', 'cancelled', 'err'] as const;
    const bOutcomes = ['ok', 'err'] as const;
    const orders = ['aFirst', 'bFirst'] as const;
    for (const aOut of aOutcomes) {
      for (const bOut of bOutcomes) {
        for (const order of orders) {
          const label = `A=${aOut}, B=${bOut}, order=${order}`;
          const { page, plans, eligibilityPlans } = await openControlled();
          try {
            await page.click('frlg-plan');
            expect(page.main(), label).toEqual(['frlg-cancel']);
            const reqA = plans[0];

            // 搜索期间编辑条件（切换闪光筛选）应立即作废 A 并释放忙态。
            await page.pick('conds');
            await page.press('星闪');
            expect(page.main(), `${label}:edit`).toEqual(['frlg-plan']);

            // 立即发起搜索 B。
            await page.click('frlg-plan');
            expect(page.main(), `${label}:searchB`).toEqual(['frlg-cancel']);
            const reqB = plans[1];
            const planA = { ...sampleFrlgPlan(reqA.request, 101), initial_seed: { ...sampleFrlgPlan(reqA.request, 101).initial_seed, seed: 'AAAA' } };
            const planB = { ...sampleFrlgPlan(reqB.request, 202), initial_seed: { ...sampleFrlgPlan(reqB.request, 202).initial_seed, seed: 'BBBB' } };

            const settleA = () => act(async () => {
              if (aOut === 'ok') reqA.resolve(planA);
              else if (aOut === 'cancelled') reqA.reject(Object.assign(new Error('已取消'), { code: 'CANCELLED' }));
              else reqA.reject(new Error('旧请求 A 失败'));
            });
            const settleB = () => act(async () => {
              if (bOut === 'ok') reqB.resolve(planB);
              else reqB.reject(new Error('新请求 B 失败'));
            });

            if (order === 'aFirst') {
              await settleA();
              // A 迟到收尾时 B 仍在途，主按钮必须保持 frlg-cancel 且不能报 A 的错或写入 A 的方案。
              expect(page.main(), `${label}:afterA`).toEqual(['frlg-cancel']);
              expect(page.alert(), `${label}:afterA`).toBe(0);
              expect(eligibilityPlans, `${label}:afterA`).toEqual([]);
              await settleB();
            } else {
              await settleB();
              await settleA();
            }

            if (bOut === 'ok') {
              expect(page.main(), `${label}:final`).toEqual(['frlg-run']);
              expect(page.alert(), `${label}:final`).toBe(0);
              expect(page.texts().join('\n'), `${label}:final`).toContain('BBBB');
              expect(page.texts().join('\n'), `${label}:final`).not.toContain('AAAA');
              expect(eligibilityPlans, `${label}:elig`).toEqual([202]);
            } else {
              expect(page.main(), `${label}:final`).toEqual(['frlg-plan']);
              expect(page.alert(), `${label}:final`).toBe(1);
              expect(page.texts(), `${label}:final`).toContain('新请求 B 失败');
              expect(page.texts(), `${label}:final`).not.toContain('旧请求 A 失败');
              expect(eligibilityPlans, `${label}:elig`).toEqual([]);
            }
          } finally { await page.close(); }
        }
      }
    }
  });

  it('仅编辑不重搜、断连重置、卸载取消及切换后端后卸载不跨连接误发取消', async () => {
    // 1) 仅编辑不重搜：A 迟到落定不写入方案或错误。
    for (const fail of [false, true]) {
      const { page, plans } = await openControlled();
      try {
        await page.click('frlg-plan');
        const reqA = plans[0];
        await page.pick('conds');
        await page.press('星闪');
        expect(page.main()).toEqual(['frlg-plan']);
        await act(async () => (fail ? reqA.reject(new Error('迟到错误')) : reqA.resolve(sampleFrlgPlan(reqA.request, 303))));
        expect(page.main()).toEqual(['frlg-plan']);
        expect(page.alert()).toBe(0);
        expect(page.texts()).not.toContain('迟到错误');
      } finally { await page.close(); }
    }

    // 2) 断连重置：断开后恢复连接，旧回执无效且不卡在忙态。
    {
      const { page, plans } = await openControlled();
      try {
        await page.click('frlg-plan');
        const reqA = plans[0];
        await act(async () => setState(() => ({ connected: false })));
        await act(async () => setState(() => ({ connected: true })));
        expect(page.main()).toEqual(['frlg-plan']);
        await act(async () => reqA.reject(new Error('断连前错误')));
        expect(page.alert()).toBe(0);
        expect(page.main()).toEqual(['frlg-plan']);
      } finally { await page.close(); }
    }

    // 3) 卸载时对仍在途的 A 发取消。
    {
      const { page } = await openControlled();
      try {
        await page.click('frlg-plan');
        expect(page.request.mock.calls.filter(([cmd]) => cmd === 'frlg.cancelPlan')).toHaveLength(0);
        await page.unmount();
        expect(page.request.mock.calls.filter(([cmd]) => cmd === 'frlg.cancelPlan')).toHaveLength(1);
      } finally { await page.close(); }
    }

    // 4) 换后端后卸载：既不向新后端 B 误发取消，也不向旧连接补发取消。
    {
      const { page } = await openControlled();
      const requestB = vi.fn((command: string) => {
        if (command === 'frlg.options') return Promise.resolve(sampleFrlgOptions());
        if (command === 'frlg.settings') return Promise.resolve(SAMPLE_FRLG_SETTINGS);
        if (command === 'frlg.targets') return Promise.resolve([]);
        return Promise.resolve({});
      });
      let disconnectB: (() => void) | undefined;
      try {
        await page.click('frlg-plan');
        const cancelsBeforeA = page.request.mock.calls.filter(([cmd]) => cmd === 'frlg.cancelPlan').length;
        await act(async () => {
          disconnectB = connectBackend({ request: requestB, subscribe: () => () => {} } as unknown as Backend);
        });
        await page.unmount();
        expect(requestB.mock.calls.filter(([cmd]) => cmd === 'frlg.cancelPlan')).toHaveLength(0);
        expect(page.request.mock.calls.filter(([cmd]) => cmd === 'frlg.cancelPlan')).toHaveLength(cancelsBeforeA);
      } finally {
        disconnectB?.();
        await page.close();
      }
    }
  });
});
