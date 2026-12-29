import { errorText } from './lib/frames';
import { appendLog, LOG_LIMIT } from './lib/logs';
import type { Backend, BackendEvent, Devices, Phase, VideoState } from './contract/types';
import { type Page, type TaskView, type AppState, type PageFix } from './store/types';
import {
  GAME_KEY, initial, state, backend, tauriPadBackend, eyeSnapshot, setState, api, toast, setUi,
  releaseEyeSnapshot, setBackend, setPadBackend,
} from './store/core';
import {
  resetSeedRequest, resetBdspSession, clearSeedTest, cancelPendingSeedTest, beginSeedEdit,
  stopSeedTest, taskStopping, acceptsRunProgress, isBlinkPhase,
} from './store/bdsp';
import { resetFrlgSession, frlgPreparing, reduceScriptState } from './store/frlg';

export {
  type FrlgRunInfo, type Page, type Nav, type TaskView, type SeedEdit, type Framing, type Toast,
  type StaticBinding, type AppState, type FrlgView,
} from './store/types';
export {
  getState, setState, usePreviewFrame, useStore, shallow, api, currentBackend, toast, setUi,
  savePreferences, openLog, releaseEyeSnapshot, recordUpdateCheck,
} from './store/core';
export {
  refreshSaves, saveSaves, refreshSeedConfigs, beginSeedEdit, updateSeedEdit, startSeedTest,
  stopSeedTest, hideSeedEditor, cancelSeedEdit, saveSeedEdit, openEyeCanvas, revertEyeTemplate,
  patchFraming, ownsEyeSnapshot, captureEyeSnapshot, captureEyeTemplate, preflightItems,
  taskStopping, stopTask, dismissTask, refreshCaptureState, etaNow, targetEtaNow, projectedAdv,
  pastTrigger, isBlinkPhase, missingRequired, setEyeSeed, clearEyeSeed, eyePreviewTarget,
  useEyePreview,
} from './store/bdsp';
export { frlgRunning, frlgPreparing, frlgView, refreshFrlgSaves, saveFrlgSaves, saveFrlgSound } from './store/frlg';

/** 收到开跑事件时任务已经跑了这么久，说明页面是中途接上的。 */
const RESUME_GAP_MS = 3000;
/** 接上后这段时间内到达的阶段事件是补发的，收件时刻不是真正的开始时刻。 */
const REPLAY_MS = 1000;
/** 结算当前阶段：累计到本轮，并记成最近一次。开始时刻未知时整个阶段记为未知，不能把接上之后的一小段当成全程。 */
function endPhase(t: TaskView): Pick<TaskView, 'phaseTimes' | 'lastPhaseTimes'> {
  const { phase, phaseSince, phaseTimes, lastPhaseTimes } = t;
  if (phase === 'idle' || phaseSince === undefined) return { phaseTimes, lastPhaseTimes };
  const before = phaseTimes?.[phase];
  if (phaseSince === null) return { phaseTimes: { ...phaseTimes, [phase]: null }, lastPhaseTimes };
  const took = Math.max(0, Date.now() - phaseSince);
  return { phaseTimes: { ...phaseTimes, [phase]: before === null ? null : (before ?? 0) + took }, lastPhaseTimes: { ...lastPhaseTimes, [phase]: took } };
}
/** 同一阶段重复上报（对话推进、续搜说明）时继续计时，换阶段时结算上一段。 */
function enterPhase(t: TaskView, phase: Phase): Partial<TaskView> {
  if (t.phase === phase && t.phaseSince !== undefined) return {};
  const replayed = t.resumedAt !== undefined && Date.now() - t.resumedAt < REPLAY_MS;
  return { ...endPhase(t), phaseSince: replayed ? null : Date.now() };
}

let navSeq = 1;
let fixSeq = 1;
let deviceRevision = 0;
let padClosedRevision = 0;

// 导航离开测种页时必须先取消试测，入口负责协调通用状态与珍钻操作。
/** 切换游戏并记住选择，跳到该游戏的第一个页面。 */
export function switchGame(game: AppState['ui']['game'], firstPage: Page) {
  try {
    globalThis.localStorage?.setItem(GAME_KEY, game);
  } catch {
    // 无法持久化时仍切换本次会话。
  }
  // 眼睛预览只属于珍钻复刻：离开时撤下选中的 Seed 配置。存档窗按游戏显示各自的存档，切换时关闭。
  setState((s) => ({
    eyeSeed: game === 'bdsp' ? s.eyeSeed : null,
    ui: { ...s.ui, game, popover: null, modal: s.ui.modal === 'saves' ? null : s.ui.modal },
  }));
  navigate(firstPage);
}

