import { useMemo, useState, type ReactNode } from 'react';
import type { FrlgOptions, FrlgPlanRequest, FrlgTargets } from '../contract/types';
import { locationWhy, targetWhy } from '../lib/frlg-targets';
import { STATS_SHORT } from '../data/game';
import { NumInput, Seg, Sprite } from '../ui/common';
import { I } from '../ui/icons';
import { NATURE_HINT, SearchSelect, type SSOption } from '../ui/SearchSelect';
import { SpeciesPicker } from '../ui/SpeciesPicker';

/** 火红叶绿一键乱数的目标：遭遇方式、地点、精灵与条件，铺在舞台上改，改动立即写回搜索请求。 */

export const STATIC_LABEL: Record<string, string> = {
  Starter: '御三家', Fossil: '化石', Gift: '赠送', GameCorner: '游戏城', Stationary: '定点', Legend: '传说', Event: '配信', Roaming: '游走',
};
export const WILD_LABEL: Record<string, string> = {
  Grass: '草丛', Surfing: '冲浪', OldRod: '破旧钓竿', GoodRod: '好钓竿', SuperRod: '厉害钓竿', RockSmash: '碎岩',
};
/** 闪光筛选的简称，与珍钻复刻的条件组摘要用词一致。键为原版筛选值。 */
export const SHINY_FILTER_LABEL: Record<string, string> = { Any: '异色不限', Star: '星闪', Square: '方闪', 'Star/Square': '星闪或方闪' };
export const GENDER_LABEL: Record<string, string> = { Any: '不限', M: '雄', F: '雌', '-': '无性别' };
/** 觉醒力量属性的中文名，键为后端返回的英文名。 */
export const TYPE_LABEL: Record<string, string> = {
  Fighting: '格斗', Flying: '飞行', Poison: '毒', Ground: '地面', Rock: '岩石', Bug: '虫', Ghost: '幽灵', Steel: '钢',
  Fire: '火', Water: '水', Grass: '草', Electric: '电', Psychic: '超能力', Ice: '冰', Dragon: '龙', Dark: '恶',
};

/** 搜索方法是否属于野生遭遇；其余方法都是定点。 */
export const isWild = (method: string) => method.includes('Wild');

/** 选择器里一个目标的值：类别（定点类别或遇敌方式）与英文名，用 `|` 连接。 */
export const targetValue = (category: string, pokemon: string) => `${category}|${pokemon}`;
export function parseTargetValue(value: string): { category: string; pokemon: string } {
  const at = value.indexOf('|');
  return { category: value.slice(0, at), pokemon: value.slice(at + 1) };
}

/** 切换遭遇方式、地点或目标后要一起改的字段。换目标后特性与三节形态筛选不再适用，都恢复不限。 */
export type FrlgTargetPatch = Pick<FrlgPlanRequest, 'method' | 'location' | 'category' | 'pokemon' | 'ability' | 'dunsparceThreeSegment'>;
type Catalog = Pick<FrlgOptions, 'statics' | 'wild' | 'species'>;
const NO_TARGETS: FrlgTargets[] = [];
const RESET = { ability: 'Any', dunsparceThreeSegment: false } as const;

/** 切到定点时回到传说的第一只，切到野生时回到该版本第一个地点的第一只。能自动运行的优先，一个也没有时才取第一只。 */
export function frlgKindPatch(options: Catalog, ver: 'fr' | 'lg', kind: 'static' | 'wild', targets: FrlgTargets[] = []): FrlgTargetPatch {
  const usable = (category: string, location: string, pokemon: string) => !targetWhy(targets, { category, location, pokemon });
  if (kind === 'static') {
    const legends = options.statics[ver]?.Legend ?? [];
    const legend = legends.find((name) => usable('Legend', '', name));
    // 日版的传说都搜不了，落到第一个能选的类别。
    const other = legend === undefined ? Object.entries(options.statics[ver] ?? {}).flatMap(([category, names]) => names.map((pokemon) => ({ category, pokemon }))).find((t) => usable(t.category, '', t.pokemon)) : undefined;
    return { method: 'Static 1', location: '', category: 'Legend', pokemon: legend ?? legends[0] ?? '', ...other, ...RESET };
  }
  const rows = options.wild[ver] ?? [];
  const best = rows.find((item) => item.species.some((id) => usable(item.category, item.location, options.species[id] ?? '')));
  if (best) return { method: 'All Wild Methods', ...frlgLocationPatch(options, ver, best.location, targets) };
  const row = rows[0];
  return { method: 'All Wild Methods', location: row?.location ?? '', category: row?.category ?? 'Grass', pokemon: row ? options.species[row.species[0]] ?? '' : '', ...RESET };
}

