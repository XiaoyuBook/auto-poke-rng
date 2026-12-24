import { afterAll, afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { BackendEvent, SeedConfig } from '../contract/types';
import { SampleBackend } from '../sample/backend';
import { beginSeedEdit, connectBackend, getState, refreshSeedConfigs, saveSeedEdit, setState, updateSeedEdit } from '../store';
import { badSeedDrafts, draftsOf, dropSeedDrafts, editSeedDraft, saveSeedDrafts, withDraft, type SeedPatch } from './seed-drafts';

// 样例后端一建好就去读示例画面，测试环境里没有图片。
vi.stubGlobal('Image', class {});
afterAll(() => vi.unstubAllGlobals());

const initial = getState();
const list = new SampleBackend().seedConfigs;
const byId = (id: string) => getState().seedConfigs.find((c) => c.id === id)!;
const request = vi.fn();
let disconnect = () => {};
beforeEach(() => {
  request.mockReset().mockImplementation(async (_: string, payload: { config: SeedConfig }) => structuredClone(payload.config));
  disconnect = connectBackend({ request, subscribe: () => () => {} });
  setState(() => ({ seedConfigs: structuredClone(list), seedDrafts: {} }));
});
afterEach(() => { disconnect(); setState(() => initial); });

/** 可重放的伪随机数，失败时按断言里的种子重放。 */
const random = (seed: number) => {
  let x = seed;
  return (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; };
};
const params = ({ threshold, npc, onePkNpc, advanced }: SeedPatch) => ({ threshold, npc, onePkNpc, advanced });

it.each([5, 23, 20261224])('属性：草稿只留和文件不同的那几份，显示的始终是最后一次改的值 seed=%i', (seed) => {
  const n = random(seed), model = Object.fromEntries(list.map((c) => [c.id, params(structuredClone(c))]));
  for (let step = 0; step < 120; step += 1) {
    const c = byId(list[n(list.length)].id), now = model[c.id];
    const patch: Partial<SeedPatch> = [
      () => ({ threshold: n(2) ? c.threshold : n(100) / 100 }), () => ({ npc: n(2) ? c.npc : n(9) }), () => ({ onePkNpc: !!n(2) }),
      () => ({ advanced: { ...now.advanced, timeDelay: [c.advanced.timeDelay, 0.5, NaN][n(3)] } }), () => params(structuredClone(c)),
    ][n(5)]();
    editSeedDraft(c, patch);
    model[c.id] = { ...now, ...patch };
    const { seedDrafts, seedConfigs } = getState();
    for (const item of seedConfigs) {
      expect(params(withDraft(item, seedDrafts)), `第 ${step} 步 ${item.id}`).toEqual(model[item.id]);
      expect(item.id in seedDrafts, `第 ${step} 步 ${item.id}`).toBe(JSON.stringify(model[item.id]) !== JSON.stringify(params(item)) || Number.isNaN(model[item.id].advanced.timeDelay));
    }
    // 每份草稿恰好归一个页面管。
    const tid = Object.keys(draftsOf('tid', seedDrafts)), hunt = Object.keys(draftsOf('hunt', seedDrafts));
    expect([...tid, ...hunt].sort()).toEqual(Object.keys(seedDrafts).sort());
    expect(tid.every((id) => byId(id).kind === 'tid') && hunt.every((id) => byId(id).kind !== 'tid')).toBe(true);
  }
  expect(request).not.toHaveBeenCalled();
});

it.each(['tid', 'hunt'] as const)('保存 %s 页时只写这一页改过的那几份，另一页的草稿原样留着', async (page) => {
  const tid = list.find((c) => c.kind === 'tid')!, others = list.filter((c) => c.kind !== 'tid').slice(0, 2);
  for (const c of [tid, ...others]) editSeedDraft(c, { npc: c.npc + 3 });
  await saveSeedDrafts(page);
  const [mine, rest] = page === 'tid' ? [[tid], others] : [others, [tid]];
  expect(request.mock.calls).toEqual(mine.map((c) => ['config.saveSeed', { config: { ...c, npc: c.npc + 3 }, mode: 'update' }]));
  for (const c of mine) expect(byId(c.id).npc).toBe(c.npc + 3);
  for (const c of rest) expect(byId(c.id).npc).toBe(c.npc);
  expect(Object.keys(getState().seedDrafts).sort()).toEqual(rest.map((c) => c.id).sort());
});

it('保存途中又改了一次，后改的仍是草稿；写不进去时草稿不丢，也不接着写下一份', async () => {
  const [a, b] = list.filter((c) => c.kind === 'normal');
  editSeedDraft(a, { npc: 7 });
  request.mockImplementationOnce(async (_, { config }) => { editSeedDraft(a, { npc: 8 }); return config; });
  await saveSeedDrafts('hunt');
  expect(byId(a.id).npc).toBe(7);
  expect(withDraft(byId(a.id), getState().seedDrafts).npc).toBe(8);

  dropSeedDrafts(a.id);
  editSeedDraft(byId(a.id), { npc: 1 });
  editSeedDraft(b, { npc: 2 });
  const drafts = getState().seedDrafts;
  request.mockClear().mockRejectedValueOnce(new Error('磁盘已满'));
  await expect(saveSeedDrafts('hunt')).rejects.toThrow('磁盘已满');
  expect(request).toHaveBeenCalledTimes(1);
  expect(getState().seedDrafts).toEqual(drafts);
});

// SPEC-9C：和任务配置草稿一样，换了宿主就不带过去，同一宿主重连仍留着。
it('换宿主时丢掉旧宿主的草稿，同一宿主重连时留着', () => {
  const same = { request, subscribe: () => () => {} };
  connectBackend(same);
  editSeedDraft(byId(list[0].id), { npc: 7 });
  const drafts = getState().seedDrafts;
  connectBackend(same);
  expect(getState().seedDrafts).toBe(drafts);
  disconnect = connectBackend({ request, subscribe: () => () => {} });
  expect(getState().seedDrafts).toEqual({});
});

it('刚重连、列表还没读回来时保存，草稿照样写进文件', async () => {
  const a = list.find((c) => c.kind === 'normal')!;
  editSeedDraft(a, { npc: 7 });
  setState(() => ({ seedConfigs: [] }));
  request.mockImplementationOnce(async () => structuredClone(list));
  await saveSeedDrafts('hunt');
  expect(request.mock.calls).toEqual([['config.listSeed', {}], ['config.saveSeed', { config: { ...a, npc: 7 }, mode: 'update' }]]);
  expect(getState().seedDrafts).toEqual({});
  expect(byId(a.id).npc).toBe(7);
});

// SPEC-03/15：开始时只写这次要用的几份。原反例：换下来的那份没填好，却挡住了开始；没选中的草稿也被写进文件。
const CASES = [-1, NaN, Infinity].flatMap((timeDelay) => [[true, true], [true, false], [false, true], [false, false]].map(([useGood, useBad]) => ({ timeDelay, useGood, useBad })));
it.each(CASES)('时间延迟 $timeDelay：本次用到填好的 $useGood、没填好的 $useBad', async ({ timeDelay, useGood, useBad }) => {
  const [good, bad] = list.filter((c) => c.kind === 'normal');
  editSeedDraft(good, { npc: 7 });
  editSeedDraft(bad, { advanced: { ...bad.advanced, timeDelay } });
  expect(badSeedDrafts(getState().seedDrafts)).toEqual([bad.id]);
  const drafts = getState().seedDrafts, start = saveSeedDrafts('hunt', [useGood && good.id, useBad && bad.id].filter((id): id is string => !!id));
  if (useBad) await expect(start).rejects.toThrow(`${bad.id.replace('.json', '')} 的时间延迟要填 0 或更大的秒数`);
  else await start;
  // 用到的里面有没填好的就一份都不写；否则写了的才不再是草稿，没用到的原样留着。
  const wrote = useGood && !useBad;
  expect(request.mock.calls.map(([, { config }]) => config.id)).toEqual(wrote ? [good.id] : []);
  expect(getState().seedDrafts).toEqual(wrote ? { [bad.id]: drafts[bad.id] } : drafts);
  // 主动保存写得进去的都写，没填好的留着并报出来。
  request.mockClear();
  expect(await saveSeedDrafts('hunt')).toEqual([bad.id]);
  expect(request.mock.calls.map(([, { config }]) => config.id)).toEqual(wrote ? [] : [good.id]);
  expect(getState().seedDrafts).toEqual({ [bad.id]: drafts[bad.id] });
});

// SPEC-9C：原反例：后端会话在同一拍里重建并重新连上，页面看到的连接状态没变过，列表一直空着，写回时把草稿当成已删除的配置丢掉。
it.each([false, true])('会话重建时草稿留着，会话号前进，旧会话的列表回执不再写入 重建前已在读=$0', async (reading) => {
  let emit!: (event: BackendEvent) => void;
  const waiting: Array<(value: SeedConfig[]) => void> = [];
  request.mockImplementation((command: string, payload: { config: SeedConfig }) => command === 'config.listSeed' ? new Promise((resolve) => { waiting.push(resolve); }) : Promise.resolve(structuredClone(payload?.config)));
  disconnect = connectBackend({ request, subscribe: (listener) => { emit = listener; return () => {}; } });
  setState(() => ({ connected: true, seedConfigs: structuredClone(list) }));
  const a = byId(list.find((c) => c.kind === 'normal')!.id), session = getState().session;
  editSeedDraft(a, { npc: 7 });
  const old = reading ? refreshSeedConfigs() : undefined;
  emit({ type: 'sync.reset' } as BackendEvent);
  expect(getState().session).toBe(session + 1);
  expect(getState().seedConfigs).toEqual([]);
  const saved = saveSeedDrafts('hunt', [a.id]);
  // 新会话另发一次读取，不等旧会话那一份。
  expect(waiting).toHaveLength(reading ? 2 : 1);
  if (old) { waiting[0]([{ ...a, npc: 99 }]); await old; expect(getState().seedConfigs).toEqual([]); }
  waiting.at(-1)!(structuredClone(list));
  await saved;
  expect(request).toHaveBeenLastCalledWith('config.saveSeed', { config: { ...a, npc: 7 }, mode: 'update' });
  expect(getState().seedDrafts).toEqual({});
});

// SPEC-03/15：原反例：从启动检查的「去补齐」打开弹窗时看不到页面上改过的参数，保存后又把它们丢掉。
it.each((['edit', 'create'] as const).flatMap((mode) => [false, true].map((again) => ({ mode, again }))))('弹窗 $mode 带着页面上改过的参数打开，存进去后不再是草稿，途中又改过 $again', async ({ mode, again }) => {
  const [a, other] = list.filter((c) => c.kind === 'normal');
  editSeedDraft(a, { npc: 7 });
  editSeedDraft(other, { npc: 5 });
  await beginSeedEdit(mode, a.id);
  expect(getState().seedEdit!.cfg.npc).toBe(7);
  updateSeedEdit({ threshold: 0.42 });
  let accept!: () => void;
  request.mockImplementation((command: string, payload: { config: SeedConfig }) => command === 'config.saveSeed' ? new Promise((resolve) => { accept = () => resolve(structuredClone(payload.config)); }) : Promise.resolve());
  const saved = saveSeedEdit();
  if (again) editSeedDraft(byId(a.id), { npc: 8 });
  accept();
  const id = (await saved)!;
  expect(byId(id)).toMatchObject({ npc: 7, threshold: 0.42 });
  if (mode === 'create') { expect(id).not.toBe(a.id); expect(byId(a.id)).toEqual(a); }
  expect(Object.keys(getState().seedDrafts).sort()).toEqual([...(again ? [a.id] : []), other.id].sort());
  if (again) expect(withDraft(byId(a.id), getState().seedDrafts).npc).toBe(8);
});
