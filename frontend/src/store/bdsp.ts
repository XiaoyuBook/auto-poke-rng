import { useEffect } from 'react';
import { errorText, frameError, frameIdentity } from '../lib/frames';
import type { PreflightResult, Phase, PreflightItem, PreviewFrame, Rect, SeedConfig, TrainerSaves } from '../contract/types';
import { type TaskView, type SeedEdit, type Framing, type AppState } from './types';
import {
  state, backend, eyeSnapshot, getState, setState, useStore, api, toast, releaseSnapshot,
  releaseEyeSnapshot, setEyeSnapshot,
} from './core';

let framingSeq = 1;
let seedEditSeq = 1;
/** 正在进行的模板截取。同一张定格图上的同一个框只截一次。 */
let eyeCapture: { shot: PreviewFrame; rect: Rect; done: Promise<boolean> } | undefined;
let seedConfigRequest: Promise<SeedConfig[]> | null = null;
let savesRequest: Promise<TrainerSaves> | null = null;
/** 当前存档提交的序号；换后端或新提交后，旧提交结束时不再改动只读状态。 */
let savesSaveSeq = 0;
// SPEC-15/18：试测由整个窗口共享，编辑卡可能在启动 IPC 返回前卸载。用对象身份区分连续两次试测。
let seedTest: { accepted: boolean; cancelled: boolean; stopping: boolean } | null = null;

// SPEC-32：同宿主重建只作废测种读取，换后端还要隔离存档请求和保存回执。
export function resetSeedRequest() {
  seedConfigRequest = null;
}

export function resetBdspSession() {
  resetSeedRequest();
  savesRequest = null;
  savesSaveSeq++;
}

export function clearSeedTest() {
  seedTest = null;
}

export function cancelPendingSeedTest() {
  if (seedTest?.cancelled) stopSeedTest();
}

// ───────────── 玩家存档：BDSP 页面共用 ─────────────
/** 读取存档列表。并发调用共用一次请求，失败时记录原因供页面提示重试。 */
export function refreshSaves() {
  if (savesRequest) return savesRequest;
  const from = api();
  const pending: Promise<TrainerSaves> = from.request('saves.get', {}).then((saves) => {
    if (backend === from) setState(() => ({ saves, savesError: '' }));
    return saves;
  }, (error: unknown) => {
    if (backend === from) setState(() => ({ savesError: errorText(error) }));
    throw error;
  }).finally(() => { if (savesRequest === pending) savesRequest = null; });
  savesRequest = pending;
  return pending;
}
/** 提交整份存档列表。后端校验通过才替换，失败时保留原列表并抛出原因。 */
export async function saveSaves(next: TrainerSaves) {
  if (state.savesBusy) throw new Error('上次修改尚在保存，请稍候再试。');
  const from = api();
  const seq = ++savesSaveSeq;
  setState(() => ({ savesBusy: true }));
  try {
    const saves = await from.request('saves.save', { saves: next });
    if (backend === from) setState(() => ({ saves, savesError: '' }));
    return saves;
  } finally {
    if (seq === savesSaveSeq) setState(() => ({ savesBusy: false }));
  }
}

// ───────────── Seed 配置：共享列表、编辑草稿、眼睛画布 ─────────────
/** 读取测种配置列表。并发调用共用一次请求；会话重建或换了后端后，旧请求的结果不再写入。 */
export function refreshSeedConfigs() {
  if (seedConfigRequest) return seedConfigRequest;
  const from = api(), session = state.session;
  const pending: Promise<SeedConfig[]> = from.request('config.listSeed', {}).then((list) => {
    if (backend === from && state.session === session) setState(() => ({ seedConfigs: list }));
    return list;
  }).finally(() => { if (seedConfigRequest === pending) seedConfigRequest = null; });
  seedConfigRequest = pending;
  return pending;
}

function copyName(id: string, list: SeedConfig[]) {
  const stem = id.replace(/\.json$/i, '').replace(/_copy\d*$/, '');
  for (let i = 1; ; i++) {
    const n = `${stem}_copy${i === 1 ? '' : i}.json`;
    if (!list.some((c) => c.id === n)) return n;
  }
}

