import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import type { IvObservation, IvResult } from '../contract/types';
import { natureMods, spName, STATS } from '../data/game';
import { DESKTOP_CHARACTERISTICS } from '../desktop/characteristics';
import { errorText } from '../lib/frames';
import { api, useStore } from '../store';
import { Abacus } from '../ui/Abacus';
import { NumInput, TargetTint } from '../ui/common';
import { DeskSide, GoStatus, Row } from '../ui/desk';
import { TargetTile } from '../ui/handoff';
import { I, Spinner } from '../ui/icons';
import { natureOptions, SearchSelect, type SSOption } from '../ui/SearchSelect';
import { Mark } from '../ui/Target';
import './iv-tool.css';

const NO_EVS = [0, 0, 0, 0, 0, 0];
const UNKNOWN = { value: '', label: '未知' };
const CHARACTERISTICS = [UNKNOWN, ...DESKTOP_CHARACTERISTICS.flat().map((label) => ({ value: label, label }))];
const HIDDEN_POWER = [UNKNOWN, ...['格斗', '飞行', '毒', '地面', '岩石', '虫', '幽灵', '钢', '火', '水', '草', '电', '超能力', '冰', '龙', '恶']
  .map((label) => ({ value: label, label }))];
const NATURES = natureOptions({ value: '', label: '未知' });
const MAX_OBSERVATIONS = 20;

/** 连续的取值写成一段，中间有空缺的逐个列出；列不下时只写两端，其余看珠子。 */
function displayIvs(values: number[]) {
  const first = values[0], last = values[values.length - 1];
  if (first === last) return String(first);
  return values.length === last - first + 1 || values.length > 3 ? `${first} 至 ${last}` : values.join('、');
}
type Observation = Omit<IvObservation, 'evs'> & { evs: number[]; id: number };

