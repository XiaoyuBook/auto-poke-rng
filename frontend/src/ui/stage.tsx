import { useEffect, useRef, useState, type KeyboardEvent as KeyPress, type MouseEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import type { PreflightItem, ScriptFile } from '../contract/types';
import { fileName } from '../lib/format';
import { errorText } from '../lib/frames';
import { motionScale } from '../lib/motion';
import { getState, useStore } from '../store';
import { useHoverPin } from './common';
import { useSideSlot } from './handoff';
import { I, Spinner } from './icons';
import { listScripts } from '../lib/scripts';

/**
 * 各页共用的舞台。每一页都是同一套排法：左边台上只有一个主角，右边从上到下是游戏画面、清单和主按钮。
 * 清单里一项一句话，点哪一项，哪一项就上台改，其余退后；再点一次、按 Esc 或「完成」回到主角。
 */

/** 半句话。`bad` 标出有问题、要点进去改的那半句。 */
export type Say = string | false | undefined | { bad: string };
export const bad = (text: string) => ({ bad: text });
/** 一项设置写成一句话。放不下时在逗号后换行，不从半句中间断开。 */
export function Sentence({ say, sep = '，' }: { say: Say[]; sep?: string }) {
  const parts = say.filter((x): x is string | { bad: string } => !!x);
  return <span className="v num">{parts.map((x, i) => <span key={i} className={typeof x === 'string' ? undefined : 'no'}>{typeof x === 'string' ? x : x.bad}{i < parts.length - 1 && sep}</span>)}</span>;
}

/** 清单里的一项。`tour` 是讲解锚点，制作视频时按它找位置。 */
export interface StageItem<T extends string> { id: T; label: string; say: Say[]; sep?: string; bad?: boolean; tour?: string }

export interface Topic<T extends string> {
  topic: T | '';
  /** 直接请某一项上台。从键盘触发时先调 `mark`，焦点才会跟着上台。 */
  setTopic: (topic: T | '' | ((was: T | '') => T | '')) => void;
  back: () => void;
  /** 记下这一次是不是键盘点的。 */
  mark: (e: MouseEvent, on?: boolean) => void;
  body: React.RefObject<HTMLElement>; list: React.RefObject<HTMLUListElement>; home: React.RefObject<HTMLButtonElement>;
}
/**
 * 台上是哪一项。键盘点开时焦点跟着上台，收起后回到原来那一行（清单里没有的回到 `home`）；
 * 鼠标点开的不动焦点，免得框线乱闪。Esc 收起，但有弹窗或浮层时让它们先收。
 */
export function useTopic<T extends string>(initial: T | '' = ''): Topic<T> {
  const [topic, setTopic] = useState<T | ''>(initial);
  const body = useRef<HTMLElement>(null), list = useRef<HTMLUListElement>(null), home = useRef<HTMLButtonElement>(null), was = useRef<T | ''>(initial), byKey = useRef(false);
  const back = () => setTopic('');
  useEffect(() => {
    const left = was.current;
    was.current = topic;
    if (topic) { if (byKey.current && !body.current?.contains(document.activeElement)) body.current?.focus({ preventScroll: true }); }
    else if (left && document.activeElement === document.body) (list.current?.querySelector<HTMLElement>(`[data-topic=${left}]`) ?? home.current)?.focus({ preventScroll: true });
    byKey.current = false;
  }, [topic]);
  useEffect(() => {
    if (!topic) return;
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || getState().ui.popover || document.querySelector('.modal, .ab-pop:not([hidden])')) return;
      back();
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, [topic]);
  return { topic, setTopic, back, mark: (e, on = true) => { byKey.current = !e.detail && on; }, body, list, home };
}

/** 右栏画面下方：清单，底部是状态和主按钮。`top` 是清单之前直接填写的几行，`tail` 排在清单之后。 */
export function StageSide<T extends string>({ items, stage, children, top, tail }: { items: StageItem<T>[]; stage: Topic<T>; children: ReactNode; top?: ReactNode; tail?: ReactNode }) {
  const side = useSideSlot(), { topic, setTopic, back, mark, list } = stage;
  return side && createPortal(
    <>
      {top}
      <ul className="hs-list" ref={list} data-testid="stage-list">
        {items.map((it) => (
          <li key={it.id}>
            <button className={(topic === it.id ? 'on' : '') + (it.bad ? ' bad' : '')} aria-expanded={topic === it.id} onClick={(e) => { mark(e); if (topic === it.id) back(); else setTopic(it.id); }} data-topic={it.id} data-tour={it.tour}>
              <span className="k">{it.label}</span><Sentence say={it.say} sep={it.sep} />
            </button>
          </li>
        ))}
        {tail && <li>{tail}</li>}
      </ul>
      <div className="hs-go hunt-bar">{children}</div>
    </>, side);
}

/** 一页里的几个视图，写在标题旁边。 */
export function ViewTabs<T extends string>({ value, options, onChange, label }: { value: T; options: { v: T; l: string; tip?: string }[]; onChange: (v: T) => void; label: string }) {
  return (
    <div className="hs-tabl" role="tablist" aria-label={label}>
      {options.map((o) => <button key={o.v} type="button" role="tab" aria-selected={o.v === value} className={(o.v === value ? 'on' : '') + (o.tip ? ' tipped' : '')} data-tip={o.tip} data-view={o.v} onClick={() => onChange(o.v)}>{o.l}</button>)}
    </div>
  );
}

// ───────── 启动检查 ─────────
/** 检查清单上方的一句话：条件齐了、正在检查，或者卡在哪里。 */
export interface CheckIdle { text: string; tone: 'ok' | 'warn' | 'busy'; note?: string }
/**
 * 启动检查：平时一行，悬停浮出清单，移开收起；点击后固定显示，再点或按 Esc 收起，点清单里的补齐按钮也会收起。
 * 定点和自动 TID 共用一份，两页的说法和操作始终一致。
 */
export function LaunchCheck({ id, checks, values = {}, missing, idle, ready, note, other, error, onRetry, onFix, direct, testId, listId }: {
  id: string;
  /** 要列出的检查项。 */ checks: PreflightItem[];
  /** 各项当前的取值，已就绪时写在右侧，启动前不必逐项点开就能核对。 */ values?: Partial<Record<string, string>>;
  /** 还没补齐的必需项。 */ missing: PreflightItem[];
  idle: CheckIdle;
  /** 已经就绪的必需项数。 */ ready: number;
  /** 清单标题旁的一句话。 */ note?: string;
  /** 另一个自动任务正在运行。 */ other?: boolean;
  error?: string; onRetry?: () => void;
  onFix: (item: PreflightItem) => void;
  /** 只差一项时，不展开清单也能直接补齐。 */ direct?: boolean;
  testId: string; listId: string;
}) {
  const pop = useHoverPin(), one = missing.length === 1 ? missing[0] : undefined;
  // 要玩家处理的排在最前，其次是仅作提醒的，已就绪的按原来的次序垫后。
  const rank = (p: PreflightItem) => (p.required && p.status === 'missing' ? 0 : p.status !== 'ok' ? 1 : 2);
  const rows = [...checks].sort((a, b) => rank(a) - rank(b));
  // 说明和详情都有时，标题下先写缺的原因；否则写其余项的情况。
  const why = one?.detail && one.why && one.why !== one.detail ? one.why : ready > 0 ? `其余 ${ready} 项均已就绪` : '补齐后即可开始';
  return (
    <div className={'ab-check' + (pop.open ? ' open' : '')} onPointerEnter={pop.show} onPointerLeave={pop.hide}
      onFocus={pop.show} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) pop.hide(); }}>
      <button type="button" className={'ab-check-btn' + (pop.pinned ? ' on' : '')} aria-expanded={pop.open} aria-controls={id} aria-pressed={pop.pinned} onClick={pop.toggle} data-testid={testId}>
        {missing.length > 0 ? (
          <span className="blocker" data-testid="blocker">
            <span className="ab-ic"><I.warn s={14} /></span>
            <span className="ab-t"><b>{one ? `尚缺 1 项：${one.label}` : `尚缺 ${missing.length} 项`}</b><small>{why}</small></span>
          </span>
        ) : (
          <span className="ab-status">
            <span className={'dot ' + idle.tone} />
            <span className="ab-t"><b>{idle.text}</b><small title={idle.note}>{idle.note ?? '启动后自动保存当前配置'}</small></span>
          </span>
        )}
        <I.chevron s={13} className="ab-check-chev" />
      </button>
      {/* SPEC-22：只差一项时，不必展开清单也能直接补齐。 */}
      {direct && one?.fix && <button className="btn sm fix ab-direct" onClick={() => onFix(one)} aria-label={`补齐：${one.label}`} data-testid="blocker-direct">补齐</button>}
      <div id={id} className="ab-pop" role="dialog" aria-label="启动检查" hidden={!pop.open}
        onClick={(e) => { if ((e.target as HTMLElement).closest?.('[data-fix]')) pop.close(); }}>
        <div className="ab-pop-h"><b>启动检查</b>{note && <span className="dim">{note}</span>}</div>
        {other && <div className="callout warn">另有自动任务正在运行。</div>}
        {error && <div className="callout warn" role="alert">{error}{onRetry && <button className="btn sm" onClick={onRetry}>重新检查</button>}</div>}
        <div className="checks" data-testid={listId}>
          {rows.map((p) => {
            // SPEC-15：网关把模板与识别框的像素差写在 why，未就绪的每一项都要给出原因；已就绪的写当前取值，没有取值可写时只说已就绪。
            const say = p.detail ?? (p.status === 'ok' ? values[p.id] || '已就绪' : p.why);
            return (
            <div className="check" key={p.id} data-status={p.status}>
              <span className="ic">{p.status === 'ok' ? <I.check s={14} className="good-t" /> : p.status === 'warn' || !p.required ? <I.info s={14} className="dim" /> : <I.warn s={14} className="warn-t" />}</span>
              <span className="t">
                <span className="ck-l">{p.label}{!p.required && <span className="dim">（可选）</span>}</span>
                <small className={p.status === 'ok' ? undefined : 'issue'} title={say}>{say}</small>
              </span>
              {p.status !== 'ok' && (p.fix || p.id === 'transitionConfig') && (
                <button className={'btn xs ' + (p.required ? 'fix' : 'ghost')} onClick={() => onFix(p)} data-fix={p.id}
                  aria-label={`${p.required ? '补齐' : '设置'}：${p.label}`} data-testid={one === p ? 'blocker-fix' : undefined}>{p.required ? '补齐' : '设置'}</button>
              )}
            </div>
            );
          })}
          {!checks.length && <div className="check"><span className="ic">{idle.tone === 'busy' ? <Spinner s={14} /> : <I.info s={14} className="dim" />}</span><span className="t dim">{idle.text}</span></div>}
        </div>
      </div>
    </div>
  );
}