/** 打开配置编辑。新建时以 baseId 的当前值为蓝本。页面上改过、还没保存的参数一起带进弹窗，从哪个入口打开都一样。 */
export async function beginSeedEdit(mode: 'create' | 'edit', baseId: string, scope?: string) {
  const list = state.seedConfigs.length ? state.seedConfigs : await refreshSeedConfigs();
  const base = list.find((c) => c.id === baseId);
  if (!base) return toast(`配置文件「${baseId}」不存在`, 'error');
  if (mode === 'create' && base.locked?.length) return toast('御三家专用配置不可用作新配置的蓝本', 'warn');
  const cfg: SeedConfig = structuredClone({ ...base, ...state.seedDrafts[baseId] });
  if (mode === 'create') {
    cfg.id = copyName(base.id, list);
    cfg.usedBy = [];
  }
  setState((s) => ({ seedEdit: { mode, baseId, cfg, opened: cfg, template: null, page: s.nav.page, scope: scope ?? `${s.nav.page}.seed`, seq: seedEditSeq++ }, framing: null }));
}
export function updateSeedEdit(patch: Partial<SeedConfig>) {
  setState((s) => ({ seedEdit: s.seedEdit && { ...s.seedEdit, cfg: { ...s.seedEdit.cfg, ...patch } } }));
}

/** 用已保存的配置开始试测。过场校正使用最近成功的 Seed，启动失败释放本次标记并向编辑器抛出原因。 */
export async function startSeedTest(config: SeedConfig) {
  const recent = state.lastSuccessfulSeed;
  if (seedTest || state.capture || (config.kind === 'transition' && !recent)) return;
  const test = { accepted: false, cancelled: false, stopping: false };
  seedTest = test;
  try {
    if (config.kind === 'transition' && recent) {
      await api().request('capture.correct', { configId: config.id, seed0: recent.seed0, seed1: recent.seed1, test: true });
    } else {
      await api().request('capture.start', { configId: config.id, mode: config.kind === 'tid' ? 'tid' : 'seed', test: true });
    }
  } catch (error) {
    if (seedTest === test) seedTest = null;
    throw error;
  }
  // SPEC-18：进度与终态可能早于启动回执。已结束的试测不能补发停止，避免误停刚开始的手动测种。
  if (seedTest !== test) return;
  test.accepted = true;
  if (test.cancelled) stopSeedTest();
}

/** 取消准备中或正在采样的配置试测。停止失败显示宿主错误，保留再次停止入口。 */
export function stopSeedTest() {
  if (!backend || (state.capture && !state.capture.test) || (!seedTest && !state.capture?.test)) return;
  // SPEC-15/18：切子页、取消草稿和卸载可能连续触发。等首个试测进度或受理回执再停，避免向空槽发送停止。
  const test = seedTest ??= { accepted: true, cancelled: false, stopping: false };
  test.cancelled = true;
  if (test.stopping || (!test.accepted && !state.capture?.test)) return;
  test.stopping = true;
  void backend.request('capture.stop', { test: true }).catch((error: unknown) => {
    if (seedTest !== test) return;
    test.stopping = false;
    test.cancelled = false;
    toast(errorText(error), 'error');
  });
}

/** 仅隐藏原槽的编辑卡。停止其试测并撤下草稿预览，保留未保存的模板和参数，失败时提示宿主原因。 */
export function hideSeedEditor({ scope, baseId }: SeedEdit) {
  stopSeedTest();
  // SPEC-03/15：另一张编辑卡正在预览时不覆盖它。放弃、跨页与保存各自负责清空草稿。
  if (state.seedEdit?.scope !== scope || state.seedEdit.baseId !== baseId) return;
  if (state.framing) setState(() => ({ framing: null }));
  void backend?.request('config.previewRoi', { clear: true, keepDrafts: true }).catch((error: unknown) => toast(errorText(error), 'error'));
}

export function cancelSeedEdit() {
  stopSeedTest();
  setState(() => ({ seedEdit: null, framing: null }));
  api().request('config.previewRoi', { clear: true }).catch(() => {});
}
/**
 * 提交草稿；返回保存后的配置 id。stay 为真时编辑器不关闭，改为继续编辑刚保存的文件，
 * 供「保存并试测」使用（SPEC-15：试测只用已保存的配置）。
 */
