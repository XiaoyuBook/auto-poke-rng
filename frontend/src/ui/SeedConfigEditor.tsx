import { useEffect, useRef, useState } from 'react';
import type { Rect, SeedConfig, SeedConfigKind, VideoOverlay } from '../contract/types';
import {
  api, beginSeedEdit, cancelSeedEdit, captureEyeTemplate, clearEyeSeed, getState, hideSeedEditor, patchFraming, refreshSeedConfigs, revertEyeTemplate, saveSeedEdit, setEyeSeed, shallow, startSeedTest, stopSeedTest, toast, updateSeedEdit, useStore,
} from '../store';
import { I, Spinner } from './icons';
import { Modal, NumInput, Seed } from './common';
import { FramingWorkspace } from './Framing';
import { scoreView } from './MatchScore';
import { rectText } from '../lib/format';
import { coverage } from '../lib/geometry';
import { errorText } from '../lib/frames';
import { validSeedTimeDelay } from '../lib/seedConfig';

const KIND_TEXT: Record<SeedConfigKind, string> = { normal: '普通', tid: 'TID', transition: '过场', starter: '御三家专用' };
const NAME_RE = /^[\w\-.\u4e00-\u9fa5]+\.json$/;

/** 所有选择器共用的已保存配置列表 */
export function useSeedConfigs() {
  const list = useStore((s) => s.seedConfigs);
  const connected = useStore((s) => s.connected);
  useEffect(() => {
    if (connected && !list.length) refreshSeedConfigs().catch((err: unknown) => toast(errorText(err), 'error'));
  }, [connected]);
  return list;
}

/**
 * Seed 配置选择器 + 新增/编辑。页面上只留选择与摘要，新增和编辑都在一个弹窗里完成，
 * 保存后才写入配置文件。
 */
export function SeedConfigField({
  value, onChange, kinds, scope, fixedId, label = 'Seed 配置（眼睛识别）', testId = 'seed-config', layout = 'field',
}: {
  value: string;
  onChange?: (id: string) => void;
  kinds?: SeedConfigKind[];
  /** 区分同一页面上的多个选择器 */
  scope: string;
  /** 固定使用的配置（例如御三家），不提供切换 */
  fixedId?: string;
  label?: string;
  testId?: string;
  /** rows：放进分组列表，选择一行、摘要与操作一行 */
  layout?: 'field' | 'rows';
}) {
  const list = useSeedConfigs();
  const id = fixedId ?? value;
  const cfg = list.find((c) => c.id === id);
  const editingHere = useScopedSeedEditor(scope, id, fixedId ? undefined : onChange);
  // 本页的眼睛识别配置，监看画面的眼睛按钮按它预览已保存的 ROI。
  useEffect(() => {
    setEyeSeed(scope, id);
    return () => clearEyeSeed(scope);
  }, [scope, id]);
  const options = list.filter((c) => !kinds || kinds.includes(c.kind));
  const lockedCfg = !!cfg?.locked?.length;

  const select = fixedId ? null : (
    <select className={layout === 'rows' ? 'sel soft' : 'sel grow'} style={layout === 'rows' ? undefined : { minWidth: 160 }} value={value} disabled={editingHere} onChange={(e) => onChange?.(e.target.value)} data-testid={testId + '-select'} aria-label={label}>
      {options.map((c) => (
        <option key={c.id} value={c.id}>{c.id}{!kinds || kinds.length > 1 ? `（${KIND_TEXT[c.kind]}）` : ''}</option>
      ))}
      {!options.some((c) => c.id === value) && <option value={value}>{value}（未找到）</option>}
    </select>
  );
  const newButton = (cls: string) => (
    <button
      className={cls}
      disabled={!cfg || lockedCfg || editingHere}
      title={lockedCfg ? '御三家专用配置不能作为新配置的起点' : '以当前配置的值为起点，另存为新的配置文件'}
      onClick={() => beginSeedEdit('create', id, scope)}
      data-testid={testId + '-new'}
    >
      <I.plus s={cls.includes('xs') ? 12 : 14} />{cls.includes('xs') ? '新增' : '新增配置'}
    </button>
  );
  const editButton = (cls: string) => (
    <button className={cls} disabled={!cfg || editingHere} onClick={() => beginSeedEdit('edit', id, scope)} data-testid={testId + '-edit'}>
      <I.sliders s={cls.includes('xs') ? 12 : 14} />{cls.includes('xs') ? '编辑' : '编辑配置'}
    </button>
  );
  if (layout === 'rows') {
    return (
      <div className="seedf-rows" data-testid={testId}>
        <div className="lrow">
          <span className="lrow-k"><span className="lrow-l">{label}{fixedId && <span className="tag warn"><I.lock s={10} />固定</span>}</span></span>
          {select ?? <span className="inp soft mono seedf-fixed">{fixedId}</span>}
        </div>
        <div className="lrow">
          {cfg ? <SeedSummary c={cfg} compact /> : <span className="lrow-k dim">未找到这份配置</span>}
          {editButton('btn ghost xs')}
          {newButton('btn ghost xs')}
        </div>
        {editingHere && <SeedEditCard testId={testId} />}
      </div>
    );
  }
  return (
    <div className="field seedf" data-testid={testId}>
      <label>
        {label}
        {fixedId && <span className="tag warn"><I.lock s={10} />固定</span>}
      </label>
      <div className="row wrap seedf-row">
        {select ?? <div className="inp grow row mono" style={{ background: 'var(--bg-1)', minWidth: 160 }}>{fixedId}</div>}
        <span className="row" style={{ gap: 6 }}>
          {newButton('btn')}
          {editButton('btn')}
        </span>
      </div>
      {cfg && <SeedSummary c={cfg} />}
      {editingHere && <SeedEditCard testId={testId} />}
    </div>
  );
}

