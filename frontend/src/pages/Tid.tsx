import { errorText } from '../lib/frames';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { NamingResult, PreflightItem, TidConfig, TidRow } from '../contract/types';
import { TidIdTable, TidRows, type TidTableSeed } from './TidIdTable';
import { api, clearEyeSeed, clearFix, setEyeSeed, setUi, useEyePreview, dismissTask, missingRequired, preflightItems, taskStopping, requestFix, toast, useStore, shallow, navigate, openLog } from '../store';
import { I, Spinner } from '../ui/icons';
import { HintIcon, Modal, NumInput, rowKey, Seg, TargetTint, useHoverPin } from '../ui/common';
import { LoopPicker } from './Hunt';
import { ScriptPicker } from '../ui/ScriptPicker';
import { useSeedConfigs } from '../ui/SeedConfigEditor';
import { SeedMatch, SeedPick } from '../ui/SeedPick';
import { draftsOf, dropSeedDrafts, saveSeedDrafts } from '../lib/seed-drafts';
import { fmtDateTime, fmtDuration, fmtInt, tid6 } from '../lib/format';
import { useRunPage } from '../ui/handoff';
import { ActiveStep, PhaseClock, PhasePace, PhaseTrail, RecentRounds, RunFlow, RunHead, TID_FLOW } from '../ui/RunFlow';
import { AdvAxis, BlinkTrack, ControllerNeutralInfo, Countdown, Elapsed, SeedLine, StopReportCard, StoppingNote, phaseProgress, reportTone } from '../ui/run';

type TidView = 'run' | 'config' | 'id-table';
// SPEC-22: Adv 范围含上限，和自动流程预检一致；六位目标号码另有自己的上限。
const TID_MAX = 1_000_000_000;

// App unmounts each page on navigation. The renderer keeps unsaved edits until it closes.
let draft: TidConfig | null = null;
let saved: TidConfig | null = null;
let targetInput = '';
let savePending: Promise<void> | null = null;
let handledHandoff: number | undefined;

export function TidPage() {
  const task = useStore((s) => s.task);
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
    if (savePending) throw new Error('上一次保存还没完成，请稍候再试。');
    setSaving(true);
    const send = () => command ? api().request(command, { config }).then(() => {
      saved = config;
      setPersisted(config);
    }) : Promise.resolve();
    const pending = (before ? before().then(send) : send()).finally(() => {
      savePending = null;
      setSaving(false);
    });
    savePending = pending;
    return pending;
  };
  const tabs = <Seg<TidView> value={view === 'run' && !hasTidRun ? 'config' : view} onChange={setView} options={[
    { v: 'config', l: '自动 TID' },
    ...(hasTidRun ? [{ v: 'run', l: '运行状态' } as const] : []),
    { v: 'id-table', l: '独立 ID 表' },
  ]} />;

  // SPEC-28: 独立 ID 表从 Adv 0 生成，使用自动 TID 的目标池。
  if (view === 'id-table') return <TidIdTable tabs={tabs} targets={cfg?.targets ?? (loadError ? [] : undefined)} handoff={handoff} consumeHandoff={() => setHandoff(undefined)} />;
  if (view === 'run' && hasTidRun) return <TidRun tabs={tabs} onBack={() => { dismissTask(); setView('config'); }} />;
  if (!cfg) return <div className="page">
    <div className="page-h"><h1>TID 乱数</h1>{tabs}</div>
    {loadError ? <div className="callout warn" role="alert">{loadError}<button className="btn sm" onClick={() => { setLoadError(''); setAttempt((value) => value + 1); }}>重试</button></div> : <Spinner />}
  </div>;
  return <TidConfigView cfg={cfg} setCfg={updateDraft} tabs={tabs} submit={submit} saving={saving}
    dirty={cfg !== persisted} drop={() => persisted && updateDraft(persisted)} onStarted={() => setView('run')} />;
}

