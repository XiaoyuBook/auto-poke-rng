import { useSyncExternalStore, useRef, useCallback } from 'react';
import { errorText } from '../lib/frames';
import type { Preferences, Backend, UpdateCheck, PreviewFrame, VideoState } from '../contract/types';
import { type Toast, type AppState } from './types';

export const GAME_KEY = 'auto-poke.game';
/** 上次选择的游戏。读不到或不可用时回到珍钻复刻。 */
function savedGame(): AppState['ui']['game'] {
  try {
    return globalThis.localStorage?.getItem(GAME_KEY) === 'frlg' ? 'frlg' : 'bdsp';
  } catch {
    return 'bdsp';
  }
}

export const initial: AppState = {
  connected: false,
  sample: false,
  version: '',
  devices: { video: { status: 'disconnected' }, easycon: { status: 'disconnected' }, ports: [], cameras: [] },
  frame: null,
  overlay: {},
  logs: [],
  unseenWarn: 0,
  preflight: { hunt: [], tid: [] },
  task: null,
  recordsRevision: 0,
  recordsAdded: 0,
  delayEstimate: null,
  script: { status: 'idle', recording: 'off' },
  recordedSeq: 0,
  recorded: [],
  capture: null,
  captureResult: null,
  captureTestResult: null,
  acceptedCapture: null,
  lastSuccessfulSeed: null,
  captureWarning: null,
  deviceFault: null,
  captureLive: null,
  preferences: null,
  controllerKeyboard: null,
  controllerOutput: null,
  activity: { busy: false, mode: 'normal', blockers: [] },
  frlgStarting: false,
  frlgRun: null,
  frlgRuns: 0,
  frlgError: undefined, frlgProgress: null,
  frlgSession: 0,
  frlgDraft: null,
  staticProgress: {},
  staticBinding: null,
  nav: { page: 'hunt', seq: 0 },
  framing: null,
  huntDraft: null,
  seedDrafts: {},
  seedConfigs: [],
  saves: null,
  savesError: '',
  savesBusy: false,
  frlgSaves: null,
  frlgSound: null,
  frlgGames: [],
  frlgSavesError: '',
  frlgSavesBusy: false,
  session: 0,
  seedEdit: null,
  seedSaved: null,
  eyeSeed: null,
  fixRequest: null,
  ui: { videoOpen: false, popover: null, modal: null, pad: false, eyeInfo: false, record: false, hints: 'concise', game: savedGame(), runPage: false },
  toasts: [],
  update: null,
  notify: { enabled: false },
  keymap: null,
};

// ───────────────────────── Store ─────────────────────────
type Listener = () => void;
export let state: AppState = initial;
const listeners = new Set<Listener>();
const frameListeners = new Set<Listener>();
export let backend: Backend | null = null;
export let tauriPadBackend: Backend | null = null;
let toastId = 1;
// SPEC-15：配置草稿、画布和后端连接都能独立结束。单槽随本次框选、来源和分辨率失效。
export let eyeSnapshot: {
  seq: number;
  backend: Backend;
  video: VideoState;
  frame?: PreviewFrame;
} | undefined;

export function getState() {
  return state;
}
export function setState(fn: (s: AppState) => Partial<AppState> | AppState) {
  const previous = state;
  const patch = fn(previous);
  state = { ...previous, ...patch };
  if (eyeSnapshot && (state.framing?.seq !== eyeSnapshot.seq || !sameVideo(eyeSnapshot.video, state.devices.video))) {
    releaseEyeSnapshot(eyeSnapshot.seq);
  }
  // 同步读和画布共用一次提交。只更新帧时跳过其他选择器，换源、清帧、会话重置仍按完整快照通知。
  if (!Object.hasOwn(patch, 'frame') || Object.keys(patch).length !== 1) {
    for (const l of listeners) l();
  }
  if (state.frame !== previous.frame) {
    for (const l of frameListeners) l();
  }
}
function subscribe(l: Listener) {
  listeners.add(l);
  return () => listeners.delete(l);
}

function subscribeFrame(listener: Listener) {
  frameListeners.add(listener);
  return () => frameListeners.delete(listener);
}
const readFrame = () => state.frame;
const skipFrame = () => null;
const skipSubscription = () => () => {};