/** 换野外地点时选中该地点的第一种遇敌方式与第一只，能自动运行的优先。 */
export function frlgLocationPatch(options: Catalog, ver: 'fr' | 'lg', location: string, targets: FrlgTargets[] = []): Omit<FrlgTargetPatch, 'method'> {
  for (const item of options.wild[ver] ?? []) {
    if (item.location !== location) continue;
    const id = item.species.find((n) => !targetWhy(targets, { category: item.category, location, pokemon: options.species[n] ?? '' }));
    if (id !== undefined) return { location, category: item.category, pokemon: options.species[id] ?? '', ...RESET };
  }
  const row = options.wild[ver]?.find((item) => item.location === location);
  return { location, category: row?.category ?? '', pokemon: row ? options.species[row.species[0]] ?? '' : '', ...RESET };
}

/**
 * 可选的目标：定点按类别分组列出该版本全部目标；野生列出当前地点各遇敌方式下的宝可梦。
 * 同一宝可梦出现在多个类别时各占一项（值里带类别）。`targets` 里写了原因的不能选。
 */
export function frlgTargetOptions(options: Pick<FrlgOptions, 'statics' | 'wild' | 'species' | 'speciesZh'>, ver: 'fr' | 'lg', wild: boolean, location: string, targets: FrlgTargets[] = []): SSOption<string>[] {
  const option = (category: string, group: string, name: string): SSOption<string> => {
    const id = options.species.indexOf(name);
    return {
      value: targetValue(category, name),
      label: options.speciesZh[name] ?? name,
      group,
      hint: id > 0 ? `#${String(id).padStart(3, '0')}` : undefined,
      keywords: `${name} ${id} #${id} ${String(id).padStart(3, '0')} ${group}`,
      icon: id > 0 ? <Sprite id={id} size="sm" label={options.speciesZh[name] ?? name} /> : undefined,
      why: targetWhy(targets, { category, location: wild ? location : '', pokemon: name }) || undefined,
    };
  };
  if (!wild) {
    return Object.entries(options.statics[ver] ?? {}).flatMap(([category, names]) =>
      names.map((name) => option(category, STATIC_LABEL[category] ?? category, name)));
  }
  return (options.wild[ver] ?? []).filter((row) => row.location === location).flatMap((row) =>
    row.species.map((id) => option(row.category, WILD_LABEL[row.category] ?? row.category, options.species[id] ?? String(id))));
}

const IV_FULL = (min: number[], max: number[]) => min.every((v) => v <= 0) && max.every((v) => v >= 31);

/** 个体值范围的一项文字：单值、≥、≤ 或区间；不限返回 null。 */
function ivRangeText(lo: number, hi: number) {
  if (lo <= 0 && hi >= 31) return null;
  if (lo === hi) return `${lo}`;
  if (lo <= 0) return `≤${hi}`;
  if (hi >= 31) return `≥${lo}`;
  return `${lo}–${hi}`;
}

