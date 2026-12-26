/**
 * 搜图标签编辑页：在实时画面上框选目标区域与搜索范围，截取模板并保存为 script/ImgLabel/<名称>.IL。
 * 只依赖 contract 中的 labels.* 请求；坐标一律为源像素。保存前的校验见 lib/labels.ts，后端会重复校验。
 */
import { useEffect, useMemo, useRef, useState } from 'react';
import type { ImageLabel, LabelTestResult, PreviewFrame, Rect, TemplateDraft } from '../contract/types';
import { api, navigate, toast, usePreviewFrame, useStore } from '../store';
import { I, Spinner } from '../ui/icons';
import { Modal, NumInput } from '../ui/common';
import { CanvasFrame, Desk, DeskSide, FindBox, GoStatus, Row, TextIn } from '../ui/desk';
import { VideoStage, type StageFocus, type StageHandle, type StageRect } from '../ui/VideoStage';
import { copyText, rectText } from '../lib/format';
import './tools.css';
import { errorText, frameError, frameIdentity } from '../lib/frames';
import { holdFrame } from '../lib/frame-edit';
import { LABEL_METHODS, OCR_METHOD, emptyLabel, labelDirty, labelProblems, methodInfo, nameProblem, padRange } from '../lib/labels';
import { PALETTE } from '../ui/palette';

type EditTarget = 'target' | 'range';
/** 列表中的新建条目 */
const NEW = '\u0000new';
const COLORS = { target: PALETTE.sig, range: PALETTE.warn, match: PALETTE.good };
const SIDES = [['x', 'X'], ['y', 'Y'], ['w', '宽'], ['h', '高']] as const;
const hasArea = (r: Rect) => r.w > 0 && r.h > 0;
const sameRect = (a: Rect, b: Rect) => a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;

