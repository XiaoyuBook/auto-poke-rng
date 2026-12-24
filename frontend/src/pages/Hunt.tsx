import { errorText } from '../lib/frames';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { HuntConfig, HuntDelayUpdate, HuntScriptSlot, HuntSyncMode, PreflightItem, ScriptFile, SeedConfig, StartPoint, TrainerSave } from '../contract/types';
import { applyHuntDelayUpdates, DEFAULT_HUNT_PROFILE, huntDelay, huntDelayUpdates, huntShinyThreshold, huntTransitionHint, MAX_HUNT_REVERSE_WINDOW, MAX_HUNT_SEARCH_RANGE, normalizeHuntConfig, shinyThresholdText, STRATEGY, validHuntProfile } from '../lib/hunt';
import { activeSave, profileOf, sameProfile } from '../lib/saves';
import { useSaves } from '../ui/Saves';
import { HuntDelayModal } from './HuntDelayModal';
import { TargetEditor } from './HuntTarget';
import { api, beginSeedEdit, clearFix, dismissTask, etaNow, isBlinkPhase, missingRequired, pastTrigger, preflightItems, projectedAdv, targetEtaNow, taskStopping, refreshSaves, requestFix, setState, shallow, toast, useStore, getState, type TaskView } from '../store';
import { I, Spinner } from '../ui/icons';
import { HintIcon, Modal, NumInput, Seg, TargetTint, rowKey, useHoverPin, useNow } from '../ui/common';
import { ScriptPicker } from '../ui/ScriptPicker';
import { useRunPage } from '../ui/handoff';
import { ActiveStep, HUNT_FLOW, PhasePace, PhaseTrail, RecentRounds, RunFlow, RunHead, STARTER_FLOW, lastPhaseTime } from '../ui/RunFlow';
import { BeadCount, RunBeads } from '../ui/RunBeads';
import { isStarter, spName } from '../data/game';
import { natureOptions } from '../ui/SearchSelect';
import { SeedConfigField, SeedEditCard, useScopedSeedEditor, useSeedConfigs } from '../ui/SeedConfigEditor';
import { RULE_TEXT, groupParts, isShinyFilter, wantsShiny } from '../lib/target';
import { fmtClockSpan, fmtDuration, fmtElapsed, fmtInt, normSeed } from '../lib/format';
import {
  AdvAxis, BlinkTrack, Elapsed, FrozenCard, LockedTarget, SeedLine, StopReportCard, StoppingNote, phaseName, phaseProgress, reportTone,
} from '../ui/run';

/** 过场校正配置槽按已保存的 ID 选择。每次补齐序号变化时定位到该槽，缺失的 ID 留给玩家选择。 */
export function TransitionConfigSlot({ id, configs, onSelect, focusSeq }: { id?: string; configs: SeedConfig[]; onSelect: (id: string) => void; focusSeq?: number }) {
  const transitions = configs.filter((c) => c.kind === 'transition');
  const selected = transitions.find((c) => c.id === id);
  const scope = 'hunt.transition';
  const editingHere = useScopedSeedEditor(scope, id, onSelect);
  const select = useRef<HTMLSelectElement>(null);
  useEffect(() => {
    // SPEC-03：配置与脚本的补齐入口相邻。模板存在时定位到编辑处，配置缺失时让玩家直接选择。
    if (!focusSeq) return;
    select.current?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    select.current?.focus({ preventScroll: true });
  }, [focusSeq]);
  return (
    <div className="slot">
      <div className="lbl"><b>过场校正配置</b></div>
      {/* SPEC-03: 即使只有一份预设也要由玩家显式选择，显示值须与启动时冻结的 ID 一致。 */}
      <select ref={select} className="sel sm" aria-label="过场校正配置" value={id ?? ''} disabled={editingHere} onChange={(e) => onSelect(e.target.value)}>
        <option value="">请选择过场配置</option>
        {id && !selected && <option value={id} disabled>{id}（未找到）</option>}
        {transitions.map((c) => <option key={c.id} value={c.id}>{c.id}</option>)}
      </select>
      {!transitions.length && <span className="why">暂无可用的过场配置</span>}
      <span className="why">过场后最多校正 2 次，失败直接进入下一轮</span>
      <button className="btn ghost xs" style={{ alignSelf: 'flex-start' }} disabled={!selected || editingHere}
        onClick={() => selected && beginSeedEdit('edit', selected.id, scope)}>编辑此配置</button>
      {/* SPEC-03: 有游走推进干扰的过场适用 20 眨；玩家可按实际场景直接使用 7 眨配置。 */}
      {selected?.onePkNpc === false && <span className="why">当前配置将采集 7 眨。若过场后有宝可梦干扰，请勾选『1 PK NPC 校正』以采集 20 眨。</span>}
      {editingHere && <SeedEditCard testId="transition-config" />}
    </div>
  );
}

/** SPEC-26/27/9C：用最近保存的配置承接未提交的编辑。相同字段已被校准或另行保存时采用新值。 */
function restoreDraft(base: HuntConfig, draft: HuntConfig, saved: HuntConfig) {
  if (draft === base) return null;
  const merge = <T extends object,>(before: T, edited: T, latest: T, skip: (keyof T)[] = []) => {
    const next = { ...latest };
    for (const key of Object.keys(edited) as (keyof T)[]) {
      if (skip.includes(key) || Object.is(edited[key], before[key])) continue;
      if (JSON.stringify(latest[key]) === JSON.stringify(before[key])) next[key] = edited[key];
    }
    return next;
  };
  // 每个脚本槽、档案 ID 和校正项可以独立修改。目标物种与筛选组、两段 Seed 等必须整体保持一致。
  const next = merge(base, draft, saved, ['scripts', 'profile', 'correction', 'delay', 'delaySpecies', 'delaysBySpecies', 'starterDelaysBySpecies']);
  // SPEC-08/9C：物种决定托管脚本，不能把旧草稿的开关套到另一物种，也不能从校正进入博士对话。
  // 组合冲突时采用最新保存的配方，保留同物种的筛选编辑和仍可用的脚本或测种起点。
  const usesRecipe = (source: HuntConfig) => next.target.species === source.target.species && next.starterAuto === source.starterAuto;
  if ((!usesRecipe(draft) && !usesRecipe(saved)) || (next.starterAuto && next.start === 'correction')) {
    if (next.target.species !== saved.target.species) next.target = saved.target;
    next.starterAuto = saved.starterAuto;
    if (next.starterAuto && next.start === 'correction') next.start = saved.start;
  }
  next.scripts = merge(base.scripts, draft.scripts, saved.scripts);
  next.profile = merge(base.profile ?? DEFAULT_HUNT_PROFILE, draft.profile ?? DEFAULT_HUNT_PROFILE, saved.profile ?? DEFAULT_HUNT_PROFILE);
  next.correction = merge(base.correction, draft.correction, saved.correction);
  // SPEC-08/09：只恢复玩家显式改过且没有被新保存替换或清除的策略。估算变化不属于策略修改。
  const changed = [...huntDelayUpdates(saved, base), ...huntDelayUpdates(base, saved)];
  const updates = huntDelayUpdates(draft, base).filter(({ species, starter }) =>
    !changed.some((item) => item.species === species && item.starter === starter));
  const cfg = applyHuntDelayUpdates(next, updates);
  return JSON.stringify(cfg) === JSON.stringify(saved) ? null : { saved, cfg };
}

