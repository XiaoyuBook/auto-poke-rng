import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { FullAutoConfig, FullAutoMode, LoopMode, PreflightItem, StopReport, TargetFilter } from '../contract/types';
import { api, dismissTask, etaNow, isBlinkPhase, missingRequired, navigate, openLog, pastTrigger, preflightItems, projectedAdv, requestFix, setState, shallow, stopTask, targetEtaNow, taskStopping, toast, useStore, type TaskView } from '../store';
import { homeUrl, NATURES, spName, spriteUrl, STATS } from '../data/game';
import { errorText } from '../lib/frames';
import { fmtClockSpan, fmtDuration, fmtElapsed, fmtInt, tid6 } from '../lib/format';
import { activeSave, SHORTCUT_DIRECTIONS, versionConflict } from '../lib/saves';
import {
  autoSteps, consequence, endOf, goalFilter, goalOf, goalText, ivLimited, lateBy, lateText, loopCount, loopText, mustShine, nameTrouble, PARK, parkDelay, parkUntested,
  partOf, STARTERS, startState, stepAt, suggestedDelay, toLoop, wantsStarter, wantsTid, withFilter, withGoal,
} from '../lib/full-auto';
import { Abacus } from '../ui/Abacus';
import { NumInput, Seg, TargetTint, useNow } from '../ui/common';
import { DeskPending } from '../ui/desk';
import { useRunPage, useSideSlot } from '../ui/handoff';
import { I, Spinner } from '../ui/icons';
import { NumberBalls } from '../ui/NumberBalls';
import { ControllerNeutralInfo, Elapsed, PREPARING_SUB, reportTone, StoppingNote } from '../ui/run';
import { BeadCount, EndStats, RunBeads } from '../ui/RunBeads';
import { lastPhaseTime, outcomeOf } from '../ui/RunFlow';
import { openSaves, useSaves } from '../ui/Saves';
import { bad, BEAD, BeadField, BigNum, LaunchCheck, StageSide, Steps, useTopic, type CheckIdle, type StageItem } from '../ui/stage';
import { createPortal } from 'react-dom';
import { SearchResult } from './Hunt';
import { LOOKS, PoolStage, TargetNumber, TidPool, useTargetRow } from './Tid';
import './auto.css';

const ADV_MAX = 1_000_000_000;
/** 首页最多摆几串号码。 */
const STRINGS = 4;
const PINK = '#ff8fb1';

// SPEC-39/9C：设置改完即存，切页时还没写完的内容留在这里，回来后接着用。
let draft: FullAutoConfig | null = null;
/** 草稿所属的连接会话。重连或换后端后以那边存着的设置为准，不把旧草稿写过去。 */
let draftSession = -1;
let numberInput = '';
/** 写盘按次序进行。启动排在未完成的保存之后，不会被迟到的旧草稿覆盖。 */
let writing: Promise<unknown> = Promise.resolve();
let saveTimer: number | undefined;
/** 立即写盘，不再等停顿。没有待写的内容时为空。 */
let flush: (() => void) | undefined;
function saveSoon(config: FullAutoConfig) {
  window.clearTimeout(saveTimer);
  const from = api();
  flush = () => {
    window.clearTimeout(saveTimer);
    saveTimer = flush = undefined;
    writing = writing.then(() => from.request('auto.saveConfig', { config })).catch((error: unknown) => toast(`全自动设置未保存：${errorText(error)}`, 'error', 6000));
  };
  saveTimer = window.setTimeout(flush, 500);
}

/**
 * SPEC-39：反查得出的 delay 由后端写进设置。把它并进草稿，否则下次改设置时会用旧值盖掉。
 * 请求期间玩家刚改过的那几只以玩家的为准。没有变化时返回 null。
 */
async function takeDelays(): Promise<FullAutoConfig | null> {
  flush?.();
  await writing;
  const asked = draft?.park.delays;
  if (!asked) return null;
  const saved = (await api().request('auto.getConfig', {})).park.delays;
  if (!draft) return null;
  const now = draft.park.delays, delays = { ...saved };
  for (const id of Object.keys(now)) if (now[id] !== asked[id]) delays[id] = now[id];
  if (Object.keys(delays).every((id) => delays[id] === now[id])) return null;
  draft = { ...draft, park: { ...draft.park, delays } };
  if (saveTimer) saveSoon(draft);
  return draft;
}

export function AutoPage() {
  const task = useStore((s) => (s.task?.fullAuto ? s.task : null)), connected = useStore((s) => s.connected), session = useStore((s) => s.session);
  if (draftSession !== session && !saveTimer) { draft = null; draftSession = session; }
  const [cfg, setLocal] = useState(draft), [loadError, setLoadError] = useState(''), [attempt, setAttempt] = useState(0);
  const [open, setOpen] = useState<AutoTopic | ''>('');
  useEffect(() => {
    if (!connected || cfg) return;
    let active = true;
    api().request('auto.getConfig', {}).then((config) => { if (active) { draft ??= config; setLocal(draft); setLoadError(''); } })
      .catch((error: unknown) => { if (active) setLoadError(errorText(error)); });
    return () => { active = false; };
  }, [connected, cfg, attempt]);
  const loaded = !!cfg, parkRound = task?.fullAuto === 'park' ? `${task.runId}:${task.round}:${task.status}` : '';
  useEffect(() => {
    if (!connected || !loaded) return;
    let active = true;
    // 读不到时留用手上的设置，启动检查会再报原因。
    takeDelays().then((next) => { if (active && next) setLocal(next); }).catch(() => {});
    return () => { active = false; };
  }, [connected, loaded, parkRound]);
  const set = (next: FullAutoConfig) => { draft = next; setLocal(next); saveSoon(next); };
  /** 启动事务自己写盘。被拒绝时抛出原因，设置仍是刚才那一份。 */
  const start = async (config: FullAutoConfig) => {
    window.clearTimeout(saveTimer);
    saveTimer = flush = undefined;
    await writing;
    const started = await api().request('auto.start', { config });
    draft = started.config;
    setLocal(started.config);
  };
  const back = (topic: AutoTopic | '' = '') => { setOpen(topic); dismissTask(); };
  if (!cfg) return <DeskPending title="全自动" what="全自动设置" error={loadError} hint={loadError.includes('备份') ? undefined : '请先备份原配置文件，再重新配置。'} onRetry={() => { setLoadError(''); setAttempt((n) => n + 1); }} />;
  // 运行和停下是同一座舞台，球才能一直演到落台；接着刷御三家是另一次运行，主角从号码换成精灵，要重新搭台。
  if (task) return <AutoRun key={task.runId} task={task} cfg={cfg} set={set} start={start} back={back} />;
  return <AutoSetup cfg={cfg} set={set} start={start} initial={open} />;
}

