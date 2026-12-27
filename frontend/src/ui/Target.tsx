import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { api, useStore } from '../store';
import { loadArt } from './common';
import { useDomLayoutEffect } from './handoff';
import { artShape, heroLayout, plan, REACH, RIM, sampleValues, type ArtShape, type Spot, type Stand } from './stage-art';

/** 台子刚离开时摆在哪（窗口坐标），运行页开场从这里接手。超过 400 毫秒就算没有。 */
let left: { at: number; stand: Stand } | undefined;
export const recentStand = () => (left && performance.now() - left.at < 400 ? left.stand : undefined);
/** 上一次让球逐颗落下时的样子。只是点开一项又收起来时，不再从头落一遍。 */
let dropped = '';

/** 一颗小精灵球，正好命中的是金色。 */
const Ball = ({ s, delay, wait }: { s: Spot; delay: number; wait: number }) => {
  const { x, y, r, d } = s;
  return (
    <g className={'tg-ball' + (d ? '' : ' hit')} style={{ ['--i' as string]: wait }}>
      <title>{`实测 delay ${delay + d}${d ? `，${d < 0 ? '早' : '晚'} ${Math.abs(d)} 帧` : '，恰好命中'}`}</title>
      <ellipse className="sh" cx={x} cy={y + r * 0.8} rx={r * 0.95} ry={r * 0.36} />
      <g transform={`rotate(${s.tilt} ${x} ${y})`}>
        <circle className="lo" cx={x} cy={y} r={r} />
        <path className="up" d={`M${x - r} ${y}a${r} ${r} 0 0 1 ${r * 2} 0z`} />
        <path className="ink" d={`M${x - r} ${y}h${r * 2}`} strokeWidth={r * 0.19} />
        <circle className="ink" cx={x} cy={y} r={r * 0.27} strokeWidth={r * 0.15} />
      </g>
      <ellipse className="hi" cx={x - r * 0.4} cy={y - r * 0.55} rx={r * 0.26} ry={r * 0.13} transform={`rotate(-34 ${x - r * 0.4} ${y - r * 0.55})`} />
    </g>
  );
};

/**
 * 立绘里精灵实际占的范围，以图的长边计：左右、上下各占多少，下面留白多少。
 * R.1：按「物种:是否闪光」隔离缓存，防止普通 HOME 立绘与闪光 HOME 或像素回退图串用尺寸。
 */
const shapes = new Map<string, ArtShape>();

/**
 * 配置页左边的台子：一颗躺平的大精灵球。目标站在中间的钮上，那里就是这次要用的 delay，
 * 横带是数轴，左边早、右边晚，差一帧低一层。以前每跑完一轮是一颗小球，落在它实际命中的那一层。
 * 数据来自后端保存的样本，只算没有排除、并且能确定到一个值的轮次。
 */