export function HuntPage() {
  const task = useStore((s) => s.task);
  const showRun = task && task.kind !== 'tid';
  const draft = useStore((s) => s.huntDraft);
  const [savedConfig, setSavedConfig] = useState<HuntConfig | null>(null);
  const connected = useStore((s) => s.connected);
  const [loadError, setLoadError] = useState('');
  const [attempt, setAttempt] = useState(0);
  // SPEC-32：玩家档案来自 BDSP 共享存档。页面把当前存档写进展示与提交的配置，
  // 已保存版本也按同一存档比较，切换存档不会被当成未保存的修改。
  const saves = useSaves();
  const savesFailed = useStore((s) => s.savesError);
  const current = activeSave(saves);
  const viewSaved = useMemo(() => savedConfig && withProfile(savedConfig, current), [savedConfig, current]);
  const viewCfg = useMemo(() => draft?.cfg && withProfile(draft.cfg, current), [draft?.cfg, current]);
  useEffect(() => {
    if (!connected) { setSavedConfig(null); return; }
    let active = true;
    api().request('hunt.getConfig', {}).then((raw) => {
      if (!active) return;
      const config = normalizeHuntConfig(raw);
      // SPEC-26/27：只保存 OCR 区域不会更改任务配置。返回时仍须重读校准结果并按合并后的完整草稿重做预检。
      setState(({ huntDraft }) => ({ huntDraft: huntDraft && restoreDraft(huntDraft.saved, huntDraft.cfg, config) }));
      setLoadError('');
      setSavedConfig(config);
    }).catch((error: unknown) => {
      if (active) {
        const message = errorText(error);
        // SPEC-9C: 配置文件无法安全读取时，提醒备份原文件并重新配置，避免玩家误以为已自动修复。
        setLoadError(message.includes('备份') && message.includes('重新配置')
          ? message
          : `定点配置读取失败，请先备份原配置文件后重新配置：${message}`);
      }
    });
    return () => { active = false; };
  }, [connected, attempt]);
  if (loadError) return <div className="page"><div className="callout warn" role="alert">{loadError}<button className="btn sm" onClick={() => { setLoadError(''); setAttempt((value) => value + 1); }}>重试</button></div></div>;
  if (!saves && savesFailed) return <div className="page"><div className="callout warn" role="alert">玩家存档读取失败：{savesFailed}<button className="btn sm" onClick={() => refreshSaves().catch(() => undefined)}>重试</button></div></div>;
  if (!savedConfig || !viewSaved || !saves) return <div className="page"><Spinner /></div>;

  // SPEC-9C：只有显式放弃时交回当前保存对象。保存回执到达前手动改回旧值仍是一次新编辑。
  const setCfg = (cfg: HuntConfig) => setState(() => ({ huntDraft: cfg === viewSaved ? null : { saved: savedConfig, cfg } }));
  const applySaved = (submitted: HuntConfig, raw: HuntConfig) => {
    const saved = normalizeHuntConfig(raw);
    setSavedConfig(saved);
    // SPEC-9C：保存期间继续编辑的字段仍是草稿。若已经切页并载入新配置，旧页面的迟到回执不再接管草稿。
    setState(({ huntDraft }) => huntDraft?.saved === savedConfig
      ? { huntDraft: restoreDraft(submitted, huntDraft.cfg, saved) } : {});
    return saved;
  };
  const saveDelay = async (delayUpdate: HuntDelayUpdate) => {
    const saved = await api().request('hunt.saveConfig', { delayUpdate });
    return applySaved(savedConfig, saved);
  };
  if (showRun) return <HuntRun key={task.runId} cfg={savedConfig} saveDelay={saveDelay} />;
  const cfg = viewCfg ?? viewSaved;
  return <HuntConfigView cfg={cfg} savedConfig={viewSaved} setCfg={setCfg} dirty={JSON.stringify(cfg) !== JSON.stringify(viewSaved)} applySaved={applySaved} />;
}

/** 用当前存档替换配置里的档案副本；已一致时返回原对象，避免触发重复预检。 */
function withProfile(config: HuntConfig, save: TrainerSave | undefined): HuntConfig {
  return !save || sameProfile(config.profile, save) ? config : { ...config, profile: profileOf(save) };
}