// ════════ 画面零件 ════════
/** 御三家立绘。没有 HOME 图时退回像素图。 */
function MonImage({ id, shiny, ...at }: { id: number; shiny: boolean; x: number; y: number; width: number; height: number }) {
  const [failed, setFailed] = useState(''), url = homeUrl(id, shiny);
  return <image {...at} href={failed === url ? spriteUrl(id) : url} onError={() => setFailed(url)} />;
}
/** 台子：选中的宝可梦站在中间，`onPick` 给出时 `sides` 里的站在两旁可以换。`stone` 画成石台。 */
function Podium({ species, sides = STARTERS, stone, shiny, label, onPick, onHero }: { species: number; sides?: readonly number[]; stone?: boolean; shiny: boolean; label: string; onPick: (id: number) => void; onHero: () => void }) {
  const side = sides.filter((id) => id !== species).slice(0, 2);
  const act = (go: () => void) => ({ role: 'button', tabIndex: 0, onClick: go, onKeyDown: (e: React.KeyboardEvent) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); go(); } } });
  return (
    <svg className={'fa-pod' + (stone ? ' stone' : '')} viewBox="70 4 592 508" role="group" aria-label={spName(species)}>
      {([[240, 410, 14], [193, 395, 14], [146, 381, 14], [99, 351, 30]] as const).map(([rx, cy, h], i) => (
        <g key={rx} className={`fa-tier t${3 - i}`}>
          <path className="wall" d={`M${366 - rx} ${cy}v${h}a${rx} ${rx * 0.36} 0 0 0 ${rx * 2} 0v${-h}z`} /><ellipse className="top" cx="366" cy={cy} rx={rx} ry={rx * 0.36} />
        </g>
      ))}
      {stone && <g className="cut"><ellipse cx="366" cy="351" rx="78" ry="28" />{[-150, -96, -34, 34, 96, 150].map((x) => <path key={x} d={`M${366 + x} ${381 + Math.sqrt(1 - (x / 193) ** 2) * 69}v30`} />)}</g>}
      <ellipse cx="366" cy="354" rx="46" ry="13" fill="#0a0832" opacity=".2" />
      <text x="366" y="402" fontSize="21" className="on">{label}</text>
      <g key={species} className="fa-hero" {...act(onHero)} aria-label={`设置${spName(species)}的条件`}><MonImage id={species} shiny={shiny} x={206} y={38} width={320} height={320} /></g>
      {side.map((id, k) => (
        <g key={id} className="fa-pk" {...act(() => onPick(id))} aria-label={`换成${spName(id)}`} data-mon={id}>
          <MonImage id={id} shiny={shiny} x={k ? 520 : 82} y={286} width={130} height={130} /><text x={k ? 585 : 147} y="432" fontSize="15">{spName(id)}</text>
        </g>
      ))}
    </svg>
  );
}
const nameChars = (name: string) => [...name.trim()];
/** 名字画成一串球，一字一颗。 */
function NameBalls({ name }: { name: string }) {
  const chars = nameChars(name).slice(0, 6);
  return <span className="fa-name"><svg className="nb" viewBox="0 0 624 94" aria-hidden="true"><rect className="nb-line" x="-24" y="42" width="672" height="10" rx="5" />{Array.from({ length: 6 }, (_, i) => (
    <g key={i} className={chars[i] ? 'on' : 'off'} transform={`translate(${47 + i * 106} 47)`}><circle className="nb-b" r="47" />{chars[i] && <><path className="nb-t" fill={PINK} d="M-36.9 25.5A47 47 0 1 1 36.9 25.5Z" /><rect x="-36.9" y="25.5" width="73.8" height="7.2" fill="#221a42" /><text key={chars[i]} y="16">{chars[i]}</text></>}</g>
  ))}</svg></span>;
}
const Goal = ({ cfg }: { cfg: FullAutoConfig }) => { const g = goalText(cfg); return <span className="fa-goal">{g.before}{g.shiny && <em>闪光</em>}{g.mon}</span>; };

// ════════ 设置 ════════
type AutoTopic = 'ids' | 'me' | 'mon' | 'time' | 'loop';
const TOPICS: Record<FullAutoMode, AutoTopic[]> = { both: ['ids', 'me', 'mon', 'time', 'loop'], tid: ['ids', 'me', 'time', 'loop'], starter: ['mon', 'time', 'loop'], park: ['mon', 'time', 'loop'] };
/** 启动检查缺的是哪一项，就请哪一项上台。 */
const FIX_TOPIC: Partial<Record<string, AutoTopic>> = { targets: 'ids', parameters: 'loop', tidNaming: 'me', 'starter.target': 'mon', 'starter.delay': 'time', 'starter.parameters': 'loop', target: 'mon', delay: 'time' };

