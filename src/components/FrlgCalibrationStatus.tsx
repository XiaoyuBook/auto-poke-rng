import type { FrlgCalibrationRequest, FrlgRunState } from '../frlgExecution';

const evidenceLabels: Record<string, string> = { independent_landing: '独立落点', seed_only: '仅 Seed 可判定', ambiguous: '多候选待消歧', unknown: '未判定' };
const stateLabels: Record<string, string> = { OBSERVE: '观察实际落点', HOLD: '保持当前参数', PROBE: '验证候选参数', VERIFY: '恢复后重新观察', RECOVER: '恢复校准', SUCCESS: '目标已出闪' };
const requestText = (value: FrlgCalibrationRequest) => `Seed ${value.seedMs} ms · F1 ${value.f1} 帧 · TV ${value.tv} 帧 · F2 ${value.f2} ADV · 菜单${value.menu ? '开' : '关'}`;

export function FrlgCalibrationStatus({ calibration }: { calibration?: FrlgRunState['calibration'] }) {
  const observation = calibration?.pending ? undefined : calibration?.observation;
  const title = calibration?.action === 'ROLLBACK' ? '已回退基线'
    : calibration?.action === 'MODEL_REBUILD' ? '等待重新验证响应'
      : stateLabels[calibration?.state || ''] || '等待开始';
  const changed = calibration?.executedRequest && calibration.nextRequest
    && requestText(calibration.executedRequest) !== requestText(calibration.nextRequest);
  return <section className="frlg-calibration-status" aria-label="V2 校准状态">
    <header><strong>{title}</strong><span>本次已完成 {calibration?.attempts ?? 0} 轮{calibration?.pending && calibration.activeRound ? ` · 第 ${calibration.activeRound} 轮执行中` : ''}</span></header>
    <p>{calibration?.reason || '开始运行后，展示实际落点与参数调整过程。'}</p>
    {calibration?.executedRequest && <dl className="frlg-calibration-requests"><div><dt>本轮执行</dt><dd>{requestText(calibration.executedRequest)}</dd></div>
      {changed && <div><dt>下一轮</dt><dd>{requestText(calibration.nextRequest!)}</dd></div>}
    </dl>}
    <p className="frlg-calibration-budget">保持剩余 {calibration?.holdRemaining ?? 0} 轮 · 探测剩余 {calibration?.probeRemaining ?? 0} 轮{calibration?.totalAttempts !== undefined ? ` · 累计已完成 ${calibration.totalAttempts} 轮` : ''}</p>
    <details className="frlg-calibration-details"><summary>查看落点与校准详情</summary>
      <dl className="frlg-bingo-metrics frlg-calibration-metrics">
        <div><dt>实际 ADV</dt><dd>{observation?.actualAdv ?? '未判定'}</dd></div>
        <div><dt>实际 Seed 索引</dt><dd>{observation?.seedIndex ?? '未判定'}</dd></div>
        <div><dt>Seed 索引误差</dt><dd>{observation?.seedError ?? '未判定'}</dd></div>
        <div><dt>总 ADV 误差</dt><dd>{observation?.advError ?? '未判定'}</dd></div>
        <div><dt>整圈 q</dt><dd>{observation?.q ?? '未判定'}</dd></div>
        <div><dt>圈内 r</dt><dd>{observation?.r ?? '未判定'}</dd></div>
      </dl>
      <p>观察：{evidenceLabels[observation?.confidence || 'unknown'] || '未判定'}</p>
      {observation?.confidence !== 'independent_landing' && observation?.frameBounds && <p>候选范围：ADV 误差 {observation.frameBounds.advErrorMin}..{observation.frameBounds.advErrorMax}；圈位 {observation.frameBounds.circleMin}..{observation.frameBounds.circleMax}。实际 ADV 仍未确定。</p>}
      <p>图中按实际执行参数分别统计本次近 24 轮观察；未判定候选不补点。目标出闪后直接成功，无需反查。</p>
    </details>
  </section>;
}
