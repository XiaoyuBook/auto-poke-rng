import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { ArrowRightLeft, Check, CircleAlert, FileClock, Info, ListChecks, Pencil, Play, Plus, RefreshCw, SlidersHorizontal, Square, Trash2, TriangleAlert } from 'lucide-react';
import { automationBusy, defaultStaticDelay, useAutomation, type AutomationParameters, type DelayConfig, type Readiness, type StaticAutomationConfig, type StaticFeatureKey, type TargetFilter } from '../automation';
import type { BlinkConfig } from '../blink';
import type { BdspProfile } from '../bdspProfile';
import type { DevicesState } from '../devices';
import type { ScriptFile } from '../scriptLibrary';
import { CATEGORY_OPTIONS, NATURES_ZH, STATIC_TARGETS, getCategoryLabel, getStaticTargets } from '../staticData';
import { FEATURE_COPY, STARTER_MAX_DELAY, deriveFeature, deriveStaticReadiness, featureStatusText, featureTone, isStarterTarget, outcomeSteps, outcomeText, requiredScripts, usesStarterAutomation, willRun, type ReadinessItem } from '../staticFeatures';
import { LeadSelector } from './LeadSelector';
import { CandidateTable } from './AutomationCandidateTable';
import { Dialog } from './Dialog';
import { DelayConfigDialog, delayPreviewReason, delayStrategyLabels, useDelayPreview } from './DelayConfigDialog';
import { StaticFlowStatusCard } from './StaticFlowStatusCard';
import { TargetSummaryCard } from './TargetSummaryCard';

const scriptLabels: Record<string, string> = { seed: '测种脚本', advance: '过帧脚本', hit: '撞帧脚本', exit: '过场脚本', reverse: '反查脚本', escape: '逃跑脚本' };
const statusLabels: Record<string, string> = { idle: '待命', starting: '启动中', running: '运行中', stopping: '停止中', completed: '已完成', failed: '失败', stopped: '已停止' };
const startLabels: Record<string, string> = { script: '从测种脚本开始', capture: '从捕获 Seed 开始', reidentify: '从当前 Seed 校正开始' };
const loopLabels: Record<string, string> = { single: '单次', count: '循环 N 次', infinite: '无限循环' };
const statNames = ['HP', '攻击', '防御', '特攻', '特防', '速度'];
const targetSprites = import.meta.glob<string>('../assets/bdsp-targets/*.png', { eager: true, query: '?url', import: 'default' });
// This workspace runs BDSP flows; keep legacy BDSP folders available too.
const bdspRelativeScriptPath = (path: string) => path.match(/^(?:珍钻复刻|BDSP)\/(.+)$/i)?.[1] ?? null;
const featureKeys: StaticFeatureKey[] = ['sync', 'exit', 'escape', 'reverse'];
type Tab = 'prepare' | 'run' | 'candidates';
const tabs: { id: Tab; label: string }[] = [{ id: 'prepare', label: '准备' }, { id: 'run', label: '运行' }, { id: 'candidates', label: '候选' }];

type Props = {
  profile: BdspProfile; blinkConfig: BlinkConfig; blinkConfigs: BlinkConfig[]; openLogs: () => void; onSwitchKind: () => void;
  devices?: DevicesState; onOpenBlink?: () => void; onOpenScripts?: () => void; onViewChange?: (view: 'prepare' | 'run' | 'candidates') => void;
};

const toneIcon = (tone: ReadinessItem['tone']) => tone === 'ok' ? <Check size={14} aria-hidden="true" /> : tone === 'error' ? <CircleAlert size={14} aria-hidden="true" /> : tone === 'warn' ? <TriangleAlert size={14} aria-hidden="true" /> : <Info size={14} aria-hidden="true" />;