function AutoSetup({ cfg, set, start, initial }: { cfg: FullAutoConfig; set: (c: FullAutoConfig) => void; start: (c: FullAutoConfig) => Promise<void>; initial: AutoTopic | '' }) {
  const stage = useTopic<AutoTopic>(initial), { topic: picked, setTopic, back, mark } = stage;
  const topic = picked && TOPICS[cfg.mode].includes(picked) ? picked : '';
  const [items, setItems] = useState<PreflightItem[]>([]), [error, setError] = useState(''), [checked, setChecked] = useState<FullAutoConfig | null>(null), [attempt, setAttempt] = useState(0), [starting, setStarting] = useState(false);
  const [input, setInput] = useState(numberInput), inputRef = useRef<HTMLInputElement>(null), revision = useRef(0);
  const devices = useStore((s) => s.devices, shallow), seedConfigs = useStore((s) => s.seedConfigs);
  const saves = useSaves(), save = activeSave(saves);
  const other = useStore((s) => s.activity.mode !== 'normal' || Boolean(s.task && s.task.status !== 'stopped'));
  const patch = (p: Partial<FullAutoConfig>) => set({ ...cfg, ...p });
  const type = (text: string) => { numberInput = text; setInput(text); };
  useEffect(() => { if (picked && !topic) setTopic(''); }, [picked, topic]);
  useEffect(() => { if (topic === 'ids') requestAnimationFrame(() => inputRef.current?.focus()); }, [topic]);
  useEffect(() => {
    let active = true;
    setChecked(null);
    setError('');
    const configRevision = ++revision.current, requestId = crypto.randomUUID();
    const id = window.setTimeout(() => {
      api().request('auto.preflight', { config: cfg, configRevision, requestId }).then((result) => {
        const list = active && preflightItems(result, requestId, configRevision);
        if (list) { setItems(list); setChecked(cfg); }
      }).catch((cause: unknown) => { if (active) setError(errorText(cause)); });
    }, 120);
    return () => { active = false; clearTimeout(id); };
  }, [cfg, devices.video, devices.easycon, seedConfigs, save, attempt]);

  const miss = missingRequired(items), lacks = (id: string) => miss.find((p) => p.id === id);
  const T = wantsTid(cfg.mode), S = wantsStarter(cfg.mode), P = cfg.mode === 'park', goal = goalOf(cfg), f = goalFilter(cfg), name = cfg.trainer.name.trim(), count = cfg.targets.length;
  /** 当前存档的版本能召唤的几只。选中的前后两只站在两旁，一直点就能轮完。 */
  const parkIds = PARK.filter((s) => !save || !versionConflict(s.id, save.version)).map((s) => s.id), parkAt = parkIds.indexOf(goal.species);
  const conflict = P && save ? versionConflict(goal.species, save.version) : null;
  const neighbours = parkAt < 0 ? parkIds : [parkIds.at(parkAt - 1)!, parkIds[(parkAt + 1) % parkIds.length]];
  const rod = SHORTCUT_DIRECTIONS.find((d) => d.v === (save?.layout.rod ?? 'right'))!.l;
  const fixItem = (item: PreflightItem) => {
    // 判闪阈值与定点乱数共用，只能在那一页改。
    if (P && item.id === 'parameters') return navigate('hunt');
    const to = FIX_TOPIC[item.id];
    if (to) return setTopic(to);
    // 眼睛模板在 TID 乱数页截取，这一页不设测种配置。
    if (item.fix?.kind === 'editSeedConfig') navigate('tid');
    if (item.fix) void requestFix(item.fix, item.id);
  };
  const go = async () => {
    setStarting(true);
    try { await start(cfg); } catch (cause) { toast(errorText(cause), 'error'); setAttempt((n) => n + 1); } finally { setStarting(false); }
  };
  const ready = !miss.length && checked === cfg && !error && !other;
  const idle: CheckIdle = other ? { text: '另有自动任务正在运行', tone: 'warn' } : error ? { text: '启动检查失败', tone: 'warn', note: error }
    : ready ? { text: '启动条件已就绪', tone: 'ok', note: startState(cfg) } : { text: '正在检查启动条件…', tone: 'busy' };
  const monSay = [spName(goal.species), mustShine(f) ? '必须闪光' : '不限闪光', f.natures?.join('或'), ivLimited(f) && '限定个体值', goal.groups.length > 1 && `另有 ${goal.groups.length - 1} 组条件`];
  const all: Record<AutoTopic, StageItem<AutoTopic>> = {
    ids: { id: 'ids', label: '号码', sep: '、', say: count ? [...cfg.targets.slice(0, 3).map(tid6), count > 3 && `等 ${count} 个`] : [bad('还没有')], bad: !!lacks('targets') },
    me: { id: 'me', label: '主角', say: [!name ? bad('还没有名字') : lacks('tidNaming') ? bad(`${name}，名字或拼音有误`) : name], bad: !!lacks('tidNaming') },
    mon: { id: 'mon', label: P ? '宝可梦' : '御三家', say: monSay, bad: !!(lacks('starter.target') ?? lacks('target')) },
    time: { id: 'time', label: 'delay', say: [T && `号码 ${fmtInt(cfg.tidDelay)} 帧`, S && `御三家 ${fmtInt(cfg.starterDelay)} 帧`, P && `${fmtInt(parkDelay(cfg))} 帧`], bad: !!(lacks('starter.delay') ?? lacks('delay')) },
    loop: { id: 'loop', label: '轮数', say: [T && (cfg.start === 'capture' ? '号码只跑一轮' : `号码${loopText(cfg.tidLoop)}`), S && `御三家${loopText(cfg.starterLoop)}`, P && loopText(cfg.park.loop)], bad: !!(lacks('parameters') ?? lacks('starter.parameters')) },
  };
  const list = TOPICS[cfg.mode].map((id) => ({ ...all[id], tour: `auto-item-${id}` }));
  const values: Partial<Record<string, string>> = {
    targets: cfg.targets.slice(0, 3).map(tid6).join('、') + (count > 3 ? ` 等 ${count} 个` : ''), tidNaming: name, video: devices.video.device, easycon: devices.easycon.port,
    target: spName(goal.species), delay: `${fmtInt(parkDelay(cfg))} 帧`, 'starter.target': spName(cfg.starter.species), 'starter.delay': `${fmtInt(cfg.starterDelay)} 帧`,
  };
  const after = consequence(cfg);
  const openTopic = (id: AutoTopic) => (e: React.MouseEvent) => { mark(e); setTopic(id); };
  const who = (
    <button ref={stage.home} className="fa-me" onClick={(e) => (topic ? back() : openTopic(T ? 'me' : 'mon')(e))} aria-label={topic ? '收起，返回首页' : T ? '修改主角' : P ? '修改宝可梦' : '修改御三家'} data-testid="stage-home">
      {T ? <img src={LOOKS[cfg.trainer.look] ?? LOOKS[0]} alt="" /> : <svg className="fa-face" viewBox="0 0 100 100" aria-hidden="true"><MonImage id={goal.species} shiny={mustShine(f)} x={4} y={4} width={92} height={92} /></svg>}
      <span><b>{T ? name || '还没有名字' : spName(goal.species)}</b><Goal cfg={cfg} /></span>
    </button>
  );
  return (
    <div className="fa" data-topic={topic || 'rest'} data-mode={cfg.mode} data-testid="auto-setup">
      <TargetTint />
      <h1 className="sr">全自动</h1>
      <header className="fa-head">{who}{topic && <button className="btn hs-done" onClick={back} data-testid="stage-done">完成</button>}</header>
      {!topic ? (
        <div className={'fa-stage' + (cfg.mode === 'both' ? '' : ' only')}>
          {T && <button className={'fa-str' + (count > 2 ? ' many' : '')} onClick={openTopic('ids')} aria-label={count ? `修改目标号码：${cfg.targets.map(tid6).join('、')}` : '填写目标号码'} data-testid="auto-numbers">
            {count ? cfg.targets.slice(0, STRINGS).map((n) => <NumberBalls key={n} text={tid6(n)} />) : <NumberBalls text="000000" lit={0} />}
            {!count && <span className="fa-more warn">点这里填写目标号码</span>}{count > STRINGS && <span className="fa-more">另有 {count - STRINGS} 个</span>}
          </button>}
          {S && <Podium species={cfg.starter.species} shiny={mustShine(f)} label={`delay ${fmtInt(cfg.starterDelay)}`} onPick={(species) => set(withGoal(cfg, { species }))} onHero={() => setTopic('mon')} />}
          {P && <>
            <Podium stone species={goal.species} sides={neighbours} shiny={mustShine(f)} label={`delay ${fmtInt(parkDelay(cfg))}`} onPick={(species) => set(withGoal(cfg, { species }))} onHero={() => setTopic('mon')} />
            <div className="fa-stone">{(conflict || parkUntested(goal.species)) && <span className="warn" data-testid="auto-park-note">{spName(goal.species)}{conflict ?? '尚未实机验证'}</span>}<button className="btn ghost sm" onClick={openTopic('mon')} data-testid="auto-more">更多宝可梦</button></div>
          </>}
        </div>
      ) : (
        <section ref={stage.body} key={topic} tabIndex={-1} className={'fa-body at-' + topic} data-testid={'stage-' + topic}>
          {topic === 'ids' && <>
            <PoolStage>{(size) => <TidPool size={size} targets={cfg.targets} set={(targets) => patch({ targets })} input={input} setInput={type} inputRef={inputRef} missing={!!lacks('targets')} />}</PoolStage>
            <RangeRow id="auto-tid-range" label="每轮找到第几帧为止" hint="从测种那一刻数起。这个范围内没有目标号码就重开下一轮。" value={cfg.tidRange} step={100} onChange={(tidRange) => patch({ tidRange })} />
          </>}
          {topic === 'me' && <TrainerTopic cfg={cfg} patch={patch} problem={lacks('tidNaming')?.why} />}
          {topic === 'mon' && <StarterTopic cfg={cfg} set={set} patch={patch} save={
            // SPEC-39：两者都刷时，命中的号码会先设为当前存档，这里不能写成现有存档的号码。
            T ? '按命中的新号码推算闪光' : save ? `按当前存档「${save.name}」（TID ${String(save.tid).padStart(5, '0')}，SID ${String(save.sid).padStart(5, '0')}）推算闪光` : '正在读取当前存档'} onSaves={T ? undefined : openSaves} />}
          {topic === 'time' && <>
            {T && <DelayBlock title="号码 delay" text={`在目标前 ${fmtInt(cfg.tidDelay)} 帧开始取名`} value={cfg.tidDelay} color={BEAD.mint} testId="auto-tid-delay" onChange={(tidDelay) => patch({ tidDelay })} />}
            {P && <DelayBlock title={`${spName(goal.species)} delay`} text={`在目标前 ${fmtInt(parkDelay(cfg))} 帧开始撞，只用于${spName(goal.species)}。反查得出结果后自动更新`} value={parkDelay(cfg)} color={PINK} testId="auto-park-delay" onChange={(delay) => patch({ park: { ...cfg.park, delays: { ...cfg.park.delays, [goal.species]: delay } } })} />}
            {S && <DelayBlock title="御三家 delay" text={`在目标前 ${fmtInt(cfg.starterDelay)} 帧开始选择，三只共用`} value={cfg.starterDelay} color={PINK} testId="auto-starter-delay" onChange={(starterDelay) => patch({ starterDelay })} />}
          </>}
          {topic === 'loop' && <>
            {T && (cfg.start === 'capture' ? (
              // SPEC-13/36：不是由程序打开的游戏无法重开，写成可调的轮数会让人误以为会接着跑。
              <div className="fa-fixed"><span className="bd-n num">1</span><div><h2>号码轮数</h2><p>已停在小卡比兽时只跑一轮，没命中就停下。要一直刷，请选「从桌面开始」。</p></div></div>
            ) : <RoundsBlock title="号码轮数" text={cfg.tidLoop.kind === 'once' ? '只跑一轮，没命中也不删档' : '没命中会删掉本轮新建的存档'} value={cfg.tidLoop} testId="auto-tid-loop" onChange={(tidLoop) => patch({ tidLoop })} />)}
            {P && <RoundsBlock title="轮数" text="没刷到就捉住反查，再读档重来" value={cfg.park.loop} testId="auto-park-loop" onChange={(loop) => patch({ park: { ...cfg.park, loop } })} />}
            {S && <RoundsBlock title="御三家轮数" text="没刷到就读回湖口存档" value={cfg.starterLoop} testId="auto-starter-loop" onChange={(starterLoop) => patch({ starterLoop })} />}
          </>}
        </section>
      )}
      {!topic && <footer className="fa-foot">
        <Seg label="跑法" value={cfg.mode} onChange={(mode) => patch({ mode })} options={[{ v: 'both', l: '号码和御三家' }, { v: 'tid', l: '只刷号码' }, { v: 'starter', l: '只刷御三家' }, { v: 'park', l: '玫瑰公园' }]} />
        {T ? <Seg label="起点" value={cfg.start} onChange={(value) => patch({ start: value })} options={[{ v: 'script', l: '从桌面开始' }, { v: 'capture', l: '已停在小卡比兽' }]} /> : P ? <button className="btn link" onClick={openSaves} data-testid="auto-park-save">{save ? `存档「${save.name}」，钓鱼竿在快捷键「${rod}」` : '正在读取当前存档'}</button> : <span>从湖口存档开始</span>}
        {/* SPEC-36：删除存档不可恢复，这一句始终显示。 */}
        <p data-testid="auto-consequence" className={after.wipe ? 'wipe' : undefined}>{P && `${startState(cfg)}。`}{after.text}</p>
      </footer>}
      <StageSide items={list} stage={{ ...stage, topic }}>
        <LaunchCheck id="auto-checks" testId="auto-check" listId="auto-preflight" checks={items} values={values} missing={miss} ready={items.filter((p) => p.required && p.status === 'ok').length} idle={idle} other={other} error={error} onRetry={() => setAttempt((n) => n + 1)} onFix={fixItem} direct />
        <button className="btn primary lg" data-testid="auto-start" data-tour="auto-start" disabled={!ready || starting} title={miss.length ? `尚缺：${miss.map((m) => m.label).join('、')}` : undefined} onClick={go}>{starting ? <Spinner /> : <I.play s={15} />}开始</button>
      </StageSide>
    </div>
  );
}

