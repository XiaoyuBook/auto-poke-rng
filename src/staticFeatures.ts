import type { AutomationParameters, StaticAutomationConfig, StaticFeatureKey } from './automation';

// Mirrors electron/starter-automation.cjs. The runtime remains authoritative;
// these values only let the renderer explain the projection before a run.
export const STARTER_TARGET_KEYS = ['Turtwig', 'Chimchar', 'Piplup'] as const;
export const STARTER_MAX_DELAY = 200 - 11 * 2 - 41 - 11 - 48;

export type FeatureState = 'off' | 'missing' | 'active' | 'builtin' | 'unavailable';
export type FeatureView = { key: StaticFeatureKey; state: FeatureState; missing: string; blocking: boolean; retained: string };

export const FEATURE_COPY: Record<StaticFeatureKey, { label: string; stage: string; when: string; effect: string }> = {
  sync: { label: '队首与同步', stage: '搜索候选', when: '搜索候选时', effect: '按固定队首特性搜索；动态同步会同时比较同步与非同步候选，必要时在过帧脚本中切换首位。' },
  exit: { label: '过场校正', stage: '接近目标', when: '剩余帧数不超过预留帧数时', effect: '执行过场脚本，再用过场测种预设重新校正后继续搜索。' },
  escape: { label: '逃跑续搜', stage: '未出闪后', when: '未出闪且本轮仍有更晚候选时', effect: '执行逃跑脚本，普通校正后锁定下一个更晚候选继续撞帧。' },
  reverse: { label: '自动反查', stage: '未出闪后', when: '未出闪且没有逃跑续搜时', effect: '读取训练家笔记反查实际命中帧，把 delay 候选存入历史样本。' },
};

export const usesStarterAutomation = (p: Pick<AutomationParameters, 'starter_automation' | 'target'>) =>
  p.starter_automation === true && (STARTER_TARGET_KEYS as readonly string[]).includes(p.target);
export const isStarterTarget = (target: string) => (STARTER_TARGET_KEYS as readonly string[]).includes(target);

const scriptName = (path: string) => path.split('/').slice(1).join('/') || path;

// Same "configured" rule as electron/automation-config.cjs normalizeFeatures.
export function featureConfigured(key: StaticFeatureKey, config: Pick<StaticAutomationConfig, 'parameters' | 'scripts'>) {
  const p = config.parameters, s = config.scripts;
  if (key === 'sync') return p.sync_mode > 0 || p.lead !== 255;
  return !!s[key];
}

export function deriveFeature(key: StaticFeatureKey, config: StaticAutomationConfig): FeatureView {
  const p = config.parameters, s = config.scripts, starter = usesStarterAutomation(p);
  const added = !!config.features?.[key]?.added;
  const retained = key === 'sync'
    ? (p.sync_mode > 0 ? `动态同步${p.sync_nature ? ' · ' + p.sync_nature : ''}` : p.lead !== 255 ? '固定队首' : '')
    : s[key] ? scriptName(s[key]) : '';
  if (starter && key !== 'reverse') return { key, state: 'unavailable', missing: '', blocking: false, retained };
  if (starter && key === 'reverse') return { key, state: 'builtin', missing: '', blocking: false, retained };
  if (!added) return { key, state: 'off', missing: '', blocking: false, retained };
  if (key === 'sync' && p.sync_mode > 0 && !p.sync_nature) return { key, state: 'missing', missing: '缺少同步性格', blocking: true, retained };
  if (!featureConfigured(key, config)) {
    const missing = key === 'sync' ? '未选择队首或同步模式' : `缺少${{ reverse: '反查', exit: '过场', escape: '逃跑' }[key]}脚本`;
    return { key, state: 'missing', missing, blocking: false, retained };
  }
  return { key, state: 'active', missing: '', blocking: false, retained };
}

export const willRun = (view: FeatureView) => view.state === 'active' || view.state === 'builtin';

export function featureStatusText(view: FeatureView) {
  switch (view.state) {
    case 'active': return '开始后会启用';
    case 'builtin': return '内置反查 · 会执行';
    case 'missing': return `${view.missing} · 本轮不执行`;
    case 'unavailable': return '御三家全自动不适用';
    default: return '未开启';
  }
}

export function featureTone(state: FeatureState) {
  return state === 'active' || state === 'builtin' ? 'ok' : state === 'missing' ? 'warn' : 'muted';
}

// Order of the runtime decision in StaticRunner::handle_shiny. Selected features that
// will be skipped stay in the list so the player can see why.
export type OutcomeStep = { label: string; skipped?: string };
export function outcomeSteps(config: StaticAutomationConfig): OutcomeStep[] {
  const p = config.parameters;
  const steps: OutcomeStep[] = [];
  for (const [key, label] of [['escape', '仍有更晚候选时逃跑续搜'], ['reverse', '自动反查并记录 delay']] as const) {
    const view = deriveFeature(key, config);
    if (willRun(view)) steps.push({ label });
    else if (view.state === 'missing') steps.push({ label, skipped: view.missing });
  }
  steps.push({ label: p.loop_mode === 'single' ? '结束运行' : p.loop_mode === 'count' ? `进入下一轮（共 ${p.loop_count} 轮）` : '进入下一轮（无限循环）' });
  return steps;
}
export const outcomeText = (config: StaticAutomationConfig) => outcomeSteps(config).filter(step => !step.skipped).map(step => step.label).join(' → ');