export function navigate(page: Page, params?: Record<string, any>) {
  const leaving = page !== state.nav.page;
  if (leaving && state.seedEdit) {
    stopSeedTest();
    void api().request('config.previewRoi', { clear: true }).catch(() => {});
  }
  setState((s) => ({ nav: { page, params, seq: navSeq++ }, ui: { ...s.ui, popover: null }, framing: leaving ? null : s.framing, seedEdit: leaving ? null : s.seedEdit }));
}

export async function refreshDevices(captureApi?: VideoState['api']) {
  const revision = deviceRevision;
  const devices = await api().request('devices.list', { api: captureApi });
  if (deviceRevision === revision) setState((s) => updateDevices(s, devices));
  return devices;
}

export async function syncControllerKeyboard(enabled?: boolean | 'toggle') {
  const source = api();
  const previous = state.controllerKeyboard;
  const keyboard = enabled === undefined
    ? await source.request('controller.getKeyboard', {})
    : enabled === 'toggle'
      ? await source.request('controller.toggleKeyboard', {})
      : await source.request('controller.setKeyboard', { enabled });
  // A takeover broadcast can arrive before an earlier IPC reply.
  if (backend === source && state.controllerKeyboard === previous) {
    setState(() => ({ controllerKeyboard: keyboard }));
  }
}

export function takeRecordedLines() {
  const lines = state.recorded;
  if (lines.length) setState(() => ({ recorded: [] }));
  return lines;
}

export function controllerOccupied(s: AppState) {
  return (s.task !== null && s.task.status !== 'stopped')
    || ['running', 'paused', 'pausing', 'stopping'].includes(s.script.status)
    || !!s.devices.easycon.busyBy;
}

/** 控制器被占用或火红叶绿正在准备时不能切换游戏，否则会卸载唯一的停止入口（FR-34）。 */
export function gameSwitchLocked(s: AppState) {
  return controllerOccupied(s) || frlgPreparing(s);
}

export function closeVirtualPad() {
  if (!state.ui.pad) return;
  setUi({ pad: false });
  void api().request('controller.closeGamepad', {}).catch((err: unknown) => toast(errorText(err), 'error'));
}

async function showVirtualPad(enable: boolean) {
  const source = api();
  if (tauriPadBackend === source) {
    // Tauri 由原生钩子接管映射键，主窗直接提交开窗意图。
    const previous = state.controllerKeyboard;
    const closedRevision = padClosedRevision;
    const result = await source.request('controller.openGamepad', { enableKeyboard: enable });
    if (!result.open) throw new Error('虚拟手柄未能打开。');
    // 用户可在浮窗刚显示时按 Esc；关闭事件优先于此前发出的开窗回执。
    if (tauriPadBackend === source && padClosedRevision === closedRevision) {
      setState(s => ({ ui: { ...s.ui, pad: true },
        // 开窗期间可能收到任务接管广播，以较新的状态为准。
        controllerKeyboard: s.controllerKeyboard === previous ? result.keyboard ?? previous : s.controllerKeyboard,
      }));
    }
    return;
  }
  // Electron 和网页样例的开窗回执不包含接管结果，沿用它们的两步协议。
  const wasOpen = state.ui.pad;
  if (state.devices.easycon.status !== 'connected') {
    if (enable) setUi({ pad: true });
    return;
  }
  let opened = false;
  try {
    const result = await source.request('controller.openGamepad', {});
    if (!result.open) throw new Error('虚拟手柄未能打开。');
    opened = true;
    if (backend !== source) return;
    const keyboard = result.keyboard ?? state.controllerKeyboard;
    if (enable && state.devices.easycon.status === 'connected' && !controllerOccupied(state)
      && keyboard?.available !== false && !keyboard?.enabled) {
      await syncControllerKeyboard(true);
    }
    if (backend === source) setUi({ pad: true });
  } catch (error) {
    if (backend !== source) return;
    setUi({ pad: wasOpen });
    if (opened && !wasOpen) await source.request('controller.closeGamepad', {}).catch(() => {});
    throw error;
  }
}

