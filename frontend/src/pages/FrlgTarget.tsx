import { useMemo, useState, type ReactNode } from 'react';
import { TargetTile } from '../ui/handoff';
import type { FrlgOptions, FrlgPlanRequest } from '../contract/types';
import { STATS_SHORT } from '../data/game';
import { Modal, NumInput, Seg, Sprite } from '../ui/common';
import { I } from '../ui/icons';
import { NATURE_HINT, SearchSelect, type SSOption } from '../ui/SearchSelect';
import { SpeciesPicker } from '../ui/SpeciesPicker';

/**
 * 火红叶绿一键乱数的目标卡与目标弹窗。版式与珍钻复刻的定点配置相同：
 * 卡片只显示当前精灵与条件，「修改」打开弹窗，一次选好遭遇方式、地点、精灵与条件。
 */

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
const RESET = { ability: 'Any', dunsparceThreeSegment: false } as const;

/** 切到定点时回到传说的第一只，切到野生时回到该版本第一个地点的第一只。 */
export function frlgKindPatch(options: Catalog, ver: 'fr' | 'lg', kind: 'static' | 'wild'): FrlgTargetPatch {
  if (kind === 'static') return { method: 'Static 1', location: '', category: 'Legend', pokemon: options.statics[ver]?.Legend?.[0] ?? '', ...RESET };
  const row = options.wild[ver]?.[0];
  return { method: 'All Wild Methods', location: row?.location ?? '', category: row?.category ?? 'Grass', pokemon: row ? options.species[row.species[0]] ?? '' : '', ...RESET };
}

/** 换野外地点时选中该地点的第一种遇敌方式与第一只。 */
export function frlgLocationPatch(options: Catalog, ver: 'fr' | 'lg', location: string): Omit<FrlgTargetPatch, 'method'> {
  const row = options.wild[ver]?.find((item) => item.location === location);
  return { location, category: row?.category ?? '', pokemon: row ? options.species[row.species[0]] ?? '' : '', ...RESET };
}

/**
 * 目标弹窗里的候选：定点按类别分组列出该版本全部目标；野生列出当前地点各遇敌方式下的宝可梦。
 * 同一宝可梦出现在多个类别时各占一项（值里带类别）。
 */
