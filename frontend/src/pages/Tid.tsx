import { errorText } from '../lib/frames';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { NamingResult, Phase, PreflightItem, SeedConfig, TidConfig, TidRow, TrainerConfig } from '../contract/types';
import { TidIdTable, TidRows, type TidTableSeed } from './TidIdTable';
import { api, clearEyeSeed, clearFix, setEyeSeed, setUi, useEyePreview, dismissTask, etaNow, missingRequired, preflightItems, taskStopping, requestFix, toast, useStore, shallow, navigate, openLog } from '../store';
import { I, Spinner } from '../ui/icons';
import { DeskPending } from '../ui/desk';
import { HintIcon, Modal, NumInput, rowKey, Seg, TargetTint, useNow } from '../ui/common';
import { BeadCount, EndStats, RunBeads } from '../ui/RunBeads';
import { LoopPicker } from './Hunt';
import { NumberBalls, type BallTone } from '../ui/NumberBalls';
import { useSeedConfigs } from '../ui/SeedConfigEditor';
import { SeedMatch, SeedPick } from '../ui/SeedPick';
import { draftsOf, dropSeedDrafts, saveSeedDrafts } from '../lib/seed-drafts';
import { fileName, fmtClockSpan, fmtDateTime, fmtDuration, fmtElapsed, fmtFrames, fmtInt, tid6 } from '../lib/format';
import { Glide, useDomLayoutEffect, useHandoff, useRunPage } from '../ui/handoff';
import { bad, BEAD, BeadField, BigNum, LANE, LANE_COLS, LANE_ROWS, LaunchCheck, ScriptFiles, SlotString, StageSide, Steps, useScripts, useTopic, ViewTabs, type CheckIdle, type StageItem } from '../ui/stage';
import { ActiveStep, lastPhaseTime, PhasePace, PhaseTrail, RecentRounds, RunFlow, RunHead, TID_FLOW } from '../ui/RunFlow';
import './tid.css';
import look1 from '../assets/bdsp-trainers/char1.jpg';
import look2 from '../assets/bdsp-trainers/char2.jpg';
import look3 from '../assets/bdsp-trainers/char3.jpg';
import look4 from '../assets/bdsp-trainers/char4.jpg';
import look5 from '../assets/bdsp-trainers/char5.jpg';
import look6 from '../assets/bdsp-trainers/char6.jpg';
import look7 from '../assets/bdsp-trainers/char7.jpg';
import look8 from '../assets/bdsp-trainers/char8.jpg';
import { AdvAxis, BlinkTrack, ControllerNeutralInfo, Elapsed, PREPARING_SUB, SeedLine, StopReportCard, StoppingNote, phaseProgress, reportTone } from '../ui/run';

type TidView = 'run' | 'config' | 'id-table';
// SPEC-22: Adv 范围含上限，和自动流程预检一致；六位目标号码另有自己的上限。
const TID_MAX = 1_000_000_000;

// App unmounts each page on navigation. The renderer keeps unsaved edits until it closes.
let draft: TidConfig | null = null;
let saved: TidConfig | null = null;
let targetInput = '';
let savePending: Promise<void> | null = null;
let handledHandoff: number | undefined;
/** 这次运行开始时的目标池。运行中另存的号码下次开始才用得上，不能写到正在跑的这一次头上。 */
let running: { runId: string; targets: number[] } | null = null;

