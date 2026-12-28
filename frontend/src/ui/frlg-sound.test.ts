import { act, createElement } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Backend, FrlgSettings, FrlgTargets } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { targetWhy, locationWhy } from '../lib/frlg-targets';
import { FrlgHistory } from '../pages/FrlgHistory';
import { FrlgReady } from '../pages/FrlgReady';
import { frlgKindPatch, frlgLocationPatch, frlgTargetOptions } from '../pages/FrlgTarget';
import { sampleFrlgOptions } from '../sample/frlg';
import { connectBackend, getState, refreshFrlgSaves, saveFrlgSound, setState } from '../store';
import { FrlgSoundPanel, levelPercent } from './FrlgSoundPanel';

const initial = getState();
beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

type Reply = (payload: never) => unknown;
/** 挂上一个组件和逐个命令应答的后端。应答抛出的错误当作请求失败。 */
async function open(element: Parameters<ReturnType<typeof mountSurface>['root']['render']>[0], replies: Record<string, Reply>) {
  const { root, nodes, dispatch } = mountSurface();
  // 一段话里夹着变量时，文字是分开的节点。
  const loose: Text[] = [], make = document.createTextNode;
  document.createTextNode = (text) => { const node = make(text); loose.push(node); return node; };
  const request = vi.fn(async (command: string, payload: unknown) => {
    const reply = replies[command];
    if (!reply) throw new Error(`没有应答 ${command}`);
    return reply(payload as never);
  });
  const disconnect = connectBackend({ request, subscribe: () => () => {} } as unknown as Backend);
  setState(() => ({ connected: true }));
  await act(async () => root.render(element));
  const attached = (node: Node) => { let cur: Node | null = node; while (cur?.parentNode) cur = cur.parentNode; return cur?.parentNode !== null; };
  const all = (ok: (n: HTMLElement) => boolean) => nodes.filter((n) => ok(n) && attached(n));
  return {
    request, all, dispatch,
    text: () => [...all((n) => ['P', 'DIV', 'OPTION', 'LI'].includes(n.tagName)).map((n) => n.textContent), loose.filter(attached).map((n) => n.nodeValue).join('')].filter(Boolean).join('\n'),
    select: () => all((n) => n.tagName === 'SELECT')[0],
    click: (node: HTMLElement) => act(async () => dispatch(node, 'click')),
    sent: (command: string) => request.mock.calls.filter(([name]) => name === command).map(([, payload]) => payload),
    wait: (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); }),
    async close() { await act(async () => root.render(null)); disconnect(); setState(() => initial); },
  };
}
const fail = (text: string): Reply => () => { throw new Error(text); };
const backend = (settings: FrlgSettings, more: Record<string, Reply> = {}) => ({
  'frlg.options': () => sampleFrlgOptions(), 'frlg.settings': () => settings, 'frlg.saveSettings': () => null,
  'frlg.soundDevices': () => [{ id: '{cap}', name: '采集卡' }], 'frlg.soundLevel': () => ({ state: 'connected', peak: 0.1, quiet: false }), ...more,
});

