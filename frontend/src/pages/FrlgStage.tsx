import { memo, useEffect, useRef, useState, type KeyboardEvent as KeyPress, type MouseEvent, type ReactNode } from 'react';
import type { FrlgPlanRequest, ScriptRunState } from '../contract/types';
import { fmtClock, fmtClockSpan, fmtElapsed, fmtInt } from '../lib/format';
import { FRLG_STEPS, shotText, type FrlgLine, type FrlgProgress, type FrlgStep } from '../lib/frlg-progress';
import { frlgSay } from '../lib/frlg-words';
import { getState, openLog, setUi, useStore, type FrlgRunInfo, type FrlgView } from '../store';
import { TargetTint, useNow } from '../ui/common';
import { Glide, TargetTile } from '../ui/handoff';
import { I, Spinner } from '../ui/icons';
import { Swap } from '../ui/RunBeads';
import type { RunCheck } from './Frlg';
import { Ball, BALL_IN_HAND, FrlgField } from './FrlgField';
import { ivList, SHINY_RESULT_LABEL } from './FrlgPanels';

/**
 * 火叶的一个页面从头用到尾：左边是目标精灵，右边是名字、几句话和一个按钮。点哪句话，哪一项上台改；
 * 跑起来以后精灵站到场地中央，每一轮扔出一颗球，球离它多远就是离目标还差多少；跑完留着结果，等玩家看过再返回。
 */
export type FrlgTopic = 'species' | 'conds' | 'plan' | 'run';
/** 一句话里的一段。`gold` 是闪光，`no` 是出了问题、要点进去改的那半句。 */
export type Word = string | { text: string; tone: 'gold' | 'no' };
/** 主按钮现在做什么。同一时刻只有一件事可做。 */
export interface FrlgAct { kind: 'search' | 'cancel' | 'start' | 'stop'; label: string; off?: boolean; why?: string; go: () => void }
/** 按钮下面的一句话。`fix` 去能解决它的地方。 */
export interface FrlgNote { text: string; tone: 'dim' | 'warn' | 'bad'; busy?: boolean; fix?: () => void; detail?: string; id?: string }

export interface FrlgStageProps {
  view: FrlgView;
  /** 目标的图鉴号与名字；别处启动的运行不知道目标，图鉴号为 0 */
  species: number; name: string;
  /** 玩家要的是闪光，配置页按闪光配色显示 */
  wantShiny: boolean;
  topic: FrlgTopic | ''; setTopic: (topic: FrlgTopic | '') => void;
  /** 条件、方案、运行三句话，方案可能另有一行个体 */
  says: { id: FrlgTopic; words: Word[]; testId?: string }[];
  panel: ReactNode;
  act: FrlgAct; note: FrlgNote | null;
  run: FrlgRunInfo | null; progress: FrlgProgress;
  /** 这次运行出错停下的位置和原因 */
  error?: ScriptRunState['error'];
  natureZh: Record<string, string>;
  /** 按图鉴号查中文名 */
  dexName: (dex: number) => string;
  stopping: boolean; stop: () => void;
  close: () => void;
  /** 用同一个方案再跑一次；方案已作废或不能启动时为空 */
  again: (() => void) | null;
}

/** 双击的第二下、按住回车的连发都不算数：按钮原地换了用途，免得一次搜索完又点到开始。 */
const once = (go: () => void) => ({
  onClick: (e: MouseEvent) => { if (!(e.detail > 1)) go(); },
  onKeyDown: (e: KeyPress) => { if (e.repeat) e.preventDefault(); },
});
/** 停止只忽略紧跟着「开始」的那一下，急着连点时第三下就会停。 */
const halt = (go: () => void) => ({ onClick: (e: MouseEvent) => { if (e.detail !== 2) go(); }, onKeyDown: once(go).onKeyDown });

const STEP_TEXT: Record<FrlgStep, string> = { open: '重启游戏', wait: '等待目标帧', catch: '捕捉', check: '反查' };

/** 把一句话在逗号、顿号后面切开。写不下时整段换行，不会把「第 12,345 帧」拆成两行，标点也不会跑到行首。 */
export function clauses(words: Word[]): Word[][] {
  const out: Word[][] = [[]];
  for (const w of words) for (const text of (typeof w === 'string' ? w : w.text).split(/(?<=[，、])/)) {
    out[out.length - 1].push(typeof w === 'string' ? text : { ...w, text });
    if (/[，、]$/.test(text)) out.push([]);
  }
  return out.filter((part) => part.length);
}
function Words({ words }: { words: Word[] }) {
  return <span className="num">{clauses(words).map((part, i) => <span key={i} className="fs-part">{part.map((w, j) => (typeof w === 'string' ? w : <span key={j} className={w.tone}>{w.text}</span>))}</span>)}</span>;
}

