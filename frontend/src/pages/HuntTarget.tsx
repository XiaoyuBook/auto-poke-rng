import { useMemo, useState, type ReactNode } from 'react';
import { TargetTile } from '../ui/handoff';
import type { HuntConfig, HuntTarget, TargetFilter, TrainerSave } from '../contract/types';
import { DEFAULT_HUNT_PROFILE } from '../lib/hunt';
import { VERSION_LABELS, versionConflict } from '../lib/saves';
import { openSaves } from '../ui/Saves';
import { HintIcon, Modal, Seg, Sprite } from '../ui/common';
import { I } from '../ui/icons';
import { STATS, STATS_SHORT, isStarter, spName, speciesById } from '../data/game';
import { DESKTOP_CHARACTERISTICS } from '../desktop/characteristics';
import { SearchMulti, natureOptions, speciesOptions } from '../ui/SearchSelect';
import { SpeciesPicker } from '../ui/SpeciesPicker';
import { ABILITY_TEXT, FILTER_KEYS, GENDER_TEXT, IV_RANGE, RULE_TEXT, SHINY_TEXT, SIZE_RANGE, STAT_RANGE, activeFields, characteristicName, characteristicOptions, clearFilterField, emptyGroup, filterCharacteristicIds, fixedReason, groupConflicts, groupParts, isShinyFilter, normalizeSizeRange, normalizeTargetFilter, possibleValues, seedFilterField, wantsShiny, type FilterKey } from '../lib/target';

/** 图鉴号、等级、保底与版本限制，目标卡片和弹窗共用。 */
function speciesMeta(species: number) {
  const sp = speciesById.get(species);
  return `#${String(species).padStart(3, '0')}${sp ? ` · Lv.${sp.level} · ${sp.flawless ? `保底 ${sp.flawless}V` : '无保底 V'}` : ''}${sp?.only ? ` · 仅${VERSION_LABELS[sp.only]}` : ''}`;
}

/** 目标横幅：左半是精灵，右半（children）与下方右列同宽，放御三家托管与队首同步；下面列出当前条件，修改都在弹窗里。 */
export function TargetEditor({ cfg, set, missing, children }: { cfg: HuntConfig; set: (p: Partial<HuntConfig>) => void; missing?: boolean; children?: ReactNode }) {
  const [editing, setEditing] = useState(false);
  const t = cfg.target;
  const version = (cfg.profile ?? DEFAULT_HUNT_PROFILE).version;
  const versionNote = versionConflict(t.species, version);
  return (
    <>
      <div className={'grp tgt' + (missing ? ' missing' : '')} data-testid="target-editor">
        <div className={'tgt-band' + (children ? ' split' : '')}>
          <div className="lrow tgt-sp">
            <TargetTile className="tgt-tile" id={t.species} shiny={wantsShiny(t.species, t.groups)} />
            <div className="lrow-k">
              <b className="tgt-name" data-testid="target-name">{spName(t.species)}</b>
              <small className="num">{speciesMeta(t.species)}</small>
            </div>
            <button className="btn sm" onClick={() => setEditing(true)} aria-label="修改目标与条件" data-testid="change-target"><I.sliders s={13} />修改</button>
          </div>
          {children && <div className="tgt-side" data-tour="hunt-group-sync">{children}</div>}
        </div>
        {/* SPEC-32：版本独占目标与当前存档不符时，启动检查会拦下，这里直接给出切换存档的入口。 */}
        {versionNote && (
          <div className="lrow tgt-version" role="alert" data-testid="version-conflict">
            <span className="warn-t"><I.warn s={13} />{versionNote}</span>
            <button className="btn ghost xs" onClick={openSaves}>切换存档</button>
          </div>
        )}
        <ol className="tgt-groups" data-testid="target-groups">
          {t.groups.map((g, i) => {
            // 换精灵后保留的旧条件可能永远满足不了，在摘要里标出来。
            const bad = groupConflicts(t.species, g);
            return (
              <li key={i} className="lrow tgt-g" data-testid="target-group">
                <span className="tgt-n">{t.groups.length > 1 ? `条件组 ${i + 1}` : '条件'}</span>
                <span className="tgt-parts">
                  {groupParts(g).map((p) => (
                    <span key={p.k} className={'tgt-p ' + (bad.includes(p.k as FilterKey) ? 'bad' : p.k === 'shiny' && isShinyFilter(g.shiny) ? 'gold' : '')}
                      title={bad.includes(p.k as FilterKey) ? `${spName(t.species)}不会满足这项` : undefined}>
                      {p.k !== 'shiny' && p.k !== 'natures' && <em>{p.label}</em>}
                      {p.text}
                    </span>
                  ))}
                  {bad.length > 0 && <span className="tag warn" data-testid="group-conflict">不会命中</span>}
                </span>
              </li>
            );
          })}
        </ol>
      </div>
      <p className="gnote hint-d">{RULE_TEXT}。一次任务只刷一种宝可梦；换精灵时保留已有条件组。</p>
      {editing && (
        <TargetDialog
          value={t}
          version={version}
          onClose={() => setEditing(false)}
          onChange={(target) => set({ target, starterAuto: isStarter(target.species) ? cfg.starterAuto : false })}
        />
      )}
    </>
  );
}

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

