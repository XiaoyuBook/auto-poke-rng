import { errorText } from '../lib/frames';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { HuntConfig, HuntDelayUpdate, HuntScriptSlot, PreflightItem, StartPoint, TrainerSave } from '../contract/types';
import { applyHuntDelayUpdates, DEFAULT_HUNT_PROFILE, huntDelay, huntDelayUpdates, huntShinyThreshold, MAX_HUNT_REVERSE_WINDOW, MAX_HUNT_SEARCH_RANGE, normalizeHuntConfig, shinyThresholdText, validHuntProfile } from '../lib/hunt';
import { activeSave, profileOf, sameProfile } from '../lib/saves';
import { useSaves } from '../ui/Saves';
import { HuntDelayModal } from './HuntDelayModal';
import { HuntStage } from './HuntStage';
import { badSeedDrafts, badTimeText, draftsOf, dropSeedDrafts, saveSeedDrafts } from '../lib/seed-drafts';
import { api, clearEyeSeed, clearFix, setEyeSeed, dismissTask, etaNow, isBlinkPhase, missingRequired, pastTrigger, preflightItems, projectedAdv, targetEtaNow, taskStopping, refreshSaves, requestFix, setState, shallow, toast, useStore, getState, type TaskView } from '../store';
import { I, Spinner } from '../ui/icons';
import { Modal, NumInput, Seed, Seg, TargetTint, rowKey, useHoverPin, useNow } from '../ui/common';
import { useRunPage } from '../ui/handoff';
import { ActiveStep, HUNT_FLOW, PhasePace, PhaseTrail, RecentRounds, RunFlow, RunHead, STARTER_FLOW, lastPhaseTime } from '../ui/RunFlow';
import { BeadCount, RunBeads } from '../ui/RunBeads';
import { finishedRounds } from '../ui/bead-model';
import { isStarter, spName } from '../data/game';
import { natureOptions } from '../ui/SearchSelect';
import { useSeedConfigs } from '../ui/SeedConfigEditor';
import { groupParts, isShinyFilter, wantsShiny } from '../lib/target';
import { fmtClockSpan, fmtDuration, fmtElapsed, fmtInt, normSeed } from '../lib/format';
import {
  AdvAxis, BlinkTrack, Elapsed, FrozenCard, LockedTarget, SeedLine, StopReportCard, StoppingNote, phaseName, phaseProgress, reportTone,
} from '../ui/run';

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

/** 运行中第一次保存配置时，记下这次运行开始时用的那份：脚本、逃跑续搜等在启动时冻结，不随保存改变。 */
let startedConfig: { runId: string; cfg: HuntConfig } | undefined;
const configOfRun = (runId: string | undefined, saved: HuntConfig) => (runId !== undefined && startedConfig?.runId === runId ? startedConfig.cfg : saved);

const FIELD_TEXT: Partial<Record<keyof HuntConfig, string>> = {
  target: '目标条件', shinyThresholdSec: '判闪阈值', starterShinyThresholdSec: '判闪阈值', delay: 'delay', delaysBySpecies: 'delay', starterDelaysBySpecies: 'delay',
  scripts: '脚本', seedConfigId: '测种配置', transitionConfigId: '过场的测种配置', range: '搜索与校正', maxWait: '搜索与校正', reverseWindow: '搜索与校正', correction: '搜索与校正', transitionReserve: '搜索与校正',
  start: '起点', existingSeed: '已有 Seed', loop: '循环次数', starterAuto: '御三家托管', autoRecordOnShiny: '出闪录像', wakeBeforeCapture: '唤醒画面', syncMode: '队首同步', syncNature: '同步性格', escapeContinue: '逃跑续搜', profile: '玩家档案',
};
/** 运行中改了哪些设置，各自什么时候生效。每轮只重读同一只精灵的筛选、判闪阈值和 delay，其余在开始时冻结。 */
export function runChanges(before: HuntConfig, after: HuntConfig, species: number, starter: boolean) {
  const next = new Set<string>(), restart = new Set<string>(), same = after.target.species === species;
  const live = (key: keyof HuntConfig) => key === 'target' ? same : key === 'delay' ? same && !starter : key === 'delaysBySpecies' ? same && !starter : key === 'starterDelaysBySpecies' ? same && starter : key === (starter ? 'starterShinyThresholdSec' : 'shinyThresholdSec');
  for (const key of Object.keys(FIELD_TEXT) as (keyof HuntConfig)[]) {
    if (JSON.stringify(before[key]) === JSON.stringify(after[key])) continue;
    (live(key) ? next : restart).add(key === 'target' && !same ? '目标精灵' : FIELD_TEXT[key]!);
  }
  return { next: [...next], restart: [...restart] };
}

