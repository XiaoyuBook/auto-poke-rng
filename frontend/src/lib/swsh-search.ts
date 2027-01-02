/**
 * 剑盾搜索表单：缺省值、提交前的检查、写成请求和写成文字。
 * 表单保留当前类型用不到的内容（切换类型再切回来还在），写成请求时才去掉。
 */
import type { SwshArea, SwshFilter, SwshForm, SwshKind, SwshOptions, SwshSave, SwshSearchRequest, SwshSettings, SwshVersion } from '../contract/types';
import { STATS_SHORT } from '../data/game';
import { fmtFrames, fmtInt } from './format';

export interface SwshDraft { seed0: string; seed1: string; form: SwshForm }
/** 清单里的各项，按玩家填写的先后。 */
export type SwshTopic = 'target' | 'lead' | 'before' | 'range' | 'filter';

export const KINDS: ReadonlyArray<{ v: SwshKind; l: string; note: string }> = [
  { v: 'static', l: '定点', note: '固定出现在某一处、看得到模样的宝可梦。' },
  { v: 'symbol', l: '明雷', note: '在旷野里走动、看得到模样的宝可梦。' },
  { v: 'hidden', l: '暗雷', note: '草丛里冒出感叹号、看不到模样的宝可梦。' },
  { v: 'fishing', l: '钓鱼', note: '在水面的钓点抛竿遇到的宝可梦。' },
];
export const kindLabel = (kind: SwshKind) => KINDS.find((item) => item.v === kind)!.l;

const NO_FILTER: SwshFilter = {
  shiny: [], brilliant: null, nature: null, rareEc: false, heights: [], marks: [],
  ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31], ivOr: [false, false, false, false, false, false], maxStep: null,
};
/** 缺省为闪光、关一次菜单、从 Seed 起找 10 万帧。区域、天气和宝可梦由玩家选。 */
const DEFAULT_FORM: SwshForm = {
  kind: 'static', area: null, weather: null, species: null, lead: null, recommended: [null, null, null, null], kos: 0,
  menuClose: true, npcs: 0, holding: false, rain: false, rainTicks: 0, fly: false, flyAreaLoad: 0, flyNpcs: 0,
  start: 0, count: 100_000, filter: { ...NO_FILTER, shiny: ['star', 'square'] },
};

/** 页面初次打开时的内容：设置里有就沿用上次搜索的。 */
export const draftOf = (settings: SwshSettings): SwshDraft =>
  ({ seed0: settings.anchor?.seed0 ?? '', seed1: settings.anchor?.seed1 ?? '', form: settings.search ?? DEFAULT_FORM });

// ───────── 适用范围 ─────────
/** 有没有气场。打倒数只通过气场起作用，适用范围相同。 */
export const hasAura = (kind: SwshKind) => kind === 'symbol' || kind === 'fishing';
export const isRaining = (weather: string | null) => weather === 'Raining' || weather === 'Thunderstorm';
/** 队首特性对当前类型没有作用时按没有处理。 */
export const leadOf = (options: SwshOptions, form: SwshForm) => options.leads.find((lead) => lead.key === form.lead && lead.kinds.includes(form.kind));
/** 队首同步时性格与队首相同，后端不给出具体是哪一种，不能按性格筛选。 */
export const syncing = (options: SwshOptions, form: SwshForm) => leadOf(options, form)?.key === 'Synchronize';
/** 这种遭遇和天气下会不会出现这种证章。 */
export const markPossible = (form: Pick<SwshForm, 'kind' | 'weather'>, mark: string) =>
  (mark !== 'Fishing' || form.kind === 'fishing') && (mark !== 'Weather' || form.weather !== 'Normal Weather');
/** 推住方向时主角不取随机数，再没有 NPC，关菜单就不推进。 */
export const closeIsFree = (form: Pick<SwshForm, 'menuClose' | 'holding' | 'npcs'>) => form.menuClose && form.holding && form.npcs === 0;

const areaOf = (options: SwshOptions, version: SwshVersion, form: SwshForm) => options.areas[version][form.kind].find((area) => area.key === form.area);
const tableIn = (area: SwshArea | undefined, weather: string | null) => area?.tables.find((table) => table.weather === weather);
/** 当前区域与天气下会遇到哪些宝可梦。没选好时为空。 */
export const tableOf = (options: SwshOptions, version: SwshVersion, form: SwshForm) => tableIn(areaOf(options, version, form), form.weather);
/** 当前区域会出现的天气。 */
export const weathersOf = (options: SwshOptions, version: SwshVersion, form: SwshForm) => areaOf(options, version, form)?.tables.map((table) => table.weather) ?? [];

/** 改了类型、区域或天气之后，只剩一种选择的直接填上，其余保留原样；不再适用的由 `problemsOf` 指出。 */
export function settle(options: SwshOptions, version: SwshVersion, form: SwshForm): SwshForm {
  const area = areaOf(options, version, form);
  const weather = area?.tables.length === 1 ? area.tables[0].weather : form.weather;
  const table = tableIn(area, weather);
  const species = form.kind === 'static' && table?.species.length === 1 ? table.species[0] : form.species;
  return { ...form, weather, species };
}

