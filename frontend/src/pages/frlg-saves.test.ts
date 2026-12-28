import { act, createElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { Backend, FrlgPlanRequest, FrlgSave, FrlgSaves } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import {
  defaultFrlgSaves, frlgGameKey, frlgGameLabel, frlgGameParts, frlgSaveError, frlgSavesError, newFrlgSave, normalizeFrlgSaves,
  type FrlgConsole, type FrlgLanguage, type FrlgVersion,
} from '../lib/frlg-saves';
import { sampleFrlgOptions, sampleFrlgPlan } from '../sample/frlg';
import { connectBackend, getState, saveFrlgSaves, setState } from '../store';
import { FrlgPage } from './Frlg';
import { frlgFilterParts, frlgTargetOptions, parseTargetValue } from './FrlgTarget';

const GAMES = sampleFrlgOptions().games;
const entry = (id: string, name: string, game: string, tid = 1, sid = 2): FrlgSave => ({ id, name, game, tid, sid });

describe('火红叶绿存档：游戏键与校验', () => {
  it('性质：版本、语言、机型的全部 8 种组合都能组合成后端支持的键并原样拆回', () => {
    const keys = new Set<string>();
    for (const version of ['FR', 'LG'] as FrlgVersion[]) {
      for (const language of ['en', 'ja'] as FrlgLanguage[]) {
        for (const console of ['nx', 'nx2'] as FrlgConsole[]) {
          const key = frlgGameKey({ version, language, console });
          expect(GAMES).toContain(key);
          expect(frlgGameParts(key)).toEqual({ version, language, console });
          keys.add(key);
        }
      }
    }
    expect([...keys].sort()).toEqual([...GAMES].sort());
    expect(frlgGameParts('emerald')).toBeNull();
    expect(frlgGameLabel('lg_jpn_nx2')).toBe('叶绿日文版，Switch 2');
  });

  // 与 Rust `frlg_saves_replace_whole_list_and_reject_invalid_without_writing` 使用同一组反例，两端结论一致。
  it('与网关相同的反例都被拒绝，合法列表通过', () => {
    const ok: FrlgSaves = { active: 'b', saves: [entry('a', '火红', 'fr_nx'), entry('b', '叶绿日版', 'lg_jpn_nx2')] };
    expect(frlgSavesError(ok, GAMES)).toBeNull();
    const invalid: FrlgSaves[] = [
      { active: 'a', saves: [] },
      { active: '0', saves: Array.from({ length: 21 }, (_, i) => entry(String(i), 'x', 'fr_nx')) },
      { active: 'x', saves: [entry('a', '火红', 'fr_nx')] },
      { active: 'a', saves: [entry('a', '火红', 'emerald')] },
      { active: 'a', saves: [entry('a', '  ', 'fr_nx')] },
      { active: 'a', saves: [entry('a', '长'.repeat(21), 'fr_nx')] },
      { active: 'a', saves: [entry('a', '1', 'fr_nx'), entry(' a ', '2', 'lg_nx')] },
      { active: 'a', saves: [entry('a', '火红', 'fr_nx', 65536)] },
      { active: 'a', saves: [entry('a', '火红', 'fr_nx', 1.5)] },
      { active: 'a', saves: [entry('a', '火红', 'fr_nx', -1)] },
    ];
    for (const bad of invalid) expect(frlgSavesError(bad, GAMES), JSON.stringify(bad)).not.toBeNull();
  });

  it('保存前去除名称与编号的首尾空白，并只保留已知字段', () => {
    const raw = { active: ' a ', saves: [{ ...entry(' a', ' 火红 ', 'fr_nx'), extra: 1 } as FrlgSave] };
    expect(normalizeFrlgSaves(raw)).toEqual({ active: 'a', saves: [entry('a', '火红', 'fr_nx')] });
  });

  it('设置里没有存档时，缺省存档沿用上次请求的游戏与 ID；无效值退回第一个支持的游戏和 0', () => {
    expect(defaultFrlgSaves({ game: 'lg_nx2', tid: 7, sid: 8 }, GAMES)).toEqual({ active: '1', saves: [entry('1', '存档 1', 'lg_nx2', 7, 8)] });
    expect(defaultFrlgSaves({ game: 'emerald', tid: 70000, sid: -1 }, GAMES).saves[0]).toMatchObject({ game: GAMES[0], tid: 0, sid: 0 });
    expect(defaultFrlgSaves(undefined, GAMES).saves[0]).toMatchObject({ game: GAMES[0], tid: 0, sid: 0 });
  });

  it('性质：连续新增存档时编号与名称都不重复，新存档沿用当前存档的游戏与 ID，整表始终合法', () => {
    let list: FrlgSaves = { active: '2', saves: [entry('2', '存档 1', 'lg_jpn_nx', 9, 10)] };
    for (let i = 0; i < 19; i++) {
      const next = newFrlgSave(list);
      expect(next).toMatchObject({ game: 'lg_jpn_nx', tid: 9, sid: 10 });
      expect(frlgSaveError(next, GAMES)).toBeNull();
      list = { ...list, saves: [...list.saves, next] };
      expect(new Set(list.saves.map((s) => s.id)).size).toBe(list.saves.length);
      expect(new Set(list.saves.map((s) => s.name)).size).toBe(list.saves.length);
      expect(frlgSavesError(list, GAMES)).toBeNull();
    }
    expect(frlgSavesError({ ...list, saves: [...list.saves, newFrlgSave(list)] }, GAMES)).toContain('1 至 20');
  });
});

describe('火红叶绿目标卡', () => {
  const options = sampleFrlgOptions();

  it('性质：两个版本的定点与各地点的野生候选值都唯一，拆回的类别与宝可梦在目录里存在', () => {
    for (const ver of ['fr', 'lg'] as const) {
      const statics = frlgTargetOptions(options, ver, false, '');
      expect(new Set(statics.map((o) => o.value)).size).toBe(statics.length);
      for (const option of statics) {
        const { category, pokemon } = parseTargetValue(option.value);
        expect(options.statics[ver][category]).toContain(pokemon);
      }
      for (const location of new Set(options.wild[ver].map((row) => row.location))) {
        const wild = frlgTargetOptions(options, ver, true, location);
        expect(new Set(wild.map((o) => o.value)).size).toBe(wild.length);
        for (const option of wild) {
          const { category, pokemon } = parseTargetValue(option.value);
          const row = options.wild[ver].find((r) => r.location === location && r.category === category);
          expect(row?.species.map((id) => options.species[id])).toContain(pokemon);
        }
      }
    }
  });

  it('条件摘要：异色总在第一项，其余只列限定的项；个体值按项写出范围', () => {
    const base: FrlgPlanRequest = {
      game: 'fr_nx', tid: 0, sid: 0, method: 'Static 1', category: 'Legend', location: '', pokemon: 'Mewtwo', maxAdvances: 1, minAdvances: 0,
      ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31], shiny: 'Any', nature: 'Any', gender: 'Any', ability: 'Any', hiddenType: 'Any',
    };
    expect(frlgFilterParts(base, {}, {})).toEqual([{ k: 'shiny', label: '异色', text: '异色不限' }]);
    const parts = frlgFilterParts({ ...base, shiny: 'Square', nature: 'Timid', ivMin: [31, 0, 0, 20, 0, 0], ivMax: [31, 30, 31, 31, 31, 31], hiddenType: 'Ice' }, { Timid: '胆小' }, {});
    expect(parts.map((p) => p.text)).toEqual(['方闪', '胆小', 'HP 31，攻 ≤30，特攻 ≥20', '冰']);
  });
});

