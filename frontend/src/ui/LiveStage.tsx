import { useLayoutEffect, useEffect, useMemo, useRef } from 'react';
import { isBlinkPhase, setUi, shallow, useEyePreview, usePreviewFrame, useStore } from '../store';
import { fmtInt } from '../lib/format';
import { EYE_INFO_KEY, saveFlag } from '../lib/ui-prefs';
import { Seed } from './common';
import { I } from './icons';
import { buildEyeOverlayRects, scoreView } from './MatchScore';
import { VideoStage, type StageRect } from './VideoStage';

const EMPTY_STAGE_RECTS: StageRect[] = [];
// 服务端渲染（测试）没有布局副作用，改用 useEffect 避免告警。
const useDomLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect;

/** 上一处画面卸载时的位置与时刻，供接手的画面从那里展开。 */
let lastBox: { rect: DOMRect; at: number } | null = null;

/** 画面在监看栏和运行页之间换位时，从旧位置平滑放大或收回。只做一次变换，不改布局尺寸。 */
function useStageHandoff() {
  const ref = useRef<HTMLDivElement>(null);
  useDomLayoutEffect(() => {
    const el = ref.current;
    if (!el || typeof el.animate !== 'function') return;
    // 接手时旧画面可能还没卸载（同一次提交里先挂新的），优先取它的实际位置。
    const other = [...document.querySelectorAll<HTMLElement>('[data-live-picture]')].find((node) => node !== el);
    const from = other?.getBoundingClientRect() ?? (lastBox && performance.now() - lastBox.at < 400 ? lastBox.rect : null);
    const to = el.getBoundingClientRect();
    const scale = Number(getComputedStyle(document.documentElement).getPropertyValue('--motion-scale')) || 0;
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (from?.width && to.width && scale > 0 && !reduced) {
      el.animate([
        { transformOrigin: '0 0', transform: `translate(${from.left - to.left}px, ${from.top - to.top}px) scale(${from.width / to.width}, ${from.height / to.height})` },
        { transformOrigin: '0 0', transform: 'none' },
      ], { duration: 420 * scale, easing: 'cubic-bezier(0.2, 0.8, 0.2, 1)' });
    }
    return () => { lastBox = { rect: el.getBoundingClientRect(), at: performance.now() }; };
  }, []);
  return ref;
}

/** 游戏实时画面与叠加信息。监看栏和运行页共用，同一时刻只应有一处在显示。`quiet` 时不叠加眨眼计数（运行页下方已经有大字）。 */
export function LivePicture({ quiet }: { quiet?: boolean } = {}) {
  const ref = useStageHandoff();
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
    <div ref={ref} className="live-picture" data-live-picture="">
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
            {!quiet && isBlinkPhase(task?.phase) && task?.capture ? (
              <span className="pill">眨眼 <b className="num">{task.capture.done}/{task.capture.total}</b></span>
            ) : eyeInfo && (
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
    </div>
  );
}

/**
 * 运行页的画面舞台。运行时画面是最直接的证据，在页面里放大显示，右侧监看栏让位。
 * 玩家收起画面（与监看栏共用同一项偏好）后只留状态；眼睛框选占用画面时也让给框选工作区。
 */
export function RunStage() {
  const collapsed = useStore((s) => s.preferences?.monitorCollapsed ?? false);
  const framing = useStore((s) => !!s.framing);
  useDomLayoutEffect(() => {
    setUi({ runStage: collapsed ? 'hidden' : 'shown' });
    return () => setUi({ runStage: 'off' });
  }, [collapsed]);
  if (collapsed || framing) return null;
  return <div className="live-stage" data-testid="run-stage" data-tour="monitor-video"><LivePicture quiet /></div>;
}