/** 弹窗里的一组条件。on 是打开的条件项：多选和范围项打开后可以先不选，确认时没选的按不限保存。 */
interface GroupDraft { f: TargetFilter; on: FilterKey[] }
const groupDraft = (f: TargetFilter): GroupDraft => ({ f, on: activeFields(f) as FilterKey[] });

/** 目标弹窗：左边选精灵，右边设条件，「确定」一次写回，取消不改动。换精灵保留已有条件组。 */
export function TargetDialog({ value, version, onChange, onClose, characteristics = DESKTOP_CHARACTERISTICS }: {
  value: HuntTarget;
  version?: TrainerSave['version'];
  onChange: (target: HuntTarget) => void;
  onClose: () => void;
  characteristics?: string[][];
}) {
  const [species, setSpecies] = useState(value.species);
  const [groups, setGroups] = useState<GroupDraft[]>(() => (value.groups.length ? value.groups : [emptyGroup(value.species)]).map(groupDraft));
  const [act, setAct] = useState(0);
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
      value: String(id), label: fewChars ? `${STATS_SHORT[stat]} · ${label}` : label,
      group: fewChars ? undefined : STATS[stat],
      warn: can.characteristicIds.includes(id) ? undefined : `${name}不会出现这种个性`,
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
      <SearchMulti value={f.natures?.map((name) => name.trim()) ?? []} options={natOpts} onChange={(v) => setF({ ...f, natures: v })} placeholder="输入性格片段，例如「胆」" emptyLabel="未选" testId="nature-multi" />
    ),
    characteristics: () => (
      <SearchMulti value={chosenIds.map(String)} options={chOpts} searchable={!fewChars} emptyLabel="未选" onChange={(values) => {
        const ids = values.map(Number);
        setF({ ...f, characteristicIds: ids, characteristics: ids.flatMap((id) => characteristicName(id) ?? []) });
      }} placeholder="输入个性片段，例如「喜欢」" testId="char-multi" />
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
    iv: `每项 ${IV_RANGE.min}–${IV_RANGE.max}`, stat: `${STAT_RANGE.min}–${STAT_RANGE.max}`,
    height: `${SIZE_RANGE.min}–${SIZE_RANGE.max}`, weight: `${SIZE_RANGE.min}–${SIZE_RANGE.max}`,
  };
  const hints: Partial<Record<FilterKey, string>> = {
    shiny: sp?.shinyRule === 'fateful' ? '命运相遇的精灵出闪时一律为方闪。' : undefined,
    natures: '选中任一即可。',
    characteristics: can.flawless > 0 ? `保底 ${can.flawless}V 的精灵最高个体值为 31，只会出现这 6 种个性。选中任一即可。` : '由最高个体值决定，选中任一即可。',
    iv: can.flawless > 0 ? `保底 ${can.flawless}V：至少 ${can.flawless} 项为 31。` : undefined,
    stat: `按 Lv.${sp?.level ?? '?'}、努力值 0 和性格修正计算实际数值；留空表示不限。`,
  };
  const addGroup = () => { setGroups([...groups, groupDraft(emptyGroup(species))]); setAct(groups.length); };
  const removeGroup = () => { setGroups(groups.filter((_, i) => i !== act)); setAct(Math.max(0, act - 1)); };
  const summary = groups.map((g) => groupParts(g.f).map((p) => p.text).join('、')).join('，或 ');
  return (
    <Modal
      className="tgd"
      title="目标与条件"
      onClose={onClose}
      width={960}
      height="min(720px, 100%)"
      footer={
        <>
          <span className="dim ellipsis tgd-sum" title={summary}>{summary}</span>
          <button className="btn ghost" onClick={onClose}>取消</button>
          {/* SPEC-09: 确认提交时清除 0–255 全范围身高/体重，避免旧草稿残留无效体型字段。 */}
          <button className="btn primary" onClick={() => { onChange({ species, groups: groups.map((g) => normalizeTargetFilter(g.f)) }); onClose(); }} data-testid="target-ok">确定</button>
        </>
      }
    >
      <SpeciesPicker value={species} options={opts} onChange={setSpecies} label="目标精灵" testId="species-search" />
      <div className="tgd-main">
        <div className="tgd-head">
          <span className="tgt-tile"><Sprite id={species} shiny={wantsShiny(species, groups.map((g) => g.f))} /></span>
          <div className="lrow-k">
            <b className="tgt-name" data-testid="dialog-species">{name}</b>
            <small className="num">{speciesMeta(species)}</small>
          </div>
        </div>
        {versionNote && <div className="callout warn"><I.warn s={14} /><span>{versionNote}</span></div>}
        <div className="tgd-tabs">
          <div className="seg" role="tablist" aria-label="条件组">
            {groups.map((g, i) => (
              <button key={i} type="button" role="tab" aria-selected={i === act} className={i === act ? 'on' : ''} onClick={() => setAct(i)} data-testid="group-tab">
                条件组 {i + 1}{groupConflicts(species, g.f).length > 0 && <I.warn s={12} className="warn-t" />}
              </button>
            ))}
          </div>
          <button type="button" className="btn ghost sm" onClick={addGroup} data-testid="add-group"><I.plus s={13} />加一组</button>
          <HintIcon>{RULE_TEXT}。</HintIcon>
          <span className="sp" />
          {groups.length > 1 && <button type="button" className="btn ghost sm" onClick={removeGroup} data-testid="del-group"><I.x s={13} />删除这组</button>}
        </div>
      <div className="fm" key={act} data-testid="filter-modal">
        <div className="fm-keys" role="group" aria-label="筛选项">
          {FILTER_KEYS.map(({ k, label }) => {
            const active = on.includes(k);
            const fixed = fixedReason(species, k);
            return (
              <button key={k} type="button" className={'fm-key' + (active ? ' on' : '') + (bad.includes(k) ? ' bad' : '')} aria-pressed={active}
                disabled={!active && !!fixed} title={fixed ?? (bad.includes(k) ? `${name}不会满足这项` : undefined)} onClick={() => toggle(k)} data-filter={k}>
                {active ? <I.check s={12} /> : <I.plus s={12} />}{label}
              </button>
            );
          })}
        </div>
        {on.length === 0 && <p className="fm-empty">还没有启用条件，这组会命中每一帧。点上方的条件开始筛选。</p>}
        {FILTER_KEYS.filter(({ k }) => on.includes(k)).map(({ k, label }) => (
          <div key={k} className={'fm-sec' + (bad.includes(k) ? ' bad' : '')} data-sec={k}>
            <div className="fm-sec-h">
              <b>{k === 'iv' ? '个体值 IV' : label}</b>
              {ranges[k] && <span className="fm-hint num">{ranges[k]}</span>}
              {hints[k] && <HintIcon>{hints[k]}</HintIcon>}
              {bad.includes(k) && <span className="tag warn">{name}不会满足</span>}
            </div>
            {hints[k] && <small className="hint-d fm-hint">{hints[k]}</small>}
            {sections[k]()}
          </div>
        ))}
      </div>
      </div>
    </Modal>
  );
}