export function IvPage() {
  const connected = useStore((s) => s.connected);
  const [catalog, setCatalog] = useState<Array<{ id: number; name: string }>>([]);
  const [catalogError, setCatalogError] = useState('');
  const [retry, setRetry] = useState(0);
  const [species, setSpecies] = useState(493);
  const [nature, setNature] = useState('');
  const [characteristic, setCharacteristic] = useState('');
  const [hiddenPower, setHiddenPower] = useState('');
  const [observations, setObservations] = useState<Observation[]>([
    { id: 0, level: 80, stats: [306, 191, 221, 203, 225, 221], evs: [...NO_EVS] },
  ]);
  /** 刚捕获的宝可梦努力值全为 0，平时收起这一列，填过就一直显示。 */
  const [evsOpen, setEvsOpen] = useState(false);
  const evs = evsOpen || observations.some((entry) => entry.evs.some((value) => value > 0));
  /** 正在填写哪一组观测。 */
  const [at, setAt] = useState(0);
  /** 有几种性格都说得通时，看的是哪一种。 */
  const [natureShown, setNatureShown] = useState('');
  const table = useRef<HTMLDivElement>(null);
  const [results, setResults] = useState<IvResult[] | null>(null);
  const [calculating, setCalculating] = useState(false);
  const [calcError, setCalcError] = useState('');
  const nextId = useRef(1);
  const revision = useRef(0);

  useEffect(() => {
    if (!connected) return;
    let active = true;
    void api().request('iv.species', {}).then((data) => {
      if (active) { setCatalog(data); setCatalogError(''); }
    }).catch((error: unknown) => { if (active) setCatalogError(errorText(error)); });
    return () => { active = false; };
  }, [connected, retry]);

  const options = useMemo(() => catalog.map(({ id, name }) => {
    const number = String(id).padStart(3, '0');
    return { value: id, label: name, hint: `#${number}`, keywords: `#${number} ${id}` };
  }), [catalog]);
  const evTotalError = observations.some(({ evs }) => evs.reduce((sum, value) => sum + value, 0) > 510);
  const edited = () => {
    revision.current += 1;
    setCalcError('');
    setResults(null);
  };
  const changeObservation = (id: number, patch: Partial<IvObservation>) => {
    edited();
    setObservations((current) => current.map((entry) => entry.id === id ? { ...entry, ...patch } : entry));
  };
  const addObservation = () => {
    edited();
    const last = observations[observations.length - 1], id = nextId.current++;
    setAt(id);
    setObservations([...observations, { id, level: Math.min(last.level + 1, 100), stats: [...last.stats], evs: [...last.evs] }]);
  };
  const calculate = async () => {
    const requestRevision = revision.current;
    setCalculating(true);
    setCalcError('');
    setResults(null);
    try {
      const resolved = await api().request('iv.calc', {
        species, nature: nature || null, characteristic: characteristic || undefined, hiddenPower: hiddenPower || undefined,
        observations: observations.map(({ level, stats, evs }) => ({ level, stats, evs })),
      });
      if (revision.current === requestRevision) setResults(resolved);
    } catch (error) {
      if (revision.current === requestRevision) setCalcError(`计算失败：${errorText(error)}`);
    } finally {
      setCalculating(false);
    }
  };

  const obs = observations.find(({ id }) => id === at) ?? observations[0], index = observations.indexOf(obs);
  const shown = results?.find((result) => result.nature === natureShown) ?? results?.[0], mods = natureMods(shown?.nature ?? nature);
  const sets = shown?.ranges.map(([first, last], i) => shown.values?.[i] ?? Array.from({ length: last - first + 1 }, (_, k) => first + k));
  const open = sets?.filter((set) => set.length > 1).length ?? 0, name = catalog.find(({ id }) => id === species)?.name ?? spName(species);
  /** 回车跳到同一列的下一项，六个数可以一口气填完。 */
  const next = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
    const input = event.currentTarget, column = [...(table.current?.querySelectorAll<HTMLInputElement>(`[data-col=${input.dataset.col}]`) ?? [])];
    const to = column[column.indexOf(input) + 1];
    if (to) to.focus(); else input.blur();
  };
  const cell = (stat: number, key: 'stats' | 'evs', label: string, min: number, max: number) => (
    <NumInput aria-label={`观测 ${index + 1} ${STATS[stat]} ${label}`} data-col={key} value={obs[key][stat]} min={min} max={max} onFocus={(event) => event.currentTarget.select()} onKeyDown={next}
      onChange={(value) => changeObservation(obs.id, { [key]: obs[key].map((number, i) => (i === stat ? value : number)) })} />
  );
  const field = <T extends string | number>(label: string, value: T, options: SSOption<T>[], set: (value: T) => void, testId: string, placeholder: string) => (
    <Row label={label} tour={testId}><SearchSelect value={value} options={options} onChange={(to) => { edited(); set(to); }} placeholder={placeholder} testId={testId} ariaLabel={label} /></Row>
  );
  const status = catalogError ? { tone: 'bad', text: `图鉴读取失败：${catalogError}` } as const
    : !catalog.length ? { tone: 'busy', text: '正在读取图鉴…' } as const
      : evTotalError ? { tone: 'warn', text: '同一观测的努力值总和不得超过 510' } as const
        : calcError ? { tone: 'bad', text: calcError } as const
          : calculating ? { tone: 'busy', text: '正在计算…' } as const
            : results && !results.length ? { tone: 'warn', text: '没有相符的个体值，请核对所填数值' } as const
              : results ? { tone: 'ok', text: '计算完成' } as const : { tone: 'ok', text: '条件已齐备' } as const;

  return (
    <div className="dk iv-tool" data-testid="iv-tool">
      <TargetTint id={species} />
      <header className="dk-head">
        <span className="dk-tile"><Mark /><TargetTile className="hs-tile" id={species} /></span>
        <div className="dk-title"><h1>个体值计算</h1></div>
        <p className="dk-lead">{name}{!shown ? '，由等级与能力值反推六项个体值' : open ? `，尚有 ${open} 项未能确定，提升等级后再添一组观测即可收窄` : '，六项个体值均已确定'}</p>
        {results && results.length > 1 && <div className="iv-natures" role="tablist" aria-label="可能的性格"><span>可能的性格</span>
          {results.map((result) => <button key={result.nature} type="button" role="tab" aria-selected={result === shown} onClick={() => setNatureShown(result.nature)}>{result.nature}</button>)}</div>}
      </header>
      <div className="iv-stage" ref={table}>
        <div className="iv-obs" role="group" aria-label="等级观测" data-tour="iv-levels">
          <span className="k">观测等级</span>
          {observations.map(({ id, level }, i) => (
            <div key={id} className={'iv-lv' + (id === obs.id ? ' on' : '')} onClick={() => setAt(id)}>
              <NumInput aria-label={`观测 ${i + 1} 等级`} value={level} min={1} max={100} width={44} onFocus={(event) => { setAt(id); event.currentTarget.select(); }} onChange={(value) => changeObservation(id, { level: value })} />级
              {observations.length > 1 && <button type="button" onClick={(event) => { event.stopPropagation(); edited(); setObservations((current) => current.filter((entry) => entry.id !== id)); }} aria-label={`移除观测 ${i + 1}`} title={`移除观测 ${i + 1}`}><I.x s={13} /></button>}
            </div>
          ))}
          <button className="btn" disabled={observations.length >= MAX_OBSERVATIONS} onClick={addObservation} title="同一只宝可梦在不同等级的能力值，观测越多，范围越窄"><I.plus s={14} />添加观测</button>
          {(!evs || evsOpen) && <button className="btn" onClick={() => setEvsOpen(!evs)} data-testid="iv-evs">{evs ? '收起努力值' : '填写努力值'}</button>}
        </div>
        <div data-testid="iv-result">
          <Abacus label="六项个体值" tour="iv-abacus" className={'iv-aba' + (evs ? ' evs' : '')}
            head={<><span /><span className="aba-s"><span>能力值</span>{evs && <span>努力值</span>}</span><span className="aba-scale" aria-hidden="true">{[0, 10, 20, 31].map((v) => <i key={v} style={{ left: `${((v + 0.5) / 32) * 100}%` }}>{v}</i>)}</span><span className="aba-e">个体值</span></>}
            rows={STATS.map((label, i) => {
              const set = sets?.[i], level = shown?.nextLevels?.[i];
              return {
                label, trend: mods[i] > 1 ? 'up' : mods[i] < 1 ? 'down' : undefined, sure: set?.length === 1, lit: (v) => !!set?.includes(v),
                start: <>{cell(i, 'stats', '能力值', 1, 9999)}{evs && cell(i, 'evs', '努力值', 0, 252)}</>,
                end: set ? <span className="iv-r" title={set.length > 1 ? `可能为 ${set.join('、')}` : undefined}><b>{displayIvs(set)}</b>{level != null && <small>{level} 级可辨</small>}</span> : <span className="iv-r dim">—</span>,
              };
            })} />
        </div>
      </div>
      <DeskSide go={<>
        <GoStatus tone={status.tone} testId="iv-status" action={catalogError ? <button className="btn" onClick={() => setRetry((value) => value + 1)}>重试</button> : undefined}>{status.text}</GoStatus>
        <button className="btn primary lg" data-testid="iv-calculate" data-tour="iv-calculate" disabled={calculating || evTotalError || !catalog.length} onClick={calculate}>{calculating ? <Spinner /> : <I.play s={15} />}计算</button>
      </>}>
        {field('宝可梦', species, options, setSpecies, 'iv-species', '按名称或图鉴号查找')}
        {field('性格', nature, NATURES, setNature, 'iv-nature', '按名称查找')}
        {field('个性', characteristic, CHARACTERISTICS, setCharacteristic, 'iv-characteristic', '按名称查找')}
        {field('觉醒力量', hiddenPower, HIDDEN_POWER, setHiddenPower, 'iv-hidden-power', '属性')}
      </DeskSide>
    </div>
  );
}