// ───────── 脚本 ─────────
export interface Scripts { files: ScriptFile[]; loading: boolean; error: string; reload: () => void }
/** 全部脚本。进页面、切到和离开「脚本」时各读一次，外部新增的文件才看得到。重读期间先显示上一次的。 */
export function useScripts(open: boolean): Scripts {
  const [state, setState] = useState<Omit<Scripts, 'reload'>>({ files: [], loading: true, error: '' }), [attempt, setAttempt] = useState(0);
  const connected = useStore((s) => s.connected), session = useStore((s) => s.session);
  useEffect(() => {
    if (!connected) return;
    let live = true;
    listScripts(true).then((files) => { if (live) setState({ files, loading: false, error: '' }); },
      (error: unknown) => { if (live) setState((s) => ({ ...s, loading: false, error: errorText(error) })); });
    return () => { live = false; };
  }, [connected, session, open, attempt]);
  return { ...state, reload: () => setAttempt((n) => n + 1) };
}

export const LoadError = ({ load }: { load: Scripts }) => (load.error ? <p className="hs-warn" role="alert">脚本列表读取失败：{load.error} <button className="btn link" onClick={load.reload}>重试</button></p> : null);

/** 一轮里先后用到的脚本，一颗珠子一个。`bad` 是有问题时的说明，写在名字下面。 */
export interface SlotView<K extends string> { key: K; label: string; value?: string | null; bad?: string; note?: string }
export function SlotString<K extends string>({ slots, slot, onPick }: { slots: SlotView<K>[]; slot: K; onPick: (key: K) => void }) {
  return (
    <ol className="hs-slots" aria-label="本轮用到的脚本">
      {slots.map(({ key, label, value, bad, note }) => (
        <li key={key}><button className={(key === slot ? 'on' : '') + (value ? ' has' : '') + (bad ? ' bad' : '')} aria-current={key === slot} onClick={() => onPick(key)} data-slot={key}>
          <i /><span><b>{label}</b><small className="ellipsis">{bad ?? note ?? (fileName(value) || '未启用')}</small></span>
        </button></li>
      ))}
    </ol>
  );
}

