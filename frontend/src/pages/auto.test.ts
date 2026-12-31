import { act, createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend, BackendEvent, FullAutoConfig, NamingResult, PreflightItem } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { autoSteps, consequence, endOf, goalText, lateBy, stepAt, suggestedDelay, toLoop, loopCount, PARK, parkDelay, startState, withFilter, withGoal } from '../lib/full-auto';
import { SampleBackend, type SceneId } from '../sample/backend';
import { connectBackend, getState, missingRequired, pageOfTask, setState, type TaskView } from '../store';
import { AutoPage, resetAutoDraft } from './Auto';
import { HuntPage } from './Hunt';
import { TidPage } from './Tid';

const config: FullAutoConfig = {
  mode: 'both', start: 'script', targets: [123456], trainer: { look: 2, name: '小雨', pinyin: 'xiao yu' }, tidRange: 300, tidDelay: 118, tidLoop: { kind: 'infinite' },
  starter: { species: 387, groups: [{ shiny: 'either' }] }, starterRange: 100_000, starterDelay: 24, starterLoop: { kind: 'infinite' },
  park: { target: { species: 249, groups: [{ shiny: 'either' }] }, range: 100_000, delays: {}, loop: { kind: 'infinite' } },
};
const naming = (p: Partial<NamingResult> = {}): NamingResult => ({ runId: 'R1', round: 1, status: 'done', targetTid: 123456, targetAdv: 240, triggerAdv: 122, actualAdv: 122, waitedMs: 1, readTid: 654321, landedAdv: 244, ...p });
const task = (p: Partial<TaskView> = {}) => ({ runId: 'R1', kind: 'tid', status: 'stopped', fullAuto: 'both', round: 1, history: [], timeline: [], phase: 'naming', ...p }) as TaskView;
const report = (p: object = {}) => ({ report: { code: 'completed', title: '', detail: '', phase: 'naming', suggestions: [], ...p } }) as unknown as Partial<TaskView>;

const initial = getState();
let stop: (() => void) | undefined;
beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('Image', class { onerror?: () => void; set src(_: string) { this.onerror?.(); } });
  vi.stubGlobal('window', { setTimeout, clearTimeout });
  resetAutoDraft();
});
afterEach(() => { stop?.(); stop = undefined; setState(() => initial); vi.useRealTimers(); vi.unstubAllGlobals(); });

