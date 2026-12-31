import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { HuntConfig, HuntDelay, HuntScriptSlot, HuntSyncMode, PreflightItem, ScriptFile, SeedConfig } from '../contract/types';
import { DEFAULT_HUNT_MAX_WAIT, DEFAULT_HUNT_PROFILE, huntTransitionHint, MAX_HUNT_DELAY, STARTER_DELAY_LIMIT, STRATEGY } from '../lib/hunt';
import { versionConflict } from '../lib/saves';
import { groupConflicts, groupParts, isShinyFilter, wantsShiny } from '../lib/target';
import { fileName, fmtFrames, fmtInt } from '../lib/format';
import { autoReverse, canAuto, isAuto, isParkSpecies, isStarter, spName } from '../data/game';
import { setUi, useEyePreview, useStore } from '../store';
import { editSeedDraft, withDraft } from '../lib/seed-drafts';
import { validSeedTimeDelay } from '../lib/seedConfig';
import { openSaves } from '../ui/Saves';
import { HintIcon, NumInput, TargetTint } from '../ui/common';
import { Glide, TargetTile } from '../ui/handoff';
import { I } from '../ui/icons';
import { natureOptions, SearchSelect, type SSOption } from '../ui/SearchSelect';
import { SeedMatch, SeedPick } from '../ui/SeedPick';
import { bad, BEAD, BeadField, BigNum, LANE, LANE_COLS, LANE_ROWS, LoadError, ScriptFiles, SlotString, StageSide, Steps, useScripts, useTopic, type Scripts, type StageItem } from '../ui/stage';
import { Mark, Target } from '../ui/Target';
import { TargetPanel } from './HuntTarget';

/**
 * 配置页的舞台。台上只有一个主角：平时是站在台子上的目标精灵，点右边清单里的哪一项，精灵就缩到左上角
 * （和运行页同一个位置），那一项占满舞台直接改。改动立即写进草稿，不用确定，也可以直接点开始。
 */
type Topic = 'target' | 'eye' | 'scripts' | 'timing' | 'more' | 'seed';
type SlotKey = 'seed' | 'advance' | 'transition' | 'shiny' | 'reverse' | 'escape';

/** 一轮里先后用到的脚本。过场和逃跑多数玩家不用。 */
const SLOTS: [SlotKey, string, ScriptFile['category']][] = [
  ['seed', '测种', 'seed'], ['advance', '过帧', 'advance'], ['transition', '过场', 'transition'],
  ['shiny', '撞闪', 'shiny'], ['reverse', '反查', 'reverse'], ['escape', '逃跑', 'escape'],
];

export interface StageProps {
  cfg: HuntConfig; set: (p: Partial<HuntConfig>) => void; setScript: (slot: HuntScriptSlot, v: string | null) => void;
  starter: boolean; canStarter: boolean; syncText: string;
  threshold: number; delay: HuntDelay; setDelay: (base: number) => void; openDelay: () => void;
  /** 整份退回之前的草稿。 */ restore: (cfg: HuntConfig) => void;
  byId: (id: string) => PreflightItem | undefined; bad: Record<Topic, boolean>;
  /** 时间延迟没填好、又正要用的那份测种配置。 */ badTime?: string;
  /** 判闪阈值是 0，但托管或逃跑续搜要靠它。 */ zeroNeed: boolean;
  eyeId: string; seedCfgs: SeedConfig[]; editScope?: string;
  focus: { slot: string; seq: number } | null;
  rows: { record: ReactNode; wake: ReactNode; search: ReactNode }; starterNote: string; escapeHint: string;
  optsEl: ReactNode; statusEl: ReactNode; startEl: ReactNode; modals: ReactNode; saveNote: string;
  save?: { run: () => void; drop: () => void; busy: boolean; off: boolean };
}

