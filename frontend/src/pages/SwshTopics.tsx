import { useEffect, useMemo, useState, type ReactNode } from 'react';
import type { SwshFilter, SwshForm, SwshOptions, SwshVersion } from '../contract/types';
import { currentBackend, getState } from '../store';
import { NATURES, STATS } from '../data/game';
import { errorText } from '../lib/frames';
import { fmtInt } from '../lib/format';
import {
  closeIsFree, hasAura, isRaining, KINDS, kindLabel, leadOf, markPossible, seedOk, settle, SHINY_CHOICES, shinyChoice, shinyLocked, speciesName, syncing, tableOf, weatherName, weathersOf,
  type SwshDraft,
} from '../lib/swsh-search';
import { Abacus } from '../ui/Abacus';
import { NumInput, rowKey, Seg, Sprite } from '../ui/common';
import { NATURE_HINT, SearchMulti, SearchSelect, type SSOption } from '../ui/SearchSelect';
import { SpeciesPicker } from '../ui/SpeciesPicker';

/** 剑盾搜索页各项的填写面板。改动立即写回草稿，不适用于当前类型的项目不出现。 */
export interface PanelProps {
  options: SwshOptions;
  version: SwshVersion;
  draft: SwshDraft;
  onChange: (patch: Partial<SwshForm>) => void;
  /** 这一项现在不能搜索的原因。 */
  problem?: string;
}

const byName = new Intl.Collator('zh-Hans-CN');
/** 说明直接写在名目下面，不收进图标：这些项目不看说明就不知道该填什么。 */
const told = (label: ReactNode, note: ReactNode) => <span className="lrow-k"><span className="lrow-l">{label}</span><small>{note}</small></span>;

// ───────── 目标 ─────────
export function TargetPanel({ options, version, draft: { form }, onChange, problem }: PanelProps) {
  const areas = options.areas[version][form.kind];
  const names = useMemo(() => new Map(options.species.map((item) => [item.key, item])), [options]);
  const areaOptions = useMemo<SSOption<string>[]>(() => areas.map((area) => ({
    value: area.key, label: area.name,
    // 也能按宝可梦找区域。
    keywords: [area.key, ...new Set(area.tables.flatMap((table) => table.species.map((key) => names.get(key)?.name ?? key)))].join(' '),
  })).sort((a, b) => byName.compare(a.label, b.label)), [areas, names]);
  const table = tableOf(options, version, form), wild = form.kind !== 'static';
  const pick = useMemo<SSOption<string>[]>(() => [
    ...(wild ? [{ value: '', label: '不限', icon: null }] : []),
    ...(table?.species ?? []).map((key): SSOption<string> => {
      const { name, dex } = names.get(key) ?? { name: key, dex: null };
      return { value: key, label: name, keywords: dex ? `${dex} #${dex} ${String(dex).padStart(3, '0')}` : undefined, icon: dex ? <Sprite id={dex} size="sm" label={name} bare /> : null,
        mark: table?.shinyLocked.includes(key) ? '不会出闪' : undefined };
    }),
  ], [table, names, wild]);
  /** 换类型、区域或天气后，只剩一种选择的直接填上。定点的宝可梦是遇敌的前提，野生的是筛选，换类型时不互相带过去。 */
  const move = (patch: Partial<SwshForm>) => onChange(settle(options, version, { ...form, ...patch }));
  return (
    <div className="hs-tgt" data-testid="swsh-target">
      <Seg label="遭遇类型" value={form.kind} onChange={(kind) => move({ kind, species: kind === form.kind ? form.species : null })} options={KINDS.map(({ v, l }) => ({ v, l, attrs: { 'data-kind': v } }))} />
      <p className="sw-note">{KINDS.find((item) => item.v === form.kind)!.note}</p>
      <div className="sw-where">
        <SearchSelect value={form.area ?? ''} options={areaOptions} onChange={(area) => move({ area })} placeholder="区域，可按宝可梦查找" testId="swsh-area" ariaLabel="区域" />
        {areas.some((area) => area.key === form.area) && <SearchSelect value={form.weather ?? ''} options={weathersOf(options, version, form).map((key) => ({ value: key, label: weatherName(options, key) }))}
          onChange={(weather) => move({ weather })} placeholder="天气" testId="swsh-weather" ariaLabel="天气" />}
      </div>
      {problem && <p className="sw-note warn-t" role="status">{problem}</p>}
      {table && <SpeciesPicker value={form.species ?? (wild ? '' : '-')} options={pick} onChange={(species) => onChange({ species: species || null })} label={wild ? '只找这种宝可梦' : '要遇到的宝可梦'} testId="swsh-species" />}
    </div>
  );
}