// ───────── 名称 ─────────
const nameIn = (list: ReadonlyArray<{ key: string; name: string }>, key: string | null) => list.find((item) => item.key === key)?.name ?? key ?? '';
export const speciesName = (options: SwshOptions, key: string | null) => nameIn(options.species, key);
export const weatherName = (options: SwshOptions, key: string | null) => nameIn(options.weathers, key);
/** 区域名。选中的区域可能只在另一种类型或另一个版本里有，所以全部查一遍。 */
export function areaName(options: SwshOptions, key: string | null) {
  for (const byKind of Object.values(options.areas)) for (const areas of Object.values(byKind)) {
    const found = areas.find((area) => area.key === key);
    if (found) return found.name;
  }
  return key ?? '';
}
const gameName = (version: SwshVersion) => (version === 'SW' ? '《剑》' : '《盾》');

// ───────── 检查 ─────────
const SEED = /^[0-9A-F]{16}$/;
/** 手动填的 Seed 必须写全 16 位：少一位多半是漏抄，补零会得到另一个 Seed。 */
export const seedOk = (word: string) => SEED.test(word);
/** Seed 的问题，没有问题返回空串。 */
export function seedProblem({ seed0, seed1 }: Pick<SwshDraft, 'seed0' | 'seed1'>) {
  if (!seed0 || !seed1) return !seed0 && !seed1 ? '尚未填写 Seed' : `尚未填写 Seed${seed0 ? 1 : 0}`;
  for (const [i, word] of [seed0, seed1].entries()) if (!seedOk(word)) return `Seed${i} 须为 16 位十六进制数`;
  return /^0+$/.test(seed0 + seed1) ? 'Seed0 与 Seed1 不能都是 0' : '';
}

/**
 * 各项里不能搜索的原因，没有问题的不出现。后端也会拒绝这些条件，在这里先说清楚是哪一项。
 */
export function problemsOf(options: SwshOptions, version: SwshVersion, form: SwshForm): Partial<Record<SwshTopic, string>> {
  const out: Partial<Record<SwshTopic, string>> = {};
  const kind = kindLabel(form.kind), area = areaOf(options, version, form), table = tableIn(area, form.weather);
  const species = speciesName(options, form.species);
  if (!form.area) out.target = '尚未选择区域';
  else if (!area) out.target = `${gameName(version)}里${areaName(options, form.area)}没有${kind}宝可梦`;
  else if (!form.weather) out.target = '尚未选择天气';
  else if (!table) out.target = `${area.name}在${weatherName(options, form.weather)}时没有${kind}宝可梦`;
  else if (form.kind === 'static' && !form.species) out.target = '尚未选择宝可梦';
  else if (form.species && !table.species.includes(form.species)) out.target = `${area.name}在${weatherName(options, form.weather)}时没有${species}`;
  const { npcs, ticks, advances } = options.limits;
  const whole = (value: number, min: number, max: number) => Number.isInteger(value) && value >= min && value <= max;
  if (!whole(form.npcs, 0, npcs) || !whole(form.flyNpcs, 0, npcs) || !whole(form.rainTicks, 0, ticks) || !whole(form.flyAreaLoad, 0, ticks)) out.before = '数值超出范围';
  if (!whole(form.start, 0, advances)) out.range = `起点须为 0 至 ${fmtInt(advances)}`;
  else if (!whole(form.count, 1, advances)) out.range = `帧数须为 1 至 ${fmtInt(advances)}`;
  const { ivMin, ivMax, ivOr } = form.filter, wrong = STATS_SHORT.findIndex((_, i) => !ivOr[i] && ivMin[i] > ivMax[i]);
  if (wrong >= 0) out.filter = `${STATS_SHORT[wrong]}个体值的下限高于上限`;
  return out;
}

/** SPEC-SWSH：锁闪的宝可梦照常受闪光筛选约束。只勾闪光注定没有结果，搜索前先提醒，但不拦。 */
export function shinyLocked(options: SwshOptions, version: SwshVersion, form: SwshForm) {
  const { shiny } = form.filter;
  return form.kind === 'static' && !!form.species && shiny.length > 0 && !shiny.includes('none')
    && !!tableOf(options, version, form)?.shinyLocked.includes(form.species);
}