const RangeRow = ({ id, label, hint, value, step, onChange }: { id: string; label: string; hint: string; value: number; step: number; onChange: (v: number) => void }) => (
  <div className="fa-range"><label htmlFor={id}><b>{label}</b><small>{hint}</small></label><NumInput id={id} className="soft" width={150} value={value} min={0} max={ADV_MAX} step={step} suffix="帧" onChange={(v) => onChange(Math.trunc(v))} /></div>
);

/** 两段 delay 要同屏放下，所以珠子横着铺，一段五行。 */
const DELAY_ROWS = 5, DELAY_COLS = 30, DELAY_BEADS = DELAY_ROWS * DELAY_COLS;
function DelayBlock({ title, text, value, color, testId, onChange }: { title: string; text: string; value: number; color: string; testId: string; onChange: (v: number) => void }) {
  const before = useRef(value);
  return (
    <div className="fa-block">
      <div className="hs-now">
        <BigNum value={value} min={0} max={ADV_MAX} label={`${title}（帧）`} onChange={onChange} onFocus={() => { before.current = value; }} onUndo={() => onChange(before.current)} testId={testId} />
        <div className="bd-text"><h2>{title}</h2><p>{text}</p></div>
        <Steps value={value} by={1} min={0} max={ADV_MAX} onChange={onChange} what={title} />
      </div>
      <BeadField colors={Array.from({ length: Math.min(DELAY_BEADS, value) }, () => color)} rows={DELAY_ROWS} cols={DELAY_COLS} more={value > DELAY_BEADS} className="hs-lane" />
      {value > DELAY_BEADS && <div className="hs-cap dim">图中只画前 {DELAY_BEADS} 颗</div>}
    </div>
  );
}