// ───────── 队首、图鉴推荐、打倒数 ─────────
export function LeadPanel({ options, draft: { form }, onChange }: PanelProps) {
  const lead = leadOf(options, form), wild = form.kind !== 'static';
  const leads = useMemo<SSOption<string>[]>(() => [
    { value: '', label: '没有影响', hint: '其他特性都选这一项' },
    ...options.leads.filter((item) => item.kinds.includes(form.kind)).map((item) => ({ value: item.key, label: item.name, hint: item.note, keywords: item.note })),
  ], [options, form.kind]);
  const shown = useMemo<SSOption<string>[]>(() => [
    { value: '', label: '空' },
    ...options.recommendable.map((key) => ({ value: key, label: speciesName(options, key) })).sort((a, b) => byName.compare(a.label, b.label)),
  ], [options]);
  return (
    <><h2>队首</h2><div className="hs-rows sw-rows">
      <div className="lrow">{told('队首特性', lead?.note ?? '队伍第一只宝可梦的特性。特性没有列出来的都没有影响。')}
        <SearchSelect value={lead?.key ?? ''} options={leads} onChange={(key) => onChange({ lead: key || null })} width="var(--ctl-w)" testId="swsh-lead" ariaLabel="队首特性" /></div>
      {wild && <div className="lrow sw-tall">{told('图鉴推荐', '打开宝可梦图鉴时推荐的四只，按显示的次序照实填写。不在这个区域的也会影响结果。没有推荐就全部留空。')}
        <div className="sw-four">{form.recommended.map((key, i) => (
          <SearchSelect key={i} value={key ?? ''} options={shown} onChange={(value) => onChange({ recommended: form.recommended.map((was, k) => (k === i ? value || null : was)) })} testId={`swsh-rec-${i}`} ariaLabel={`图鉴推荐第 ${i + 1} 只`} />
        ))}</div></div>}
      {hasAura(form.kind) && <div className="lrow">{told(<label htmlFor="sw-kos">打倒数</label>, '图鉴里写着这种宝可梦累计打倒多少只。越多越容易带气场，500 只封顶，0 只不会有气场。')}
        <NumInput id="sw-kos" className="soft" width="var(--ctl-w)" value={form.kos} min={0} max={65535} onChange={(kos) => onChange({ kos: Math.round(kos) })} /></div>}
    </div></>
  );
}

// ───────── 遇敌前 ─────────
const CLOSES = 12;
interface CloseLook { consumed: number[]; candidates: number[] | null }
/** 从当前 Seed 起关菜单的消耗。Seed 或天气还没填好时不计算。 */
function useMenuClose({ seed0, seed1, form }: SwshDraft, observed: number | null) {
  const { weather, holding, npcs } = form, ready = seedOk(seed0) && seedOk(seed1) && !/^0+$/.test(seed0 + seed1) && !!weather;
  const key = ready ? JSON.stringify([seed0, seed1, weather, holding, npcs, observed]) : '';
  const [look, setLook] = useState<{ key: string; data?: CloseLook; error?: string } | null>(null);
  useEffect(() => {
    const from = currentBackend();
    if (!key || !from) return;
    let live = true;
    const { session } = getState();
    // R.4：条件又改了或换了会话，先前的回执就不要了。
    const keep = (next: { data?: CloseLook; error?: string }) => { if (live && currentBackend() === from && getState().session === session) setLook({ key, ...next }); };
    const timer = setTimeout(() => {
      from.request('swsh.menuClose', { seed0, seed1, weather: weather!, holding, npcs, closes: CLOSES, observed })
        .then((data) => keep({ data }), (error: unknown) => keep({ error: errorText(error) }));
    }, 120);
    return () => { live = false; clearTimeout(timer); };
  }, [key]);
  return { ready, look: look?.key === key ? look : null };
}