export async function saveSeedEdit(stay = false): Promise<string | null> {
  const e = state.seedEdit, drafts = state.seedDrafts;
  if (!e) return null;
  const saved = await api().request('config.saveSeed', {
    config: e.cfg,
    mode: e.mode === 'create' ? 'create' : 'update',
    templateDraftId: e.template?.draftId,
    copyTemplateFrom: e.mode === 'create' ? e.baseId : undefined,
  });
  // 按打开序号判断归属：保存途中草稿对象会因截取回执等更新而替换，仍是同一次编辑。
  const own = (s: AppState) => s.seedEdit?.seq === e.seq;
  setState((s) => ({
    seedConfigs: s.seedConfigs.some((config) => config.id === saved.id)
      ? s.seedConfigs.map((config) => config.id === saved.id ? saved : config)
      : [...s.seedConfigs, saved],
    seedEdit: !own(s) ? s.seedEdit : stay ? { ...e, mode: 'edit' as const, baseId: saved.id, cfg: structuredClone(saved), opened: saved, template: null } : null,
    framing: own(s) && !stay ? null : s.framing,
    // SPEC-03/15：旧草稿的保存仍更新共享列表。再次打开相同选择器后不能替新草稿选中旧文件。
    seedSaved: own(s) ? { scope: e.scope, baseId: e.baseId, id: saved.id, seq: Date.now() } : s.seedSaved,
    // 页面上改过的参数已经随弹窗存进这份配置，新增时存进新的那份、起点不变。保存途中又改过的仍留着。
    seedDrafts: Object.fromEntries(Object.entries(s.seedDrafts).filter(([id, draft]) => (id !== e.baseId && id !== saved.id) || draft !== drafts[id])),
  }));
  if (!state.seedEdit) api().request('config.previewRoi', { clear: true }).catch(() => {});
  return saved.id;
}

/** 在编辑弹窗里打开画布。范围、阈值和模板都直接写进配置草稿，画布只记录眼睛框的位置和截取进度。 */
export function openEyeCanvas(mode: 'roi' | 'template' = 'template') {
  const e = state.seedEdit;
  if (!e) return;
  const locked = !!e.cfg.locked?.includes('template');
  setState(() => ({
    framing: { mode: locked ? 'roi' : mode, tplRect: e.template?.rect ?? null, tplDirty: false, error: '', locked, seq: framingSeq++ },
  }));
}
/** 放弃本次截取的模板，沿用已保存的那张。画布上的眼睛框清空，等新的匹配位置或玩家重画。 */
export function revertEyeTemplate(base: SeedConfig) {
  setState((s) => ({
    seedEdit: s.seedEdit && { ...s.seedEdit, template: null, cfg: { ...s.seedEdit.cfg, templateSize: base.templateSize } },
    framing: s.framing && { ...s.framing, tplRect: null, tplDirty: false, error: '' },
  }));
}
export function patchFraming(p: Partial<Framing>) {
  setState((s) => ({ framing: s.framing && { ...s.framing, ...p } }));
}

export function ownsEyeSnapshot(frame: PreviewFrame) {
  return eyeSnapshot?.frame === frame;
}

/** SPEC-15：每次抓拍用独立对象区分回执。重拍成功由网关替换旧槽，失败保留有效旧图。 */
export async function captureEyeSnapshot(seq: number) {
  const video = state.devices.video;
  if (state.framing?.seq !== seq || video.status !== 'connected') return null;
  const owner = { seq, backend: api(), video, frame: eyeSnapshot?.frame };
  setEyeSnapshot(owner);
  const frame = await owner.backend.request('devices.captureSnapshot', { sourceId: video.sourceId });
  if (eyeSnapshot !== owner) {
    // F1：每个回执携带自己的 snapshotId，换画布后也必须只归还该回执对应的单槽。
    releaseSnapshot(owner.backend, frame);
    return null;
  }
  owner.frame = frame;
  if (frame.sourceId !== video.sourceId) {
    releaseEyeSnapshot(seq);
    return null;
  }
  return frame;
}

/**
 * SPEC-15：从定格原图截取当前眼睛框，成功后写入配置草稿。同一个框正在截取时共用那次结果；
 * 截取期间框又动了或换了草稿，旧回执作废，由新框自己的截取负责。返回当前框是否已截好。
 */
