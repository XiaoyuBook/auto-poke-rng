import { useMemo } from 'react';
import { isBlinkPhase, setUi, shallow, useEyePreview, usePreviewFrame, useStore } from '../store';
import { fmtInt } from '../lib/format';
import { EYE_INFO_KEY, saveFlag } from '../lib/ui-prefs';
import { Seed } from './common';
import { I } from './icons';
import { buildEyeOverlayRects, scoreView } from './MatchScore';
import { VideoStage, type StageRect } from './VideoStage';

const EMPTY_STAGE_RECTS: StageRect[] = [];
/** 游戏实时画面与叠加信息，显示在监看栏里。 */
export function LivePicture() {
  // 眼睛识别只属于珍钻复刻：其他游戏不显示开关，也不画 ROI 与分数（FR-34）。
  const { overlay, devices, eyeInfo, eyeAvailable, task, live } = useStore((s) => ({ overlay: s.overlay, devices: s.devices, eyeInfo: s.ui.eyeInfo && s.ui.game === 'bdsp', eyeAvailable: s.ui.game === 'bdsp', task: s.task, live: s.captureLive }), shallow);
  const frame = usePreviewFrame();
  useEyePreview(true);
  const rng = task?.status === 'running' || !live?.active ? overlay : live;
  const connected = devices.video.status === 'connected';
  const sv = scoreView(overlay.matchScore, overlay.threshold, overlay.matchReason);
  // 保持 rects 引用稳定，避免无关状态刷新触发 VideoStage 重复重绘整张画布。
  const rects = useMemo(() => {
    if (!eyeInfo || !connected || (!overlay.matchRoi && !overlay.matchAt)) return EMPTY_STAGE_RECTS;
    return buildEyeOverlayRects(overlay);
  }, [eyeInfo, connected, overlay.matchRoi, overlay.matchAt, overlay.matchScore, overlay.threshold, overlay.blinking]);
  return (
    <>
      {connected ? (
        <VideoStage frame={frame} sourceWidth={devices.video.sourceWidth} sourceHeight={devices.video.sourceHeight} rects={rects} interactive={false}>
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