/** 条件摘要的分项，顺序与珍钻复刻条件组一致：异色在前，其余只列已限定的项。 */
export function frlgFilterParts(request: FrlgPlanRequest, natureZh: Record<string, string>, abilityZh: Record<string, string>): Array<{ k: string; label: string; text: string }> {
  const out: Array<{ k: string; label: string; text: string }> = [];
  out.push({ k: 'shiny', label: '异色', text: SHINY_FILTER_LABEL[request.shiny] ?? request.shiny });
  if (request.nature !== 'Any') out.push({ k: 'nature', label: '性格', text: natureZh[request.nature] ?? request.nature });
  if (request.ability !== 'Any') out.push({ k: 'ability', label: '特性', text: abilityZh[request.ability] ?? request.ability });
  if (request.gender !== 'Any') out.push({ k: 'gender', label: '性别', text: GENDER_LABEL[request.gender] ?? request.gender });
  if (!IV_FULL(request.ivMin, request.ivMax)) {
    const text = STATS_SHORT.map((name, i) => {
      const range = ivRangeText(request.ivMin[i], request.ivMax[i]);
      return range ? `${name} ${range}` : null;
    }).filter(Boolean).join('，');
    out.push({ k: 'iv', label: '个体值', text });
  }
  if (request.hiddenType !== 'Any') out.push({ k: 'hiddenType', label: '觉醒力量', text: TYPE_LABEL[request.hiddenType] ?? request.hiddenType });
  if (request.dunsparceThreeSegment) out.push({ k: 'dunsparce', label: '形态', text: '可进化为三节' });
  return out;
}

/** 条件部分的字段。 */
type FilterFields = Pick<FrlgPlanRequest, 'shiny' | 'nature' | 'gender' | 'ability' | 'hiddenType' | 'ivMin' | 'ivMax' | 'dunsparceThreeSegment'>;
type FilterKey = 'shiny' | 'nature' | 'gender' | 'ability' | 'iv' | 'hiddenType' | 'dunsparce';
const FILTER_KEYS: Array<{ k: FilterKey; label: string }> = [
  { k: 'shiny', label: '异色' }, { k: 'nature', label: '性格' }, { k: 'gender', label: '性别' }, { k: 'ability', label: '特性' },
  { k: 'iv', label: '个体值' }, { k: 'hiddenType', label: '觉醒力量' }, { k: 'dunsparce', label: '三节形态' },
];

/** 已启用（不是「不限」）的条件项。 */
function activeKeys(f: FilterFields): FilterKey[] {
  const on: FilterKey[] = [];
  if (f.shiny !== 'Any') on.push('shiny');
  if (f.nature !== 'Any') on.push('nature');
  if (f.gender !== 'Any') on.push('gender');
  if (f.ability !== 'Any') on.push('ability');
  if (!IV_FULL(f.ivMin, f.ivMax)) on.push('iv');
  if (f.hiddenType !== 'Any') on.push('hiddenType');
  if (f.dunsparceThreeSegment) on.push('dunsparce');
  return on;
}

/** 目标面板能改的全部字段。 */
type TargetFields = FilterFields & FrlgTargetPatch;

/** 去掉和现在一样的字段。写回请求会作废已经搜好的方案，点到原来的选项不算改动。 */
export function changedFields<T extends object>(now: T, patch: Partial<T>): Partial<T> {
  const same = (a: unknown, b: unknown) => (typeof b === 'boolean' ? !!a === b : JSON.stringify(a) === JSON.stringify(b));
  return Object.fromEntries(Object.entries(patch).filter(([key, value]) => !same(now[key as keyof T], value))) as Partial<T>;
}

/** 目标在哪里遇到：定点写类别，野生写地点和遇敌方式。 */
export function targetPlace(options: Pick<FrlgOptions, 'locationZh'>, t: Pick<FrlgPlanRequest, 'method' | 'location' | 'category'>) {
  return isWild(t.method) ? `${options.locationZh[t.location] ?? t.location}${WILD_LABEL[t.category] ?? t.category}` : STATIC_LABEL[t.category] ?? t.category;
}

/**
 * 目标与条件。左页选遭遇方式、地点与精灵，右页设条件；条件关掉即恢复「不限」。
 * 只有一组条件（原版搜索只接受一组），全部满足才算命中。
 */
