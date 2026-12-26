import { useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import type { HuntConfig, HuntDelay, HuntScriptSlot, HuntSyncMode, PreflightItem, ScriptFile, SeedConfig } from '../contract/types';
import { DEFAULT_HUNT_PROFILE, huntTransitionHint, MAX_HUNT_DELAY, STARTER_DELAY_LIMIT, STRATEGY } from '../lib/hunt';
import { versionConflict } from '../lib/saves';
import { groupConflicts, groupParts, isShinyFilter, wantsShiny } from '../lib/target';
import { fmtInt } from '../lib/format';
import { errorText } from '../lib/frames';
import { isStarter, spName } from '../data/game';
import { getState, setUi, useEyePreview, useStore } from '../store';
import { editSeedDraft, withDraft } from '../lib/seed-drafts';
import { validSeedTimeDelay } from '../lib/seedConfig';
import { motionScale } from '../ui/RunBeads';
import { openSaves } from '../ui/Saves';
import { HintIcon, NumInput, TargetTint } from '../ui/common';
import { Glide, TargetTile, useSideSlot } from '../ui/handoff';
import { I } from '../ui/icons';
import { listScripts } from '../ui/ScriptPicker';
import { SearchSelect, natureOptions, type SSOption } from '../ui/SearchSelect';
import { SeedMatch, SeedPick } from '../ui/SeedPick';
import { Mark, Target } from '../ui/Target';
import { TargetPanel } from './HuntTarget';

/**
 * 配置页的舞台。台上只有一个主角：平时是站在台子上的目标精灵，点右边清单里的哪一项，精灵就缩到左上角
 * （和运行页同一个位置），那一项占满舞台直接改。改动立即写进草稿，不用确定，也可以直接点开始。
 */
type Topic = 'target' | 'eye' | 'scripts' | 'timing' | 'more' | 'seed';
type SlotKey = 'seed' | 'advance' | 'transition' | 'shiny' | 'reverse' | 'escape';

const file = (name?: string | null) => name?.replace(/\.(txt|json|ecs)$/i, '') ?? '';
const frames = (n: number) => (n >= 10000 ? `${+(n / 10000).toFixed(2)} 万帧` : `${fmtInt(n)} 帧`);

/** 半句话。`bad` 标出有问题、要点进去改的那半句。 */
type Say = string | false | undefined | { bad: string };
const bad = (text: string) => ({ bad: text });
/** 一项设置写成一句话。放不下时在逗号后换行，不从半句中间断开。 */
function Sentence({ say, sep }: { say: Say[]; sep: string }) {
  const parts = say.filter((x): x is string | { bad: string } => !!x);
  return <span className="v num">{parts.map((x, i) => <span key={i} className={typeof x === 'string' ? undefined : 'no'}>{typeof x === 'string' ? x : x.bad}{i < parts.length - 1 && sep}</span>)}</span>;
}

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
  const [topic, setTopic] = useState<Topic | ''>('');
  const [at, setAt] = useState<'species' | number>('species');
  const [slot, setSlot] = useState<SlotKey>('shiny');
  const [seq, setSeq] = useState(0);
  const side = useSideSlot();
  const body = useRef<HTMLElement>(null), who = useRef<HTMLDivElement>(null);
  const scripts = useScripts(topic === 'scripts'), files = scripts.files;
  const flash = Number(files.find((f) => f.path === cfg.scripts.shiny)?.params._闪帧 ?? 0) || 0;
  const back = () => setTopic('');
  // 键盘点开一项时焦点跟着上台，收起后回到原来那一行（目标回到精灵名）。鼠标点开的不动焦点，免得框线乱闪。
  const list = useRef<HTMLUListElement>(null), name = useRef<HTMLButtonElement>(null), was = useRef<Topic | ''>(''), byKey = useRef(false);
  useEffect(() => {
    const left = was.current;
    was.current = topic;
    if (topic) { if (byKey.current && !body.current?.contains(document.activeElement)) body.current?.focus({ preventScroll: true }); }
    else if (left && document.activeElement === document.body) (list.current?.querySelector<HTMLElement>(`[data-topic=${left}]`) ?? name.current)?.focus({ preventScroll: true });
    byKey.current = false;
  }, [topic]);
  const openTarget = (where: 'species' | number) => { setAt(where); setSeq((n) => n + 1); setTopic('target'); };

  // 启动检查里的「去补齐」直接把缺的那一项请上台。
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
  useEffect(() => {
    if (!topic) return;
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || getState().ui.popover || document.querySelector('.modal, .ab-pop:not([hidden])')) return;
      back();
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, [topic]);

  const shiny = wantsShiny(t.species, t.groups), version = (cfg.profile ?? DEFAULT_HUNT_PROFILE).version, conflict = versionConflict(t.species, version);
  const drafts = useStore((s) => s.seedDrafts), saved = p.seedCfgs.find((c) => c.id === p.eyeId), eye = saved && withDraft(saved, drafts);
  const lost = SLOTS.filter(([k]) => { const it = p.byId(k); return it?.required && it.status === 'missing'; }).map(([, l]) => l as string);
  const via = p.byId('transitionConfig');
  if (via?.required && via.status === 'missing') lost.push('过场的测种配置');
  else if (p.badTime && p.badTime !== p.eyeId) lost.push('过场的时间延迟');
  // 其余脚本只说例外：都选了就一句带过，少了哪个才点名。
  const off = SLOTS.filter(([k, l]) => ['seed', 'advance', 'reverse'].includes(k) && !cfg.scripts[k] && !lost.includes(l)).map(([, l]) => l);
  const changed = [cfg.wakeBeforeCapture === false && '不唤醒画面',
    ...(starter ? [] : [cfg.maxWait !== 300 && `最多等 ${frames(cfg.maxWait)}`, (cfg.reverseWindow ?? 500) !== 500 && `反查窗口 ${fmtInt(cfg.reverseWindow ?? 500)} 帧`,
      (cfg.correction.maxAdv !== 900_000 || cfg.correction.attempts !== 2 || cfg.correction.onFail !== 'nextRound' || cfg.transitionReserve !== 500_000) && '校正改过'])];
  // 清单里每一项是一句话，用逗号连起来。只有出问题的那半句变橙。
  const eyeBad = !eye ? '找不到这份配置' : p.badTime === p.eyeId ? '时间延迟没填好' : p.bad.eye ? p.byId('seedConfig')?.detail ?? p.byId('seedConfig')?.why ?? '还不能用' : '';
  const items: { id: Topic; label: string; say: Say[] }[] = [
    ...(cfg.start === 'correction' ? [{ id: 'seed' as const, label: 'Seed', say: cfg.existingSeed?.seed0 ? [cfg.existingSeed.seed0, cfg.existingSeed.seed1] : [bad('还没填')] }] : []),
    { id: 'eye', label: '测种配置', say: [file(p.eyeId), eyeBad ? bad(eyeBad) : !!eye?.npc && `${eye.npc} 个 NPC`, !!eye && !!drafts[eye.id] && '改过'] },
    { id: 'scripts', label: '脚本', say: starter ? ['用内置的，不用选'] : [lost.length > 0 && bad(`还缺${lost.join('、')}`), !!cfg.scripts.shiny && !lost.includes('撞闪') && `撞闪用${file(cfg.scripts.shiny)}`,
      off.length === 3 ? '其余都没选' : off.length ? `没选${off.join('、')}` : '其余已选好', !!cfg.scripts.transition && '有过场', cfg.escapeContinue && '逃跑续搜'] },
    { id: 'timing', label: '时机', say: [`delay ${p.delay.nextEstimate}`, p.zeroNeed ? bad('判闪阈值不能是 0') : p.threshold === 0 ? '不自动判闪' : `满 ${p.threshold.toFixed(2)} 秒算出闪`] },
    { id: 'more', label: '其他', say: [!starter && `搜 ${frames(cfg.range)}`, cfg.autoRecordOnShiny ? '出闪录像' : '出闪不录像', ...changed] },
  ];

  return (
    <div className="hs hunt-cfg" data-topic={topic || 'rest'}>
      <TargetTint own id={t.species} shiny={shiny} />
      <header className="hs-head">
        {topic && <button className="hs-home" onClick={back} aria-label={`回到${spName(t.species)}`} title="收起（Esc）" data-testid="stage-home"><Mark /><TargetTile className="hs-tile" id={t.species} shiny={shiny} /></button>}
        <Glide of={who} when={!topic} />
        <div ref={who} className="hs-who" data-tour="hunt-target">
          <button ref={name} className={'hs-name' + (p.bad.target ? ' bad' : '')} onClick={(e) => { byKey.current = !e.detail && topic !== 'target'; openTarget('species'); }} title="换精灵" data-testid="change-target"><span data-testid="target-name">{spName(t.species)}</span><I.sliders s={17} /></button>
          <div className="hs-conds">
            {t.groups.map((g, i) => {
              const bad = groupConflicts(t.species, g).length > 0;
              return (
                <button key={i} className={'hs-cond' + (bad ? ' bad' : '')} onClick={(e) => { byKey.current = !e.detail && topic !== 'target'; openTarget(i); }} title="改这组条件" data-testid="target-group">
                  {t.groups.length > 1 && <i>第 {i + 1} 组</i>}
                  <span>{groupParts(g).map((x, k) => <span key={x.k}>{k > 0 && '、'}{x.k !== 'shiny' && x.k !== 'natures' && `${x.label} `}<span className={x.k === 'shiny' && isShinyFilter(g.shiny) ? 'gold' : undefined}>{x.text}</span></span>)}{bad && '（不会命中）'}</span>
                </button>
              );
            })}
            {p.syncText && <button className="hs-cond" onClick={(e) => { byKey.current = !e.detail && topic !== 'target'; openTarget(0); }}><span>{p.syncText}</span></button>}
            {p.canStarter && <label className="hs-cond hs-auto" data-testid="starter-toggle"><input className="switch" type="checkbox" checked={cfg.starterAuto} onChange={(e) => p.set({ starterAuto: e.target.checked, ...(e.target.checked && cfg.start === 'correction' ? { start: 'capture' as const } : {}) })} />御三家全自动</label>}
          </div>
          {conflict && <p className="hs-warn" role="alert" data-testid="version-conflict">{conflict} <button className="btn link" onClick={openSaves}>切换存档</button></p>}
        </div>
        <div className="hs-acts">
          {p.save && <button className="btn ghost" onClick={() => { p.save!.drop(); back(); }} disabled={p.save.busy}>放弃</button>}
          {p.save && <button className="btn" onClick={p.save.run} disabled={p.save.busy || p.save.off} title={p.saveNote || '点开始也会自动保存'} data-testid="save-config">保存</button>}
          {topic && <button className="btn hs-done" onClick={back} data-testid="stage-done">完成</button>}
          {p.saveNote && <small>{p.saveNote}</small>}
        </div>
      </header>

      {!topic ? (
        <div className="hs-scene"><div className="hs-in">
          <Target species={t.species} starter={starter} delay={p.delay.nextEstimate} onOpen={p.openDelay}>
            <button className="hs-hero" onClick={() => openTarget('species')} aria-label="换精灵" tabIndex={-1}><TargetTile className="hs-tile" id={t.species} shiny={shiny} /></button>
          </Target>
        </div></div>
      ) : (
        <section ref={body} key={topic} tabIndex={-1} className={'hs-body at-' + topic} data-testid={'stage-' + topic} data-tour="hunt-stage">
          {topic === 'target' && (
            <TargetPanel key={seq} at={at} value={t} version={version}
              onChange={(target) => p.set({ target, starterAuto: isStarter(target.species) ? cfg.starterAuto : false })}
              extra={!starter && <SyncRow cfg={cfg} set={p.set} />} />
          )}
          {topic === 'eye' && <EyeStage id={p.eyeId} fixed={starter} list={p.seedCfgs} onPick={(id) => p.set({ seedConfigId: id })} />}
          {topic === 'scripts' && <ScriptStage p={p} files={files} load={scripts} slot={slot} setSlot={setSlot} flash={flash} />}
          {topic === 'timing' && <TimingStage p={p} flash={flash} />}
          {topic === 'more' && <><h2>不常改的几项</h2><div className="hs-rows">{p.rows.record}{p.rows.wake}{!starter && p.rows.search}</div></>}
          {topic === 'seed' && <SeedStage cfg={cfg} set={p.set} />}
        </section>
      )}

      <footer className="hs-foot" data-tour="hunt-options">{p.optsEl}</footer>
      {side && createPortal(
        <>
          <ul className="hs-list" ref={list} data-testid="stage-list">
            {items.map((it) => (
              <li key={it.id}>
                <button className={(topic === it.id ? 'on' : '') + (p.bad[it.id] ? ' bad' : '')} aria-expanded={topic === it.id} onClick={(e) => { byKey.current = !e.detail; if (topic === it.id) back(); else setTopic(it.id); }} data-topic={it.id} data-tour={`hunt-item-${it.id}`}>
                  <span className="k">{it.label}</span><Sentence say={it.say} sep={it.id === 'seed' ? ' ' : '，'} />
                </button>
              </li>
            ))}
          </ul>
          <div className="hs-go hunt-bar">{p.statusEl}{p.startEl}</div>
        </>, side)}
      {p.modals}
    </div>
  );
}