// ════════════════════════════ 配置 ════════════════════════════
/** 编辑定点草稿。保存或启动成功后将提交版本与网关确认的配置交给 applySaved，失败保留草稿。 */
export function HuntConfigView({ cfg, savedConfig, setCfg, dirty, applySaved }: { cfg: HuntConfig; savedConfig: HuntConfig; setCfg: (c: HuntConfig) => void; dirty: boolean; applySaved: (submitted: HuntConfig, saved: HuntConfig) => void }) {
  const [preflight, setPreflight] = useState<PreflightItem[]>([]);
  const fix = useStore((s) => s.fixRequest);
  const otherTask = useStore((s) => s.activity.mode !== 'normal' || Boolean(s.task && s.task.status !== 'stopped'));
  const preflightRevision = useRef(0);
  const [preflightError, setPreflightError] = useState('');
  const [checkedConfig, setCheckedConfig] = useState<HuntConfig | null>(null);
  const [preflightAttempt, setPreflightAttempt] = useState(0);
  const devices = useStore((s) => s.devices, shallow);
  const [starting, setStarting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [focusSlot, setFocusSlot] = useState<{ slot: string; seq: number } | null>(null);
  const seedCfgs = useSeedConfigs();
  const [delayOpen, setDelayOpen] = useState(false);
  const [corrOpen, setCorrOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const checks = useHoverPin();
  const targetsRef = useRef<HTMLDivElement>(null);
  const seedRef = useRef<HTMLDivElement>(null);
  const framing = useStore((s) => !!s.framing);

  const canStarter = isStarter(cfg.target.species);
  const starter = cfg.starterAuto && canStarter;
  const delayUpdates = useMemo(() => huntDelayUpdates(cfg, savedConfig), [cfg, savedConfig]);
  const previewDelay = delayUpdates.find((update) => update.species === cfg.target.species && update.starter === starter)?.delay
    ?? (starter && !cfg.starterDelaysBySpecies?.[cfg.target.species]
      ? delayUpdates.find((update) => update.species === cfg.target.species && !update.starter)?.delay : undefined);
  const delay = huntDelay(cfg, starter, checkedConfig === cfg ? preflight.find((item) => item.id === 'delay')?.delay : undefined);
  const threshold = huntShinyThreshold(cfg, starter);
  const profile = cfg.profile ?? DEFAULT_HUNT_PROFILE;
  const profileValid = validHuntProfile(profile);
  const syncMode = cfg.syncMode ?? 'off';
  // SPEC-09: 两种初始队首状态共用原版脚本槽，旧同步路径保存在配置中以兼容历史数据。
  const syncEnabled = !starter && (syncMode === 'sync' || syncMode === 'noSync');
  const hasLegacySyncSlots = Boolean(cfg.scripts.sync_switch || cfg.scripts.sync_shiny);
  const scriptSlots: [HuntScriptSlot, string, ScriptFile['category']][] = [
    ['seed', '测种脚本', 'seed'],
    ['advance', '过帧脚本', 'advance'],
    ['shiny', '撞闪脚本', 'shiny'],
    ['reverse', '捕捉反查脚本', 'reverse'],
  ];

  // 配置或设备变化 → 请求后端重算启动检查
  useEffect(() => {
    let active = true;
    setCheckedConfig(null);
    setPreflightError('');
    // SPEC-32: 文本输入未形成有效档案前阻止提交，避免无效 ID 进入宿主预检。
    if (!profileValid) return;
    const configRevision = ++preflightRevision.current;
    const requestId = crypto.randomUUID();
    const id = window.setTimeout(() => {
      api().request('hunt.preflight', { config: cfg, delayUpdates, configRevision, requestId })
        .then((result) => {
          const items = active && preflightItems(result, requestId, configRevision);
          if (items) { setPreflight(items); setCheckedConfig(cfg); }
        })
        .catch((error: unknown) => { if (active) setPreflightError(errorText(error)); });
    }, 120);
    return () => { active = false; clearTimeout(id); };
  }, [cfg, delayUpdates, devices.video, devices.easycon, framing, seedCfgs, preflightAttempt, profileValid]);

  // 处理“去补齐”
  useEffect(() => {
    if (!fix) return;
    const a = fix.action;
    if (a.kind === 'pickScript') {
      // SPEC-03/19：预检行、唯一阻塞项和停机建议共用这条路径，传递本次序号让选择器重新展开。
      setFocusSlot({ slot: a.slot, seq: fix.seq });
    }
    if (a.kind === 'addTarget') targetsRef.current?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    if (a.kind === 'enterSeed') seedRef.current?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    if (a.kind === 'addTarget') setTimeout(() => document.querySelector<HTMLButtonElement>('[data-testid=change-target]')?.focus(), 300);
    clearFix();
  }, [fix]);

  const set = (p: Partial<HuntConfig>) => {
    // SPEC-03/19：选择后或切换到托管模式后，重新挂载槽位不能重放上一次补齐。
    setFocusSlot(null);
    setCfg({ ...cfg, ...p });
  };
  const setScript = (slot: HuntScriptSlot, v: string | null) => set({ scripts: { ...cfg.scripts, [slot]: v } });
  const miss = missingRequired(preflight);
  const byId = (id: string) => preflight.find((p) => p.id === id);
  const fixItem = (item: PreflightItem) => {
    // SPEC-03: 选了过场脚本时过场配置槽常显，补齐时定位到它；没有有效文件时留给玩家显式选取。
    if (item.id === 'transitionConfig') {
      setFocusSlot((previous) => ({ slot: item.id, seq: (previous?.seq ?? 0) + 1 }));
      if (item.fix?.kind === 'editSeedConfig') {
        const configId = item.fix.configId;
        if (!seedCfgs.some((config) => config.kind === 'transition' && config.id === configId)) return;
      }
    }
    if (item.fix) void requestFix(item.fix, item.id);
  };

  const start = async () => {
    if (!profileValid) return;
    setStarting(true);
    try {
      // SPEC-9C: 设备或脚本可能在预检后失效。只让启动事务提交配置，拒绝时草稿与磁盘均保持原状。
      const started = await api().request('hunt.start', { config: cfg, delayUpdates });
      applySaved(cfg, started.config);
    } catch (error) {
      toast(errorText(error), 'error');
      setPreflightAttempt((value) => value + 1);
    } finally {
      setStarting(false);
    }
  };
  const save = async () => {
    if (!profileValid) return;
    setSaving(true);
    try {
      const saved = await api().request('hunt.saveConfig', { config: cfg, delayUpdates });
      applySaved(cfg, saved);
      toast('已保存任务配置', 'good');
    } catch (error) {
      toast(errorText(error), 'error');
    } finally {
      setSaving(false);
    }
  };

  const stepState = (ids: string[]) => {
    const items = ids.map(byId).filter(Boolean) as PreflightItem[];
    if (items.some((i) => i.required && i.status === 'missing')) return 'miss';
    if (items.length && items.every((i) => i.status === 'ok' || !i.required)) return 'ok';
    return '';
  };

  const slotMissing = (id: string) => byId(id)?.required && byId(id)?.status === 'missing';
  const scriptStep = stepState([...scriptSlots.map(([slot]) => slot), 'starterScripts', 'transition', 'escape']);

  const startState = stepState(['existingSeed']);
  const eyeState = stepState(['seedConfig']);
  const shownChecks = preflight.filter((p) => p.required || p.status !== 'ok');
  const readyCount = preflight.filter((p) => p.required && p.status === 'ok').length;
  const idleStatus = otherTask ? '另一个自动任务正在运行'
    : preflightError ? '启动检查失败'
      : !profileValid ? '玩家档案有误'
        : checkedConfig !== cfg ? '正在检查启动条件…' : '启动条件已就绪';

  // 托管不支持从校正开始。万一配置里留着这个起点，仍把它列出来让玩家看到并改掉，预检会说明原因。
  const startOptions = ([
    ['script', '测种脚本', '从测种脚本开始：游戏停在任意可运行测种脚本的位置。程序先运行测种脚本再捕获。'],
    ['capture', '直接捕获', starter ? '直接捕获 Seed：停在「怎么回事？刚才那两人……」的放大对话，眼睛可见。' : '直接捕获 Seed：角色已站在测种位置，眼睛清晰可见。'],
    ['correction', '从校正开始', '已有 Seed，从校正开始：你已知道 Seed 并推进过一段。程序先校正当前位置再搜索。'],
  ] as Array<[StartPoint, string, string]>).filter(([k]) => !(starter && k === 'correction' && cfg.start !== 'correction'));
  // 运行参数有误时展开折叠的搜索与校正，玩家不用先找到它在哪。
  const searchShown = searchOpen || stepState(['parameters']) === 'miss';
  const rank = (p: PreflightItem) => (p.required && p.status === 'missing' ? 0 : p.status !== 'ok' ? 1 : 2);
  const orderedChecks = [...shownChecks].sort((a, b) => rank(a) - rank(b));
  const startLabel = startOptions.find(([k]) => k === cfg.start)?.[1] ?? '';

  return (
    <div className="page hunt-cfg">
      <TargetTint id={cfg.target.species} shiny={wantsShiny(cfg.target.species, cfg.target.groups)} />
      <div className="page-hero">
        <div className="page-hero-t"><h1>定点乱数</h1></div>
        <span className="sp" />
        {dirty && <span className="tag link">有未保存的修改</span>}
        {/* SPEC-9C：放弃只还原最新已保存的任务配置，独立保存的 OCR 区域和样本不受影响。 */}
        {dirty && <button className="btn ghost sm" onClick={() => setCfg(savedConfig)} disabled={saving || starting}>放弃修改</button>}
        <button className="btn sm" onClick={save} disabled={!dirty || saving || starting || !profileValid}><I.save s={13} />保存配置</button>
      </div>
      <div className="cfg-cols">
        {/* 第一排：目标横幅占满整行，右半与下方右列同宽，放怎么遇到它的设置 */}
        <section className="gsec cfg-wide" ref={targetsRef} data-tour="hunt-group-target">
          <h2 className="gsec-t">目标<HintIcon>{RULE_TEXT}。一次任务只刷一种宝可梦；换精灵时保留已有条件组。</HintIcon></h2>
          <TargetEditor cfg={cfg} set={set} missing={stepState(['target']) === 'miss'}>
            {canStarter && (
              <label className="lrow" data-testid="starter-toggle">
                {rowKey('御三家全自动', '程序接管固定对话、光标和精灵选择，自动绑定内置测种与反查脚本；你只需调整眼睛 ROI、匹配阈值、delay 和判闪阈值。')}
                <input className="switch" type="checkbox" checked={cfg.starterAuto} onChange={(e) => set({ starterAuto: e.target.checked, ...(e.target.checked && cfg.start === 'correction' ? { start: 'capture' } : {}) })} />
              </label>
            )}
            {/* 队首同步 SPEC-09：两种初始队首状态共用原版脚本槽；御三家托管时程序固定队首 */}
            {!starter && (
              <div className="lrow">
                {rowKey(<label htmlFor="hunt-sync-mode">队首同步</label>, syncEnabled ? '选择存档中的队首状态，重开后以此为准。' : undefined)}
                <select className="sel soft" id="hunt-sync-mode" value={syncMode} onChange={(e) => set({ syncMode: e.target.value as HuntSyncMode })}>
                  <option value="off">关闭</option>
                  <option value="noSync">首位普通精灵（双表）</option>
                  <option value="sync">首位同步精灵（双表）</option>
                </select>
              </div>
            )}
            {syncEnabled && (
              <div className="lrow">
                {rowKey(<label htmlFor="hunt-sync-nature">同步性格</label>, '同步表按队首同步精灵的性格筛选，非同步表继续使用目标筛选中的性格。')}
                <select className="sel soft" id="hunt-sync-nature" value={cfg.syncNature ?? ''} onChange={(e) => set({ syncNature: e.target.value })}>
                  <option value="">选择同步性格</option>
                  {natureOptions().map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
                </select>
              </div>
            )}
          </TargetEditor>
        </section>

          {/* 起点在底部操作栏选择；从校正开始时在这里填写已知的 Seed */}
          {cfg.start === 'correction' && (
            <section className="gsec cfg-wide" ref={seedRef} data-tour="hunt-group-start">
              <h2 className="gsec-t">已有 Seed</h2>
              <div className={'grp grp-pad fields' + (startState === 'miss' ? ' missing' : '')}>
                <div className="field grow"><label>Seed0</label><input className={'inp mono ' + (slotMissing('existingSeed') ? 'bad' : '')} placeholder="16 位十六进制" value={cfg.existingSeed?.seed0 ?? ''} onChange={(e) => set({ existingSeed: { seed0: e.target.value.toUpperCase(), seed1: cfg.existingSeed?.seed1 ?? '', adv: cfg.existingSeed?.adv ?? 0 } })} /></div>
                <div className="field grow"><label>Seed1</label><input className="inp mono" placeholder="16 位十六进制" value={cfg.existingSeed?.seed1 ?? ''} onChange={(e) => set({ existingSeed: { seed0: cfg.existingSeed?.seed0 ?? '', seed1: e.target.value.toUpperCase(), adv: cfg.existingSeed?.adv ?? 0 } })} /></div>
                <div className="field" style={{ width: 130 }}><label>大约已推进 Adv</label><NumInput value={cfg.existingSeed?.adv ?? 0} min={0} onChange={(v) => set({ existingSeed: { seed0: cfg.existingSeed?.seed0 ?? '', seed1: cfg.existingSeed?.seed1 ?? '', adv: v } })} /></div>
              </div>
              <p className="gnote hint-d">你已知道 Seed 并推进过一段。程序先校正当前位置再搜索。</p>
            </section>
          )}

        {/* 下方两列逐行对齐：时序与判闪对脚本（各 4 行），眼睛识别对过场与续搜（各 2 行） */}
        <div className="cfg-col">
          {/* 时序与判闪 */}
          <section className="gsec" data-tour="hunt-group-timing">
            <h2 className="gsec-t">时序与判闪</h2>
            <div className="grp">
              <div className="lrow">
                {rowKey('delay 策略', '按物种独立保存，每轮开始时冻结')}
                <button className="sel soft" onClick={() => setDelayOpen(true)} data-testid="delay-btn">{STRATEGY[delay.strategy]} · 下轮 <b className="num">{delay.nextEstimate}</b></button>
              </div>
              <div className="lrow">
                {/* SPEC-12: 关键词取决于目标物种，阈值来源及能否关闭取决于托管模式。 */}
                {rowKey(<label htmlFor="hunt-shiny-threshold">判闪阈值</label>, threshold === 0 ? '自动 OCR 判闪已关闭。撞闪脚本和已配置的反查仍会执行。' : <>
                  {starter ? '御三家：' : '普通定点：'}{canStarter ? '「去吧/上吧」到战斗按钮' : '「出现了！」到「去吧/上吧」'}的间隔达到阈值时提示疑似闪光。{!starter && '设为 0 可关闭自动判闪。'}
                </>)}
                <NumInput key={starter ? 'starter' : 'ordinary'} id="hunt-shiny-threshold" className="soft" width={CTL_W} value={threshold} min={starter ? 0.05 : 0} max={300} step={0.05} suffix="秒" onChange={(v) => set(starter ? { starterShinyThresholdSec: v } : { shinyThresholdSec: v })} />
              </div>
              {/* SPEC-20: 普通定点和御三家共用开关，出闪时由后端长按截图键 5 秒。 */}
              <div className="lrow">
                {rowKey(<label htmlFor="hunt-auto-record-on-shiny">出闪自动录像</label>, '出闪后长按截图键 5 秒，保存过去 30 秒的录像。')}
                <input id="hunt-auto-record-on-shiny" className="switch" type="checkbox" checked={cfg.autoRecordOnShiny} onChange={(e) => set({ autoRecordOnShiny: e.target.checked })} />
              </div>
              {!starter && (
                <button className="lrow lrow-btn" onClick={() => setSearchOpen(!searchShown)} aria-expanded={searchShown} data-testid="search-fold">
                  <span className="lrow-k">搜索与校正</span>
                  {!searchShown && <span className="lrow-v num">{fmtInt(cfg.range)} 帧 · 校正 {cfg.correction.attempts} 次</span>}
                  <I.chevron s={14} className="lrow-chev" style={{ transform: searchShown ? 'rotate(90deg)' : undefined }} />
                </button>
              )}
              {!starter && searchShown && (
                <div className="grp-sub">
                  {/* SPEC-21: 校正只更新当前帧，候选仍从相同 Seed 的原表选取。 */}
                  <div className="lrow">
                    {rowKey(<label htmlFor="hunt-search-range">搜索上限</label>, '从 Seed 第 0 帧起算，包含第 0 帧和上限帧。校正后继续使用这张候选表。')}
                    <NumInput id="hunt-search-range" className="soft" width={CTL_W} value={cfg.range} min={0} max={MAX_HUNT_SEARCH_RANGE} step={10000} suffix="帧" onChange={(v) => set({ range: Math.trunc(v) })} />
                  </div>
                  <div className="lrow">
                    {rowKey(<label htmlFor="hunt-reverse-window">反查窗口</label>, '已配置捕捉反查脚本时使用')}
                    <NumInput id="hunt-reverse-window" className="soft" width={CTL_W} value={cfg.reverseWindow ?? 500} min={0} max={MAX_HUNT_REVERSE_WINDOW} suffix="帧" onChange={(v) => set({ reverseWindow: Math.trunc(v) })} />
                  </div>
                  {/* SPEC-05：触发帧落在等待上限时就能等待，覆盖整个搜索区间才可留空。 */}
                  <div className="lrow">
                    {rowKey(<label htmlFor="hunt-max-wait">最大等待</label>, '不选过帧脚本时，最大等待须大于或等于搜索上限。过场前需过帧或换队首时请选脚本')}
                    <NumInput id="hunt-max-wait" className="soft" width={CTL_W} value={cfg.maxWait} min={0} suffix="帧" onChange={(v) => set({ maxWait: v })} />
                  </div>
                  <div className="lrow">
                    {rowKey('校正与补救', `失败后${cfg.correction.onFail === 'reseed' ? `重测 Seed（${cfg.correction.reseedAttempts} 次）` : '进入下一轮'}`)}
                    <button className="sel soft" onClick={() => setCorrOpen(true)}>上限 {fmtInt(cfg.correction.maxAdv)} · {cfg.correction.attempts} 次</button>
                  </div>
                </div>
              )}
            </div>
          </section>

          {/* 眼睛识别 */}
          <section className="gsec" data-tour="hunt-group-eye">
            <h2 className="gsec-t">眼睛识别</h2>
            <div className={'grp' + (eyeState === 'miss' ? ' missing' : '')}>
              <SeedConfigField
                layout="rows"
                scope="hunt.seed"
                label="Seed 配置"
                value={cfg.seedConfigId}
                fixedId={starter ? 'config_starter.json' : undefined}
                kinds={['normal']}
                onChange={(id) => set({ seedConfigId: id })}
              />
              <div className="lrow">
                {rowKey(<label htmlFor="hunt-wake-before-capture">采集前唤醒画面</label>, '自动测种和校正前先按一次 L，等 1 秒画面变亮后再识别眼睛，避免暗屏被误判成闭眼。')}
                <input id="hunt-wake-before-capture" className="switch" type="checkbox" checked={cfg.wakeBeforeCapture !== false} onChange={(e) => set({ wakeBeforeCapture: e.target.checked })} />
              </div>
            </div>
          </section>
        </div>

        <div className="cfg-col">
          {/* 脚本 */}
          <section className="gsec" data-tour="hunt-group-scripts">
            <h2 className="gsec-t">脚本{starter && <HintIcon>{STARTER_SCRIPTS}</HintIcon>}</h2>
            <div className={'grp' + (scriptStep === 'miss' ? ' missing' : '')}>
              {starter ? (
                <>
                  {/* 御三家托管：内置脚本只读展示，逐行与左侧时序与判闪对齐，完整说明在标题的说明图标里 */}
                  <div className="lrow">{rowKey('测种脚本')}<span className="lrow-v starter-v"><I.lock s={12} />内置</span></div>
                  <div className="lrow">{rowKey('捕捉反查脚本')}<span className="lrow-v starter-v"><I.lock s={12} />内置</span></div>
                  <div className="lrow">{rowKey('过帧与撞闪脚本')}<span className="lrow-v dim">不需要</span></div>
                </>
              ) : (
                <div className="slots">
                  {scriptSlots.map(([slot, label, cat]) => {
                    const it = byId(slot);
                    const required = it?.required;
                    const missing = required && it?.status === 'missing';
                    return (
                      <div key={slot} className={'slot ' + (missing ? 'missing ' : '') + (focusSlot?.slot === slot ? 'focus' : '')} key-seq={focusSlot?.seq} data-slot={slot}>
                        {/* 必需是常态，只标出可选和缺少的槽，就绪状态不再逐行重复 */}
                        <div className="lbl">
                          <b>{label}</b>
                          {missing ? <span className="tag warn">缺少</span> : !required && <span className="tag req">可选</span>}
                        </div>
                        <ScriptPicker value={cfg.scripts[slot]} onChange={(v) => setScript(slot, v)} category={cat} autoOpen={focusSlot?.slot === slot ? focusSlot.seq : undefined} testId={'pick-' + slot} missing={missing} />
                        {it?.why && it.status !== 'ok' && <span className="why">{it.why}</span>}
                        {slot === 'reverse' && !cfg.scripts.reverse && <span className="why warn-t">不选则不出闪时不反查，也不会产生 delay 样本</span>}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </section>

          {/* 过场与续搜：低频设置，和左侧眼睛识别逐行对齐。选了过场脚本才需要过场校正配置，开了逃跑续搜才选逃跑脚本。 */}
          {!starter && (
            <section className="gsec" data-tour="hunt-group-extra">
              <h2 className="gsec-t">过场与续搜</h2>
              <div className="grp">
                <div className="slots">
                  <div data-slot="transition" className={'slot ' + (slotMissing('transition') ? 'missing ' : '') + (focusSlot?.slot === 'transition' ? 'focus' : '')}>
                    <div className="lbl"><b>过场脚本</b>{slotMissing('transition') ? <span className="tag warn">缺少</span> : !byId('transition')?.required && <span className="tag req">可选</span>}</div>
                    <ScriptPicker value={cfg.scripts.transition} onChange={(v) => setScript('transition', v)} category="transition" autoOpen={focusSlot?.slot === 'transition' ? focusSlot.seq : undefined} missing={slotMissing('transition')} />
                    <span className="why hint-d">{huntTransitionHint(cfg.transitionReserve)}</span>
                  </div>
                  {cfg.scripts.transition && <TransitionConfigSlot id={cfg.transitionConfigId} configs={seedCfgs} focusSeq={focusSlot?.slot === 'transitionConfig' ? focusSlot.seq : undefined} onSelect={(id) => set({ transitionConfigId: id || undefined })} />}
                  {/* SPEC-19: 未选脚本不触发逃跑，选中后才由正式预检校验脚本。 */}
                  <label className="lrow">
                    <span className="lrow-k">
                      <span className="lrow-l">逃跑续搜<HintIcon>{ESCAPE_HINT}</HintIcon></span>
                      {threshold === 0 ? <small className="warn-t">开启逃跑续搜需要将判闪阈值设为大于 0。</small> : <small className="hint-d">{ESCAPE_HINT}</small>}
                    </span>
                    <input className="switch" type="checkbox" checked={cfg.escapeContinue} onChange={(e) => set({ escapeContinue: e.target.checked })} />
                  </label>
                  {cfg.escapeContinue && (
                    <div data-slot="escape" className={'slot ' + (slotMissing('escape') ? 'missing ' : '') + (focusSlot?.slot === 'escape' ? 'focus' : '')}>
                      <div className="lbl"><b>逃跑脚本</b>{slotMissing('escape') ? <span className="tag warn">缺少</span> : !byId('escape')?.required && <span className="tag req">可选</span>}</div>
                      <ScriptPicker value={cfg.scripts.escape} onChange={(v) => setScript('escape', v)} category="escape" autoOpen={focusSlot?.slot === 'escape' ? focusSlot.seq : undefined} missing={slotMissing('escape')} />
                      {!cfg.scripts.escape && <span className="why">未选择逃跑脚本时按反查配置收尾。</span>}
                    </div>
                  )}
                </div>
              </div>
            </section>
          )}
          {starter && <p className="gnote hint-d">{STARTER_SCRIPTS}</p>}
          {/* SPEC-09: 同步切换与特殊遭遇沿用原版槽位和调用参数。 */}
          {syncEnabled && <p className="gnote hint-d">切换队首时复用过帧脚本并注入 <code>$精灵切换开关 = 1</code>。红圣菇／美梦神共用撞闪脚本，自动注入 <code>_瞬移精灵槽位</code>。</p>}
          {!starter && hasLegacySyncSlots && <p className="gnote">旧同步槽已保留在配置文件中，运行时使用过帧和撞闪槽。</p>}
        </div>
      </div>

      {/* 底部操作栏：起点、运行次数、启动检查、开始 */}
      <div className="actionbar hunt-bar" data-tour="hunt-actionbar">
        <div className="ab-opts">
          {/* SPEC-08/9C：御三家托管不能从校正开始。选项只写怎么进入，完整说明在悬停时显示。 */}
          <Seg label="起点" value={cfg.start} onChange={(k) => set({ start: k })}
            options={startOptions.map(([v, l, tip]) => ({ v, l, tip, attrs: { 'data-start': v } }))} />
          <LoopPicker loop={cfg.loop} onChange={(loop) => set({ loop })} />
        </div>
        <span className="sp" />
        <div className={'ab-check' + (checks.open ? ' open' : '')} onPointerEnter={checks.show} onPointerLeave={checks.hide}
          onFocus={checks.show} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) checks.hide(); }}>
          {/* 启动检查：悬停浮出清单，移开收起；点击后固定显示，再点或按 Esc 收起。点清单里的补齐按钮也会收起。 */}
          <button type="button" className={'ab-check-btn' + (checks.pinned ? ' on' : '')} aria-expanded={checks.open} aria-controls="hunt-checks" aria-pressed={checks.pinned}
            onClick={checks.toggle} data-testid="launch-check">
            {miss.length > 0 ? (
              <span className="blocker" data-testid="blocker">
                <span className="ab-ic"><I.warn s={14} /></span>
                <span className="ab-t">
                  <b>{miss.length === 1 ? `还差 1 项：${miss[0].label}` : `还差 ${miss.length} 项`}</b>
                  <small>{miss.length === 1 && miss[0].detail && miss[0].why && miss[0].why !== miss[0].detail ? miss[0].why : readyCount > 0 ? `其余 ${readyCount} 项已就绪` : '补齐后即可开始'}</small>
                </span>
              </span>
            ) : (
              <span className="ab-status">
                <span className={'dot ' + (idleStatus === '启动条件已就绪' ? 'ok' : otherTask || preflightError || !profileValid ? 'warn' : 'busy')} />
                <span className="ab-t"><b>{idleStatus}</b><small>启动成功后自动保存当前配置</small></span>
              </span>
            )}
            <I.chevron s={13} className="ab-check-chev" />
          </button>
          <div id="hunt-checks" className="ab-pop" role="dialog" aria-label="启动检查" hidden={!checks.open}
            onClick={(e) => { if ((e.target as HTMLElement).closest?.('[data-fix]')) checks.close(); }}>
            <div className="ab-pop-h"><b>启动检查</b><span className="dim">{startLabel}</span></div>
            {otherTask && <div className="callout warn">另一个自动任务正在运行。</div>}
            {preflightError && <div className="callout warn" role="alert">{preflightError}<button className="btn sm" onClick={() => setPreflightAttempt((value) => value + 1)}>重试检查</button></div>}
            <div className="checks" data-testid="preflight">
              {orderedChecks.map((p) => (
                <div className="check" key={p.id} data-status={p.status}>
                  <span className="ic">{p.status === 'ok' ? <I.check s={14} className="good-t" /> : p.status === 'warn' || !p.required ? <I.info s={14} className="dim" /> : <I.warn s={14} className="warn-t" />}</span>
                  <span className="t">
                    <span className="ck-l">{p.label}{!p.required && <span className="dim">（可选）</span>}</span>
                    {/* SPEC-15：网关把模板与识别框的像素差写在 why，多项缺失也要逐行给出原因。 */}
                    <small className={p.status === 'missing' ? 'issue' : undefined} title={p.detail ?? (p.status === 'missing' ? p.why : undefined)}>{p.detail ?? (p.status === 'missing' ? p.why : undefined)}</small>
                  </span>
                  {p.status !== 'ok' && (p.fix || p.id === 'transitionConfig') && (
                    <button className={'btn xs ' + (p.required ? 'fix' : 'ghost')} onClick={() => fixItem(p)} data-fix={p.id}
                      aria-label={`${p.required ? '去补齐' : '设置'}：${p.label}`}
                      data-testid={miss.length === 1 && p === miss[0] ? 'blocker-fix' : undefined}>{p.required ? '去补齐' : '设置'}</button>
                  )}
                </div>
              ))}
              {!shownChecks.length && <div className="check"><span className="ic">{checkedConfig !== cfg && !preflightError && profileValid ? <Spinner s={14} /> : <I.info s={14} className="dim" />}</span><span className="t dim">{idleStatus}</span></div>}
            </div>
          </div>
        </div>
        <button className="btn primary lg" disabled={miss.length > 0 || starting || saving || checkedConfig !== cfg || !!preflightError || otherTask || !profileValid} onClick={start} data-testid="start" data-tour="hunt-start" title={miss.length ? `还差：${miss.map((m) => m.label).join('、')}` : undefined}>
          {starting ? <Spinner /> : <I.play s={15} />}
          开始{starter ? '御三家全自动' : ''}
        </button>
      </div>
      {delayOpen && <HuntDelayModal delay={delay} species={cfg.target.species} starter={starter} previewDelay={previewDelay}
        onClose={() => setDelayOpen(false)}
        onSamplesChanged={() => setPreflightAttempt((value) => value + 1)}
        onChange={(next) => setCfg(applyHuntDelayUpdates(cfg, [{ species: cfg.target.species, starter, delay: next }]))} />}
      {corrOpen && <CorrectionModal cfg={cfg} onClose={() => setCorrOpen(false)} onChange={(c) => set({ correction: c.correction, transitionReserve: c.transitionReserve })} />}
    </div>
  );
}

/** 控件统一宽度，右侧取值列对齐。宽度由样式变量 --ctl-w 决定，选择框与数字框共用。 */
const CTL_W = 'var(--ctl-w)';

const STARTER_SCRIPTS = '已绑定内置御三家测种与反查脚本（与脚本库 bdsp-starter-reverse 0.0.5 一致），无需过帧或撞闪脚本。在目标前固定 200 帧启用 Timeline，在目标前 delay 帧按 A → 上 → A 选择。';

const LOOP_TEXT = { once: '单次', count: '指定次数', infinite: '无限循环' } as const;

/** 运行次数：底栏只放一个按钮，点开后选单次、指定次数或无限循环，指定次数在选项里直接输入轮数。 */
export function LoopPicker({ loop, defaultCount = 10, onChange }: { loop: HuntConfig['loop']; defaultCount?: number; onChange: (loop: HuntConfig['loop']) => void }) {
  const [open, setOpen] = useState(false);
  // 切到单次或无限循环后再切回来，沿用上次填的轮数。
  const [count, setCount] = useState(loop.kind === 'count' ? loop.count : defaultCount);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => { if (loop.kind === 'count') setCount(loop.count); }, [loop]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => { if (!box.current?.contains(e.target as Node)) setOpen(false); };
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    document.addEventListener('pointerdown', away);
    document.addEventListener('keydown', key);
    return () => { document.removeEventListener('pointerdown', away); document.removeEventListener('keydown', key); };
  }, [open]);
  // 轮数框随浮层一起挂载，选中「指定次数」时直接把焦点交给它。
  const focusCount = () => document.querySelector<HTMLInputElement>('#hunt-loop-count')?.select();
  return (
    <div className="ab-loop" ref={box}>
      <button type="button" className={'ab-loop-btn' + (open ? ' on' : '')} aria-haspopup="dialog" aria-expanded={open} aria-label={`运行次数：${loop.kind === 'count' ? `${loop.count} 轮` : LOOP_TEXT[loop.kind]}`}
        onClick={() => setOpen(!open)} data-testid="loop-btn">
        <I.repeat s={14} className="ab-loop-ic" />
        <span>{loop.kind === 'count' ? <><b className="num">{loop.count}</b> 轮</> : LOOP_TEXT[loop.kind]}</span>
        <I.chevron s={12} className="ab-check-chev" />
      </button>
      {open && (
        <div className="ab-pop ab-loop-pop" role="dialog" aria-label="运行次数">
          <div role="radiogroup" aria-label="运行次数">
            {(['once', 'count', 'infinite'] as const).map((kind) => (
              <div key={kind} className={'ab-loop-opt' + (loop.kind === kind ? ' on' : '')}>
                <button type="button" role="radio" aria-checked={loop.kind === kind} data-loop={kind}
                  onClick={() => { if (kind === 'count') { onChange({ kind, count }); focusCount(); } else { onChange({ kind }); setOpen(false); } }}>
                  <span className="ab-loop-ck">{loop.kind === kind && <I.check s={13} />}</span>{LOOP_TEXT[kind]}
                </button>
                {kind === 'count' && (
                  <NumInput id="hunt-loop-count" aria-label="运行轮数" width={84} value={count} min={1} max={9999} suffix="轮"
                    onFocus={() => { if (loop.kind !== 'count') onChange({ kind: 'count', count }); }}
                    onChange={(v) => { setCount(v); onChange({ kind: 'count', count: v }); }}
                    onKeyDown={(e) => { if (e.key === 'Enter') setOpen(false); }} />
                )}
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

/** 逃跑续搜的说明：行内图标与详细模式共用。 */
const ESCAPE_HINT = '明确未出闪且还有后续候选时，逃跑并在本轮继续搜索';

/** 搜索这一步的内容：锁定前列出条件组，锁定后换成那只个体和它满足的条件组。 */
function SearchResult({ task, target }: { task: TaskView; target: HuntConfig['target'] }) {
  const { locked, searchSnapshot: found, summary } = task;
  const hit = locked?.matchedGroups ?? [];
  const groups = target.groups.map((g, i) => `第 ${i + 1} 组：${groupParts(g).map((x) => x.text).join(' · ')}`).join('\n');
  const count = found ? `${fmtInt(found.rawCount)} 个匹配，${fmtInt(found.reachableCount)} 个可触发` : summary?.candidateCount ? `${fmtInt(summary.candidateCount)} 个符合条件` : '';
  // SPEC-17：没有可触发目标时，匹配了几个是判断条件太严还是都错过了的依据。
  if (!locked) return <><TargetGroups target={target} />{found && <span className="dim">{count}</span>}</>;
  return (
    <LockedTarget c={locked} note={<>
      {hit.length > 0 && target.groups.length > 1 && <span className="good-t" title={groups}>满足第 {hit.map((i) => i + 1).join('、')} 组条件</span>}
      {task.researched && <span className="tag link">重搜 ×{summary?.researchCount ?? 1}</span>}
      {count && <span className="dim">{count}</span>}
    </>} />
  );
}

/** 条件组清单。 */
function TargetGroups({ target }: { target: HuntConfig['target'] }) {
  return (
    <ol className="run-groups">
      {target.groups.map((g, i) => (
        <li key={i}>
          <span className="tgt-n">第 {i + 1} 组</span>
          <span className="tgt-parts">{groupParts(g).map((p) => <span key={p.k} className={'tgt-p ' + (p.k === 'shiny' && isShinyFilter(g.shiny) ? 'gold' : '')}>{p.k !== 'shiny' && p.k !== 'natures' && <em>{p.label}</em>}{p.text}</span>)}</span>
        </li>
      ))}
    </ol>
  );
}

function CorrectionModal({ cfg, onChange, onClose }: { cfg: HuntConfig; onChange: (c: Pick<HuntConfig, 'correction' | 'transitionReserve'>) => void; onClose: () => void }) {
  const [c, setC] = useState(cfg.correction);
  const [res, setRes] = useState(cfg.transitionReserve);
  // SPEC-03/10：沿用原版整数输入范围。旧档可能保留更大的校正上限或 0 次，失焦不能改写这些值。
  const attemptsRange = (saved: number) => ({ min: Math.min(1, saved), max: Math.max(2_147_483_647, saved) });
  return (
    <Modal title="校正与补救" onClose={onClose} width={480} footer={<><button className="btn ghost" onClick={onClose}>取消</button><button className="btn primary" onClick={() => { onChange({ correction: c, transitionReserve: res }); onClose(); }}>确定</button></>}>
      <div className="col" style={{ gap: 12 }}>
        <div className="field"><label htmlFor="hunt-correction-limit">校正帧数上限</label><NumInput id="hunt-correction-limit" value={c.maxAdv} min={0} max={Math.max(1_000_000, cfg.correction.maxAdv)} step={10000} suffix="帧" onChange={(v) => setC({ ...c, maxAdv: Math.trunc(v) })} /><span className="hint">普通过帧量超过上限时重测 Seed。过场后需补过帧且超限时直接进入下一轮。</span></div>
        <div className="field"><label htmlFor="hunt-correction-attempts">普通校正最多尝试</label><NumInput id="hunt-correction-attempts" value={c.attempts} {...attemptsRange(cfg.correction.attempts)} suffix="次" onChange={(v) => setC({ ...c, attempts: Math.trunc(v) })} /></div>
        <div className="field"><label>连续失败后</label><Seg value={c.onFail} onChange={(v) => setC({ ...c, onFail: v })} options={[{ v: 'reseed', l: '重测 Seed，留在本轮' }, { v: 'nextRound', l: '直接进入下一轮' }]} /></div>
        {c.onFail === 'reseed' && <div className="field"><label htmlFor="hunt-reseed-attempts">重测 Seed 最多</label><NumInput id="hunt-reseed-attempts" value={c.reseedAttempts} {...attemptsRange(cfg.correction.reseedAttempts)} suffix="次" onChange={(v) => setC({ ...c, reseedAttempts: Math.trunc(v) })} /><span className="hint">本轮只补救一次。连续 5 次测种失败仍会停机。</span></div>}
        <div className="field"><label>过场预留帧数</label><NumInput value={res} min={0} step={10000} suffix="帧" onChange={setRes} /><span className="hint">{huntTransitionHint(res)}</span></div>
      </div>
    </Modal>
  );
}

// ════════════════════════════ 运行 ════════════════════════════
export function HuntRun({ cfg, saveDelay }: { cfg: HuntConfig; saveDelay: (update: HuntDelayUpdate) => Promise<HuntConfig> }) {
  useRunPage();
  const task = useStore((s) => s.task)!;
  const [delayOpen, setDelayOpen] = useState(false);
  const [detailOpen, setDetailOpen] = useState(false);
  const starter = task.kind === 'starter';
  const s = task.summary;
  const threshold = s?.frozen.shinyThresholdSec ?? huntShinyThreshold(cfg, starter);
  const steps = starter ? STARTER_FLOW : threshold > 0 ? HUNT_FLOW : HUNT_FLOW.filter((step) => step.key !== 'ocr');
  const target = s?.frozen.target ?? cfg.target;
  const species = s?.frozen.species ?? target.species;
  // SPEC-08/09: 首轮冻结前可能已收到其他窗口的事件，只观察当前物种与任务模式，避免覆盖样本编辑结果。
  const est = useStore(({ delayEstimate: estimate }) => estimate?.species === species && estimate.starter === starter ? estimate : null);
  const profile = huntDelay(cfg, starter, undefined, species);
  // SPEC-09：普通和托管可共用策略，但未必共用估算。首轮采用实际冻结的样本桶读数，
  // 保存回执只覆盖请求之前的旧事件，新事件（包括另一窗口改固定值）一到就取代回执。
  const [receipt, setReceipt] = useState<{ observed: typeof est; round: number; value: number; reason: string }>();
  const current = receipt?.round === task.round && receipt.observed === est ? receipt : undefined;
  const nextEstimate = current?.value ?? est?.nextEstimate ?? s?.frozen.delay ?? profile.nextEstimate;
  const nextReason = current?.reason ?? (est ? '已按最新设置和样本估算，下轮生效' : undefined);
  const delay = { ...profile, nextEstimate };
  const stopped = task.status === 'stopped';
  // 锁定后按那只个体显示配色，锁定前看条件是否只要闪光。
  const shiny = task.locked ? task.locked.shiny !== 'none' : wantsShiny(species, target.groups);
  // 过了触发帧后脚本独占流程、后端不再采样：按距目标的预计时间推算当前 Adv，直到判闪结束。
  const past = !stopped && pastTrigger(task);
  useNow(task.progress ? 100 : 500, !stopped);
  const p = task.progress && past ? { ...task.progress, currentAdv: projectedAdv(task.progress) } : task.progress;
  const loopText = task.loop.kind === 'infinite' ? '无限循环' : task.loop.kind === 'count' ? `共 ${task.loop.count} 轮` : '单次';

  const headline = (() => {
    if (taskStopping(task)) return { what: '正在停止', sub: '等待任务确认' };
    // 御三家对话推进到倒计时之前，后端逐段说明正在做什么
    if (task.phase === 'starterDialog' && !task.progress) return { what: task.phaseLabel, sub: task.attempt ? `OCR 确认点 ${task.attempt}/${task.of}` : '' };
    if (task.phase === 'waitTrigger' || task.phase === 'starterDialog') return { what: starter ? '等待选择时机' : '等待触发帧', sub: starter ? `到点自动按 A → 上 → A${task.attempt ? `，OCR 确认点 ${task.attempt}/${task.of}` : ''}` : `到点运行 ${cfg.scripts.shiny ?? '撞闪脚本'}` };
    if (task.phase === 'capture') return { what: '捕获 Seed', sub: task.capture ? `数满 ${task.capture.total} 次眨眼后算出 Seed` : '' };
    if (task.phase === 'correction') return { what: '校正推进', sub: task.capture ? `数满 ${task.capture.total} 次眨眼后定位当前帧` : task.phaseLabel };
    if (task.phase === 'reseed') return { what: '补救重测 Seed', sub: task.capture ? `数满 ${task.capture.total} 次眨眼后算出 Seed` : '' };
    const script = (slot: 'seed' | 'advance' | 'transition' | 'shiny' | 'reverse') => starter ? '运行内置流程' : cfg.scripts[slot] ? `运行 ${cfg.scripts[slot]}` : '';
    const sub: Partial<Record<typeof task.phase, string>> = {
      seedScript: script('seed'), search: `按 ${target.groups.length} 组条件搜索`, advance: script('advance'), transition: script('transition'), shiny: script('shiny'),
      // SPEC-11/12：普通目标看两段出场文字的间隔，御三家的第二段是战斗按钮，托管与否都一样
      ocr: `${isStarter(species) ? '从放出精灵到出现战斗按钮' : '两段出场文字'}的间隔达到 ${shinyThresholdText(threshold)}判为出闪`, reverse: script('reverse'),
    };
    return { what: task.phaseLabel, sub: sub[task.phase] ?? '' };
  })();

  const onFix = useCallback((a: any) => {
    if (a.kind === 'openThreshold') {
      dismissTask();
      setTimeout(() => toast('判闪阈值位于「时序与判闪」', 'info'), 100);
      return;
    }
    if (a.kind === 'pickScript' || a.kind === 'addTarget' || a.kind === 'enterSeed') dismissTask();
    requestFix(a);
  }, []);

  const blinking = !p && task.capture && isBlinkPhase(task.phase) ? task.capture : undefined;
  // 既没有倒计时也不在数眨眼的阶段，用已用时间和上次用时说明进展
  const paced = !p && !blinking && !taskStopping(task) && !stopped;
  // 判闪可能比到达目标晚很多，倒计时归零后大数字改报已用时间，帧数照常显示
  const overdue = !!p && !stopped && task.phase === 'ocr' && !(targetEtaNow(task.progress) > 0);

  // 停机结果要立刻看到，不能留在详情弹窗后面。
  useEffect(() => { if (stopped) setDetailOpen(false); }, [stopped]);

  const waiting = !stopped && steps.find((step) => step.key === 'wait')!.phases.includes(task.phase);
  const fromCorrection = task.startPoint === 'correction' && task.round <= 1;
  const results = {
    seed: s?.seed0 && <SeedLine s0={s.seed0} s1={s.seed1} />,
    search: <SearchResult task={task} target={target} />,
    advance: task.progress && <span>从 Adv <b className="num">{fmtInt(task.progress.waitStartAdv)}</b> 开始等待</span>,
    // 正在等待时刻度条已经标出这两个数
    wait: task.progress && !waiting && <span>{starter ? '按 A 选择' : '启动脚本'} Adv <b className="num">{fmtInt(task.progress.triggerAdv)}</b>，目标 Adv <b className="num">{fmtInt(task.progress.targetAdv)}</b></span>,
    shiny: <>
      <FrozenCard task={task} nextEstimate={nextEstimate} nextReason={nextReason} onOpenDelay={() => setDelayOpen(true)} />
      {!starter && threshold <= 0 && <span className="dim">自动 OCR 判闪已关闭，出闪要自己看</span>}
    </>,
    // 正在判闪时阈值写在说明里，出闪停机时写在报告的对比里。判定未知等没有证据的停机仍要列出来，供玩家核对。
    ocr: (stopped ? !(task.report?.phase === 'ocr' && task.report.evidence.length) : task.phase !== 'ocr') && <span className="dim" title={starter ? '眼睛 ROI、匹配阈值与判闪阈值可在停止后修改' : undefined}>阈值 {shinyThresholdText(threshold)}</span>,
    reverse: s?.actualDelay !== undefined && <span>实测 delay <b className="num">{s.actualDelay}</b></span>,
  };

  const skipBefore = fromCorrection ? 1 : 0, pending = fromCorrection && !task.locked && !task.searchSnapshot ? ['search'] : [];
  const tone = task.report ? reportTone(task.report) : '';
  const detail = <button className="btn link sm" onClick={() => setDetailOpen(true)} data-testid="run-detail">本轮详情</button>;
  // 停在这一阶段时后端记下的提醒（重试、保活失败等）要在主画面上看得到，普通经过在详情和日志里。
  const alert = task.timeline.filter((n) => n.phase === task.phase && (n.kind === 'warn' || n.kind === 'error')).at(-1);
  const now = (() => {
    const lines = <>{alert && <p className={alert.kind}>{alert.text}</p>}</>;
    if (taskStopping(task)) return <BeadCount value="" title={headline.what}><p>{headline.sub}</p>{p && <p>当前 Adv <b className="num" data-testid="cur-adv">{fmtInt(p.currentAdv)}</b></p>}</BeadCount>;
    if (blinking) return (
      <BeadCount value={String(blinking.done)} unit={`/ ${blinking.total}`} roll title={headline.what}>
        <p>{task.phase === 'capture' ? '每眨一次亮一颗，全亮就能算出 Seed' : headline.sub}</p>{lines}
      </BeadCount>
    );
    if (p && !overdue) return (
      <BeadCount value={fmtInt(Math.max(0, (past ? p.targetAdv : p.triggerAdv) - p.currentAdv))} roll={!past} title={past ? '帧后到达目标' : starter ? '帧后选择精灵' : '帧后启动撞闪'}>
        {/* SPEC-03/14：倒计时和帧数各自取数，不能互相换算；过了触发帧后观测不到眨眼，只能写成预计。 */}
        <p title={past ? '脚本运行期间无法观测眨眼，按时间线预计' : undefined}>
          预计 <b className="num" data-testid="countdown">{fmtDuration(past ? targetEtaNow(task.progress) : etaNow(task.progress))}</b>，当前 Adv <b className="num" data-testid="cur-adv">{fmtInt(p.currentAdv)}</b>
        </p>
        {starter && <p>{headline.sub}</p>}
        {past && !starter && threshold <= 0 && <p className="warn">自动 OCR 判闪已关闭，出闪要自己看</p>}
        {lines}
      </BeadCount>
    );
    const last = lastPhaseTime(task);
    return (
      <BeadCount value={typeof task.phaseSince === 'number' ? fmtClockSpan(Date.now() - task.phaseSince) : ''} unit={typeof task.phaseSince === 'number' && Date.now() - task.phaseSince < 60_000 ? '秒' : ''} title={headline.what}>
        <p>{headline.sub}</p>
        {/* 后端没给到达时间时只报帧数，不能说成已经到了。 */}
        {p && overdue && <p title={past ? '脚本运行期间无法观测眨眼，按时间线预计' : undefined}>{past && '预计已到目标，'}当前 Adv <b className="num" data-testid="cur-adv">{fmtInt(p.currentAdv)}</b></p>}
        {last !== undefined && <p>上次用了 {fmtElapsed(last)}</p>}
        {lines}
      </BeadCount>
    );
  })();

  return (
    <div className="live-page" data-testid="hunt-run">
      <TargetTint id={species} shiny={shiny} />
      <RunBeads task={task} species={species} bad={tone === 'bad'} need={threshold} steps={steps} skipBefore={skipBefore} pending={pending} facts={results.search} now={now}
        head={(
          <RunHead task={task} title={spName(species)}
            meta={<>
              <span>{starter ? '御三家全自动，' : ''}{task.round > 0 ? `第 ${task.round} 轮` : stopped ? '未开始' : '准备中'}</span>
              {!stopped && <Elapsed since={task.startedAt} />}
              <span>{loopText}</span>
              <span title={target.groups.map((g, i) => `第 ${i + 1} 组：${groupParts(g).map((x) => x.text).join(' · ')}`).join('\n')} data-testid="run-target">{target.groups.length} 组条件</span>
              {stopped && detail}
            </>} />
        )}
        notice={!stopped && <StoppingNote task={task} />}
        delay={<><FrozenCard task={task} nextEstimate={nextEstimate} nextReason={nextReason} onOpenDelay={() => setDelayOpen(true)} />{detail}</>}
        report={task.report && <StopReportCard report={task.report} species={species} onBackToConfig={dismissTask} onFix={onFix} />} />
      {/* 主画面只放一眼要看的，每一步的完整结果、帧数刻度和经过都在这里。 */}
      {detailOpen && (
        <Modal title={task.round > 0 ? `第 ${task.round} 轮详情` : '本轮详情'} className="run-detail" width={720} onClose={() => setDetailOpen(false)}>
          <RunFlow steps={steps} phase={stopped ? task.report?.phase ?? 'idle' : task.phase} stopped={stopped} tone={tone} progress={phaseProgress(task)} notes={task.timeline}
            // 只有首轮按所选起点走，之后每轮都从测种脚本开始。从校正开始时先定位当前帧，再搜索。
            skipBefore={skipBefore} pending={pending} results={results} times={task.phaseTimes}
            active={(
              <ActiveStep title={headline.what} sub={headline.sub} trail={<PhaseTrail task={task} steps={steps} />}>
                {p && s && <AdvAxis p={p} delay={s.frozen.delay} waitFrames={s.frozen.scriptWaitFrames} triggerLabel={starter ? '按 A 选择' : '启动撞闪脚本'} />}
                {blinking && <BlinkTrack done={blinking.done} total={blinking.total} />}
                {paced && <PhasePace task={task} />}
              </ActiveStep>
            )} />
          <RecentRounds task={task} steps={steps} />
        </Modal>
      )}
      {delayOpen && <HuntDelayModal delay={delay} species={species} starter={starter} frozenDelay={s?.frozen.delay}
        sampleRevision={s?.endedAt ?? task.round} saveImmediately onClose={() => setDelayOpen(false)}
        onSamplesChanged={(next) => {
          if (next) setReceipt({ observed: est, round: task.round, value: next.nextEstimate, reason: '按更新后的样本估算，下轮生效' });
        }}
        onChange={async (next) => {
          const saved = await saveDelay({ species, starter, delay: next });
          const confirmed = huntDelay(saved, starter, undefined, species);
          setReceipt({ observed: est, round: task.round, value: confirmed.nextEstimate, reason: '已保存策略，下轮生效' });
          toast('已保存 delay 设置', 'good');
        }} />}
    </div>
  );
}

export { phaseName, normSeed, getState };