/**
 * 当前这段等待还剩几秒、一共几秒。脚本把一轮拆成好几段等，这里只知道正在等的这一段，不能当成离目标帧还有多久。
 * 不到 5 秒的不报。剩余时间每秒更新几十次，只取整秒，免得跟着重绘。
 */
function useWait(on: boolean) {
  const left = useStore((s) => (on ? Math.ceil((s.script.waitLeftMs ?? 0) / 1000) : 0));
  const [seen, setSeen] = useState({ left: 0, total: 0 });
  if (seen.left !== left) setSeen({ left, total: left > seen.left ? left : left ? seen.total : 0 });
  return left > 0 && seen.total >= 5 ? { left, total: seen.total } : null;
}

/**
 * 现在是第几步。固定 HOME 的启动方案不报告游戏什么时候启动好，重开游戏期间出现 8 秒以上的等待就是在等目标帧，
 * 记到脚本报告下一个阶段为止。
 */
function useStep(progress: FrlgProgress, total: number) {
  const [long, setLong] = useState(-1);
  if (progress.step === 'open' && total >= 8 && long !== progress.marks) setLong(progress.marks);
  return progress.step === 'open' && long === progress.marks ? 'wait' : progress.step;
}

function Elapsed({ since }: { since: number }) {
  const now = useNow(1000);
  return <>{fmtElapsed(Math.max(0, now - since))}</>;
}

/** 右侧日志：只有时间和一句话，旧的退后，最新的最亮。滚上去看旧的时不跟随，回到底部继续。 */
export const FrlgLog = memo(function FrlgLog({ lines }: { lines: FrlgLine[] }) {
  const list = useRef<HTMLOListElement>(null);
  const [follow, setFollow] = useState(true);
  const bottom = () => { const el = list.current; if (el) el.scrollTop = el.scrollHeight; };
  useEffect(() => { if (follow) bottom(); }, [lines, follow]);
  useEffect(() => {
    const el = list.current;
    if (!follow || !el || typeof ResizeObserver !== 'function') return;
    const watch = new ResizeObserver(bottom);
    watch.observe(el);
    return () => watch.disconnect();
  }, [follow]);
  return (
    <div className="fs-log" data-tour="monitor-log">
      <ol className="fs-lines" ref={list} data-testid="frlg-log" aria-label="运行日志" onScroll={(e) => {
        const el = e.currentTarget;
        setFollow(el.scrollHeight - el.scrollTop - el.clientHeight < 12);
      }}>
        {lines.map((l) => <li key={l.id} className={l.tone}><time className="num">{fmtClock(l.ts)}</time><span className="num">{l.text}</span></li>)}
      </ol>
      <div className="fs-log-f">
        {!follow && <button className="btn link" onClick={() => { setFollow(true); bottom(); }}>回到最新</button>}
        <button className="btn link" onClick={() => openLog()}>完整日志</button>
      </div>
    </div>
  );
});

/** 这次运行锁定的方案，两行小字。 */
function PlanLines({ run, natureZh }: { run: FrlgRunInfo | null; natureZh: Record<string, string> }) {
  // 指定 Seed 与帧数时方案没有个体信息，只写 Seed 和帧。
  const t = run?.target?.pid ? run.target : undefined;
  return (
    <div className="fs-frozen num" data-tour="run-locked">
      {run ? <p>Seed {run.seed}，第 {fmtInt(run.advances)} 帧</p> : <p>本次运行并非由此页启动，故无方案信息。</p>}
      {t && <p><span className={t.shiny === 'None' ? undefined : 'gold'}>{SHINY_RESULT_LABEL[t.shiny] ?? t.shiny}</span>、{natureZh[t.nature] ?? t.nature}，{ivList(t.ivs).join(' ')}</p>}
    </div>
  );
}

/** 四步一行：做完的变暗，当前一步标出进行中，后面一步标出是下一步。 */
function Steps({ step, capture }: { step: FrlgStep | null; capture: boolean }) {
  const at = step ? FRLG_STEPS.indexOf(step) : -1;
  return (
    <ol className="bd-steps fs-steps" data-tour="run-timeline" aria-label="本轮步骤">
      {FRLG_STEPS.map((s, i) => (
        <li key={s} className={i < at ? 'done' : i === at ? 'cur' : i === at + 1 ? 'next' : ''} data-step={s} aria-current={i === at ? 'step' : undefined}>
          <span>{s === 'catch' && !capture ? '领取' : STEP_TEXT[s]}</span><small>{i === at ? '进行中' : i === at + 1 ? '下一步' : ''}</small>
        </li>
      ))}
    </ol>
  );
}