export function TidPage() {
  // SPEC-39：全自动的任务只在全自动页显示，这里照常编辑自己的配置。
  const task = useStore((s) => (s.task?.fullAuto ? null : s.task));
  const nav = useStore((s) => s.nav);
  const [cfg, setCfg] = useState(draft);
  const [persisted, setPersisted] = useState(saved);
  const [saving, setSaving] = useState(!!savePending);
  const [loadError, setLoadError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const connected = useStore((s) => s.connected);
  const hasTidRun = task?.kind === 'tid';
  const defaultView = () => hasTidRun ? 'run' : 'config';
  const [view, setView] = useState<TidView>(defaultView);
  const tidRunId = hasTidRun ? task.runId : undefined;
  useEffect(() => { if (tidRunId) setView('run'); }, [tidRunId]);
  // 界面中途重新接上任务时没有开始的回执。网关是先存好配置再放行的，这时已保存的就是正在用的那一份。
  if (tidRunId && persisted && running?.runId !== tidRunId) running = { runId: tidRunId, targets: persisted.targets };
  const [handoff, setHandoff] = useState<TidTableSeed | undefined>();

  useEffect(() => {
    if (!connected || cfg) return;
    let active = true;
    api().request('tid.getConfig', {}).then((config) => {
      if (!active) return;
      saved = config;
      setPersisted(config);
      draft ??= config;
      setCfg(draft);
      setLoadError('');
    }).catch((error: unknown) => { if (active) setLoadError(errorText(error)); });
    return () => { active = false; };
  }, [connected, attempt, cfg]);

  useEffect(() => {
    const pending = savePending;
    if (!pending) return;
    let active = true;
    const refresh = () => {
      if (active) {
        setSaving(false);
        setPersisted(saved);
      }
    };
    void pending.then(refresh, refresh);
    return () => { active = false; };
  }, []);

  useEffect(() => {
    if (nav.params?.view !== 'id-table' || handledHandoff === nav.seq) return;
    handledHandoff = nav.seq;
    const { seed0, seed1, adv, measuredAt, capturedAt } = nav.params;
    if (typeof seed0 === 'string' && typeof seed1 === 'string') {
      setHandoff({ seed0, seed1, adv, measuredAt: measuredAt ?? capturedAt });
    }
    setView('id-table');
  }, [nav.seq, nav.params]);

  const updateDraft = (config: TidConfig) => {
    draft = config;
    setCfg(config);
  };
  // SPEC-22/9C：主动保存与启动各提交一次，只有网关确认后才更新已保存快照。
  // 切页再回来仍可等待同一次提交，期间新编辑的草稿继续保留未保存标记。
  // `before` 是提交前要先写好的测种参数，和提交占同一把锁：写到一半时点别的按钮不能插进来，也不能拿到这一次的结果当成自己的。
  const submit = async (command: 'tid.saveConfig' | 'tid.start' | null, config: TidConfig, before?: () => Promise<unknown>) => {
    if (savePending) throw new Error('上次保存尚未完成，请稍候再试。');
    setSaving(true);
    const send = () => command ? api().request(command, { config }).then((receipt) => {
      saved = config;
      if (command === 'tid.start' && receipt && 'runId' in receipt) running = { runId: receipt.runId, targets: config.targets };
      setPersisted(config);
    }) : Promise.resolve();
    const pending = (before ? before().then(send) : send()).finally(() => {
      savePending = null;
      setSaving(false);
    });
    savePending = pending;
    return pending;
  };
  const tabs = <ViewTabs<TidView> label="TID 页面" value={view === 'run' && !hasTidRun ? 'config' : view} onChange={setView} options={[
    { v: 'config', l: '自动 TID' },
    ...(hasTidRun ? [{ v: 'run', l: '运行状态' } as const] : []),
    { v: 'id-table', l: '独立 ID 表' },
  ]} />;

  // SPEC-28: 独立 ID 表从 Adv 0 生成，使用自动 TID 的目标池。
  if (view === 'id-table') return <TidIdTable tabs={tabs} targets={cfg?.targets ?? (loadError ? [] : undefined)} handoff={handoff} consumeHandoff={() => setHandoff(undefined)} onTargets={() => setView('config')} />;
  if (view === 'run' && hasTidRun) return <TidRun pool={running?.runId === tidRunId ? running!.targets : []} onConfig={() => setView('config')} onTable={() => setView('id-table')} onBack={() => { dismissTask(); setView('config'); }} />;
  if (!cfg) return <DeskPending title="TID 乱数" tabs={tabs} what="TID 配置" error={loadError} onRetry={() => { setLoadError(''); setAttempt((value) => value + 1); }} />;
  return <TidConfigView cfg={cfg} setCfg={updateDraft} tabs={tabs} submit={submit} saving={saving}
    dirty={cfg !== persisted} drop={() => persisted && updateDraft(persisted)} onStarted={() => setView('run')} onRun={hasTidRun ? () => setView('run') : undefined} />;
}

/** 清单里点得开的几项。号码池平时就在台上，不单列一项。 */
type TidTopic = 'eye' | 'scripts' | 'trainer' | 'timing' | 'more';
type TidSlot = 'tidSeed' | 'tidNaming';
const BUILTIN = '内置开局', BUILTIN_NAMING = '内置取名';
/** SPEC-35：主角外观，次序与游戏选角色界面一致，自左上起逐行排列。 */
export const LOOKS = [look1, look2, look3, look4, look5, look6, look7, look8];
const NO_TRAINER: TrainerConfig = { look: 0, name: '', pinyin: '' };
const TID_SLOTS: { key: TidSlot; field: 'seed' | 'naming'; label: string; category: 'seed' | 'naming' }[] = [
  { key: 'tidSeed', field: 'seed', label: '测种', category: 'seed' },
  { key: 'tidNaming', field: 'naming', label: '取名', category: 'naming' },
];

/** 选测种配置并看它的匹配度。TID 测种固定按小卡比兽眨 64 次推算，后端只用眼睛模板、范围和阈值，所以这里只有阈值可改。 */
function TidEyeStage({ id, list, start, onPick }: { id: string; list: SeedConfig[]; start: TidConfig['start']; onPick: (id: string) => void }) {
  const base = list.find((c) => c.id === id), need = useStore((s) => s.seedDrafts[id]?.threshold) ?? base?.threshold ?? 0;
  // 只要分数，不推近监看画面：玩家在这一页要看的是游戏停在哪里。
  useEffect(() => { setUi({ eyeShow: 'score' }); return () => setUi({ eyeShow: false }); }, []);
  useEyePreview(true);
  return (
    <>
      <h2>测种配置</h2>
      <SeedPick id={id} kinds={['tid']} list={list} scope="tid.seed" testId="tid-config" label="测种配置" onPick={onPick} />
      <SeedMatch base={base} id={id} need={need} calm={start === 'script' ? '当前画面尚不可识别，待小卡比兽眨眼时再行确认' : undefined} />
      <p className="hs-p">TID 测种以小卡比兽的 64 次眨眼推算，仅用到眼睛模板、识别范围与匹配阈值，无须设置 NPC 数与时序。</p>
    </>
  );
}

/** SPEC-35：主角的外观和名字。`problem` 是启动检查给出的缺项说明。 */
function TrainerStage({ value, problem, set }: { value: TrainerConfig; problem?: string; set: (value: TrainerConfig) => void }) {
  return (
    <>
      <h2 className={problem ? 'warn-t' : undefined}>主角与名字</h2>
      <p className="hs-p">{problem ?? '到达触发帧时依此选定外观并输入名字，劲敌沿用默认名字。'}</p>
      <div className="tid-looks" role="radiogroup" aria-label="主角外观">
        {LOOKS.map((src, look) => (
          <button key={src} type="button" role="radio" aria-checked={look === value.look} aria-label={`外观 ${look + 1}`} className="tid-look" onClick={() => set({ ...value, look })} data-testid={`tid-look-${look}`}>
            <img src={src} alt="" draggable={false} />{look === value.look && <I.check s={16} />}
          </button>
        ))}
      </div>
      <div className="hs-rows">
        <div className="lrow">
          {rowKey(<label htmlFor="tid-name">名字</label>, '一至六个汉字。')}
          <input id="tid-name" className="inp soft" value={value.name} placeholder="小雨" spellCheck={false} autoComplete="off" onChange={(e) => set({ ...value, name: e.target.value })} data-testid="tid-name" />
        </div>
        <div className="lrow">
          {rowKey(<label htmlFor="tid-pinyin">拼音</label>, '逐字以空格隔开，不标声调，ü 写作 v。程序依拼音逐页寻字，寻至末页仍无此字即停止。')}
          <input id="tid-pinyin" className="inp soft" value={value.pinyin} placeholder="xiao yu" spellCheck={false} autoComplete="off" autoCapitalize="off" onChange={(e) => set({ ...value, pinyin: e.target.value })} data-testid="tid-pinyin" />
        </div>
      </div>
    </>
  );
}

/** 录入一个号码：数字从右往左填进六个球，不足六位的由零补齐。透明的输入框盖在球上，光标不必看见。 */
export function NumberEntry({ value, onType, onCommit, onCancel, inputRef, autoFocus, hint, testId, label }: {
  /** 按回车提交。给了 `onCancel` 的是就地改写：Esc 还原，离开时也提交。 */
  value: string; onType: (text: string) => void; onCommit: () => void; onCancel?: () => void;
  inputRef?: React.RefObject<HTMLInputElement>; autoFocus?: boolean; hint?: ReactNode; testId?: string; label: string;
}) {
  return (
    <div className={'tid-row entry' + (value ? ' has' : '')}>
      <label className="tid-in">
        <NumberBalls text={value.padStart(6, '0')} lit={value.length} />
        <input ref={inputRef} autoFocus={autoFocus} className="num" inputMode="numeric" autoComplete="off" spellCheck={false} aria-label={label} maxLength={6} value={value} data-testid={testId}
          onFocus={(e) => e.currentTarget.select?.()}
          onChange={(e) => onType(e.target.value.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(/\D/g, '').slice(0, 6))}
          onKeyDown={(e) => {
            if (e.nativeEvent?.isComposing) return;
            if (e.key === 'Enter') onCommit();
            if (e.key === 'Escape' && (value || onCancel)) { e.preventDefault(); if (onCancel) onCancel(); else onType(''); }
          }}
          // 新号码只认回车：填到一半去点别处时文字留着，不能替玩家加进目标池。改写已有号码时离开即收下，
          // 但只是切到别的窗口时焦点仍在这里，不算离开。
          onBlur={(e) => { if (onCancel && document.activeElement !== e.currentTarget) onCommit(); }} />
      </label>
      {hint}
    </div>
  );
}

/** 球径的上下限（像素）。再小就看不清数字，放不下时改为上下滚动。 */
export const BALL_MAX = 82, BALL_MIN = 24;
/** 一行号码连同与右侧的间隔共宽 7 个球径，列与列之间再隔半个；行高连同行距为 1.32 个球径。 */
export const POOL_ROW = 7, POOL_GAP = 0.5, POOL_LINE = 1.32;
/**
 * 号码池的排法：在宽 `w`、高 `h`（像素）里放 `count` 个号码和末尾一行录入，取球最大的列数。
 * `side` 是每行右侧放提示或移除按钮的宽度，分列时录入行独占最后一行，只需容下按钮。号码少时按三行算，球不至于过大。
 */
export function poolLayout(w: number, h: number, count: number) {
  const plans = [1, 2, 3].map((cols) => {
    const side = cols > 1 ? 44 : 118, rows = Math.max(3, Math.ceil(count / cols) + 1);
    const wide = (w - cols * side) / (cols * POOL_ROW + (cols - 1) * POOL_GAP);
    return { cols, side, wide, fit: Math.min(BALL_MAX, wide, h / (rows * POOL_LINE)) };
  }).filter((plan) => plan.cols === 1 || plan.wide >= BALL_MIN);
  const best = plans.reduce((a, b) => (b.fit > a.fit ? b : a));
  return { cols: best.cols, side: best.side, ball: Math.max(best.fit, Math.min(BALL_MIN, best.wide), 0) };
}

/**
 * 号码池所在的舞台，和平时的画面一起挂载、一起卸载。先量出可用的宽高再摆号码：
 * 号码从页首或运行页移过来时，动效在挂载的当下就要量到最终位置。
 */
export function PoolStage({ children }: { children: (size: { w: number; h: number }) => ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  useDomLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => {
      const s = getComputedStyle(el), pad = (...sides: string[]) => sides.reduce((sum, side) => sum + parseFloat(s.getPropertyValue(`padding-${side}`)), 0);
      setSize({ w: el.clientWidth - pad('left', 'right'), h: el.clientHeight - pad('top', 'bottom') });
    };
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);
  return <div className="hs-scene" data-tour="tid-pool"><div ref={ref} className="hs-in">{size && children(size)}</div></div>;
}

/** 号码池：一个号码一串球，点一下就在原处改。末尾始终留着一行空位，直接敲数字就能再加一个。 */
export function TidPool({ size, targets, set, input, setInput, inputRef, missing }: { /** 可用的宽高，像素 */ size: { w: number; h: number }; targets: number[]; set: (targets: number[]) => void; input: string; setInput: (text: string) => void; inputRef: React.RefObject<HTMLInputElement>; missing: boolean }) {
  const [edit, setEdit] = useState<{ was: number; text: string } | null>(null);
  const parsed = /^\d{1,6}$/.test(input.trim()) ? +input.trim() : null;
  const dup = (n: number) => toast(`${tid6(n)} 已在目标之列`, 'warn');
  const add = () => {
    if (parsed === null) return;
    if (targets.includes(parsed)) return dup(parsed);
    set([...targets, parsed]);
    setInput('');
  };
  const commit = () => {
    if (!edit) return;
    const next = edit.text === '' ? edit.was : +edit.text;
    setEdit(null);
    if (next === edit.was) return;
    if (targets.includes(next)) return dup(next);
    set(targets.map((t) => (t === edit.was ? next : t)));
  };
  const { cols, side, ball } = poolLayout(size.w, size.h, targets.length);
  return (
    <div className="tid-pool" data-testid="tid-pool" data-empty={targets.length ? undefined : ''} data-cols={cols} style={{ ['--cols' as string]: cols, ['--side' as string]: `${side}px`, ['--d' as string]: `${ball}px` }}>
      {targets.map((t) => (edit?.was === t ? (
        <NumberEntry key={t} value={edit.text} label={`改写 ${tid6(t)}`} autoFocus onType={(text) => setEdit({ was: t, text })} onCommit={commit} onCancel={() => setEdit(null)} />
      ) : (
        <div key={t} className="tid-row">
          <button type="button" className="tid-no" aria-label={`改写 ${tid6(t)}`} title="点按改写" onClick={() => setEdit({ was: t, text: String(t) })}><TargetNumber n={t} /></button>
          <button type="button" className="tid-x" aria-label={`移除 ${tid6(t)}`} title="移除" onClick={() => set(targets.filter((x) => x !== t))}><I.x s={16} /></button>
        </div>
      )))}
      <NumberEntry value={input} onType={setInput} onCommit={add} inputRef={inputRef} testId="tid-input" label="目标号码"
        hint={<span className={'tid-hint' + (missing && !input ? ' warn' : '')}>{input ? '回车加入' : targets.length ? <><I.plus s={14} />再添一个</> : '键入六位以内的数字，回车加入'}</span>} />
    </div>
  );
}

/** 一串目标号码。配置页台上、收起后的页首和运行页各有一处，换位时从旧位置移过去。 */
export function TargetNumber({ n, tone }: { n: number; tone?: BallTone }) {
  return <span className="tid-balls" {...useHandoff<HTMLSpanElement>(`tid-${tid6(n)}`)}><NumberBalls text={tid6(n)} tone={tone} /><span className="sr">{tid6(n)}</span></span>;
}

function TidConfigView({ cfg, setCfg, tabs, submit, saving, dirty: cfgDirty, drop, onStarted, onRun }: {
  cfg: TidConfig;
  setCfg: (config: TidConfig) => void;
  tabs: ReactNode;
  submit: (command: 'tid.saveConfig' | 'tid.start' | null, config: TidConfig, before?: () => Promise<unknown>) => Promise<void>;
  saving: boolean;
  dirty: boolean;
  /** 退回已保存的配置。 */
  drop: () => void;
  onStarted: () => void;
  /** 回到运行页。没有运行过时不给。 */
  onRun?: () => void;
}) {
  const [preflight, setPreflight] = useState<PreflightItem[]>([]);
  const fix = useStore((s) => s.fixRequest);
  const otherTask = useStore((s) => s.activity.mode !== 'normal' || Boolean(s.task && s.task.status !== 'stopped'));
  const preflightRevision = useRef(0);
  const [preflightError, setPreflightError] = useState('');
  const [checkedConfig, setCheckedConfig] = useState<TidConfig | null>(null);
  const [preflightAttempt, setPreflightAttempt] = useState(0);
  const devices = useStore((s) => s.devices, shallow);
  const [input, setInput] = useState(targetInput);
  const updateInput = (value: string) => { targetInput = value; setInput(value); };
  const active = useStore((s) => (s.task?.kind === 'tid' && !s.task.fullAuto && s.task.status !== 'stopped' ? s.task : undefined));
  const seedConfigs = useSeedConfigs();
  const drafts = draftsOf('tid', useStore((s) => s.seedDrafts)), seedDirty = Object.keys(drafts).length > 0, dirty = cfgDirty || seedDirty;
  const [starting, setStarting] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const stage = useTopic<TidTopic>(), { topic, setTopic, back } = stage;
  const [slot, setSlot] = useState<TidSlot>('tidNaming');
  const who = useRef<HTMLDivElement>(null);
  const scripts = useScripts(topic === 'scripts');
  const before = useRef(cfg), keep = () => { before.current = cfg; };
  const editScope = useStore((s) => s.seedEdit?.scope);
  useEffect(() => { if (editScope === 'tid.seed') setTopic('eye'); }, [editScope]);
  useEffect(() => { setEyeSeed('tid.seed', cfg.seedConfigId); return () => clearEyeSeed('tid.seed'); }, [cfg.seedConfigId]);
  useEffect(() => {
    let active = true;
    setCheckedConfig(null);
    setPreflightError('');
    const configRevision = ++preflightRevision.current;
    const requestId = crypto.randomUUID();
    const id = window.setTimeout(() => {
      api().request('tid.preflight', { config: cfg, configRevision, requestId })
        .then((result) => {
          const items = active && preflightItems(result, requestId, configRevision);
          if (items) { setPreflight(items); setCheckedConfig(cfg); }
        })
        .catch((error: unknown) => { if (active) setPreflightError(errorText(error)); });
    }, 120);
    return () => { active = false; clearTimeout(id); };
  }, [cfg, devices.video, devices.easycon, seedConfigs, preflightAttempt]);
  // 启动检查里的「补齐」直接把缺的那一项请上台；缺号码时回到号码池并把光标放好。
  useEffect(() => {
    if (!fix) return;
    if (fix.action.kind === 'pickScript') {
      // SPEC-35：未选取名脚本时缺的是主角与名字，不是脚本。
      if (fix.action.slot === 'tidNaming' && !cfg.scripts.naming) setTopic('trainer');
      else { setSlot(fix.action.slot === 'tidSeed' ? 'tidSeed' : 'tidNaming'); setTopic('scripts'); }
    }
    if (fix.action.kind === 'addTarget') { setTopic(''); requestAnimationFrame(() => inputRef.current?.focus()); }
    clearFix();
  }, [fix]);
  const set = (p: Partial<TidConfig>) => setCfg({ ...cfg, ...p });
  const miss = missingRequired(preflight);
  const byId = (id: string) => preflight.find((p) => p.id === id);
  const lacks = (id: string) => { const it = byId(id); return it?.required && it.status === 'missing' ? it : undefined; };
  const start = async () => {
    if (savePending || saving || starting) return;
    setStarting(true);
    try {
      // SPEC-LOCK/22：预检通过后键盘接管仍可能失败，不能提前覆盖玩家的目标池和脚本。
      // SPEC-15：只写回这次要用的那份测种配置，写不进去就不启动。
      await submit('tid.start', cfg, seedDirty ? () => saveSeedDrafts('tid', [cfg.seedConfigId]) : undefined);
      onStarted();
    } catch (error) {
      toast(errorText(error), 'error');
      setPreflightAttempt((value) => value + 1);
    } finally {
      setStarting(false);
    }
  };
  const ready = miss.length === 0 && checkedConfig === cfg && !preflightError && !otherTask;
  const idle: CheckIdle = otherTask ? { text: '另有自动任务正在运行', tone: 'warn' }
    : preflightError ? { text: '启动检查失败', tone: 'warn', note: preflightError }
      : ready ? { text: '启动条件已就绪', tone: 'ok' } : { text: '正在检查启动条件…', tone: 'busy' };
  const eye = seedConfigs.find((c) => c.id === cfg.seedConfigId), eyeBad = lacks('seedConfig');
  // SPEC-35：不选取名脚本即由程序取名，缺的是主角与名字，归在「主角」一项。
  const naming = !cfg.scripts.naming, trainer = cfg.trainer ?? NO_TRAINER, trainerBad = naming ? lacks('tidNaming') : undefined;
  const lost = TID_SLOTS.filter(({ key }) => lacks(key) && !(key === 'tidNaming' && naming)).map(({ label }) => `${label}脚本`);
  // SPEC-33：从脚本起步而不选测种脚本，即由程序从桌面打开游戏。
  const builtin = cfg.start === 'script' && !cfg.scripts.seed;
  const afterBad = naming ? lacks('starterAfter') : undefined;
  const items: StageItem<TidTopic>[] = [
    { id: 'eye', label: '测种配置', say: [fileName(cfg.seedConfigId), eyeBad ? bad(eyeBad.detail ?? eyeBad.why ?? '暂不可用') : seedConfigs.length > 0 && !eye && bad('配置文件不存在'), !!drafts[cfg.seedConfigId] && '未保存'] },
    { id: 'scripts', label: '脚本', say: [lost.length > 0 && bad(`尚缺${lost.join('、')}`), ...TID_SLOTS.map(({ key, field, label }) => (key === 'tidNaming' && naming ? BUILTIN_NAMING : !lacks(key) && (cfg.scripts[field] ? `${label}「${fileName(cfg.scripts[field])}」` : builtin ? BUILTIN : `${label}未启用`)))] },
    ...(naming ? [{ id: 'trainer', label: '主角', say: [trainerBad ? bad(trainer.name ? '名字有误' : '尚未填写名字') : trainer.name] } as StageItem<TidTopic>] : []),
    { id: 'timing', label: '时机', say: [`delay ${fmtInt(cfg.delay)} 帧`] },
    { id: 'more', label: '其他', say: [`搜索上限 ${fmtFrames(cfg.range)}`, cfg.wakeBeforeCapture === false && '采集前不唤醒画面', naming && cfg.starterAfter && (afterBad ? bad('御三家尚未就绪') : '命中后接着刷御三家')] },
  ];
  const wrong: Record<TidTopic, boolean> = { eye: !!eyeBad, scripts: lost.length > 0, trainer: !!trainerBad, timing: false, more: !!(lacks('parameters') ?? afterBad) };
  for (const it of items) { it.bad = wrong[it.id]; it.tour = `tid-item-${it.id}`; }
  const chosen = TID_SLOTS.find((s) => s.key === slot)!, item = slot === 'tidNaming' && naming ? undefined : lacks(slot), value = cfg.scripts[chosen.field];
  const count = cfg.targets.length;
  // 启动检查里已就绪的各项写出当前取值。
  const checkValues: Partial<Record<string, string>> = {
    targets: `${cfg.targets.slice(0, MINI).map(tid6).join('、')}${count > MINI ? ` 等 ${count} 个` : ''}`, parameters: `搜索上限 ${fmtFrames(cfg.range)}`, video: devices.video.device, easycon: devices.easycon.port,
    seedConfig: fileName(cfg.seedConfigId), ...Object.fromEntries(TID_SLOTS.flatMap(({ key, field }) => (cfg.scripts[field] ? [[key, fileName(cfg.scripts[field])]] : key === 'tidSeed' && builtin ? [[key, BUILTIN]] : key === 'tidNaming' && trainer.name ? [[key, trainer.name]] : []))),
  };
  return (
    <div className="hs hunt-cfg tid-cfg" data-topic={topic || 'rest'}>
      <TargetTint />
      <header className="hs-head">
        <Glide of={who} when={!topic} />
        <div ref={who} className="hs-who" data-tour="tid-target">
          <div className="dk-title"><h1>TID 乱数</h1>{!topic && tabs}</div>
          {topic ? (
            <button ref={stage.home} className="tid-mini" onClick={back} aria-label="返回目标号码" title="收起（Esc）" data-testid="stage-home">
              {cfg.targets.slice(0, MINI).map((t) => <TargetNumber key={t} n={t} />)}{count > MINI && <span>等 {count} 个</span>}{!count && <span>尚未设定目标号码</span>}
            </button>
          ) : <p className="dk-lead">{count > 1 ? <>共 <b className="num">{count}</b> 个目标号码，任一命中即取名</> : count ? '命中此号码即取名' : '尚未设定目标号码'}<HintIcon>此处填写训练家卡片上显示的六位号码，不足六位的以零补齐。{naming ? '取名完成后，程序会读出游戏内的 ID 并与此比对。' : '取名完成后，请于游戏内核对训练家卡片。'}</HintIcon></p>}
        </div>
        <div className="hs-acts">
          {dirty && <button className="btn ghost" data-testid="tid-drop" disabled={saving || starting} onClick={() => { drop(); dropSeedDrafts(...Object.keys(drafts)); back(); }}>放弃</button>}
          {dirty && <button className="btn" data-testid="tid-save" title={active ? undefined : '启动时亦会自动保存'} disabled={saving || starting} onClick={() => {
            void submit(cfgDirty ? 'tid.saveConfig' : null, cfg, seedDirty ? () => saveSeedDrafts('tid') : undefined).then(() => toast('TID 配置已保存', 'good')).catch((error: unknown) => toast(errorText(error), 'error'));
          }}>{saving && !starting && <Spinner />}保存</button>}
          {topic && <button className="btn hs-done" onClick={back} data-testid="stage-done">完成</button>}
          {active && dirty && <small>保存后，重新开始时生效</small>}
        </div>
      </header>

      {!topic ? (
        <PoolStage>{(size) => (
          <TidPool size={size} targets={cfg.targets} set={(targets) => set({ targets })} input={input} setInput={updateInput} inputRef={inputRef} missing={!!lacks('targets')} />
        )}</PoolStage>
      ) : (
        <section ref={stage.body} key={topic} tabIndex={-1} className={'hs-body at-' + topic} data-testid={'stage-' + topic} data-tour="tid-stage">
          {topic === 'eye' && <TidEyeStage id={cfg.seedConfigId} list={seedConfigs} start={cfg.start} onPick={(id) => set({ seedConfigId: id })} />}
          {topic === 'scripts' && <>
            <h2 className={item ? 'warn-t' : undefined}>{item ? (value ? `${chosen.label}脚本「${fileName(value)}」不可用` : `尚未选择${chosen.label}脚本`) : value ? `${chosen.label}脚本「${fileName(value)}」` : slot === 'tidNaming' ? BUILTIN_NAMING : builtin ? BUILTIN : `未启用${chosen.label}脚本`}</h2>
            <p className="hs-p">{item && value ? item.detail ?? item.why : slot === 'tidSeed' ? (builtin ? '从没有软件运行的 Switch 桌面打开珍钻，以光标所在的用户进入，推进至小卡比兽画面。主机与游戏须为简体中文，该用户不能有存档。测种失败、无可达目标或错过触发时，关闭游戏并重新开局；号码不符时，先删除本轮新建的存档。轮数为单次时停机。' : value ? `${cfg.start === 'script' ? '' : '首轮直接捕获，自第二轮起'}每轮开始时运行，使游戏停在小卡比兽眨眼的画面。` : '不选亦可运行本轮，但进入下一轮须重开游戏，届时将停机。') : naming ? '到达触发帧时由程序选定主角并取名，关闭自动记录，于心齐湖口存档，打完第一场战斗后读出 ID。主角于「主角」中设定，须从未存档的新游戏开始。号码不符且未到轮数上限时，若本轮由内置开局进入，将在主机设置中删除该用户本轮的存档并重开，否则停机。' : '到达触发帧时运行，完成取名并确定 ID。'}</p>
            <div className="hs-pick">
              <SlotString slot={slot} onPick={setSlot} slots={TID_SLOTS.map(({ key, field, label }) => ({ key, label, value: cfg.scripts[field], note: key === 'tidNaming' && naming ? BUILTIN_NAMING : key === 'tidSeed' && builtin ? BUILTIN : undefined, bad: lacks(key) && !(key === 'tidNaming' && naming) ? (cfg.scripts[field] ? `${fileName(cfg.scripts[field])}（不可用）` : '尚未选择') : undefined }))} />
              <div className="hs-files"><ScriptFiles load={scripts} value={value} category={chosen.category} label={`${chosen.label}脚本`} none={slot === 'tidNaming' ? BUILTIN_NAMING : cfg.start === 'script' ? BUILTIN : true} onPick={(path) => set({ scripts: { ...cfg.scripts, [chosen.field]: path } })} /></div>
            </div>
          </>}
          {topic === 'trainer' && <TrainerStage value={trainer} problem={trainerBad && (trainerBad.detail ?? trainerBad.why)} set={(next) => set({ trainer: next })} />}
          {topic === 'timing' && <>
            <div className="hs-now">
              <BigNum value={cfg.delay} min={0} max={TID_MAX} label="delay（帧）" onChange={(delay) => set({ delay })} onFocus={keep} onUndo={() => { if (cfg !== before.current) setCfg(before.current); }} testId="tid-delay" />
              <div className="bd-text"><h2>帧 delay</h2><p>于目标前 {fmtInt(cfg.delay)} 帧开始取名</p></div>
              <Steps value={cfg.delay} by={1} min={0} max={TID_MAX} onChange={(delay) => set({ delay })} what=" delay" />
            </div>
            <BeadField colors={Array.from({ length: Math.min(LANE, cfg.delay) }, () => BEAD.mint)} rows={LANE_ROWS} cols={LANE_COLS} more={cfg.delay > LANE} className="hs-lane" />
            <div className="hs-cap num"><span style={{ color: 'var(--mint-tx)' }}>delay {fmtInt(cfg.delay)}</span>{cfg.delay > LANE && <span className="dim">图中仅绘前 {LANE} 颗</span>}</div>
          </>}
          {topic === 'more' && <><h2 className={afterBad ? 'warn-t' : undefined}>其他设置</h2>{afterBad && <p className="hs-p">{afterBad.why}</p>}<div className="hs-rows">
            <div className="lrow">
              {rowKey(<label htmlFor="tid-range">搜索上限</label>, '自 Adv 0 起算，含上限帧。')}
              <NumInput id="tid-range" className="soft" width="var(--ctl-w)" value={cfg.range} min={0} max={TID_MAX} step={1000} suffix="帧" onChange={(v) => set({ range: v })} />
            </div>
            <div className="lrow">
              {rowKey(<label htmlFor="tid-wake">采集前唤醒画面</label>, '测种前先按一次 L，静候 1 秒待画面亮起，再识别眼睛，以免暗屏被误判为闭眼。')}
              <input id="tid-wake" className="switch" type="checkbox" checked={cfg.wakeBeforeCapture !== false} onChange={(e) => set({ wakeBeforeCapture: e.target.checked })} data-testid="tid-wake-before-capture" />
            </div>
            {naming && <div className="lrow">
              {rowKey(<label htmlFor="tid-starter-after">命中后接着刷御三家</label>, '游戏显示的号码与目标一致时，将其设为当前玩家存档，读回湖口存档，并按自动定点已保存的御三家设置继续。')}
              <input id="tid-starter-after" className="switch" type="checkbox" checked={!!cfg.starterAfter} onChange={(e) => set({ starterAfter: e.target.checked })} data-testid="tid-starter-after" />
            </div>}
          </div></>}
        </section>
      )}

      <footer className="hs-foot" data-tour="tid-options">
        <div className="ab-opts">
          <Seg label="起点" value={cfg.start} onChange={(start) => set({ start })} options={[
            { v: 'script', l: '测种脚本', tip: '自测种脚本开始：先运行测种脚本，再捕获 TID/SID 的 Seed。未选脚本时由程序从桌面打开游戏。' },
            { v: 'capture', l: '直接捕获', tip: '直接捕获 Seed：游戏已停在小卡比兽眨眼的画面。' },
          ]} />
          <LoopPicker loop={cfg.loop} defaultCount={5} onChange={(loop) => set({ loop })} />
          {/* SPEC-36：删除存档不可恢复，不打开脚本一栏也要看得到。 */}
          {builtin && cfg.loop.kind !== 'once' && <span className="dim" data-testid="tid-reopen-note">{naming ? '未命中时自动重开；号码不符时，先删除本轮存档' : '测种失败、无目标或错过触发时自动重开'}</span>}
        </div>
      </footer>
      <StageSide items={items} stage={stage}>
        {active ? (
          <span className="ab-status" data-testid="run-status">
            <span className="dot sig live" />
            <span className="ab-t"><b>正在运行{active.round > 0 ? `，第 ${active.round} 轮` : ''}</b><small>{taskStopping(active) ? '正在停止' : active.phaseLabel}</small></span>
          </span>
        ) : <LaunchCheck id="tid-checks" testId="tid-check" listId="tid-preflight" checks={preflight} values={checkValues} missing={miss} ready={preflight.filter((p) => p.required && p.status === 'ok').length} idle={idle} other={otherTask} error={preflightError}
          onRetry={() => setPreflightAttempt((value) => value + 1)} onFix={(p) => p.fix && requestFix(p.fix)} direct />}
        {active && onRun ? <button className="btn primary lg" onClick={onRun} data-testid="to-run">返回运行页<I.chevron s={14} /></button>
          : <button data-testid="tid-start" data-tour="tid-start" className="btn primary lg" title={miss.length ? `尚缺：${miss.map((m) => m.label).join('、')}` : undefined}
            disabled={miss.length > 0 || starting || saving || checkedConfig !== cfg || !!preflightError || otherTask} onClick={start}>{starting ? <Spinner /> : <I.play s={15} />}开始</button>}
      </StageSide>
    </div>
  );
}
/** 某一项上台时，页首最多摆几串号码。 */
const MINI = 3;

// SPEC-24: 取名脚本成功只确认脚本已完成，实际 ID 由玩家在游戏中核对。
// SPEC-36: 内置流程会读出游戏里的 ID，标题和说明改用任务报告，其中写明是否一致以及 delay 应改为多少。
const namingCopy: Record<NamingResult['status'], { title: string; detail: string; good?: boolean }> = {
  done: { title: '取名脚本已执行完毕', detail: '请于游戏内打开训练家卡片，核对是否为此号码。', good: true },
  skippedLate: { title: '错过触发帧', detail: '取名未执行，本轮就此结束。' },
  failed: { title: '取名未能完成', detail: '失败原因见本轮日志。' },
};

/** 运行页：和定点共用一座舞台，主角换成锁定的六位号码。`pool` 是开始时的目标池，不知道时为空。 */
function TidRun({ pool, onConfig, onTable, onBack }: { pool: number[]; onConfig: () => void; onTable: () => void; onBack: () => void }) {
  useRunPage();
  const task = useStore((s) => s.task)!;
  const p = task.progress, s = task.summary;
  const stopped = task.status === 'stopped';
  const read = task.naming?.readTid, matched = read == null || read === task.naming?.targetTid;
  const naming = task.naming && { ...namingCopy[task.naming.status], ...(read != null && task.report && { title: task.report.title, detail: task.report.detail }) };
  const targetRow = useTargetRow(task.runId, task.round, s?.lockedAdv);
  const [detailOpen, setDetailOpen] = useState(false);
  // 完整 ID 表只属于打开时的那一轮，换轮后不会自己再弹出来。
  const roundKey = `${task.runId}:${task.round}`;
  const [table, setTable] = useState('');
  useNow(p ? 100 : 500, !stopped);
  // 停机结果要立刻看到，不能留在详情弹窗后面。
  useEffect(() => { if (stopped) setDetailOpen(false); }, [stopped]);

  // SPEC-14：预计到达由取名进度的采样时刻和剩余毫秒确定，归零后等待脚本完成时也不后移。
  const arrive = p ? fmtDateTime(p.at + p.etaMs) : undefined;
  const waiting = !!p && task.phase === 'waitTrigger';
  const blinking = !p && task.capture ? task.capture : undefined;
  // 既没有倒计时也不在数眨眼的阶段，用已用时间和上次用时说明进展
  const paced = !waiting && !blinking && !taskStopping(task) && !stopped;
  const matches = task.tidMatches;
  const number = targetRow ? tid6(targetRow.display) : task.naming ? tid6(task.naming.targetTid) : '';
  const tone = task.report ? reportTone(task.report) : '';
  const delay = s?.frozen.delay;
  const found = matches && <span className="dim">表内命中 {fmtInt(matches.length)} 处{matches.length > 1 && s?.lockedAdv !== undefined ? '，已选最早可达的一处' : ''}</span>;
  const tableLink = matches && <button className="btn link sm" onClick={() => setTable(roundKey)} data-testid="round-table">本轮 ID 表</button>;

  /** 搜索的结果：锁定前列出要找的号码，锁定后写清是哪一个、在哪一帧。 */
  // SPEC-22：大范围行表只保留首块和锁定行，命中还可能早于 Delay，不能把预览数当成全量可达数。
  const facts = targetRow ? (
    <div className="tid-hit">
      <p><span>已锁定</span><b className="num" data-testid="tid-target">{tid6(targetRow.display)}</b><span>TID <b className="num">{String(targetRow.tid).padStart(5, '0')}</b></span><span>SID <b className="num">{String(targetRow.sid).padStart(5, '0')}</b></span></p>
      <p><span>目标 Adv <b className="num">{fmtInt(targetRow.adv)}</b></span>{found}{tableLink}</p>
    </div>
  ) : (
    <div className="tid-hit">
      {pool.length > 0 && <p className="tid-seek"><span>目标号码</span>{pool.slice(0, MINI).map((n) => <TargetNumber key={n} n={n} />)}{pool.length > MINI && <span>等 {pool.length} 个</span>}</p>}
      {matches && <p>{found}{tableLink}</p>}
    </div>
  );

  const alert = task.timeline.filter((n) => n.phase === task.phase && (n.kind === 'warn' || n.kind === 'error')).at(-1);
  const lines = alert && <p className={alert.kind}>{alert.text}</p>;
  const last = lastPhaseTime(task), spent = typeof task.phaseSince === 'number' ? Date.now() - task.phaseSince : undefined;
  const sub: Partial<Record<Phase, string>> = {
    idle: PREPARING_SUB, seedScript: '到达小卡比兽画面后开始捕获 Seed', search: '自 Adv 0 起生成 ID 表，逐帧比对目标号码',
    waitTrigger: '将于触发帧开始取名', naming: delay === undefined ? '' : `已于目标前 ${fmtInt(delay)} 帧开始取名`,
  };
  const now = taskStopping(task) ? (
    <BeadCount value="" title="正在停止"><p>等待任务确认</p>{p && <p>当前 Adv <b className="num" data-testid="cur-adv">{fmtInt(p.currentAdv)}</b></p>}</BeadCount>
  ) : naming ? (
    <BeadCount value="" title={naming.title}><p>{naming.detail}</p></BeadCount>
  ) : waiting ? (
    <BeadCount value={fmtInt(Math.max(0, p.triggerAdv - p.currentAdv))} roll title="帧后启动取名">
      {/* SPEC-03/14：倒计时和帧数各自取数，不能互相换算。小卡比兽眨一次眼才推进一帧，等上几小时很常见，要写明几点到。 */}
      <p>预计 <b className="num" data-testid="countdown">{fmtDuration(etaNow(p))}</b>，当前 Adv <b className="num" data-testid="cur-adv">{fmtInt(p.currentAdv)}</b></p>
      <p title={arrive} data-testid="arrive">将于 <b className="num">{arrive && arrive.slice(0, 10) !== fmtDateTime(Date.now()).slice(0, 10) && `${arrive.slice(5, 10)} `}{arrive?.slice(11)}</b> 到达</p>
      {lines}
    </BeadCount>
  ) : blinking ? (
    <BeadCount value={String(blinking.done)} unit={`/ ${blinking.total}`} roll title="捕获 Seed">
      <p>{blinking.done < blinking.total - 1 ? '每记录一次眨眼，即有一批归位' : '仅余末次眨眼，记录后即求解 Seed'}</p>{lines}
    </BeadCount>
  ) : (
    <BeadCount value={spent === undefined ? '' : fmtClockSpan(spent)} unit={spent !== undefined && spent < 60_000 ? '秒' : ''} title={task.phaseLabel}>
      <p>{sub[task.phase] ?? ''}</p>
      {last !== undefined && <p>上次用时 {fmtElapsed(last)}</p>}
      {lines}
    </BeadCount>
  );

  const result = task.naming;
  const report = stopped && (
    <>
      {number && <div className="bd-no" role="img" aria-label={`目标号码 ${number}`} data-tour="tid-result" />}
      {result && naming?.good ? (
        <section className={'report ' + (matched ? 'good' : 'warn')} data-testid="naming-result" data-tour="run-report" aria-live="polite">
          <div className="report-h"><div className="grow"><h2>{naming.title}</h2><p>{naming.detail}</p></div></div>
          <ControllerNeutralInfo receipt={task.report?.controllerNeutral} />
          <dl className="evidence tid-ev">
            {read != null && <div className="ev"><dt>游戏显示</dt><dd className="num" data-testid="read-tid">{tid6(read)}</dd></div>}
            <div className="ev"><dt>计划触发</dt><dd className="num">Adv {fmtInt(result.triggerAdv)}</dd></div>
            <div className="ev"><dt>实际触发</dt><dd className="num">Adv {fmtInt(result.actualAdv)}，{result.actualAdv === result.triggerAdv ? '与计划一致' : `${result.actualAdv < result.triggerAdv ? '早' : '晚'} ${fmtInt(Math.abs(result.actualAdv - result.triggerAdv))} 帧`}</dd></div>
            <div className="ev"><dt>等待时长</dt><dd className="num">{fmtElapsed(result.waitedMs)}</dd></div>
          </dl>
          <div className="report-f">
            <button className="btn" onClick={() => openLog({ runId: task.runId, round: result.round })}><I.log s={14} />本轮日志</button>
            <button className="btn" onClick={() => navigate('records', { runId: task.runId, round: result.round })}><I.history s={14} />轮次记录</button>
            <span className="sp" />
            <button className="btn primary" onClick={onBack}>返回配置</button>
          </div>
        </section>
      ) : task.report && <StopReportCard report={task.report} onBackToConfig={onBack} onFix={(action) => {
        if (action.kind === 'openRecord' || action.kind === 'openThreshold') return;
        if (action.kind === 'pickScript' || action.kind === 'addTarget' || action.kind === 'editSeedConfig') onBack();
        requestFix(action);
      }} />}
    </>
  );
  const detail = <button className="btn link sm" onClick={() => setDetailOpen(true)} data-testid="run-detail">本轮详情</button>;
  // 停机后也能去看配置和独立 ID 表，本轮结果留在「运行状态」页签里，点「返回配置」才收起。
  const views = <>
    <button className="btn link sm" onClick={onConfig} data-testid="to-config">查看配置</button>
    <button className="btn link sm" onClick={onTable} data-testid="to-table">独立 ID 表</button>
  </>;
  return (
    <div className="live-page tid-run" data-testid="tid-run">
      <TargetTint />
      <RunBeads task={task} number={number} bad={tone === 'bad'} need={0} steps={TID_FLOW} skipBefore={0} pending={[]} facts={facts} now={now} report={report}
        head={<RunHead task={task} title="TID 乱数" meta={<>
          <span>{task.round > 0 ? `第 ${task.round} 轮` : stopped ? '尚未开始' : '准备中'}</span>
          {!stopped && <Elapsed since={task.startedAt} />}
          <span>{task.loop.kind === 'infinite' ? '无限循环' : task.loop.kind === 'once' ? '单次' : `共 ${task.loop.count} 轮`}</span>
          {pool.length > 0 && <span title={pool.map(tid6).join('、')}>{pool.length} 个目标</span>}
          {stopped && <>{detail}{tableLink}{views}</>}
        </>} />}
        notice={!stopped && <StoppingNote task={task} />}
        delay={<>
          {delay !== undefined && <span className="step-facts"><span title="轮次开始时冻结，本轮内不变">本轮 delay <b className="num">{fmtInt(delay)}</b></span></span>}
          {detail}
          {views}
        </>}
        ended={stopped && <EndStats task={task} />} />
      {detailOpen && (
        <Modal title={task.round > 0 ? `第 ${task.round} 轮详情` : '本轮详情'} className="run-detail" width={720} onClose={() => setDetailOpen(false)}>
          <RunFlow steps={TID_FLOW} phase={stopped ? task.report?.phase ?? 'idle' : task.phase} stopped={stopped} tone={tone} progress={phaseProgress(task)} notes={task.timeline} times={task.phaseTimes}
            results={{
              seed: s?.seed0 && <SeedLine s0={s.seed0} s1={s.seed1} />,
              // SPEC-22：没有可达目标时也要写出命中了几处，并留着本轮 ID 表的入口。
              search: (targetRow || matches) && facts,
              wait: p && !waiting && <span>触发 Adv <b className="num">{fmtInt(p.triggerAdv)}</b>，目标 Adv <b className="num">{fmtInt(p.targetAdv)}</b></span>,
              naming: delay !== undefined && <span className="dim">delay {fmtInt(delay)} 帧</span>,
            }}
            report={naming ? <ActiveStep title={naming.title} sub={naming.detail} /> : task.report && <ActiveStep title={task.report.title} sub={task.report.detail} />}
            active={(
              <ActiveStep title={task.phaseLabel} sub={sub[task.phase]} trail={<PhaseTrail task={task} steps={TID_FLOW} />}>
                {p && <AdvAxis p={p} delay={delay ?? 0} waitFrames={0} triggerLabel="开始取名" delayLabel="取名提前于目标的帧数" />}
                {blinking && <BlinkTrack done={blinking.done} total={blinking.total} />}
                {paced && <PhasePace task={task} />}
              </ActiveStep>
            )} />
          <RecentRounds task={task} steps={TID_FLOW} />
        </Modal>
      )}
      {table === roundKey && matches && (
        <Modal title={`第 ${task.round} 轮的 ID 表`} className="tid-modal" width={920} onClose={() => setTable('')}>
          <TidRows key={roundKey} source={{ runId: task.runId, round: task.round }} matches={matches} currentAdv={p?.currentAdv} target={s?.lockedAdv} defaultOnly />
        </Modal>
      )}
    </div>
  );
}

// SPEC-22：按任务、轮次和锁定 Adv（帧）读取目标。尚未锁定、行表缺失或查询失败时只显示当前阶段。
export function useTargetRow(runId: string, round: number, adv?: number) {
  const [hit, setHit] = useState<{ runId: string; round: number; row: TidRow }>();
  useEffect(() => {
    setHit(undefined);
    if (adv === undefined) return;
    let current = true;
    const source = { runId, round, onlyTargets: false };
    const read = async (offset: number) => (await api().request('tid.rows', { ...source, offset, limit: 1 })).rows[0];
    const locate = async () => {
      // SPEC-22：密集表可直接读一行。超大范围只物化首块和锁定行，Adv 与偏移不符时按 Adv 定位。
      let row = await read(adv);
      if (current && row?.adv !== adv) {
        const { foundIndex } = await api().request('tid.rows', { ...source, targetAdv: adv, offset: 0, limit: 0 });
        if (!current || foundIndex === undefined) return;
        row = await read(foundIndex);
      }
      if (current && row?.adv === adv) setHit({ runId, round, row });
    };
    void locate().catch(() => { if (current) setHit(undefined); });
    return () => { current = false; };
  }, [runId, round, adv]);
  // SPEC-22：换轮或重开后的首帧早于旧 effect 清理，不能闪现上一轮相同 Adv 的号码。
  return hit && hit.runId === runId && hit.round === round && hit.row.adv === adv ? hit.row : undefined;
}
