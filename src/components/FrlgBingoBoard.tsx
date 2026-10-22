import { useState } from 'react';
import type { FrlgBingoState } from '../frlgExecution';

const axis = [-4, -3, -2, -1, 0, 1, 2, 3, 4];
const signed = (value: number) => value > 0 ? `+${value}` : String(value);

export function FrlgBingoBoard({ state, startedRounds, compact = false, controllerVersion }: { state?: FrlgBingoState | null; startedRounds?: number; compact?: boolean; controllerVersion?: number }) {
  const [selection, setSelection] = useState<{ seed: number; frame: number; scope: string } | null>(null);
  const scope = state?.scope ? JSON.stringify(state.scope.request) : '';
  const v2Mode = controllerVersion === 2 || state?.source === 'calibration_v2';
  const observed = !!state && state.observed !== false;
  const observationMode = state?.version === 2;
  const located = observed && state.current.hasPoint !== false;
  const cells = state?.grid.flat() || axis.flatMap(seed => axis.map(frame => ({ seed, frame, count: 0, marker: '' })));
  const total = cells.reduce((sum, cell) => sum + cell.count, 0);
  const tvTotal = state?.tv.cells?.reduce((sum, cell) => sum + cell.count, 0) || 0;
  const tvMode = !!state?.context.enterTv;
  const frameLabel = v2Mode ? tvMode ? '圈内偏差' : 'ADV 偏差' : tvMode ? '剩余帧偏差' : '帧偏差';
  const tvFrameCost = state?.context.tvFrameCost;
  const unit = v2Mode ? 'ADV' : '帧';
  const tvPrediction = state && state.tv.radius >= 0 ? `预测 ${signed(state.tv.prediction)} ± ${state.tv.radius} 周期` : '预测待积累';
  const tvMax = Math.max(1, ...(state?.tv.cells?.map(cell => cell.count) || []));
  const frameAxis = state?.axes?.frame || axis, seedAxis = state?.axes?.seed || axis;
  const x = (frame: number) => 92 + (frame - frameAxis[0]) / (frameAxis.at(-1)! - frameAxis[0]) * 336;
  const y = (seed: number) => 46 + (seed - seedAxis[0]) / (seedAxis.at(-1)! - seedAxis[0]) * 240;
  const plotTop = 31;
  const plotBottom = 301;
  const max = Math.max(1, ...cells.map(cell => cell.count));
  const hitCells = cells.filter(cell => cell.count > 0);
  // Draw the reference grid first so its empty cells cannot cover real hits.
  const displayCells = v2Mode ? [...cells.filter(cell => cell.count === 0), ...hitCells] : cells;
  const selected = selection?.scope === scope ? cells.find(cell => cell.seed === selection.seed && cell.frame === selection.frame) : undefined;
  const prediction = state?.prediction;
  const predictionVisible = prediction && prediction.frameRadius >= 0 && prediction.seedRadius >= 0 && prediction.frame + prediction.frameRadius >= -4 && prediction.frame - prediction.frameRadius <= 4 && prediction.seed + prediction.seedRadius >= -4 && prediction.seed - prediction.seedRadius <= 4;
  const currentVisible = located && (v2Mode ? state.current.seed >= seedAxis[0] && state.current.seed <= seedAxis.at(-1)!
    && state.current.frame >= frameAxis[0] && state.current.frame <= frameAxis.at(-1)!
    : axis.includes(state.current.seed) && axis.includes(state.current.frame));
  const stable = observed && [1, 2].includes(state.stable.type) && state.stable.count >= state.stable.threshold;
  const status = !observed ? '等待校准' : v2Mode && state.current.success ? '目标已出闪'
    : v2Mode && state.current.pending ? '本轮执行中' : !located ? '候选待消歧' : state.current.confirmed === false ? '落点待确认'
      : v2Mode ? '本轮独立落点' : stable ? '检测到稳定簇' : !currentVisible ? '已反查 · 落点在图外' : state.current.inRange ? `本轮已计入${tvMode ? '二维图' : ''}` : `本轮未计入${tvMode ? '二维图' : ''}`;
  const metrics = <dl className="frlg-bingo-metrics">
    <div><dt>{v2Mode ? 'Seed 偏差' : '本轮 Seed 偏差'}</dt><dd>{(v2Mode ? state?.current.seedKnown : located) ? signed(state!.current.hitSeed) : '—'}<small> 个</small></dd></div>
    <div><dt>{v2Mode ? '总 ADV 偏差' : '本轮总帧偏差'}</dt><dd>{(v2Mode ? state?.current.frameKnown : located) ? signed(state!.current.hitFrame) : '—'}<small> {v2Mode ? 'ADV' : '帧'}</small></dd></div>
    {!compact && <div><dt>{observationMode ? '二维图内落点样本' : '二维图内有效样本'}</dt><dd>{total}<small> 次</small></dd></div>}
  </dl>;
  const tvPanel = state?.tv.enabled && <section className="frlg-bingo-tv" aria-label="TV 周期偏差分布" title={`${tvFrameCost && tvFrameCost > 0 ? `每周期 ${tvFrameCost} ${unit} · ` : ''}${v2Mode ? '实际观察' : tvPrediction}`}>
    <header><strong>{v2Mode ? 'TV 整圈偏差' : 'TV 周期偏差'}</strong><small>{compact ? (v2Mode ? state.tv.hasCurrent : located) ? `${signed(state.tv.current)} 周期` : '等待落点' : `${tvFrameCost && tvFrameCost > 0 ? `每周期 ${tvFrameCost} ${v2Mode ? 'ADV' : '帧'} · ` : ''}${v2Mode ? '实际观察' : tvPrediction}`}</small></header>
    <div className="frlg-tv-track">{state.tv.cells.map(cell => <div key={cell.frame} className={`${Math.abs(cell.frame-state.tv.prediction) <= state.tv.radius ? 'is-predicted' : ''} ${(v2Mode ? state.tv.hasCurrent : located) && cell.frame === state.tv.current ? 'is-current' : ''} ${cell.marker === 'ｘ' ? 'is-excluded' : ''}`} title={`TV 偏差 ${signed(cell.frame)} 周期，累计 ${cell.count} 次`}>
      <strong>{cell.count || '·'}{!compact && <small> 次</small>}</strong>
      {compact && <span className="frlg-tv-bar-space" aria-hidden="true"><i style={{height:`${Math.max(2, cell.count / tvMax * 34)}px`}}/></span>}
      <small>{signed(cell.frame)}{!compact && ' 周期'}</small>
    </div>)}</div>
    <p className="frlg-bingo-sample-caption">{v2Mode ? `同参数整圈观察 ${tvTotal} 次` : observationMode ? `落点样本 ${tvTotal} 次 · 校准图内样本 ${state.tv.calibrationCount ?? 0} 次` : `有效样本 ${tvTotal} 次`}</p>
  </section>;
  return <section className={`frlg-bingo-state${compact ? ' is-compact' : ''}${v2Mode ? ' is-v2' : ''}`} aria-label="BINGO 状态">
    <header className="frlg-bingo-heading"><div><strong>{compact ? 'BINGO 状态' : `Seed 与${frameLabel}分布`}</strong>{compact ? observed && <span className="frlg-bingo-total" title={v2Mode ? '仅展示本次运行、相同实际执行参数、近 24 轮的独立落点，不代表校准验收票数' : observationMode ? '已确认且落在二维图范围内的落点，冻结校准的观测也会计入' : '可信且落在二维图范围内的校准样本，不代表总轮数'}>{v2Mode ? '同参数落点' : observationMode ? '图内落点' : '图内有效样本'} {total} 次</span> : <span>横轴为{frameLabel}，纵轴为 Seed 偏差</span>}</div><span className={`frlg-bingo-badge ${observed && state.current.inRange ? 'is-good' : ''}`}>{status}</span></header>
    {!compact && <div className="frlg-bingo-explanation">
      {startedRounds !== undefined && <strong>本次运行已开始 {startedRounds} 轮（含当前轮）</strong>}
      <span>{tvMode ? '上下两图展示同批观测的不同偏差，样本数有重叠，不能相加作为总轮数。' : observationMode ? '已确认落点按图内坐标累计，校准采样单独统计。' : '图内有效样本仅统计可信且落在坐标范围内的校准，不代表总轮数。'}</span>
    </div>}
    {v2Mode && state?.scope ? <p className="frlg-bingo-sample-caption">同参数近 {state.scope.window} 轮 · 已反查 {state.reverseCount ?? 0} 次 · 待判定 {state.unconfirmedCount ?? 0} 次{state.scope.unlocated > 0 ? ` · Seed 坐标待定 ${state.scope.unlocated} 次` : ''}{(state.outsideCount ?? 0) > 0 ? ' · 坐标轴已缩放' : ''}</p>
      : observed && state.reverseCount !== undefined && <p className="frlg-bingo-sample-caption" title="图外和未确认落点不增加主图的落点次数">{observationMode ? `反查轮次 ${state.reverseCount} 次 · 已确认 ${state.confirmedCount ?? 0} 次 · 待确认 ${state.unconfirmedCount ?? 0} 次` : `反查记录 ${state.reverseCount} 次`} · 图外 {state.outsideCount ?? 0} 次</p>}
    {!v2Mode && observationMode && observed && <p className="frlg-bingo-sample-caption">校准图内样本 {state.calibrationCount ?? 0} 次{state.calibration?.reason ? ` · 本轮${state.calibration.reason}` : ''}</p>}
    <div className="frlg-bingo-layout">
    {!compact && metrics}
    {compact && observed && <aside className="frlg-bingo-rail" aria-label="本轮校准结果">{metrics}{tvPanel}</aside>}
    {!compact && tvMode && <p className="frlg-bingo-decomposition">{located && tvFrameCost && tvFrameCost > 0
      ? `本轮${v2Mode ? 'ADV' : '帧'}偏差拆分：${signed(state.current.hitFrame)} ${unit} = ${signed(state.tv.current)} 周期 × ${tvFrameCost} ${unit} + (${signed(state.current.frame)} ${unit})`
      : v2Mode ? '总 ADV 偏差 = 整圈偏差 × 每周期 ADV + 圈内偏差' : '总帧偏差 = TV 周期偏差 × 每周期帧数 + 剩余帧偏差'}<span>{v2Mode ? '圈内偏差为 0，也可能存在整圈偏差。' : '上方剩余帧为 0，也可能存在 TV 周期偏差。'}</span></p>}
    <div className={`frlg-bingo-plot ${observed ? '' : 'is-empty'}`}>
      <svg viewBox="0 0 490 342" role="group" aria-label={v2Mode ? 'Seed 与 ADV 偏差命中分布图' : 'Seed 与帧偏差命中分布图'}>
        <text x="20" y="20" className="bingo-axis-title">Seed 偏差</text>
        {frameAxis.map(value => <g key={`frame:${value}`} className="bingo-grid-line">
          <line x1={x(value)} x2={x(value)} y1={plotTop} y2={plotBottom} className={value === 0 ? 'is-zero' : ''}/>
          <text x={x(value)} y="320" textAnchor="middle">{signed(value)}</text>
        </g>)}
        {seedAxis.map(value => <g key={`seed:${value}`} className="bingo-grid-line"><line x1="71" x2="449" y1={y(value)} y2={y(value)} className={value === 0 ? 'is-zero' : ''}/><text x="57" y={y(value) + 4} textAnchor="end">{signed(value)}</text></g>)}
        <text x="449" y="339" textAnchor="end" className="bingo-axis-title">{frameLabel}{tvMode && !compact ? '（扣除 TV 整周期）' : ''}</text>
        {predictionVisible && observed && <rect className="bingo-prediction" x={x(Math.max(-4, prediction.frame - prediction.frameRadius)) - 20} y={y(Math.max(-4, prediction.seed - prediction.seedRadius)) - 14}
          width={(Math.min(4, prediction.frame + prediction.frameRadius) - Math.max(-4, prediction.frame - prediction.frameRadius) + 1) * 42 - 2}
          height={(Math.min(4, prediction.seed + prediction.seedRadius) - Math.max(-4, prediction.seed - prediction.seedRadius) + 1) * 30 - 2} rx="8"/>}
        {stable && <line className="bingo-stable-line" x1={state.stable.type === 1 ? 71 : x(state.stable.frame)} x2={state.stable.type === 1 ? 449 : x(state.stable.frame)} y1={state.stable.type === 1 ? y(state.stable.seed) : plotTop} y2={state.stable.type === 1 ? y(state.stable.seed) : plotBottom}/>}
        {displayCells.map(cell => {
          const current = currentVisible && cell.seed === state.current.seed && cell.frame === state.current.frame;
          const interactive = !(compact && !observed) && (!v2Mode || cell.count > 0);
          const nearest = v2Mode && cell.count > 0 ? Math.min(...hitCells.filter(other => other !== cell)
            .map(other => Math.hypot(x(other.frame) - x(cell.frame), y(other.seed) - y(cell.seed)))) : Infinity;
          const markerScale = Math.min(1, nearest / 28);
          const radius = cell.count ? (5 + Math.sqrt(cell.count / max) * 6) * markerScale : compact ? 1.4 : 2;
          const outlineRadius = Math.min(14, nearest * .46);
          const label = `Seed 偏差 ${signed(cell.seed)}，${frameLabel} ${signed(cell.frame)}，累计命中 ${cell.count} 次${current ? '，本轮落点' : ''}`;
          return <g key={`${cell.seed}:${cell.frame}`} className={`bingo-point${interactive ? '' : ' is-reference'}`} role={interactive ? 'button' : undefined} tabIndex={interactive ? 0 : -1} aria-label={label} aria-pressed={interactive ? selected === cell : undefined}
            onClick={interactive ? () => setSelection({ seed: cell.seed, frame: cell.frame, scope }) : undefined} onKeyDown={interactive ? event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); setSelection({ seed: cell.seed, frame: cell.frame, scope }); } } : undefined}>
            <title>{label}{cell.seed === 0 && cell.frame === 0 ? ' · 目标中心' : ''}{state?.seedText?.[cell.seed + 4] ? ` · ${state.seedText[cell.seed + 4]}` : ''}</title>
            {interactive && (v2Mode ? <circle cx={x(cell.frame)} cy={y(cell.seed)} r={Math.min(20, nearest * .48)} className="bingo-point-area"/>
              : <rect x={x(cell.frame)-20} y={y(cell.seed)-14} width="40" height="28" rx="5" className="bingo-point-area"/>)}
            <circle cx={x(cell.frame)} cy={y(cell.seed)} r={radius} className={cell.count ? 'bingo-hit' : 'bingo-dot'}/>
            {cell.count > 0 && (!v2Mode || radius >= 4) && <text x={x(cell.frame)} y={y(cell.seed) + (v2Mode ? 0 : 3)} dy={v2Mode ? '.35em' : undefined} textAnchor="middle" className="bingo-count" style={v2Mode ? { fontSize: Math.min(compact ? 10 : 8, radius * 1.6) } : undefined}>{cell.count}</text>}
            {cell.seed === 0 && cell.frame === 0 && <path d={`M${x(0)-15},${y(0)}h7 M${x(0)+8},${y(0)}h7 M${x(0)},${y(0)-14}v6 M${x(0)},${y(0)+8}v6`} className="bingo-target"/>}
            {current && <circle cx={x(cell.frame)} cy={y(cell.seed)} r={outlineRadius} className={`bingo-current ${state.current.inRange ? '' : 'is-excluded'}`}/>}
            {compact && selected === cell && !current && <circle cx={x(cell.frame)} cy={y(cell.seed)} r={outlineRadius} className="bingo-selection"/>}
          </g>;
        })}
      </svg>
      {!observed && <div className="frlg-bingo-placeholder"><strong>{v2Mode ? '等待本轮反查落点' : '等待首次命中数据'}</strong><span>{v2Mode ? '实际落点、整圈偏差与校准状态将在这里更新' : compact ? '开始运行后，校准落点将在这里汇集' : '校准后将在这里显示实际落点与预测范围'}</span></div>}
    </div>
    </div>
    {(!compact || observed) && <div className="frlg-bingo-legend"><span title={v2Mode ? '数字为累计次数；密集落点会缩小显示，可悬停或点击查看次数' : '圆点越大，累计命中次数越多'}><i className="legend-hit"/>{compact ? '累计命中' : v2Mode ? '累计命中 · 数字为次数' : '累计命中 · 圆点越大次数越多'}</span><span><i className="legend-current"/>本轮落点</span>{!v2Mode && <span><i className="legend-prediction"/>预测范围</span>}{(!compact || v2Mode) && <>{!v2Mode && <span><i className="legend-excluded"/>未计入</span>}<span>十字 · 目标中心</span></>}</div>}
    {located && state.current.confirmed !== false && !currentVisible && <p className="frlg-bingo-outside">本轮落点在图外：Seed {signed(state.current.hitSeed)} · {frameLabel} {signed(state.current.frame)}，未计入图内统计。</p>}
    {observed && (state.current.confirmed === false || (v2Mode && !located)) && <p className="frlg-bingo-sample-caption">{state.current.reason || '落点尚未确认'}{!state.current.reason?.includes('未计入落点分布') && '，未计入落点分布。'}</p>}
    {selected && <p className="frlg-bingo-inspection">选中落点 · Seed {signed(selected.seed)} / {v2Mode ? tvMode ? '圈内 ADV' : 'ADV' : tvMode ? '剩余帧' : '帧'} {signed(selected.frame)} · 累计 {selected.count} 次{state?.seedText?.[selected.seed + 4] ? ` · ${state.seedText[selected.seed + 4]}` : ''}</p>}
    {stable && <div className="frlg-bingo-stability"><span>稳定簇 · {state.stable.type === 1 ? `Seed ${signed(state.stable.seed)}` : `${frameLabel} ${signed(state.stable.frame)}`}</span><progress max={Math.max(1, state.stable.threshold)} value={state.stable.count}/><strong>{state.stable.count} / {state.stable.threshold}</strong></div>}
    {!compact && tvPanel}
  </section>;
}