const ROUNDS: [number, string][] = [[0, '刷到为止'], [1, '单次'], [5, '5 轮'], [20, '20 轮']];
function RoundsBlock({ title, text, value, testId, onChange }: { title: string; text: string; value: LoopMode; testId: string; onChange: (v: LoopMode) => void }) {
  const n = loopCount(value), before = useRef(value), to = (v: number) => onChange(toLoop(v));
  return (
    <div className="fa-block">
      <div className="hs-now">
        {n ? <BigNum value={n} min={1} max={9999} label={title} onChange={to} onFocus={() => { before.current = value; }} onUndo={() => onChange(before.current)} testId={testId} /> : <span className="bd-n fa-inf" aria-label="刷到为止">∞</span>}
        <div className="bd-text"><h2>{title}</h2><p>{text}</p></div>
        <Steps value={n} by={1} min={0} max={9999} onChange={to} what={title} />
      </div>
      <div className="fa-chips" role="group" aria-label={title}>{ROUNDS.map(([v, l]) => <button key={v} aria-pressed={n === v} onClick={() => to(v)}>{l}</button>)}</div>
    </div>
  );
}

function TrainerTopic({ cfg, patch, problem }: { cfg: FullAutoConfig; patch: (p: Partial<FullAutoConfig>) => void; problem?: string }) {
  const { look, name, pinyin } = cfg.trainer, set = (p: Partial<FullAutoConfig['trainer']>) => patch({ trainer: { ...cfg.trainer, ...p } }), n = nameChars(name).length;
  return (
    <>
      <div className="fa-look">
        <img src={LOOKS[look] ?? LOOKS[0]} alt="" />
        <div role="radiogroup" aria-label="主角外观">{LOOKS.map((src, i) => <button key={src} type="button" role="radio" aria-checked={i === look} aria-label={`外观 ${i + 1}`} onClick={() => set({ look: i })} data-testid={`auto-look-${i}`}><img src={src} alt="" draggable={false} /></button>)}</div>
      </div>
      <NameBalls name={name} />
      <div className="fa-fields">
        <label>名字<input className="inp" value={name} placeholder="小雨" spellCheck={false} autoComplete="off" onChange={(e) => set({ name: e.target.value })} data-testid="auto-name" /></label>
        <span className={'num' + (n > 6 ? ' warn' : '')}>{n} / 6</span>
        <label>拼音<input className="inp" value={pinyin} placeholder="xiao yu" spellCheck={false} autoComplete="off" autoCapitalize="off" onChange={(e) => set({ pinyin: e.target.value })} data-testid="auto-pinyin" /></label>
      </div>
      {/* SPEC-35：内置取名只会输入汉字。 */}
      <p className="fa-p">一至六个汉字，拼音逐字填写、用空格隔开，不标声调，ü 写作 v。劲敌用默认名字。</p>
      {problem && <p className="fa-p warn" role="status">{problem}</p>}
    </>
  );
}