export function openVirtualPad() {
  return showVirtualPad(true).catch((err: unknown) => toast(errorText(err), 'error'));
}

// 自动显示仅创建窗口，保留原有键盘接管状态。
export function showRecordingPad() {
  return showVirtualPad(false);
}

export function toggleVirtualPad() {
  if (state.ui.pad) closeVirtualPad();
  else openVirtualPad();
}

export function handleVirtualPadShortcut(event: KeyboardEvent) {
  const { ui, framing } = state;
  if (event.key !== 'Escape' || event.altKey || event.metaKey || event.shiftKey || event.isComposing) return false;
  if (!ui.pad) return false;
  if (event.ctrlKey) {
    event.preventDefault();
    if (!event.repeat) closeVirtualPad();
    return true;
  }
  if (controllerOccupied(state)) {
    // SPEC-LOCK：流程占用手柄时 Esc 只关浮窗，不停止、不暂停运行。与桌面宿主相同，先于弹窗处理。
    event.preventDefault();
    if (!event.repeat) closeVirtualPad();
    return true;
  }
  if (ui.modal || ui.popover || framing || event.defaultPrevented) return false;
  event.preventDefault();
  if (!event.repeat && state.devices.easycon.status === 'connected' && state.controllerKeyboard?.available) {
    void syncControllerKeyboard('toggle').catch((err: unknown) => toast(errorText(err), 'error'));
  }
  return true;
}

/** 处理启动检查的「补齐」，itemId 为可选的预检项标识，决定打开哪个配置槽。 */
export function requestFix(action: PageFix, itemId?: string) {
  if (action.kind === 'connectVideo') return setUi({ popover: 'video' });
  if (action.kind === 'connectEasyCon') return setUi({ popover: 'easycon' });
  if (action.kind === 'openOcr') return navigate('ocr', { region: action.region });
  // SPEC-03: 过场预检项打开自己的编辑卡，避免保存回执写入普通测种槽。
  if (action.kind === 'editSeedConfig') return beginSeedEdit('edit', action.configId,
    itemId === 'transitionConfig' ? 'hunt.transition' : `${state.nav.page}.seed`);
  setState(() => ({ fixRequest: { action, seq: fixSeq++ } }));
}
export function clearFix() {
  setState(() => ({ fixRequest: null }));
}

// ───────────────────────── 事件归约 ─────────────────────────
function updateDevices(s: AppState, devices: Devices): Partial<AppState> {
  const { video, easycon } = devices;
  const prior = s.devices.video;
  const newVideo = video.status !== 'connected' || video.device !== prior.device || video.api !== prior.api
    || (video.sourceId !== undefined && video.sourceId !== s.frame?.sourceId);
  return {
    devices,
    ...(easycon.status === 'connected' ? {} : { controllerOutput: null }),
    ...(newVideo ? { frame: null, overlay: {} } : {}),
    ...(easycon.status === 'connected' || !s.ui.pad ? {} : { ui: { ...s.ui, pad: false } }),
  };
}

// SPEC-LOOP：归档和广播分两步完成，迟到的时间轴、行表和换轮事件不能把已清理的记录带回来。
function roundCleared(task: TaskView, round: number) {
  return round === task.historyClearedRound || (task.historyClearedThrough !== undefined && round <= task.historyClearedThrough);
}