export function FrlgTargetPanel({ at, setAt, value, options, ver, natureZh, targets = NO_TARGETS, ready, onChange }: {
  /** 现在看的是精灵还是条件 */
  at: 'species' | 'conds'; setAt: (at: 'species' | 'conds') => void;
  value: FrlgPlanRequest; options: FrlgOptions; ver: 'fr' | 'lg'; natureZh: Record<string, string>;
  /** 不能选的目标和原因，还没读到时为空 */
  targets?: FrlgTargets[];
  /** 选中的目标开跑前要准备什么 */
  ready?: ReactNode;
  /** 只回报真正改动过的字段；没有改动时不调用 */
  onChange: (patch: Partial<TargetFields>) => void;
}) {
  // 打开了、还没选值的条件。没选值按「不限」提交，摘要里也不写。
  const [opened, setOpened] = useState<FilterKey[]>([]);
  const f = value, wild = isWild(f.method), wall = at === 'species';
  const active = activeKeys({ ...f, dunsparceThreeSegment: !!f.dunsparceThreeSegment }), on = [...active, ...opened];
  const id = options.species.indexOf(f.pokemon);
  const abilities = id > 0 ? options.abilities[id] ?? [] : [];
  // 指定 Seed 与帧数时没有搜索，不能筛三节形态。
  const dunsparce = wild && f.pokemon === 'Dunsparce' && !f.directMode;
  const list = useMemo(() => frlgTargetOptions(options, ver, wild, f.location, targets), [options, ver, wild, f.location, targets]);
  const locations = useMemo(() => {
    const seen = new Set<string>();
    return (options.wild[ver] ?? []).filter((row) => !seen.has(row.location) && seen.add(row.location))
      .map((row) => ({ value: row.location, label: options.locationZh[row.location] ?? row.location, hint: row.location, keywords: row.location, why: locationWhy(targets, row.location) || undefined }));
  }, [options, ver, targets]);
  const set = (patch: Partial<TargetFields>) => {
    const diff = changedFields(f, patch);
    if (Object.keys(diff).length) onChange(diff);
  };
  const setTarget = (patch: Partial<FrlgTargetPatch>) => {
    set(patch);
    setOpened(opened.filter((k) => k !== 'ability' && k !== 'dunsparce'));
  };
  const keys = FILTER_KEYS.filter(({ k }) => k !== 'dunsparce' || dunsparce);
  const fresh: Partial<Record<FilterKey, Partial<FilterFields>>> = { shiny: { shiny: 'Star/Square' }, dunsparce: { dunsparceThreeSegment: true } };
  const cleared: Record<FilterKey, Partial<FilterFields>> = {
    shiny: { shiny: 'Any' }, nature: { nature: 'Any' }, gender: { gender: 'Any' }, ability: { ability: 'Any' },
    iv: { ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31] }, hiddenType: { hiddenType: 'Any' }, dunsparce: { dunsparceThreeSegment: false },
  };
  const toggle = (k: FilterKey) => {
    const close = on.includes(k);
    setOpened(close ? opened.filter((x) => x !== k) : [...opened, k]);
    set(close ? cleared[k] : fresh[k] ?? {});
  };
  const chips = <V extends string>(current: string, values: readonly V[], text: (v: V) => string, pick: (v: V) => void, hint?: (v: V) => string | undefined) => (
    <div className="row wrap fm-chips">
      {values.map((v) => (
        <button key={v} type="button" className={'btn xs' + (current === v ? ' on' : '')} aria-pressed={current === v} title={hint?.(v)} onClick={() => pick(v)}>{text(v)}</button>
      ))}
    </div>
  );
  const setIv = (which: 'ivMin' | 'ivMax', i: number, v: number) => set({ [which]: f[which].map((x, j) => (j === i ? v : x)) });
  const sections: Record<FilterKey, () => ReactNode> = {
    shiny: () => <Seg value={f.shiny} onChange={(shiny) => set({ shiny })} label="异色"
      options={options.shinyFilters.filter((v) => v !== 'Any').map((v) => ({ v, l: SHINY_FILTER_LABEL[v] ?? v }))} />,
    nature: () => chips(f.nature, options.natures, (v) => natureZh[v] ?? v, (nature) => set({ nature }), (v) => NATURE_HINT[natureZh[v]]),
    gender: () => <Seg value={f.gender} onChange={(gender) => set({ gender })} label="性别" options={options.genders.map((v) => ({ v, l: GENDER_LABEL[v] ?? v }))} />,
    ability: () => abilities.length
      ? <Seg value={f.ability} onChange={(ability) => set({ ability })} label="特性" options={abilities.map((v) => ({ v, l: options.abilityZh[v] ?? v }))} />
      : <span className="fm-hint">此宝可梦没有可供选择的特性。</span>,
    iv: () => (
      <div className="statgrid">
        {STATS_SHORT.map((name, i) => (
          <label key={name}>
            <span>{name}</span>
            <span className="rp">
              <NumInput className="sm" aria-label={`${name} 最小`} value={f.ivMin[i]} min={0} max={31} width={52} onChange={(v) => setIv('ivMin', i, v)} />
              <span className="dim">–</span>
              <NumInput className="sm" aria-label={`${name} 最大`} value={f.ivMax[i]} min={0} max={31} width={52} onChange={(v) => setIv('ivMax', i, v)} />
            </span>
          </label>
        ))}
      </div>
    ),
    hiddenType: () => chips(f.hiddenType, options.hiddenTypes, (v) => TYPE_LABEL[v] ?? v, (hiddenType) => set({ hiddenType })),
    dunsparce: () => <span className="fm-hint">仅保留 PID 为 100 的倍数、可进化为三节形态的土龙弟弟。</span>,
  };
  const hints: Partial<Record<FilterKey, string>> = { iv: '各项 0 至 31', nature: '单选', hiddenType: '单选' };
  const tab = (here: boolean, text: string, go: () => void, test: string) => <button type="button" role="tab" aria-selected={here} className={here ? 'on' : ''} onClick={go} data-testid={test}>{text}</button>;
  return (
    <div className="hs-tgt" data-testid="frlg-target">
      <div className="hs-tabs">
        <div className="hs-tabl" role="tablist" aria-label="目标">
          {tab(wall, '宝可梦', () => setAt('species'), 'frlg-tab-species')}
          {tab(!wall, '条件', () => setAt('conds'), 'frlg-tab-conds')}
        </div>
      </div>
      {wall ? (
        <SpeciesPicker
          key={`${wild}|${f.location}`}
          value={targetValue(f.category, f.pokemon)}
          options={list}
          onChange={(v) => setTarget({ ...parseTargetValue(v), ...RESET })}
          label="目标宝可梦"
          testId="frlg-pokemon"
          head={
            <><div className="fs-where">
              <Seg value={wild ? 'wild' : 'static'} onChange={(kind) => { if ((kind === 'wild') !== wild) setTarget(frlgKindPatch(options, ver, kind, targets)); }} options={[{ v: 'static', l: '定点' }, { v: 'wild', l: '野生' }]} label="遭遇方式" />
              {wild && <SearchSelect value={f.location} options={locations} onChange={(location) => setTarget(frlgLocationPatch(options, ver, location, targets))} placeholder="按地点名称查找" testId="frlg-location" ariaLabel="地点" width="100%" />}
            </div>{ready}</>
          }
        />
      ) : (
        <div className="hs-fm">
          <div className="fm" data-testid="frlg-filter">
            <div className="fm-keys" role="group" aria-label="筛选项">
              {keys.map(({ k, label }) => {
                const here = on.includes(k);
                return (
                  <button key={k} type="button" className={'fm-key' + (here ? ' on' : '')} aria-pressed={here} onClick={() => toggle(k)} data-filter={k}>
                    {here ? <I.check s={12} /> : <I.plus s={12} />}{label}
                  </button>
                );
              })}
            </div>
            {on.length === 0 && <p className="fm-empty">尚未启用任何条件，将取范围内最快抵达的任意个体。请点选上方条件，开始筛选。</p>}
            {keys.filter(({ k }) => on.includes(k)).map(({ k, label }) => (
              <div key={k} className="fm-sec" data-sec={k}>
                <div className="fm-sec-h"><b>{label}</b>{hints[k] && <span className="fm-hint num">{hints[k]}</span>}</div>
                {sections[k]()}
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