/** 同步当前槽位的编辑弹窗与保存回执，ID 变化时调用选择回调。 */
export function useScopedSeedEditor(scope: string, id?: string, onSelect?: (id: string) => void) {
  const { edit, saved } = useStore((s) => ({ edit: s.seedEdit, saved: s.seedSaved }), shallow);
  const lastSaved = useRef(saved);
  useEffect(() => {
    // SPEC-03/15：普通和托管模式复用选择器。草稿及保存回执必须同时匹配发起编辑的槽位与原配置。
    if (saved === lastSaved.current) return;
    lastSaved.current = saved;
    if (saved?.scope === scope && saved.baseId === id && saved.id !== id) onSelect?.(saved.id);
  }, [saved, scope, id, onSelect]);
  // 新增后留在弹窗里试测时，草稿已指向新文件，而本槽的选择要等上面的回调才切换，其间弹窗保持打开。
  return edit?.scope === scope && (edit.baseId === id || (saved?.scope === scope && saved.baseId === id && saved.id === edit.baseId));
}

function TplThumb({ url, size, h = 26 }: { url?: string; size?: { w: number; h: number }; h?: number }) {
  if (!url) return <span className="tpl-empty" style={{ height: h }}>无模板</span>;
  return <img className="tpl-thumb" src={url} alt="眼睛模板" style={{ height: h }} title={size ? `${size.w}×${size.h}` : undefined} />;
}

/** 只读摘要：玩家无需打开编辑就能看到这份配置在用什么参数 */
function SeedSummary({ c, compact }: { c: SeedConfig; compact?: boolean }) {
  const a = c.advanced;
  const timing = `Time ${a.timeDelay} · Adv ${a.advanceDelay}/${a.advanceDelay2} · Timeline ${a.timelineNpc} · PK ${a.pokemonNpc}${c.onePkNpc ? ' · 1 PK NPC' : ''}`;
  // 紧凑摘要只留模板、ROI 和阈值，NPC 与时序参数在悬停提示和编辑卡里。
  return (
    <div className={'seed-sum' + (compact ? ' compact' : '')} data-testid="seed-summary" title={compact ? `NPC ${c.npc} · ${timing}` : undefined}>
      <TplThumb url={c.templateUrl} size={c.templateSize} />
      <span>ROI <b className="num">{c.roi.w}×{c.roi.h}</b></span>
      <span>阈值 <b className="num">{c.threshold.toFixed(2)}</b></span>
      {!compact && <span>NPC <b className="num">{c.npc}</b></span>}
      {!compact && <span className="dim">{timing}</span>}
      {c.locked?.length ? <span className="tag warn"><I.lock s={10} />{KIND_TEXT[c.kind]}</span> : null}
    </div>
  );
}

/** 还没有属于当前草稿的匹配结果 */
const NO_MATCH: VideoOverlay = {};
interface EyeSample { t: number; score: number }
const TRACE_MS = 8000;