export function HuntStage(p: StageProps) {
  const { cfg, starter } = p, t = cfg.target;
  const stage = useTopic<Topic>(), { topic, setTopic, back, mark } = stage;
  const [at, setAt] = useState<'species' | number>('species');
  const [slot, setSlot] = useState<SlotKey>('shiny');
  const [seq, setSeq] = useState(0);
  const who = useRef<HTMLDivElement>(null);
  const scripts = useScripts(topic === 'scripts');
  const flash = Number(scripts.files.find((f) => f.path === cfg.scripts.shiny)?.params._闪帧 ?? 0) || 0;
  const openTarget = (where: 'species' | number) => { setAt(where); setSeq((n) => n + 1); setTopic('target'); };

  // 启动检查里的「补齐」直接把缺的那一项请上台。
  useEffect(() => {
    const id = p.focus?.slot;
    if (!id) return;
    if (id === 'addTarget') openTarget(0);
    else if (id === 'enterSeed') setTopic('seed');
    else if (id === 'openThreshold') setTopic('timing');
    else { setSlot(id === 'transitionConfig' ? 'transition' : (id as SlotKey)); setTopic('scripts'); }
  }, [p.focus]);
  useEffect(() => {
    if (p.editScope === 'hunt.seed') setTopic('eye');
    if (p.editScope === 'hunt.transition') { setSlot('transition'); setTopic('scripts'); }
  }, [p.editScope]);
  // 刚切到「从校正开始」就让玩家填 Seed；切走时没有这一项，回到精灵。
  const from = useRef(cfg.start);
  useEffect(() => {
    if (from.current === cfg.start) return;
    from.current = cfg.start;
    if (cfg.start === 'correction') setTopic('seed');
    else setTopic((was) => (was === 'seed' ? '' : was));
  }, [cfg.start]);

  const shiny = wantsShiny(t.species, t.groups), version = (cfg.profile ?? DEFAULT_HUNT_PROFILE).version, conflict = versionConflict(t.species, version);
  const drafts = useStore((s) => s.seedDrafts), saved = p.seedCfgs.find((c) => c.id === p.eyeId), eye = saved && withDraft(saved, drafts);
  const lost = SLOTS.filter(([k]) => { const it = p.byId(k); return it?.required && it.status === 'missing'; }).map(([, l]) => `${l}脚本`);
  const via = p.byId('transitionConfig');
  if (via?.required && via.status === 'missing') lost.push('过场的测种配置');
  else if (p.badTime && p.badTime !== p.eyeId) lost.push('过场的时间延迟');
  // 其余脚本只说例外：都选了就一句带过，少了哪个才点名。
  const off = SLOTS.filter(([k, l]) => ['seed', 'advance', 'reverse'].includes(k) && !cfg.scripts[k] && !isAuto(k, cfg) && !lost.includes(`${l}脚本`)).map(([, l]) => l);
  const changed = [cfg.wakeBeforeCapture === false && '采集前不唤醒画面',
    ...(starter ? [] : [cfg.maxWait !== DEFAULT_HUNT_MAX_WAIT && `等待上限 ${fmtFrames(cfg.maxWait)}`, (cfg.reverseWindow ?? 500) !== 500 && `反查窗口 ${fmtInt(cfg.reverseWindow ?? 500)} 帧`,
      (cfg.correction.maxAdv !== 900_000 || cfg.correction.attempts !== 2 || cfg.correction.onFail !== 'nextRound' || cfg.transitionReserve !== 500_000) && '校正参数已调整'])];
  // 清单里每一项是一句话，用逗号连起来。只有出问题的那半句变橙。
  const eyeBad = !eye ? '配置文件不存在' : p.badTime === p.eyeId ? '时间延迟无效' : p.bad.eye ? p.byId('seedConfig')?.detail ?? p.byId('seedConfig')?.why ?? '暂不可用' : '';
  const items: StageItem<Topic>[] = [
    ...(cfg.start === 'correction' ? [{ id: 'seed' as const, label: 'Seed', sep: ' ', say: cfg.existingSeed?.seed0 ? [cfg.existingSeed.seed0, cfg.existingSeed.seed1] : [bad('尚未填写')] }] : []),
    { id: 'eye', label: '测种配置', say: [fileName(p.eyeId), eyeBad ? bad(eyeBad) : !!eye?.npc && `NPC 数 ${eye.npc}`, !!eye && !!drafts[eye.id] && '未保存'] },
    { id: 'scripts', label: '脚本', say: starter ? ['由程序完成，不用脚本'] : [lost.length > 0 && bad(`尚缺${lost.join('、')}`), isAuto('seed', cfg) && !lost.includes('测种脚本') && '测种由程序完成', isAuto('advance', cfg) && !lost.includes('过帧脚本') && '过帧由程序完成', isAuto('shiny', cfg) ? '撞闪由程序完成' : !!cfg.scripts.shiny && !lost.includes('撞闪脚本') && `撞闪「${fileName(cfg.scripts.shiny)}」`,
      autoReverse(cfg) && '反查由程序完成', off.length === 3 ? '其余未启用' : off.length ? `未启用${off.join('、')}` : '其余均已就绪', !!cfg.scripts.transition && '含过场', cfg.escapeContinue && '逃跑续搜'] },
    { id: 'timing', label: '时机', say: [`delay ${p.delay.nextEstimate} 帧`, p.zeroNeed ? bad('判闪阈值须大于 0') : p.threshold === 0 ? '自动判闪已关闭' : `判闪阈值 ${p.threshold.toFixed(2)} 秒`] },
    { id: 'more', label: '其他', say: [!starter && `搜索上限 ${fmtFrames(cfg.range)}`, cfg.autoRecordOnShiny ? '出闪自动录像' : '出闪不录像', ...changed] },
  ];
  for (const it of items) { it.bad = p.bad[it.id]; it.tour = `hunt-item-${it.id}`; }

  return (
    <div className="hs hunt-cfg" data-topic={topic || 'rest'}>
      <TargetTint own id={t.species} shiny={shiny} />
      <header className="hs-head">
        {topic && <button className="hs-home" onClick={back} aria-label={`返回${spName(t.species)}`} title="收起（Esc）" data-testid="stage-home"><Mark /><TargetTile className="hs-tile" id={t.species} shiny={shiny} /></button>}
        <Glide of={who} when={!topic} />
        <div ref={who} className="hs-who" data-tour="hunt-target">
          <button ref={stage.home} className={'hs-name' + (p.bad.target ? ' bad' : '')} onClick={(e) => { mark(e, topic !== 'target'); openTarget('species'); }} title="更换目标" data-testid="change-target"><span data-testid="target-name">{spName(t.species)}</span><I.sliders s={17} /></button>
          <div className="hs-conds">
            {t.groups.map((g, i) => {
              const bad = groupConflicts(t.species, g).length > 0;
              return (
                <button key={i} className={'hs-cond' + (bad ? ' bad' : '')} onClick={(e) => { mark(e, topic !== 'target'); openTarget(i); }} title="编辑此组条件" data-testid="target-group">
                  {t.groups.length > 1 && <i>第 {i + 1} 组</i>}
                  <span>{groupParts(g).map((x, k) => <span key={x.k}>{k > 0 && '、'}{x.k !== 'shiny' && x.k !== 'natures' && `${x.label} `}<span className={x.k === 'shiny' && isShinyFilter(g.shiny) ? 'gold' : undefined}>{x.text}</span></span>)}{bad && '（无法命中）'}</span>
                </button>
              );
            })}
            {p.syncText && <button className="hs-cond" onClick={(e) => { mark(e, topic !== 'target'); openTarget(0); }}><span>{p.syncText}</span></button>}
            {p.canStarter && <label className="hs-cond hs-auto" data-testid="starter-toggle"><input className="switch" type="checkbox" checked={cfg.starterAuto} onChange={(e) => p.set({ starterAuto: e.target.checked, ...(e.target.checked && cfg.start === 'correction' ? { start: 'capture' as const } : {}) })} />御三家全自动</label>}
          </div>
          {conflict && <p className="hs-warn" role="alert" data-testid="version-conflict">{conflict} <button className="btn link" onClick={openSaves}>切换存档</button></p>}
        </div>
        <div className="hs-acts">
          {p.save && <button className="btn ghost" onClick={() => { p.save!.drop(); back(); }} disabled={p.save.busy}>放弃</button>}
          {p.save && <button className="btn" onClick={p.save.run} disabled={p.save.busy || p.save.off} title={p.saveNote || '启动时亦会自动保存'} data-testid="save-config">保存</button>}
          {topic && <button className="btn hs-done" onClick={back} data-testid="stage-done">完成</button>}
          {p.saveNote && <small>{p.saveNote}</small>}
        </div>
      </header>

      {!topic ? (
        <div className="hs-scene"><div className="hs-in">
          <Target species={t.species} shiny={shiny} starter={starter} delay={p.delay.nextEstimate} onOpen={p.openDelay}>
            <button className="hs-hero" onClick={() => openTarget('species')} aria-label="更换目标" tabIndex={-1}><TargetTile className="hs-tile" id={t.species} shiny={shiny} /></button>
          </Target>
        </div></div>
      ) : (
        <section ref={stage.body} key={topic} tabIndex={-1} className={'hs-body at-' + topic} data-testid={'stage-' + topic} data-tour="hunt-stage">
          {topic === 'target' && (
            <TargetPanel key={seq} at={at} value={t} version={version}
              onChange={(target) => p.set({ target, starterAuto: isStarter(target.species) ? cfg.starterAuto : false })}
              extra={!starter && <SyncRow cfg={cfg} set={p.set} />} />
          )}
          {topic === 'eye' && <EyeStage id={p.eyeId} fixed={starter} list={p.seedCfgs} onPick={(id) => p.set({ seedConfigId: id })} />}
          {topic === 'scripts' && <ScriptStage p={p} load={scripts} slot={slot} setSlot={setSlot} flash={flash} />}
          {topic === 'timing' && <TimingStage p={p} flash={flash} />}
          {topic === 'more' && <><h2>其他设置</h2><div className="hs-rows">{p.rows.record}{p.rows.wake}{!starter && p.rows.search}</div></>}
          {topic === 'seed' && <SeedStage cfg={cfg} set={p.set} />}
        </section>
      )}

      <footer className="hs-foot" data-tour="hunt-options">{p.optsEl}</footer>
      <StageSide items={items} stage={stage}>{p.statusEl}{p.startEl}</StageSide>
      {p.modals}
    </div>
  );
}