/** 跑完以后的那几句话。标题写不下时在分段处换行，不会把「闪光」和名字拆开。 */
function endWords(p: FrlgStageProps): { title: string[]; lines: string[]; good: boolean; detail?: string } {
  const { run, progress, error } = p, { end, round } = progress;
  const nth = round ? `第 ${fmtInt(round)} 轮` : '';
  const spent = progress.since !== null && progress.until !== null ? `总计用时 ${fmtElapsed(progress.until - progress.since)}` : '';
  const line = (...parts: string[]) => parts.filter(Boolean).join('，');
  // 原生校准看到闪光就停在战斗里，还没抓。
  const wild = end?.wild ? '尚未捕捉，画面停于战斗之中，请自行捕捉。' : '请于游戏内保存进度。';
  if (end?.kind === 'hit') return { title: ['命中目标'], good: true, lines: [line(nth && `于${nth}达成`, spent), '请于游戏内保存进度。'] };
  if (end?.kind === 'shiny') return { title: ['出闪'], good: true, lines: [line(nth && `${nth}${end.text}`, spent), wild] };
  if (end?.kind === 'maybe') return { title: ['疑似出闪'], good: true, lines: [line(nth, spent), '依存档的 ID 推算，此宝可梦或为闪光。请先查看能力页，再决定去留。'] };
  if (end?.kind === 'other') return { title: ['遇到闪光', end.dex ? p.dexName(end.dex) : ''], good: true, lines: [line(nth, spent), '并非目标宝可梦，画面已停于原处，是否捕捉由你决定。'] };
  if (end?.kind === 'items') return { title: ['道具均已保存'], good: true, lines: [line(nth && `进行至${nth}`, spent)] };
  const ran = nth ? `止于${nth}` : '尚未进入第 1 轮';
  if (end?.kind === 'done' && !run?.stopped && !error) return { title: ['校准已完成'], good: false, lines: [line(nth && `共运行 ${fmtInt(round ?? 0)} 轮`, spent)].filter(Boolean) };
  if (end && end.kind !== 'done') return { title: [run?.entry === 'native' ? '校准已停止' : '脚本已停止'], good: false, lines: [`${end.text}。`, ran] };
  if (error) return { title: [run?.entry === 'native' ? '校准出错' : '脚本出错'], good: false, lines: [frlgSay(error.message), ran], detail: `${error.file}:${error.line}` };
  if (run?.stopped) return { title: ['已停止'], good: false, lines: [ran] };
  return { title: ['脚本已结束'], good: false, lines: [progress.tail ? `最后一条日志：${progress.tail}` : '', ran].filter(Boolean) };
}