describe('SPEC-39 文案与判断', () => {
  it('会删除存档的只有从桌面开始且要重开的刷号码，其余跑法都写明不删档', () => {
    expect(consequence(config)).toMatchObject({ wipe: true });
    expect(consequence(config).text).toContain('删掉');
    for (const c of [{ ...config, mode: 'starter' as const }, { ...config, mode: 'park' as const }, { ...config, start: 'capture' as const }, { ...config, tidLoop: toLoop(1) }]) {
      expect(consequence(c).wipe).toBe(false);
      expect(consequence(c).text).toContain('不删档');
    }
  });

  it('建议 delay 由实际落点推出，读不出落点或落点早于取名时不给建议', () => {
    expect([lateBy(naming()), suggestedDelay(naming())]).toEqual([4, 122]);
    expect([lateBy(naming({ landedAdv: 236 })), suggestedDelay(naming({ landedAdv: 236 }))]).toEqual([-4, 114]);
    expect([lateBy(naming({ landedAdv: null })), suggestedDelay(naming({ landedAdv: null }))]).toEqual([undefined, undefined]);
    expect(suggestedDelay(naming({ landedAdv: 100 }))).toBeUndefined();
  });

  it('停下画面按后端结果区分，用户停止不当成没命中，接续失败不再显示正在接续', () => {
    const hit = naming({ readTid: 123456, landedAdv: null });
    expect(endOf(task({ naming: hit, ...report() }))).toBe('continuing');
    expect(endOf(task({ naming: hit, continueError: '未能接着刷', ...report() }))).toBe('tidHit');
    expect(endOf(task({ naming: hit, fullAuto: 'tid', ...report() }))).toBe('tidHit');
    expect(endOf(task({ naming: naming(), ...report() }))).toBe('miss');
    expect(endOf(task({ naming: naming(), ...report({ code: 'user' }) }))).toBe('stopped');
    expect(endOf(task({ kind: 'starter', ...report({ code: 'starterShiny' }) }))).toBe('starterHit');
    expect(endOf(task({ kind: 'starter', ...report({ code: 'starterUnknown' }) }))).toBe('error');
    expect(endOf(task({ ...report({ code: 'deviceLost' }) }))).toBe('error');
  });

  it('步骤随跑法增减，两段里的测种各归各的，轮数与数字可以互换', () => {
    const all = autoSteps('both', 387, true);
    expect(all.map((s) => s.label)).toEqual(['打开游戏', '测种', '等待', '取名并核对', '读回存档', '测种', '带走草苗龟', '看是否闪光']);
    expect([stepAt(all, 'tid', 'capture'), stepAt(all, 'starter', 'capture')]).toEqual([1, 5]);
    expect(autoSteps('tid', 387, false).map((s) => s.label)).toEqual(['测种', '等待', '取名并核对']);
    expect([0, 1, 7].map((n) => loopCount(toLoop(n)))).toEqual([0, 1, 7]);
  });

  it('玫瑰公园按测种到捕捉反查列步骤，条件和 delay 只改自己的，不动御三家', () => {
    const c = { ...config, mode: 'park' as const }, steps = autoSteps('park', 249, true);
    expect(steps.map((s) => s.label)).toEqual(['打开游戏', '测种', '过帧', '撞帧', '看闪光', '捕捉反查']);
    expect((['seedScript', 'capture', 'advance', 'correction', 'waitTrigger', 'ocr', 'reverse'] as const).map((p) => stepAt(steps, 'hunt', p))).toEqual([0, 1, 2, 2, 3, 4, 5]);
    const next = withFilter(withGoal(c, { species: 382 }), { natures: ['固执'] });
    expect(next.park.target).toEqual({ species: 382, groups: [{ shiny: 'either', natures: ['固执'] }] });
    expect(next.starter).toBe(c.starter);
    expect([parkDelay(next), parkDelay({ ...next, park: { ...next.park, delays: { 249: 72, 382: 61 } } })]).toEqual([100, 61]);
    expect(startState(c)).toMatch(/石板.*大师球.*空一格/);
    expect(PARK).toHaveLength(17);
    expect(endOf(task({ kind: 'hunt', fullAuto: 'park', ...report({ code: 'shinyFound' }) }))).toBe('starterHit');
  });

  it('修改条件只动第一组，手工加的其余条件原样保留', () => {
    const c = { ...config, starter: { species: 387, groups: [{ shiny: 'either' as const }, { natures: ['胆小'] }] } };
    expect(withFilter(c, { natures: ['固执'] }).starter.groups).toEqual([{ shiny: 'either', natures: ['固执'] }, { natures: ['胆小'] }]);
    expect(goalText(config)).toMatchObject({ before: '刷到 123456，再带走', shiny: true, mon: '草苗龟' });
  });
});

