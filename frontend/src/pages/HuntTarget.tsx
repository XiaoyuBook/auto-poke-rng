import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import type { HuntTarget, TargetFilter, TrainerSave } from '../contract/types';
import { versionConflict } from '../lib/saves';
import { HintIcon, Seg } from '../ui/common';
import { I } from '../ui/icons';
import { STATS, STATS_SHORT, spName, speciesById } from '../data/game';
import { DESKTOP_CHARACTERISTICS } from '../desktop/characteristics';
import { SearchMulti, natureOptions, speciesOptions } from '../ui/SearchSelect';
import { SpeciesPicker } from '../ui/SpeciesPicker';
import { ABILITY_TEXT, FILTER_KEYS, GENDER_TEXT, IV_RANGE, RULE_TEXT, SHINY_TEXT, SIZE_RANGE, STAT_RANGE, activeFields, characteristicName, characteristicOptions, clearFilterField, emptyGroup, filterCharacteristicIds, fixedReason, groupConflicts, normalizeSizeRange, normalizeTargetFilter, possibleValues, seedFilterField, type FilterKey } from '../lib/target';

function RangePair({ lo, hi, min, max, onChange, nullable, label }: { lo: number | null; hi: number | null; min: number; max: number; nullable?: boolean; label: string; onChange: (lo: number | null, hi: number | null) => void }) {
  const cell = (v: number | null, which: 'lo' | 'hi') => {
    const ph = which === 'lo' ? String(min) : String(max);
    return (
      <input
        className="inp sm num"
        inputMode="numeric"
        aria-label={`${label}${which === 'lo' ? '最小' : '最大'}`}
        placeholder={nullable ? '不限' : ph}
        value={v ?? ''}
        onChange={(e) => {
          const raw = e.target.value.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(/[^\d]/g, '');
          const n = raw === '' ? null : Math.max(min, Math.min(max, Number(raw)));
          const val = n === null && !nullable ? (which === 'lo' ? min : max) : n;
          which === 'lo' ? onChange(val, hi) : onChange(lo, val);
        }}
      />
    );
  };
  return (
    <span className="rp">
      {cell(lo, 'lo')}
      <span className="dim">–</span>
      {cell(hi, 'hi')}
    </span>
  );
}

/** 编辑中的一组条件。on 是打开的条件项：多选和范围项打开后可以先不选，没选的按不限写回。 */
interface GroupDraft { f: TargetFilter; on: FilterKey[] }
const groupDraft = (f: TargetFilter): GroupDraft => ({ f, on: activeFields(f) as FilterKey[] });