function StarterTopic({ cfg, set, patch, save, onSaves }: { cfg: FullAutoConfig; set: (c: FullAutoConfig) => void; patch: (p: Partial<FullAutoConfig>) => void; save: string; onSaves?: () => void }) {
  const P = cfg.mode === 'park', version = activeSave(useSaves())?.version, f = goalFilter(cfg), shiny = mustShine(f), min = f.ivMin ?? [0, 0, 0, 0, 0, 0], max = f.ivMax ?? [31, 31, 31, 31, 31, 31], natures = f.natures ?? [];
  const filter = (p: Partial<TargetFilter>) => set(withFilter(cfg, p));
  const range = (i: number, lo: number, hi: number) => {
    const ivMin = min.map((v, k) => (k === i ? lo : v)), ivMax = max.map((v, k) => (k === i ? hi : v));
    filter({ ivMin: ivMin.some((v) => v > 0) ? ivMin : undefined, ivMax: ivMax.some((v) => v < 31) ? ivMax : undefined });
  };
  const cell = (i: number, which: 'lo' | 'hi') => <input className="inp num" inputMode="numeric" aria-label={`${STATS[i]}${which === 'lo' ? '最小' : '最大'}`} value={(which === 'lo' ? min : max)[i]} onFocus={(e) => e.currentTarget.select()}
    onChange={(e) => { const v = Math.min(31, Number(e.target.value.replace(/\D/g, '')) || 0); if (which === 'lo') range(i, v, Math.max(v, max[i])); else range(i, Math.min(v, min[i]), v); }} />;
  return (
    <>
      <div className={'fa-mons' + (P ? ' many' : '')} role="radiogroup" aria-label={P ? '宝可梦' : '御三家'}>{(P ? PARK.map((s) => s.id) : STARTERS).map((id) => (
        // 换了存档后，已选中的可能属于另一版本，仍显示为选中，由启动检查说明。
        <button key={id} role="radio" aria-checked={id === goalOf(cfg).species} disabled={P && !!version && !!versionConflict(id, version)} title={(P && version && versionConflict(id, version)) || undefined} onClick={() => set(withGoal(cfg, { species: id }))} data-testid={`auto-mon-${id}`}><svg viewBox="0 0 100 100" aria-hidden="true"><MonImage id={id} shiny={shiny} x={0} y={0} width={100} height={100} /></svg>{spName(id)}</button>
      ))}</div>
      {P && <p className="fa-p fa-note">{version && '灰色的几只在当前存档的版本里召唤不了。'}只有洛奇亚在主机上试过，其余尚未实机验证。</p>}
      <div className="fa-cond">
        <span>闪光</span>
        <div>
          <div className="fa-chips"><button className="gold" aria-pressed={shiny} onClick={() => filter({ shiny: 'either' })}>必须闪光</button><button aria-pressed={!shiny} onClick={() => filter({ shiny: undefined })}>不限</button></div>
          {/* SPEC-11：托管流程只因疑似出闪停下，不写明会让人以为普通的合格个体会留下。 */}
          <p className={'fa-p' + (shiny ? '' : ' warn')}>{shiny ? save : '仍然只在疑似出闪时停下。性格和个体值合格但不闪的，会读档重来。'} {shiny && onSaves && <button className="btn link" onClick={onSaves}>更换存档</button>}</p>
        </div>
        <span>性格</span>
        <div className="fa-chips"><button aria-pressed={!natures.length} onClick={() => filter({ natures: undefined })}>不限</button>{NATURES.map((n) => <button key={n} aria-pressed={natures.includes(n)} onClick={() => { const next = natures.includes(n) ? natures.filter((x) => x !== n) : [...natures, n]; filter({ natures: next.length ? next : undefined }); }}>{n}</button>)}</div>
        <span>个体值</span>
        <Abacus label="个体值范围" className="fa-aba" onRange={(i, lo, hi) => range(i, lo, lo === hi ? 31 : hi)} rows={STATS.map((label, i) => ({ label, lit: (v) => v >= min[i] && v <= max[i], end: <span className="fa-iv">{cell(i, 'lo')}–{cell(i, 'hi')}</span> }))} />
        <span>搜索</span>
        <RangeRow id={P ? 'auto-park-range' : 'auto-starter-range'} label="每轮找到第几帧为止" hint="这个范围内没有合格的个体，就读档重来。" value={P ? cfg.park.range : cfg.starterRange} step={10000} onChange={(range) => patch(P ? { park: { ...cfg.park, range } } : { starterRange: range })} />
      </div>
    </>
  );
}

// ════════ 运行 ════════
/** 本次运行的开始时刻。接着刷御三家时从刷号码算起。 */
const since = (t: TaskView) => t.before?.startedAt ?? t.startedAt;
/** 上一轮怎么结束的。只写后端报过的结果。 */
function lastRound(task: TaskView): string {
  const last = task.history.at(-1);
  if (!last) return task.round > 1 ? '' : '第一轮';
  const n = task.namings?.find((x) => x.round === last.round);
  if (n?.readTid != null) { const d = lateBy(n); return `上一轮得到 ${tid6(n.readTid)}，${d === undefined ? '不是目标' : `${lateText(d)}`}，已删档重开`; }
  return `上一轮${outcomeOf(last).l}${last.actualDelay !== undefined ? `，实测 delay ${last.actualDelay}` : ''}`;
}