export function StaticAutomationWorkspace({ profile, blinkConfig, blinkConfigs, openLogs, onSwitchKind, devices, onOpenBlink, onOpenScripts, onViewChange }: Props) {
  const { api, snapshot, error, setError, setSnapshot } = useAutomation();
  const [config, setConfig] = useState<StaticAutomationConfig | null>(null), [files, setFiles] = useState<ScriptFile[]>([]), [notice, setNotice] = useState('');
  const [targetSettingsOpen, setTargetSettingsOpen] = useState(false);
  const [groupEditor, setGroupEditor] = useState<{ mode: 'create' | 'rename'; id?: string } | null>(null), [groupName, setGroupName] = useState('');
  const [groupDeleteId, setGroupDeleteId] = useState<string | null>(null);
  const [readiness, setReadiness] = useState<Readiness | null>(null), [pending, setPending] = useState(false), [filterIndex, setFilterIndex] = useState(0);
  const [delayOpen, setDelayOpen] = useState(false);
  const [calibration, setCalibration] = useState<{ interval: number; suggested: number } | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const [tab, setTab] = useState<Tab>('prepare');
  const initialized = useRef(false), savingRef = useRef(false), operationRef = useRef(false), seenRun = useRef<string | null>(null);
  const delayTriggerRef = useRef<HTMLButtonElement>(null);
  const customizedDelayFlows = useRef(new Set<string>());
  useEffect(() => { if (snapshot && !initialized.current) { initialized.current = true; setConfig(structuredClone(snapshot.config.static)); } }, [snapshot]);
  const refreshScripts = () => { void window.desktop?.scripts.list().then(value => setFiles(value.files.filter(file => bdspRelativeScriptPath(file.path) !== null))).catch(reason => setError(reason.message)); };
  useEffect(() => { if (api) refreshScripts(); }, [api]);
  const state = snapshot?.state;
  useEffect(() => { onViewChange?.(tab); }, [tab, onViewChange]);
  // A newly started run of this flow brings the run view forward once; the player can switch back.
  useEffect(() => {
    if (state?.kind === 'static' && state.runId && automationBusy(state) && seenRun.current !== state.runId) { seenRun.current = state.runId; setTab('run'); }
  }, [state?.kind, state?.runId, state?.status]);
  const progress = state?.kind === 'static' ? state.progress : null;
  const estimateSpecies = STATIC_TARGETS.find(item => item.speciesKey === config?.parameters.target)?.speciesId;
  const previewSamples = snapshot?.profiles[String(estimateSpecies)]?.samples || [];
  const delayPreview = useDelayPreview(config ? config.delayConfig : null, previewSamples, `${snapshot?.staticGroups.activeId}:${estimateSpecies}`, api);
  const headingSwitcher = <div className="automation-heading-switcher" role="group" aria-label="自动流程类型"><h2>自动定点乱数</h2><button type="button" onClick={onSwitchKind}><ArrowRightLeft size={14} aria-hidden="true" /><span>切换到自动 TID</span>{automationBusy(state) && state?.kind === 'tid' && <span className="automation-hub-running-dot" aria-hidden="true" />}</button></div>;
  const tabRefs = useRef<Record<Tab, HTMLButtonElement | null>>({ prepare: null, run: null, candidates: null });
  const scriptOptions = useMemo(() => files, [files]);
  if (!api || !snapshot || !config) return <section className="automation-workspace static-auto" aria-label="自动定点工作区"><header className="automation-heading">{headingSwitcher}</header><p role="status">{error || (!api ? '请在桌面应用中使用自动流程。' : '正在加载自动流程…')}</p></section>;

  const p = config.parameters, busy = automationBusy(snapshot.state), locked = busy || pending;
  const groups = snapshot.staticGroups?.items || [], activeGroup = groups.find(item => item.id === snapshot.staticGroups?.activeId);
  const ownState = snapshot.state.kind === 'static' ? snapshot.state : null;
  const ownBusy = !!ownState && busy;
  const target = STATIC_TARGETS.find(item => item.speciesKey === p.target), species = target?.speciesId || 387;
  const isStarter = isStarterTarget(p.target), starterAutomatic = usesStarterAutomation(p);
  const delaySamples = snapshot.profiles[String(species)]?.samples || [];
  const currentRun = snapshot.runs.find(item => item.id === snapshot.state.runId && item.kind === 'static') || [...snapshot.runs].reverse().find(item => item.kind === 'static');
  const round = currentRun?.rounds.at(-1);
  const dirty = JSON.stringify(config) !== JSON.stringify(snapshot.config.static);
  const clearCheck = () => { setReadiness(null); setSaveFailed(false); };
  const update = (values: Partial<AutomationParameters>) => { clearCheck(); setConfig(current => current && ({ ...current, parameters: { ...current.parameters, ...values } })); };
  const changeTarget = (nextTarget: string) => {
    clearCheck(); setDelayOpen(false);
    const flowId = snapshot.staticGroups.activeId;
    const nextSpecies = STATIC_TARGETS.find(item => item.speciesKey === nextTarget)?.speciesId || 0;
    const previousDefault = defaultStaticDelay(species);
    const followsDefault = !customizedDelayFlows.current.has(flowId) && config.delayConfig.strategy === 'fixed' && config.delayConfig.baseline_delay === previousDefault && p.fixed_delay === previousDefault;
    if (!followsDefault) customizedDelayFlows.current.add(flowId);
    const nextDelay = defaultStaticDelay(nextSpecies);
    setConfig(current => current && ({ ...current, parameters: { ...current.parameters, target: nextTarget, starter_automation: current.parameters.starter_automation && isStarterTarget(nextTarget), ...(followsDefault ? { fixed_delay: nextDelay } : {}) },
      delayConfig: followsDefault ? { ...current.delayConfig, baseline_delay: nextDelay } : current.delayConfig }));
  };
  const setFeature = (key: StaticFeatureKey, added: boolean) => {
    clearCheck();
    setConfig(current => current && ({ ...current, features: { ...current.features, [key]: { ...current.features[key], added } } }));
    if (added) requestAnimationFrame(() => document.querySelector<HTMLElement>(`#static-feature-${key} .feature-row-body select, #static-feature-${key} .feature-row-body input, #static-feature-${key} .feature-row-body button`)?.focus());
  };
  const updateDelay = (draft: DelayConfig) => { customizedDelayFlows.current.add(snapshot.staticGroups.activeId); clearCheck(); setConfig(current => current && ({ ...current, parameters: { ...current.parameters, fixed_delay: draft.baseline_delay }, delayConfig: draft })); };
  const closeDelay = () => { setDelayOpen(false); requestAnimationFrame(() => delayTriggerRef.current?.focus()); };
  const message = (reason: unknown) => reason instanceof Error ? reason.message : String(reason);
  const perform = async (action: () => Promise<unknown>, done = '') => { if (operationRef.current) return; operationRef.current = true; setError(''); setNotice(''); setPending(true); try { await action(); if (done) setNotice(done); } catch (reason) { setError(message(reason)); } finally { operationRef.current = false; setPending(false); } };
  const selectedBlink = p.blink_name ? blinkConfigs.find(item => item.name === p.blink_name) : blinkConfig;
  const exitBlink = blinkConfigs.find(item => item.name === p.exit_blink_name);
  const input = () => {
    if (!selectedBlink) throw Error('所选测种预设已不可用，请重新选择');
    return { kind: 'static' as const, config, blink: selectedBlink, exitBlink, profile };
  };
  const saveDraft = async () => {
    if (savingRef.current) throw Error('正在保存配置');
    savingRef.current = true;
    try {
      if (dirty) { const saved = await api.save({ kind: 'static', scope: 'config', values: config, expectedId: snapshot.staticGroups.activeId }); setSnapshot({ ...saved, state: snapshot.state }); setConfig(structuredClone(saved.config.static)); }
      setSaveFailed(false);
    } catch (reason) { setSaveFailed(true); throw reason; } finally { savingRef.current = false; }
  };
  const groupAction = async (action: () => Promise<void>) => {
    if (operationRef.current) return;
    operationRef.current = true; setError(''); setNotice(''); setPending(true);
    try { await action(); } catch (reason) { setError(message(reason)); } finally { operationRef.current = false; setPending(false); }
  };
  const resetForGroup = (next: typeof snapshot) => { setSnapshot(next); setConfig(structuredClone(next.config.static)); setReadiness(null); setDelayOpen(false); setFilterIndex(0); };
  const activateGroup = (id: string) => { if (id === snapshot.staticGroups.activeId || locked) return; void groupAction(async () => { await saveDraft(); resetForGroup(await api.manageStaticGroup({ action: 'select', id })); }); };
  const submitGroup = () => {
    if (!groupEditor || !groupName.trim()) return;
    void groupAction(async () => {
      if (groupEditor.mode === 'create') await saveDraft();
      const next = await api.manageStaticGroup({ action: groupEditor.mode, id: groupEditor.id, name: groupName.trim() });
      if (groupEditor.mode === 'create') resetForGroup(next); else setSnapshot(next);
      setGroupEditor(null);
    });
  };
  const deleteGroup = () => { if (!groupDeleteId) return; void groupAction(async () => { if (groupDeleteId !== snapshot.staticGroups.activeId) await saveDraft(); resetForGroup(await api.manageStaticGroup({ action: 'delete', id: groupDeleteId })); setGroupDeleteId(null); }); };
  const filter = p.filters?.[filterIndex] || p.filters?.[0];
  const changeFilter = (values: Partial<TargetFilter>) => update({ filters: p.filters.map((item, index) => index === filterIndex ? { ...item, ...values } : item) });
  const openRelated = () => { if (currentRun) localStorage.setItem('auto-poke-rng:log-context', JSON.stringify({ runId: currentRun.id, round: round?.number })); openLogs(); window.dispatchEvent(new Event('auto-poke:related-logs')); };
  const numeric = (label: string, key: keyof AutomationParameters, min = 0, max = 1000000000, hint?: string) => {
    const value = p[key] as number | null; const invalid = value === null || !Number.isInteger(value) || value < min || value > max;
    return <label className="field"><span className="field-label">{label}</span><input aria-label={label} aria-invalid={invalid} className="num" type="number" min={min} max={max} value={value ?? ''} onChange={event => update({ [key]: event.target.value === '' ? null : Number(event.target.value) })} />{invalid ? <small className="automation-field-error">请输入 {min}–{max} 的整数</small> : hint && <small className="field-hint">{hint}</small>}</label>;
  };
  const scriptField = (key: string, required = true) => {
    const selectedPath = config.scripts[key] || '', selectedLabel = bdspRelativeScriptPath(selectedPath);
    const options = scriptOptions.filter(file => file.category === scriptLabels[key]);
    const selectedFile = scriptOptions.find(file => file.path === selectedPath);
    const unavailableReason = selectedLabel === null ? '所选脚本不属于珍钻复刻，请重新选择' : !selectedFile ? `${selectedLabel}（文件不可用）` : !selectedFile.category ? `${selectedLabel}（未分类，请重新选择）` : `${selectedLabel}（分类不匹配，请重新选择）`;
    const folder = scriptLabels[key].replace(/脚本$/, '');
    return <label className="automation-script-field field" key={key}><span className="field-label">{scriptLabels[key]}{!required && <em className="field-optional">本次不需要</em>}</span>
      <select aria-label={scriptLabels[key]} title={selectedLabel ?? undefined} value={selectedPath} aria-invalid={required && !selectedPath} onFocus={refreshScripts} onChange={event => { clearCheck(); setConfig(current => current && ({ ...current, scripts: { ...current.scripts, [key]: event.target.value } })); }}>
        <option value="">{options.length ? '未选择' : `暂无${scriptLabels[key]}`}</option>
        {selectedPath && !options.some(file => file.path === selectedPath) && <option value={selectedPath} disabled>{unavailableReason}</option>}
        {options.map(file => <option key={file.path} value={file.path}>{bdspRelativeScriptPath(file.path)}</option>)}
      </select>
      {!options.length && <small className="field-hint">脚本库中没有{scriptLabels[key]}。放入「珍钻复刻/{folder}/」或从脚本仓库安装后，点右侧刷新。</small>}
    </label>;
  };
  const scriptTools = <div className="field-actions"><button type="button" className="icon-button" aria-label="刷新脚本" title="刷新脚本" onClick={refreshScripts}><RefreshCw size={15} aria-hidden="true" /></button>{onOpenScripts && <button type="button" className="text-button" onClick={onOpenScripts}>打开脚本库</button>}</div>;
  const presetSelect = (label: string, value: string, onChange: (value: string) => void, fallback: string) => <label className="field"><span className="field-label">{label}</span>
    <select aria-label={label} value={value} onChange={event => onChange(event.target.value)}>
      <option value="">{fallback}</option>
      {value && !blinkConfigs.some(item => item.name === value) && <option value={value}>{value}（预设不可用）</option>}
      {blinkConfigs.map(item => <option key={item.name} value={item.name}>{item.name}</option>)}
    </select></label>;
  const featureBodies: Record<StaticFeatureKey, ReactNode> = {
    sync: <div className="field-grid">{p.sync_mode === 0 && <div className="field"><span className="field-label">队首特性</span><LeadSelector value={p.lead} onChange={lead => update({ lead })} /></div>}
      <label className="field"><span className="field-label">同步模式</span><select aria-label="同步模式" value={p.sync_mode} onChange={event => update({ sync_mode: Number(event.target.value) })}><option value={0}>关闭动态同步</option><option value={1}>首位普通精灵</option><option value={2}>首位同步精灵</option></select></label>
      {p.sync_mode > 0 && <label className="field"><span className="field-label">同步性格</span><select aria-label="同步性格" aria-invalid={!p.sync_nature} value={p.sync_nature} onChange={event => update({ sync_nature: event.target.value })}><option value="">选择性格</option>{NATURES_ZH.map(value => <option key={value}>{value}</option>)}</select></label>}</div>,
    exit: <div className="field-grid">{numeric('过场预留帧数', 'reseeding_threshold', 0, 1000000000, '剩余帧数不超过此值时进入过场')}{scriptField('exit')}{presetSelect('过场测种预设', p.exit_blink_name || '', value => update({ exit_blink_name: value }), `沿用：${p.blink_name || blinkConfig.name || '当前编辑'}`)}</div>,
    escape: <div className="field-grid">{scriptField('escape')}<p className="field-note">逃跑后普通校正（最多 {p.reidentify_max_attempts} 次），再锁定下一个更晚的候选。没有更晚候选时按下方顺序继续。</p></div>,
    reverse: starterAutomatic
      ? <div className="field-grid">{numeric('反查窗口（帧）', 'reverse_lookup_window', 0, 10000)}<p className="field-note">御三家全自动使用内置反查脚本。</p></div>
      : <div className="field-grid">{scriptField('reverse')}{numeric('反查窗口（帧）', 'reverse_lookup_window', 0, 10000)}</div>,
  };
  const featureRow = (key: StaticFeatureKey) => {
    const view = deriveFeature(key, config), copy = FEATURE_COPY[key], added = !!config.features[key]?.added;
    const fixed = view.state === 'unavailable' || view.state === 'builtin';
    const open = view.state === 'builtin' || (added && view.state !== 'unavailable');
    return <section key={key} id={`static-feature-${key}`} className="feature-row" data-state={view.state} aria-label={copy.label}>
      <div className="feature-row-head">
        <button type="button" role="switch" className="switch" aria-checked={view.state === 'builtin' || (added && !fixed)} aria-label={`启用${copy.label}`} disabled={locked || fixed} onClick={() => setFeature(key, !added)}><span aria-hidden="true" /></button>
        <div className="feature-row-copy"><strong>{copy.label}</strong><span>{copy.when}：{copy.effect}</span></div>
        <span className="state-chip" data-tone={featureTone(view.state)}>{featureStatusText(view)}</span>
      </div>
      {open && <div className="feature-row-body">{featureBodies[key]}{(key === 'escape' || key === 'reverse' || key === 'exit') && !starterAutomatic && scriptTools}</div>}
      {!added && view.state === 'off' && view.retained && <p className="feature-row-retained">已保留：{view.retained}。重新开启后继续使用。</p>}
    </section>;
  };
  const items = deriveStaticReadiness({ config, video: devices?.video || { status: 'idle' }, controller: devices?.controller || { status: 'idle' },
    blink: selectedBlink || null, blinkMissing: !!p.blink_name && !selectedBlink,
    profileValid: ['BD', 'SP'].includes(profile.version) && [profile.tid, profile.sid].every(value => Number.isInteger(value) && value >= 0 && value <= 65535),
    targetVersionOk: !target || target.version === 'BDSP' || target.version === profile.version, dirty });
  if (willRun(deriveFeature('exit', config)) && p.exit_blink_name && !exitBlink) items.splice(items.length - (dirty ? 1 : 0), 0, { id: 'exit-blink', label: '过场测种预设', detail: '所选预设已不可用，请重新选择', tone: 'error', section: 'feature-exit' });
  const blockers = items.filter(item => item.tone === 'error');
  const jumpTo = (section: string) => {
    setTab('prepare');
    requestAnimationFrame(() => {
      const element = document.getElementById(section.startsWith('feature-') ? `static-${section}` : `static-step-${section}`);
      element?.scrollIntoView?.({ behavior: 'smooth', block: 'start' });
      const missing = element?.querySelector<HTMLElement>('[aria-invalid="true"]:not(:disabled)');
      (missing || element?.querySelector<HTMLElement>('select:not(:disabled), input:not(:disabled), button:not(:disabled)'))?.focus({ preventScroll: true });
    });
  };
  const backendSection = (label: string, detail: string) => {
    if (label === '视频源' || label === '伊机控') return null;
    if (detail.includes('过场')) return 'feature-exit';
    if (detail.includes('反查')) return 'feature-reverse';
    if (detail.includes('同步') || detail.includes('队首')) return 'feature-sync';
    if (detail.includes('逃跑')) return 'feature-escape';
    if (detail.includes('判闪') || detail.includes('录像')) return 'shiny';
    if (detail.includes('测种')) return 'start';
    return label.includes('脚本') ? 'search' : 'target';
  };
  const planSteps = [
    p.start === 'script' || p.loop_mode !== 'single' ? '执行测种脚本并捕获 Seed' : p.start === 'capture' ? '捕获 Seed' : '用当前 Seed 校正',
    '搜索可达候选并过帧',
    ...(willRun(deriveFeature('exit', config)) ? ['接近目标时过场校正'] : []),
    starterAutomatic ? '御三家自动接管与判闪' : '撞帧并判闪',
    p.record_shiny ? '出闪：自动录像后停止' : '出闪：停止',
  ];
  const savedConfig = snapshot.config.static;
  const runPlan = (source: StaticAutomationConfig) => <div className="run-plan-chips">{featureKeys.map(key => { const view = deriveFeature(key, source); return <span key={key} className="state-chip" data-tone={willRun(view) ? 'ok' : view.state === 'missing' ? 'warn' : 'muted'}>{FEATURE_COPY[key].label} · {willRun(view) ? '会执行' : view.state === 'missing' ? '缺设置，不执行' : view.state === 'unavailable' ? '不适用' : '未开启'}</span>; })}</div>;
  const statusLabel = ownState ? statusLabels[ownState.status] || ownState.status : busy ? '其他流程运行中' : '待命';
  const runDetails = <>
    <dl className="automation-metrics"><div><dt>轮次 / 阶段</dt><dd>{progress?.loop_index || 0} / {progress?.phase || '等待开始'}</dd></div><div><dt>当前 Adv</dt><dd>{progress?.current_advances ?? '—'}</dd></div><div><dt>目标 Adv</dt><dd>{progress?.raw_target_advances ?? progress?.target_advances ?? '—'}</dd></div><div><dt>启动 Adv</dt><dd>{progress?.trigger_advances ?? '—'}</dd></div><div><dt>剩余 Adv</dt><dd>{progress?.remaining_to_trigger ?? '—'}</dd></div><div><dt>本轮 delay</dt><dd>{ownState?.roundDelay ?? p.fixed_delay ?? '—'}</dd></div></dl>
    <p className="mono">{progress?.seed_text || '尚未捕获 Seed'}</p>
    {ownState?.capture && <p>眨眼捕获 {ownState.capture.captured} / {ownState.capture.target}</p>}
    <p>{progress?.last_script_path}</p>
  </>;
  const metric = (label: string, value: number | string | undefined | null, unit = '') => <div><dt>{label}</dt><dd className="num">{value === undefined || value === null ? '—' : typeof value === 'number' ? value.toLocaleString() : value}{unit && value != null && <small>{unit}</small>}</dd></div>;
  const tabKeys = (event: KeyboardEvent<HTMLButtonElement>) => {
    const index = tabs.findIndex(item => item.id === tab);
    const next = event.key === 'ArrowRight' ? (index + 1) % tabs.length : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length : event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : -1;
    if (next < 0) return;
    event.preventDefault(); setTab(tabs[next].id); tabRefs.current[tabs[next].id]?.focus();
  };
  const candidateCount = round?.candidates.length || 0;
  const step = (id: string, index: number, title: string, stage: string, summary: ReactNode, body: ReactNode, lockBody = true) => <section id={`static-step-${id}`} className="plan-step" aria-label={title}>
    <header className="plan-step-head"><span className="plan-step-index" aria-hidden="true">{index}</span><div className="plan-step-title"><h3>{title}</h3><p>{stage}</p></div>{summary && <span className="plan-step-summary">{summary}</span>}</header>
    {lockBody ? <fieldset className="plan-step-body" disabled={locked}>{body}</fieldset> : <div className="plan-step-body">{body}</div>}
  </section>;
  const delayLabel = delayStrategyLabels[config.delayConfig.strategy] || config.delayConfig.strategy;
  const delayValue = delayPreview.status === 'ready' ? delayPreview.result!.value : null;
  const sectionTone = (section: string) => {
    const related = items.filter(item => item.section === section || (section === 'search' && (item.section === 'feature-sync' || item.section === 'feature-exit')) || (section === 'outcome' && (item.section === 'feature-escape' || item.section === 'feature-reverse')));
    return related.some(item => item.tone === 'error') ? 'err' : related.some(item => item.tone === 'warn') ? 'warn' : 'ok';
  };
  const stepNav = <nav className="plan-step-nav" aria-label="准备步骤">{[['target', '目标'], ['start', '起点与测种'], ['search', '搜索与过帧'], ['shiny', '撞帧与判闪'], ['outcome', '未出闪后']].map(([id, label], index) => <button key={id} type="button" data-tone={sectionTone(id)} onClick={() => jumpTo(id)}><span className="num">{index + 1}</span>{label}</button>)}</nav>;
  const prepare = <div className="static-prepare">
    <div className="static-plan">
      {stepNav}
      {busy && <p className="plan-locked" role="status">{ownBusy ? '运行中 · 设置只读，停止后可修改' : '另一个自动流程正在运行 · 设置只读'}</p>}
      {step('target', 1, '目标', '要找的宝可梦与筛选条件', null,
        <TargetSummaryCard target={target} sprite={target && targetSprites[`../assets/bdsp-targets/${target.speciesId}.png`]} filters={p.filters} locked={locked} onSettings={() => { setFilterIndex(0); setTargetSettingsOpen(true); }} />, false)}
      {step('start', 2, '起点与测种', '本轮从哪里开始、用哪个测种预设', `${startLabels[p.start]} · ${loopLabels[p.loop_mode]}${p.loop_mode === 'count' ? ` ${p.loop_count} 次` : ''}`, <>
        {isStarter ? <div className="starter-row">
          <label className="check-row"><input aria-label="御三家全自动" aria-describedby="starter-automation-note" type="checkbox" checked={starterAutomatic} onChange={event => update({ starter_automation: event.target.checked, start: event.target.checked && p.start === 'reidentify' ? 'script' : p.start })} /><strong>御三家全自动</strong></label>
          <span id="starter-automation-note">用内置测种、撞帧与反查代替脚本；过场、同步、逃跑续搜不适用，起点不能是“当前 Seed 校正”，固定 delay 需小于 {STARTER_MAX_DELAY} 帧。</span>
        </div> : <p className="plan-note">御三家全自动仅在目标为草苗龟、小火猴或波加曼时可用。</p>}
        <div className="field-grid">
          <label className="field"><span className="field-label">流程起点</span><select aria-label="流程起点" value={p.start} onChange={event => update({ start: event.target.value as AutomationParameters['start'] })}><option value="script">从测种脚本开始</option><option value="capture">从捕获 Seed 开始</option>{!starterAutomatic && <option value="reidentify">从当前 Seed 校正开始</option>}</select></label>
          <div className="field-with-action">{presetSelect('测种预设', p.blink_name || '', value => update({ blink_name: value }), `当前编辑：${blinkConfig.name || '未命名'}`)}{onOpenBlink && <button type="button" className="text-button" onClick={onOpenBlink}>管理预设</button>}</div>
          <label className="field"><span className="field-label">运行模式</span><select aria-label="运行模式" value={p.loop_mode} onChange={event => update({ loop_mode: event.target.value as AutomationParameters['loop_mode'] })}><option value="single">单次</option><option value="count">循环 N 次</option><option value="infinite">无限循环</option></select></label>
          {p.loop_mode === 'count' && numeric('循环次数', 'loop_count', 1, 1000000)}
          {!starterAutomatic && scriptField('seed', requiredScripts(config).includes('seed'))}
        </div>
        {!starterAutomatic && scriptTools}
      </>)}
      {step('search', 3, '搜索与过帧', '搜索候选、过帧到目标附近', delayValue !== null ? `delay ${delayValue} 帧` : '', <>
        <div className="field-grid">
          {numeric('搜索范围', 'max_advances')}
          <div className="field automation-delay-field"><span className="field-label">delay 策略</span><button ref={delayTriggerRef} type="button" className="automation-delay-trigger" aria-haspopup="dialog" aria-label={`设置 delay 策略：${delayLabel}，预计 ${delayValue ?? '待计算'} 帧`} onClick={() => setDelayOpen(true)} title={delayLabel}><span>{delayLabel}</span><strong className="num">{delayValue ?? '—'} <small>帧</small></strong><SlidersHorizontal size={15} aria-hidden="true" /></button><small className="field-hint">{delayPreview.status === 'ready' ? delayPreviewReason(delayPreview.result!, config.delayConfig.strategy) : delayPreview.status === 'invalid' ? '参数待补全' : delayPreview.status === 'error' ? '预计值暂不可用' : '下轮预计 · 计算中'}</small></div>
          {!starterAutomatic && numeric('最大等待帧数', 'max_wait_frames')}
          {!starterAutomatic && scriptField('advance')}
        </div>
        <div className="feature-list">{featureRow('sync')}{featureRow('exit')}</div>
      </>)}
      {step('shiny', 4, '撞帧与判闪', '启动撞帧脚本，比较两次提示的间隔', `阈值 ${p.shiny_threshold_seconds ?? '—'} 秒`, <>
        <p className="plan-note">两次提示文字的出现间隔达到阈值时判为出闪。普通定点比较“出现了！”与“去吧/上吧”，御三家比较“去吧/上吧”与“战斗”。</p>
        <div className="field-grid">
          {!starterAutomatic && scriptField('hit')}
          <label className="field"><span className="field-label">判闪阈值（秒）</span><input aria-label="判闪阈值" className="num" type="number" min={0.001} max={300} step={.1} value={p.shiny_threshold_seconds ?? ''} onChange={event => update({ shiny_threshold_seconds: event.target.value === '' ? null : Number(event.target.value) })} /></label>
          <div className="field field-inline-actions"><span className="field-label">校准与录像</span><div><button type="button" className="button" onClick={() => void perform(async () => setCalibration(await api.calibrate(p.target)))}>校准闪光判定</button><button type="button" className="automation-record-button" role="switch" aria-label="自动录像" aria-checked={p.record_shiny} aria-pressed={p.record_shiny} title="判定出闪后自动录像" onClick={() => update({ record_shiny: !p.record_shiny })}><span className="switch" aria-hidden="true"><span /></span>自动录像</button></div></div>
        </div>
        {calibration && <div className="calibration-result" role="status"><span>实测 {calibration.interval.toFixed(3)} 秒 · 建议 {calibration.suggested.toFixed(3)} 秒</span><button type="button" className="button" onClick={() => { update({ shiny_threshold_seconds: calibration.suggested }); setCalibration(null); }}>采用建议阈值</button></div>}
      </>)}
      {step('outcome', 5, '未出闪后', '本轮没有出闪时依次尝试', null, <>
        <ol className="outcome-order" aria-label="未出闪时的处理顺序">{outcomeSteps(config).map((item, index) => <li key={item.label} data-skipped={item.skipped ? true : undefined}><span className="num">{index + 1}</span>{item.label}{item.skipped && <em>（{item.skipped}，跳过）</em>}</li>)}</ol>
        <div className="feature-list">{featureRow('escape')}{featureRow('reverse')}</div>
      </>)}
      {!starterAutomatic && <details className="plan-advanced automation-subsection"><summary>校正与补救 · 高级设置</summary><fieldset disabled={locked}><p className="plan-note">过帧量超过上限时重新测种；普通校正失败后按所选方式处理。</p><div className="field-grid">{numeric('校正帧数上限', 'reseed_threshold_frames', 0, 1000000)}{numeric('普通校正最大尝试', 'reidentify_max_attempts', 1, 100)}<label className="field"><span className="field-label">校正失败处理</span><select aria-label="校正失败处理" value={p.reidentify_failure_policy} onChange={event => update({ reidentify_failure_policy: event.target.value as AutomationParameters['reidentify_failure_policy'] })}><option value="next_round">进入下一轮</option><option value="recapture_seed">先完整重测 Seed</option></select></label>{p.reidentify_failure_policy === 'recapture_seed' && numeric('补救测种最大尝试', 'reidentify_seed_max_attempts', 1, 100)}</div></fieldset></details>}
    </div>
    <aside className="static-readiness" aria-label="开始条件">
      <header><h3>开始条件</h3><span className="state-chip" data-tone={blockers.length ? 'err' : 'ok'}>{blockers.length ? `还缺 ${blockers.length} 项` : '可以开始'}</span></header>
      <ul className="readiness-list">{items.map(item => <li key={item.id} data-tone={item.tone}>{toneIcon(item.tone)}<div><strong>{item.label}</strong><span>{item.detail}</span></div>{item.section && item.tone !== 'ok' && <button type="button" className="text-button" onClick={() => jumpTo(item.section!)} aria-label={`定位${item.label}`}>定位</button>}</li>)}</ul>
      <section className="readiness-plan" aria-label="本轮会执行"><h4>本轮会执行</h4><ol>{planSteps.map(item => <li key={item}>{item}</li>)}<li>未出闪：{outcomeText(config)} <button type="button" className="text-button" onClick={() => jumpTo('outcome')}>调整</button></li></ol></section>
      {readiness && <section className="readiness-backend" aria-label="开始前准备"><h4>完整检查 · {readiness.ready ? '全部通过' : '未通过'}</h4><ul className="readiness-list">{readiness.checks.map(item => { const section = !item.ok ? backendSection(item.label, item.detail) : null; return <li key={item.label} data-tone={item.ok ? 'ok' : 'error'} className={item.ok ? '' : 'panel-error'}>{toneIcon(item.ok ? 'ok' : 'error')}<div><strong>{item.label}</strong><span>{item.detail}</span></div>{section && <button type="button" className="text-button" onClick={() => jumpTo(section)}>定位设置</button>}</li>; })}</ul></section>}
    </aside>
  </div>;
  const runView = <div className="static-run">
    <StaticFlowStatusCard state={ownState} run={currentRun} activeFlowId={snapshot.staticGroups.activeId} otherBusy={busy && !ownState} details={runDetails} />
    <dl className="run-metrics" aria-label="关键数值">{metric('当前 Adv', progress?.current_advances)}{metric('目标 Adv', progress?.raw_target_advances ?? progress?.target_advances)}{metric('启动 Adv', progress?.trigger_advances)}{metric('距启动', progress?.remaining_to_trigger, ' Adv')}{metric('本轮 delay', ownState?.roundDelay ?? null, ' 帧')}{metric('轮次', progress?.loop_index || null)}</dl>
    <p className="run-seed"><span>Seed</span><code className="mono">{progress?.seed_text || '尚未捕获'}</code></p>
    <section className="run-plan" aria-label="本次运行设置"><h3>{ownBusy ? '本次运行' : '下次开始'}会使用</h3>{runPlan(ownBusy ? savedConfig : config)}<p>未出闪：{outcomeText(ownBusy ? savedConfig : config)}</p></section>
    <section className="run-candidates" aria-label="本轮候选"><header><h3>本轮候选</h3>{candidateCount > 0 && <button type="button" className="text-button" onClick={() => setTab('candidates')}>放大查看</button>}</header><CandidateTable rows={round?.candidates || []} selected={round?.selected} sources={round?.sources} /></section>
  </div>;
  return <section className="automation-workspace static-auto" aria-label="自动定点工作区" data-view={tab}>
    <header className="automation-heading automation-static-heading">{headingSwitcher}<div className="automation-flow-manager"><label><span>流程配置</span><select aria-label="流程配置" value={snapshot.staticGroups.activeId} disabled={locked} onChange={event => activateGroup(event.target.value)}>{groups.map(group => <option key={group.id} value={group.id}>{group.name}</option>)}</select></label><button type="button" className="icon-button" aria-label="新建流程配置" title="新建流程配置" disabled={locked} onClick={() => { setGroupName(''); setGroupEditor({ mode: 'create' }); }}><Plus size={16} /></button><button type="button" className="icon-button" aria-label="重命名流程配置" title="重命名流程配置" disabled={locked} onClick={() => { setGroupName(activeGroup?.name || ''); setGroupEditor({ mode: 'rename', id: activeGroup?.id }); }}><Pencil size={15} /></button><button type="button" className="icon-button" aria-label="删除流程配置" title="删除流程配置" disabled={locked || groups.length <= 1} onClick={() => setGroupDeleteId(snapshot.staticGroups.activeId)}><Trash2 size={15} /></button></div></header>
    <div className="run-bar automation-toolbar automation-run-toolbar" data-busy={ownBusy || undefined}>
      <button type="button" className="button primary" disabled={locked} onClick={() => void perform(async () => { await saveDraft(); await api.start(input()); })}><Play size={14} />开始</button>
      <button type="button" className={'button' + (ownBusy ? ' danger run-bar-stop' : '')} disabled={!ownState || !busy || ownState.status === 'stopping'} onClick={() => void api.stop().catch(reason => setError(message(reason)))}><Square size={13} />停止</button>
      <button type="button" className="button" disabled={locked} onClick={() => void perform(async () => { await saveDraft(); setReadiness(await api.check(input())); setTab('prepare'); })}><ListChecks size={14} />开始前检查</button>
      <button type="button" className="button" onClick={openRelated}><FileClock size={14} />查看相关日志</button>
      <span className="run-bar-hint" role="status" data-tone={ownBusy ? 'run' : blockers.length ? 'err' : 'ok'}>{ownBusy ? `${statusLabel}${ownState?.message ? ' · ' + ownState.message : ''}` : busy ? '其他流程运行中' : `${ownState && ownState.status !== 'idle' ? `上次${statusLabel} · ` : ''}${blockers.length ? `还缺 ${blockers.length} 项：${blockers.map(item => item.label).join('、')}` : '开始条件已满足'}`}</span>
      <span className="automation-save-status" data-dirty={dirty || undefined}>{pending ? '保存中' : saveFailed ? '保存失败' : dirty ? '未保存' : '已保存'}</span>
      <button type="button" className="button" disabled={locked || !dirty} onClick={() => void perform(saveDraft, '配置已保存')}>保存配置</button>
    </div>
    {(error || notice) && <p role={error ? 'alert' : 'status'} className={error ? 'panel-error' : 'automation-notice'}>{error || notice}</p>}
    <div className="view-tabs" role="tablist" aria-label="自动定点视图">{tabs.map(item => <button key={item.id} ref={element => { tabRefs.current[item.id] = element; }} type="button" role="tab" id={`static-tab-${item.id}`} aria-selected={tab === item.id} aria-controls={`static-panel-${item.id}`} tabIndex={tab === item.id ? 0 : -1} onKeyDown={tabKeys} onClick={() => setTab(item.id)}>{item.label}{item.id === 'run' && ownBusy && <span className="automation-hub-running-dot" aria-label="运行中" />}{item.id === 'candidates' && <span className="tab-count num">{candidateCount}</span>}</button>)}</div>
    <div className="view-panel" role="tabpanel" id={`static-panel-${tab}`} aria-labelledby={`static-tab-${tab}`}>
      {tab === 'prepare' && prepare}
      {tab === 'run' && runView}
      {tab === 'candidates' && <section className="static-candidates" aria-label="候选列表"><header><h3>{round ? `第 ${round.number} 轮候选` : '候选'}</h3><p>“来源”区分同步与普通搜索；绿色行是本轮锁定的目标。</p></header><CandidateTable rows={round?.candidates || []} selected={round?.selected} sources={round?.sources} /></section>}
    </div>
    {targetSettingsOpen && filter && <Dialog title="目标与筛选条件" close={() => setTargetSettingsOpen(false)} className="automation-target-dialog">
      <div className="automation-target-dialog-body">
        <div className="automation-target-picker">
          <label>目标宝可梦<select aria-label="自动定点宝可梦" disabled={locked} value={p.target} onChange={event => changeTarget(event.target.value)}>{CATEGORY_OPTIONS.filter(option => option.key !== 'all').map(category => <optgroup key={category.key} label={category.label}>{getStaticTargets(category.key, profile.version).map(item => <option key={item.speciesKey} value={item.speciesKey}>{item.species} · {item.level}级{item.roamer ? ' · 游走' : ''}</option>)}</optgroup>)}</select></label>
          {target && <div className="automation-target-selected" aria-label="当前目标" aria-live="polite"><div className="automation-target-art"><img src={targetSprites[`../assets/bdsp-targets/${target.speciesId}.png`]} alt="" /></div><div className="automation-target-identity"><span>当前目标</span><strong>{target.species}</strong><small>图鉴 #{String(target.speciesId).padStart(3, '0')} · {getCategoryLabel(target.category)} · {target.level} 级{target.roamer ? ' · 游走' : ''}</small></div></div>}
        </div>
        <details open><summary>筛选条件 · {p.filters.length} 组</summary><p className="muted">满足任意一组条件即可；同组内的条件需同时满足。</p><div className="automation-toolbar">
          {p.filters.map((_, i) => <button key={i} aria-pressed={filterIndex === i} onClick={() => setFilterIndex(i)}>条件 {i + 1}</button>)}
          <button disabled={locked || p.filters.length >= 20} onClick={() => { update({ filters: [...p.filters, structuredClone(filter)] }); setFilterIndex(p.filters.length); }}>添加条件</button>
          <button disabled={locked || p.filters.length === 1} onClick={() => { update({ filters: p.filters.filter((_, i) => i !== filterIndex) }); setFilterIndex(0); }}>移除条件</button></div>
          <div className="automation-fields"><label>异色<select disabled={locked} value={filter.shiny} onChange={event => changeFilter({ shiny: Number(event.target.value) })}><option value={255}>任意</option><option value={3}>异色</option><option value={1}>Star</option><option value={2}>Square</option><option value={0}>非异色</option></select></label>
            <label>特性<select disabled={locked} value={filter.ability} onChange={event => changeFilter({ ability: Number(event.target.value) })}><option value={255}>任意</option><option value={0}>0</option><option value={1}>1</option><option value={2}>隐藏</option></select></label>
            <label>性别<select disabled={locked} value={filter.gender} onChange={event => changeFilter({ gender: Number(event.target.value) })}><option value={255}>任意</option><option value={0}>雄性</option><option value={1}>雌性</option><option value={2}>无性别</option></select></label></div>
          <div className="automation-ivs">{statNames.map((label, i) => <label key={label}>{label}<input aria-label={`${label}最小IV`} disabled={locked} type="number" min={0} max={31} value={filter.ivMin[i]} onChange={event => changeFilter({ ivMin: filter.ivMin.map((value, n) => n === i ? Number(event.target.value) : value) })} /><input aria-label={`${label}最大IV`} disabled={locked} type="number" min={0} max={31} value={filter.ivMax[i]} onChange={event => changeFilter({ ivMax: filter.ivMax.map((value, n) => n === i ? Number(event.target.value) : value) })} /></label>)}</div>
          <details><summary>性格与体型</summary><div className="automation-natures">{NATURES_ZH.map((name, i) => <label key={name}><input type="checkbox" disabled={locked} checked={filter.natures[i]} onChange={event => changeFilter({ natures: filter.natures.map((value, n) => n === i ? event.target.checked : value) })} />{name}</label>)}</div>
            <div className="automation-fields">{(['heightMin', 'heightMax', 'weightMin', 'weightMax'] as const).map((key, i) => <label key={key}>{['身高下限', '身高上限', '体重下限', '体重上限'][i]}<input disabled={locked} type="number" min={0} max={255} value={filter[key]} onChange={event => changeFilter({ [key]: Number(event.target.value) })} /></label>)}</div></details>
        </details>
        {error && <p className="panel-error" role="alert">{error}</p>}
      </div>
      <div className="automation-target-dialog-actions"><span className="muted">{busy ? '运行中 · 仅查看' : dirty ? '配置未保存' : '配置已保存'}</span><button type="button" className="button primary" onClick={() => setTargetSettingsOpen(false)}>{busy ? '关闭' : '完成设置'}</button></div>
    </Dialog>}
    {delayOpen && <DelayConfigDialog key={`${snapshot.staticGroups.activeId}:${species}`} config={config.delayConfig} samples={delaySamples} species={target?.species || '当前宝可梦'} flowName={activeGroup?.name || '当前流程'} scopeKey={`${snapshot.staticGroups.activeId}:${species}`} api={api} runningDelay={ownState?.roundDelay} locked={locked} onClose={closeDelay} onApply={draft => { updateDelay(draft); closeDelay(); }} onExclude={async (roundNumber, excluded) => setSnapshot(await api.delay({ species, action: 'exclude', number: roundNumber, excluded }))} onClear={async () => setSnapshot(await api.delay({ species, action: 'clear' }))} />}
    {groupEditor && <Dialog title={groupEditor.mode === 'create' ? '新建流程配置' : '重命名流程配置'} close={() => setGroupEditor(null)} className="automation-group-dialog">
      <form onSubmit={event => { event.preventDefault(); submitGroup(); }}><label>配置名称<input autoFocus maxLength={40} value={groupName} onChange={event => setGroupName(event.target.value)} placeholder="例如：骑拉帝纳定点" /></label>{groups.some(group => group.name === groupName.trim() && group.id !== groupEditor.id) && <p className="panel-error" role="alert">配置名称已存在</p>}{error && <p className="panel-error" role="alert">{error}</p>}{groupEditor.mode === 'create' && <p>新流程从默认设置开始，可选功能均为关闭状态。</p>}<div className="automation-group-dialog-actions"><button type="button" onClick={() => setGroupEditor(null)}>取消</button><button type="submit" className="button primary" disabled={!groupName.trim() || pending || groups.some(group => group.name === groupName.trim() && group.id !== groupEditor.id)}>{groupEditor.mode === 'create' ? '创建' : '保存名称'}</button></div></form>
    </Dialog>}
    {groupDeleteId && <Dialog title="删除流程配置" close={() => setGroupDeleteId(null)} className="automation-group-dialog"><div className="automation-group-delete"><p>删除“{groups.find(group => group.id === groupDeleteId)?.name}”及其流程设置？共享的 delay 历史样本会保留。</p>{error && <p className="panel-error" role="alert">{error}</p>}<div className="automation-group-dialog-actions"><button type="button" onClick={() => setGroupDeleteId(null)}>取消</button><button type="button" className="button danger" disabled={pending} onClick={deleteGroup}>删除配置</button></div></div></Dialog>}
  </section>;
}