describe('SPEC-39 运行状态', () => {
  const run = (emit: (e: BackendEvent) => void, runId: string, kind: 'tid' | 'starter', startedAt: number) => {
    const base = { runId, kind, startPoint: 'script' as const, loop: { kind: 'infinite' as const }, startedAt, fullAuto: 'both' as const };
    emit({ type: 'run.preparing', ...base });
    return () => emit({ type: 'run.started', ...base });
  };
  const wire = () => {
    let emit!: (e: BackendEvent) => void;
    stop = connectBackend({ request: vi.fn(), subscribe: (listener) => { emit = listener; return () => {}; } } as Backend);
    return (e: BackendEvent) => emit(e);
  };
  const hitTid = (emit: (e: BackendEvent) => void) => {
    run(emit, 'R1', 'tid', 100)();
    emit({ type: 'round.started', summary: { runId: 'R1', round: 1, kind: 'tid', startedAt: 100, outcome: 'running', frozen: {} } as never });
    emit({ type: 'naming.result', result: naming({ readTid: 123456, landedAdv: null }) });
    emit({ type: 'run.stopped', report: { runId: 'R1', round: 1, phase: 'naming', code: 'completed', title: '', detail: '', evidence: [], candidateIds: [], suggestions: [], inputsStopped: true } });
  };

  it('号码命中后接着刷御三家时带上命中的号码，准备与开始两次事件都不丢', () => {
    const emit = wire();
    hitTid(emit);
    const started = run(emit, 'R2', 'starter', 900);
    expect(getState().task).toMatchObject({ runId: 'R2', status: 'preparing', before: { startedAt: 100, naming: { targetTid: 123456 } } });
    started();
    expect(getState().task).toMatchObject({ status: 'running', fullAuto: 'both', before: { naming: { readTid: 123456 } } });
  });

  it('没命中、单独刷御三家或旧任务不属于这次全自动时，不显示已命中的号码', () => {
    const emit = wire();
    run(emit, 'R2', 'starter', 900)();
    expect(getState().task?.before).toBeUndefined();
  });

  it('接续失败的原因留在命中的任务上，换轮后仍能查到上一轮的取名结果', () => {
    const emit = wire();
    hitTid(emit);
    emit({ type: 'notice', tone: 'error', text: '号码已命中，但未能接着刷御三家：串口断开', fullAuto: 'both' });
    expect(endOf(getState().task!)).toBe('tidHit');
    expect(getState().task?.continueError).toContain('串口断开');
    emit({ type: 'round.started', summary: { runId: 'R1', round: 2, kind: 'tid', startedAt: 200, outcome: 'running', frozen: {} } as never });
    expect(getState().task?.naming).toBeUndefined();
    expect(getState().task?.namings).toHaveLength(1);
  });

  it('全自动的任务只在全自动页显示，两个半自动页照常编辑自己的配置', () => {
    expect([pageOfTask(task()), pageOfTask(task({ fullAuto: undefined })), pageOfTask(task({ kind: 'starter', fullAuto: undefined }))]).toEqual(['auto', 'tid', 'hunt']);
    setState(() => ({ task: task({ ...report(), naming: naming() }) }));
    for (const page of [HuntPage, TidPage]) expect(renderToStaticMarkup(createElement(page))).not.toMatch(/run-hero|run-report|tid-result/);
  });
});

/** 打开样例场景并取回页面。设置先由页面读入，再渲染一次。 */
async function scene(id: SceneId) {
  const backend = new SampleBackend();
  stop = connectBackend(backend);
  const surface = mountSurface();
  backend.boot(id);
  // 舞台要真实窗口才能搭起来：挂载时先收起任务，只为读入设置，再把画面渲染成文字。
  const running = getState().task;
  setState((s) => ({ connected: true, task: null, nav: { ...s.nav, page: 'auto' } }));
  await act(async () => surface.root.render(createElement(AutoPage)));
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  await act(async () => surface.root.unmount());
  setState(() => ({ task: running }));
  const html = renderToStaticMarkup(createElement(AutoPage));
  return html;
}

