import { describe, expect, it } from 'vitest';
import type { SwshForm, SwshKind, SwshSave } from '../contract/types';
import { SAMPLE_SWSH_OPTIONS as options, sampleMenuClose } from '../sample/swsh';
import {
  beforeParts, closeIsFree, draftOf, filterParts, KINDS, leadParts, markPossible, problemsOf, requestOf, seedProblem, settle, SHINY_CHOICES, shinyChoice, shinyLocked, tableOf, targetParts,
} from './swsh-search';

const SEED = { seed0: '0123456789ABCDEF', seed1: 'FEDCBA9876543210' };
const SAVE: SwshSave = { id: '1', name: '存档 1', version: 'SW', tid: 12345, sid: 54321, shinyCharm: true, markCharm: false };
const base = draftOf({}).form;
const form = (patch: Partial<SwshForm> = {}): SwshForm => ({ ...base, area: "Giant's Seat", weather: 'Overcast', species: 'Bronzong', ...patch });
const wild = (kind: SwshKind, patch: Partial<SwshForm> = {}) => form({ kind, area: 'Bridge Field', weather: 'Raining', species: null, ...patch });
/** 各种类型用得到和用不到的项都填上。 */
const full = (kind: SwshKind, patch: Partial<SwshForm> = {}) => ({
  ...(kind === 'static' ? form({ weather: 'Raining' }) : wild(kind)), lead: 'Synchronize', recommended: [options.recommendable[0], null, null, null], kos: 500, rain: true, rainTicks: 12, fly: true, flyAreaLoad: 3, flyNpcs: 2,
  filter: { ...base.filter, brilliant: true, nature: 'Adamant', marks: ['none', 'Fishing', 'Weather'], maxStep: 2 }, ...patch,
} satisfies SwshForm);
const ask = (value: SwshForm) => requestOf(options, { ...SEED, form: value }, SAVE);