/** 运行和停下的画面，与两个半自动页共用一座舞台：刷号码的主角是锁定的号码，其余是目标精灵。 */
function AutoRun({ task, cfg, set, start, back }: { task: TaskView; cfg: FullAutoConfig; set: (c: FullAutoConfig) => void; start: (c: FullAutoConfig) => Promise<void>; back: (topic?: AutoTopic) => void }) {
  useRunPage();
  const stopped = task.status === 'stopped', stopping = taskStopping(task), side = useSideSlot();
  useNow(task.progress ? 100 : 500, !stopped);
  const mode = task.fullAuto!, tid = task.kind === 'tid', park = mode === 'park', species = tid ? undefined : task.summary?.frozen.species || goalOf(cfg).species;
  const s = task.summary, p = task.progress, past = !!p && pastTrigger(task), overdue = !!p && past && !(targetEtaNow(p) > 0);
  const row = useTargetRow(task.runId, task.round, tid ? s?.lockedAdv : undefined), hit = task.before?.naming?.targetTid;
  const number = row ? tid6(row.display) : tid && task.naming ? tid6(task.naming.targetTid) : '';
  const steps = autoSteps(mode, species ?? goalOf(cfg).species, task.startPoint === 'script' || task.round > 1).filter((step) => step.part === partOf(task.kind));
  const blink = !p && task.capture && isBlinkPhase(task.phase) ? task.capture : undefined;
  const alert = task.timeline.filter((n) => n.phase === task.phase && (n.kind === 'warn' || n.kind === 'error')).at(-1);
  const spent = typeof task.phaseSince === 'number' ? Date.now() - task.phaseSince : undefined, last = lastPhaseTime(task), lines = alert && <p className={alert.kind} role="status">{alert.text}</p>;
  const now = stopping ? <BeadCount value="" title="正在停止"><p>等待任务确认</p></BeadCount>
    : blink ? (
      <BeadCount value={String(blink.done)} unit={`/ ${blink.total} 次`} roll title={task.phase === 'correction' ? '校正当前帧' : '测种'}>
        <p>{blink.done < blink.total - 1 ? '每看到一次眨眼，就有一批球归位' : '只差最后一次眨眼'}</p>{lines}
      </BeadCount>
    ) : p && !overdue ? (
      <BeadCount value={fmtInt(Math.max(0, past ? p.targetAdv - projectedAdv(p) : p.triggerAdv - p.currentAdv))} roll={!past} title={past ? '帧后到达目标' : tid ? '帧后开始取名' : park ? '帧后开始撞' : '帧后选择宝可梦'}>
        {/* SPEC-03/14：倒计时和帧数各自取数，不能互相换算。 */}
        <p>预计还要 <b className="num" data-testid="countdown">{fmtDuration(past ? targetEtaNow(p) : etaNow(p))}</b></p>{lines}
      </BeadCount>
    ) : (
      <BeadCount value={spent === undefined ? '' : fmtClockSpan(spent)} unit={spent !== undefined && spent < 60_000 ? '秒' : ''} title={task.phase === 'idle' ? '正在准备' : task.phaseLabel}>
        <p>{task.phase === 'idle' ? PREPARING_SUB : last !== undefined ? `上次用时 ${fmtElapsed(last)}` : ''}</p>{lines}
      </BeadCount>
    );
  const facts = tid ? (
    <div className="tid-hit">{row
      ? <p><span>已锁定</span><b className="num" data-testid="tid-target">{tid6(row.display)}</b><span>目标 Adv <b className="num">{fmtInt(row.adv)}</b></span></p>
      : <p className="tid-seek"><span>目标号码</span>{cfg.targets.slice(0, 3).map((n) => <TargetNumber key={n} n={n} />)}{cfg.targets.length > 3 && <span>等 {cfg.targets.length} 个</span>}</p>}</div>
  ) : <SearchResult task={task} target={s?.frozen.target ?? goalOf(cfg)} />;
  return (
    <div className={'live-page fa-run' + (tid ? ' tid-run' : '')} data-testid={stopped ? 'auto-end' : 'auto-run'} data-part={partOf(task.kind)} data-end={stopped ? endOf(task) : undefined}>
      {tid ? <TargetTint /> : <TargetTint own id={species} shiny={mustShine(goalFilter(cfg))} />}
      <RunBeads task={task} species={species} shiny={mustShine(goalFilter(cfg))} number={number} bad={!!task.report && reportTone(task.report) === 'bad'} need={tid ? 0 : s?.frozen.shinyThresholdSec ?? 0}
        steps={steps} skipBefore={0} pending={[]} facts={facts} now={now}
        head={(
          <header className="run-head"><div className="run-head-r"><div className="run-head-t">
            <h1>{tid ? '刷号码' : spName(species!)}</h1>
            <div className="run-meta">
              <span>{task.round > 0 ? `第 ${task.round} ${task.loop.kind === 'count' ? `/ ${task.loop.count} ` : ''}轮` : stopped ? '尚未开始' : '准备中'}</span>
              {!stopped && <Elapsed since={since(task)} />}
              {tid && mode === 'both' && <span>命中后接着刷{spName(cfg.starter.species)}</span>}
              {hit !== undefined && <span className="fa-hit" role="img" aria-label={`号码 ${tid6(hit)} 已命中`}>已命中<NumberBalls text={tid6(hit)} tone="gold" /></span>}
            </div>
          </div></div></header>
        )}
        notice={!stopped && <StoppingNote task={task} />}
        delay={<span data-testid="auto-last">{lastRound(task)}</span>}
        ended={stopped && <EndStats task={task} />}
        report={stopped && <AutoReport task={task} cfg={cfg} number={number} set={set} start={start} back={back} />} />
      {side && createPortal(stopped ? <Log task={task} /> : <>
        <Log task={task} />
        {/* 停止按钮与首页的开始按钮在同一处。 */}
        <div className="hs-go hunt-bar">
          <span className="ab-status"><span className="dot sig live" /><span className="ab-t"><b>{stopping ? '正在停止' : '正在运行'}</b><small>{task.phaseLabel}</small></span></span>
          <button className="btn danger lg" onClick={stopTask} disabled={stopping} data-testid="stop">{stopping ? <Spinner /> : <I.stop s={13} />}{stopping ? '正在停止…' : task.status === 'preparing' ? '取消准备' : '停止'}</button>
        </div>
      </>, side)}
    </div>
  );
}

const Log = ({ task }: { task: TaskView }) => <ul className="fa-log" data-testid="auto-log">{task.timeline.slice(-12).map((n) => <li key={n.id} className={n.kind}><time className="num">{new Date(n.ts).toTimeString().slice(0, 5)}</time><span>{n.text}</span></li>)}</ul>;

// ════════ 停下 ════════
/** 目标与实际落点。相差不多时一帧一颗，太远时中间断开，只写数字。 */
function LateScale({ d }: { d: number }) {
  const far = Math.abs(d) > 8, gap = far ? 8 : Math.abs(d), left = Math.floor((12 - gap) / 2), a = left, b = left + gap, [target, actual] = d < 0 ? [b, a] : [a, b], x = (i: number) => 24 + 42.6 * i;
  return (
    <svg className="fa-scale" viewBox="0 0 560 104" role="img" aria-label={`实际比目标${lateText(d)}`}>
      <rect y="38" width="560" height="5" rx="2.5" fill="var(--bead-off)" />
      {Array.from({ length: 13 }, (_, i) => i === target || i === actual ? <g key={i} transform={`translate(${x(i)} 40)`}><circle r="21" fill="var(--ball-low)" /><path d="M-21 0A21 21 0 0 1 21 0Z" fill={i === target ? '#ffd23f' : '#ff8f7a'} /><path d="M-21 0H21" stroke="#221a42" strokeWidth="3" /><circle r="6" fill="#fff" stroke="#221a42" strokeWidth="3" /></g> : far && i > a + 2 && i < b - 2 ? null : <circle key={i} cx={x(i)} cy={40} r={i > a && i < b ? 15 : 11} fill={i > a && i < b ? '#ff8f7a' : 'var(--bead-off)'} />)}
      {far && <text x={(x(a) + x(b)) / 2} y="46" fontSize="17" className="gap">{fmtInt(Math.abs(d))} 帧</text>}
      <text x={x(target)} y="92" fontSize="16">目标</text><text x={x(actual)} y="92" fontSize="16">实际</text>
    </svg>
  );
}