/** 目标与条件，铺在舞台上。更换目标和改条件都立即写回草稿，没有确定按钮。更换目标时保留已有条件组。 */
export function TargetPanel({ value, at, version, onChange, characteristics = DESKTOP_CHARACTERISTICS, extra }: {
  value: HuntTarget;
  /** 打开时先看宝可梦还是第几组条件。 */
  at: 'species' | number;
  version?: TrainerSave['version'];
  onChange: (target: HuntTarget) => void;
  /** 放在下方的附加设置，由调用方保管草稿。 */
  extra?: ReactNode;
  characteristics?: string[][];
}) {
  const [species, setSpecies] = useState(value.species);
  const [groups, setGroups] = useState<GroupDraft[]>(() => (value.groups.length ? value.groups : [emptyGroup(value.species)]).map(groupDraft));
  const [act, setAct] = useState(typeof at === 'number' ? Math.min(at, groups.length - 1) : 0);
  const [wall, setWall] = useState(at === 'species');
  const { f, on } = groups[act];
  const update = (patch: Partial<GroupDraft>) => setGroups(groups.map((g, i) => (i === act ? { ...g, ...patch } : g)));
  const setF = (next: TargetFilter) => update({ f: next });
  const opts = useMemo(() => speciesOptions(), []);
  const name = spName(species);
  const sp = speciesById.get(species);
  const can = possibleValues(species);
  const bad = groupConflicts(species, f);
  const versionNote = version && versionConflict(species, version);
  const ivMin = f.ivMin ?? [0, 0, 0, 0, 0, 0];
  const ivMax = f.ivMax ?? [31, 31, 31, 31, 31, 31];
  const stMin = f.statMin ?? [null, null, null, null, null, null];
  const stMax = f.statMax ?? [null, null, null, null, null, null];
  const height = f.height ?? [SIZE_RANGE.min, SIZE_RANGE.max];
  const weight = f.weight ?? [SIZE_RANGE.min, SIZE_RANGE.max];
  const natOpts = useMemo(() => natureOptions().map((o) => ({ value: o.value, label: o.label })), []);
  const chosenIds = filterCharacteristicIds(f);
  // 保底 V 的精灵只剩 6 种个性，直接平铺；已选但不可能出现的保留在末尾，方便取消。
  const fewChars = can.characteristicIds.length <= 6;
  const chOpts = characteristicOptions(characteristics)
    .filter(({ id }) => can.characteristicIds.includes(id) || chosenIds.includes(id))
    .map(({ id, label, stat }) => ({
      value: String(id), label: fewChars ? `${STATS_SHORT[stat]}：${label}` : label,
      group: fewChars ? undefined : STATS[stat],
      warn: can.characteristicIds.includes(id) ? undefined : `${name}不会出现此种个性`,
    }));
  const setAt = <T,>(arr: T[], i: number, v: T) => arr.map((x, j) => (j === i ? v : x));
  const toggle = (k: FilterKey) => {
    if (on.includes(k)) {
      update({ on: on.filter((x) => x !== k), f: clearFilterField(f, k) });
    } else {
      update({ on: [...on, k], f: seedFilterField(f, k, species) });
    }
  };
  // 单选项：只列该精灵可能出现的值；已选的不可能值单独列出并标红，方便改掉。
  const single = <T extends string | number>(current: T | undefined, values: readonly T[], text: (v: T) => string, set: (v: T) => void) => (
    <Seg value={current as T} onChange={set} options={[...values, ...(current !== undefined && !values.includes(current) ? [current] : [])].map((v) => ({
      v, l: text(v), ...(values.includes(v) ? {} : { title: `${name}不会出现`, attrs: { 'data-bad': '' } }),
    }))} />
  );
  const sections: Record<FilterKey, () => ReactNode> = {
    shiny: () => single(
      can.shiny.includes('square') && !can.shiny.includes('either') && f.shiny === 'either' ? 'square' : f.shiny,
      can.shiny, (v) => SHINY_TEXT[v], (v) => setF({ ...f, shiny: v })),
    ability: () => single(f.ability === 'any' ? undefined : f.ability, can.ability, (v) => ABILITY_TEXT[v], (v) => setF({ ...f, ability: v })),
    gender: () => single(f.gender === 'any' ? undefined : f.gender, can.gender, (v) => GENDER_TEXT[v], (v) => setF({ ...f, gender: v })),
    natures: () => (
      // SPEC-21：与自动搜索按相同的性格名勾选，未改动该项时保留旧档原文。
      <SearchMulti value={f.natures?.map((name) => name.trim()) ?? []} options={natOpts} onChange={(v) => setF({ ...f, natures: v })} placeholder="按名称查找，如「胆」" emptyLabel="尚未选择" testId="nature-multi" />
    ),
    characteristics: () => (
      <SearchMulti value={chosenIds.map(String)} options={chOpts} searchable={!fewChars} emptyLabel="尚未选择" onChange={(values) => {
        const ids = values.map(Number);
        setF({ ...f, characteristicIds: ids, characteristics: ids.flatMap((id) => characteristicName(id) ?? []) });
      }} placeholder="按名称查找，如「喜欢」" testId="char-multi" />
    ),
    iv: () => (
      <div className="statgrid">
        {STATS.map((n, i) => (
          <label key={n}>
            <span>{n}</span>
            <RangePair label={`${n} IV`} lo={ivMin[i]} hi={ivMax[i]} min={IV_RANGE.min} max={IV_RANGE.max} onChange={(lo, hi) => setF({ ...f, ivMin: setAt(ivMin, i, lo ?? 0), ivMax: setAt(ivMax, i, hi ?? 31) })} />
          </label>
        ))}
      </div>
    ),
    stat: () => (
      <div className="statgrid">
        {STATS.map((n, i) => (
          <label key={n}>
            <span>{n}</span>
            <RangePair label={`${n} 能力值`} nullable lo={stMin[i]} hi={stMax[i]} min={STAT_RANGE.min} max={STAT_RANGE.max} onChange={(lo, hi) => setF({ ...f, statMin: setAt(stMin, i, lo), statMax: setAt(stMax, i, hi) })} />
          </label>
        ))}
      </div>
    ),
    // SPEC-09: 回到 0–255 全范围时移除字段，避免误触发同步体型双表筛选。
    height: () => <RangePair label="身高" lo={height[0]} hi={height[1]} min={SIZE_RANGE.min} max={SIZE_RANGE.max} onChange={(lo, hi) => setF(normalizeTargetFilter({ ...f, height: normalizeSizeRange(lo, hi) }))} />,
    weight: () => <RangePair label="体重" lo={weight[0]} hi={weight[1]} min={SIZE_RANGE.min} max={SIZE_RANGE.max} onChange={(lo, hi) => setF(normalizeTargetFilter({ ...f, weight: normalizeSizeRange(lo, hi) }))} />,
  };
  // range 是取值范围，始终显示；hint 是解释，跟随「说明文字」设置。
  const ranges: Partial<Record<FilterKey, string>> = {
    iv: `各项 ${IV_RANGE.min} 至 ${IV_RANGE.max}`, stat: `各项 ${STAT_RANGE.min} 至 ${STAT_RANGE.max}`,
    height: `${SIZE_RANGE.min} 至 ${SIZE_RANGE.max}`, weight: `${SIZE_RANGE.min} 至 ${SIZE_RANGE.max}`,
  };
  const hints: Partial<Record<FilterKey, string>> = {
    shiny: sp?.shinyRule === 'fateful' ? '命运相遇的宝可梦，出闪必为方闪。' : undefined,
    natures: '符合其一即可。',
    characteristics: can.flawless > 0 ? `保底 ${can.flawless}V 的宝可梦最高个体值必为 31，仅会出现以下 6 种个性，符合其一即可。` : '个性由最高的个体值决定，符合其一即可。',
    iv: can.flawless > 0 ? `保底 ${can.flawless}V，即至少 ${can.flawless} 项为 31。` : undefined,
    stat: `以 ${sp?.level ?? '?'} 级、努力值为 0 并计入性格修正推算，留空即不作限定。`,
  };
  const addGroup = () => { setGroups([...groups, groupDraft(emptyGroup(species))]); setAct(groups.length); };
  const removeGroup = () => { setGroups(groups.filter((_, i) => i !== act)); setAct(Math.max(0, act - 1)); };
  const sent = useRef(JSON.stringify(value));
  useEffect(() => {
    // SPEC-09: 写回时清除 0–255 全范围身高/体重，避免旧草稿残留无效体型字段。
    const next = { species, groups: groups.map((g) => normalizeTargetFilter(g.f)) }, text = JSON.stringify(next);
    if (text !== sent.current) { sent.current = text; onChange(next); }
  }, [species, groups]);
  const tab = (on: boolean, text: ReactNode, go: () => void, id?: string) => <button type="button" role="tab" aria-selected={on} className={on ? 'on' : ''} onClick={go} data-testid={id}>{text}</button>;
  return (
    <div className="hs-tgt">
      <div className="hs-tabs">
        <div className="hs-tabl" role="tablist" aria-label="目标">
          {tab(wall, '宝可梦', () => setWall(true), 'tab-species')}
          {groups.map((g, i) => <span key={i} style={{ display: 'contents' }}>{tab(!wall && i === act, <>第 {i + 1} 组{groupConflicts(species, g.f).length > 0 && <I.warn s={13} className="warn-t" />}</>, () => { setWall(false); setAct(i); }, 'group-tab')}</span>)}
        </div>
        <button type="button" className="btn ghost sm" onClick={() => { addGroup(); setWall(false); }} data-testid="add-group"><I.plus s={13} />新增一组</button>
        <HintIcon>{RULE_TEXT}。</HintIcon>
        <span className="sp" />
        {!wall && groups.length > 1 && <button type="button" className="btn ghost sm" onClick={removeGroup} data-testid="del-group">删除本组</button>}
      </div>
      {versionNote && <div className="callout warn"><I.warn s={14} /><span>{versionNote}</span></div>}
      {wall ? <SpeciesPicker value={species} options={opts} onChange={setSpecies} label="目标宝可梦" testId="species-search" /> : (
        <div className="hs-fm">
          <div className="fm" key={act} data-testid="filter-modal">
            <div className="fm-keys" role="group" aria-label="筛选项">
              {FILTER_KEYS.map(({ k, label }) => {
                const active = on.includes(k);
                const fixed = fixedReason(species, k);
                return (
                  <button key={k} type="button" className={'fm-key' + (active ? ' on' : '') + (bad.includes(k) ? ' bad' : '')} aria-pressed={active}
                    disabled={!active && !!fixed} title={fixed ?? (bad.includes(k) ? `${name}无法满足此项` : undefined)} onClick={() => toggle(k)} data-filter={k}>
                    {active ? <I.check s={12} /> : <I.plus s={12} />}{label}
                  </button>
                );
              })}
            </div>
            {on.length === 0 && <p className="fm-empty">尚未启用任何条件，本组将命中每一帧。请点选上方条件，开始筛选。</p>}
            {FILTER_KEYS.filter(({ k }) => on.includes(k)).map(({ k, label }) => (
              <div key={k} className={'fm-sec' + (bad.includes(k) ? ' bad' : '')} data-sec={k}>
                <div className="fm-sec-h">
                  <b>{k === 'iv' ? '个体值 IV' : label}</b>
                  {ranges[k] && <span className="fm-hint num">{ranges[k]}</span>}
                  {hints[k] && <HintIcon>{hints[k]}</HintIcon>}
                  {bad.includes(k) && <span className="tag warn">{name}无法满足</span>}
                </div>
                {hints[k] && <small className="hint-d fm-hint">{hints[k]}</small>}
                {sections[k]()}
              </div>
            ))}
          </div>
        </div>
      )}
      {extra}
    </div>
  );
}