interface Scripts { files: ScriptFile[]; loading: boolean; error: string; reload: () => void }
/** 全部脚本。进页面、切到和离开「脚本」时各读一次，外部新增的文件才看得到。重读期间先显示上一次的。 */
function useScripts(open: boolean): Scripts {
  const [state, setState] = useState<Omit<Scripts, 'reload'>>({ files: [], loading: true, error: '' }), [attempt, setAttempt] = useState(0);
  const connected = useStore((s) => s.connected), session = useStore((s) => s.session);
  useEffect(() => {
    if (!connected) return;
    let live = true;
    listScripts(true).then((files) => { if (live) setState({ files, loading: false, error: '' }); },
      (error: unknown) => { if (live) setState((s) => ({ ...s, loading: false, error: errorText(error) })); });
    return () => { live = false; };
  }, [connected, session, open, attempt]);
  return { ...state, reload: () => setAttempt((n) => n + 1) };
}

function SyncRow({ cfg, set }: Pick<StageProps, 'cfg' | 'set'>) {
  const mode = cfg.syncMode ?? 'off';
  return (
    <div className="hs-sync">
      <label htmlFor="hunt-sync-mode">队首<HintIcon>选存档里现在的队首，重开后以此为准。条件里限了身高或体重时会查两张表，需要换队首就用过帧脚本换（注入 $精灵切换开关 = 1）。红圣菇和美梦神共用撞闪脚本，自动注入 _瞬移精灵槽位。</HintIcon></label>
      <select className="sel" id="hunt-sync-mode" value={mode} onChange={(e) => set({ syncMode: e.target.value as HuntSyncMode })}>
        <option value="off">不管队首</option><option value="noSync">普通精灵（双表）</option><option value="sync">同步精灵（双表）</option>
      </select>
      {mode !== 'off' && <select className="sel" aria-label="同步性格" value={cfg.syncNature ?? ''} onChange={(e) => set({ syncNature: e.target.value })}>
        <option value="">选择同步性格</option>{natureOptions().map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
      </select>}
      {(cfg.scripts.sync_switch || cfg.scripts.sync_shiny) && <small className="dim">旧版的同步脚本还留在配置文件里，运行时用的是过帧和撞闪脚本。</small>}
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
        <label className="hs-par"><span>1 PK NPC 校正<small>{c.kind === 'transition' ? '过场后有宝可梦走动就打开，改采 20 次眨眼；关着采 7 次' : '场景里有 1 只会走动的宝可梦时打开'}</small></span>
          {lock ? <b>{v.onePkNpc ? '开启' : '关闭'}</b> : <input type="checkbox" className="switch" checked={v.onePkNpc} onChange={(e) => editSeedDraft(c, { onePkNpc: e.target.checked })} data-testid="par-onepk" />}</label>
      </div>
      {(v.onePkNpc || badTime || typing === c.id) && <>
        <div>
          <label className="hs-par"><span>时间延迟</span>{lock ? <b className="num">{a.timeDelay} 秒</b> : (
            <span className="row hs-unit"><input className="inp num" type="number" min={0} step="any" value={Number.isFinite(a.timeDelay) ? a.timeDelay : ''} aria-label="时间延迟" aria-invalid={badTime} onFocus={() => setTyping(c.id)} onBlur={() => setTyping('')} onChange={(e) => adv('timeDelay', e.currentTarget.valueAsNumber)} data-testid="par-time" /><i>秒</i></span>)}</label>
          {badTime && <p className="hs-warn">时间延迟要填 0 或更大的秒数。</p>}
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

/** 换一份、看它在当前画面上认不认得出眼睛、改阈值和 NPC 数，都在这里，不用开弹窗。 */
function EyeStage({ id, fixed, list, onPick }: { id: string; fixed: boolean; list: SeedConfig[]; onPick: (id: string) => void }) {
  const base = list.find((c) => c.id === id), cur = withDraftOr(base, useStore((s) => s.seedDrafts));
  const need = cur?.threshold ?? 0;
  useEffect(() => { setUi({ eyeShow: true }); return () => setUi({ eyeShow: false }); }, []);
  // 监看画面可能收着，匹配分数由这里自己请求。
  useEyePreview(true);
  return (
    <>
      <h2>测种配置</h2>
      <SeedPick id={id} kinds={['normal']} fixed={fixed} list={list} scope="hunt.seed" testId="seed-config" label="测种配置" onPick={onPick} />
      <SeedMatch base={base} id={id} need={need} />
      {base && <div className="hs-scroll"><h3>NPC 和时序{base.locked?.length ? <small>御三家全自动固定用这一组</small> : base.usedBy.length > 1 && <small>{base.usedBy.join('、')}也用这份</small>}</h3><SeedParams c={base} /></div>}
    </>
  );
}
const withDraftOr = (c: SeedConfig | undefined, drafts: Parameters<typeof withDraft>[1]) => c && withDraft(c, drafts);

const LoadError = ({ load }: { load: Scripts }) => (load.error ? <p className="hs-warn" role="alert">脚本列表没读到：{load.error} <button className="btn link" onClick={load.reload}>重试</button></p> : null);

// ───────── 过场 ─────────
/** 过场要三样东西配齐：跑哪个脚本、离目标多近时跑、跑完用哪份测种配置重新校正。 */
function TransitionPart({ p, files, load }: { p: StageProps; files: ScriptFile[]; load: Scripts }) {
  // SPEC-02：预留是 0 时选了脚本也不过场，那份测种配置用不上。
  const { cfg } = p, value = cfg.scripts.transition ?? '', on = !!value, keep = cfg.transitionReserve, runs = on && keep > 0;
  const base = p.seedCfgs.find((c) => c.id === cfg.transitionConfigId && c.kind === 'transition');
  const row = (f: ScriptFile): SSOption<string> => ({ value: f.path, label: file(f.path), group: f.category === 'transition' ? '过场脚本' : '其他脚本', keywords: f.path });
  const options = [{ value: '', label: '不用' }, ...files.filter((f) => f.category === 'transition').map(row), ...files.filter((f) => f.category !== 'transition').map(row)];
  if (value && !files.some((f) => f.path === value)) options.splice(1, 0, { value, label: load.loading || load.error ? file(value) : `${file(value)}（未找到）` });
  return (
    <div className="hs-via" data-testid="transition-part">
      <div className="hs-viar"><span>过场脚本</span><SearchSelect value={value} options={options} onChange={(v) => p.setScript('transition', v || null)} testId="pick-transition" ariaLabel="过场脚本" emptyText="没有这个名字的脚本" /><LoadError load={load} /></div>
      <fieldset disabled={!on}>
        <div className="hs-viar"><span>剩多少帧时过场</span><NumInput value={keep} min={0} max={4_294_967_295} step={10000} suffix="帧" onChange={(v) => p.set({ transitionReserve: Math.trunc(v) })} aria-label="过场预留帧数" data-testid="transition-reserve" />
          <p>{on ? huntTransitionHint(keep) : '选了过场脚本才用得上。'}</p></div>
        <div className="hs-viar"><span>过场后用的测种配置</span>
          <SeedPick id={cfg.transitionConfigId} kinds={['transition']} list={p.seedCfgs} scope="hunt.transition" testId="transition-config" label="过场后用的测种配置" placeholder="请选择过场配置" focusSeq={p.focus?.slot === 'transitionConfig' ? p.focus.seq : undefined} onPick={(id) => p.set({ transitionConfigId: id || undefined })} />
          {/* SPEC-10：过场校正连败两次按轮次策略重开，不回到原地重测。 */}
          {runs && (base ? <p>跑完过场用它重新校正，最多 2 次，都不成功就直接进入下一轮。</p> : <p className="hs-warn">过场后要靠它重新校正，需要选一份。</p>)}</div>
        {on && base && <SeedParams c={base} />}
      </fieldset>
    </div>
  );
}

// ───────── 脚本 ─────────
/** 左边是一轮里先后用到的脚本，一颗珠子一个；右边直接是文件，点一下就换。 */
export function ScriptStage({ p, files, load, slot, setSlot, flash }: { p: StageProps; files: ScriptFile[]; load: Scripts; slot: SlotKey; setSlot: (s: SlotKey) => void; flash: number }) {
  const { cfg } = p, [q, setQ] = useState('');
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => { setQ(''); list.current?.scrollTo(0, 0); }, [slot]);
  if (p.starter) return <><h2>用内置脚本，不用选</h2><p className="hs-p">{p.starterNote}</p></>;
  const [, name, cat] = SLOTS.find(([k]) => k === slot)!, value = cfg.scripts[slot], item = p.byId(slot);
  const missing = item?.required && item.status === 'missing', gone = missing && value;
  const key = q.trim().toLowerCase(), found = files.filter((f) => !key || f.path.toLowerCase().includes(key));
  const mine = found.filter((f) => f.category === cat), rest = found.filter((f) => f.category !== cat);
  const off = slot === 'escape' && !cfg.escapeContinue;
  const why: Record<SlotKey, string> = {
    seed: value || cfg.start === 'script' ? '每轮开头先跑它，把角色带回能看见眼睛的位置。' : '不选也能跑这一轮，只是没有脚本能重开，需要下一轮时会停下来。',
    advance: value ? '离目标还远时，用它快速把帧数推过去。' : '不选就原地等，最大等待要不小于搜索上限。',
    transition: value ? '跑完它再校正一次，然后撞闪。' : '不过场。撞闪前要走进对战场景的精灵才用得上。',
    shiny: value ? `离目标还有 ${p.delay.nextEstimate + flash} 帧时启动，其中 ${flash} 帧写在脚本里。` : '到点按下它，遇上目标精灵。',
    reverse: value ? '没出闪就抓下来反查，算出这一轮实际的 delay。' : '不选就不反查，也攒不出 delay 样本。',
    escape: off || value ? p.escapeHint + '。' : '没选逃跑脚本时，没出闪按反查脚本收尾。',
  };
  const row = (f: ScriptFile) => (
    <button key={f.path} className={'hs-file' + (f.path === value ? ' on' : '')} role="option" aria-selected={f.path === value} onClick={() => p.setScript(slot, f.path)}>
      <span className="ellipsis">{file(f.path)}</span>{f.params._闪帧 !== undefined && <small className="num">闪帧 {f.params._闪帧}</small>}{!f.builtin && <small>我的</small>}{f.path === value && <I.check s={15} />}
    </button>
  );
  return (
    <>
      <h2 className={missing ? 'warn-t' : undefined}>{off ? '没开逃跑续搜' : gone ? `${name}脚本${file(value)}不能用` : value ? `${name}用${file(value)}` : missing ? `还没选${name}脚本` : `没选${name}脚本`}</h2>
      <p className="hs-p">{gone ? item?.detail ?? item?.why ?? '换一个脚本，或检查这个文件还在不在。' : why[slot]}</p>
      <div className="hs-pick">
        <ol className="hs-slots" aria-label="一轮里用到的脚本">
          {SLOTS.map(([k, label]) => {
            const v = k === 'escape' && !cfg.escapeContinue ? null : cfg.scripts[k], it = p.byId(k), own = it?.required && it.status === 'missing', via = k === 'transition' && !own && (p.byId('transitionConfig')?.required && p.byId('transitionConfig')?.status === 'missing' ? '缺测种配置' : p.badTime && p.badTime !== p.eyeId ? '时间延迟没填好' : ''), no = own || via;
            return <li key={k}><button className={(k === slot ? 'on' : '') + (v ? ' has' : '') + (no ? ' bad' : '')} aria-current={k === slot} onClick={() => setSlot(k)} data-slot={k}><i /><span><b>{label}</b><small className="ellipsis">{via || (own && !v ? '还没选' : own ? `${file(v)}（不能用）` : file(v) || '不用')}</small></span></button></li>;
          })}
        </ol>
        <div className="hs-files">
          {slot === 'transition' ? <TransitionPart p={p} files={files} load={load} /> : <>
          {slot === 'escape' && <label className="hs-sw"><input className="switch" type="checkbox" checked={cfg.escapeContinue} onChange={(e) => p.set({ escapeContinue: e.target.checked })} />没出闪就逃跑，本轮接着搜</label>}
          {slot === 'escape' && cfg.escapeContinue && p.threshold === 0 && <p className="hs-warn">要先把判闪阈值设成大于 0。</p>}
          {!off && <>
            <label className="spk-q"><I.search s={14} /><input value={q} placeholder="脚本名" aria-label="搜索脚本" spellCheck={false} onChange={(e) => setQ(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && found.length) p.setScript(slot, (mine[0] ?? rest[0]).path);
                if (e.key === 'Escape' && q) { e.preventDefault(); e.stopPropagation(); setQ(''); }
              }} /></label>
            <div className="hs-filel" ref={list} role="listbox" aria-label={`${name}脚本`}>
              {!key && slot !== 'shiny' && (slot !== 'seed' || cfg.start !== 'script') && <button className={'hs-file' + (value ? '' : ' on')} role="option" aria-selected={!value} onClick={() => p.setScript(slot, null)}><span>不用</span>{!value && <I.check s={15} />}</button>}
              {mine.map(row)}
              {rest.length > 0 && <h4>其他脚本</h4>}
              {rest.map(row)}
              <LoadError load={load} />
              {!load.error && !found.length && <p className="hs-p">{load.loading ? '正在读取脚本…' : key ? `没有名字里带「${q.trim()}」的脚本。` : '脚本目录里还没有脚本。'}</p>}
            </div>
          </>}
          </>}
        </div>
      </div>
    </>
  );
}

// ───────── 时机 ─────────
const CORAL = '#ff7b5a', MINT = '#4fe0ab', GOLD = '#ffd23f';

/** delay 和判闪阈值都是数得清的东西，和运行页一样一颗珠子一帧、一颗珠子一秒。 */
function TimingStage({ p, flash }: { p: StageProps; flash: number }) {
  const { delay, threshold: need, starter } = p, n = delay.nextEstimate, fixed = delay.strategy === 'fixed', max = starter ? STARTER_DELAY_LIMIT - 1 : MAX_HUNT_DELAY;
  const wait = starter ? 0 : flash, lane = Array.from({ length: Math.min(LANE, wait + n) }, (_, i) => (i < wait ? CORAL : MINT));
  const setNeed = (v: number) => p.set(starter ? { starterShinyThresholdSec: v } : { shinyThresholdSec: v });
  // 数字框按 Esc 时整份退回。只把数值写回去会给这只精灵留下一条没改过的固定 delay。
  const before = useRef(p.cfg), keep = () => { before.current = p.cfg; }, undo = () => { if (p.cfg !== before.current) p.restore(before.current); };
  const lead = `离目标 ${fmtInt(wait + n)} 帧时启动撞闪`;
  return (
    <>
      <div className="hs-now">
        <BigNum value={n} min={0} max={max} disabled={!fixed} label="delay（帧）" onChange={p.setDelay} onFocus={keep} onUndo={undo} testId="delay-num" />
        <div className="bd-text"><h2>帧 delay</h2><p>{fixed ? lead : `按${STRATEGY[delay.strategy]}估出来的，${lead}`}</p></div>
        {fixed && <Steps value={n} by={1} min={0} max={max} onChange={p.setDelay} what="delay" />}
      </div>
      <BeadField colors={lane} rows={LANE_ROWS} cols={LANE_COLS} more={wait + n > LANE} className="hs-lane" />
      <div className="hs-cap num">
        {wait > 0 && <span style={{ color: 'var(--coral-tx)' }}>闪帧 {wait}</span>}<span style={{ color: 'var(--mint-tx)' }}>delay {fmtInt(n)}</span>
        {wait + n > LANE && <span className="dim">只画了前 {LANE} 颗</span>}
        <span className="sp" /><button className="btn link" onClick={p.openDelay} data-testid="delay-btn">策略和样本</button>
      </div>
      <div className="hs-now hs-now2">
        <BigNum value={need} digits={2} min={starter ? 0.05 : 0} max={300} label="判闪阈值（秒）" onChange={setNeed} onFocus={keep} onUndo={undo} testId="shiny-num" />
        {/* SPEC-12：御三家看的第二段是战斗按钮，托管与否都一样。 */}
        <div className="bd-text"><h2>{need === 0 ? '不自动判闪' : '秒算出闪'}</h2><p className={p.zeroNeed ? 'warn-t' : undefined}>{p.zeroNeed ? `${starter ? '御三家全自动' : '逃跑续搜'}要靠判闪，不能填 0` : need === 0 ? '撞闪和反查照常，只是不会自己停下来' : `${p.canStarter ? '从放出精灵到出现战斗按钮' : '两段出场文字'}隔满这么久就停机${starter ? '' : '，填 0 不判'}`}</p></div>
        <Steps value={need} by={0.05} min={starter ? 0.05 : 0} max={300} digits={2} onChange={setNeed} what="判闪阈值" />
      </div>
      <BeadField colors={Array.from({ length: Math.min(10, Math.ceil(need)) }, () => GOLD)} last={need > 10 ? 1 : need - Math.ceil(need) + 1} rows={1} cols={10} className="hs-secs" />
    </>
  );
}

/** 可以直接改的大数字。输入合法就立即生效，Esc 由 `onUndo` 退回聚焦时的样子。 */
function BigNum({ value, digits = 0, min, max, disabled, label, onChange, onFocus, onUndo, testId }: { onFocus: () => void; onUndo: () => void; value: number; digits?: number; min: number; max: number; disabled?: boolean; label: string; onChange: (v: number) => void; testId: string }) {
  const [draft, setDraft] = useState<string | null>(null), dropped = useRef(false), text = draft ?? value.toFixed(digits);
  return (
    <input className={'bd-n num hs-n' + (text.length > 5 ? ' long' : '')} inputMode="decimal" aria-label={label} disabled={disabled} value={text} style={{ width: `calc(${Math.max(1, [...text].reduce((w, c) => w + (c === '.' ? 0.36 : 1), 0))}ch + 6px)` }} data-testid={testId}
      onFocus={(e) => { onFocus(); dropped.current = false; setDraft(value.toFixed(digits)); const el = e.currentTarget; requestAnimationFrame(() => el.select()); }}
      onChange={(e) => {
        const raw = e.target.value.replace(/[０-９．]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(digits ? /[^\d.]/g : /\D/g, '').slice(0, 10), v = Number(raw);
        setDraft(raw);
        if (raw !== '' && Number.isFinite(v) && v >= min && v <= max) onChange(Math.round(v * 10 ** digits) / 10 ** digits);
      }}
      onBlur={() => { const v = Number(draft); if (!dropped.current && draft && Number.isFinite(v) && (v < min || v > max)) onChange(Math.max(min, Math.min(max, v))); setDraft(null); }}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === 'Enter') e.currentTarget.blur();
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); dropped.current = true; onUndo(); setDraft(null); e.currentTarget.blur(); }
      }} />
  );
}

