import { errorText } from '../lib/frames';
import type { BackendEvent, FrlgSaves } from '../contract/types';
import { defaultFrlgSaves, normalizeFrlgSaves } from '../lib/frlg-saves';
import { type AppState, type FrlgView } from './types';
import { state, backend, setState, api } from './core';

let frlgSavesRequest: Promise<FrlgSaves> | null = null;
let frlgSavesSaveSeq = 0;
let frlgSoundSeq = 0;

// 换后端时作废火叶存档和声音设置的在途回执。
export function resetFrlgSession() {
  frlgSavesRequest = null;
  frlgSavesSaveSeq++;
  frlgSoundSeq++;
}

/** 火红叶绿流程正在运行。网关只对这类脚本上报 canPause=false（流程按毫秒定 Seed），据此和脚本页启动的普通脚本区分。 */
export function frlgRunning(s: Pick<AppState, 'script'>) {
  return s.script.canPause === false && s.script.status !== 'idle' && s.script.status !== 'error';
}

/** 火红叶绿正在准备或交接（后端准备期，或本窗口刚发出启动请求）。 */
export function frlgPreparing(s: AppState) {
  return s.frlgStarting || s.activity.blockers.some((item) => item.kind === 'script' && item.stage === 'preparing');
}

export function frlgView(s: AppState): FrlgView {
  if (frlgRunning(s)) return 'running';
  if (frlgPreparing(s)) return 'starting';
  const run = s.frlgRun, busy = s.script.status !== 'idle' && s.script.status !== 'error';
  // 别的脚本占着手柄时，停止按钮在配置那一幕，不能停在上次的结果上。
  if (busy || !run || run.closed || s.frlgRuns > run.no) return 'config';
  // 启动已成功、运行事件还没到时仍算准备中；跑起来过、现在不在跑，就是结束了。
  return s.frlgRuns < run.no ? 'starting' : 'ended';
}

// ───────────── 玩家存档：火红叶绿 ─────────────
/**
 * 读取火红叶绿存档与支持的游戏键。并发调用共用一次请求。设置里没有存档时用上次请求推出缺省存档，
 * 不写盘；读取失败时记录原因供侧栏提示重试。
 */
export function refreshFrlgSaves() {
  if (frlgSavesRequest) return frlgSavesRequest;
  const from = api(), soundSeq = frlgSoundSeq;
  const pending: Promise<FrlgSaves> = Promise.all([from.request('frlg.settings', {}), from.request('frlg.options', {})]).then(([settings, options]) => {
    const saves = settings.saves ?? defaultFrlgSaves(settings.request, options.games);
    if (backend === from) setState((s) => ({
      frlgSaves: saves, frlgGames: options.games, frlgSavesError: '',
      // 旧设置没有这一项，等于没有选（SPEC-FRLG）。读取期间已经改选的以改选的为准。
      frlgSound: soundSeq === frlgSoundSeq ? settings.options?.soundDevice ?? '' : s.frlgSound,
    }));
    return saves;
  }, (error: unknown) => {
    if (backend === from) setState(() => ({ frlgSavesError: errorText(error) }));
    throw error;
  }).finally(() => { if (frlgSavesRequest === pending) frlgSavesRequest = null; });
  frlgSavesRequest = pending;
  return pending;
}
/** 提交整份火红叶绿存档列表。后端校验通过才替换，失败时保留原列表并抛出原因。 */
export async function saveFrlgSaves(next: FrlgSaves) {
  if (state.frlgSavesBusy) throw new Error('上次修改尚在保存，请稍候再试。');
  const from = api();
  const seq = ++frlgSavesSaveSeq;
  const saves = normalizeFrlgSaves(next);
  setState(() => ({ frlgSavesBusy: true }));
  try {
    await from.request('frlg.saveSettings', { settings: { saves } });
    if (backend === from) setState(() => ({ frlgSaves: saves, frlgSavesError: '' }));
    return saves;
  } finally {
    if (seq === frlgSavesSaveSeq) setState(() => ({ frlgSavesBusy: false }));
  }
}

/** 改选判闪用的录音设备，空串为不选。只提交这一项，其他设置由后端保留；失败时保留原来的选择并抛出原因。 */
export async function saveFrlgSound(soundDevice: string) {
  const from = api();
  await from.request('frlg.saveSettings', { settings: { options: { soundDevice } } });
  if (backend !== from) return;
  frlgSoundSeq++;
  setState(() => ({ frlgSound: soundDevice }));
}

export function reduceScriptState(s: AppState, e: Extract<BackendEvent, { type: 'script.state' }>): Partial<AppState> {
  const flow = frlgRunning({ script: e.state }), was = frlgRunning(s), run = s.frlgRun;
  return {
    script: e.state,
    // 运行事件与启动回执走不同通道，谁先到都可能，还可能一启动就结束。记下跑起来过几次，页面据此分清还没开始和已经结束（R.4）。
    ...(flow && !was && { frlgRuns: s.frlgRuns + 1, frlgError: undefined }),
    // 停下以后的状态分不出是哪种脚本。在它停下的这一刻把出错原因记到火叶名下，之后脚本页的脚本出错不会算到它头上。
    ...(was && !flow && { frlgError: e.state.error }),
    // 后端只在玩家点停止时报「停止中」，结束后靠它区分是自己停的还是脚本停的。
    ...(flow && e.state.status === 'stopping' && run && !run.stopped && { frlgRun: { ...run, stopped: true } }),
  };
}