export function FrlgStage(p: FrlgStageProps) {
  const { view, topic, setTopic, progress, run } = p;
  const live = view === 'running' || view === 'ended', layout = live ? 'field' : topic ? 'open' : 'rest';
  // 精灵和条件是同一个面板的两页，来回切不重新上台。
  const sheet = topic === 'conds' ? 'species' : topic;
  const who = useRef<HTMLDivElement>(null), body = useRef<HTMLElement>(null);
  const wait = useWait(view === 'running'), step = useStep(progress, wait?.total ?? 0);
  // 脚本写过日志、却没有一句读得懂，才请玩家看日志。刚启动还没写日志的，按准备阶段显示。
  const lost = !progress.known && !!progress.tail;
  const back = () => setTopic('');

  // 键盘点开一项时焦点跟着上台，收起后回到原来那句话。鼠标点开的不动焦点，免得框线乱闪。
  const byKey = useRef(false), was = useRef<FrlgTopic | ''>('');
  const open = (next: FrlgTopic) => (e: MouseEvent) => { byKey.current = e.detail === 0; setTopic(next); };
  useEffect(() => {
    const left = was.current;
    was.current = topic;
    if (topic) { if (byKey.current && !body.current?.contains(document.activeElement)) body.current?.focus({ preventScroll: true }); }
    else if (left && document.activeElement === document.body) who.current?.querySelector<HTMLElement>(`[data-say=${left}]`)?.focus({ preventScroll: true });
    byKey.current = false;
  }, [topic]);
  useEffect(() => {
    if (!topic || live) return;
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || getState().ui.popover || document.querySelector('.modal')) return;
      back();
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, [topic, live]);

  const ended = view === 'ended' ? endWords(p) : null;
  const other = progress.end?.kind === 'other' ? progress.end.dex ?? 0 : 0;
  const gold = !!ended?.good && progress.end?.kind !== 'items' && progress.end?.kind !== 'maybe';
  const lastShot = progress.shots.at(-1), thrown = !!lastShot && lastShot.round === progress.round;
  // 两项都对上的那一轮，球停在目标脚边；又开始新的一轮就说明不是它，球收回来。
  const caught = progress.end?.kind === 'hit' || (progress.end?.kind === 'shiny' && !progress.end.wild) || (thrown && !lastShot.seed && !lastShot.frame);
  // 场上只站目标；遇到别的闪光时换成遇到的那只。
  const onField = other || p.species;
  const act = p.act;
  const button = (
    <button className={'btn fs-act ' + (act.kind === 'stop' || act.kind === 'cancel' ? 'fs-quiet' : 'primary')} data-testid={{ search: 'frlg-plan', cancel: 'frlg-cancel', start: 'frlg-run', stop: 'frlg-stop' }[act.kind]}
      disabled={act.off} title={act.why || undefined} {...(act.kind === 'stop' ? halt : once)(act.go)}>
      {act.kind === 'cancel' && <Spinner />}{act.label}
    </button>
  );
  const note = p.note && (
    <p className={'fs-note ' + p.note.tone} role={p.note.tone === 'bad' ? 'alert' : undefined} title={p.note.detail} data-testid={p.note.id}>
      {p.note.busy && <Spinner s={13} />}
      {p.note.fix ? <button onClick={p.note.fix}>{p.note.text}</button> : <span>{p.note.text}</span>}
    </p>
  );

  return (
    <div className="live-page" data-testid="frlg-page">
      <TargetTint own id={p.species || undefined} shiny={p.wantShiny} />
      <div className="hs fs" data-topic={topic && !live ? topic : 'rest'} data-view={view} data-layout={layout}>
        <Glide of={who} when={layout} />
        {(!topic || live) && (
          <header className="fs-top">
            {view === 'running' && <span className="fs-pocket" data-out={thrown || undefined} key={progress.round ?? 'boot'}><Ball className={BALL_IN_HAND} /></span>}
            <h1>{live ? <Swap v={ended ? '结果' : progress.round ? `第 ${fmtInt(progress.round)} 轮` : lost ? '正在运行' : '准备阶段'} /> : '配置'}</h1>
            {view === 'running' && progress.since !== null && <span className="num">已运行 <Elapsed since={progress.since} /></span>}
          </header>
        )}

        {live ? (
          <FrlgField shots={progress.shots.filter((s) => s.seed || s.frame)} caught={caught} gold={gold} left={wait ? wait.left / wait.total : null} words={!lost && !ended}>
            {onField ? <TargetTile key={`field${other}`} className="fs-mon" id={onField} shiny={gold} /> : <Ball className="fs-mon fs-nobody" />}
          </FrlgField>
        ) : topic ? (
          <button className="hs-home fs-home" onClick={back} aria-label={`返回${p.name}`} title="收起（Esc）" data-testid="stage-home">
            {p.species ? <TargetTile key="home" className="fs-mon" id={p.species} shiny={p.wantShiny} /> : <I.target s={30} />}
          </button>
        ) : (
          <button className="fs-hero" onClick={open('species')} aria-label="更换目标" tabIndex={-1}>
            {p.species ? <TargetTile key="rest" className="fs-mon" id={p.species} shiny={p.wantShiny} /> : <I.target s={64} />}
          </button>
        )}

        <div ref={who} className="fs-who">
          {live ? (
            ended ? (
              <section className="fs-end" data-good={ended.good || undefined} aria-live="polite" data-testid="frlg-end" data-tour="run-report">
                <h2>{ended.title.map((part) => <span key={part} className="fs-part">{part}</span>)}</h2>
                {ended.lines.map((text) => <p key={text} title={ended.detail}><Words words={[text]} /></p>)}
                {!ended.good && lastShot && <p className="dim">最近一轮 {shotText(lastShot)}</p>}
                {(run || p.species > 0) && <div className="fs-name2">{run?.pokemon ?? p.name}</div>}
                <PlanLines run={run} natureZh={p.natureZh} />
                <div className="fs-go">
                  {p.again && !ended.good && <button className="btn fs-act primary" {...once(p.again)} data-testid="frlg-again">再次运行</button>}
                  <button className={'btn fs-act ' + (p.again && !ended.good ? 'fs-quiet' : 'primary')} {...once(p.close)} data-testid="frlg-close">{ended.good ? '完成' : '返回'}</button>
                </div>
              </section>
            ) : (
              <section className="fs-run" data-testid="frlg-live">
                <div className="fs-name2">{run?.pokemon ?? '一键乱数'}</div>
                <PlanLines run={run} natureZh={p.natureZh} />
                <div className="fs-now" data-tour="run-hero" aria-live="polite">
                  <h2><Swap v={p.stopping ? '正在停止' : lost ? '脚本正在运行' : step === 'wait' && progress.step === 'open' ? '等待目标帧' : progress.doing || '脚本已启动'} /></h2>
                  {wait && !p.stopping && <span className="num" title="本段等待的剩余时间"><b>{wait.left < 60 ? `${wait.left} 秒` : fmtClockSpan(wait.left * 1000)}</b></span>}
                </div>
                {!lost && <Steps step={step} capture={run?.capture ?? true} />}
                <p className="fs-last num">{lastShot ? `上一轮 ${shotText(lastShot)}` : lost ? '未能识别脚本进度，请查看右侧日志。' : progress.round ? '本轮结束后，即知与目标的偏差' : '检查完毕，即进入第 1 轮'}</p>
                <div className="fs-go" data-tour="run-actionbar"><button className="btn fs-act fs-quiet" data-testid="frlg-stop" disabled={p.stopping} {...halt(p.stop)}>{p.stopping ? <><Spinner />正在停止</> : '停止'}</button></div>
              </section>
            )
          ) : (
            <>
              <button className="hs-name" onClick={open('species')} title="更换目标" data-testid="frlg-change-target" data-say="species" data-tour="frlg-species"><span data-testid="frlg-target-name">{p.name}</span><I.sliders s={17} /></button>
              <div className="fs-says" data-tour="hunt-target">
                {p.says.map((say, i) => (
                  <button key={i} className={'fs-say' + (topic === say.id ? ' on' : '')} onClick={(e) => (topic === say.id ? back() : open(say.id)(e))} data-say={say.id} data-tour={`frlg-${say.id}`} data-testid={say.testId} aria-expanded={topic === say.id}><Words words={say.words} /></button>
                ))}
              </div>
              {!topic && <div className="fs-go" data-testid="frlg-actionbar" data-tour="hunt-start">{button}{note}</div>}
            </>
          )}
        </div>
        {topic && !live && <div className="fs-side" data-testid="frlg-actionbar" data-tour="hunt-start"><button className="btn fs-done" onClick={back} data-testid="stage-done">完成</button>{button}</div>}
        {topic && !live && <section ref={body} key={sheet} tabIndex={-1} className={'hs-body at-' + sheet} data-testid={'stage-' + sheet} data-tour="hunt-stage">{p.panel}</section>}
      </div>
    </div>
  );
}

