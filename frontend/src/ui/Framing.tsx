import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { PreviewFrame, Rect, VideoOverlay } from '../contract/types';
import {
  captureEyeSnapshot, captureEyeTemplate, getState, openEyeCanvas, ownsEyeSnapshot,
  patchFraming, releaseEyeSnapshot, setUi, updateSeedEdit, usePreviewFrame, useStore,
} from '../store';
import { VideoStage, type StageFocus, type StageHandle, type StageRect } from './VideoStage';
import { I, Spinner } from './icons';
import { NumInput } from './common';
import { followRange } from '../lib/geometry';
import type { Pt } from '../lib/geometry';
import { errorText } from '../lib/frames';
import { PALETTE } from './palette';

const EMPTY: Rect = { x: 0, y: 0, w: 0, h: 0 };
const SOURCE_LOST = '视频源已切换或断开，请点「重拍一帧」后重新框选。';

/**
 * 眼睛弹窗左侧的画布。打开时抓拍一张原图定格，眼睛框与范围框同时显示、都能拖边角调整；
 * 在空白处拖动画出当前所选的那个框。松手即从定格原图截取模板，结果直接写进配置草稿。
 * match 是按当前草稿算出的匹配结果，草稿刚改动、新结果未到时不传。
 */
export function FramingWorkspace({ disabled, match, onShooting }: {
  disabled?: boolean; match?: VideoOverlay;
  /** 抓拍开始与结束时回报，弹窗据此推迟保存 */
  onShooting?: (shooting: boolean) => void;
}) {
  const f = useStore((s) => s.framing);
  const live = usePreviewFrame();
  const video = useStore((s) => s.devices.video);
  const cfg = useStore((s) => s.seedEdit?.cfg);
  const stage = useRef<StageHandle>(null);
  const [still, setStill] = useState<PreviewFrame | null>(null);
  const [capturingStill, setCapturing] = useState(false);
  const setCapturingStill = (on: boolean) => { setCapturing(on); onShooting?.(on); };
  const [cursor, setCursor] = useState<Pt | null>(null);
  const [zoom, setZoom] = useState(1);
  const [focus, setFocus] = useState<StageFocus>();
  // 拖动途中的框只留在画布里，松手后才写入草稿，避免每移动一像素都重算匹配或截取模板。
  const [moving, setMoving] = useState<{ id: string; rect: Rect } | null>(null);
  const operation = useRef(0);
  const attempted = useRef(false);
  useEffect(() => {
    // 像素走查只在开发服务器暴露，关闭画布时不保留旧视图。
    if (!import.meta.env.DEV) return;
    (window as any).__framingStage = stage;
    return () => { if ((window as any).__framingStage === stage) delete (window as any).__framingStage; };
  }, []);

  const hasEdit = !!cfg;
  useEffect(() => {
    // 弹窗打开即可框选。草稿被另一次编辑替换时画布状态随之清空，这里按新草稿重新打开。
    if (!f && hasEdit) openEyeCanvas();
  }, [f, hasEdit]);

  const videoConnected = video.status === 'connected';
  const takeSnapshot = async (autoFocus: boolean) => {
    if (!f || !videoConnected) return;
    attempted.current = true;
    const op = ++operation.current;
    if (f.error) patchFraming({ error: '' });
    setCapturingStill(true);
    try {
      const snap = await captureEyeSnapshot(f.seq);
      if (op !== operation.current) return;
      if (!snap) {
        patchFraming({ error: SOURCE_LOST });
        return;
      }
      setStill(snap);
      // 重拍多半是因为刚好拍到眨眼：本次已经截过的框，在新画面的同一位置重新截一次。
      const { framing, seedEdit } = getState();
      if (framing?.tplRect && (framing.tplDirty || (!autoFocus && seedEdit?.template))) {
        patchFraming({ tplDirty: true });
        void captureEyeTemplate();
      }
    } catch (error: unknown) {
      // SPEC-15：实时预览图未经原图定格，不能作为模板抓拍失败时的备选。
      if (op === operation.current) patchFraming({ error: `${errorText(error)} 请确认视频源已连接后点「重拍一帧」。` });
    } finally {
      if (op === operation.current) {
        setCapturingStill(false);
        // SPEC-15：只有当前抓拍可以请求聚焦。正常重拍保留玩家视角，首帧尺寸由画布自己等待。
        const roi = getState().seedEdit?.cfg.roi;
        if (autoFocus && roi) setFocus({ rect: roi, pad: 0.5 });
      }
    }
  };

  useLayoutEffect(() => {
    if (!f) return;
    attempted.current = false;
    setStill(null);
    setMoving(null);
    setCapturingStill(false);
    void takeSnapshot(true);
    return () => {
      operation.current++;
      releaseEyeSnapshot(f.seq);
    };
  }, [f?.seq]);

  useEffect(() => {
    // 先打开弹窗再连视频时等首帧。失败后由玩家重拍，持续推帧不触发重复抓拍。
    if (f && !attempted.current && live && videoConnected) void takeSnapshot(true);
  }, [live, videoConnected]);

  const at = (match?.matchScore ?? 0) >= (cfg?.threshold ?? 1) ? match?.matchAt : undefined;
  useEffect(() => {
    // 已有模板时，把它在画面上匹配到的位置当作眼睛框的起点。分数不够说明位置不可信，留给玩家自己画。
    if (f && !f.tplRect && at) patchFraming({ tplRect: { ...at } });
  }, [f?.seq, f?.tplRect, at]);

  if (!f || !cfg) return null;
  const sw = still?.sourceWidth ?? video.sourceWidth ?? live?.sourceWidth ?? 1920;
  const sh = still?.sourceHeight ?? video.sourceHeight ?? live?.sourceHeight ?? 1080;
  const sourceLost = !!still && !ownsEyeSnapshot(still);
  const mode = f.mode;

  const retake = () => {
    if (capturingStill) return;
    // 换源后原坐标不再对应同一位置，眼睛框要在新画面上重新画。
    if (sourceLost) patchFraming({ tplRect: null, tplDirty: false });
    void takeSnapshot(sourceLost);
  };
  const setRect = (id: string, rect: Rect) => {
    if (id === 'roi') return updateSeedEdit({ roi: rect });
    // 误拖出的细条截不出模板。保留原来的框和范围，并说明原因。
    if (rect.w < 2 || rect.h < 2) return patchFraming({ error: '眼睛框太小，宽高至少各 2 像素。请重新框住眼睛。' });
    patchFraming({ tplRect: rect, tplDirty: true, error: '' });
    const roi = followRange(cfg.roi, rect, sw, sh);
    if (roi !== cfg.roi) updateSeedEdit({ roi });
    void captureEyeTemplate();
  };

  const roi = moving?.id === 'roi' ? moving.rect : cfg.roi;
  const eye = moving?.id === 'tpl' ? moving.rect : f.tplRect ?? EMPTY;
  // 框选期间不在画布内绘制遮挡眼睛的标签，两个框靠颜色与右侧条目对应。当前模式的框最后画，压在上面。
  const roiBox: StageRect = { id: 'roi', rect: roi, color: PALETTE.sig, editable: mode === 'roi' ? true : 'edges' };
  const eyeBox: StageRect = { id: 'tpl', rect: eye, color: PALETTE.gold, editable: mode === 'template' ? true : 'edges' };
  const rects = f.locked ? [roiBox] : mode === 'roi' ? [eyeBox, roiBox] : [roiBox, eyeBox];
  const active = mode === 'roi' ? roi : eye;
  const drawing = mode === 'roi' ? '眼睛范围' : '眼睛';

  return (
    <div className="eyec" aria-label="框选眼睛" role="group" data-testid="framing" data-mode={mode}>
      <div className="eyec-h">
        <div className="seg" role="tablist" aria-label="拖动时画哪个框">
          <button role="tab" aria-selected={mode === 'template'} className={mode === 'template' ? 'on' : ''} disabled={f.locked}
            title={f.locked ? '这份配置使用内置眼睛模板，不能替换' : '在画面上拖一个框，框住睁开的眼睛'}
            onClick={() => patchFraming({ mode: 'template' })} data-testid="mode-template">
            {f.locked ? <I.lock s={11} /> : <i className="eyec-key tpl" />}框眼睛
          </button>
          <button role="tab" aria-selected={mode === 'roi'} className={mode === 'roi' ? 'on' : ''}
            title="程序只在这个范围里找眼睛" onClick={() => patchFraming({ mode: 'roi' })} data-testid="mode-roi">
            <i className="eyec-key roi" />框范围
          </button>
        </div>
        <span className="eyec-tip ellipsis">{mode === 'template' ? '框住睁开的眼睛，松手就截好' : '框住眼睛会出现的地方，四周留点余量'}</span>
        <button className="btn sm" disabled={capturingStill || disabled || !videoConnected} onClick={retake} title="重新定格当前画面，刚好拍到眨眼时用" data-testid="framing-retake">
          {capturingStill ? <Spinner s={12} /> : <I.refresh s={13} />}重拍一帧
        </button>
      </div>

      <div className="eyec-stage">
        {videoConnected && still ? (
          <VideoStage
            ref={stage}
            frame={still}
            focus={focus}
            sourceWidth={sw}
            sourceHeight={sh}
            interactive={!sourceLost && !disabled}
            rects={rects}
            drawable
            onCursor={setCursor}
            onViewChange={(v) => setZoom(v.scale)}
            ariaLabel={`框选${drawing}`}
            onRectChange={(id, rect, final) => {
              setMoving(final ? null : { id, rect });
              if (final) setRect(id, rect);
            }}
            onRectCancel={() => setMoving(null)}
          />
        ) : (
          <div className="stage">
            <div className="no-video">
              <I.video s={28} />
              <span>{videoConnected ? (f.error ? '请重拍一帧' : '正在定格画面…') : '视频源未连接'}</span>
              {!videoConnected && <button className="btn sm" onClick={() => setUi({ popover: 'video' })}>连接视频源</button>}
            </div>
          </div>
        )}
        <div className="zoombar">
          <button className="btn ghost icon sm" title="缩小" aria-label="缩小" onClick={() => stage.current?.zoomBy(1 / 1.5)}><I.zoomout s={14} /></button>
          <span className="num dim" style={{ width: 40, textAlign: 'center', fontSize: 11.5 }}>{Math.round(zoom * 100)}%</span>
          <button className="btn ghost icon sm" title="放大" aria-label="放大" onClick={() => stage.current?.zoomBy(1.5)}><I.zoomin s={14} /></button>
          <button className="btn ghost xs" title="完整画面（双击画面）" onClick={() => stage.current?.fit()}><I.fit s={12} />全图</button>
          <button className="btn ghost xs" title="放大居中到当前的框" onClick={() => stage.current?.zoomTo(active.w ? active : cfg.roi, mode === 'template' && active.w ? 1.2 : 0.5)} data-testid="zoom-sel"><I.target s={12} />选框</button>
        </div>
        <div className="coord" data-testid="coord">
          {cursor ? `${Math.floor(cursor.x)}, ${Math.floor(cursor.y)}` : '—'} · {sw}×{sh}
        </div>
      </div>
      {(f.error || sourceLost) && <div className="callout warn eyec-err" role="alert">{f.error || SOURCE_LOST}</div>}
      <RectInputs r={active} sw={sw} sh={sh} disabled={disabled || !active.w} onChange={(rect) => setRect(mode === 'roi' ? 'roi' : 'tpl', rect)} />
    </div>
  );
}

function RectInputs({ r, sw, sh, disabled, onChange }: { r: Rect; sw: number; sh: number; disabled?: boolean; onChange: (r: Rect) => void }) {
  const f = (k: keyof Rect, label: string, max: number) => (
    <label>
      {label}
      <NumInput value={r[k]} min={k === 'w' || k === 'h' ? 2 : 0} max={max} disabled={disabled} onChange={(v) => onChange({ ...r, [k]: v })} className="sm mono" />
    </label>
  );
  return (
    <div className="rect-inputs">
      {f('x', 'X', Math.max(0, sw - r.w))}
      {f('y', 'Y', Math.max(0, sh - r.h))}
      {f('w', '宽', Math.max(2, sw - r.x))}
      {f('h', '高', Math.max(2, sh - r.y))}
      <span className="rect-keys dim">滚轮缩放，右键拖动画面，方向键移 1 像素（<kbd>Shift</kbd> 10 像素，<kbd>Alt</kbd> 改大小）</span>
    </div>
  );
}