function SyncRow({ cfg, set }: Pick<StageProps, 'cfg' | 'set'>) {
  const mode = cfg.syncMode ?? 'off';
  return (
    <div className="hs-sync">
      <label htmlFor="hunt-sync-mode">队首<HintIcon>选择存档中当前的队首，游戏重开后以此为准。条件含身高或体重时会同时查询两张表，需要更换队首时由过帧脚本完成（注入 $精灵切换开关 = 1）。红圣菇与美梦神共用撞闪脚本，自动注入 _瞬移精灵槽位。</HintIcon></label>
      <select className="sel" id="hunt-sync-mode" value={mode} onChange={(e) => set({ syncMode: e.target.value as HuntSyncMode })}>
        <option value="off">不作限定</option><option value="noSync">普通特性（双表）</option><option value="sync">同步特性（双表）</option>
      </select>
      {mode !== 'off' && <select className="sel" aria-label="同步性格" value={cfg.syncNature ?? ''} onChange={(e) => set({ syncNature: e.target.value })}>
        <option value="">选择同步性格</option>{natureOptions().map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
      </select>}
      {(cfg.scripts.sync_switch || cfg.scripts.sync_shiny) && <small className="dim">配置文件中仍留有旧版同步脚本，运行时采用过帧与撞闪脚本。</small>}
    </div>
  );
}

// ───────── 测种配置 ─────────
/**
 * NPC 数和时序参数。NPC 数一直参与推算；时间延迟等五项是「1 PK NPC 校正」成功后走 Timeline 才读的（SPEC-03），
 * 开关关着时改了也没有作用，所以收起来。没填好的时间延迟会挡住开始，不能跟着藏起来；
 * 补填时等焦点离开再收，否则「2.5」敲到「2」就算填好了，后面的数字没有地方落。
 */
export function SeedParams({ c }: { c: SeedConfig }) {
  const v = withDraft(c, useStore((s) => s.seedDrafts)), a = v.advanced, lock = !!c.locked?.some((k) => k !== 'template');
  const adv = (k: keyof typeof a, n: number) => editSeedDraft(c, { advanced: { ...a, [k]: n } });
  const num = (label: string, value: number, on: (n: number) => void, min: number, max: number, unit?: string) => (
    <label className="hs-par"><span>{label}</span>{lock ? <b className="num">{value}{unit && ` ${unit}`}</b> : <NumInput value={value} min={min} max={max} suffix={unit} onChange={on} aria-label={label} />}</label>
  );
  const badTime = !lock && !validSeedTimeDelay(a.timeDelay), [typing, setTyping] = useState('');
  return (
    <div className="hs-pars" data-testid="seed-params">
      <div className="wide">
        {num('NPC 数', v.npc, (npc) => editSeedDraft(c, { npc }), 0, 99)}
        {/* SPEC-03: 过场后有宝可梦走动时该采 20 眨，两种采法都写明，玩家可以保留关闭。 */}
        <label className="hs-par"><span>1 PK NPC 校正<small>{c.kind === 'transition' ? '过场后有宝可梦走动时开启，记录 20 次眨眼；关闭时记录 7 次' : '场景内有 1 只走动的宝可梦时开启'}</small></span>
          {lock ? <b>{v.onePkNpc ? '开启' : '关闭'}</b> : <input type="checkbox" className="switch" checked={v.onePkNpc} onChange={(e) => editSeedDraft(c, { onePkNpc: e.target.checked })} data-testid="par-onepk" />}</label>
      </div>
      {(v.onePkNpc || badTime || typing === c.id) && <>
        <div>
          <label className="hs-par"><span>时间延迟</span>{lock ? <b className="num">{a.timeDelay} 秒</b> : (
            <span className="row hs-unit"><input className="inp num" type="number" min={0} step="any" value={Number.isFinite(a.timeDelay) ? a.timeDelay : ''} aria-label="时间延迟" aria-invalid={badTime} onFocus={() => setTyping(c.id)} onBlur={() => setTyping('')} onChange={(e) => adv('timeDelay', e.currentTarget.valueAsNumber)} data-testid="par-time" /><i>秒</i></span>)}</label>
          {badTime && <p className="hs-warn">时间延迟须为不小于 0 的秒数。</p>}
          {num('帧数延迟', a.advanceDelay, (n) => adv('advanceDelay', n), 0, 9999, '帧')}
          {num('帧数延迟 2', a.advanceDelay2, (n) => adv('advanceDelay2', n), 0, 9999, '帧')}
        </div>
        <div>
          {num('Timeline NPC 数', a.timelineNpc, (n) => adv('timelineNpc', n), -1, 99)}
          {num('宝可梦 NPC 数', a.pokemonNpc, (n) => adv('pokemonNpc', n), 0, 99)}
        </div>
      </>}
    </div>
  );
}

/** 换一份、看它在当前画面上的匹配度、改阈值和 NPC 数，都在这里，不用开弹窗。 */
function EyeStage({ id, fixed, list, onPick }: { id: string; fixed: boolean; list: SeedConfig[]; onPick: (id: string) => void }) {
  const drafts = useStore((s) => s.seedDrafts), base = list.find((c) => c.id === id), need = (base && withDraft(base, drafts))?.threshold ?? 0;
  useEffect(() => { setUi({ eyeShow: true }); return () => setUi({ eyeShow: false }); }, []);
  // 监看画面可能收着，匹配分数由这里自己请求。
  useEyePreview(true);
  return (
    <>
      <h2>测种配置</h2>
      <SeedPick id={id} kinds={['normal']} fixed={fixed} list={list} scope="hunt.seed" testId="seed-config" label="测种配置" onPick={onPick} />
      {/* SPEC-38：对不上画面不算出错，测种前会自动寻找。 */}
      <SeedMatch base={base} id={id} need={need} calm="当前画面未识别到眼睛，测种前将自动寻找" />
      <p className="hs-p" data-testid="auto-eye-note">没有眼睛模板，或模板对不上画面时，程序会放大画面、找到眼睛并划定范围。请先在 Switch 主机的设置中开启“缩放”。</p>
      {base && <div className="hs-scroll"><h3>NPC 与时序{base.locked?.length ? <small>御三家全自动固定采用此组参数</small> : base.usedBy.length > 1 && <small>{base.usedBy.join('、')}共用此配置</small>}</h3><SeedParams c={base} /></div>}
    </>
  );
}

// ───────── 过场 ─────────
/** 过场要三样东西配齐：跑哪个脚本、离目标多近时跑、跑完用哪份测种配置重新校正。 */
function TransitionPart({ p, load }: { p: StageProps; load: Scripts }) {
  // SPEC-02：预留是 0 时选了脚本也不过场，那份测种配置用不上。
  const { cfg } = p, { files } = load, value = cfg.scripts.transition ?? '', on = !!value, keep = cfg.transitionReserve, runs = on && keep > 0;
  const base = p.seedCfgs.find((c) => c.id === cfg.transitionConfigId && c.kind === 'transition');
  const row = (f: ScriptFile): SSOption<string> => ({ value: f.path, label: fileName(f.path), group: f.category === 'transition' ? '过场脚本' : '其他脚本', keywords: f.path });
  const options = [{ value: '', label: '不使用' }, ...files.filter((f) => f.category === 'transition').map(row), ...files.filter((f) => f.category !== 'transition').map(row)];
  if (value && !files.some((f) => f.path === value)) options.splice(1, 0, { value, label: load.loading || load.error ? fileName(value) : `${fileName(value)}（未找到）` });
  return (
    <div className="hs-via" data-testid="transition-part">
      <div className="hs-viar"><span>过场脚本</span><SearchSelect value={value} options={options} onChange={(v) => p.setScript('transition', v || null)} testId="pick-transition" ariaLabel="过场脚本" emptyText="没有名称相符的脚本" /><LoadError load={load} /></div>
      <fieldset disabled={!on}>
        <div className="hs-viar"><span>过场预留帧数</span><NumInput value={keep} min={0} max={4_294_967_295} step={10000} suffix="帧" onChange={(v) => p.set({ transitionReserve: Math.trunc(v) })} aria-label="过场预留帧数" data-testid="transition-reserve" />
          <p>{on ? huntTransitionHint(keep) : '选定过场脚本后生效。'}</p></div>
        <div className="hs-viar"><span>过场后的测种配置</span>
          <SeedPick id={cfg.transitionConfigId} kinds={['transition']} list={p.seedCfgs} scope="hunt.transition" testId="transition-config" label="过场后的测种配置" placeholder="请选择过场配置" focusSeq={p.focus?.slot === 'transitionConfig' ? p.focus.seq : undefined} onPick={(id) => p.set({ transitionConfigId: id || undefined })} />
          {/* SPEC-10：过场校正连败两次按轮次策略重开，不回到原地重测。 */}
          {runs && (base ? <p>过场后据此重新校正，至多 2 次；均未成功则进入下一轮。</p> : <p className="hs-warn">过场后须据此重新校正，请选择一份。</p>)}</div>
        {on && base && <SeedParams c={base} />}
      </fieldset>
    </div>
  );
}

// ───────── 脚本 ─────────
/** 左边是一轮里先后用到的脚本，一颗珠子一个；右边直接是文件，点一下就换。 */
export function ScriptStage({ p, load, slot, setSlot, flash }: { p: StageProps; load: Scripts; slot: SlotKey; setSlot: (s: SlotKey) => void; flash: number }) {
  const { cfg } = p;
  if (p.starter) return <><h2>由程序完成，不用脚本</h2><p className="hs-p">{p.starterNote}</p></>;
  const [, name, cat] = SLOTS.find(([k]) => k === slot)!, value = cfg.scripts[slot], item = p.byId(slot);
  const missing = item?.required && item.status === 'missing', gone = missing && value;
  const off = slot === 'escape' && !cfg.escapeContinue;
  // SPEC-40/41/43：能由程序完成的测种、过帧、撞闪，不选脚本即由程序完成。SPEC-42：反查另有「不使用」，须选了才由程序完成。
  const auto = canAuto(slot, cfg), byProgram = isAuto(slot, cfg), park = isParkSpecies(cfg.target.species);
  // 目前只在玫瑰公园实测过，其余定点步骤相同。
  const untested = park ? '' : '此宝可梦尚未实机验证，首次使用请留意画面。';
  const why: Record<SlotKey, string> = {
    seed: byProgram ? `每轮关闭并重开游戏，读档后使用钓竿，让主角正对镜头。${park ? '存档须正对石台' : '存档处须能使用钓竿'}，桌面光标须停在珍钻上，玩家存档里须填对钓竿的方向。${untested}` : value || cfg.start === 'script' ? `${{ script: '', capture: '首轮直接捕获，自第二轮起', correction: '首轮从校正开始，自第二轮起' }[cfg.start]}每轮开始时运行，将角色带回双眼可见的位置。` : '不选亦可运行本轮，但进入下一轮须重开游戏，届时将停机。',
    advance: value ? '距目标尚远时，用于快速推进帧数。' : byProgram ? `距目标超过等待上限时，退出放大并翻图鉴推进帧数，再使用钓竿回到测种的画面。玩家存档里须填对钓竿的方向。${untested}` : '不选则原地等待，等待上限须不小于搜索上限。',
    transition: value ? '运行后再次校正，随后撞闪。' : '不过场。仅当撞闪前须先进入对战场景时才需要。',
    shiny: value ? `距目标 ${p.delay.nextEstimate + flash} 帧时启动，其中 ${flash} 帧为脚本内部等待。` : byProgram ? '到达触发帧时放上石板并走向宝可梦，进入战斗即停手。存档须正对石台，并持有对应的石板。' : '到达触发帧时运行，与目标相遇。',
    reverse: byProgram ? '未出闪时用大师球捕捉，再查看训练家笔记反查，得出本轮的实测 delay。队伍须空出一个位置，并带有大师球。' : value ? '未出闪时捕捉目标并反查，得出本轮的实测 delay。' : '不选则不反查，亦不积累 delay 样本。',
    escape: off || value ? p.escapeHint + '。' : '不选则未出闪时以反查脚本收尾。',
  };
  const slots = SLOTS.map(([key, label]) => {
    const v = key === 'escape' && !cfg.escapeContinue ? null : cfg.scripts[key], it = p.byId(key), own = it?.required && it.status === 'missing', via = p.byId('transitionConfig');
    const need = key !== 'transition' || own ? '' : via?.required && via.status === 'missing' ? '尚缺测种配置' : p.badTime && p.badTime !== p.eyeId ? '时间延迟无效' : '';
    return { key, label, value: v, bad: need || (own ? (v ? `${fileName(v)}（不可用）` : '尚未选择') : undefined) };
  });
  return (
    <>
      <h2 className={missing ? 'warn-t' : undefined}>{off ? '逃跑续搜未开启' : gone ? `${name}脚本「${fileName(value)}」不可用` : value ? `${name}脚本「${fileName(value)}」` : missing ? `尚未选择${name}脚本` : byProgram ? `${name}由程序完成` : `未启用${name}脚本`}</h2>
      <p className="hs-p">{gone ? item?.detail ?? item?.why ?? '请另选脚本，或确认该文件是否仍在原处。' : why[slot]}</p>
      <div className="hs-pick">
        <SlotString slots={slots} slot={slot} onPick={setSlot} />
        <div className="hs-files">
          {slot === 'transition' ? <TransitionPart p={p} load={load} /> : <>
            {slot === 'escape' && <label className="hs-sw"><input className="switch" type="checkbox" checked={cfg.escapeContinue} onChange={(e) => p.set({ escapeContinue: e.target.checked })} />未出闪时逃跑，于本轮继续搜索</label>}
            {slot === 'escape' && cfg.escapeContinue && p.threshold === 0 && <p className="hs-warn">须先将判闪阈值设为大于 0。</p>}
            {!off && <ScriptFiles load={load} value={value} category={cat} label={`${name}脚本`} none={slot !== 'reverse' && auto ? '由程序完成' : slot === 'shiny' ? false : slot !== 'seed' || cfg.start !== 'script'} builtin={slot === 'reverse' && auto ? { on: byProgram, pick: () => p.set({ reverseAuto: true, scripts: { ...cfg.scripts, reverse: null } }) } : undefined}
              onPick={(path) => slot === 'reverse' ? p.set({ reverseAuto: false, scripts: { ...cfg.scripts, reverse: path } }) : p.setScript(slot, path)} />}
          </>}
        </div>
      </div>
    </>
  );
}

// ───────── 时机 ─────────
/** delay 和判闪阈值都是数得清的东西，和运行页一样一颗珠子一帧、一颗珠子一秒。 */
function TimingStage({ p, flash }: { p: StageProps; flash: number }) {
  const { delay, threshold: need, starter } = p, n = delay.nextEstimate, fixed = delay.strategy === 'fixed', max = starter ? STARTER_DELAY_LIMIT - 1 : MAX_HUNT_DELAY;
  const wait = starter ? 0 : flash, lane = Array.from({ length: Math.min(LANE, wait + n) }, (_, i) => (i < wait ? BEAD.coral : BEAD.mint));
  const setNeed = (v: number) => p.set(starter ? { starterShinyThresholdSec: v } : { shinyThresholdSec: v });
  // 数字框按 Esc 时整份退回。只把数值写回去会给这只精灵留下一条没改过的固定 delay。
  const before = useRef(p.cfg), keep = () => { before.current = p.cfg; }, undo = () => { if (p.cfg !== before.current) p.restore(before.current); };
  const lead = `距目标 ${fmtInt(wait + n)} 帧时启动撞闪`;
  return (
    <>
      <div className="hs-now">
        <BigNum value={n} min={0} max={max} disabled={!fixed} label="delay（帧）" onChange={p.setDelay} onFocus={keep} onUndo={undo} testId="delay-num" />
        <div className="bd-text"><h2>帧 delay</h2><p>{fixed ? lead : `依「${STRATEGY[delay.strategy]}」策略估算，${lead}`}</p></div>
        {fixed && <Steps value={n} by={1} min={0} max={max} onChange={p.setDelay} what=" delay" />}
      </div>
      <BeadField colors={lane} rows={LANE_ROWS} cols={LANE_COLS} more={wait + n > LANE} className="hs-lane" />
      <div className="hs-cap num">
        {wait > 0 && <span style={{ color: 'var(--coral-tx)' }}>闪帧 {wait}</span>}<span style={{ color: 'var(--mint-tx)' }}>delay {fmtInt(n)}</span>
        {wait + n > LANE && <span className="dim">图中仅绘前 {LANE} 颗</span>}
        <span className="sp" /><button className="btn link" onClick={p.openDelay} data-testid="delay-btn">策略与样本</button>
      </div>
      <div className="hs-now hs-now2">
        <BigNum value={need} digits={2} min={starter ? 0.05 : 0} max={300} label="判闪阈值（秒）" onChange={setNeed} onFocus={keep} onUndo={undo} testId="shiny-num" />
        {/* SPEC-12：御三家看的第二段是战斗按钮，托管与否都一样。 */}
        <div className="bd-text"><h2>{need === 0 ? '自动判闪已关闭' : '秒判闪阈值'}</h2><p className={p.zeroNeed ? 'warn-t' : undefined}>{p.zeroNeed ? `${starter ? '御三家全自动' : '逃跑续搜'}以判闪结果为据，须大于 0` : need === 0 ? '撞闪与反查照常进行，出闪时不会自动停机' : `${p.canStarter ? '自放出宝可梦至战斗按钮出现' : '两段出场文字'}的间隔达到此值即停机${starter ? '' : '，设为 0 则关闭'}`}</p></div>
        <Steps value={need} by={0.05} min={starter ? 0.05 : 0} max={300} digits={2} onChange={setNeed} what="判闪阈值" />
      </div>
      <BeadField colors={Array.from({ length: Math.min(10, Math.ceil(need)) }, () => BEAD.gold)} last={need > 10 ? 1 : need - Math.ceil(need) + 1} rows={1} cols={10} className="hs-secs" />
    </>
  );
}

// ───────── 已有 Seed ─────────
/** 粘贴的 Seed 可能带 `0x` 或空格。先去掉再截到 16 位，不能先截断，否则会少掉末尾几位。 */
export const cleanSeed = (raw: string) => raw.toUpperCase().replace(/\s/g, '').replace(/^0X/, '').replace(/[^0-9A-F]/g, '').slice(0, 16);
function SeedStage({ cfg, set }: Pick<StageProps, 'cfg' | 'set'>) {
  const v = { seed0: '', seed1: '', adv: 0, ...cfg.existingSeed };
  const row = (key: 'seed0' | 'seed1', label: string) => (
    <label><span>{label}</span><input className="num" value={v[key]} placeholder="16 位十六进制" spellCheck={false} autoFocus={key === 'seed0'} data-testid={key}
      onChange={(e) => set({ existingSeed: { ...v, [key]: cleanSeed(e.target.value) } })} /></label>
  );
  return (
    <>
      <h2>自已有 Seed 开始</h2><p className="hs-p">先校正当前所在帧，再搜索目标。</p>
      <div className="hs-seed">
        {row('seed0', 'Seed0')}{row('seed1', 'Seed1')}
        <label><span>推进约</span><input className="num" inputMode="numeric" value={v.adv || ''} placeholder="0" onChange={(e) => set({ existingSeed: { ...v, adv: Number(e.target.value.replace(/\D/g, '').slice(0, 10)) } })} /><em>帧</em></label>
      </div>
    </>
  );
}