describe('声音来源（#36）', () => {
  it('旧设置没有这一项时等于没有选，写明只用画面判闪，也不打开录音设备', async () => {
    for (const settings of [{}, { options: {} }, { options: { debugLogOutput: 0, paralysis: true } as FrlgSettings['options'] }, { options: { soundDevice: ' ' } }]) {
      const page = await open(createElement(FrlgSoundPanel), backend(settings));
      try {
        expect(getState().frlgSound?.trim()).toBe('');
        expect(page.text()).toContain('不选则只用画面判闪');
        await page.wait(2000);
        expect(page.sent('frlg.soundLevel')).toEqual([]);
        expect(page.sent('frlg.saveSettings')).toEqual([]);
      } finally { await page.close(); }
    }
  });

  it('列不出设备、一个也没有、打不开或一直没有声音，都写明原因，仍可改为不选', async () => {
    const cases: [Record<string, Reply>, string][] = [
      [{ 'frlg.soundDevices': fail('此系统不支持录音') }, '未能列出录音设备：此系统不支持录音。仍可只用画面判闪。'],
      [{ 'frlg.soundDevices': () => [] }, '未发现录音设备'],
      [{ 'frlg.soundLevel': () => ({ state: 'failed', reason: '设备已被独占', peak: 0, quiet: false }) }, '录音设备打不开：设备已被独占。'],
      [{ 'frlg.soundLevel': fail('此系统不支持录音') }, '录音设备打不开：此系统不支持录音。'],
      [{ 'frlg.soundLevel': () => ({ state: 'connected', peak: 0, quiet: true }) }, '录音设备可能选错或被系统静音'],
    ];
    for (const [more, wanted] of cases) {
      const page = await open(createElement(FrlgSoundPanel), backend({ options: { soundDevice: '{cap}' } }, more));
      try {
        expect(page.text(), wanted).toContain(wanted);
        const select = page.select();
        expect(select.getAttribute('disabled'), wanted).toBeNull();
        expect(page.text(), wanted).toContain('不选，只用画面判闪');
      } finally { await page.close(); }
    }
  });

  it('弹窗开着时一次接一次地读音量，关掉就不再读', async () => {
    const page = await open(createElement(FrlgSoundPanel), backend({ options: { soundDevice: '{cap}' } }));
    await page.wait(1500);
    const count = page.sent('frlg.soundLevel').length;
    expect(count).toBeGreaterThan(5);
    expect(page.sent('frlg.soundLevel').every((p) => (p as { device: string }).device === '{cap}')).toBe(true);
    await page.close();
    await vi.advanceTimersByTimeAsync(5000);
    expect(page.sent('frlg.soundLevel')).toHaveLength(count);
  });

  it('改选只提交这一项；保存失败时抛出原因，保留原来的选择和存档', async () => {
    let broken = false;
    const page = await open(null, backend({ options: { soundDevice: '{cap}', recordShinyVideo: true } }, { 'frlg.saveSettings': () => { if (broken) throw new Error('磁盘已满'); return null; } }));
    try {
      await refreshFrlgSaves();
      await saveFrlgSound('');
      expect(page.sent('frlg.saveSettings')).toEqual([{ settings: { options: { soundDevice: '' } } }]);
      expect(getState().frlgSound).toBe('');
      broken = true;
      const saves = getState().frlgSaves;
      await expect(saveFrlgSound('{other}')).rejects.toThrow('磁盘已满');
      expect(getState().frlgSound).toBe('');
      expect(getState().frlgSaves).toBe(saves);
    } finally { await page.close(); }
  });

  it('弹窗里保存失败时写明原因，选择框停在原来的设备上', async () => {
    const page = await open(createElement(FrlgSoundPanel), backend({ options: { soundDevice: '{cap}' } }, { 'frlg.saveSettings': fail('磁盘已满') }));
    try {
      const select = page.select();
      await act(async () => { Object.assign(select, { value: '' }); page.dispatch(select, 'change'); });
      expect(page.sent('frlg.saveSettings')).toEqual([{ settings: { options: { soundDevice: '' } } }]);
      expect(page.text()).toContain('声音来源保存失败，仍为原来的选择：磁盘已满');
      expect(getState().frlgSound).toBe('{cap}');
      expect(page.text()).not.toContain('不选则只用画面判闪');
    } finally { await page.close(); }
  });

  it('读取期间已经改选的，迟到的旧设置不会盖回去', async () => {
    let release!: (value: unknown) => void;
    const page = await open(null, backend({}, { 'frlg.settings': () => new Promise((resolve) => { release = resolve; }) }));
    try {
      const reading = refreshFrlgSaves();
      await saveFrlgSound('{cap}');
      release({ options: { soundDevice: '' } });
      await reading;
      expect(getState().frlgSound).toBe('{cap}');
    } finally { await page.close(); }
  });

  it('音量条按分贝走，门槛 0.001 在最左端', () => {
    expect([0, 0.0005, 0.001, 0.1, 1].map(levelPercent)).toEqual([0, 0, 0, 67, 100]);
  });
});