export function HuntPage() {
  // 运行中可以随时去看配置。从别的页面进来时先看运行页。
  const [view, setView] = useState<'run' | 'config'>('run');
  const seq = useStore((s) => s.nav.seq);
  const runId = useStore((s) => s.task?.runId);
  useEffect(() => { setView('run'); }, [seq, runId]);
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
  if (showRun && view === 'run') return <HuntRun key={task.runId} cfg={savedConfig} scripts={configOfRun(task.runId, savedConfig).scripts} saveDelay={saveDelay} onConfig={() => setView('config')} />;
  const cfg = viewCfg ?? viewSaved;
  return <HuntConfigView cfg={cfg} savedConfig={viewSaved} setCfg={setCfg} dirty={JSON.stringify(cfg) !== JSON.stringify(viewSaved)} applySaved={applySaved} run={showRun ? task : undefined} onRun={() => setView('run')} />;
}

/** 用当前存档替换配置里的档案副本；已一致时返回原对象，避免触发重复预检。 */
function withProfile(config: HuntConfig, save: TrainerSave | undefined): HuntConfig {
  return !save || sameProfile(config.profile, save) ? config : { ...config, profile: profileOf(save) };
}

// ════════════════════════════ 配置 ════════════════════════════
/** 编辑定点草稿。保存或启动成功后将提交版本与网关确认的配置交给 applySaved，失败保留草稿。 */
export function HuntConfigView({ cfg, savedConfig, setCfg, dirty, applySaved, run, onRun }: { run?: TaskView; onRun?: () => void; cfg: HuntConfig; savedConfig: HuntConfig; setCfg: (c: HuntConfig) => void; dirty: boolean; applySaved: (submitted: HuntConfig, saved: HuntConfig) => void }) {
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
  const checks = useHoverPin();
  const framing = useStore((s) => !!s.framing);

  const canStarter = isStarter(cfg.target.species);
  const starter = cfg.starterAuto && canStarter;
  const eyeId = starter ? 'config_starter.json' : cfg.seedConfigId;
  const seedDrafts = draftsOf('hunt', useStore((s) => s.seedDrafts)), seedDirty = Object.keys(seedDrafts).length > 0;
  // 本次运行要用的测种配置。换下来的那份改过也不影响开始。SPEC-02：没选过场脚本或预留是 0 时不过场，过场那份同样不管。
  const usedSeeds = [eyeId, ...(!starter && cfg.scripts.transition && cfg.transitionReserve > 0 && cfg.transitionConfigId ? [cfg.transitionConfigId] : [])];
  const badTime = badSeedDrafts(seedDrafts).find((id) => usedSeeds.includes(id)), seedError = badTime ? badTimeText(badTime) : '';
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
    if (a.kind === 'addTarget' || a.kind === 'enterSeed' || a.kind === 'openThreshold') setFocusSlot({ slot: a.kind, seq: fix.seq });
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
      // SPEC-15：运行读取的是磁盘上的测种配置，页面上改过的参数要先写回去。它和任务配置是两份文件，
      // 启动被拒绝时参数已经存好，和在弹窗里点保存一样；任务配置仍按 SPEC-9C 留作草稿。
      if (seedDirty) await saveSeedDrafts('hunt', usedSeeds);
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
  const active = run && run.status !== 'stopped' ? run : undefined;
  // SPEC-19：逃跑续搜要靠判闪结论，后端每轮开始时重新检查。运行中存进 0 会让下一轮直接停机，保存前就拦住。
  const runError = active && dirty && active.kind !== 'starter' && cfg.shinyThresholdSec === 0 && configOfRun(active.runId, savedConfig).escapeContinue
    ? '这次开着逃跑续搜，判闪阈值不能是 0' : '';
  const changes = active && dirty ? runChanges(savedConfig, cfg, active.summary?.frozen.species ?? savedConfig.target.species, active.kind === 'starter') : undefined;
  const save = async () => {
    if (!profileValid || runError || seedError) return;
    setSaving(true);
    try {
      const left = seedDirty ? await saveSeedDrafts('hunt') : [];
      if (left.length) toast(`${badTimeText(left[0])}，这份还没保存`, 'warn', 6000);
      if (!dirty) return void (left.length < Object.keys(seedDrafts).length && toast(active ? '已保存。测种参数重新开始后生效' : '已保存测种参数', 'good'));
      const saved = await api().request('hunt.saveConfig', { config: cfg, delayUpdates });
      if (active && startedConfig?.runId !== active.runId) startedConfig = { runId: active.runId, cfg: savedConfig };
      applySaved(cfg, saved);
      toast(!changes ? '已保存任务配置' : '已保存。' + [changes.next.length && `${changes.next.join('、')}下一轮生效`, changes.restart.length && `${changes.restart.join('、')}重新开始后生效`].filter(Boolean).join('，'), 'good', changes ? 5000 : undefined);
    } catch (error) {
      toast(errorText(error), 'error');
    } finally {
      setSaving(false);
    }
  };

  const bad = (...ids: string[]) => ids.some((id) => byId(id)?.required && byId(id)?.status === 'missing');
  const shownChecks = preflight.filter((p) => p.required || p.status !== 'ok');
  const readyCount = preflight.filter((p) => p.required && p.status === 'ok').length;
  const idleStatus = otherTask ? '另一个自动任务正在运行'
    : preflightError ? '启动检查失败'
      : seedError ? '时间延迟没填好'
      : !profileValid ? '玩家档案有误'
        : checkedConfig !== cfg ? '正在检查启动条件…' : '启动条件已就绪';

  // 托管不支持从校正开始。万一配置里留着这个起点，仍把它列出来让玩家看到并改掉，预检会说明原因。
  const startOptions = ([
    ['script', '测种脚本', '从测种脚本开始：游戏停在任意可运行测种脚本的位置。程序先运行测种脚本再捕获。'],
    ['capture', '直接捕获', starter ? '直接捕获 Seed：停在「怎么回事？刚才那两人……」的放大对话，眼睛可见。' : '直接捕获 Seed：角色已站在测种位置，眼睛清晰可见。'],
    ['correction', '从校正开始', '已有 Seed，从校正开始：你已知道 Seed 并推进过一段。程序先校正当前位置再搜索。'],
  ] as Array<[StartPoint, string, string]>).filter(([k]) => !(starter && k === 'correction' && cfg.start !== 'correction'));
  const rank = (p: PreflightItem) => (p.required && p.status === 'missing' ? 0 : p.status !== 'ok' ? 1 : 2);
  const orderedChecks = [...shownChecks].sort((a, b) => rank(a) - rank(b));
  const startLabel = startOptions.find(([k]) => k === cfg.start)?.[1] ?? '';

  const recordRow = <>
    <div className="lrow">
      {rowKey(<label htmlFor="hunt-auto-record-on-shiny">出闪自动录像</label>, '出闪后长按截图键 5 秒，保存过去 30 秒的录像。')}
      <input id="hunt-auto-record-on-shiny" className="switch" type="checkbox" checked={cfg.autoRecordOnShiny} onChange={(e) => set({ autoRecordOnShiny: e.target.checked })} />
    </div>
  </>;
  const searchRows = <>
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
  </>;
  const wakeRow = <>
    <div className="lrow">
      {rowKey(<label htmlFor="hunt-wake-before-capture">采集前唤醒画面</label>, '自动测种和校正前先按一次 L，等 1 秒画面变亮后再识别眼睛，避免暗屏被误判成闭眼。')}
      <input id="hunt-wake-before-capture" className="switch" type="checkbox" checked={cfg.wakeBeforeCapture !== false} onChange={(e) => set({ wakeBeforeCapture: e.target.checked })} />
    </div>
  </>;
  const editScope = useStore((s) => s.seedEdit?.scope);
  useEffect(() => {
    setEyeSeed('hunt.seed', eyeId);
    return () => clearEyeSeed('hunt.seed');
  }, [eyeId]);
  const syncText = !syncEnabled ? '' : syncMode === 'sync' ? `队首${cfg.syncNature ? `${natureOptions().find((o) => o.value === cfg.syncNature)?.label ?? cfg.syncNature}同步` : '同步（还没选性格）'}` : '队首普通精灵，双表';
  const setDelay = (base: number) => setCfg(applyHuntDelayUpdates(cfg, [{ species: cfg.target.species, starter, delay: { ...delay, strategy: 'fixed', base, nextEstimate: base } }]));
  const optsEl = <div className="ab-opts">
          {/* SPEC-08/9C：御三家托管不能从校正开始。选项只写怎么进入，完整说明在悬停时显示。 */}
          <Seg label="起点" value={cfg.start} onChange={(k) => set({ start: k })}
            options={startOptions.map(([v, l, tip]) => ({ v, l, tip, attrs: { 'data-start': v } }))} />
          <LoopPicker loop={cfg.loop} onChange={(loop) => set({ loop })} />
        </div>;
  const statusEl = <>{run ? (
          <span className="ab-status" data-testid="run-status">
            <span className={'dot ' + (active ? 'sig live' : run.report && reportTone(run.report) === 'bad' ? 'bad' : 'warn')} />
            <span className="ab-t"><b>{active ? `正在运行${active.round > 0 ? ` · 第 ${active.round} 轮` : ''}` : run.report?.title ?? '已停机'}</b><small>{active ? taskStopping(active) ? '正在停止' : active.phaseLabel : '看过结果后就能重新开始'}</small></span>
          </span>
        ) : <div className={'ab-check' + (checks.open ? ' open' : '')} onPointerEnter={checks.show} onPointerLeave={checks.hide}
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
                <span className={'dot ' + (idleStatus === '启动条件已就绪' ? 'ok' : otherTask || preflightError || seedError || !profileValid ? 'warn' : 'busy')} />
                <span className="ab-t"><b>{idleStatus}</b><small>{seedError && !otherTask && !preflightError ? seedError : '启动成功后自动保存当前配置'}</small></span>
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
        </div>}</>;
  const startEl = <>{run ? <button className="btn primary lg" onClick={onRun} data-testid="to-run">{active ? '回到运行页' : '查看结果'}<I.chevron s={14} /></button> : <button className="btn primary lg" disabled={miss.length > 0 || !!seedError || starting || saving || checkedConfig !== cfg || !!preflightError || otherTask || !profileValid} onClick={start} data-testid="start" data-tour="hunt-start" title={miss.length ? `还差：${miss.map((m) => m.label).join('、')}` : undefined}>
          {starting ? <Spinner /> : <I.play s={15} />}
          开始{starter ? '御三家全自动' : ''}
        </button>}</>;
  const modals = <>{delayOpen && <HuntDelayModal delay={delay} species={cfg.target.species} starter={starter} previewDelay={previewDelay}
        onClose={() => setDelayOpen(false)}
        onSamplesChanged={() => setPreflightAttempt((value) => value + 1)}
        onChange={(next) => setCfg(applyHuntDelayUpdates(cfg, [{ species: cfg.target.species, starter, delay: next }]))} />}
      {corrOpen && <CorrectionModal cfg={cfg} onClose={() => setCorrOpen(false)} onChange={set} />}</>;
  const later = seedDirty || !!changes?.restart.length, zeroNeed = threshold === 0 && (starter || cfg.escapeContinue);
  const saveNote = runError || seedError ? runError || seedError : !active || !(dirty || seedDirty) ? '' : !later ? '保存后下一轮生效' : !changes?.next.length ? '保存后重新开始才生效' : '保存后部分下一轮生效';
  return <HuntStage cfg={cfg} set={set} setScript={setScript} starter={starter} canStarter={canStarter} syncText={syncText} threshold={threshold} delay={delay} setDelay={setDelay} restore={setCfg}
    openDelay={() => setDelayOpen(true)} byId={byId} badTime={badTime} eyeId={eyeId} seedCfgs={seedCfgs} focus={focusSlot} editScope={editScope}
    // 后端把阈值、范围和次数合成一项「运行参数」。SPEC-12/19：阈值 0 只在托管或开着逃跑续搜时不行，标在「时机」上，其余归「其他」。
    bad={{ target: bad('target', 'syncMode'), eye: bad('seedConfig') || badTime === eyeId, scripts: bad('seed', 'advance', 'shiny', 'reverse', 'starterScripts', 'transition', 'transitionConfig', 'escape') || (!!badTime && badTime !== eyeId),
      timing: bad('delay') || zeroNeed, more: bad('parameters') && !zeroNeed, seed: bad('existingSeed') }} zeroNeed={zeroNeed}
    rows={{ record: recordRow, wake: wakeRow, search: searchRows }} starterNote={STARTER_SCRIPTS} escapeHint={ESCAPE_HINT}
    optsEl={optsEl} statusEl={statusEl} startEl={startEl} modals={modals} saveNote={saveNote}
    // SPEC-9C：放弃只还原最新已保存的任务配置和测种参数，独立保存的 OCR 区域和样本不受影响。
    save={dirty || seedDirty ? { run: save, drop: () => { setCfg(savedConfig); dropSeedDrafts(...Object.keys(seedDrafts)); }, busy: saving || starting, off: !profileValid || !!seedError || !!runError } : undefined} />;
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

function CorrectionModal({ cfg, onChange, onClose }: { cfg: HuntConfig; onChange: (c: Pick<HuntConfig, 'correction'>) => void; onClose: () => void }) {
  const [c, setC] = useState(cfg.correction);
  // SPEC-03/10：沿用原版整数输入范围。旧档可能保留更大的校正上限或 0 次，失焦不能改写这些值。
  const attemptsRange = (saved: number) => ({ min: Math.min(1, saved), max: Math.max(2_147_483_647, saved) });
  return (
    <Modal title="校正与补救" onClose={onClose} width={480} footer={<><button className="btn ghost" onClick={onClose}>取消</button><button className="btn primary" onClick={() => { onChange({ correction: c }); onClose(); }}>确定</button></>}>
      <div className="col" style={{ gap: 12 }}>
        <div className="field"><label htmlFor="hunt-correction-limit">校正帧数上限</label><NumInput id="hunt-correction-limit" value={c.maxAdv} min={0} max={Math.max(1_000_000, cfg.correction.maxAdv)} step={10000} suffix="帧" onChange={(v) => setC({ ...c, maxAdv: Math.trunc(v) })} /><span className="hint">普通过帧量超过上限时重测 Seed。过场后需补过帧且超限时直接进入下一轮。</span></div>
        <div className="field"><label htmlFor="hunt-correction-attempts">普通校正最多尝试</label><NumInput id="hunt-correction-attempts" value={c.attempts} {...attemptsRange(cfg.correction.attempts)} suffix="次" onChange={(v) => setC({ ...c, attempts: Math.trunc(v) })} /></div>
        <div className="field"><label>连续失败后</label><Seg value={c.onFail} onChange={(v) => setC({ ...c, onFail: v })} options={[{ v: 'reseed', l: '重测 Seed，留在本轮' }, { v: 'nextRound', l: '直接进入下一轮' }]} /></div>
        {c.onFail === 'reseed' && <div className="field"><label htmlFor="hunt-reseed-attempts">重测 Seed 最多</label><NumInput id="hunt-reseed-attempts" value={c.reseedAttempts} {...attemptsRange(cfg.correction.reseedAttempts)} suffix="次" onChange={(v) => setC({ ...c, reseedAttempts: Math.trunc(v) })} /><span className="hint">本轮只补救一次。连续 5 次测种失败仍会停机。</span></div>}
      </div>
    </Modal>
  );
}

// ════════════════════════════ 运行 ════════════════════════════
/** 停机后的本次小结：跑了多久、跑完几轮、这一轮用的 delay 和目标，都是玩家回来时先要核对的数。 */
function EndStats({ task }: { task: TaskView }) {
  const s = task.summary, past = finishedRounds(task);
  // 停机时刻以轮次记录为准；一轮都没开始就停下时记录为空，按看到停机的时刻算。
  const [seenAt] = useState(() => Date.now());
  const ms = Math.max(0, (s?.endedAt ?? seenAt) - task.startedAt), h = Math.floor(ms / 3_600_000);
  // 停机的这一轮判出结果才算跑完，手动停止和出错的不算。
  const ran = [...past, ...(s && ['notShiny', 'shiny', 'reverseGuard'].includes(s.outcome) ? [s] : [])];
  const missed = ran.filter((r) => r.outcome === 'notShiny').length;
  const took = h ? [`${h}:${String(Math.floor(ms / 60_000) % 60).padStart(2, '0')}`, '小时'] : [fmtClockSpan(ms), ms < 60_000 ? '秒' : '分'];
  const items: [string, string, string][] = [
    ['一共运行', took[0], took[1]],
    [!ran.length ? '第 1 轮没跑完' : missed === ran.length ? '跑完，都没出闪' : '跑完', String(ran.length), '轮'],
    [s?.actualDelay !== undefined ? `这一轮的 delay，实测 ${s.actualDelay}` : '这一轮的 delay', s ? fmtInt(s.frozen.delay) : '—', s ? '帧' : ''],
    [s?.lockedAdv !== undefined ? '目标 Adv' : '还没搜到目标', s?.lockedAdv !== undefined ? fmtInt(s.lockedAdv) : '—', ''],
  ];
  return (
    <>
      <dl className="bd-stats" data-testid="end-stats">{items.map(([l, v, u]) => <div key={l}><dt>{l}</dt><dd className="num">{v}<small>{u}</small></dd></div>)}</dl>
      {s?.seed0 && <p className="bd-seeds"><span>这一轮的 Seed</span><Seed v={s.seed0} label="Seed0" /><Seed v={s.seed1} label="Seed1" /></p>}
    </>
  );
}

/** `scripts` 是这次运行开始时冻结的脚本，不传时和已保存的相同；`onConfig` 是运行中去看配置。 */
export function HuntRun({ cfg, scripts = cfg.scripts, saveDelay, onConfig }: { cfg: HuntConfig; scripts?: HuntConfig['scripts']; onConfig?: () => void; saveDelay: (update: HuntDelayUpdate) => Promise<HuntConfig> }) {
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
  // 过了触发帧后脚本独占流程、后端不再采样：按距目标的预计时间推算当前 Adv，直到判闪结束。
  const past = !stopped && pastTrigger(task);
  useNow(task.progress ? 100 : 500, !stopped);
  const p = task.progress && past ? { ...task.progress, currentAdv: projectedAdv(task.progress) } : task.progress;
  const loopText = task.loop.kind === 'infinite' ? '无限循环' : task.loop.kind === 'count' ? `共 ${task.loop.count} 轮` : '单次';

  const headline = (() => {
    if (taskStopping(task)) return { what: '正在停止', sub: '等待任务确认' };
    // 御三家对话推进到倒计时之前，后端逐段说明正在做什么
    if (task.phase === 'starterDialog' && !task.progress) return { what: task.phaseLabel, sub: task.attempt ? `OCR 确认点 ${task.attempt}/${task.of}` : '' };
    if (task.phase === 'waitTrigger' || task.phase === 'starterDialog') return { what: starter ? '等待选择时机' : '等待触发帧', sub: starter ? `到点自动按 A → 上 → A${task.attempt ? `，OCR 确认点 ${task.attempt}/${task.of}` : ''}` : `到点运行 ${scripts.shiny ?? '撞闪脚本'}` };
    if (task.phase === 'capture') return { what: '捕获 Seed', sub: task.capture ? `数满 ${task.capture.total} 次眨眼后算出 Seed` : '' };
    if (task.phase === 'correction') return { what: '校正推进', sub: task.capture ? `数满 ${task.capture.total} 次眨眼后定位当前帧` : task.phaseLabel };
    if (task.phase === 'reseed') return { what: '补救重测 Seed', sub: task.capture ? `数满 ${task.capture.total} 次眨眼后算出 Seed` : '' };
    const script = (slot: 'seed' | 'advance' | 'transition' | 'shiny' | 'reverse') => starter ? '运行内置流程' : scripts[slot] ? `运行 ${scripts[slot]}` : '';
    const sub: Partial<Record<typeof task.phase, string>> = {
      seedScript: script('seed'), search: `按 ${target.groups.length} 组条件搜索`, advance: script('advance'), transition: script('transition'), shiny: script('shiny'),
      // SPEC-11/12：普通目标看两段出场文字的间隔，御三家的第二段是战斗按钮，托管与否都一样
      ocr: `${isStarter(species) ? '从放出精灵到出现战斗按钮' : '两段出场文字'}的间隔达到 ${shinyThresholdText(threshold)}判为出闪`, reverse: script('reverse'),
    };
    return { what: task.phaseLabel, sub: sub[task.phase] ?? '' };
  })();

  const onFix = useCallback((a: any) => {
    if (['pickScript', 'addTarget', 'enterSeed', 'openThreshold'].includes(a.kind)) dismissTask();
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
  const toConfig = !stopped && onConfig && <button className="btn link sm" onClick={onConfig} data-testid="to-config">查看配置</button>;
  // 停在这一阶段时后端记下的提醒（重试、保活失败等）要在主画面上看得到，普通经过在详情和日志里。
  const alert = task.timeline.filter((n) => n.phase === task.phase && (n.kind === 'warn' || n.kind === 'error')).at(-1);
  const now = (() => {
    const lines = <>{alert && <p className={alert.kind}>{alert.text}</p>}</>;
    if (taskStopping(task)) return <BeadCount value="" title={headline.what}><p>{headline.sub}</p>{p && <p>当前 Adv <b className="num" data-testid="cur-adv">{fmtInt(p.currentAdv)}</b></p>}</BeadCount>;
    if (blinking) return (
      <BeadCount value={String(blinking.done)} unit={`/ ${blinking.total}`} roll title={headline.what}>
        <p>{task.phase === 'capture' ? (blinking.done < blinking.total - 1 ? '每测到一次，就有一批归位' : '差最后一批，用来核对') : headline.sub}</p>{lines}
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
      <TargetTint own id={species} shiny={wantsShiny(species, target.groups)} />
      <RunBeads task={task} species={species} shiny={wantsShiny(species, target.groups)} bad={tone === 'bad'} need={threshold} steps={steps} skipBefore={skipBefore} pending={pending} facts={results.search} now={now}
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
        delay={<><FrozenCard task={task} nextEstimate={nextEstimate} nextReason={nextReason} onOpenDelay={() => setDelayOpen(true)} />{detail}{toConfig}</>}
        ended={stopped && <EndStats task={task} />}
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