export function captureEyeTemplate(): Promise<boolean> {
  const f = state.framing;
  const e = state.seedEdit;
  const rect = f?.tplRect;
  if (!f || !e || f.locked || !rect) return Promise.resolve(false);
  const shot = eyeSnapshot?.seq === f.seq ? eyeSnapshot.frame : undefined;
  if (!shot) {
    patchFraming({ error: '定格画面已失效，请点「重拍一帧」后重新框选。' });
    return Promise.resolve(false);
  }
  if (eyeCapture?.shot === shot && eyeCapture.rect === rect) return eyeCapture.done;
  const own = () => state.framing?.seq === f.seq && state.framing.tplRect === rect && ownsEyeSnapshot(shot);
  const done = api().request('config.captureTemplate', { configId: e.mode === 'create' ? e.baseId : e.cfg.id, rect, ...frameIdentity(shot) })
    .then((draft) => {
      if (!own()) return false;
      setState((s) => ({
        framing: s.framing && { ...s.framing, tplDirty: false, error: '' },
        seedEdit: s.seedEdit && { ...s.seedEdit, template: draft, cfg: { ...s.seedEdit.cfg, templateSize: { w: draft.rect.w, h: draft.rect.h } } },
      }));
      return true;
    }, (error: unknown) => {
      if (own()) patchFraming({ error: frameError(error, '请点「重拍一帧」并重新框选。') });
      return false;
    })
    .finally(() => { if (eyeCapture?.done === done) eyeCapture = undefined; });
  eyeCapture = { shot, rect, done };
  return done;
}

export function preflightItems(result: PreflightResult, requestId: string, configRevision: number): PreflightItem[] | undefined {
  if (Array.isArray(result)) return result;
  if (result.requestId === requestId && result.configRevision === configRevision) return result.items;
}

export function taskStopping(task: TaskView) {
  return task.status === 'cancelling' || task.status === 'releasing';
}

// SPEC-LOCK：点击停止只锁住按钮。后端尚未确认时，仍须接收正在执行的那一轮的进度。
export function acceptsRunProgress(t: TaskView) {
  return t.status === 'running' || t.pendingStop?.resume === 'running';
}

/** 请求停止当前任务并记录点击时刻（毫秒）。发送失败时按最新后端事件恢复，已确认停机或换代则忽略。 */
export async function stopTask() {
  const t = state.task;
  if (!t || (t.status !== 'running' && t.status !== 'preparing')) return;
  const pendingStop = { request: Symbol(), resume: t.status };
  setState(() => ({ task: { ...t, status: 'cancelling', pendingStop, stopRequestedAt: Date.now() } }));
  try {
    await api().request('task.stop', { runId: t.runId });
  } catch (e) {
    // SPEC-LOCK：新会话可能复用 runId，旧请求失败不能撤销新任务的停止或覆盖停机报告。
    const current = state.task;
    if (current?.pendingStop?.request !== pendingStop.request) return;
    const status = current.pendingStop.resume;
    setState(() => ({ task: { ...current, status, stopRequestedAt: undefined, pendingStop: undefined } }));
    toast('停止请求失败：' + errorText(e), 'error');
  }
}

export function dismissTask() {
  setState(() => ({ task: null }));
}

/** SPEC-15: 窗口挂载时补齐已保存的 Seed 与实时锚点；快照不能盖过请求期间的新事件。 */
export async function refreshCaptureState(active: () => boolean) {
  const before = getState();
  const { accepted, lastSuccessfulSeed } = await api().request('capture.state', {});
  if (!active()) return;
  setState((s) => ({
    ...(accepted && s.acceptedCapture === before.acceptedCapture ? { acceptedCapture: accepted } : {}),
    ...(lastSuccessfulSeed && s.lastSuccessfulSeed === before.lastSuccessfulSeed ? { lastSuccessfulSeed } : {}),
  }));
}

// ───────────────────────── 派生 ─────────────────────────
/** 只插值剩余毫秒，不推算 Adv。可显式传入当前 epoch 毫秒；无进度时返回 NaN。 */
export function etaNow(p: TaskView['progress'], now?: number) {
  if (!p) return NaN;
  // SPEC-03/14、对接契约 §3：先扣除采样到收件的耗时。调钟导致采样在未来时不能加长等待。
  const age = Math.max(0, p.receivedAt - p.at);
  // 收件后调系统时间不影响本次倒数。显式时间和旧视图沿用 epoch 毫秒。
  const elapsed = now === undefined && p.receivedMonoMs !== undefined
    ? performance.now() - p.receivedMonoMs : (now ?? Date.now()) - p.receivedAt;
  return Math.max(0, p.etaMs - age - Math.max(0, elapsed));
}

/** 距目标 Adv 的剩余毫秒，按 etaNow 的同一套收件时刻插值；后端未给出时返回 NaN。 */
export function targetEtaNow(p: TaskView['progress'], now?: number) {
  if (p?.targetEtaMs === undefined) return NaN;
  return etaNow({ ...p, etaMs: p.targetEtaMs }, now);
}

