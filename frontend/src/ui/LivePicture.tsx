import { useEffect, useMemo, useRef, useState } from 'react';
import type { Rect } from '../contract/types';
import { isBlinkPhase, setUi, shallow, useEyePreview, usePreviewFrame, useStore } from '../store';
import { fmtInt } from '../lib/format';
import { EYE_INFO_KEY, saveFlag } from '../lib/ui-prefs';
import { Seed } from './common';
import { I } from './icons';
import { buildEyeOverlayRects, scoreView } from './MatchScore';
import { VideoStage, type StageFocus, type StageRect } from './VideoStage';
import { motionScale } from './RunBeads';

const EMPTY_STAGE_RECTS: StageRect[] = [];
/** 挑眼睛时画面推近到那块范围，离开时再拉回全景。没有要看的范围且没推近过时不干预玩家自己的缩放。 */
function useCloseUp(roi: Rect | undefined, w: number, h: number) {
  const key = roi ? [roi.x, roi.y, roi.w, roi.h].join() : '';
  const [focus, setFocus] = useState<StageFocus>();
  const cur = useRef<[number, number, number, number, number] | null>(null);
  useEffect(() => {
    if (!key && !cur.current) return;
    const full = [0, 0, w, h, 0], from = cur.current ?? full, to = key ? [...key.split(',').map(Number), 0.9] : full, scale = motionScale(), t0 = performance.now();
    let raf = 0;
    const step = (now: number) => {
      const t = scale ? Math.min(1, (now - t0) / (420 * scale)) : 1, k = 1 - (1 - t) ** 3, v = from.map((a, i) => a + (to[i] - a) * k) as [number, number, number, number, number];
      cur.current = v;
      if (t >= 1 && !key) { cur.current = null; setFocus({ rect: { x: 0, y: 0, w: 0, h: 0 }, pad: 0 }); return; }
      setFocus({ rect: { x: v[0], y: v[1], w: v[2], h: v[3] }, pad: v[4] });
      if (t < 1) raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
    return () => cancelAnimationFrame(raf);
  }, [key, w, h]);
  return focus;
}

/** 游戏实时画面与叠加信息，显示在监看栏里。 */
export function LivePicture() {
  // 眼睛识别只属于珍钻复刻：其他游戏不显示开关，也不画 ROI 与分数（FR-34）。
  const { overlay, devices, eyeInfo, eyeShow, eyeAvailable, task, live } = useStore((s) => ({ overlay: s.overlay, devices: s.devices, eyeInfo: s.ui.eyeInfo && s.ui.game === 'bdsp', eyeShow: !!s.ui.eyeShow && s.ui.game === 'bdsp', eyeAvailable: s.ui.game === 'bdsp', task: s.task, live: s.captureLive }), shallow);
  const closeUp = useStore((s) => s.ui.eyeShow === true && s.ui.game === 'bdsp');
  const frame = usePreviewFrame();
  useEyePreview(true);
  const rng = task?.status === 'running' || !live?.active ? overlay : live;
  const connected = devices.video.status === 'connected';
  const sv = scoreView(overlay.matchScore, overlay.threshold, overlay.matchReason);
  // 保持 rects 引用稳定，避免无关状态刷新触发 VideoStage 重复重绘整张画布。
  const rects = useMemo(() => {
    if (!(eyeInfo || eyeShow) || !connected || (!overlay.matchRoi && !overlay.matchAt)) return EMPTY_STAGE_RECTS;
    return buildEyeOverlayRects(overlay);
  }, [eyeInfo, eyeShow, connected, overlay.matchRoi, overlay.matchAt, overlay.matchScore, overlay.threshold, overlay.blinking]);
  const focus = useCloseUp(closeUp && connected ? overlay.matchRoi : undefined, devices.video.sourceWidth ?? 1920, devices.video.sourceHeight ?? 1080);
  return (
    <>
      {connected ? (
        <VideoStage frame={frame} sourceWidth={devices.video.sourceWidth} sourceHeight={devices.video.sourceHeight} rects={rects} focus={focus} interactive={false}>
          {eyeInfo && (
            <div className="ovl tl">
              <span className="pill"><span className="dim">Adv</span> <b className="num">{fmtInt(rng.adv)}</b></span>
              {rng.seed0 && !(task?.phase === 'capture') && (
                <div style={{ marginTop: 4 }}><span className="pill" style={{ fontSize: 11 }}><Seed v={rng.seed0} label="Seed0" /></span><br /><span className="pill" style={{ fontSize: 11, marginTop: 2 }}><Seed v={rng.seed1} label="Seed1" /></span></div>
              )}
            </div>
          )}
          <div className="ovl tr">
            {/* 数眨眼时最需要用分数判断模板是否对得上，两样都显示 */}
            {isBlinkPhase(task?.phase) && task?.capture && (
              <span className="pill">眨眼 <b className="num">{task.capture.done}/{task.capture.total}</b></span>
            )}
            {eyeInfo && (
              <span className="pill" title={sv.title} data-testid="mon-score"><span className={sv.cls}>{sv.text}</span><span className="dim">/ {overlay.threshold !== undefined ? overlay.threshold.toFixed(2) : '—'}</span></span>
            )}
            {eyeAvailable && <button
              type="button"
              className={'stage-eye' + (eyeInfo ? ' on' : '')}
              aria-pressed={eyeInfo}
              aria-label={eyeInfo ? '隐藏眼睛识别信息' : '显示眼睛识别信息'}
              title={eyeInfo ? '隐藏眼睛识别信息' : '显示眼睛识别信息：ROI 外框、匹配框、分数与 Adv。空闲时按当前页面的 Seed 配置预览'}
              data-testid="mon-eye-info"
              onClick={() => { saveFlag(EYE_INFO_KEY, !eyeInfo); setUi({ eyeInfo: !eyeInfo }); }}
            >
              {eyeInfo ? <I.eye s={14} /> : <I.eyeOff s={14} />}
            </button>}
          </div>
        </VideoStage>
      ) : (
        <div className="stage"><div className="no-video"><I.video s={28} /><span>视频源未连接</span><button className="btn sm" onClick={() => setUi({ popover: 'video' })}>连接视频源</button></div></div>
      )}
    </>
  );
}