/** 读取当前预览帧。停用的监看栏返回空帧，重新启用时直接读取最新快照。 */
export function usePreviewFrame(enabled = true) {
  const read = enabled ? readFrame : skipFrame;
  return useSyncExternalStore(enabled ? subscribeFrame : skipSubscription, read, read);
}

export function useStore<T>(sel: (s: AppState) => T, eq: (a: T, b: T) => boolean = Object.is): T {
  const last = useRef<{ v: T } | null>(null);
  const get = useCallback(() => {
    const v = sel(state);
    if (last.current && eq(last.current.v, v)) return last.current.v;
    last.current = { v };
    return v;
  }, [sel, eq]);
  return useSyncExternalStore(subscribe, get, get);
}
export const shallow = <T extends object>(a: T, b: T) => {
  if (a === b) return true;
  const ka = Object.keys(a) as Array<keyof T>;
  if (ka.length !== Object.keys(b).length) return false;
  return ka.every((k) => Object.is(a[k], b[k]));
};

export function api(): Backend {
  if (!backend) throw new Error('backend not connected');
  return backend;
}

/** 返回当前已连接的后端实例（未连接时为 null），供页面在异步回执到达时核对后端身份（R.4）。 */
export function currentBackend(): Backend | null {
  return backend;
}

// ───────────────────────── 动作 ─────────────────────────
export function toast(text: string, tone: Toast['tone'] = 'info', ms = 3600, passive = false) {
  const id = toastId++;
  setState((s) => ({ toasts: [...s.toasts, { id, tone, text, passive }].slice(-4) }));
  setTimeout(() => setState((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })), ms);
}

export function setUi(patch: Partial<AppState['ui']>) {
  setState((s) => ({ ui: { ...s.ui, ...patch } }));
}

/** 保存界面偏好并同步到前端 store；保存成功返回 `true`，失败弹出提示并返回 `false`。 */
export async function savePreferences(patch: Partial<Preferences>): Promise<boolean> {
  try {
    const preferences = await api().request('prefs.save', patch);
    setState(() => ({ preferences }));
    return true;
  } catch (err) {
    toast(err instanceof Error ? err.message : String(err), 'error');
    return false;
  }
}

export function openLog(ctx?: AppState['ui']['logContext']) {
  setState((s) => ({ ui: { ...s.ui, modal: 'log', logContext: ctx, popover: null }, unseenWarn: 0 }));
}

function sameVideo(before: VideoState, video: VideoState) {
  // 同一 sourceId 内 WGC 允许变更原图尺寸，快照身份仍由来源代数和响应帧元数据确定。
  return video.status === 'connected' && before.sourceId === video.sourceId;
}

export function releaseSnapshot(source: Backend, frame: PreviewFrame) {
  const { snapshotId, frameId, sourceId } = frame;
  if (!snapshotId && (!sourceId || frameId === undefined)) throw new Error('抓拍回执缺少快照身份');
  const payload = snapshotId
    ? { snapshotId, frameId, sourceId }
    : { frameId, sourceId };
  void source.request('devices.releaseSnapshot', payload)
    .catch(error => toast(`眼睛快照释放失败：${errorText(error)}`, 'error'));
}

/** 卸载与关窗可先后发生。仅当前画布的第一次清理会向原连接归还快照。 */
export function releaseEyeSnapshot(seq: number) {
  if (eyeSnapshot?.seq !== seq) return;
  const { backend, frame } = eyeSnapshot;
  eyeSnapshot = undefined;
  if (frame) releaseSnapshot(backend, frame);
}

/** 手动检查的结果同步到入口标记：有新版时换成新结果，确认没有新版时撤下，查不到时保留原标记。 */
export function recordUpdateCheck(result: UpdateCheck) {
  if (result.hasUpdate) setState(() => ({ update: { result, announce: false } }));
  else if (!result.error) setState(() => ({ update: null }));
}

export function setBackend(value: Backend | null) {
  backend = value;
}

export function setPadBackend(value: Backend | null) {
  tauriPadBackend = value;
}

export function setEyeSnapshot(value: typeof eyeSnapshot) {
  eyeSnapshot = value;
}