export type ReadinessTone = 'ok' | 'error' | 'warn' | 'info';
export type ReadinessItem = { id: string; label: string; detail: string; tone: ReadinessTone; section?: string };
export type ReadinessContext = {
  config: StaticAutomationConfig;
  video: { status: string; width?: number; height?: number };
  controller: { status: string };
  blink: { name: string; eye: string; roi: unknown; sourceWidth: number; sourceHeight: number } | null;
  blinkMissing: boolean;
  profileValid: boolean;
  targetVersionOk: boolean;
  dirty: boolean;
};

export function requiredScripts(config: StaticAutomationConfig): string[] {
  const p = config.parameters;
  if (usesStarterAutomation(p)) return [];
  const required = ['advance', 'hit'];
  if (p.start === 'script' || p.loop_mode !== 'single') required.unshift('seed');
  return required;
}

const scriptLabels: Record<string, string> = { seed: '测种脚本', advance: '过帧脚本', hit: '撞帧脚本' };

// Offline preview of the start conditions. The backend check remains the source of truth
// for syntax, file access and device ownership.
export function deriveStaticReadiness(context: ReadinessContext): ReadinessItem[] {
  const { config, video, controller, blink } = context;
  const p = config.parameters;
  const items: ReadinessItem[] = [];
  items.push(context.profileValid && context.targetVersionOk
    ? { id: 'profile', label: '存档与目标', detail: '已就绪', tone: 'ok', section: 'target' }
    : { id: 'profile', label: '存档与目标', detail: context.profileValid ? '目标不属于当前存档版本' : '首页存档参数无效', tone: 'error', section: 'target' });
  items.push(video.status === 'connected'
    ? { id: 'video', label: '视频源', detail: `已连接${video.width ? ` · ${video.width}×${video.height}` : ''}`, tone: 'ok' }
    : { id: 'video', label: '视频源', detail: video.status === 'connecting' ? '正在连接' : '未连接，开始时需要', tone: 'error' });
  items.push(controller.status === 'connected'
    ? { id: 'controller', label: '伊机控', detail: '已连接', tone: 'ok' }
    : { id: 'controller', label: '伊机控', detail: controller.status === 'connecting' ? '正在连接' : '未连接，开始时需要', tone: 'error' });
  if (context.blinkMissing || !blink) items.push({ id: 'blink', label: '测种预设', detail: '所选预设已不可用，请重新选择', tone: 'error', section: 'start' });
  else if (!blink.eye || !blink.roi) items.push({ id: 'blink', label: '测种预设', detail: `“${blink.name || '当前编辑'}”缺少眼睛模板或识别区域`, tone: 'error', section: 'start' });
  else if (video.status === 'connected' && (blink.sourceWidth !== video.width || blink.sourceHeight !== video.height)) items.push({ id: 'blink', label: '测种预设', detail: `预设分辨率 ${blink.sourceWidth}×${blink.sourceHeight} 与视频不同，需要重新框选`, tone: 'error', section: 'start' });
  else items.push({ id: 'blink', label: '测种预设', detail: blink.name || '当前编辑', tone: 'ok', section: 'start' });
  const missingScripts = requiredScripts(config).filter(key => !config.scripts[key]);
  items.push(missingScripts.length
    ? { id: 'scripts', label: '必要脚本', detail: '缺少' + missingScripts.map(key => scriptLabels[key]).join('、'), tone: 'error', section: missingScripts[0] === 'seed' ? 'start' : 'search' }
    : { id: 'scripts', label: '必要脚本', detail: usesStarterAutomation(p) ? '御三家全自动使用内置脚本' : '已选择', tone: 'ok', section: 'search' });
  if (!(Number(p.shiny_threshold_seconds) > 0)) items.push({ id: 'shiny', label: '判闪阈值', detail: '请设置大于 0 的秒数', tone: 'error', section: 'shiny' });
  if (usesStarterAutomation(p) && config.delayConfig.strategy === 'fixed' && config.delayConfig.baseline_delay >= STARTER_MAX_DELAY) {
    items.push({ id: 'starter-delay', label: '御三家 delay', detail: `固定 delay 需小于 ${STARTER_MAX_DELAY} 帧`, tone: 'error', section: 'search' });
  }
  for (const key of ['sync', 'exit', 'escape', 'reverse'] as StaticFeatureKey[]) {
    const view = deriveFeature(key, config);
    if (view.state !== 'missing') continue;
    items.push({ id: 'feature-' + key, label: FEATURE_COPY[key].label, detail: view.blocking ? `${view.missing}，无法保存` : `${view.missing}，本轮不会执行`, tone: view.blocking ? 'error' : 'warn', section: 'feature-' + key });
  }
  if (context.dirty) items.push({ id: 'dirty', label: '配置', detail: '有未保存修改，开始时会先保存', tone: 'info' });
  return items;
}
