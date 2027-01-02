import { useEffect, useRef, useState, type ReactNode } from 'react';
import { screenState, watchScreen } from '../lib/screen';
import { VERSIONS, type VersionId } from '../data/versions';
import { seedGroups, copyText, fmtInt } from '../lib/format';
import { toast } from '../store';
import { setOwnBase } from '../lib/base-color';
import { I } from './icons';
import { homeUrl, spName, spriteUrl, SHINY_LABEL } from '../data/game';
import { alphaBounds, fitPixelArt, type Bounds } from '../lib/pixel-sprite';
import { baseTint, BRAND_TINT, dominantTint, ownBase, plateColor, type Tint } from '../lib/target-tint';

export function Seed({ v, label, parts }: { v?: string; label?: string; /** 另行指定分段，默认每四位一段 */ parts?: string[] }) {
  const g = parts ?? seedGroups(v);
  return (
    <span
      className="seed"
      title={v ? `点按复制 ${label ?? 'Seed'}` : undefined}
      onClick={() => v && copyText(v).then(() => toast(`已复制 ${label ?? 'Seed'}：${v}`, 'good', 2000))}
    >
      {g.map((x, i) => (
        <i key={i}>{x}</i>
      ))}
    </span>
  );
}

export function Num({ v, className }: { v?: number | null; className?: string }) {
  return <span className={'num ' + (className ?? '')}>{fmtInt(v)}</span>;
}

export interface LoadedSprite { image: HTMLImageElement; bounds: Bounds; tint: Tint | null; /** 是否回退到了像素图标（绘制时会先裁掉透明边再居中放大） */ pixel?: boolean }

// 同一张精灵图只解码、扫描一次。失败的结果也缓存，避免列表里反复请求缺失的图。
const spriteCache = new Map<string, Promise<LoadedSprite | null>>();

function loadSprite(url: string) {
  let entry = spriteCache.get(url);
  if (!entry) {
    entry = new Promise((resolve) => {
      const image = new Image();
      image.onload = () => {
        const canvas = document.createElement('canvas');
        canvas.width = image.naturalWidth;
        canvas.height = image.naturalHeight;
        const whole = { x: 0, y: 0, w: image.naturalWidth, h: image.naturalHeight };
        const ctx = canvas.getContext('2d', { willReadFrequently: true });
        // 读不到像素（不支持或跨源受限）时不裁边，整张图照常整数倍放大居中。
        if (!ctx || typeof ctx.getImageData !== 'function') return resolve({ image, bounds: whole, tint: null });
        ctx.drawImage(image, 0, 0);
        let pixels: ImageData;
        try {
          pixels = ctx.getImageData(0, 0, canvas.width, canvas.height);
        } catch (error) {
          console.warn('精灵图标无法读取像素，按整张图显示', url, error);
          return resolve({ image, bounds: whole, tint: null });
        }
        const bounds = alphaBounds(pixels.data, canvas.width, canvas.height);
        resolve(bounds ? { image, bounds, tint: dominantTint(pixels.data) } : null);
      };
      image.onerror = () => resolve(null);
      image.src = url;
    });
    spriteCache.set(url, entry);
  }
  return entry;
}

// 没有放立绘的机器上，每个地址只尝试一次，之后直接画像素图标。
const homeMissing = new Set<string>();

/**
 * 精灵图标：优先用 HOME 立绘，本机没有时退回像素图标。`shiny` 显示闪光配色（像素图标只有普通配色）。
 * `label` 为读屏名称，缺省按珍钻复刻图鉴取名。`bare` 表示没有图标时什么都不画，旁边已经写着名字。
 */
export function Sprite({ id, size, label, shiny, bare }: { id: number; size?: 'sm' | 'lg'; label?: string; shiny?: boolean; bare?: boolean }) {
  const url = homeUrl(id, shiny);
  const [, setFailed] = useState('');
  if (homeMissing.has(url)) return <PixelSprite id={id} size={size} label={label} bare={bare} />;
  const name = label ?? spName(id);
  return <img className={'sprite home ' + (size ?? '')} src={url} alt={shiny ? `${name}（闪光）` : name} draggable={false} decoding="async"
    onError={() => { homeMissing.add(url); setFailed(url); }} />;
}