export function frlgTargetOptions(options: Pick<FrlgOptions, 'statics' | 'wild' | 'species' | 'speciesZh'>, ver: 'fr' | 'lg', wild: boolean, location: string): SSOption<string>[] {
  const option = (category: string, group: string, name: string): SSOption<string> => {
    const id = options.species.indexOf(name);
    return {
      value: targetValue(category, name),
      label: options.speciesZh[name] ?? name,
      group,
      hint: id > 0 ? `#${String(id).padStart(3, '0')}` : undefined,
      keywords: `${name} ${id} #${id} ${String(id).padStart(3, '0')} ${group}`,
      icon: id > 0 ? <Sprite id={id} size="sm" label={options.speciesZh[name] ?? name} /> : undefined,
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

/** 目标弹窗编辑的全部字段。 */
type TargetDraft = FilterFields & FrlgTargetPatch;

/**
 * 目标弹窗：左边选遭遇方式、地点与精灵，右边设条件；条件关掉即恢复「不限」。确定时一次写回搜索请求，
 * 取消不改动。只有一组条件（原版搜索只接受一组），全部满足才算命中。
 */
function FrlgTargetDialog({ value, options, ver, natureZh, direct, onChange, onClose }: {
  value: TargetDraft; options: FrlgOptions; ver: 'fr' | 'lg'; natureZh: Record<string, string>;
  /** 正在使用指定 Seed 与帧数，此时不能筛三节形态 */
  direct: boolean;
  onChange: (patch: TargetDraft) => void; onClose: () => void;
}) {
  const [f, setF] = useState<TargetDraft>(value);
  const [on, setOn] = useState<FilterKey[]>(() => activeKeys(value));
  const wild = isWild(f.method);
  const zh = (name: string) => options.speciesZh[name] ?? name;
  const id = options.species.indexOf(f.pokemon);
  const abilities = id > 0 ? options.abilities[id] ?? [] : [];
  const dunsparce = wild && f.pokemon === 'Dunsparce' && !direct;
  const targets = useMemo(() => frlgTargetOptions(options, ver, wild, f.location), [options, ver, wild, f.location]);
  const locations = useMemo(() => {
    const seen = new Set<string>();
    return (options.wild[ver] ?? []).filter((row) => !seen.has(row.location) && seen.add(row.location))
      .map((row) => ({ value: row.location, label: options.locationZh[row.location] ?? row.location, hint: row.location, keywords: row.location }));
  }, [options, ver]);
  const setTarget = (patch: Partial<FrlgTargetPatch>) => {
    setF({ ...f, ...patch });
    setOn(on.filter((k) => k !== 'ability' && k !== 'dunsparce'));
  };
  const keys = FILTER_KEYS.filter(({ k }) => k !== 'dunsparce' || dunsparce);
  const fresh: Record<FilterKey, Partial<FilterFields>> = {
    shiny: { shiny: 'Star/Square' }, nature: {}, gender: {}, ability: {}, iv: {}, hiddenType: {}, dunsparce: { dunsparceThreeSegment: true },
  };
  const cleared: Record<FilterKey, Partial<FilterFields>> = {
    shiny: { shiny: 'Any' }, nature: { nature: 'Any' }, gender: { gender: 'Any' }, ability: { ability: 'Any' },
    iv: { ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31] }, hiddenType: { hiddenType: 'Any' }, dunsparce: { dunsparceThreeSegment: false },
  };
  const toggle = (k: FilterKey) => {
    if (on.includes(k)) { setOn(on.filter((x) => x !== k)); setF({ ...f, ...cleared[k] }); }
    else { setOn([...on, k]); setF({ ...f, ...fresh[k] }); }
  };
  const chips = <V extends string>(current: string, values: readonly V[], text: (v: V) => string, set: (v: V) => void, hint?: (v: V) => string | undefined) => (
    <div className="row wrap fm-chips">
      {values.map((v) => (
        <button key={v} type="button" className={'btn xs' + (current === v ? ' on' : '')} aria-pressed={current === v} title={hint?.(v)} onClick={() => set(v)}>{text(v)}</button>
      ))}
    </div>
  );
  const setIv = (which: 'ivMin' | 'ivMax', i: number, v: number) => setF({ ...f, [which]: f[which].map((x, j) => (j === i ? v : x)) });
  const sections: Record<FilterKey, () => ReactNode> = {
    shiny: () => <Seg value={f.shiny} onChange={(shiny) => setF({ ...f, shiny })} label="异色"
      options={options.shinyFilters.filter((v) => v !== 'Any').map((v) => ({ v, l: SHINY_FILTER_LABEL[v] ?? v }))} />,
    nature: () => chips(f.nature, options.natures, (v) => natureZh[v] ?? v, (nature) => setF({ ...f, nature }), (v) => NATURE_HINT[natureZh[v]]),
    gender: () => <Seg value={f.gender} onChange={(gender) => setF({ ...f, gender })} label="性别" options={options.genders.map((v) => ({ v, l: GENDER_LABEL[v] ?? v }))} />,
    ability: () => abilities.length
      ? <Seg value={f.ability} onChange={(ability) => setF({ ...f, ability })} label="特性" options={abilities.map((v) => ({ v, l: options.abilityZh[v] ?? v }))} />
      : <span className="fm-hint">这只宝可梦没有可选的特性。</span>,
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
    hiddenType: () => chips(f.hiddenType, options.hiddenTypes, (v) => TYPE_LABEL[v] ?? v, (hiddenType) => setF({ ...f, hiddenType })),
    dunsparce: () => <span className="fm-hint">只保留 PID 为 100 的倍数、能进化为三节形态的土龙弟弟。</span>,
  };
  const hints: Partial<Record<FilterKey, string>> = { iv: '每项 0–31', nature: '选一种', hiddenType: '选一种属性' };
  // 打开了但还没选值的单选项按「不限」处理，摘要与提交保持一致。
  const preview = frlgFilterParts({ ...f } as FrlgPlanRequest, natureZh, options.abilityZh);
  return (
    <Modal
      className="tgd"
      title="目标与条件"
      onClose={onClose}
      width={960}
      height="min(720px, 100%)"
      footer={
        <>
          <span className="dim ellipsis tgd-sum" title={preview.map((p) => p.text).join('、')}>{preview.map((p) => p.text).join('、')}</span>
          <button className="btn ghost" onClick={onClose}>取消</button>
          <button className="btn primary" disabled={!f.pokemon} onClick={() => { onChange(f); onClose(); }} data-testid="frlg-target-ok">确定</button>
        </>
      }
    >
      <SpeciesPicker
        key={`${wild}|${f.location}`}
        value={targetValue(f.category, f.pokemon)}
        options={targets}
        onChange={(v) => setTarget({ ...parseTargetValue(v), ...RESET })}
        label="目标宝可梦"
        testId="frlg-pokemon"
        head={
          <>
            <Seg value={wild ? 'wild' : 'static'} onChange={(kind) => { if ((kind === 'wild') !== wild) setTarget(frlgKindPatch(options, ver, kind)); }} options={[{ v: 'static', l: '定点' }, { v: 'wild', l: '野生' }]} label="遭遇方式" />
            {wild && <div><SearchSelect value={f.location} options={locations} onChange={(location) => setTarget(frlgLocationPatch(options, ver, location))} placeholder="地点名称" testId="frlg-location" ariaLabel="地点" width="100%" /></div>}
          </>
        }
      />
      <div className="tgd-main">
        <div className="tgd-head">
          <span className="tgt-tile">{id > 0 ? <Sprite id={id} label={zh(f.pokemon)} shiny={f.shiny !== 'Any'} /> : <I.target s={18} />}</span>
          <div className="lrow-k">
            <b className="tgt-name" data-testid="frlg-dialog-target">{f.pokemon ? zh(f.pokemon) : '未选择目标'}</b>
            <small className="num">{targetMeta(options, f)}</small>
          </div>
        </div>
      <div className="fm" data-testid="frlg-filter-modal">
        <div className="fm-keys" role="group" aria-label="筛选项">
          {keys.map(({ k, label }) => {
            const active = on.includes(k);
            return (
              <button key={k} type="button" className={'fm-key' + (active ? ' on' : '')} aria-pressed={active} onClick={() => toggle(k)} data-filter={k}>
                {active ? <I.check s={12} /> : <I.plus s={12} />}{label}
              </button>
            );
          })}
        </div>
        {on.length === 0 && <p className="fm-empty">还没有启用条件，会搜到范围内最快能到的任意个体。点上方的条件开始筛选。</p>}
        {keys.filter(({ k }) => on.includes(k)).map(({ k, label }) => (
          <div key={k} className="fm-sec" data-sec={k}>
            <div className="fm-sec-h"><b>{label}</b>{hints[k] && <span className="fm-hint num">{hints[k]}</span>}</div>
            {sections[k]()}
          </div>
        ))}
        </div>
      </div>
    </Modal>
  );
}

/** 图鉴号、地点与类别（遇敌方式），目标卡和弹窗共用。 */
function targetMeta(options: FrlgOptions, t: Pick<FrlgPlanRequest, 'method' | 'pokemon' | 'location' | 'category'>) {
  const id = options.species.indexOf(t.pokemon);
  const place = isWild(t.method) ? `${options.locationZh[t.location] ?? t.location} · ${WILD_LABEL[t.category] ?? t.category}` : STATIC_LABEL[t.category] ?? t.category;
  return `${id > 0 ? `#${String(id).padStart(3, '0')} · ` : ''}${place}`;
}

/** 目标卡：左半精灵与「修改」，右半当前条件。 */
export function FrlgTargetEditor({ options, request, ver, natureZh, onChange }: {
  options: FrlgOptions;
  request: FrlgPlanRequest;
  ver: 'fr' | 'lg';
  natureZh: Record<string, string>;
  /** 弹窗确定后回报改动过的字段；没有改动时不调用 */
  onChange: (patch: Partial<TargetDraft>) => void;
}) {
  const [editing, setEditing] = useState(false);
  const zh = (name: string) => options.speciesZh[name] ?? name;
  const id = options.species.indexOf(request.pokemon);
  const parts = frlgFilterParts(request, natureZh, options.abilityZh);
  const value: TargetDraft = {
    method: request.method, location: request.location, category: request.category, pokemon: request.pokemon,
    shiny: request.shiny, nature: request.nature, gender: request.gender, ability: request.ability, hiddenType: request.hiddenType,
    ivMin: request.ivMin, ivMax: request.ivMax, dunsparceThreeSegment: !!request.dunsparceThreeSegment,
  };
  return (
    <>
      <div className="grp tgt" data-testid="frlg-target">
        <div className="tgt-band split">
          <div className="lrow tgt-sp">
            {id > 0 ? <TargetTile className="tgt-tile" id={id} label={zh(request.pokemon)} shiny={!request.directMode && request.shiny !== 'Any'} /> : <span className="tgt-tile"><I.target s={18} /></span>}
            <div className="lrow-k">
              <b className="tgt-name" data-testid="frlg-target-name">{request.pokemon ? zh(request.pokemon) : '未选择目标'}</b>
              <small className="num">{targetMeta(options, request)}</small>
            </div>
            <button className="btn sm" onClick={() => setEditing(true)} aria-label="修改目标与条件" data-testid="frlg-change-target"><I.sliders s={13} />修改</button>
          </div>
          <div className="tgt-side">
            <dl className="tgt-conds" data-testid="frlg-filter">
              {parts.map((p) => (
                <div key={p.k}><dt>{p.label}</dt><dd className={p.k === 'shiny' && request.shiny !== 'Any' ? 'gold' : undefined}>{p.k === 'shiny' && request.shiny === 'Any' ? '不限' : p.text}</dd></div>
              ))}
            </dl>
          </div>
        </div>
      </div>
      {editing && (
        <FrlgTargetDialog
          value={value}
          options={options}
          ver={ver}
          natureZh={natureZh}
          direct={!!request.directMode}
          // 没有改动时不回报：写回请求会作废已经搜好的方案。
          onChange={(next) => { if (JSON.stringify(next) !== JSON.stringify(value)) onChange(next); }}
          onClose={() => setEditing(false)}
        />
      )}
    </>
  );
}