export function BeforePanel({ options, draft, onChange }: PanelProps) {
  const { form } = draft, { npcs, ticks } = options.limits, raining = isRaining(form.weather);
  const [observed, setObserved] = useState<number | null>(null);
  const { ready, look } = useMenuClose(draft, observed), found = look?.data?.candidates;
  const toggle = (key: 'menuClose' | 'holding' | 'rain' | 'fly', label: string) => <input id={`sw-${key}`} type="checkbox" className="switch" aria-label={label} checked={form[key]} onChange={(e) => onChange({ [key]: e.target.checked })} />;
  const num = (id: 'npcs' | 'rainTicks' | 'flyAreaLoad' | 'flyNpcs', max: number) => <NumInput id={`sw-${id}`} className="soft" width={110} value={form[id]} min={0} max={max} onChange={(value) => onChange({ [id]: Math.round(value) })} />;
  return (
    <><h2>遇敌前</h2>
      <p className="sw-note">从 Seed 对应的那一刻到真正遇敌，游戏自己还会用掉一些随机数。做了哪些动作就打开哪一项。</p>
      <div className="hs-rows sw-rows">
        <div className="lrow">{told(<label htmlFor="sw-menuClose">关菜单</label>, '在菜单里等到目标，再关掉 X 菜单去遇敌。通常都要打开。')}{toggle('menuClose', '关菜单')}</div>
        {form.menuClose && <>
          <div className="lrow sw-sub">{told(<label htmlFor="sw-npcs">附近的 NPC 数</label>, '关菜单时每个 NPC 各用掉一次以上，包括画面外的。先数看得到的，拿不准可用下面的反推。')}{num('npcs', npcs)}</div>
          <div className="lrow sw-sub">{told(<label htmlFor="sw-holding">推住方向</label>, '关菜单的同时一直推着摇杆，主角就不会多用随机数。')}{toggle('holding', '推住方向')}</div>
          <div className="sw-close" data-testid="swsh-close">
            {closeIsFree(form) ? <p role="status"><b>关菜单不消耗推进</b>，推住方向，附近又没有 NPC。</p>
              : !ready ? <p>填好 Seed 与天气后，这里会列出关菜单用掉多少次推进。</p>
                : look?.error ? <p className="warn-t">{look.error}</p>
                  : look?.data && <p className="num">从当前 Seed 起，第一次关菜单消耗 <b>{look.data.consumed[0]}</b> 次推进，接着反复开关依次消耗 {look.data.consumed.slice(1).join('、')}。</p>}
            {ready && <div className="sw-observed"><label htmlFor="sw-observed">反推 NPC 数：在当前 Seed 关一次菜单，实测推进了</label>
              <input id="sw-observed" className="inp num" inputMode="numeric" maxLength={4} value={observed ?? ''} onChange={(e) => { const digits = e.target.value.replace(/\D/g, ''); setObserved(digits ? Number(digits) : null); }} />
              {observed === null || !found ? <span>次</span> : found.length ? <span role="status">{found.length > 1 ? '次，可能是 ' : '次，应当是 '}
                {found.map((count) => <button key={count} type="button" className="btn xs" title={`将 NPC 数填为 ${count}`} onClick={() => onChange({ npcs: count })}>{count} 个</button>)}
                {found.length > 1 && '换一个 Seed 再测一次即可分清'}</span>
                : <span role="status" className="warn-t">次，没有相符的 NPC 数。请核对 Seed、天气与是否推住方向。</span>}
            </div>}
          </div>
        </>}
        {raining && <div className="lrow">{told(<label htmlFor="sw-rain">计入雨点</label>, `${weatherName(options, form.weather)}时雨点也会用掉随机数。关菜单到遇敌之间隔得越久，用得越多。`)}{toggle('rain', '计入雨点')}</div>}
        {raining && form.rain && <div className="lrow sw-sub">{told(<label htmlFor="sw-rainTicks">雨点数</label>, form.fly ? '飞到目的地、画面加载期间落下的雨点数，须自行实测。其余固定的部分程序会算好。' : '关菜单到遇敌之间落下的雨点数，须自行实测。其余固定的部分程序会算好。')}{num('rainTicks', ticks)}</div>}
        <div className="lrow">{told(<label htmlFor="sw-fly">飞行进入</label>, '打开地图飞到这个区域，落地就遇敌时打开。走过去的不用。')}{toggle('fly', '飞行进入')}</div>
        {form.fly && <>
          <div className="lrow sw-sub">{told(<label htmlFor="sw-flyAreaLoad">加载消耗</label>, '落地加载区域时用掉的次数，每个落点不同，须自行实测。')}{num('flyAreaLoad', ticks)}</div>
          <div className="lrow sw-sub">{told(<label htmlFor="sw-flyNpcs">落点的 NPC 数</label>, '加载时落点附近的 NPC 数。')}{num('flyNpcs', npcs)}</div>
        </>}
      </div></>
  );
}