/** 取画布要用的精灵图：优先 HOME 立绘，本机没有时退回像素图标，两者都没有时为空。 */
export function loadArt(id: number, shiny?: boolean): Promise<LoadedSprite | null> {
  const url = homeUrl(id, shiny);
  return (homeMissing.has(url) ? Promise.resolve(null) : loadSprite(url))
    .then((art) => art ?? loadSprite(spriteUrl(id)).then((p) => p && { ...p, pixel: true }));
}

/** 像素图标：裁掉透明边后按整数倍放大并居中，保持像素清晰。 */
function PixelSprite({ id, size, label, bare }: { id: number; size?: 'sm' | 'lg'; label?: string; bare?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [err, setErr] = useState(false);
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    let alive = true;
    let sprite: LoadedSprite | null = null;
    const draw = () => {
      const rect = el.getBoundingClientRect();
      if (!sprite || !rect.width || !rect.height) return;
      const dpr = window.devicePixelRatio || 1;
      const w = Math.round(rect.width * dpr);
      const h = Math.round(rect.height * dpr);
      if (el.width !== w) el.width = w;
      if (el.height !== h) el.height = h;
      const ctx = el.getContext('2d');
      if (!ctx) return;
      ctx.clearRect(0, 0, w, h);
      ctx.imageSmoothingEnabled = false;
      const { bounds } = sprite;
      const fit = fitPixelArt(bounds, w, h, 0.92);
      ctx.drawImage(sprite.image, bounds.x, bounds.y, bounds.w, bounds.h, fit.dx, fit.dy, fit.dw, fit.dh);
    };
    setErr(false);
    void loadSprite(spriteUrl(id)).then((loaded) => {
      if (!alive) return;
      if (!loaded) return setErr(true);
      sprite = loaded;
      draw();
    });
    const ro = new ResizeObserver(draw);
    ro.observe(el);
    return () => { alive = false; ro.disconnect(); };
  }, [id]);
  if (err && bare) return null;
  if (err) return <span className={'sprite ' + (size ?? '')} style={{ display: 'inline-flex', alignItems: 'center', justifyContent: 'center', color: 'var(--tx-4)' }}><I.target s={16} /></span>;
  return <canvas ref={canvas} className={'sprite ' + (size ?? '')} role="img" aria-label={label ?? spName(id)} />;
}

/**
 * 让页面上的点缀色跟随目标精灵（`shiny` 时取闪光配色），`id` 缺省时回到软件图标的青绿。
 * `own` 表示这是正在追的目标（定点、火叶的配置页和运行页），整窗底色选了「跟随精灵」时只认它。
 */
export function TargetTint({ id, shiny, own }: { id?: number; shiny?: boolean; own?: boolean }) {
  useEffect(() => {
    let alive = true;
    const apply = ({ h, c }: Tint) => {
      const root = document.documentElement.style;
      root.setProperty('--tint-h', h.toFixed(1));
      root.setProperty('--tint-c', c.toFixed(3));
      const base = baseTint({ h, c });
      root.setProperty('--safe-h', base.h.toFixed(1));
      // 个体值计算器一类的页面看哪只精灵，都不带着整个软件变色。
      if (own && id) setOwnBase(ownBase(h));
      root.setProperty('--safe-k', base.c.toFixed(3));
      // 目标卡面积小、可以更亮：黄橙系直接用圆片的绿，其余与底色同相。
      root.setProperty('--card-h', h >= 30 && h < 112 ? '168' : base.h.toFixed(1));
    };
    if (!id) apply(BRAND_TINT);
    else {
      void loadArt(id, shiny).then((art) => { if (alive) apply(art?.tint ?? BRAND_TINT); });
    }
    // 圆片始终按普通配色取色，与运行页画布一致。
    if (id) void loadArt(id).then((art) => { if (alive) document.documentElement.style.setProperty('--plate', plateColor(art?.tint?.h)); });
    return () => { alive = false; };
  }, [id, shiny]);
  return null;
}

export function Shiny({ v }: { v: string }) {
  if (v === 'none') return <span className="dim">—</span>;
  return (
    <span className="gold nowrap" style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
      {v === 'star' ? <I.star s={12} /> : <I.diamond s={11} />}
      {SHINY_LABEL[v].slice(2)}
    </span>
  );
}

export function IvCell({ v }: { v: number }) {
  return <span className={v === 31 ? 'iv31' : v === 0 ? 'iv0' : ''}>{v}</span>;
}