/** 停下后的报告：发生了什么、接下来能做什么。精灵、号码和落下的球由舞台画。 */
function AutoReport({ task, cfg, number, set, start, back }: { task: TaskView; cfg: FullAutoConfig; number: string; set: (c: FullAutoConfig) => void; start: (c: FullAutoConfig) => Promise<void>; back: (topic?: AutoTopic) => void }) {
  const [busy, setBusy] = useState(false), end = endOf(task), n = task.naming, report = task.report, tid = task.kind === 'tid';
  const species = task.summary?.frozen.species || goalOf(cfg).species, [endedAt] = useState(() => Date.now());
  /** 接着刷御三家时，小结只算这一段，这里补上连同刷号码的总用时。 */
  const both = task.before && <p>连同刷号码共用 {fmtElapsed(Math.max(0, (task.summary?.endedAt ?? endedAt) - since(task)))}</p>;
  const again = async (next: FullAutoConfig) => {
    setBusy(true);
    // 启动被拒绝时停在这一屏。改过的 delay 已写进设置，补齐条件后可以再点。
    if (next !== cfg) set(next);
    try { await start(next); } catch (error) { toast(errorText(error), 'error', 6000); } finally { setBusy(false); }
  };
  const Go = ({ children, next, primary }: { children: ReactNode; next: FullAutoConfig; primary?: boolean }) => <button className={'btn' + (primary ? ' primary' : '')} disabled={busy} onClick={() => void again(next)}>{busy && primary && <Spinner />}{children}</button>;
  const settings = (primary?: boolean) => <button className={'btn' + (primary ? ' primary' : '')} onClick={() => back()} data-testid="auto-back">返回设置</button>;
  const log = <button className="btn" onClick={() => openLog({ runId: task.runId, round: task.round || undefined })}>查看日志</button>;
  const wrap = (title: ReactNode, body: ReactNode, actions: ReactNode) => <>
    {number && <div className="bd-no" role="img" aria-label={`目标号码 ${number}`} />}
    <section className={'report ' + (end === 'miss' ? 'warn' : report ? reportTone(report) : '')} data-testid="stop-report" aria-live="polite">
      <div className="report-h"><div className="grow"><h2>{title}</h2>{body}</div></div>
      <ControllerNeutralInfo receipt={report?.controllerNeutral} />
      <div className="report-f">{actions}</div>
    </section>
  </>;

  if (end === 'tidHit' || end === 'continuing') return wrap(<>命中 {tid6(n!.targetTid)}</>, <>
    <p>游戏里显示的号码一致，存档在湖口</p>
    {end === 'continuing' ? <p className="fa-wait"><Spinner />正在接着刷御三家</p> : task.continueError && <p className="warn" role="alert">{task.continueError}</p>}
  </>, end === 'continuing' ? null : <><Go primary next={{ ...cfg, mode: 'starter' }}>接着刷御三家</Go>{settings()}</>);

  // SPEC-11/12：判闪靠对话间隔，结论仍是疑似，不能写成已经确认。
  if (end === 'starterHit') return wrap(report!.title, <><p>请在游戏里确认后自行存档</p>{report!.code === 'reverseGuard' && report!.detail && <p>{report!.detail}</p>}{both}</>, <>{settings(true)}{log}</>);

  if (end === 'miss') {
    const d = lateBy(n!), delay = suggestedDelay(n!), change = delay !== undefined && delay !== cfg.tidDelay;
    return wrap(d === undefined ? '号码不是目标' : lateText(d), <>
      <p>得到 <b className="num">{tid6(n!.readTid!)}</b>，目标是 <b className="num">{tid6(n!.targetTid)}</b>{d === undefined && '。目标附近没有这个号码，测种结果可能有误'}</p>
      {d !== undefined && d !== 0 && <LateScale d={d} />}
      {/* SPEC-33/36：停下时游戏还开着、存档还在，内置开局不会替玩家关闭或删除。 */}
      <p>{cfg.start === 'script' ? '再来一轮之前，请先在主机上关闭游戏、删除这份存档，并停在桌面' : '再来一轮之前，请先让游戏回到小卡比兽眨眼的画面'}</p>
    </>, <>
      {change && <Go primary next={{ ...cfg, tidDelay: delay }}>delay 改成 {fmtInt(delay)}，再来一轮</Go>}
      <Go primary={!change} next={cfg}>{change ? '不改，再来一轮' : '再来一轮'}</Go>{settings()}
    </>);
  }

  const steps = autoSteps(task.fullAuto!, species, true), step = report && steps[stepAt(steps, task.kind, report.phase)];
  const fix = report?.suggestions.find((s) => s.action.kind !== 'openRecord' && s.action.kind !== 'openThreshold')?.action as Exclude<StopReport['suggestions'][number]['action'], { kind: 'openRecord' } | { kind: 'openThreshold' }> | undefined;
  const failed = end === 'error';
  return wrap(failed ? (step ? `停在「${step.label}」` : '没能开始') : end === 'stopped' ? '已停止' : '轮数跑完了', <>
    {report && end !== 'stopped' && <p className={failed ? 'warn' : undefined} role={failed ? 'alert' : undefined}><b>{report.title}</b>{report.detail && report.detail !== report.title && `：${report.detail}`}</p>}
    {failed && report?.inputsStopped && <p>画面保留在原处，没有再按键</p>}{both}
  </>, <>
    {nameTrouble(task) && <button className="btn primary" onClick={() => back('me')}>改名字</button>}
    {failed && fix && (fix.kind === 'connectVideo' || fix.kind === 'connectEasyCon') && <button className="btn primary" onClick={() => { back(); void requestFix(fix); }}>重新连接设备</button>}
    {/* 只切换页面，不替玩家开始。 */}
    {failed && <button className="btn" onClick={() => { dismissTask(); navigate(tid ? 'tid' : 'hunt'); }} data-testid="auto-semi">改用半自动</button>}
    {settings(!failed)}{log}
  </>);
}

/** 测试用：清掉切页保留的内容。 */
export const resetAutoDraft = () => { window.clearTimeout(saveTimer); saveTimer = flush = undefined; draft = null; numberInput = ''; writing = Promise.resolve(); setState(() => ({ task: null })); };