/** 最近几秒的匹配分数。范围或模板一变就清空，旧设置的分数不会混进新曲线。 */
function useEyeTrace(overlay: VideoOverlay, key: string) {
  const trace = useRef<{ key: string; last?: VideoOverlay; samples: EyeSample[] }>({ key, samples: [] });
  const store = trace.current;
  if (store.key !== key) Object.assign(store, { key, samples: [] });
  if (store.last !== overlay) {
    store.last = overlay;
    if (overlay.matchScore !== undefined) {
      const t = Date.now();
      store.samples = [...store.samples.filter((item) => t - item.t < TRACE_MS), { t, score: overlay.matchScore }];
    }
  }
  return store.samples;
}

/** 分数曲线：眨眼时分数会掉到阈值线下方，玩家据此判断阈值该放在哪里。 */
function ScoreTrace({ samples, threshold }: { samples: EyeSample[]; threshold: number }) {
  const W = 320;
  const H = 64;
  const y = (v: number) => H - 3 - Math.max(0, Math.min(1, v)) * (H - 6);
  const end = samples.at(-1)?.t ?? 0;
  // 只有一个样本时画一小段，玩家能看到分数落在阈值线的哪一侧。
  const shown = samples.length === 1 ? [{ ...samples[0], t: samples[0].t - TRACE_MS / 30 }, samples[0]] : samples;
  const points = shown.map((item) => `${(W - (end - item.t) / TRACE_MS * W).toFixed(1)},${y(item.score).toFixed(1)}`).join(' ');
  const line = y(threshold);
  return (
    <svg className="eye-trace" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img" aria-label={`最近几秒的匹配分数，横线是阈值 ${threshold.toFixed(2)}`} data-testid="eye-trace">
      <rect x={0} y={line} width={W} height={H - line} className="low" />
      <line x1={0} x2={W} y1={line} y2={line} className="th" />
      {shown.length > 0 && <polyline points={points} />}
    </svg>
  );
}

/** 对当前草稿的一句话结论。眨眼的瞬间分数会低于阈值，沿用刚才睁眼时的分数，结论不随每次眨眼跳动。 */
export function eyeVerdict({ connected, waiting, overlay, roi, threshold, samples }: {
  connected: boolean; waiting: boolean; overlay: VideoOverlay; roi: Rect; threshold: number; samples: EyeSample[];
}): { tone: 'ok' | 'warn' | 'bad' | 'wait'; text: string } {
  if (!connected) return { tone: 'warn', text: '视频源未连接，连接后才能框选和匹配。' };
  if (waiting) return { tone: 'wait', text: '正在按当前的框匹配…' };
  const now = overlay.matchScore;
  if (now === undefined) return { tone: 'warn', text: overlay.matchReason ?? '还没有匹配分数。先框住睁开的眼睛。' };
  const end = samples.at(-1)?.t ?? 0;
  const score = Math.max(now, ...samples.filter((item) => end - item.t < 1200).map((item) => item.score));
  if (score < threshold) return { tone: 'bad', text: `低于阈值 ${threshold.toFixed(2)}。请重新框眼睛，或调低阈值。` };
  if (now >= threshold && overlay.matchAt && coverage(overlay.matchAt, roi) < 0.999) return { tone: 'warn', text: '匹配位置贴着范围边缘，眼睛可能被截断。把范围四周放宽一些。' };
  const margin = score - threshold;
  return margin < 0.04
    ? { tone: 'warn', text: `能匹配，但只比阈值高 ${margin.toFixed(3)}，光线变化时可能丢帧。` }
    : { tone: 'ok', text: `匹配稳定，比阈值高 ${margin.toFixed(3)}。` };
}

/**
 * 眼睛识别配置弹窗：左侧定格画面上框眼睛和范围，右侧看匹配、调阈值与时序，一次保存。
 * 只编辑草稿，保存或放弃都会关闭；「保存并试测」保存后留在弹窗里看结果。
 */