describe('火红叶绿页面按当前存档搜索', () => {
  it('搜索请求的游戏与 ID 取自当前存档；切换存档后旧方案作废，下次搜索用新存档，仍存在的目标保留', async () => {
    const initial = getState();
    const options = sampleFrlgOptions();
    let settings: Record<string, unknown> = {
      saves: { active: 'lg', saves: [entry('lg', '叶绿', 'lg_nx2', 111, 222), entry('fr', '火红', 'fr_nx', 5, 6)] },
    };
    const plans: FrlgPlanRequest[] = [];
    const backendRequest = vi.fn((command: string, payload?: unknown) => {
      if (command === 'frlg.options') return Promise.resolve(options);
      if (command === 'frlg.targets') return Promise.resolve([]);
      if (command === 'frlg.settings') return Promise.resolve(settings);
      if (command === 'frlg.saveSettings') {
        settings = { ...settings, ...(payload as { settings: Record<string, unknown> }).settings };
        return Promise.resolve(null);
      }
      if (command === 'frlg.plan') {
        const req = (payload as { request: FrlgPlanRequest }).request;
        plans.push(req);
        return Promise.resolve(sampleFrlgPlan(req, plans.length));
      }
      return Promise.resolve({});
    });
    const { root, nodes, dispatch } = mountSurface();
    const disconnect = connectBackend({ request: backendRequest, subscribe: () => () => {} } as unknown as Backend);
    const attached = (node: HTMLElement) => {
      let cur: ParentNode | null | undefined = node;
      while (cur && cur.parentNode) cur = cur.parentNode;
      return cur?.parentNode !== null;
    };
    const find = (id: string) => nodes.filter((n) => n.getAttribute('data-testid') === id && attached(n)).at(-1);
    try {
      setState(() => ({ connected: true }));
      await act(async () => root.render(createElement(FrlgPage)));
      await act(async () => { dispatch(find('frlg-plan')!, 'click'); });
      expect(plans.at(-1)).toMatchObject({ game: 'lg_nx2', tid: 111, sid: 222, pokemon: 'Mewtwo' });
      expect(find('frlg-result')).toBeTruthy();

      await act(async () => { await saveFrlgSaves({ ...(settings.saves as FrlgSaves), active: 'fr' }); });
      expect(find('frlg-result')).toBeFalsy();
      await act(async () => { dispatch(find('frlg-plan')!, 'click'); });
      expect(plans.at(-1)).toMatchObject({ game: 'fr_nx', tid: 5, sid: 6, pokemon: 'Mewtwo' });
      expect((settings.saves as FrlgSaves).active).toBe('fr');
    } finally {
      await act(async () => root.render(null));
      disconnect();
      setState(() => initial);
    }
  });
});