describe('SPEC-39 页面', () => {
  it('首页写明目标、后果，不出现测种配置和脚本', async () => {
    const html = await scene('autoSetup');
    expect(html).toContain('刷到 123456，再带走');
    expect(html).toMatch(/data-testid="auto-consequence" class="wipe">号码没命中，会删掉本轮新建的存档/);
    expect(html).toContain('delay 24');
    expect(html).not.toMatch(/测种配置|脚本/);
  });

  it('四种跑法的运行和停下都用数珠舞台，与半自动页同一套动画', async () => {
    for (const id of ['autoTid', 'autoStarter', 'autoPark', 'autoHit', 'autoParkHit', 'autoMiss', 'autoError'] as const) {
      const html = await scene(id);
      expect(html, id).toContain('class="bd-field"');
      expect(html, id).toContain('class="bd-steps"');
      expect(html.includes('bd-tile'), id).toBe(!/Tid|Miss|Error/.test(id));
      resetAutoDraft(); stop!();
    }
  });

  it('运行、接续、命中、没命中和出错各有画面，只写后端给出的结果', async () => {
    const tid = await scene('autoTid');
    expect(tid).toContain('<h1>刷号码</h1>');
    expect(tid).toContain('上一轮得到 654321，晚了 2 帧，已删档重开');
    expect(tid).toMatch(/目标号码.*123456/);
    expect(tid).toContain('命中后接着刷草苗龟');
  });
  it('接着刷御三家时换成精灵主演，页首留着已命中的号码', async () => {
    const html = await scene('autoStarter');
    expect(html).toContain('<h1>草苗龟</h1>');
    expect(html).toContain('号码 123456 已命中');
    expect(html).toContain('data-part="starter"');
  });
  it('出闪只写疑似，没命中给出改好的 delay 和重来前要做的事，出错给出半自动入口', async () => {
    const hit = await scene('autoHit');
    expect(hit).toMatch(/<h2>疑似出闪<\/h2>.*请在游戏里确认后自行存档.*连同刷号码共用/);
    expect(hit).toContain('data-end="shiny"');
    resetAutoDraft(); stop!();
    const miss = await scene('autoMiss');
    expect(miss).toContain('晚了 4 帧');
    expect(miss).toContain('delay 改成 122，再来一轮');
    expect(miss).toContain('删除这份存档');
    resetAutoDraft(); stop!();
    const error = await scene('autoError');
    expect(error).toContain('停在「取名并核对」');
    expect(error).toContain('没有找到“雨”');
    expect(error).toContain('改用半自动');
    expect(error).toContain('改名字');
  });
});

describe('SPEC-39 玫瑰公园页面', () => {
  it('过帧和出闪各有画面，写宝可梦的名字，不当成御三家或号码', async () => {
    const run = await scene('autoPark');
    expect(run).toContain('<h1>洛奇亚</h1>');
    expect(run).toMatch(/data-step="advance" aria-current="step"><span>过帧</);
    expect(run).toContain('实测 delay 72');
    expect(run).not.toMatch(/御三家|号码|脚本/);
    resetAutoDraft(); stop!();
    const hit = await scene('autoParkHit');
    expect(hit).toMatch(/<h2>疑似出闪<\/h2>.*请在游戏里确认后自行存档/);
    expect(hit).toContain('data-end="shiny"');
    expect(hit).not.toMatch(/御三家|号码/);
  });

  it('首页写明准备事项，未试过的有提示，反查得出的 delay 回到页面后不被旧草稿盖掉', async () => {
    const backend = new SampleBackend(), surface = mountSurface();
    stop = connectBackend(backend);
    backend.auto = { ...structuredClone(config), mode: 'park' };
    backend.saves.saves[0].version = 'SP';
    backend.boot('autoSetup');
    setState((s) => ({ connected: true, nav: { ...s.nav, page: 'auto' } }));
    const show = async () => {
      await act(async () => surface.root.render(createElement(AutoPage)));
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    };
    const html = () => renderToStaticMarkup(createElement(AutoPage));
    await show();
    expect(html()).toMatch(/石板和大师球，队伍空一格.*不存档、不删档/);
    expect(html()).toContain('钓鱼竿在快捷键');
    expect(html()).toContain('delay 100');
    expect(html()).not.toMatch(/尚未实机验证|测种配置|脚本/);
    // 离开页面期间后端写入了反查结果。
    await act(async () => surface.root.render(null));
    backend.auto = { ...backend.auto, park: { ...backend.auto.park, delays: { 249: 72 } } };
    await show();
    expect(html()).toContain('delay 72');
    backend.auto = { ...backend.auto, park: { ...backend.auto.park, target: { species: 382, groups: [{ shiny: 'either' }] } } };
    await act(async () => surface.root.unmount());
    resetAutoDraft();
    const next = mountSurface();
    await act(async () => next.root.render(createElement(AutoPage)));
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    expect(html()).toContain('盖欧卡尚未实机验证');
    // 换成另一版本的存档后，首页直接写明召唤不了。
    backend.auto = { ...backend.auto, park: { ...backend.auto.park, target: { species: 250, groups: [{ shiny: 'either' }] } } };
    await act(async () => next.root.render(null));
    resetAutoDraft();
    await act(async () => next.root.render(createElement(AutoPage)));
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    expect(html()).toContain('凤王仅见于晶灿钻石');
    await act(async () => next.root.unmount());
  });
});