export function SeedEditCard({ testId }: { testId: string }) {
  const e = useStore((s) => s.seedEdit)!;
  const list = useStore((s) => s.seedConfigs);
  const overlay = useStore((s) => s.overlay);
  const framing = useStore((s) => s.framing);
  const { capture, result, recent, warning } = useStore((s) => ({ capture: s.capture, result: s.captureTestResult, recent: s.lastSuccessfulSeed, warning: s.captureWarning }), shallow);
  const videoReady = useStore((s) => s.devices.video.status === 'connected');
  const [saving, setSaving] = useState(false);
  const [previewError, setPreviewError] = useState('');
  const [startingTest, setStartingTest] = useState(false);
  const [testAt, setTestAt] = useState<number | null>(null);
  const [discard, setDiscard] = useState(false);
  const [shooting, setShooting] = useState(false);
  const c = e.cfg;
  const base = list.find((x) => x.id === e.baseId);
  const lock = new Set(c.locked ?? []);
  const needsTemplate = !e.template && (c.needsTemplateCapture ?? !c.hasTemplate) && !lock.has('template');
  const previewId = e.mode === 'create' ? e.baseId : c.id;
  const latest = useRef(e);
  latest.current = e;
  // SPEC-15：匹配结果不带草稿标识。后端切到新草稿后先推一次结果再回执，因此回执到达后、
  // 且是请求发出以来收到的结果，才属于当前范围和模板。
  const previewKey = `${previewId}|${rectText(c.roi)}|${e.template?.draftId ?? ''}`;
  const [accepted, setAccepted] = useState<{ key: string; before: VideoOverlay } | null>(null);
  const testing = capture?.test === true;
  const matched = testing || (overlay.matchPreview === true && accepted?.key === previewKey && accepted.before !== overlay);
  const match = matched ? overlay : NO_MATCH;
  const samples = useEyeTrace(match, previewKey);
  const alive = useRef(true);

  // SPEC-15/18：TID 子页切换、过场折叠及托管切换均会卸载编辑器，不能留下仍可发送保活键的试测。
  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; hideSeedEditor(latest.current); };
  }, []);
  // 按草稿计算匹配反馈
  useEffect(() => {
    let active = true;
    const t = setTimeout(() => {
      const before = getState().overlay;
      api().request('config.previewRoi', { configId: previewId, roi: c.roi, threshold: c.threshold, templateDraftId: e.template?.draftId })
        .then(() => {
          if (!active) return;
          setPreviewError('');
          // 只改阈值时范围和模板没变，已有的匹配结果继续有效。
          setAccepted((prev) => prev?.key === previewKey ? prev : { key: previewKey, before });
        })
        .catch((error: unknown) => { if (active) setPreviewError(errorText(error)); });
    }, 90);
    return () => { active = false; clearTimeout(t); };
  }, [c.roi, c.threshold, e.template, previewId]);

  const nameErr =
    e.mode !== 'create' ? null : !c.id.trim() ? '请输入配置名' : !NAME_RE.test(c.id) ? '以 .json 结尾，只用字母、数字、中文和 - _ .' : list.some((x) => x.id === c.id) ? '已有同名配置' : null;
  const dirty = e.mode === 'create' || !!e.template || !!framing?.tplDirty || JSON.stringify({ ...c }) !== JSON.stringify(base ?? {});
  const roiChanged = base && rectText(base.roi) !== rectText(c.roi);
  const thChanged = base && base.threshold !== c.threshold;
  const sv = scoreView(match.matchScore, c.threshold, match.matchReason);
  const verdict = eyeVerdict({ connected: videoReady, waiting: !matched, overlay: match, roi: c.roi, threshold: c.threshold, samples });
  const tplUrl = e.template?.url ?? c.templateUrl;
  const tplSize = e.template ? { w: e.template.rect.w, h: e.template.rect.h } : c.templateSize;

  // SPEC-03/15: 白屏等待以秒计入校正时钟，拒绝负值和非有限值，Timeline NPC 的 -1 独立保留。
  const timeDelayError = !lock.has('advanced') && !validSeedTimeDelay(c.advanced.timeDelay);
  /** 提交草稿并返回保存后的配置；stay 为真时弹窗不关闭。校验或截取没通过时返回 null。 */
  const save = async (stay = false): Promise<SeedConfig | null> => {
    if (nameErr || timeDelayError) {
      toast(nameErr ?? '时间延迟必须为非负有限秒数', 'warn');
      return null;
    }
    setSaving(true);
    try {
      // SPEC-15：松手时的截取可能还在途或失败过。模板必须来自当前框和定格原图，没截好就不保存。
      if (getState().framing?.tplDirty && !(await captureEyeTemplate())) {
        toast(alive.current ? '眼睛模板还没截好，配置未保存。请看画布下方的提示' : '离开时眼睛模板还没截好，配置未保存', 'warn');
        return null;
      }
      if (getState().seedEdit?.seq !== e.seq) return null;
      const usedBy = base?.usedBy ?? [];
      const id = await saveSeedEdit(stay);
      toast(`${e.mode === 'create' ? (alive.current || !stay ? '已新建并选中' : '已新建') : '已保存'} ${id}${e.mode === 'edit' && usedBy.length > 1 ? `（影响：${usedBy.join('、')}）` : ''}`, 'good');
      return getState().seedConfigs.find((item) => item.id === id) ?? null;
    } catch (err) {
      toast(String((err as Error).message ?? err), 'error');
      return null;
    } finally {
      setSaving(false);
    }
  };
  // 重拍会把已截的模板换成新画面，等它结束再保存，免得写进去的还是眨眼那一张。
  const retaking = shooting && (!!e.template || !!framing?.tplDirty);
  const hasTemplate = !!base?.hasTemplate || (dirty && (!!e.template || !!framing?.tplDirty));
  const canTest = !saving && !retaking && !startingTest && videoReady && !capture && hasTemplate && (c.kind !== 'transition' || !!recent)
    && (!dirty || (!nameErr && !timeDelayError));
  const test = async () => {
    if (!canTest) return;
    // SPEC-15: 匹配预览可读取草稿；采样必须使用磁盘上的同一份配置，有改动时先保存再试测。
    const saved = dirty ? await save(true) : base;
    // SPEC-15/18：保存期间可能已离开本页或换了草稿，此时启动的试测没有停止入口。
    if (!saved || !alive.current || getState().seedEdit?.seq !== e.seq) return;
    setTestAt(Date.now());
    setStartingTest(true);
    try {
      await startSeedTest(saved);
    } catch (err) {
      toast(errorText(err), 'error');
    } finally {
      setStartingTest(false);
    }
  };
  // SPEC-18：重开编辑器时仍可能在等停止终态，不能因本地时间戳丢失而隐藏停止按钮和告警。
  const testResult = testAt !== null && !capture && result && result.at >= testAt ? result : null;
  const busy = saving || startingTest || testing;
  // Esc、点遮罩和右上角关闭容易误触：有改动时先问一句，正在保存或试测时不关。
  const close = () => {
    // 设备浮层盖在弹窗上时，点弹窗外只收起浮层。
    if (busy || getState().ui.popover) return;
    if (dirty) setDiscard(true);
    else cancelSeedEdit();
  };

  const adv = c.advanced;
  const setAdv = (k: keyof typeof adv, v: number) => updateSeedEdit({ advanced: { ...adv, [k]: v } });
  const num = (label: string, v: number, on: (n: number) => void, min = -10, max = 999, unit?: string) => (
    <label className="lrow"><span className="lrow-k">{label}</span><NumInput value={v} min={min} max={max} onChange={on} suffix={unit} width={104} /></label>
  );

  return (
    <Modal className="eyed" width={1180} height="min(780px, 100%)" onClose={close}
      title={<>{e.mode === 'create' ? '新增眼睛配置' : '编辑眼睛配置'}<span className="mono dim eyed-id">{e.mode === 'create' ? `以 ${e.baseId} 为起点` : c.id}</span><span className="tag">{KIND_TEXT[c.kind]}</span></>}>
      <div className="eyed-b" data-testid={testId + '-editor'}>
        <FramingWorkspace disabled={busy} match={match} onShooting={setShooting} />
        <div className="eyed-side">
          {/* 保存期间不接受改动：回执会用写盘的内容替换草稿。 */}
          <fieldset className="eyed-set" disabled={saving}>
          {e.mode === 'create' && (
            <div className="field">
              <label htmlFor="seed-name">新配置名</label>
              <input id="seed-name" className={'inp mono ' + (nameErr ? 'bad' : '')} value={c.id} onChange={(ev) => updateSeedEdit({ id: ev.target.value.trim() })} data-testid="seed-name" spellCheck={false} />
              {nameErr && <span className="hint warn-t">{nameErr}</span>}
            </div>
          )}
          {lock.size > 0 && (
            <div className="callout warn" data-testid="seed-locked-note">
              <I.lock s={14} />
              <span>{c.lockedReason ?? '此配置的部分参数由程序固定。'}可以调整眼睛范围和匹配阈值{!lock.has('template') && '，也可以自行截取眼睛模板'}。</span>
            </div>
          )}
          {needsTemplate && <div className="callout warn" role="status" data-testid="seed-needs-template">
            <I.warn s={14} />这份配置还没有眼睛模板。在左边画面上框住睁开的眼睛，再保存。
          </div>}

          <section className="eyed-sec">
            <div className="eyed-score">
              <b className={'num ' + sv.cls} title={sv.title} data-testid="seed-score">{sv.text}</b>
              <span className="dim">匹配分数</span>
              <span className="sp" />
              <label className="row" style={{ gap: 8 }}>阈值{thChanged && <span className="tag link">已改</span>}
                <NumInput value={c.threshold} min={0} max={1} step={0.01} onChange={(v) => updateSeedEdit({ threshold: Math.round(v * 100) / 100 })} width={72} aria-label="匹配阈值" data-testid="seed-threshold" />
              </label>
            </div>
            <ScoreTrace samples={samples} threshold={c.threshold} />
            {/* SPEC-15: 两种控件均允许完整配置范围，闭眼检测的下界不会限制阈值编辑。 */}
            <input type="range" min={0} max={1} step={0.01} value={c.threshold} onChange={(ev) => updateSeedEdit({ threshold: +ev.target.value })} aria-label="匹配阈值滑块" />
            {previewError
              ? <div className="callout warn" role="alert">{previewError}</div>
              : <div className={'verdict ' + verdict.tone} data-testid="verdict">{verdict.tone === 'ok' ? <I.check s={14} /> : verdict.tone === 'wait' ? <Spinner s={14} /> : <I.warn s={14} />}<span>{verdict.text}</span></div>}
          </section>

          <section className="eyed-sec grp">
            <div className="lrow">
              <span className="lrow-k"><span className="lrow-l"><i className="eyec-key tpl" />眼睛模板</span></span>
              <TplThumb url={tplUrl} size={tplSize} h={30} />
              {tplSize && <span className="num dim">{tplSize.w}×{tplSize.h}</span>}
              {lock.has('template') ? <span className="tag warn" title="内置模板，固定不变"><I.lock s={10} />内置</span>
                : e.template ? <><span className="tag link" data-testid="tpl-draft">已换</span><button className="btn ghost xs" disabled={busy || !base} onClick={() => base && revertEyeTemplate(base)} title="沿用已保存的模板">还原</button></>
                  : framing?.tplDirty && framing.error ? <><span className="tag warn">没截到</span><button className="btn ghost xs" disabled={busy || !base} onClick={() => base && revertEyeTemplate(base)} title="放弃这次框选，沿用已保存的模板">还原</button></>
                  : <button className="btn ghost xs" disabled={busy || shooting || !framing?.tplRect} onClick={() => { patchFraming({ tplDirty: true }); void captureEyeTemplate(); }} title="不改位置，用定格画面里金色框内的内容换掉模板" data-testid="tpl-capture">截取框内</button>}
            </div>
            <div className="lrow">
              <span className="lrow-k"><span className="lrow-l"><i className="eyec-key roi" />眼睛范围</span></span>
              <span className="num" title={`左上角 ${c.roi.x},${c.roi.y}`} data-testid="seed-roi">{c.roi.w}×{c.roi.h}</span>
              {roiChanged && <><span className="tag link">已改</span><button className="btn ghost xs" disabled={busy} onClick={() => updateSeedEdit({ roi: base.roi })} title="恢复已保存的范围">还原</button></>}
            </div>
          </section>

          <section className="eyed-sec grp eyed-time">
            <div className="lrow eyed-t"><b>时序参数</b>{lock.has('advanced') && <span className="tag warn"><I.lock s={10} />固定</span>}</div>
            {lock.has('advanced') || lock.has('npc') ? (
              <dl className="kv lock-kv" data-testid="seed-locked-values">
                <dt>NPC 数</dt><dd className="num">{c.npc}</dd>
                <dt>时间延迟</dt><dd className="num">{adv.timeDelay}</dd>
                <dt>帧数延迟</dt><dd className="num">{adv.advanceDelay}</dd>
                <dt>帧数延迟 2</dt><dd className="num">{adv.advanceDelay2}</dd>
                <dt>Timeline NPC 数</dt><dd className="num">{adv.timelineNpc}</dd>
                <dt>宝可梦 NPC 数</dt><dd className="num">{adv.pokemonNpc}</dd>
                <dt>1 PK NPC 校正</dt><dd>{c.onePkNpc ? '开启' : '关闭'}</dd>
              </dl>
            ) : (
              <>
                {num('NPC 数', c.npc, (v) => updateSeedEdit({ npc: v }), 0, 99)}
                <div className="lrow">
                  <label className="lrow-k" htmlFor="seed-time-delay">时间延迟</label>
                  <span className="eyed-unit">
                    <input id="seed-time-delay" className="inp num" type="number" min={0} step="any"
                      value={Number.isFinite(adv.timeDelay) ? adv.timeDelay : ''}
                      aria-invalid={timeDelayError} aria-describedby={timeDelayError ? 'seed-time-delay-hint' : undefined}
                      onChange={(ev) => setAdv('timeDelay', ev.currentTarget.valueAsNumber)} />
                    <i>秒</i>
                  </span>
                  {timeDelayError && <small id="seed-time-delay-hint" className="warn-t eyed-full">时间延迟必须为非负有限秒数</small>}
                </div>
                {num('帧数延迟', adv.advanceDelay, (v) => setAdv('advanceDelay', v), 0, 9999, '帧')}
                {num('帧数延迟 2', adv.advanceDelay2, (v) => setAdv('advanceDelay2', v), 0, 9999, '帧')}
                {num('Timeline NPC 数', adv.timelineNpc, (v) => setAdv('timelineNpc', v), -1, 99)}
                {num('宝可梦 NPC 数', adv.pokemonNpc, (v) => setAdv('pokemonNpc', v), 0, 99)}
                <label className="lrow">
                  <span className="lrow-k">1 PK NPC 校正<small>场景里有 1 只会走动的宝可梦时打开</small></span>
                  <input type="checkbox" className="switch" checked={c.onePkNpc} onChange={(ev) => updateSeedEdit({ onePkNpc: ev.target.checked })} data-testid="seed-onepk" />
                </label>
              </>
            )}
          </section>
          </fieldset>
        </div>
      </div>

      {discard && dirty ? (
        <div className="eyed-f" role="alertdialog" aria-label="放弃修改" data-testid="seed-discard">
          <span className="warn-t">有改动还没保存，要放弃吗？</span>
          <span className="sp" />
          <button className="btn" onClick={() => setDiscard(false)}>继续编辑</button>
          <button className="btn danger" onClick={cancelSeedEdit} data-testid="seed-discard-ok">放弃修改</button>
        </div>
      ) : (
        <div className="eyed-f">
          {c.kind === 'transition' && <span className="row wrap hint">最近成功 Seed：{recent ? <><Seed v={recent.seed0} label="Seed0" /><Seed v={recent.seed1} label="Seed1" /></> : '暂无，请先测种'}</span>}
          {(testing || testAt !== null) && warning?.test && <span className="warn-t" role="status">{warning.message}</span>}
          {testing && <span className="row" style={{ gap: 6 }}><Spinner />测试捕捉：眨眼 {capture!.done}/{capture!.total}</span>}
          {testResult && <span className={'row ' + (testResult.ok ? 'good-t' : 'warn-t')} style={{ gap: 6, fontSize: 12 }} data-testid="seed-test-result">{testResult.ok ? <I.check s={13} /> : <I.warn s={13} />}{testResult.message}</span>}
          <span className="sp" />
          <button className="btn" disabled={busy} onClick={cancelSeedEdit} data-testid="seed-cancel">{dirty ? '取消' : '关闭'}</button>
          {testing
            ? <button className="btn danger" onClick={stopSeedTest}>停止测试</button>
            : <button className="btn" onClick={test} disabled={!canTest} title="用已保存的配置数一段眨眼，看能不能测出 Seed" data-testid="seed-test">{startingTest ? <Spinner /> : <I.eye s={14} />}{dirty ? '保存并试测' : testResult ? '再次试测' : '试测'}</button>}
          <button className="btn primary" disabled={busy || retaking || !dirty || !!nameErr || timeDelayError} onClick={() => save()} data-testid="seed-save">{saving ? <Spinner /> : <I.save s={14} />}保存</button>
        </div>
      )}
    </Modal>
  );
}
