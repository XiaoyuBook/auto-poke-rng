import { useEffect, useState } from 'react';
import type { Commands, DelayStrategy, HuntDelay } from '../contract/types';
import { errorText } from '../lib/frames';
import { fmtInt } from '../lib/format';
import { MAX_HUNT_DELAY, STARTER_DELAY_LIMIT, STRATEGY } from '../lib/hunt';
import { spName } from '../data/game';
import { api } from '../store';
import { Modal, NumInput } from '../ui/common';
import { Pager } from '../ui/desk';
import { Spinner } from '../ui/icons';
import './hunt-delay.css';

const PAGE_SIZE = 10;
type SamplePage = Commands['hunt.delaySamples']['res'];
type Sample = SamplePage['rows'][number];
const SAMPLE_STATUS: Record<Sample['status'], string> = {
  excluded: '已划除', empty: '无候选', fixed_strategy: '固定策略不统计',
  ambiguous: '多个候选，已忽略', outside_window: '超出统计窗口', used: '参与估算',
};
/** 每种策略如何得出下一轮的 delay，与 `crates/bdsp_rng/src/delay.rs` 的算法一致。 */
const STRATEGY_NOTE: Record<DelayStrategy, string> = {
  fixed: '始终采用基准 delay，不随实测变动。',
  last: '采用最近一轮反查所得的 delay，候选不唯一的轮次不计。',
  mode: '取统计窗口内出现最多的 delay。',
  median: '取统计窗口内 delay 的中位数，不易受个别偏差影响。',
  rolling: '取统计窗口内 delay 的平均值。',
  ema: '自基准 delay 起逐轮修正，越近的轮次影响越大。',
  trimmed: '统计窗口内满五轮时，去掉最大与最小各一轮后取平均；不足五轮则直接取平均。',
  dense: '在统计窗口内找出样本最集中的一段，取其中位数。',
};
/** 基准 delay 在该策略下起什么作用。 */
const baseNote = (strategy: DelayStrategy) => strategy === 'fixed' ? '每轮均采用此值' : strategy === 'ema' ? '平滑的起点，尚无有效样本时亦采用此值' : '尚无有效样本时采用此值';

function sampleTime(observedAt: Sample['observedAt']) {
  const date = new Date(observedAt), two = (n: number) => String(n).padStart(2, '0');
  return Number.isNaN(date.getTime()) ? '—' : `${date.getMonth() + 1} 月 ${date.getDate()} 日 ${two(date.getHours())}:${two(date.getMinutes())}`;
}