// ───────── 范围 ─────────
export function RangePanel({ options, draft: { form }, onChange }: PanelProps) {
  const { advances, results } = options.limits;
  return (
    <><h2>搜索范围</h2><div className="hs-rows sw-rows">
      <div className="lrow">{told(<label htmlFor="sw-start">起点</label>, '从 Seed 往后推进多少次开始找。来不及赶上的可以跳过。')}<NumInput id="sw-start" className="soft" width="var(--ctl-w)" value={form.start} min={0} max={advances} step={1000} onChange={(start) => onChange({ start: Math.round(start) })} /></div>
      <div className="lrow">{told(<label htmlFor="sw-count">帧数</label>, `从起点往后一共找多少帧。结果最多列 ${fmtInt(results)} 条，多出来的会截掉。`)}<NumInput id="sw-count" className="soft" width="var(--ctl-w)" value={form.count} min={1} max={advances} step={10_000} onChange={(count) => onChange({ count: Math.round(count) })} /></div>
    </div></>
  );
}

// ───────── 筛选 ─────────
export function FilterPanel({ options, version, draft: { form }, onChange }: PanelProps) {
  const f = form.filter, sync = syncing(options, form), locked = shinyLocked(options, version, form);
  const set = (patch: Partial<SwshFilter>) => onChange({ filter: { ...f, ...patch } });
  const natures = useMemo<SSOption<string>[]>(() => [
    { value: '', label: '不限' },
    ...NATURES.flatMap((name) => { const item = options.natures.find((nature) => nature.name === name); return item ? [{ value: item.key, label: name, hint: NATURE_HINT[name] }] : []; }),
  ], [options]);
  const setIv = (i: number, min: number, max: number, either = f.ivOr[i]) => set({
    ivMin: f.ivMin.map((v, k) => (k === i ? min : v)), ivMax: f.ivMax.map((v, k) => (k === i ? max : v)), ivOr: f.ivOr.map((v, k) => (k === i ? either : v)),
  });
  const anyIv = f.ivMin.some((v) => v > 0) || f.ivMax.some((v) => v < 31) || f.ivOr.some(Boolean);
  return (
    <><h2>筛选</h2><div className="st-filter sw-filter hs-fm">
      <div className="lrow">{rowKey('异色')}<Seg value={shinyChoice(f.shiny)?.v ?? ''} label="异色" onChange={(v) => set({ shiny: [...SHINY_CHOICES.find((item) => item.v === v)!.set] })} options={SHINY_CHOICES.map(({ v, l }) => ({ v, l, attrs: { 'data-shiny': v } }))} /></div>
      {locked && <p className="sw-note warn-t" role="status">{speciesName(options, form.species)}不会出闪，只找闪光不会有结果。</p>}
      {hasAura(form.kind) && <div className="lrow">{rowKey('气场', '身上冒着黄色光芒的个体，个体值更高并带有蛋招式。')}<Seg label="气场" value={f.brilliant === null ? 'any' : f.brilliant ? 'yes' : 'no'} onChange={(v) => set({ brilliant: v === 'any' ? null : v === 'yes' })} options={[{ v: 'any', l: '不限' }, { v: 'yes', l: '有' }, { v: 'no', l: '没有' }]} /></div>}
      {f.brilliant && hasAura(form.kind) && form.kos === 0 && <p className="sw-note warn-t" role="status">打倒数为 0 时不会有气场，请在「队首」里填写打倒数。</p>}
      {!sync && <div className="lrow">{rowKey('性格')}<SearchSelect value={f.nature ?? ''} options={natures} onChange={(key) => set({ nature: key || null })} width={160} placeholder="按名称查找" testId="swsh-nature" ariaLabel="筛选性格" /></div>}
      {form.kind === 'hidden' && <div className="lrow">{rowKey(<label htmlFor="sw-step">最多走几步</label>, '只要在这么多步之内遇敌的。0 表示不限。')}<NumInput id="sw-step" className="soft" width={110} value={f.maxStep ?? 0} min={0} max={99} onChange={(v) => set({ maxStep: Math.round(v) || null })} /></div>}
      <div className="st-ivh">个体值<small>划过珠子即可划定范围。「至」点成「或」，就只取这两个数</small><span className="sp" />
        {anyIv && <button type="button" className="btn link" onClick={() => set({ ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31], ivOr: f.ivOr.map(() => false) })}>全部不限</button>}</div>
      <Abacus label="个体值范围" onRange={(i, lo, hi) => setIv(i, lo, hi)} rows={STATS.map((name, i) => {
        const min = f.ivMin[i], max = f.ivMax[i], either = f.ivOr[i];
        // 填一头时另一头跟着让，不让下限高于上限。取两个数之一时没有先后。
        return { label: name, lit: (v) => (either ? v === min || v === max : v >= min && v <= max), sure: min === max, end: <>
          <NumInput value={min} min={0} max={31} aria-label={`${name}个体值${either ? '其一' : '下限'}`} onFocus={(e) => e.currentTarget.select()} onChange={(v) => setIv(i, v, either ? max : Math.max(v, max))} />
          <button type="button" className={'sw-or' + (either ? ' on' : '')} aria-pressed={either} title={either ? '改为从几到几' : '改为只取这两个数'} onClick={() => setIv(i, either ? Math.min(min, max) : min, either ? Math.max(min, max) : max, !either)}>{either ? '或' : '至'}</button>
          <NumInput value={max} min={0} max={31} aria-label={`${name}个体值${either ? '其二' : '上限'}`} onFocus={(e) => e.currentTarget.select()} onChange={(v) => setIv(i, either ? min : Math.min(v, min), v)} />
        </> };
      })} />
      <div className="st-ivh">体型<small>数值 0 至 255，XXXS 与 XXXL 各只有一个数</small></div>
      <SearchMulti searchable={false} value={f.heights} onChange={(heights) => set({ heights })} testId="swsh-heights" options={options.heights.map(({ key, min, max }) => ({ value: key, label: `${key} ${min === max ? min : `${min}–${max}`}` }))} />
      <div className="st-ivh">证章<small>{form.kind === 'fishing' ? '可选多种，任一种即可' : `可选多种，任一种即可。${kindLabel(form.kind)}不会有上钩之证`}</small></div>
      <SearchMulti value={f.marks.filter((mark) => markPossible(form, mark))} onChange={(marks) => set({ marks })} testId="swsh-marks" options={[{ value: 'none', label: '无证章' }, ...options.marks.filter((mark) => markPossible(form, mark.key)).map(({ key, name }) => ({ value: key, label: name }))]} />
      <div className="lrow">{rowKey(<label htmlFor="sw-rareEc">稀有 EC</label>, 'EC 能被 100 整除，个别宝可梦据此决定形态。')}<input id="sw-rareEc" type="checkbox" className="switch" checked={f.rareEc} onChange={(e) => set({ rareEc: e.target.checked })} /></div>
    </div></>
  );
}