// ───────── 请求 ─────────
/** 把表单写成请求，去掉对当前遭遇不起作用的内容。调用前 `problemsOf` 与 `seedProblem` 都没有问题。 */
export function requestOf(options: SwshOptions, { seed0, seed1, form }: SwshDraft, save: SwshSave): SwshSearchRequest {
  const { version, tid, sid, shinyCharm, markCharm } = save, { kind } = form, f = form.filter;
  return {
    seed0, seed1, start: form.start, count: form.count,
    profile: { version, tid, sid, shinyCharm, markCharm },
    kind, area: form.area ?? '', weather: form.weather ?? '', species: form.species,
    lead: leadOf(options, form)?.key ?? null,
    recommended: kind === 'static' ? [null, null, null, null] : form.recommended,
    kos: hasAura(kind) ? form.kos : 0,
    menuClose: form.menuClose ? { npcs: form.npcs, holding: form.holding } : null,
    rain: form.rain && isRaining(form.weather) ? { ticks: form.rainTicks } : null,
    fly: form.fly ? { areaLoad: form.flyAreaLoad, npcs: form.flyNpcs } : null,
    filter: {
      ...f,
      brilliant: hasAura(kind) ? f.brilliant : null,
      nature: syncing(options, form) ? null : f.nature,
      marks: f.marks.filter((mark) => markPossible(form, mark)),
      maxStep: kind === 'hidden' ? f.maxStep : null,
    },
  };
}

// ───────── 写成文字 ─────────
type Where = Pick<SwshSearchRequest, 'kind' | 'species'> & { area: string | null; weather: string | null };
/** 「明雷，起伏原野（晴天），暴鲤龙」的各段。 */
export function targetParts(options: SwshOptions, { kind, area, weather, species }: Where): string[] {
  return [kindLabel(kind), area ? `${areaName(options, area)}${weather ? `（${weatherName(options, weather)}）` : ''}` : '', species ? speciesName(options, species) : ''].filter(Boolean);
}
export function leadParts(options: SwshOptions, request: SwshSearchRequest): string[] {
  const shown = request.recommended.filter(Boolean).length;
  return [request.lead ? options.leads.find((lead) => lead.key === request.lead)!.name : '没有特性影响', shown ? `图鉴推荐 ${shown} 只` : '', request.kos ? `打倒 ${fmtInt(request.kos)} 只` : ''].filter(Boolean);
}
export function beforeParts({ menuClose, rain, fly }: SwshSearchRequest): string[] {
  const parts = [
    menuClose && `关菜单（NPC ${menuClose.npcs}${menuClose.holding ? '，推住方向' : ''}）`,
    fly && '飞行', rain && '计入雨点',
  ].filter((part): part is string => !!part);
  return parts.length ? parts : ['直接遇敌'];
}
export const rangeParts = (form: Pick<SwshForm, 'start' | 'count'>) => [`从 ${fmtInt(form.start)} 起`, `找 ${fmtFrames(form.count)}`];

/** 异色的几种选法。筛选值是集合，界面只给这几种有意义的。 */
export const SHINY_CHOICES: ReadonlyArray<{ v: string; l: string; set: SwshFilter['shiny'] }> = [
  { v: 'any', l: '不限', set: [] }, { v: 'either', l: '闪光', set: ['star', 'square'] }, { v: 'star', l: '星闪', set: ['star'] },
  { v: 'square', l: '方闪', set: ['square'] }, { v: 'none', l: '非闪', set: ['none'] },
];
/** 列表之外的组合（设置文件里可能有）归入不限以外的最近一项时会误导，所以找不到时返回 undefined。 */
export const shinyChoice = (shiny: SwshFilter['shiny']) => SHINY_CHOICES.find(({ set }) => set.length === shiny.length && set.every((key) => shiny.includes(key)));

/** 一项个体值条件。不限时返回空串。 */
function ivText(min: number, max: number, either: boolean) {
  if (either) return min === max ? `${min}` : `${min} 或 ${max}`;
  if (min <= 0 && max >= 31) return '';
  if (min === max) return `${min}`;
  return max >= 31 ? `≥${min}` : min <= 0 ? `≤${max}` : `${min}–${max}`;
}
export function filterParts(options: SwshOptions, f: SwshFilter): string[] {
  const names = (keys: string[], list: ReadonlyArray<{ key: string; name: string }>, unit: string) => (keys.length > 2 ? `${keys.length} ${unit}` : keys.map((key) => (key === 'none' ? '无证章' : nameIn(list, key))).join('或'));
  const ivs = STATS_SHORT.map((name, i) => [name, ivText(f.ivMin[i], f.ivMax[i], f.ivOr[i])]).filter(([, text]) => text);
  const same = ivs.length === 6 && ivs.every(([, text]) => text === ivs[0][1]);
  return [
    f.shiny.length ? shinyChoice(f.shiny)?.l ?? '异色另有限定' : '',
    f.nature ? nameIn(options.natures, f.nature) : '',
    f.brilliant === null ? '' : f.brilliant ? '有气场' : '无气场',
    f.marks.length ? names(f.marks, options.marks, '种证章') : '',
    f.heights.length ? `体型 ${f.heights.length > 2 ? `${f.heights.length} 档` : f.heights.join('或')}` : '',
    f.rareEc ? '稀有 EC' : '',
    f.maxStep ? `${f.maxStep} 步内` : '',
    same ? `个体值全 ${ivs[0][1]}` : ivs.length ? `个体值 ${ivs.map(([name, text]) => `${name} ${text}`).join('、')}` : '',
  ].filter(Boolean);
}