export function Seg<T extends string | number>({ value, options, onChange, label, disabled }: { value: T; options: Array<{ v: T; l: ReactNode; title?: string; tip?: string; attrs?: Record<string, string> }>; onChange: (v: T) => void; label?: string; disabled?: boolean }) {
  return (
    <div className="seg" role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={String(o.v)} role="tab" aria-selected={o.v === value} className={(o.v === value ? 'on' : '') + (o.tip ? ' tipped' : '')} title={o.title} data-tip={o.tip} aria-description={o.tip} disabled={disabled} onClick={() => onChange(o.v)} {...o.attrs}>
          {o.l}
        </button>
      ))}
    </div>
  );
}

/** 游戏版本图标。图标不入库，缺图时改用单字标记。旁边已有版本文字或按钮已带版本说明时只作装饰，不重复朗读。 */
export function VersionMark({ v, size = 16, label }: { v: VersionId; size?: number; label?: boolean }) {
  const { name, short, icon } = VERSIONS[v];
  const [failed, setFailed] = useState('');
  if (failed === icon) {
    return <span className={'ver-mark ver-txt ' + v} style={{ width: size, height: size, fontSize: Math.round(size * 0.62) }} role={label ? 'img' : undefined} aria-label={label ? name : undefined} aria-hidden={label ? undefined : true}>{short}</span>;
  }
  return <img className="ver-mark" src={icon} width={size} height={size} alt={label ? name : ''} draggable={false} onError={() => setFailed(icon)} />;
}

/** 说明图标：简洁模式下悬停或键盘聚焦时浮出说明，详细模式由 CSS 隐藏，改为行内显示。 */
export function HintIcon({ children, label = '说明' }: { children: ReactNode; label?: string }) {
  return (
    <span className="hint-i" tabIndex={0} aria-label={label} role="img">
      <I.info s={13} />
      <span className="hint-tip" role="tooltip">{children}</span>
    </span>
  );
}

/** 分组列表的行标题：标签旁带说明图标，详细模式下说明显示在标签下方。按函数调用，元素直接展开在所在行里。 */
export function rowKey(label: ReactNode, hint?: ReactNode) {
  return (
    <span className="lrow-k">
      <span className="lrow-l">{label}{hint ? <HintIcon>{hint}</HintIcon> : null}</span>
      {hint ? <small className="hint-d">{hint}</small> : null}
    </span>
  );
}

/** 当前打开的弹窗与浮层，后打开的在末尾。它们可以叠放，Esc 只关最上面一层 */
const layers: object[] = [];
function openLayer() {
  const self = {};
  layers.push(self);
  return { top: () => layers.at(-1) === self, close: () => { layers.splice(layers.indexOf(self), 1); } };
}

/** 点击外部关闭的浮层容器 */
export function Popover({ open, onClose, children, style, className, anchorRef }: { open: boolean; onClose: () => void; children: ReactNode; style?: React.CSSProperties; className?: string; anchorRef?: React.RefObject<HTMLElement> }) {
  const ref = useRef<HTMLDivElement>(null);
  const layer = useRef<ReturnType<typeof openLayer>>();
  useEffect(() => {
    // 只在打开时登记一次，重绘不改变叠放顺序。
    if (!open) return;
    const own = layer.current = openLayer();
    return own.close;
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const h = (e: MouseEvent) => {
      const t = e.target as Node;
      if (ref.current?.contains(t)) return;
      if (anchorRef?.current?.contains(t)) return;
      onClose();
    };
    // SPEC-LOCK：网页样例下长按 Esc 关掉只看虚拟手柄浮窗后，键盘自动连发与输入法组合不得穿透收起已打开的浮层；
    // 与 Modal 保持一致，并标记已处理避免下层弹窗重复消费同一次 Esc。
    const k = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.repeat || e.isComposing || e.defaultPrevented || !layer.current?.top()) return;
      e.preventDefault();
      onClose();
    };
    const id = setTimeout(() => document.addEventListener('mousedown', h));
    document.addEventListener('keydown', k);
    return () => {
      clearTimeout(id);
      document.removeEventListener('mousedown', h);
      document.removeEventListener('keydown', k);
    };
  }, [open, onClose, anchorRef]);
  if (!open) return null;
  return (
    <div ref={ref} className={'pop ' + (className ?? '')} style={style}>
      {children}
    </div>
  );
}