/** 加减各一颗，按住连着加减。 */
function Steps({ value, by, min, max, digits = 0, onChange, what }: { value: number; by: number; min: number; max: number; digits?: number; onChange: (v: number) => void; what: string }) {
  const live = useRef({ value, onChange }), timer = useRef(0);
  live.current = { value, onChange };
  useEffect(() => () => clearTimeout(timer.current), []);
  const go = (dir: number) => { const v = Math.max(min, Math.min(max, Math.round((live.current.value + dir * by) * 10 ** digits) / 10 ** digits)); if (v !== live.current.value) live.current.onChange(v); };
  const stop = () => clearTimeout(timer.current);
  const btn = (dir: number, icon: ReactNode, text: string) => (
    <button type="button" aria-label={text} onPointerDown={(e) => { if (e.button) return; stop(); go(dir); const again = () => { go(dir); timer.current = window.setTimeout(again, 60); }; timer.current = window.setTimeout(again, 380); }}
      onPointerUp={stop} onPointerLeave={stop} onPointerCancel={stop} onClick={(e) => { if (!e.detail) go(dir); }}>{icon}</button>
  );
  return <span className="hs-steps">{btn(-1, <I.minus s={18} />, `${what}减一点`)}{btn(1, <I.plus s={18} />, `${what}加一点`)}</span>;
}