/** 脚本文件清单：同类在前，其余在后，点一下就换。`none` 给出时最前面多一项「不使用」，给出文字则以它为名。 */
export function ScriptFiles({ load, value, category, label, none, builtin, onPick }: { load: Scripts; value?: string | null; category: ScriptFile['category']; label: string; none?: boolean | string; /** 「由程序完成」是否选中；给出时单列一项，与「不使用」并存。 */ builtin?: { on: boolean; pick: () => void }; onPick: (path: string | null) => void }) {
  const [q, setQ] = useState(''), [at, setAt] = useState(-1), list = useRef<HTMLDivElement>(null), { files } = load;
  useEffect(() => { setQ(''); setAt(-1); list.current?.scrollTo?.(0, 0); }, [label]);
  const key = q.trim().toLowerCase(), found = files.filter((f) => !key || f.path.toLowerCase().includes(key));
  const mine = found.filter((f) => f.category === category), rest = found.filter((f) => f.category !== category);
  /** 按显示次序排好的各项，键盘上下键在其中移动。「不使用」记为空。 */
  const shown: (string | null)[] = [...(!key && none ? [null] : []), ...mine.map((f) => f.path), ...rest.map((f) => f.path)];
  const item = (path: string | null, on: boolean) => { const i = shown.indexOf(path); return { id: `script-${i}`, className: 'hs-file' + (on ? ' on' : '') + (i === at ? ' at' : ''), role: 'option', 'aria-selected': on, onClick: () => onPick(path) }; };
  // 键盘选到的那一项始终看得见。
  useEffect(() => { if (at >= 0) list.current?.querySelector('.hs-file.at')?.scrollIntoView?.({ block: 'nearest' }); }, [at]);
  const row = (f: ScriptFile) => (
    <button key={f.path} {...item(f.path, f.path === value)}>
      <span className="ellipsis">{fileName(f.path)}</span>{f.params._闪帧 !== undefined && <small className="num">闪帧 {f.params._闪帧}</small>}{!f.builtin && <small>自建</small>}{f.path === value && <I.check s={15} />}
    </button>
  );
  return (
    <>
      <label className="spk-q"><I.search s={14} /><input value={q} placeholder="按名称查找" aria-label="查找脚本" role="combobox" aria-expanded aria-controls="script-list" aria-activedescendant={at in shown ? `script-${at}` : undefined} spellCheck={false}
        // 键入后先指着第一个结果，回车即选中它。
        onChange={(e) => { setQ(e.target.value); setAt(e.target.value.trim() ? 0 : -1); }} onBlur={() => setAt(-1)}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault();
            // 展示列表为空时保持未选中下标 -1，避免算出越界下标 0。
            setAt(shown.length > 0 ? Math.max(0, Math.min(shown.length - 1, at + (e.key === 'ArrowDown' ? 1 : -1))) : -1);
          }
          if (e.key === 'Enter' && shown.length > 0) {
            // 有高亮项直接确认该项；未高亮时有匹配脚本沿用首个匹配脚本，仅含「不使用」时确认该项。
            onPick(at in shown ? shown[at] : found.length > 0 ? (mine[0] ?? rest[0]).path : shown[0]);
          }
          if (e.key === 'Escape' && q) { e.preventDefault(); e.stopPropagation(); setQ(''); setAt(-1); }
        }} /></label>
      <div className="hs-filel" ref={list} id="script-list" role="listbox" aria-label={label}>
        {!key && builtin && <button className={'hs-file' + (builtin.on ? ' on' : '')} role="option" aria-selected={builtin.on} onClick={builtin.pick}><span>由程序完成</span>{builtin.on && <I.check s={15} />}</button>}
        {!key && none && <button {...item(null, !value && !builtin?.on)}><span>{none === true ? '不使用' : none}</span>{!value && !builtin?.on && <I.check s={15} />}</button>}
        {mine.map(row)}
        {rest.length > 0 && <h4>其他脚本</h4>}
        {rest.map(row)}
        <LoadError load={load} />
        {!load.error && !found.length && <p className="hs-p">{load.loading ? '正在读取脚本…' : key ? `没有名称含「${q.trim()}」的脚本。` : '脚本目录为空。'}</p>}
      </div>
    </>
  );
}