export function Modal({ title, onClose, children, footer, width = 560, height, className }: { title: ReactNode; onClose: () => void; children: ReactNode; footer?: ReactNode; width?: number | string; height?: number | string; className?: string }) {
  const latestClose = useRef(onClose);
  latestClose.current = onClose;
  useEffect(() => {
    const layer = openLayer();
    const k = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.repeat || e.isComposing || e.defaultPrevented || !layer.top()) return;
      e.preventDefault();
      latestClose.current();
    };
    document.addEventListener('keydown', k);
    return () => {
      layer.close();
      document.removeEventListener('keydown', k);
    };
  }, []);
  return (
    <div className="modal-mask" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={'modal' + (className ? ` ${className}` : '')} style={{ width, height }} role="dialog" aria-modal="true">
        <div className="modal-h">
          <h2>{title}</h2>
          <span className="sp" />
          <button className="btn ghost icon sm" onClick={onClose} aria-label="关闭">
            <I.x s={15} />
          </button>
        </div>
        <div className="modal-b" style={{ flex: 1 }}>{children}</div>
        {footer && <div className="modal-f">{footer}</div>}
      </div>
    </div>
  );
}

/** 每隔 `ms` 毫秒重绘一次（用于倒计时插值）。窗口看不见时停下，回来立刻补一次。 */
export function useNow(ms = 250, active = true) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!active) return;
    const tick = () => setNow(Date.now());
    let id: ReturnType<typeof setInterval> | undefined = screenState() === 'hidden' ? undefined : setInterval(tick, ms);
    const unwatch = watchScreen((state) => {
      if (state === 'hidden') { clearInterval(id); id = undefined; } else if (id === undefined) { tick(); id = setInterval(tick, ms); }
    });
    return () => { unwatch(); clearInterval(id); };
  }, [ms, active]);
  return now;
}

export function useElementSize<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setSize({ w: e.contentRect.width, h: e.contentRect.height }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, size] as const;
}

export function useMedia(q: string) {
  const [m, setM] = useState(() => window.matchMedia(q).matches);
  useEffect(() => {
    const mq = window.matchMedia(q);
    const h = () => setM(mq.matches);
    mq.addEventListener('change', h);
    return () => mq.removeEventListener('change', h);
  }, [q]);
  return m;
}

export function NumInput({ value, onChange, min, max, step = 1, className, suffix, width, onBlur, onKeyDown, ...rest }: { value: number; onChange: (v: number) => void; min?: number; max?: number; step?: number; className?: string; suffix?: string; width?: number | string } & Omit<React.InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange'>) {
  const [txt, setTxt] = useState(String(value));
  useEffect(() => setTxt(String(value)), [value]);
  const commit = () => {
    let n = Number(txt.replace(/[^\d.-]/g, ''));
    if (!Number.isFinite(n)) n = value;
    if (min !== undefined) n = Math.max(min, n);
    if (max !== undefined) n = Math.min(max, n);
    setTxt(String(n));
    if (n !== value) onChange(n);
  };
  return (
    <span className="row" style={{ gap: 0, position: 'relative', width }}>
      <input
        {...rest}
        className={'inp num ' + (className ?? '')}
        inputMode="decimal"
        value={txt}
        style={{ width: '100%', paddingRight: suffix ? 28 : undefined }}
        onChange={(e) => setTxt(e.target.value.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)))}
        onBlur={(e) => {
          commit();
          onBlur?.(e);
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') commit();
          if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
            e.preventDefault();
            const n = Math.min(max ?? Infinity, Math.max(min ?? -Infinity, value + (e.key === 'ArrowUp' ? step : -step)));
            onChange(Number(n.toFixed(4)));
          }
          onKeyDown?.(e);
        }}
        onWheel={(e) => (e.target as HTMLInputElement).blur()}
      />
      {suffix && <span className="dim" style={{ position: 'absolute', right: 9, fontSize: 13, pointerEvents: 'none' }}>{suffix}</span>}
    </span>
  );
}

/** 悬停浮出、点击固定的浮层状态：移开时稍等再收起，让指针能穿过按钮与浮层之间的间隙。 */
export function useHoverPin() {
  const [hover, setHover] = useState(false);
  const [pinned, setPinned] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const close = () => { clearTimeout(timer.current); setPinned(false); setHover(false); };
  useEffect(() => {
    // 悬停展开或点击固定时，Esc 都能收起浮层。
    if (!hover && !pinned) return;
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') close(); };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, [hover, pinned]);
  return {
    open: hover || pinned,
    pinned,
    show: () => { clearTimeout(timer.current); setHover(true); },
    hide: () => { clearTimeout(timer.current); timer.current = setTimeout(() => setHover(false), 160); },
    close,
    toggle: () => (pinned ? close() : setPinned(true)),
  };
}