/** 选测种配置并看它认不认得出。TID 测种固定按小卡比兽眨 64 次推算，后端只用眼睛模板、范围和阈值，所以这里只有阈值可改。 */
function TidSeed({ id, start, onPick }: { id: string; start: TidConfig['start']; onPick: (id: string) => void }) {
  // 从别的页面过来或直接打开这一页，都要读得到列表。
  const list = useSeedConfigs(), base = list.find((c) => c.id === id);
  const need = useStore((s) => s.seedDrafts[id]?.threshold) ?? base?.threshold ?? 0;
  useEffect(() => { setEyeSeed('tid.seed', id); return () => clearEyeSeed('tid.seed'); }, [id]);
  // 只要分数，不推近监看画面：玩家在这一页要看的是游戏停在哪里。
  useEffect(() => { setUi({ eyeShow: 'score' }); return () => setUi({ eyeShow: false }); }, []);
  useEyePreview(true);
  return (
    <>
      <div className="lrow seed-pick"><SeedPick id={id} kinds={['tid']} list={list} scope="tid.seed" testId="tid-config" label="测种配置" onPick={onPick} /></div>
      <div className="lrow"><SeedMatch base={base} id={id} need={need} calm={start === 'script' ? '现在的画面认不出，到小卡比兽眨眼时再看' : undefined} /></div>
    </>
  );
}