function reduce(s: AppState, e: BackendEvent): Partial<AppState> {
  switch (e.type) {
    case 'sync.reset':
      deviceRevision++;
      padClosedRevision++;
      resetSeedRequest();
      return {
        ...initial, session: s.session + 1, nav: s.nav, toasts: s.toasts, huntDraft: s.huntDraft, seedDrafts: s.seedDrafts,
        frlgSession: s.frlgSession + 1,
        frlgDraft: s.frlgDraft && { ...s.frlgDraft, plan: null },
        // 页面还开着，它登记的测种配置照旧，列表读回来后预览自动续上。
        eyeSeed: s.eyeSeed,
        ui: { ...s.ui, pad: false }, recordsRevision: s.recordsRevision + 1,
        recordedSeq: s.recordedSeq + 1, logSettings: undefined,
      };
    case 'log.reset':
      return { logs: e.entries.slice(-LOG_LIMIT), unseenWarn: 0 };
    case 'hello':
      return { connected: true, sample: e.sample, version: e.version, runtimeError: e.runtimeError };
    case 'devices':
    case 'device.status':
      deviceRevision++;
      return updateDevices(s, e.devices);
    case 'prefs.changed':
      return { preferences: e.preferences };
    case 'controller.keyboard':
      return { controllerKeyboard: e.state };
    case 'controller.gamepadClosed':
      padClosedRevision++;
      return s.ui.pad ? { ui: { ...s.ui, pad: false } } : {};
    case 'controller.output':
      return { controllerOutput: { buttons: e.buttons, sticks: e.sticks } };
    case 'app.activity':
      return { activity: e.activity };
    case 'logs.settings':
      return { logSettings: e.settings };
    case 'frame.clear':
      return { frame: null, overlay: {} };
    case 'frame':
      if (s.devices.video.sourceId && e.frame.sourceId !== s.devices.video.sourceId) return {};
      return { frame: e.frame };
    case 'overlay':
      return { overlay: e.overlay };
    case 'log': {
      const logs = appendLog(s.logs, e.entry);
      const warn = e.entry.level === 'warn' || e.entry.level === 'error';
      return { logs, unseenWarn: warn && s.ui.modal !== 'log' ? s.unseenWarn + 1 : s.unseenWarn };
    }
    case 'preflight':
      return { preflight: { ...s.preflight, [e.task === 'starter' ? 'hunt' : e.task]: e.items } };
    case 'run.preparing':
    case 'run.started':
      if (s.task?.runId === e.runId && (taskStopping(s.task) || s.task.status === 'stopped')) {
        // SPEC-LOCK、SPEC-LOOP：取消准备与真实开跑可能交错。只更新失败后应恢复的状态，保持停止中，保留已到的轮次和进度。
        const t = s.task;
        if (e.type !== 'run.started' || t.pendingStop?.resume !== 'preparing') return {};
        return { task: { ...t, pendingStop: { ...t.pendingStop, resume: 'running' }, startedAt: e.startedAt, round: Math.max(1, t.round) } };
      }
      return {
        // SPEC-09: 新任务按本次配置起步，不能带入上一次运行的旧估算。
        delayEstimate: s.task?.runId === e.runId ? s.delayEstimate : null,
        task: {
          // SPEC-09：同一次准备转为运行时保留早到的批量更新，新任务从空缓存开始。
          pendingDelayEstimates: s.task?.runId === e.runId ? s.task.pendingDelayEstimates : undefined,
          runId: e.runId, kind: e.kind, startPoint: e.startPoint, loop: e.loop, startedAt: e.startedAt, status: e.type === 'run.preparing' ? 'preparing' : 'running',
          round: e.type === 'run.preparing' ? 0 : 1, phase: 'idle', phaseLabel: '准备中', timeline: [], history: [],
          resumedAt: Date.now() - e.startedAt > RESUME_GAP_MS ? Date.now() : undefined,
        },
      };
    case 'round.started': {
      const t = s.task;
      if (!t || t.runId !== e.summary.runId) return {};
      const previous = t.summary;
      const archivePrevious = previous && previous.round !== e.summary.round && !roundCleared(t, previous.round);
      const history = archivePrevious ? [...t.history.filter((h) => h.round !== previous.round), previous] : t.history;
      // SPEC-09：新一轮只切掉冻结时已纳入的旧估算，保留冻结之后、摘要之前
      // 已送达的新值。同轮重复摘要不清除；旧版无修订号时维持原行为。
      const newRound = previous?.round !== e.summary.round;
      const { species, delayRevision } = e.summary.frozen;
      const estimate = t.pendingDelayEstimates?.[species] ?? s.delayEstimate;
      const newer = delayRevision !== undefined && estimate?.delayRevision !== undefined && estimate.delayRevision > delayRevision;
      return {
        ...(newRound && { delayEstimate: newer ? estimate : null }),
        task: { ...t, pendingDelayEstimates: undefined, round: e.summary.round, summary: e.summary, timeline: [], locked: undefined, searchSnapshot: undefined, capturedSeed: undefined, searchFrom: undefined, researched: false, progress: undefined, capture: undefined, naming: undefined, tidMatches: undefined, history,
          ...(newRound && { phaseSince: undefined, phaseTimes: undefined, lastPhaseTimes: endPhase(t).lastPhaseTimes }) },
      };
    }
    case 'round.updated': {
      const t = s.task;
      if (!t || t.runId !== e.summary.runId) return {};
      if (t.summary?.round === e.summary.round) return { task: { ...t, summary: e.summary } };
      return { task: { ...t, history: t.history.map((h) => (h.round === e.summary.round ? e.summary : h)) } };
    }
    case 'records.cleared': {
      const recordsRevision = s.recordsRevision + 1;
      const task = s.task;
      if (!task || (e.runId && e.runId !== task.runId) || (e.throughRound === undefined && e.round === undefined)) return { recordsRevision };
      // SPEC-24/SPEC-LOOP：账本只会删除已结束的轮次。清理可能先于停机回执，按实际删除范围卸载行表，保留取名结果和报告。
      const deleted = (round: number) => round === e.round || (e.throughRound !== undefined && round <= e.throughRound);
      return { recordsRevision, task: { ...task,
        ...(e.throughRound !== undefined && { historyClearedThrough: Math.max(e.throughRound, task.historyClearedThrough ?? 0) }),
        ...(e.round === task.round && { historyClearedRound: task.round }),
        ...(task.kind === 'tid' && deleted(task.round) && { tidMatches: undefined }),
        history: task.history.filter((summary) => !deleted(summary.round)),
        timeline: task.timeline.filter((entry) => !deleted(entry.round)),
      } };
    }
    case 'records.added':
      return { recordsAdded: s.recordsAdded + 1 };
    case 'phase': {
      const t = s.task;
      if (!t || t.runId !== e.runId) return {};
      // 仅同眨眼阶段重复刷新 phase 时保留进度；跨阶段切换立即清空，防止旧眨次串位到下一阶段。
      return { task: { ...t, phase: e.phase, phaseLabel: e.label, attempt: e.attempt, of: e.of, ...enterPhase(t, e.phase), capture: e.phase === t.phase && isBlinkPhase(e.phase) ? t.capture : undefined,
        ...(e.phase === 'search' && { searchFrom: t.searchSnapshot?.snapshotId }), ...((e.phase === 'capture' || e.phase === 'reseed') && { capturedSeed: undefined }) } };
    }
    case 'progress': {
      const t = s.task;
      if (!t || t.runId !== e.progress.runId || t.round !== e.progress.round || !acceptsRunProgress(t)) return {};
      const prev = t.progress;
      const waitStartAdv = prev && prev.round === e.progress.round && prev.targetAdv === e.progress.targetAdv ? prev.waitStartAdv : e.progress.currentAdv;
      // SPEC-03/14：保留快照和增量的原始采样时刻与 Adv，收件后用本页单调时间插值。
      return { task: { ...t, progress: { ...e.progress, receivedAt: Date.now(), receivedMonoMs: performance.now(), waitStartAdv } } };
    }
    case 'progress.clear': {
      const t = s.task;
      if (!t || (e.runId !== '*' && t.runId !== e.runId)) return {};
      return { task: { ...t, progress: undefined } };
    }
    case 'timeline': {
      const t = s.task;
      if (!t || t.runId !== e.item.runId || t.round !== e.item.round || roundCleared(t, e.item.round)) return {};
      return { task: { ...t, timeline: [...t.timeline, e.item] } };
    }
    case 'search.snapshot': {
      const t = s.task;
      const snapshot = e.snapshot;
      if (!t || t.runId !== snapshot.runId || t.round !== snapshot.round) return {};
      const changedSnapshot = t.searchSnapshot?.snapshotId !== snapshot.snapshotId;
      return { task: { ...t, searchSnapshot: snapshot, ...(changedSnapshot && { locked: undefined, researched: false }) } };
    }
    case 'target.cleared': {
      const t = s.task;
      if (!t || t.runId !== e.runId || t.round !== e.round) return {};
      // 本轮已写结束时间时，这是停机收尾的清除，只停掉进度。锁定的个体留给停机报告旁的「本轮锁定的目标」和「本次运行」。
      if (t.summary?.endedAt !== undefined) return { task: { ...t, progress: undefined } };
      return { task: { ...t, locked: undefined, researched: false, progress: undefined,
        summary: t.summary && { ...t.summary, lockedAdv: undefined } } };
    }
    case 'target.locked': {
      const t = s.task;
      if (!t || t.runId !== e.runId) return {};
      if (t.round !== e.round || (e.snapshotId && e.snapshotId !== t.searchSnapshot?.snapshotId)) return {};
      return { task: { ...t, locked: e.candidate, researched: e.researched } };
    }
    case 'naming.result': {
      const t = s.task;
      if (!t || t.runId !== e.result.runId || t.round !== e.result.round || t.status === 'stopped') return {};
      return { task: { ...t, naming: e.result } };
    }
    case 'tid.rows': {
      const t = s.task;
      if (!t || t.runId !== e.runId || t.round !== e.round || t.status === 'stopped' || roundCleared(t, e.round)) return {};
      return { task: { ...t, tidMatches: e.matches } };
    }
    case 'run.releasing':
    case 'run.stopping': {
      const t = s.task;
      if (!t || t.runId !== e.runId || t.status === 'stopped') return {};
      // SPEC-LOCK：任一停机回执都会使本地请求失效，此后不再接收倒计时和眨眼进度。
      const releasing = e.type === 'run.releasing' || t.status === 'releasing' || acceptsRunProgress(t);
      return { task: { ...t, status: releasing ? 'releasing' : 'cancelling', pendingStop: undefined, stopRequestedAt: t.stopRequestedAt ?? Date.now() } };
    }
    case 'run.stopped': {
      const t = s.task;
      // SPEC-06: 准备阶段（第 0 轮）可能没有本地任务，设备故障也必须全局显示。
      const fault = e.report.code === 'deviceLost' ? { deviceFault: e.report } : {};
      if (!t || t.runId !== e.report.runId) return fault;
      return { ...fault, task: { ...t, status: 'stopped', pendingStop: undefined, report: e.report, progress: undefined, phase: 'idle', ...endPhase(t), phaseSince: undefined } };
    }
    case 'capture.progress': {
      const capture = { done: e.done, total: e.total, mode: e.mode, test: e.test };
      const t = s.task;
      if (e.runId !== undefined) {
        if (!t || !acceptsRunProgress(t) || e.runId !== t.runId || e.round !== t.round) return {};
        return { task: { ...t, capture } };
      }
      if (s.sample && t && acceptsRunProgress(t) && isBlinkPhase(t.phase)) return { task: { ...t, capture } };
      return { capture, ...(s.capture ? {} : { captureWarning: null }) };
    }
    case 'capture.warning':
      // SPEC-18: 保活失败只告警，继续采样，原文也由后端写入日志。
      return { captureWarning: e };
    case 'capture.lastSuccessfulSeed': {
      // SPEC-15: 自动流程和试测回填共用结果，但不会改动手动走表锚点。
      const t = s.task, { seed0, seed1, source } = e.lastSuccessfulSeed;
      const mine = t && acceptsRunProgress(t) && source === t.kind && (t.phase === 'capture' || t.phase === 'reseed');
      return { lastSuccessfulSeed: e.lastSuccessfulSeed, ...(mine && { task: { ...t, capturedSeed: seed0 + seed1 } }) };
    }
    case 'capture.result': {
      const result = { ...e, at: Date.now() };
      if (e.test) return { captureTestResult: result, capture: null };
      const accepted = e.ok && e.seed0 && e.seed1 && e.mode && e.measuredAt !== undefined
        ? { mode: e.mode, seed0: e.seed0, seed1: e.seed1, adv: e.adv ?? 0, measuredAt: e.measuredAt }
        : null;
      return { captureResult: result, capture: null, ...(accepted ? { acceptedCapture: accepted } : {}) };
    }
    case 'capture.live':
      return { captureLive: e };
    case 'script.state':
      return reduceScriptState(s, e);
    case 'script.recorded':
      return { recorded: [...s.recorded, ...e.lines], recordedSeq: s.recordedSeq + 1 };
    case 'static.progress': {
      const prev = s.staticProgress[e.jobId];
      // R.4：同一作业进入终态后忽略迟到的进行中进度，进行中也不允许已推算帧数倒退。
      if (prev?.done && !e.done) return {};
      if (prev && !prev.done && !e.done && e.scanned < prev.scanned) return {};
      return { staticProgress: { ...s.staticProgress, [e.jobId]: e } };
    }
    case 'delay.estimate': {
      // SPEC-08/09: 另一窗口更新不同样本桶时，保留当前轮已经收到的下轮估算。旧事件沿用任务模式。
      const task = s.task;
      if (!task || task.kind === 'tid') return {};
      const starter = task.kind === 'starter';
      const species = task.summary?.frozen.species;
      if ((e.starter ?? starter) !== starter || (species != null && e.species !== species)) return {};
      // SPEC-09：同一提交修订内仍允许接收新的描述，旧修订不能在冻结或新估算后倒灌。
      const frozen = task.summary?.frozen.delayRevision;
      const previous = task.pendingDelayEstimates?.[e.species] ?? s.delayEstimate;
      const seen = previous?.species === e.species && previous.starter === starter ? previous.delayRevision : undefined;
      if (e.delayRevision !== undefined &&
          ((frozen !== undefined && e.delayRevision <= frozen) || (seen !== undefined && e.delayRevision < seen))) return {};
      const estimate = { species: e.species, starter, nextEstimate: e.nextEstimate, reason: e.reason, delayRevision: e.delayRevision };
      // SPEC-09：首轮摘要前无法判断当前物种，另一物种的广播不能挤掉它的更新。
      if (!task.summary) return { task: { ...task, pendingDelayEstimates: { ...task.pendingDelayEstimates, [e.species]: estimate } } };
      return { delayEstimate: estimate };
    }
    case 'app.updateAvailable':
      return { update: { result: e.result, announce: e.announce } };
    case 'notice':
      setTimeout(() => toast(e.text, e.tone));
      return {};
  }
  return {};
}