export function LabelPage() {
  const frame = usePreviewFrame();
  const connected = useStore((s) => s.connected);
  const video = useStore((s) => s.devices.video);
  const nav = useStore((s) => s.nav);
  const videoConnected = video.status === 'connected';
  const bounds = { w: frame?.sourceWidth ?? video.sourceWidth ?? 1920, h: frame?.sourceHeight ?? video.sourceHeight ?? 1080 };

  const [labels, setLabels] = useState<ImageLabel[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [query, setQuery] = useState('');
  const [sel, setSel] = useState<string | null>(null);
  const [edit, setEdit] = useState<ImageLabel | null>(null);
  const [draft, setDraft] = useState<TemplateDraft | null>(null);
  const [mode, setMode] = useState<EditTarget>('target');
  const [live, setLive] = useState<{ id: EditTarget; rect: Rect } | null>(null);
  const [pad, setPad] = useState(16);
  const [threshold, setThreshold] = useState(95);
  const [result, setResult] = useState<LabelTestResult | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [pendingSelect, setPendingSelect] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const stage = useRef<StageHandle>(null);
  const [focus, setFocus] = useState<StageFocus>();
  const operation = useRef(false);
  const listRef = useRef<HTMLDivElement>(null);
  // 清单较长时，从脚本页跳来或新建之后，选中的那一份也要看得见。
  useEffect(() => { listRef.current?.querySelector('.on')?.scrollIntoView({ block: 'nearest' }); }, [sel, loaded]);

  const saved = sel && sel !== NEW ? labels.find((l) => l.name === sel) : undefined;
  const isNew = sel === NEW;
  const dirty = !!edit && (isNew || labelDirty(edit, saved) || !!draft);
  const ocr = edit?.method === OCR_METHOD;
  const others = labels.map((l) => l.name).filter((n) => n !== saved?.name);
  const hasTemplate = !!draft || !!saved?.templateUrl;
  const problems = edit ? labelProblems(edit, { hasTemplate, others }) : [];
  const nameError = edit && (edit.name || !isNew) ? nameProblem(edit.name, others) : null;
  // 目标区域在截取后又被改动：模板与框选位置不一致，提示重新截取（不阻止保存）
  const templateStale = !!edit && !ocr && (draft ? !sameRect(draft.rect, edit.target) : !!saved && !sameRect(saved.target, edit.target));

  const reload = async (select?: string) => {
    const list = await api().request('labels.list', {});
    setLabels(list);
    setLoaded(true);
    return list.find((l) => l.name === select);
  };
  useEffect(() => {
    if (!connected) return;
    let active = true;
    api().request('labels.list', {}).then((list) => {
      if (!active) return;
      setLabels(list);
      setLoaded(true);
      // 从脚本页跳转时可带 name 参数直接打开对应标签
      const wanted = list.find((l) => l.name === nav.params?.name) ?? (sel ? undefined : list[0]);
      if (wanted && (!dirty || wanted.name === sel)) open(wanted);
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, [connected, nav.seq]);

  const open = (label: ImageLabel | null) => {
    setSel(label ? label.name : NEW);
    setEdit(label ? structuredClone(label) : emptyLabel());
    setDraft(null);
    setResult(null);
    setLive(null);
    setError('');
    setMode('target');
    // 选择可能早于首个非零画布尺寸。只保留最后一次选择，新建空标签取消待聚焦的旧范围。
    setFocus(label && hasArea(label.range) ? { rect: label.range, pad: 0.8 } : undefined);
    if (!label) stage.current?.fit();
  };
  const select = (name: string) => {
    if (busy || name === sel) return;
    if (dirty) { setPendingSelect(name); return; }
    open(name === NEW ? null : labels.find((l) => l.name === name) ?? null);
  };
  const patch = (next: Partial<ImageLabel>) => setEdit((e) => (e ? { ...e, ...next } : e));

  const act = async (id: string, retry: string, run: () => Promise<void>, origin?: PreviewFrame) => {
    if (operation.current) return;
    const release = holdFrame(origin);
    operation.current = true;
    setBusy(id);
    setError('');
    try { await run(); }
    catch (err) { setError(frameError(err, retry)); }
    finally { release?.(); operation.current = false; setBusy(null); }
  };

  const capture = (rect: Rect, origin: PreviewFrame | null) => {
    if (!origin) { setError('画面尚未显示，请待画面出现后再截取'); return; }
    return act('capture', '请在当前画面重新截取。', async () => {
      setDraft(await api().request('labels.captureTemplate', { rect, ...frameIdentity(origin) }));
      setResult(null);
    }, origin);
  };
  const commitRect = (id: EditTarget, rect: Rect, origin: PreviewFrame) => {
    setLive(null);
    if (!edit) return;
    setResult(null);
    if (id === 'target') {
      // 首次框选目标时自动生成搜索范围；已有范围不包含目标时保留原值，由校验提示
      const range = !hasArea(edit.range) ? padRange(rect, pad, bounds) : edit.range;
      patch({ target: rect, range });
      if (edit.method !== OCR_METHOD) return capture(rect, origin);
    } else patch({ range: rect });
  };
  const test = () => {
    const origin = stage.current?.displayedFrame();
    if (!edit || !origin) { setError('画面尚未显示，请待画面出现后再测试'); return; }
    return act('test', '请以当前画面重新测试。', async () => {
      // 尚未保存改名时，旧模板仍以已保存的文件名读取。
      const label = !ocr && !draft && saved ? { ...edit, name: saved.name } : edit;
      setResult(await api().request('labels.test', { label, templateDraftId: draft?.draftId, ...frameIdentity(origin) }));
    }, origin);
  };
  const save = () => {
    if (!edit || problems.length || !dirty) return;
    return act('save', '请重新截取模板后保存。', async () => {
      const next = await api().request('labels.save', {
        label: edit, mode: isNew ? 'create' : 'update', previousName: saved?.name, templateDraftId: ocr ? undefined : draft?.draftId,
      });
      const fresh = await reload(next.name);
      open(fresh ?? next);
      toast(`已保存 ${next.name}.IL`, 'good');
    });
  };
  const remove = () => act('delete', '请刷新后重试。', async () => {
    if (!saved) return;
    await api().request('labels.delete', { name: saved.name });
    setConfirmDelete(false);
    const list = await api().request('labels.list', {});
    setLabels(list);
    if (list[0]) open(list[0]);
    else { setSel(null); setEdit(null); }
    toast(`已删除 ${saved.name}.IL`);
  });
  const revert = () => open(saved ?? null);

  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.key.toLowerCase() === 's') { e.preventDefault(); void save(); }
    };
    document.addEventListener('keydown', k);
    return () => document.removeEventListener('keydown', k);
  });

  const shown = (id: EditTarget) => (live?.id === id ? live.rect : edit?.[id]);
  const rects: StageRect[] = [];
  if (edit) {
    const range = shown('range')!;
    const target = shown('target')!;
    // 范围与匹配框不加文字标签：目标通常贴着范围左上角，标签会互相遮挡；颜色含义见左上角图例
    if (hasArea(range) || mode === 'range') rects.push({ id: 'range', rect: range, color: COLORS.range, dashed: mode !== 'range', editable: mode === 'range' && !busy });
    if (hasArea(target) || mode === 'target') rects.push({ id: 'target', rect: target, color: COLORS.target, label: hasArea(target) ? (ocr ? '文字区域' : '目标') : undefined, dashed: mode !== 'target', editable: mode === 'target' && !busy });
    if (result?.at) rects.push({ id: 'match', rect: result.at, color: COLORS.match, thin: true });
  }

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return labels.filter((l) => !q || l.name.toLowerCase().includes(q));
  }, [labels, query]);
  const method = edit ? methodInfo(edit.method) : undefined;
  const snippet = edit?.name ? `$1 = @${edit.name}\nIF $1 >= ${threshold}\n  # ${ocr ? `识别到「${edit.text ?? ''}」` : '画面中找到目标'}\nENDIF` : '';
  const areaName = ocr ? '文字区域' : '目标区域', modeName = mode === 'target' ? areaName : '搜索范围';
  const passed = result?.score !== undefined && result.score >= threshold;
  const status = error ? { tone: 'bad', text: error } as const
    : busy === 'save' ? { tone: 'busy', text: '正在保存…' } as const
      : !edit ? { tone: '', text: loaded ? '尚未选定标签' : '正在读取标签…' } as const
        : dirty && problems.length ? { tone: 'warn', text: problems[0].replace(/。$/, '') } as const
          : dirty ? { tone: 'warn', text: saved && edit.name !== saved.name ? `保存后由「${saved.name}」更名为「${edit.name}」` : '已修改，尚未保存' } as const
            : { tone: 'ok', text: `已保存为 ${edit.name}.IL` } as const;
  const template = draft?.url ?? saved?.templateUrl;

  return (
    <Desk title="搜图标签" className="cv" testId="labels" lead={<>框出目标并截取模板，脚本中即可用 <b>@{edit?.name || '名称'}</b> 读取匹配度</>}
      acts={<button className="btn" onClick={() => navigate('script')}><I.code s={15} />打开脚本</button>}>
      <CanvasFrame frame={!!frame} connected={videoConnected} w={bounds.w} h={bounds.h}
        lead={edit && <div className="lb-modes" role="radiogroup" aria-label="框选对象">
          {([['target', areaName, ocr ? '框选需要识别的文字' : '框选需要截取为模板的图像'], ['range', '搜索范围', '仅在此范围内寻找目标，范围越小，匹配越快越稳']] as const).map(([v, l, title]) => (
            <button type="button" key={v} role="radio" aria-checked={mode === v} className={mode === v ? 'on' : undefined} title={title} onClick={() => { setMode(v); setLive(null); }}><i className={'swatch' + (v === 'range' ? ' dashed' : '')} style={{ color: COLORS[v] }} />{l}</button>
          ))}
        </div>}
        hint={live ? `${live.rect.w}×${live.rect.h}` : edit && <i>在画面上拖动，框出{modeName}</i>}
        tools={<><button className="btn" onClick={() => stage.current?.fit()}><I.fit s={15} />全图</button><button className="btn" disabled={!edit || !hasArea(edit.range)} onClick={() => edit && stage.current?.zoomTo(edit.range, 0.8)}><I.target s={15} />放大范围</button></>}>
        <VideoStage ref={stage} focus={focus} frame={frame} sourceWidth={video.sourceWidth} sourceHeight={video.sourceHeight}
          rects={rects} drawable={!!edit && !busy} interactive={!!edit}
          onRectCancel={(sourceLost) => {
            setLive(null);
            if (sourceLost) setError('原始帧已过期，请在当前画面重新框选');
          }}
          onRectChange={(id, rect, final, origin) => {
            if (id !== 'target' && id !== 'range') return;
            if (final) return commitRect(id, rect, origin);
            else setLive({ id, rect });
          }} ariaLabel="搜图标签框选画面" />
      </CanvasFrame>
      {edit && <div className="lb-below">
        <section className="lb-test" aria-label="测试" data-tour="label-test">
          <div className="lb-score" role="status">
            {result?.score !== undefined && <b className={'num ' + (passed ? 'yes' : 'no')}>{result.score.toFixed(1)}</b>}
            <span className="num">
              {result?.score !== undefined ? `匹配度，${passed ? '已达' : '未达'}阈值` : <strong>{result ? '未能得出匹配度' : '尚未测试'}</strong>}
              {result?.reason ? <small className="warn-t">{result.reason}</small>
                : result?.text !== undefined ? <small>识别为「{result.text || '无内容'}」</small>
                  : result?.at ? <small title={rectText(result.at)}><i className="swatch" style={{ color: COLORS.match }} />位于 {result.at.x}, {result.at.y}{result.elapsedMs !== undefined && `，用时 ${result.elapsedMs} 毫秒`}</small>
                    : <small>按当前参数在画面中试行匹配，不会保存</small>}
            </span>
          </div>
          <div className="lb-line" style={{ ['--at' as string]: `${threshold}%`, ['--score' as string]: `${Math.max(0, Math.min(100, result?.score ?? 0))}%` }} aria-hidden><i className={passed ? 'yes' : 'no'} /><u /></div>
          <div className="row">
            <label className="row lb-pass">阈值<NumInput value={threshold} min={1} max={100} width={58} onChange={setThreshold} aria-label="参考阈值" /></label>
            <button className="btn" disabled={!frame || !!busy || !hasArea(edit.range) || (!ocr && !hasTemplate)} onClick={test}>
              {busy === 'test' ? <Spinner s={14} /> : <I.play s={13} />}测试当前画面
            </button>
          </div>
        </section>
        {snippet && <section className="lb-use" aria-label="脚本用法" data-tour="label-use">
          <pre>{snippet}</pre>
          <button className="btn icon" title="复制" aria-label="复制脚本用法" onClick={() => copyText(snippet).then(() => toast('已复制'))}><I.copy s={15} /></button>
          {!!saved?.usedBy?.length && <p>已用于{saved.usedBy.map((name) => `「${name.replace(/\.txt$/i, '')}」`).join('')}</p>}
        </section>}
      </div>}
      <DeskSide go={<>
        <GoStatus tone={status.tone} testId="label-status" alert={!!error} action={dirty ? <button className="btn" disabled={!!busy} onClick={revert}>{isNew ? '取消' : '还原'}</button> : undefined}><span title={problems.join('\n') || undefined}>{status.text}</span></GoStatus>
        <button className="btn primary lg" disabled={!edit || !dirty || problems.length > 0 || !!busy} onClick={save} data-tour="label-save">{busy === 'save' ? <Spinner /> : <I.save s={16} />}保存</button>
      </>}>
        <div className="lb-find">
          <FindBox value={query} onChange={setQuery} onFind={() => {}} placeholder="查找标签" label="查找标签" />
          <button className="btn" disabled={!!busy} onClick={() => select(NEW)} data-tour="label-new"><I.plus s={14} />新建</button>
        </div>
        <div className="lb-list" ref={listRef} role="listbox" aria-label="标签列表" data-tour="label-list">
          {isNew && <div role="option" aria-selected className="on"><Thumb glyph={<I.plus s={14} />} /><b>{edit?.name || '新标签'}</b><small>尚未保存</small></div>}
          {visible.map((l) => (
            <div key={l.name} role="option" aria-selected={l.name === sel} className={l.name === sel ? 'on' : undefined} onClick={() => select(l.name)}>
              <Thumb url={l.templateUrl} glyph={l.method === OCR_METHOD ? '文' : '?'} />
              <b>{l.name}{l.name === sel && dirty && <i className="dirty-dot" title="已修改，尚未保存" />}</b>
              {!!l.usedBy?.length && <small className="num">{l.usedBy.length} 个脚本</small>}
            </div>
          ))}
          {loaded && !labels.length && !isNew && <p>尚无搜图标签</p>}
          {loaded && labels.length > 0 && !visible.length && <p>没有名称含「{query}」的标签</p>}
        </div>

        {edit && <div className="lb-form">
          <Row label="名称" tour="label-name" bad={!!nameError}>
            <TextIn id="label-name" value={edit.name} placeholder="如「宝可表」" disabled={!!busy} aria-label="标签名称" aria-invalid={!!nameError} onChange={(e) => patch({ name: e.target.value })} />
            {saved && <button className="btn icon" disabled={!!busy} onClick={() => setConfirmDelete(true)} title="删除标签" aria-label="删除标签"><I.trash s={16} /></button>}
          </Row>
          {nameError && <p className="dk-note bad">{nameError}</p>}
          <Row label="方法" tour="label-method">
            <select id="label-method" className="sel" aria-label="匹配方法" title={method?.hint} value={edit.method} disabled={!!busy} onChange={(e) => { patch({ method: Number(e.target.value) }); setResult(null); }}>
              <optgroup label="图像匹配">{LABEL_METHODS.filter((m) => m.supported && m.id !== OCR_METHOD).map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}</optgroup>
              <optgroup label="文字"><option value={OCR_METHOD}>文字识别</option></optgroup>
              <optgroup label="兼容模式下不可用">{LABEL_METHODS.filter((m) => !m.supported).map((m) => <option key={m.id} value={m.id} disabled={m.id !== edit.method}>{m.name}</option>)}</optgroup>
            </select>
          </Row>
          {method && <p className={'dk-note lb-hint' + (method.supported ? '' : ' bad')}>{method.hint}</p>}
          {ocr ? (
            <Row label="文字" tour="label-text"><TextIn id="label-text" value={edit.text ?? ''} placeholder="期望识别到的文字" disabled={!!busy} aria-label="期望文字" onChange={(e) => patch({ text: e.target.value })} /></Row>
          ) : (
            <>
              <Row label="模板" tour="label-template">
                {template ? <span className="lb-tpl">
                  {draft && saved?.templateUrl && <img className="old" src={saved.templateUrl} alt="原模板" title="原模板" />}
                  <img className={draft ? 'new' : undefined} src={template} alt={draft ? '新截取的模板' : '模板'} />
                </span> : <span className="dim">{hasArea(edit.target) ? '尚未截取' : '框出目标后自动截取'}</span>}
                <button className="btn" disabled={!frame || !!busy || !hasArea(edit.target)} title={hasArea(edit.target) ? '自当前画面的目标区域截取' : '请先在画面上框出目标区域'}
                  onClick={() => capture(edit.target, stage.current?.displayedFrame() ?? null)}>
                  {busy === 'capture' ? <Spinner s={14} /> : <I.crop s={14} />}{template ? '重新截取' : '截取'}
                </button>
              </Row>
              {templateStale && <p className="dk-note bad">目标区域已改动，而模板仍取自旧位置，宜重新截取。</p>}
            </>
          )}
          <div className="lb-axes" aria-hidden>{SIDES.map(([k, l]) => <span key={k}>{l}</span>)}</div>
          <RectRow label={ocr ? '文字' : '目标'} name={areaName} color={COLORS.target} value={edit.target} bounds={bounds} disabled={!!busy}
            active={mode === 'target'} onFocus={() => setMode('target')} onChange={(target) => patch({ target })} />
          <RectRow label="范围" name="搜索范围" color={COLORS.range} dashed value={edit.range} bounds={bounds} disabled={!!busy}
            active={mode === 'range'} onFocus={() => setMode('range')} onChange={(range) => patch({ range })} />
          <div className="lb-pad">
            <span>四周留</span><NumInput value={pad} min={0} max={400} width={50} onChange={setPad} aria-label="四周留出的像素" /><span>像素</span>
            <button className="btn" disabled={!hasArea(edit.target) || !!busy} onClick={() => patch({ range: padRange(edit.target, pad, bounds) })} title="以目标区域为中心向四周扩展，得出搜索范围">生成范围</button>
          </div>
        </div>}
      </DeskSide>

      {pendingSelect !== null && (
        <Modal title="放弃未保存的修改？" width={420} onClose={() => setPendingSelect(null)} footer={<>
          <button className="btn" onClick={() => setPendingSelect(null)}>继续编辑</button>
          <button className="btn danger" onClick={() => { const name = pendingSelect; setPendingSelect(null); open(name === NEW ? null : labels.find((l) => l.name === name) ?? null); }}>放弃修改</button>
        </>}>
          <p style={{ margin: 0 }}>「{edit?.name || '新标签'}」的修改尚未保存，切换后将不予保留。</p>
        </Modal>
      )}
      {confirmDelete && saved && (
        <Modal title={`删除 ${saved.name}.IL？`} width={440} onClose={() => setConfirmDelete(false)} footer={<>
          <button className="btn" onClick={() => setConfirmDelete(false)}>取消</button>
          <button className="btn danger" disabled={!!busy} onClick={remove}>{busy === 'delete' && <Spinner s={12} />}删除</button>
        </>}>
          {saved.usedBy?.length
            ? <div className="callout warn"><I.warn s={15} /><span>下列脚本引用了 @{saved.name}，删除后运行至该行即会报错：{saved.usedBy.join('、')}</span></div>
            : <p style={{ margin: 0 }}>没有脚本引用此标签，删除后无法恢复。</p>}
        </Modal>
      )}
    </Desk>
  );
}