function TidConfigView({ cfg, setCfg, tabs, submit, saving, dirty: cfgDirty, drop, onStarted }: {
  cfg: TidConfig;
  setCfg: (config: TidConfig) => void;
  tabs: ReactNode;
  submit: (command: 'tid.saveConfig' | 'tid.start' | null, config: TidConfig, before?: () => Promise<unknown>) => Promise<void>;
  saving: boolean;
  dirty: boolean;
  /** 退回已保存的配置。 */
  drop: () => void;
  onStarted: () => void;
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
  const activeRun = useStore((s) => s.task?.kind === 'tid' && s.task.status !== 'stopped');
  const seedConfigs = useStore((s) => s.seedConfigs);
  const drafts = draftsOf('tid', useStore((s) => s.seedDrafts)), seedDirty = Object.keys(drafts).length > 0, dirty = cfgDirty || seedDirty;
  const [focus, setFocus] = useState<{ slot: string; seq: number } | null>(null);
  const [starting, setStarting] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const checks = useHoverPin();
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
  useEffect(() => {
    if (!fix) return;
    if (fix.action.kind === 'pickScript') setFocus({ slot: fix.action.slot, seq: fix.seq });
    if (fix.action.kind === 'addTarget') inputRef.current?.focus();
    clearFix();
  }, [fix]);
  const set = (p: Partial<TidConfig>) => setCfg({ ...cfg, ...p });
  const parsed = input.trim() === '' ? null : /^\d{1,6}$/.test(input.trim()) ? +input.trim() : NaN;
  const add = () => {
    if (parsed === null || Number.isNaN(parsed)) return;
    if (cfg.targets.includes(parsed)) return toast(`${tid6(parsed)} 已在目标池中`, 'warn');
    set({ targets: [...cfg.targets, parsed] });
    updateInput('');
  };
  const miss = missingRequired(preflight);
  const byId = (id: string) => preflight.find((p) => p.id === id);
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
  const idleStatus = otherTask ? (activeRun ? '自动 TID 正在运行' : '另一个自动任务正在运行') : preflightError ? '启动检查失败' : ready ? '启动条件已就绪' : '正在检查启动条件…';
  return (
    <div className="page hunt-cfg tid-cfg">
      <TargetTint />
      <div className="page-hero">
        <div className="page-hero-t"><h1>TID 乱数</h1></div>
        {tabs}
        <span className="sp" />
        {dirty && <button className="btn ghost sm" data-testid="tid-drop" disabled={saving || starting} onClick={() => { drop(); dropSeedDrafts(...Object.keys(drafts)); }}>放弃</button>}
        <button className="btn sm" data-testid="tid-save" disabled={!dirty || saving || starting} onClick={() => {
          void submit(cfgDirty ? 'tid.saveConfig' : null, cfg, seedDirty ? () => saveSeedDrafts('tid') : undefined).then(() => toast('已保存 TID 配置', 'good')).catch((error: unknown) => toast(errorText(error), 'error'));
        }}>{saving && !starting ? <Spinner /> : <I.save s={13} />}保存配置</button>
      </div>
      {activeRun && <div className="callout" style={{ marginBottom: 12 }}>当前运行使用启动时冻结的配置。保存的修改将在下次启动时生效。</div>}
      <div className="cfg-cols">
        {/* 目标号码是这一页的主视觉：号码池用取名后玩家在训练家卡片上看到的六位写法 */}
        <section className="gsec cfg-wide">
          <h2 className="gsec-t">目标 Display TID<HintIcon>任一号码命中即可。完成取名后，请查看游戏内的训练家卡片并人工核对 ID。</HintIcon></h2>
          <div className={'grp tgt tid-tgt' + (byId('targets')?.status === 'missing' ? ' missing' : '')}>
            <div className="tid-pool" data-testid="tid-pool">
              {cfg.targets.map((t) => (
                <span key={t} className="tid-chip">
                  <b className="mono">{tid6(t)}</b>
                  <button className="btn ghost xs" aria-label={`移除 ${tid6(t)}`} onClick={() => set({ targets: cfg.targets.filter((x) => x !== t) })}><I.x s={12} /></button>
                </span>
              ))}
              {!cfg.targets.length && <span className="dim">还没有目标号码</span>}
            </div>
            <div className="lrow tid-add">
              <input ref={inputRef} className={'inp soft mono ' + (Number.isNaN(parsed) ? 'bad' : '')} aria-label="目标 Display TID" placeholder="000000" maxLength={6} value={input} onChange={(e) => updateInput(e.target.value.replace(/\D/g, '').slice(0, 6))} onKeyDown={(e) => e.key === 'Enter' && add()} data-testid="tid-input" />
              <button className="btn" onClick={add} disabled={parsed === null || Number.isNaN(parsed)}><I.plus s={14} />加入</button>
              <span className="dim">{parsed !== null && !Number.isNaN(parsed) ? <>将加入 <b className="mono" style={{ color: 'var(--tx-1)' }}>{tid6(parsed)}</b></> : '输入 0–999999 之间的号码，按回车加入'}</span>
            </div>
          </div>
        </section>

        <div className="cfg-col">
          <section className="gsec">
            <h2 className="gsec-t">搜索与时序</h2>
            <div className="grp">
              <div className="lrow">
                {rowKey(<label htmlFor="tid-range">搜索范围</label>, '从 Adv 0 起算，包含上限帧。')}
                <NumInput id="tid-range" className="soft" width="var(--ctl-w)" value={cfg.range} min={0} max={TID_MAX} step={1000} suffix="帧" onChange={(v) => set({ range: v })} />
              </div>
              <div className="lrow">
                {rowKey(<label htmlFor="tid-delay">delay</label>, '取名脚本提前触发的帧数')}
                <NumInput id="tid-delay" className="soft" width="var(--ctl-w)" value={cfg.delay} min={0} max={TID_MAX} suffix="帧" onChange={(v) => set({ delay: v })} />
              </div>
            </div>
          </section>
          <section className="gsec">
            <h2 className="gsec-t">脚本</h2>
            <div className={'grp' + (miss.some((m) => m.group === 'script') ? ' missing' : '')}>
              <div className="slots">
                {([['tidSeed', 'id 测种脚本', 'seed', 'seed'], ['tidNaming', '取名脚本', 'naming', 'naming']] as const).map(([id, l, cat, key]) => {
                  const it = byId(id);
                  const m = !!(it?.required && it.status === 'missing');
                  return (
                    <div key={id} className={'slot ' + (m ? 'missing ' : '') + (focus?.slot === id ? 'focus' : '')}>
                      <div className="lbl"><b>{l}</b>{m ? <span className="tag warn">缺少</span> : it && !it.required && <span className="tag req">可选</span>}</div>
                      <ScriptPicker value={cfg.scripts[key]} onChange={(v) => set({ scripts: { ...cfg.scripts, [key]: v } })} category={cat} autoOpen={focus?.slot === id ? focus.seq : undefined} missing={m} />
                      {it?.why && it.status !== 'ok' && <span className="why">{it.why}</span>}
                    </div>
                  );
                })}
              </div>
            </div>
          </section>
        </div>

        <div className="cfg-col">
          <section className="gsec">
            <h2 className="gsec-t">测种配置<HintIcon>TID 测种只用到眼睛模板、眼睛范围和阈值。NPC 数和时序参数只对定点有用，这里不用填。</HintIcon></h2>
            <div className={'grp' + (miss.some((m) => m.id === 'seedConfig') ? ' missing' : '')}>
              <TidSeed id={cfg.seedConfigId} start={cfg.start} onPick={(id) => set({ seedConfigId: id })} />
              <div className="lrow">
                {rowKey(<label htmlFor="tid-wake">采集前唤醒画面</label>, '自动测种前先按一次 L，等 1 秒画面变亮后再识别眼睛，避免暗屏被误判成闭眼。')}
                <input id="tid-wake" className="switch" type="checkbox" checked={cfg.wakeBeforeCapture !== false} onChange={(e) => set({ wakeBeforeCapture: e.target.checked })} data-testid="tid-wake-before-capture" />
              </div>
            </div>
          </section>
        </div>
      </div>

      <div className="actionbar hunt-bar">
        <div className="ab-opts">
          <Seg label="起点" value={cfg.start} onChange={(start) => set({ start })} options={[
            { v: 'script', l: '测种脚本', tip: '从测种脚本开始：运行 id 测种脚本后捕获 TID/SID Seed。' },
            { v: 'capture', l: '直接捕获', tip: '直接捕获 Seed：已停在小卡比兽眨眼的画面。' },
          ]} />
          <LoopPicker loop={cfg.loop} defaultCount={5} onChange={(loop) => set({ loop })} />
        </div>
        <span className="sp" />
        <div className={'ab-check' + (checks.open ? ' open' : '')} onPointerEnter={checks.show} onPointerLeave={checks.hide}
          onFocus={checks.show} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) checks.hide(); }}>
          <button type="button" className={'ab-check-btn' + (checks.pinned ? ' on' : '')} aria-expanded={checks.open} aria-controls="tid-checks" aria-pressed={checks.pinned} onClick={checks.toggle}>
            {miss.length > 0 ? (
              <span className="blocker">
                <span className="ab-ic"><I.warn s={14} /></span>
                <span className="ab-t"><b>{miss.length === 1 ? `还差 1 项：${miss[0].label}` : `还差 ${miss.length} 项`}</b><small>补齐后即可开始</small></span>
              </span>
            ) : (
              <span className="ab-status">
                <span className={'dot ' + (ready ? 'ok' : otherTask || preflightError ? 'warn' : 'busy')} />
                <span className="ab-t"><b>{idleStatus}</b><small title={preflightError || undefined}>{preflightError || '启动成功后自动保存当前配置'}</small></span>
              </span>
            )}
            <I.chevron s={13} className="ab-check-chev" />
          </button>
          <div id="tid-checks" className="ab-pop" role="dialog" aria-label="启动检查" hidden={!checks.open}
            onClick={(e) => { if ((e.target as HTMLElement).closest?.('.fix')) checks.close(); }}>
            <div className="ab-pop-h"><b>启动检查</b></div>
            {otherTask && !activeRun && <div className="callout warn">另一个自动任务正在运行。</div>}
            {preflightError && <div className="callout warn" role="alert">{preflightError}</div>}
            <div className="checks">
              {preflight.map((p) => (
                <div className="check" key={p.id} data-status={p.status}>
                  <span className="ic">{p.status === 'ok' ? <I.check s={14} className="good-t" /> : <I.warn s={14} className="warn-t" />}</span>
                  <span className="t">
                    <span className="ck-l">{p.label}</span>
                    {/* SPEC-15：模板与识别框的具体像素差只在 why 中，缺项须直接展示，同时保留脚本解析详情。 */}
                    <small className={p.status === 'missing' ? 'issue' : undefined} title={p.detail ?? (p.status === 'missing' ? p.why : undefined)}>{p.detail ?? (p.status === 'missing' ? p.why : undefined)}</small>
                  </span>
                  {p.status !== 'ok' && p.fix && <button className="btn xs fix" onClick={() => requestFix(p.fix!)}>去补齐</button>}
                </div>
              ))}
            </div>
          </div>
        </div>
        {preflightError && <button className="btn" onClick={() => setPreflightAttempt((value) => value + 1)}>重试检查</button>}
        {/* SPEC-22：只差一项时，不必打开清单也能直接补齐。 */}
        {miss.length === 1 && miss[0].fix && <button className="btn fix" onClick={() => requestFix(miss[0].fix!)} aria-label={`补齐 ${miss[0].label}`}>补齐</button>}
        <button data-testid="tid-start" className="btn primary lg" disabled={miss.length > 0 || starting || saving || checkedConfig !== cfg || !!preflightError || otherTask} onClick={start}>{starting ? <Spinner /> : <I.play s={15} />}开始</button>
      </div>
    </div>
  );
}