// ───────── 大数字与珠子 ─────────
/** 可以直接改的大数字。输入合法就立即生效，Esc 由 `onUndo` 退回聚焦时的样子。 */
export function BigNum({ value, digits = 0, min, max, disabled, label, onChange, onFocus, onUndo, testId }: { onFocus: () => void; onUndo: () => void; value: number; digits?: number; min: number; max: number; disabled?: boolean; label: string; onChange: (v: number) => void; testId: string }) {
  const [draft, setDraft] = useState<string | null>(null), dropped = useRef(false), text = draft ?? value.toFixed(digits);
  return (
    <input className={'bd-n num hs-n' + (text.length > 7 ? ' longer' : text.length > 5 ? ' long' : '')} inputMode="decimal" aria-label={label} disabled={disabled} value={text} style={{ width: `calc(${Math.max(1, [...text].reduce((w, c) => w + (c === '.' ? 0.36 : 1), 0))}ch + 6px)` }} data-testid={testId}
      onFocus={(e) => { onFocus(); dropped.current = false; setDraft(value.toFixed(digits)); const el = e.currentTarget; requestAnimationFrame(() => el.select()); }}
      onChange={(e) => {
        const raw = e.target.value.replace(/[０-９．]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(digits ? /[^\d.]/g : /\D/g, '').slice(0, 10), v = Number(raw);
        setDraft(raw);
        if (raw !== '' && Number.isFinite(v) && v >= min && v <= max) onChange(Math.round(v * 10 ** digits) / 10 ** digits);
      }}
      onBlur={() => { const v = Number(draft); if (!dropped.current && draft && Number.isFinite(v) && (v < min || v > max)) onChange(Math.max(min, Math.min(max, v))); setDraft(null); }}
      onKeyDown={(e: KeyPress<HTMLInputElement>) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === 'Enter') e.currentTarget.blur();
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); dropped.current = true; onUndo(); setDraft(null); e.currentTarget.blur(); }
      }} />
  );
}