/** 启动检查里没通过的那一项写成按钮下面的一句话，点它去能解决的地方。等待回执的只说明正在检查；`searchOnly` 是日版，只能搜方案，没有地方可改。 */
export function checkNote(check: RunCheck, go: { topic: (topic: FrlgTopic) => void; device: 'video' | 'easycon'; searchOnly: boolean }): FrlgNote {
  const base = { text: check.detail, id: 'frlg-blocker' };
  if (check.status === 'pending') return { ...base, tone: 'dim', busy: true };
  if (go.searchOnly) return { ...base, tone: 'warn' };
  const fix = check.id === 'devices' ? () => setUi({ popover: go.device }) : check.id === 'package' ? () => go.topic('run') : check.id === 'slot' ? undefined : () => go.topic(check.at ?? 'plan');
  return { ...base, tone: 'warn', fix };
}

/** 方案写成一句话；没有方案时写搜索范围，或者指定的 Seed。 */
export const planWords = (seed: string, advances: number): Word[] => [`Seed ${seed}，第 ${fmtInt(advances)} 帧`];
export function rangeWords(r: FrlgPlanRequest): Word[] {
  if (!r.directMode) return [`搜索范围 ${fmtInt(r.minAdvances)} 至 ${fmtInt(r.maxAdvances)} 帧${r.seedMode == null ? '' : `，Seed 模式 ${r.seedMode}`}`];
  const seed = r.directSeed?.trim();
  return seed ? [`指定 Seed ${seed}，第 ${fmtInt(r.directAdvances ?? 0)} 帧`] : ['指定 Seed，', { text: '尚未填写', tone: 'no' }];
}