export function Target({ species, shiny, starter, delay, onOpen, children }: { species: number; /** 是否展示闪光立绘，与内部 Sprite 保持一致，避免普通与闪光变体串用形状缓存（R.1）。 */ shiny?: boolean; starter: boolean; delay: number; /** 打开样本表。 */ onOpen: () => void; /** 目标精灵。 */ children: ReactNode }) {
  const [values, setValues] = useState<number[] | null>(null), estimate = useStore((s) => s.delayEstimate), connected = useStore((s) => s.connected);
  const host = useRef<HTMLDivElement>(null), id = useId(), [box, setBox] = useState({ w: 0, h: 0 }), [, seen] = useState(0);
  const wantShiny = !!shiny;
  const shapeKey = `${species}:${wantShiny ? 1 : 0}`;
  // R.1/R.4：在渲染体读取本次提交实际使用的缓存形状并与下方布局共用；
  // 即使失活回调在 DOM 提交后、被动 useEffect 执行前写入缓存，本帧闭包仍持有提交时的真实视图快照。
  const cachedShape = shapes.get(shapeKey);
  useEffect(() => {
    if (!connected) return;
    let live = true;
    api().request('hunt.delaySamples', { species, starter, offset: 0, limit: 60 })
      .then(({ rows }) => { if (live) setValues(sampleValues(rows)); })
      // 读不到时台子照常显示，只是没有以前的球；样本表里会写明原因。
      .catch(() => { if (live) setValues([]); });
    return () => { live = false; };
  }, [species, starter, estimate, connected]);
  useEffect(() => {
    let live = true;
    void loadArt(species, wantShiny).then((art) => {
      // 加载失败时不写入缓存，保留默认占位以便后续重试或切换后正常更新。
      if (!art) return;
      const next = artShape(art.bounds, art.image.naturalWidth, art.image.naturalHeight, !!art.pixel);
      shapes.set(shapeKey, next);
      if (live && (!cachedShape || cachedShape.w !== next.w || cachedShape.h !== next.h || cachedShape.low !== next.low)) {
        seen((v) => v + 1);
      }
    });
    return () => { live = false; };
  }, [species, wantShiny, shapeKey]);
  useLayoutEffect(() => {
    const el = host.current!, fit = () => setBox({ w: el.clientWidth, h: el.clientHeight }), o = new ResizeObserver(fit);
    fit();
    o.observe(el);
    return () => o.disconnect();
  }, []);
  const all = values ?? [], near = all.map((v) => v - delay).filter((d) => Math.abs(d) <= REACH), far = all.length - near.length, hit = near.filter((d) => !d).length;
  const p = plan(box.w, Math.max(0, box.h - 42), near), shape = cachedShape ?? { w: 0.9, h: 0.92, low: 0.04 };
  // 精灵按实际渲染占比放大，确保精灵与点击热区不压住上方标题与条件；矮或窗口大时整体上移居中。
  const { size, up } = heroLayout(box.w, p.y[0], shape), deep = (k: number) => RIM[k] * p.rx * p.tilt;
  const balls = (on: (s: Spot) => boolean) => p.spots.filter(on).sort((a, b) => a.z - b.z || b.y - a.y).map((s) => <Ball key={s.i} s={s} delay={delay} wait={near.length - 1 - s.i} />);
  const now = useRef<Stand | null>(null), sign = values && `${species}/${starter}/${delay}/${values}`, [again] = useState(() => dropped);
  now.current = { x: p.cx, y: p.y.map((v) => v - up), rx: RIM.map((v) => v * p.rx), wall: p.wall, band: p.band, tilt: p.tilt, delay, balls: p.spots.map((s) => ({ x: s.x, y: s.y - up, r: s.r, hit: !s.d })) };
  useEffect(() => { if (sign) dropped = sign; }, [sign]);
  // 换到运行页时要赶在新页面开画之前记下，所以放在布局阶段的清理里。
  useDomLayoutEffect(() => {
    const el = host.current!.parentElement!;
    return () => {
      const o = el.getBoundingClientRect(), s = now.current;
      if (s) left = { at: performance.now(), stand: { ...s, x: s.x + o.left, y: s.y.map((v) => v + o.top), balls: s.balls.map((q) => ({ ...q, x: q.x + o.left, y: q.y + o.top })) } };
    };
  }, []);
  return (
    <div className={'tg' + (sign === again ? ' again' : '')} ref={host} style={{ transform: `translateY(${-up}px)` }}>
      {box.w > 0 && (
        <>
          <svg className="tg-svg" width={box.w} height={box.h} aria-hidden="true" onClick={onOpen}>
            {[3, 2, 1, 0].map((k) => {
              const rx = RIM[k] * p.rx, ry = deep(k), y = p.y[k], clip = `${id}-${k}`;
              return (
                <g key={k} className={`tg-tier k${k}`} style={{ ['--k' as string]: REACH - k }}>
                  <path className="wall" d={`M${p.cx - rx} ${y}v${p.wall[k]}a${rx} ${ry} 0 0 0 ${rx * 2} 0v${-p.wall[k]}z`} />
                  <ellipse className="top" cx={p.cx} cy={y} rx={rx} ry={ry} />
                  {k > 0 ? (
                    <>
                      <clipPath id={clip}><ellipse cx={p.cx} cy={y} rx={rx} ry={ry} /></clipPath>
                      <rect className="band" x={p.cx - rx} y={y - p.band} width={rx * 2} height={p.band * 2} clipPath={`url(#${clip})`} />
                      {[-1, 1].map((s) => delay + s * k >= 0 && <text key={s} x={p.cx + s * ((RIM[k] + RIM[k - 1]) / 2) * p.rx} y={y + 1} style={{ fontSize: Math.min(17, Math.max(11.5, p.rx * 0.066)) }}>{delay + s * k}</text>)}
                      {values && balls((s) => Math.abs(s.d) === k && s.z < 0)}
                    </>
                  ) : (
                    <>
                      <text className="now" x={p.cx} y={y + ry + p.wall[0] * 0.5} style={{ fontSize: p.wall[0] * 0.72 }}>{delay}</text>
                      <ellipse className="shade" cx={p.cx} cy={y + p.rx * 0.012} rx={Math.min(rx * 0.46, size * shape.w * 0.2)} ry={Math.min(rx * 0.46, size * shape.w * 0.2) * p.tilt * 0.8} />
                      {values && balls((s) => !s.d && s.z < 0)}
                    </>
                  )}
                </g>
              );
            })}
          </svg>
          <div className="tg-hero" style={{ width: size, height: size, left: p.cx - size / 2, top: p.y[0] + p.rx * 0.03 - size * (1 - shape.low) }}>{children}</div>
          <svg className="tg-svg front" width={box.w} height={box.h} aria-hidden="true" onClick={onOpen}>{values && balls((s) => s.z >= 0)}</svg>
          {values && (
            <button className="tg-say" style={{ top: p.low + 6 }} onClick={onOpen} title="查看策略与样本" data-testid="landings">
              {all.length ? <>最近 {all.length} 轮，<b>{hit}</b> 轮恰为 {delay}{far > 0 && <small>另有 {far} 轮偏差更大</small>}</> : '尚无实测 delay，每轮落点将标于此处'}
            </button>
          )}
        </>
      )}
    </div>
  );
}

/** 配置页精灵缩到左上角后身后的印记，和运行页画布上的 `drawMark` 是同一个形状。 */
export const Mark = () => (
  <svg className="em" viewBox="-50 -50 100 100" aria-hidden="true">
    <path className="a" d="M-49.86-3.75A50 50 0 0 1 49.86-3.75H17.6A18 18 0 0 0-17.6-3.75Z" />
    <path className="b" d="M-49.86 3.75A50 50 0 0 0 49.86 3.75H17.6A18 18 0 0 1-17.6 3.75Z" />
    <circle className="a" r="11.25" />
  </svg>
);