/** 加减各一颗，按住连着加减。 */
export function Steps({ value, by, min, max, digits = 0, onChange, what }: { value: number; by: number; min: number; max: number; digits?: number; onChange: (v: number) => void; what: string }) {
  const live = useRef({ value, onChange }), timer = useRef(0);
  live.current = { value, onChange };
  useEffect(() => () => clearTimeout(timer.current), []);
  const go = (dir: number) => { const v = Math.max(min, Math.min(max, Math.round((live.current.value + dir * by) * 10 ** digits) / 10 ** digits)); if (v !== live.current.value) live.current.onChange(v); };
  const stop = () => clearTimeout(timer.current);
  const btn = (dir: number, icon: ReactNode, text: string) => (
    <button type="button" aria-label={text} onPointerDown={(e) => { if (e.button) return; stop(); go(dir); const again = () => { go(dir); timer.current = window.setTimeout(again, 60); }; timer.current = window.setTimeout(again, 380); }}
      onPointerUp={stop} onPointerLeave={stop} onPointerCancel={stop} onClick={(e) => { if (!e.detail) go(dir); }}>{icon}</button>
  );
  return <span className="hs-steps">{btn(-1, <I.minus s={18} />, `减少${what}`)}{btn(1, <I.plus s={18} />, `增加${what}`)}</span>;
}

/** 珠子的颜色，和运行页画布上的同名颜色一致。 */
export const BEAD = { coral: '#ff7b5a', mint: '#4fe0ab', gold: '#ffd23f', sky: '#4dc8ff', off: '' } as const;
/** 一列正好 10 颗，扫一眼就能数出大概多少帧。 */
export const LANE_ROWS = 10, LANE_COLS = 22, LANE = LANE_ROWS * LANE_COLS;