// SPEC-24: 取名成功只确认脚本已完成，实际 ID 由玩家在游戏中核对。
const namingCopy: Partial<Record<NamingResult['status'], { title: string; detail: string; good?: boolean }>> = {
  done: { title: '取名脚本已执行完毕', detail: '请在游戏中查看训练家卡片确认 ID。', good: true },
  skippedLate: { title: '错过触发帧', detail: '本轮已跳过取名动作。' },
  failed: { title: '取名脚本执行失败', detail: '请查看本轮日志。' },
};

function TidRun({ tabs, onBack }: { tabs: ReactNode; onBack: () => void }) {
  useRunPage();
  const task = useStore((s) => s.task)!;
  const p = task.progress;
  const stopped = task.status === 'stopped';
  const naming = task.naming && namingCopy[task.naming.status];
  const targetRow = useTargetRow(task.runId, task.round, task.summary?.lockedAdv);
  // SPEC-14：预计到达由取名进度的采样时刻和剩余毫秒确定，归零后等待脚本完成时也不后移。
  const arrive = p ? fmtDateTime(p.at + p.etaMs) : undefined;
  const blinking = !p && task.capture ? task.capture : undefined;
  // 既没有倒计时也不在数眨眼的阶段，用已用时间和上次用时说明进展
  const paced = !p && !blinking && !taskStopping(task) && !stopped;
  // 完整 ID 表只属于打开时的那一轮，换轮后不会自己再弹出来。
  const roundKey = `${task.runId}:${task.round}`;
  const [table, setTable] = useState('');
  const namingCard = task.naming && naming && (
            <section className={`report ${naming.good ? 'good' : 'warn'}`} data-testid="naming-result">
              <div className="report-h">
                <div className="report-ic">{naming.good ? <I.check s={18} /> : <I.warn s={18} />}</div>
                <div className="grow">
                  <div className="dim" style={{ fontSize: 12 }}>已确认的执行结果 · 第 {task.naming.round} 轮</div>
                  <h2>{naming.title}</h2>
                  <p>目标 <b className="mono" style={{ fontSize: 18, letterSpacing: '0.08em', color: 'var(--tx-1)' }}>{tid6(task.naming.targetTid)}</b>。{naming.detail}</p>
                </div>
              </div>
              <dl className="evidence" style={{ margin: 0 }}>
                <div className="ev"><dt>计划触发帧</dt><dd className="num">{fmtInt(task.naming.triggerAdv)}</dd></div>
                <div className="ev"><dt>{task.naming.status === 'skippedLate' ? '实际观察 Adv' : '实际触发 Adv'}</dt><dd className="num">{fmtInt(task.naming.actualAdv)} <span className="dim">（{task.naming.actualAdv - task.naming.triggerAdv >= 0 ? '+' : ''}{task.naming.actualAdv - task.naming.triggerAdv} 帧）</span></dd></div>
                <div className="ev"><dt>目标 Adv</dt><dd className="num">{fmtInt(task.naming.targetAdv)}</dd></div>
                <div className="ev"><dt>实际等待</dt><dd className="num">{fmtDuration(task.naming.waitedMs, false)}</dd></div>
              </dl>
              <div className="report-f">
                <button className="btn" onClick={() => openLog({ runId: task.runId, round: task.naming!.round })}>本轮日志</button>
                <button className="btn" onClick={() => navigate('records', { runId: task.runId, round: task.naming!.round })}>轮次记录</button>
                <span className="sp" />
                {stopped && naming.good && <button className="btn primary" onClick={onBack}>返回配置</button>}
              </div>
            </section>
  );
  const report = (
    <>
      {namingCard}
      {naming?.good && <ControllerNeutralInfo receipt={task.report?.controllerNeutral} />}
      {task.report && !naming?.good && <StopReportCard report={task.report} onBackToConfig={onBack} onFix={(action) => {
            if (action.kind === 'openRecord' || action.kind === 'openThreshold') return;
            if (action.kind === 'pickScript' || action.kind === 'addTarget' || action.kind === 'editSeedConfig') onBack();
            requestFix(action);
          }} />}
    </>
  );
  const matches = task.tidMatches;
  return (
    <div className="live-page" data-testid="tid-run">
      <TargetTint />
      <div className="run-view">
        <RunHead task={task} title="TID 乱数" lead={tabs} meta={<>
          <span>{task.round > 0 ? `第 ${task.round} 轮` : stopped ? '未开始' : '准备中'}</span>
          <span>{task.loop.kind === 'infinite' ? '无限循环' : task.loop.kind === 'once' ? '单次' : `共 ${task.loop.count} 轮`}</span>
          {!stopped && <Elapsed since={task.startedAt} />}
        </>} />
        {!stopped && <StoppingNote task={task} />}
        {!stopped && namingCard}
        <RunFlow steps={TID_FLOW} phase={stopped ? task.report?.phase ?? 'idle' : task.phase} stopped={stopped} tone={task.report && reportTone(task.report)} progress={phaseProgress(task)} notes={task.timeline}
          report={report} times={task.phaseTimes}
          results={{
            seed: task.summary?.seed0 && <SeedLine s0={task.summary.seed0} s1={task.summary.seed1} />,
            search: matches && (
              <div className="tid-hit">
                {targetRow && <span className="tid-no" data-testid="tid-target">{tid6(targetRow.display)}</span>}
                {targetRow && <span>TID {String(targetRow.tid).padStart(5, '0')}，SID {String(targetRow.sid).padStart(5, '0')}</span>}
                {targetRow && <span>Adv <b className="num">{fmtInt(targetRow.adv)}</b></span>}
                {/* SPEC-22：大范围行表只保留首块和锁定行，命中还可能早于 Delay，不能把预览数当成全量可达数。 */}
                <span className="dim">表内命中 {fmtInt(matches.length)} 处{matches.length > 1 && task.summary?.lockedAdv !== undefined ? '，已选最早可达的一处' : ''}</span>
                <button className="btn link sm" onClick={() => setTable(roundKey)}>完整 ID 表</button>
              </div>
            ),
            wait: p && task.phase !== 'waitTrigger' && <span>启动取名 Adv <b className="num">{fmtInt(p.triggerAdv)}</b>，目标 Adv <b className="num">{fmtInt(p.targetAdv)}</b></span>,
            naming: task.summary && <span className="dim">delay {task.summary.frozen.delay} 帧</span>,
          }}
          active={(
            <ActiveStep title={taskStopping(task) ? '正在停止' : task.phaseLabel} sub={p && !taskStopping(task) ? '到点运行本轮取名脚本' : undefined}
              count={p ? <Countdown task={task} label="距取名启动 · 预计" /> : blinking ? <div className="big mono"><small>眨眼</small>{blinking.done}/{blinking.total}</div> : paced ? <PhaseClock since={task.phaseSince} /> : null}
              trail={<PhaseTrail task={task} steps={TID_FLOW} />}
              facts={p && (
                <dl className="metrics">
                  <div className="metric"><dt>当前 Adv</dt><dd className="num sig">{fmtInt(p.currentAdv)}</dd></div>
                  <div className="metric" title={arrive}><dt>预计到达</dt><dd className="num">{arrive?.slice(11) ?? '—'}{arrive && arrive.slice(0, 10) !== fmtDateTime(Date.now()).slice(0, 10) && <small>{arrive.slice(5, 10)}</small>}</dd></div>
                </dl>
              )}>
              {p && <AdvAxis p={p} delay={task.summary?.frozen.delay ?? 0} waitFrames={0} triggerLabel="运行取名脚本" delayLabel="取名脚本提前触发的帧数" />}
              {blinking && <BlinkTrack done={blinking.done} total={blinking.total} />}
              {paced && <PhasePace task={task} />}
            </ActiveStep>
          )} />
        <RecentRounds task={task} steps={TID_FLOW} />
      </div>
      {table === roundKey && task.tidMatches && (
        <Modal title={`第 ${task.round} 轮的 ID 数据`} className="tid-modal" width={920} onClose={() => setTable('')}>
          <TidRows key={roundKey} source={{ runId: task.runId, round: task.round }} matches={task.tidMatches} currentAdv={p?.currentAdv} target={task.summary?.lockedAdv} defaultOnly />
        </Modal>
      )}
    </div>
  );
}

// SPEC-22：按任务、轮次和锁定 Adv（帧）读取目标。尚未锁定、行表缺失或查询失败时只显示当前阶段。
function useTargetRow(runId: string, round: number, adv?: number) {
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