export function connectBackend(b: Backend, { mainTauriWindow = false } = {}) {
  const switched = backend !== b;
  // R.4：先更新全局后端引用再通知订阅者，避免 disconnect() 后立刻 connectBackend(B) 时同步订阅者读到空后端。
  setBackend(b);
  setPadBackend(mainTauriWindow ? b : null);
  if (switched) {
    // SPEC-9C：同一宿主重连可以重新核对草稿；切换样例或换宿主不能把旧窗口的编辑带入另一份配置。
    // SPEC-32：存档和测种配置都属于后端。换宿主或样例后重新读取，旧后端迟到的结果不再写入。
    resetBdspSession();
    resetFrlgSession();
    // R.1/R.4：切换后端时即使新后端尚未发出 sync.reset（如 Tauri 首帧快照），也须递增会话代次并清空旧日志、火叶与定点读模型，
    // 防止旧连接日志/进度残留或让旧后端在途回执写入新连接。
    setState((s) => ({
      ...(s.huntDraft || Object.keys(s.seedDrafts).length ? { huntDraft: null, seedDrafts: {} } : {}),
      ...(s.saves || s.savesError || s.savesBusy ? { saves: null, savesError: '', savesBusy: false } : {}),
      ...(s.frlgSaves || s.frlgSavesError || s.frlgSavesBusy ? { frlgSaves: null, frlgSound: null, frlgSavesError: '', frlgSavesBusy: false } : {}),
      session: s.session + 1,
      logs: [],
      unseenWarn: 0,
      frlgSession: s.frlgSession + 1,
      frlgDraft: null,
      frlgStarting: false,
      frlgRun: null,
      frlgRuns: 0,
      frlgError: undefined,
      frlgProgress: null,
      staticProgress: {},
      staticBinding: null,
    }));
  }
  const stopBackend = b.subscribe((e) => {
    // R.4：已被新连接替换的旧后端若仍在推事件，直接丢弃，避免污染当前连接的作业进度与状态。
    if (backend !== b) return;
    // SPEC-15/18：终态或会话重建让旧启动回执失效。若进度先抵达，立即兑现编辑器卸载时的取消请求。
    if (e.type === 'sync.reset' || (e.type === 'capture.result' && e.test)) clearSeedTest();
    setState((s) => reduce(s, e));
    if (e.type === 'capture.progress' && e.test) cancelPendingSeedTest();
  });
  return () => {
    stopBackend();
    if (eyeSnapshot?.backend === b) releaseEyeSnapshot(eyeSnapshot.seq);
    // 断开后清除全局后端引用并推进会话代次，清理火叶与定点缓存，避免旧连接在途回调或重连窗口回退旧会话（R.1/R.4）。
    if (backend === b) {
      setBackend(null);
      clearSeedTest();
      setState((s) => ({ session: s.session + 1, frlgProgress: null, staticProgress: {}, staticBinding: null }));
    }
    if (tauriPadBackend === b) {
      setPadBackend(null);
      padClosedRevision++;
    }
  };
}