/** 一列正好 10 颗，扫一眼就能数出大概多少帧。 */
const LANE_ROWS = 10, LANE_COLS = 22, LANE = LANE_ROWS * LANE_COLS;

/** 一片静止的珠子，画法与运行页画布相同，按列从左到右排。数量变化时新珠子弹出来，减掉的缩回去。`last` 是最后一颗填满的比例。 */
function BeadField({ colors, rows, cols, more, last = 1, className }: { colors: string[]; rows: number; cols: number; more?: boolean; last?: number; className: string }) {
  const canvas = useRef<HTMLCanvasElement>(null), wake = useRef<() => void>();
  const data = useRef({ colors, more, last });
  data.current = { colors, more, last };
  useEffect(() => {
    const el = canvas.current!, g = el.getContext('2d')!;
    const beads: { r: number; to: number; at: number; color: string }[] = [];
    let raf = 0, first = true;
    const draw = (now: number) => {
      raf = 0;
      const { colors: want, more: cut, last: part } = data.current, scale = motionScale(), dpr = Math.min(2, devicePixelRatio || 1), W = el.clientWidth, H = el.clientHeight;
      if (!W || !H) return;
      if (el.width !== Math.round(W * dpr) || el.height !== Math.round(H * dpr)) { el.width = Math.round(W * dpr); el.height = Math.round(H * dpr); }
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, W, H);
      const pitch = Math.min(W / cols, H / rows), R = pitch * 0.44;
      let fresh = 0, busy = false;
      for (let i = 0; i < Math.max(want.length, beads.length); i += 1) {
        const b = (beads[i] ??= { r: 0, to: 0, at: 0, color: want[i] }), to = want[i] ? 1 : 0;
        if (b.to !== to) { b.to = to; b.at = scale ? now + (first ? 90 : 0) + Math.min(320, fresh * (first ? 2.2 : 6)) * scale : 0; if (!scale) b.r = to; fresh += 1; }
        if (want[i]) b.color = want[i];
        if (b.r !== b.to && now >= b.at) { b.r += (b.to - b.r) * 0.24; if (Math.abs(b.to - b.r) < 0.01) b.r = b.to; }
        if (b.r !== b.to) busy = true;
        const col = Math.floor(i / rows), x = pitch * (col + 0.5), y = pitch * ((i % rows) + 0.5), r = R * b.r;
        if (r < 0.3) continue;
        // 放不下时最后三列渐隐，表示后面还有。
        const alpha = cut && col >= cols - 3 ? [0.6, 0.35, 0.15][col - cols + 3] : 1;
        const paint = (color: string, a: number) => {
          g.globalAlpha = a; g.fillStyle = `color-mix(in srgb, ${color} 78%, #0a0832)`; g.beginPath(); g.arc(x, y, r, 0, 7); g.fill();
          g.fillStyle = color; g.beginPath(); g.ellipse(x, y - r * 0.09, r * 0.98, r * 0.91, 0, 0, 7); g.fill();
          if (r > 5) { g.fillStyle = 'rgba(255,255,255,.36)'; g.beginPath(); g.ellipse(x - r * 0.3, y - r * 0.5, r * 0.26, r * 0.14, -0.5, 0, 7); g.fill(); }
        };
        if (i === want.length - 1 && part < 0.999) {
          paint(getComputedStyle(el).getPropertyValue('--bead-off') || '#34378a', alpha);
          g.save(); g.beginPath(); g.rect(x - r - 1, 0, (r * 2 + 1) * part, H); g.clip(); paint(b.color, alpha); g.restore();
        } else paint(b.color, alpha);
      }
      g.globalAlpha = 1;
      first = false;
      if (busy) raf = requestAnimationFrame(draw);
    };
    wake.current = () => { if (!raf) raf = requestAnimationFrame(draw); };
    const o = new ResizeObserver(() => wake.current?.()); o.observe(el);
    const themed = new MutationObserver(() => wake.current?.()); themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-base', 'style'] });
    return () => { o.disconnect(); themed.disconnect(); cancelAnimationFrame(raf); };
  }, [rows, cols]);
  useEffect(() => wake.current?.());
  return <canvas ref={canvas} className={className} aria-hidden="true" />;
}