describe('SPEC-39 样例后端', () => {
  const items = async (b: SampleBackend, c: FullAutoConfig) => (await b.request('auto.preflight', { config: c })) as PreflightItem[];

  it('设备没连接时每个原因只列一次，不连带提示眼睛模板', async () => {
    const backend = new SampleBackend();
    backend.boot('fresh');
    const missing = missingRequired(await items(backend, config));
    expect(missing.map((i) => i.id)).toEqual(['video', 'easycon']);
  });

  it('名字、拼音、号码和条件缺一项列一项，只刷御三家不查号码和名字', async () => {
    const backend = new SampleBackend();
    backend.boot('autoSetup');
    await vi.advanceTimersByTimeAsync(10);
    const bad = { ...config, targets: [], trainer: { look: 0, name: 'Yu', pinyin: '' }, starterDelay: 78 };
    expect(missingRequired(await items(backend, bad)).map((i) => i.id)).toEqual(['targets', 'tidNaming', 'starter.delay']);
    expect(missingRequired(await items(backend, { ...bad, mode: 'starter', starterDelay: 24 }))).toEqual([]);
  });

  it('玫瑰公园从落空、反查改 delay 到出闪跑完，下一轮用新 delay，不碰定点乱数的设置', async () => {
    const backend = new SampleBackend();
    stop = connectBackend(backend);
    backend.boot('autoSetup');
    await vi.advanceTimersByTimeAsync(10);
    const before = JSON.stringify(backend.hunt), c = { ...config, mode: 'park' as const };
    expect((await items(backend, c)).find((i) => i.id === 'target')?.why).toContain('明亮珍珠');
    await expect(backend.request('auto.start', { config: c })).rejects.toThrow();
    const park = { ...c, park: { ...c.park, target: { ...c.park.target, species: 382 } } };
    await backend.request('auto.start', { config: park });
    const delays = new Map<number, number>();
    for (let i = 0; i < 300 && getState().task?.status !== 'stopped'; i += 1) {
      await vi.advanceTimersByTimeAsync(250);
      const t = getState().task;
      if (t?.summary) { expect(t).toMatchObject({ fullAuto: 'park', kind: 'hunt' }); delays.set(t.round, t.summary.frozen.delay); }
    }
    expect([...delays]).toEqual([[1, 100], [2, 72]]);
    expect(endOf(getState().task!)).toBe('starterHit');
    expect(backend.auto.park.delays).toEqual({ 382: 72 });
    expect(JSON.stringify(backend.hunt)).toBe(before);
  });

  it('全自动保存自己的设置，不改动定点乱数和 TID 乱数', async () => {
    const backend = new SampleBackend(), before = JSON.stringify([backend.hunt, backend.tid]);
    await backend.request('auto.saveConfig', { config: { ...config, starterDelay: 99, targets: [7] } });
    expect(await backend.request('auto.getConfig', {})).toMatchObject({ starterDelay: 99, targets: [7] });
    expect(JSON.stringify([backend.hunt, backend.tid])).toBe(before);
  });

  it('两者都刷时，从号码落空、命中到御三家出闪全程不离开全自动', async () => {
    const backend = new SampleBackend();
    stop = connectBackend(backend);
    backend.boot('autoSetup');
    await vi.advanceTimersByTimeAsync(10);
    await backend.request('auto.start', { config });
    const seen = new Set<string>();
    for (let i = 0; i < 400 && !(getState().task?.kind === 'starter' && getState().task?.status === 'stopped'); i += 1) {
      await vi.advanceTimersByTimeAsync(250);
      const t = getState().task;
      if (t) { expect(t.fullAuto).toBe('both'); seen.add(`${t.kind}:${t.status === 'stopped' ? endOf(t) : t.round}`); }
    }
    expect([...seen]).toEqual(expect.arrayContaining(['tid:1', 'tid:2', 'tid:continuing', 'starter:1', 'starter:2', 'starter:starterHit']));
    expect(getState().task?.before?.namings?.map((n) => n.readTid)).toEqual([654321, 123456]);
  });
});