export function HuntDelayModal({ delay, species, starter, frozenDelay, sampleRevision, previewDelay, onChange, onSamplesChanged, onClose, saveImmediately = false }: {
  delay: HuntDelay;
  species: number;
  starter: boolean;
  frozenDelay?: number;
  sampleRevision?: number;
  previewDelay?: HuntDelay;
  onChange: (delay: HuntDelay) => void | Promise<void>;
  onSamplesChanged: (delay?: HuntDelay) => void;
  onClose: () => void;
  saveImmediately?: boolean;
}) {
  const [draft, setDraft] = useState<HuntDelay>();
  const [baseText, setBaseText] = useState<string>();
  const [offset, setOffset] = useState(0);
  const [refresh, setRefresh] = useState(0);
  const [result, setResult] = useState<{ page: SamplePage; delay?: HuntDelay }>();
  const [loading, setLoading] = useState(true);
  const [queryError, setQueryError] = useState('');
  const [actionError, setActionError] = useState('');
  const [saving, setSaving] = useState(false);
  const [changingSamples, setChangingSamples] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const previewInput = draft ?? previewDelay;
  const currentPreview = result?.delay === previewInput ? result?.page.delay : undefined;
  const displayed = previewInput ?? currentPreview ?? delay;
  const next = displayed.strategy === 'fixed' ? displayed.base : currentPreview?.nextEstimate;
  const recommended = result?.page.delay.recommendedBase ?? delay.recommendedBase;
  const invalidBase = baseText !== undefined && (!/^\d+$/.test(baseText) || Number(baseText) > MAX_HUNT_DELAY);
  const invalid = starter && next !== undefined && (next < 0 || next >= STARTER_DELAY_LIMIT);
  const waitingForPreview = displayed.strategy !== 'fixed' && next === undefined;
  const busy = saving || changingSamples;
  const total = result?.page.total ?? 0;

  useEffect(() => {
    let active = true;
    setLoading(true);
    setQueryError('');
    const timer = window.setTimeout(() => {
      api().request('hunt.delaySamples', { species, starter, offset, limit: PAGE_SIZE, delay: previewInput })
        .then((page) => {
          if (!active) return;
          if (offset && offset >= page.total) setOffset(Math.max(0, Math.floor((page.total - 1) / PAGE_SIZE) * PAGE_SIZE));
          else setResult({ page, delay: previewInput });
        })
        .catch((error: unknown) => { if (active) setQueryError(errorText(error)); })
        .finally(() => { if (active) setLoading(false); });
    }, 125);
    return () => { active = false; window.clearTimeout(timer); };
  }, [species, starter, previewInput, offset, refresh, sampleRevision]);

  const edit = (change: Partial<HuntDelay>) => {
    setActionError('');
    setDraft({ ...displayed, ...change });
  };
  const close = () => { if (!busy) onClose(); };
  const save = async () => {
    if (!draft) return close();
    if (invalidBase || invalid || next === undefined) return;
    setSaving(true);
    setActionError('');
    try {
      await onChange({ ...draft, nextEstimate: next });
      onClose();
    } catch (error) {
      setActionError(errorText(error));
    } finally {
      setSaving(false);
    }
  };
  const modifySamples = async (change: 'clear' | Sample) => {
    setActionError('');
    setChangingSamples(true);
    try {
      if (change === 'clear') {
        await api().request('hunt.clearDelaySamples', { species });
        setOffset(0);
      } else {
        // SPEC-09：两个模式可能都有同一轮号，草稿物种和模式可能尚未保存，不能靠磁盘配置猜测。
        await api().request('hunt.setDelaySampleExcluded', { species, starter, round: change.round, excluded: !change.excluded });
      }
      setConfirmClear(false);
      setResult(undefined);
      setRefresh((value) => value + 1);
      // The run card reflects committed settings even while a different draft is open here.
      const saved = await api().request('hunt.delaySamples', { species, starter, offset: 0, limit: 1 });
      onSamplesChanged(saved.delay);
    } catch (error) {
      setActionError(errorText(error));
      onSamplesChanged();
    } finally {
      setChangingSamples(false);
    }
  };

  // 「上次实际」只看最近一轮的唯一候选，统计窗口和多候选处理对它不起作用，不列出来。
  const windowed = displayed.strategy !== 'fixed' && displayed.strategy !== 'last';
  return (
    <Modal className="hunt-delay" width={740} onClose={close}
      title={<>delay 策略<small>{spName(species)}{starter && '，御三家全自动'}</small></>}
      footer={<>
        <span className="hunt-delay-foot">划除与清空即时保存，策略自下一轮起生效。</span>
        <button className="btn" onClick={close} disabled={busy}>取消</button>
        <button className="btn primary" onClick={save} disabled={busy || invalidBase || (!!draft && (invalid || waitingForPreview))}>
          {saving && <Spinner />}{saving ? '正在保存…' : saveImmediately ? '保存' : '确定'}
        </button>
      </>}>
      <div className="hd" data-testid="hunt-delay-modal">
        <section data-tour="delay-strategy">
          <div className="hd-ways" role="group" aria-label="delay 策略">
            {(Object.keys(STRATEGY) as DelayStrategy[]).map((strategy) => (
              <button key={strategy} type="button" className={displayed.strategy === strategy ? 'on' : ''}
                aria-pressed={displayed.strategy === strategy} disabled={busy} onClick={() => edit({ strategy })}>
                {STRATEGY[strategy]}
              </button>
            ))}
          </div>
          <p className="hd-note">{STRATEGY_NOTE[displayed.strategy]}</p>
        </section>

        <div className="hd-set">
          <div className="hd-next" data-tour="delay-estimate">
            <span>下轮预计</span>
            <p aria-live="polite"><b className="num" data-testid="hunt-delay-preview">{next ?? (queryError ? '—' : '…')}</b><i>帧</i></p>
            {frozenDelay !== undefined && <small>本轮采用 <b className="num">{frozenDelay}</b> 帧</small>}
          </div>
          <div className="set-rows" data-tour="delay-settings">
            <div className="lrow">
              <label className="lrow-k" htmlFor="hunt-base-delay">基准 delay
                <small className={invalidBase ? 'warn-t' : ''}>{invalidBase ? `须为 0 至 ${fmtInt(MAX_HUNT_DELAY)} 的整数` : baseNote(displayed.strategy)}</small></label>
              {recommended !== undefined && displayed.base !== recommended && <button type="button" className="btn link" disabled={busy}
                onClick={() => { setBaseText(undefined); edit({ base: recommended }); }}>采用推荐值 {recommended}</button>}
              <input className="inp num" id="hunt-base-delay" inputMode="numeric" disabled={busy}
                value={baseText ?? displayed.base} aria-invalid={invalidBase}
                onChange={(event) => {
                  const text = event.target.value.replace(/[０-９]/g, (digit) => String.fromCharCode(digit.charCodeAt(0) - 0xfee0));
                  setBaseText(text);
                  if (/^\d+$/.test(text) && Number(text) <= MAX_HUNT_DELAY) edit({ base: Number(text) });
                }} />
            </div>
            {windowed && <>
              <div className="lrow">
                <label className="lrow-k" htmlFor="hunt-delay-window">统计窗口<small>最近若干个有效轮次</small></label>
                <NumInput id="hunt-delay-window" disabled={busy} value={displayed.window} min={1} max={1000} suffix="轮"
                  onChange={(window) => edit({ window: Math.trunc(window) })} />
              </div>
              <div className="lrow">
                <label className="lrow-k" htmlFor="hunt-delay-multiple">候选不唯一时<small>同一轮反查出多个 delay</small></label>
                <select id="hunt-delay-multiple" className="sel" disabled={busy}
                  value={displayed.multiCandidatePolicy ?? 'ignore'}
                  onChange={(event) => edit({ multiCandidatePolicy: event.target.value === 'weighted' ? 'weighted' : 'ignore' })}>
                  <option value="ignore">忽略该轮</option>
                  <option value="weighted">均分该轮权重</option>
                </select>
              </div>
            </>}
            {displayed.strategy === 'ema' && <div className="lrow">
              <label className="lrow-k" htmlFor="hunt-delay-alpha">最新一轮权重</label>
              <NumInput id="hunt-delay-alpha" disabled={busy} value={Math.round((displayed.ewmaAlpha ?? 0.5) * 100)}
                min={1} max={100} suffix="%" onChange={(percent) => edit({ ewmaAlpha: Math.trunc(percent) / 100 })} />
            </div>}
            {displayed.strategy === 'dense' && <div className="lrow">
              <label className="lrow-k" htmlFor="hunt-delay-dense">密集区间跨度</label>
              <NumInput id="hunt-delay-dense" disabled={busy} value={displayed.denseIntervalWidth ?? 2}
                min={0} max={100} suffix="帧" onChange={(width) => edit({ denseIntervalWidth: Math.trunc(width) })} />
            </div>}
          </div>
        </div>
        {invalid && <div className="callout warn" role="alert">御三家全自动要求下轮预计 delay 小于 {STARTER_DELAY_LIMIT}，当前为 {next}。</div>}
        {actionError && <div className="callout warn" role="alert">{actionError}</div>}

        <section className="hd-samples" data-tour="delay-samples">
          <div className="hd-h">
            <h3>反查样本</h3>{!!total && <span className="num">共 {total} 轮</span>}{loading && <span className="row" role="status"><Spinner />正在读取…</span>}<span className="sp" />
            {!confirmClear && !!total && <button className="btn ghost sm" disabled={busy || loading} onClick={() => setConfirmClear(true)}>清空样本</button>}
          </div>
          {confirmClear && <div className="hd-clear" role="alertdialog" aria-label="清空反查样本">
            <span className="warn-t">{spName(species)}的反查样本将全部清空，且无法恢复。</span><span className="sp" />
            <button className="btn sm" disabled={busy} onClick={() => setConfirmClear(false)}>保留样本</button>
            <button className="btn danger sm" disabled={busy} onClick={() => void modifySamples('clear')}>确认清空</button>
          </div>}
          {queryError && <div className="callout warn" role="alert"><span>{queryError}</span><button className="btn sm" onClick={() => setRefresh((value) => value + 1)}>重新读取</button></div>}
          {!loading && !queryError && !total && <p className="hd-none">尚无反查样本。反查求得实测 delay 后，将逐轮列于此处。</p>}
          {!!result?.page.rows.length && <table data-testid="hunt-delay-samples">
            <thead><tr><th scope="col">轮次</th><th scope="col">实测 delay</th><th scope="col">记录时间</th><th scope="col">是否计入</th><th scope="col"><span className="sr">操作</span></th></tr></thead>
            <tbody>{result.page.rows.map((sample) => <tr key={sample.round} className={sample.excluded ? 'off' : sample.status === 'used' ? 'used' : undefined}>
              <td className="num" title={`第 ${sample.round} 轮`}><i className="hd-dot" />{sample.round}</td>
              <td className="num hd-vals">{sample.candidates.join('、') || '—'}</td>
              <td className="num" title={sample.observedAt}>{sampleTime(sample.observedAt)}</td>
              <td>{SAMPLE_STATUS[sample.status]}</td>
              <td><button className="btn link" disabled={busy || loading} onClick={() => void modifySamples(sample)}
                aria-label={`${sample.excluded ? '恢复' : '划除'}第 ${sample.round} 轮样本`}>
                {sample.excluded ? '恢复' : '划除'}
              </button></td>
            </tr>)}</tbody>
          </table>}
          {total > PAGE_SIZE && <Pager page={offset / PAGE_SIZE} size={PAGE_SIZE} total={total} unit="轮" counted busy={busy || loading} onPage={(page) => setOffset(page * PAGE_SIZE)} />}
        </section>
      </div>
    </Modal>
  );
}
