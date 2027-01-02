import type { ClipboardEvent, InputHTMLAttributes, ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { fmtInt, normSeed } from '../lib/format';
import { setUi } from '../store';
import { useSideSlot } from './handoff';
import { I, Spinner } from './icons';
import './desk.css';

/**
 * 工具页的骨架，与定点页同一套排法：左侧上方是标题和一句现状，余下的地方全归主角；
 * 右侧画面下方依次是设置和主按钮。设置少的页面直接在右侧填写，不另设弹窗。
 */
export function Desk({ tile, title, tabs, lead, one, acts, children, className, testId, tour }: {
  /** 标题左侧的宝可梦。 */
  tile?: ReactNode;
  title: ReactNode;
  tabs?: ReactNode;
  /** 标题下面的一句话：现在有什么，或者接下来该做什么。 */
  lead?: ReactNode;
  /** 选中的一只，代替那句话写在标题下面，见 `Specimen`。 */
  one?: ReactNode;
  acts?: ReactNode;
  children: ReactNode;
  className?: string;
  testId?: string;
  tour?: string;
}) {
  return (
    <div className={'dk' + (one ? ' one' : '') + (className ? ` ${className}` : '')} data-testid={testId} data-tour={tour}>
      <header className="dk-head">
        {tile}
        <div className="dk-title"><h1>{title}</h1>{tabs}</div>
        {acts && <div className="hs-acts">{acts}</div>}
        {one ?? (lead && <p className="dk-lead num">{lead}</p>)}
      </header>
      {children}
    </div>
  );
}

/**
 * 页面所需的配置尚未读出时的画面：读取中转圈；读取失败则写明原因，并可重新读取。
 * `children` 留给此时也必须能点的东西，例如脚本运行期间的停止按钮，不随读取画面延迟出现。
 */
export function DeskPending({ title, tabs, what, error, hint, onRetry, children }: {
  title: ReactNode;
  tabs?: ReactNode;
  /** 读取的是什么，写进「正在读取…」与「未能读取…」。 */
  what: string;
  /** 读取失败的原因，空串表示仍在读取。 */
  error?: string;
  /** 读取失败后该怎么做，写在原因下面。 */
  hint?: string;
  onRetry?: () => void;
  children?: ReactNode;
}) {
  const name = /^[!-~]/.test(what) ? ` ${what}` : what;
  return (
    <div className={'dk' + (error ? '' : ' wait')}>
      <header className="dk-head"><div className="dk-title"><h1>{title}</h1>{tabs}</div></header>
      {error ? (
        <section className="dk-blank" role="alert">
          <I.warn s={34} className="warn-t" />
          <h2>未能读取{name}</h2>
          <p>{error}</p>
          {hint && <p>{hint}</p>}
          {onRetry && <button type="button" className="btn" onClick={onRetry}>重新读取</button>}
        </section>
      ) : <section className="dk-blank" role="status"><Spinner s={28} /><h2>正在读取{name}…</h2></section>}
      {children && <div className="dk-keep">{children}</div>}
    </div>
  );
}

/** 右栏画面下方：设置在上，状态和主按钮在底部。没有主按钮的页面可以不给 `go`。 */
export function DeskSide({ children, go }: { children?: ReactNode; go?: ReactNode }) {
  const side = useSideSlot();
  return side && createPortal(<><div className="dk-side">{children}</div>{go && <div className="hs-go">{go}</div>}</>, side);
}

/** 右栏里的一行设置：左边是名目，右边是可以直接改的值。 */
export function Row({ label, children, tour, bad, as: Tag = 'div' }: { label: ReactNode; children: ReactNode; tour?: string; bad?: boolean; as?: 'div' | 'label' }) {
  return <Tag className={'dk-row' + (bad ? ' bad' : '')} data-tour={tour}><span className="k">{label}</span><span className="v num">{children}</span></Tag>;
}
/** 右栏里点得开的一行：说明现状，点一下去能改它的地方。 */
export function RowLink({ label, children, tour, bad, onClick, title }: { label: ReactNode; children: ReactNode; tour?: string; bad?: boolean; onClick: () => void; title?: string }) {
  return <button type="button" className={'dk-row link' + (bad ? ' bad' : '')} data-tour={tour} onClick={onClick} title={title}><span className="k">{label}</span><span className="v num">{children}</span></button>;
}
export const TextIn = ({ className = '', ...rest }: InputHTMLAttributes<HTMLInputElement>) => <input className={('dk-in num ' + className).trim()} autoComplete="off" spellCheck={false} {...rest} />;

/** 主按钮上方的一行状态。 */
export function GoStatus({ tone, children, action, testId, alert }: { tone: 'ok' | 'warn' | 'busy' | 'bad' | ''; children: ReactNode; action?: ReactNode; testId?: string; /** 操作失败时即时朗读。 */ alert?: boolean }) {
  return <div className="dk-status" role={alert ? 'alert' : 'status'} data-testid={testId}><span className={'dot ' + tone} /><span className="t">{children}</span>{action}</div>;
}

// ───────── Seed ─────────
export interface SeedPair { seed0: string; seed1: string }
/**
 * 从粘贴的文字里认出一对 Seed：两段（各不超过 64 位），或者 Seed[0-3] 四段 32 位。认不出时返回空。
 * 只有一段时由输入框照常处理。`full` 表示两段都须写全 16 位，不足的不补零。
 */
export function readSeeds(text: string, full?: boolean): SeedPair | null {
  const hex = text.match(/[0-9a-fA-F]{8,16}/g) ?? [];
  if (hex.length >= 4 && hex.slice(0, 4).every((h) => h.length === 8)) return { seed0: (hex[0] + hex[1]).toUpperCase(), seed1: (hex[2] + hex[3]).toUpperCase() };
  return hex.length >= 2 && (!full || hex.slice(0, 2).every((h) => h.length === 16)) ? { seed0: normSeed(hex[0]!), seed1: normSeed(hex[1]!) } : null;
}
/** Seed0、Seed1 两行。任意一行都可以整段粘贴，自动拆开填好。`valid` 判断单个 Seed 是否写得对。 */
export function SeedRows({ value, onChange, valid, ids, tour, disabled, full }: {
  value: SeedPair;
  onChange: (value: SeedPair) => void;
  valid: (word: string) => boolean;
  /** 两个输入框的测试标识。 */
  ids: [string, string];
  tour?: string;
  disabled?: boolean;
  /** 必须写全 16 位，少一位也不补零。 */
  full?: boolean;
}) {
  const paste = (e: ClipboardEvent<HTMLInputElement>) => {
    const pair = readSeeds(e.clipboardData.getData('text'), full);
    if (pair) { e.preventDefault(); onChange(pair); }
  };
  const words = [value.seed0, value.seed1], wrong = words.some((word) => word && !valid(word));
  return (
    <div className="dk-seeds" data-tour={tour}>
      {(['seed0', 'seed1'] as const).map((key, i) => (
        <label className={'dk-row' + (words[i] && !valid(words[i]) ? ' bad' : '')} key={key}>
          <span className="k">Seed{i}</span>
          <TextIn className="hex" placeholder="16 位十六进制数" value={words[i]} disabled={disabled} data-testid={ids[i]} aria-invalid={!!words[i] && !valid(words[i])}
            title="可将 Seed0 与 Seed1，或 Seed[0-3] 四段一并粘贴于此" onPaste={paste}
            onChange={(e) => onChange({ seed0: value.seed0, seed1: value.seed1, [key]: e.target.value.trim().toUpperCase() })} />
        </label>
      ))}
      {wrong && <p className="dk-note bad" role="alert">Seed 由{full ? ' ' : ' 1 至 '}16 位十六进制数组成。</p>}
    </div>
  );
}

// ───────── 数据表 ─────────
/** 表格下方的翻页：左边是当前行数，右边两头各有首末页。`counted` 表示总数已写在表格上方，此处不再重复。 */
export function Pager({ page, size, total, onPage, unit = '行', counted, busy }: { page: number; size: number; total: number; onPage: (page: number) => void; unit?: string; counted?: boolean; /** 正在取数或保存，暂不翻页。 */ busy?: boolean }) {
  const pages = Math.max(1, Math.ceil(total / size)), from = page * size + 1, to = Math.min(total, from + size - 1);
  const go = (to: number, off: boolean, label: string, icon: ReactNode, edge = false) => <button type="button" className={'btn ghost icon' + (edge ? ' edge' : '')} disabled={off || busy} aria-label={label} title={label} onClick={() => onPage(to)}>{icon}</button>;
  return (
    <div className="sh-pager num">
      {(!counted || pages > 1) && <span className={counted ? 'sh-from' : undefined}>{pages > 1 && <span className="sh-from">第 {fmtInt(from)} 至 {fmtInt(to)} {unit}{!counted && '，'}</span>}{!counted && `共 ${fmtInt(total)} ${unit}`}</span>}
      {pages > 1 && <span className="sh-turn">
        {go(0, page === 0, '首页', <I.first s={15} />, true)}{go(page - 1, page === 0, '上一页', <I.chevron s={15} style={{ transform: 'rotate(180deg)' }} />)}
        <span>{fmtInt(page + 1)} / {fmtInt(pages)}</span>
        {go(page + 1, page + 1 >= pages, '下一页', <I.chevron s={15} />)}{go(pages - 1, page + 1 >= pages, '末页', <I.last s={15} />, true)}
      </span>}
    </div>
  );
}

/** 表上方的查找框，回车开始查找。 */
export function FindBox({ value, onChange, onFind, placeholder, label, disabled, busy }: { value: string; onChange: (value: string) => void; onFind: () => void; placeholder: string; label: string; disabled?: boolean; busy?: boolean }) {
  return (
    <label className="sh-find">
      {busy ? <Spinner s={14} /> : <I.search s={14} />}
      <input value={value} placeholder={placeholder} aria-label={label} maxLength={32} disabled={disabled} spellCheck={false} onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) onFind(); }} />
    </label>
  );
}