describe('剑盾搜索表单', () => {
  it('Seed 必须写全 16 位，不能全零，也不补零', () => {
    expect(seedProblem(SEED)).toBe('');
    expect(seedProblem({ seed0: '', seed1: '' })).toBe('尚未填写 Seed');
    expect(seedProblem({ ...SEED, seed1: '' })).toBe('尚未填写 Seed1');
    expect(seedProblem({ seed0: '', seed1: SEED.seed1 })).toBe('尚未填写 Seed0');
    expect(seedProblem({ ...SEED, seed1: '123' })).toBe('Seed1 须为 16 位十六进制数');
    expect(seedProblem({ seed0: '0'.repeat(16), seed1: '0'.repeat(16) })).toBe('Seed0 与 Seed1 不能都是 0');
    expect(seedProblem({ seed0: '0'.repeat(16), seed1: SEED.seed1 })).toBe('');
  });

  it('搜索前逐项指出不成立的前提', () => {
    const wrong = (patch: Partial<SwshForm>, version: 'SW' | 'SH' = 'SW') => problemsOf(options, version, form(patch));
    expect(wrong({})).toEqual({});
    expect(wrong({ area: null }).target).toBe('尚未选择区域');
    expect(wrong({ weather: null }).target).toBe('尚未选择天气');
    expect(wrong({ species: null }).target).toBe('尚未选择宝可梦');
    expect(wrong({ area: 'Frostpoint Field', weather: 'Sandstorm', species: 'Articuno-1' }).target).toBe('冰点雪原在沙暴时没有定点宝可梦');
    expect(wrong({ area: 'Rolling Fields' }).target).toBe('《剑》里煦丽草原没有定点宝可梦');
    expect(wrong({ weather: 'Thunderstorm', species: 'Articuno-1' }).target).toContain('没有');
    expect(wrong({ npcs: 256 }).before).toBe('数值超出范围');
    expect(wrong({ count: 0 }).range).toContain('帧数');
    expect(wrong({ start: 1_000_000_001 }).range).toContain('起点');
    const filter = { ...base.filter, ivMin: [0, 20, 0, 0, 0, 0], ivMax: [31, 10, 31, 31, 31, 31] };
    expect(wrong({ filter }).filter).toBe('攻个体值的下限高于上限');
    // 「或」只取两端的数，先后不论。
    expect(wrong({ filter: { ...filter, ivOr: [false, true, false, false, false, false] } })).toEqual({});
    expect(problemsOf(options, 'SW', wild('symbol'))).toEqual({});
  });

  it('请求里去掉对当前类型不起作用的内容，表单本身保留', () => {
    for (const { v: kind } of KINDS) {
      const value = full(kind), before = structuredClone(value), request = ask(value), aura = kind === 'symbol' || kind === 'fishing';
      expect(value, kind).toEqual(before);
      expect(request.profile).toEqual({ version: 'SW', tid: 12345, sid: 54321, shinyCharm: true, markCharm: false });
      expect(request.kos, kind).toBe(aura ? 500 : 0);
      expect(request.filter.brilliant, kind).toBe(aura ? true : null);
      expect(request.filter.maxStep, kind).toBe(kind === 'hidden' ? 2 : null);
      expect(request.recommended[0], kind).toBe(kind === 'static' ? null : options.recommendable[0]);
      expect(request.filter.marks, kind).toEqual(kind === 'fishing' ? ['none', 'Fishing', 'Weather'] : ['none', 'Weather']);
      expect(request.filter.nature, kind).toBeNull();
      expect(request.rain, kind).toEqual({ ticks: 12 });
      expect(request.fly, kind).toEqual({ areaLoad: 3, npcs: 2 });
    }
    expect(ask(full('static', { lead: 'Magnet Pull' })).lead).toBeNull();
    expect(ask(full('static', { lead: null })).filter.nature).toBe('Adamant');
    expect(ask(full('static', { weather: 'Normal Weather' }))).toMatchObject({ rain: null, filter: { marks: ['none'] } });
    expect(ask(form({ menuClose: false, npcs: 5 })).menuClose).toBeNull();
    expect(ask(form({ npcs: 5, holding: true })).menuClose).toEqual({ npcs: 5, holding: true });
  });

  it('推住方向且没有 NPC 时关菜单不消耗推进，其余情况都要计算', () => {
    expect(closeIsFree({ menuClose: true, holding: true, npcs: 0 })).toBe(true);
    for (const patch of [{ menuClose: false }, { holding: false }, { npcs: 1 }]) expect(closeIsFree({ menuClose: true, holding: true, npcs: 0, ...patch })).toBe(false);
  });

  // SPEC-SWSH：锁闪的宝可梦照常受闪光筛选约束，搜索前提醒但不拦。
  it('只找闪光而宝可梦锁闪时提醒，仍可搜索', () => {
    const bird = (shiny: SwshForm['filter']['shiny']) => form({ area: 'Frostpoint Field', weather: 'Snowing', species: 'Articuno-1', filter: { ...base.filter, shiny } });
    for (const { v, set } of SHINY_CHOICES) expect(shinyLocked(options, 'SW', bird(set)), v).toBe(['either', 'star', 'square'].includes(v));
    expect(problemsOf(options, 'SW', bird(['star', 'square']))).toEqual({});
    expect(shinyLocked(options, 'SW', form())).toBe(false);
  });

  it('只剩一种天气或一种宝可梦时直接填上，其余保留玩家选的', () => {
    expect(settle(options, 'SW', form({ area: 'Route 3', weather: null, species: null }))).toMatchObject({ weather: 'Normal Weather', species: 'Corvisquire' });
    expect(settle(options, 'SW', form())).toEqual(form());
    expect(settle(options, 'SW', wild('fishing', { area: 'Route 2', weather: null }))).toMatchObject({ weather: 'Normal Weather', species: null });
    expect(tableOf(options, 'SW', form({ weather: null }))).toBeUndefined();
  });

  it('摘要用玩家看得懂的说法', () => {
    expect(targetParts(options, form())).toEqual(['定点', '巨人凳岩（阴天）', '青铜钟']);
    const request = ask(full('symbol'));
    expect(leadParts(options, request)).toEqual(['同步', '图鉴推荐 1 只', '打倒 500 只']);
    expect(beforeParts(request)).toEqual(['关菜单（NPC 0）', '飞行', '计入雨点']);
    expect(beforeParts(ask(form({ menuClose: false })))).toEqual(['直接遇敌']);
    expect(filterParts(options, request.filter)).toEqual(['闪光', '有气场', '无证章或天气之证']);
    expect(filterParts(options, { ...base.filter, shiny: [], heights: ['XXXL'], ivMin: [31, 31, 31, 31, 31, 31] })).toEqual(['体型 XXXL', '个体值全 31']);
    expect(filterParts(options, { ...base.filter, shiny: [] })).toEqual([]);
    expect(shinyChoice(['square', 'star'])?.v).toBe('either');
    expect(shinyChoice(['none', 'star'])).toBeUndefined();
    expect(markPossible({ kind: 'hidden', weather: 'Raining' }, 'Fishing')).toBe(false);
  });
});

/** 与 `crates/bdsp_core_gateway/tests/swsh.rs` 的 `closing_the_menu_matches_the_kernel` 用同一组数，样例的公式跟着内核。 */
describe('样例后端的关菜单', () => {
  const close = { ...SEED, weather: 'Overcast', holding: false, npcs: 5, closes: 4, observed: 9 };
  it('消耗与内核一致，反推得到实测相符的 NPC 数', () => {
    expect(sampleMenuClose(close)).toEqual({ consumed: [8, 11, 7, 9], candidates: [6] });
    expect(sampleMenuClose({ ...close, holding: true, npcs: 0, observed: null })).toEqual({ consumed: [0, 0, 0, 0], candidates: null });
  });
});