describe('目标能不能选与准备事项（#36）', () => {
  const options = sampleFrlgOptions();
  const targets: FrlgTargets[] = [
    { category: 'Legend', location: '', pokemon: ['Mewtwo'], needs: [], reason: '待实机确认存档画面' },
    { category: 'Legend', location: '', pokemon: ['Articuno', 'Zapdos', 'Moltres'], needs: ['球袋首位放大师球'], reason: null },
    { category: 'Grass', location: 'Route 1', pokemon: ['Pidgey', 'Rattata'], needs: [], reason: '待实机确认站位' },
    { category: 'Grass', location: 'Cerulean Cave 1F', pokemon: ['Golbat', 'Parasect'], needs: ['队首带甜甜香气'], reason: null },
    { category: 'Surfing', location: 'Cerulean Cave 1F', pokemon: ['Golbat'], needs: [], reason: '待实机确认站位' },
  ];

  it('不能运行的不可选并写明后端给的原因，同名目标按遇敌方式分别判断；换方式和地点时落在能运行的目标上', () => {
    const why = Object.fromEntries(frlgTargetOptions(options, 'fr', true, 'Cerulean Cave 1F', targets).map((o) => [o.value, o.why]));
    expect(why).toEqual({ 'Grass|Golbat': undefined, 'Grass|Parasect': undefined, 'Surfing|Golbat': '此地点待实机确认站位，暂不能自动运行。' });
    expect(locationWhy(targets, 'Route 1')).toBe('此地点待实机确认站位，暂不能自动运行。');
    expect([locationWhy(targets, 'Cerulean Cave 1F'), locationWhy(targets, 'Viridian Forest'), locationWhy([], 'Route 1')]).toEqual(['', '', '']);
    expect(frlgKindPatch(options, 'fr', 'static', targets).pokemon).toBe('Articuno');
    expect(frlgKindPatch(options, 'fr', 'wild', targets.slice(2))).toMatchObject({ location: 'Viridian Forest' });
    expect(frlgLocationPatch(options, 'fr', 'Cerulean Cave 1F', targets)).toMatchObject({ category: 'Grass', pokemon: 'Golbat' });
  });

  it('整个版本都不能运行时目标照常可选，未知图腾除外；有一个能运行就恢复锁定', () => {
    const none = targets.map((g) => ({ ...g, needs: [], reason: g.reason ?? '缺少叶绿的 HOME 标题和标题画面图片' }));
    const unown = { category: 'Grass', location: 'Tanoby Ruins', pokemon: ['Unown'], needs: [], reason: '未知图腾需要按字母生成 PID，暂不支持搜索或运行' };
    const mewtwo = { category: 'Legend', location: '', pokemon: 'Mewtwo' };
    expect([targetWhy(none, mewtwo), locationWhy(none, 'Route 1')]).toEqual(['', '']);
    expect(locationWhy([...none, unown], 'Tanoby Ruins')).toContain('未知图腾');
    expect(targetWhy([...none, { ...unown, location: '', reason: null }], mewtwo)).toContain('读档画面尚待实机确认');
  });

  it('选中后列出准备事项，不能运行时写原因，读不到时说明', async () => {
    const show = async (pokemon: string, error = '') => {
      const page = await open(createElement(FrlgReady, { targets, error, target: { category: 'Legend', location: '', pokemon } }), {});
      const text = page.text();
      await page.close();
      return text;
    };
    expect(await show('Articuno')).toBe('球袋首位放大师球');
    expect(await show('Mewtwo')).toContain('读档画面尚待实机确认');
    expect(await show('Mewtwo', '连接已断开')).toBe('未能读取准备事项：连接已断开');
  });
});

it('运行历史：最近的在前，点哪一轮就导出哪一轮，没有按键记录的不能点并写明原因', async () => {
  const exported: unknown[] = [];
  const page = await open(createElement(FrlgHistory, { exportScript: (at) => exported.push(at) }), { 'frlg.runs': () => [
    { run: '1766812345678', rounds: [{ round: 1, recorded: false, reason: '旧版本留下' }] },
    { run: '1766898765432-1', rounds: [{ round: 0, recorded: true }, { round: 7, recorded: true }] },
  ] });
  try {
    expect(page.all((n) => !!n.getAttribute('data-run')).map((n) => n.getAttribute('data-run'))).toEqual(['1766898765432-1', '1766812345678']);
    const rounds = page.all((n) => n.tagName === 'BUTTON' && !!n.getAttribute('aria-label'));
    expect(rounds.map((n) => [n.textContent, n.getAttribute('disabled') !== null])).toEqual([['准备阶段', false], ['第 7 轮', false], ['第 1 轮', true]]);
    await page.click(rounds[1]);
    expect(exported).toEqual([{ run: '1766898765432-1', round: 7 }]);
    expect(page.text()).toContain('第 1 轮无法导出：旧版本留下');
  } finally { await page.close(); }
});