/**
 * 一片静止的珠子，画法与运行页画布相同，按列从左到右排。数量变化时新珠子弹出来，减掉的缩回去，颜色变了直接换。
 * `last` 是最后一颗填满的比例；颜色给空字符串时画成没点亮的底色。
 */
export function BeadField({ colors, rows, cols, more, last = 1, className }: { colors: string[]; rows: number; cols: number; more?: boolean; last?: number; className: string }) {
  const canvas = useRef<HTMLCanvasElement>(null), wake = useRef<() => void>();
  const data = useRef({ colors, more, last });
  data.current = { colors, more, last };
  useEffect(() => {
    const el = canvas.current!, g = el.getContext('2d')!;
    const beads: { r: number; to: number; at: number; color: string }[] = [];
    let raf = 0, first = true;
    const draw = (now: number) => {
      raf = 0;
      const { colors: want, more: cut, last: part } = data.current, scale = motionScale(), dpr = Math.min(2, devicePixelRatio || 1), W = el.clientWidth, H = el.clientHeight;
      if (!W || !H) return;
      if (el.width !== Math.round(W * dpr) || el.height !== Math.round(H * dpr)) { el.width = Math.round(W * dpr); el.height = Math.round(H * dpr); }
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, W, H);
      const dark = getComputedStyle(el).getPropertyValue('--bead-off') || '#34378a', pitch = Math.min(W / cols, H / rows), R = pitch * 0.44;
      let fresh = 0, busy = false;
      for (let i = 0; i < Math.max(want.length, beads.length); i += 1) {
        const on = want[i] !== undefined, b = (beads[i] ??= { r: 0, to: 0, at: 0, color: want[i] }), to = on ? 1 : 0;
        if (b.to !== to) { b.to = to; b.at = scale ? now + (first ? 90 : 0) + Math.min(320, fresh * (first ? 2.2 : 6)) * scale : 0; if (!scale) b.r = to; fresh += 1; }
        if (on) b.color = want[i];
        if (b.r !== b.to && now >= b.at) { b.r += (b.to - b.r) * 0.24; if (Math.abs(b.to - b.r) < 0.01) b.r = b.to; }
        if (b.r !== b.to) busy = true;
        const col = Math.floor(i / rows), x = pitch * (col + 0.5), y = pitch * ((i % rows) + 0.5), r = R * b.r;
        if (r < 0.3) continue;
        // 放不下时最后三列渐隐，表示后面还有。
        const alpha = cut && col >= cols - 3 ? [0.6, 0.35, 0.15][col - cols + 3] : 1;
        const paint = (color: string, a: number) => {
          g.globalAlpha = a; g.fillStyle = `color-mix(in srgb, ${color || dark} 78%, #0a0832)`; g.beginPath(); g.arc(x, y, r, 0, 7); g.fill();
          g.fillStyle = color || dark; g.beginPath(); g.ellipse(x, y - r * 0.09, r * 0.98, r * 0.91, 0, 0, 7); g.fill();
          if (r > 5 && color) { g.fillStyle = 'rgba(255,255,255,.36)'; g.beginPath(); g.ellipse(x - r * 0.3, y - r * 0.5, r * 0.26, r * 0.14, -0.5, 0, 7); g.fill(); }
        };
        if (i === want.length - 1 && part < 0.999) {
          paint(dark, alpha);
          g.save(); g.beginPath(); g.rect(x - r - 1, 0, (r * 2 + 1) * part, H); g.clip(); paint(b.color, alpha); g.restore();
        } else paint(b.color, alpha);
      }
      g.globalAlpha = 1;
      first = false;
      if (busy) raf = requestAnimationFrame(draw);
    };
    wake.current = () => { if (!raf) raf = requestAnimationFrame(draw); };
    const o = new ResizeObserver(() => wake.current?.()); o.observe(el);
    const themed = new MutationObserver(() => wake.current?.()); themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-base', 'style'] });
    return () => { o.disconnect(); themed.disconnect(); cancelAnimationFrame(raf); };
  }, [rows, cols]);
  useEffect(() => wake.current?.());
  return <canvas ref={canvas} className={className} aria-hidden="true" />;
}