const Thumb = ({ url, glyph }: { url?: string; glyph: React.ReactNode }) => (url ? <img src={url} alt="" /> : <span className="glyph">{glyph}</span>);

/** 源像素矩形的一行：四个数值直接改，超出画面的部分自动收回。焦点落在哪一行，画面上就编辑哪一个框。 */
function RectRow({ label, name, color, dashed, value, bounds, onChange, disabled, active, onFocus }: {
  label: string; name: string; color: string; dashed?: boolean; value: Rect; bounds: { w: number; h: number };
  onChange: (r: Rect) => void; disabled?: boolean; active?: boolean; onFocus?: () => void;
}) {
  const set = (k: keyof Rect, v: number) => {
    const next = { ...value, [k]: v };
    next.x = Math.min(next.x, bounds.w - 1);
    next.y = Math.min(next.y, bounds.h - 1);
    next.w = Math.min(next.w, bounds.w - next.x);
    next.h = Math.min(next.h, bounds.h - next.y);
    onChange(next);
  };
  return (
    <div className={'dk-row lb-rect' + (active ? ' on' : '')} onFocusCapture={onFocus} role="group" aria-label={name}>
      <span className="k"><i className={'swatch' + (dashed ? ' dashed' : '')} style={{ color }} />{label}</span>
      <span className="v">{SIDES.map(([k, l]) => <NumInput key={k} value={value[k]} min={0} max={k === 'x' || k === 'w' ? bounds.w : bounds.h} disabled={disabled} aria-label={`${name} ${l}`} onChange={(v) => set(k, Math.round(v))} />)}</span>
    </div>
  );
}