// ───────── 已有 Seed ─────────
/** 粘贴的 Seed 可能带 `0x` 或空格。先去掉再截到 16 位，不能先截断，否则会少掉末尾几位。 */
export const cleanSeed = (raw: string) => raw.toUpperCase().replace(/\s/g, '').replace(/^0X/, '').replace(/[^0-9A-F]/g, '').slice(0, 16);
function SeedStage({ cfg, set }: Pick<StageProps, 'cfg' | 'set'>) {
  const v = { seed0: '', seed1: '', adv: 0, ...cfg.existingSeed };
  const row = (key: 'seed0' | 'seed1', label: string) => (
    <label><span>{label}</span><input className="mono" value={v[key]} placeholder="16 位十六进制" spellCheck={false} autoFocus={key === 'seed0'} data-testid={key}
      onChange={(e) => set({ existingSeed: { ...v, [key]: cleanSeed(e.target.value) } })} /></label>
  );
  return (
    <>
      <h2>从已有的 Seed 接着跑</h2><p className="hs-p">程序先校正现在推进到第几帧，再搜索目标。</p>
      <div className="hs-seed">
        {row('seed0', 'Seed0')}{row('seed1', 'Seed1')}
        <label><span>大约推进了</span><input className="num" inputMode="numeric" value={v.adv || ''} placeholder="0" onChange={(e) => set({ existingSeed: { ...v, adv: Number(e.target.value.replace(/\D/g, '').slice(0, 10)) } })} /><em>帧</em></label>
      </div>
    </>
  );
}