/**
 * 过了触发帧后撞闪脚本独占流程，后端不再采样。按最后一份进度在采样帧与目标 Adv 之间
 * 随剩余时间线性推算当前 Adv，结果落在 [采样帧, 目标] 内且随时间不减；缺 targetEtaMs 时原样返回采样帧。
 */
export function projectedAdv(p: NonNullable<TaskView['progress']>, now?: number) {
  const span = p.targetAdv - p.currentAdv;
  if (p.targetEtaMs === undefined || span <= 0) return p.currentAdv;
  if (!(p.targetEtaMs > 0)) return p.targetAdv;
  const left = Math.min(1, targetEtaNow(p, now) / p.targetEtaMs);
  return p.targetAdv - Math.ceil(span * left);
}

/** 定点已过触发帧、撞闪脚本或判闪在跑，且后端给出了距目标的预计时间。 */
export function pastTrigger(task: Pick<TaskView, 'phase' | 'progress'>) {
  return (task.phase === 'shiny' || task.phase === 'ocr') && task.progress?.targetEtaMs !== undefined;
}

/** 属于眨眼观测的自动流程阶段：捕获 Seed、校正推进和补救重测均会推送 capture.progress。 */
export function isBlinkPhase(phase?: Phase): boolean {
  return phase === 'capture' || phase === 'correction' || phase === 'reseed';
}

export function missingRequired(items: PreflightItem[]) {
  return items.filter((i) => i.required && i.status === 'missing');
}

// ───────────────────────── 眼睛按钮的 ROI 预览 ─────────────────────────

/** 选择器挂载或改选时登记当前页面的 Seed 配置。 */
export function setEyeSeed(scope: string, id: string) {
  if (state.eyeSeed?.scope === scope && state.eyeSeed.id === id) return;
  setState(() => ({ eyeSeed: { scope, id } }));
}

/** 选择器卸载时撤销登记；已被其他选择器接管时保持不变。 */
export function clearEyeSeed(scope: string) {
  if (state.eyeSeed?.scope === scope) setState(() => ({ eyeSeed: null }));
}

/**
 * 眼睛按钮在空闲时要预览的配置。返回 null 表示不由眼睛按钮发起预览：
 * 编辑卡（含临时隐藏）和框选画布自己管理预览，且切换配置会清掉它们的模板草稿；
 * 自动任务运行时由采集阶段推送实时匹配，其他阶段不额外占用识别计算。
 * 预览只用已保存的 ROI、阈值和模板，与正式采集一致（SPEC-15）。
 */
export function eyePreviewTarget(s: Pick<AppState, 'ui' | 'connected' | 'devices' | 'seedEdit' | 'framing' | 'task' | 'eyeSeed' | 'seedConfigs'>): { configId: string; roi: Rect; threshold: number } | null {
  if (s.ui.game !== 'bdsp') return null;
  if (!(s.ui.eyeInfo || s.ui.eyeShow) || !s.connected || s.devices.video.status !== 'connected') return null;
  if (s.seedEdit || s.framing || s.task?.status === 'running' || !s.eyeSeed) return null;
  const cfg = s.seedConfigs.find((c) => c.id === s.eyeSeed!.id);
  return cfg ? { configId: cfg.id, roi: cfg.roi, threshold: cfg.threshold } : null;
}

/**
 * 在监看画面可见时按 eyePreviewTarget 请求或撤下 ROI 预览。目标变化先撤旧再发新；
 * 撤下时若编辑卡或画布已接管预览则不发清除，避免抹掉它们刚发出的草稿预览。
 */
let eyePreviews = 0;
export function useEyePreview(enabled: boolean) {
  const key = useStore((s) => {
    const target = enabled ? eyePreviewTarget(s) : null;
    return target ? JSON.stringify(target) : '';
  });
  useEffect(() => {
    if (!key) return;
    const from = backend;
    // 监看画面和 TID 页可能同时在用同一份预览：先来的发起，最后走的撤下。
    if (!eyePreviews++) from?.request('config.previewRoi', JSON.parse(key)).catch((error: unknown) => toast(`眼睛识别预览失败：${errorText(error)}`, 'error'));
    return () => {
      if (--eyePreviews || backend !== from || state.seedEdit || state.framing) return;
      from?.request('config.previewRoi', { clear: true, keepDrafts: true }).catch(() => {});
    };
  }, [key]);
}