/** 以游戏画面为主角的页面：画面按源比例铺满主区，操作提示和缩放按钮写在画面下方，不压在画面上。 */
export function CanvasFrame({ frame, connected, w = 1920, h = 1080, lead, hint, tools, children }: { /** 已经收到画面。 */ frame: boolean; connected: boolean; w?: number; h?: number; /** 画面下方最左边的切换。 */ lead?: ReactNode; hint?: ReactNode; tools?: ReactNode; children: ReactNode }) {
  return (
    <div className="cv-box" style={{ ['--ratio' as string]: w / h }} data-tour="canvas">
      <div className="cv-frame">
        {children}
        {!frame && <div className="stage cv-off"><div className="no-video"><I.video s={26} /><span>{connected ? '正在等待画面…' : '视频源未连接'}</span>{!connected && <button className="btn" onClick={() => setUi({ popover: 'video' })}>连接视频源</button>}</div></div>}
      </div>
      <div className="cv-bar">{lead}<span className="hint num">{hint}</span>{tools}</div>
    </div>
  );
}

/** 主角还没有内容时的引导：一幅小图，一句该做什么。 */
export function Blank({ art, title, children }: { art?: ReactNode; title: ReactNode; children?: ReactNode }) {
  return <div className="dk-blank">{art}<h2>{title}</h2>{children && <p>{children}</p>}</div>;
}
