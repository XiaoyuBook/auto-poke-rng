import { memo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { dropAt, shotText, type FrlgShot } from '../lib/frlg-progress';
import { fmtInt } from '../lib/format';
import { motionScale } from '../ui/RunBeads';
import { useDomLayoutEffect } from '../ui/handoff';

/**
 * 运行时的场地。目标站在正中，每跑一轮扔出一颗球：落在右边是帧多了，左边是帧少了，上面是 Seed 早了，下面是 Seed 晚了，
 * 离目标越近就差得越少。方向与脚本自己打印的 BINGO 表一致。
 */

/** 一颗精灵球。 */
export function Ball({ className }: { className?: string }) {
  return (
    <svg className={'fs-ball ' + (className ?? '')} viewBox="0 0 32 32" aria-hidden="true">
      <circle cx="16" cy="16" r="15.5" fill="#fff" />
      <path d="M.5 16a15.5 15.5 0 0 1 31 0z" fill="#ff5b4f" />
      <path d="M5.4 9.6A12.4 12.4 0 0 1 11 4.8" stroke="#fff" strokeOpacity=".55" strokeWidth="2.4" strokeLinecap="round" fill="none" />
      <path d="M.6 14.2h30.8v3.6H.6z" fill="#1c2333" />
      <circle cx="16" cy="16" r="5.6" fill="#1c2333" /><circle cx="16" cy="16" r="3.1" fill="#fff" />
    </svg>
  );
}

/** 扔球的起点：标题旁边写着第几轮的那颗。 */
export const BALL_IN_HAND = 'fs-hand';
/** 从起点飞到落点的时长，单位毫秒。 */
const FLIGHT = 900;
/** 场上最多留最近这么多颗，跑得再久也看得清走势。更早的看日志。 */
const KEEP = 24;

/** 沿抛物线飞过去，落地弹两下。坐标都相对落点，单位 px。 */
function throwBall(el: HTMLElement, from: DOMRect) {
  const to = el.getBoundingClientRect(), scale = typeof el.animate === 'function' ? motionScale() : 0;
  if (scale <= 0 || !to.width) return;
  const dx = from.left + from.width / 2 - to.left - to.width / 2, dy = from.top + from.height / 2 - to.top - to.height / 2;
  const grow = from.width / to.width, lift = Math.max(70, Math.hypot(dx, dy) * 0.28);
  const frames: Keyframe[] = [];
  for (let i = 0; i <= 14; i++) {
    const t = i / 14, back = 1 - t;
    frames.push({ offset: t * 0.7, transform: `translate(${dx * back}px, ${dy * back - lift * 4 * t * back}px) scale(${1 + (grow - 1) * back}) rotate(${-540 * back}deg)` });
  }
  for (const [offset, y] of [[0.79, -16], [0.88, 0], [0.94, -5], [1, 0]]) frames.push({ offset, transform: `translateY(${y}px)`, easing: 'ease-in-out' });
  el.animate(frames, { duration: FLIGHT * scale });
}

/** 扔出去的球。`fresh` 是刚跑完的这一轮，从标题旁边飞过来；重新打开页面时已有的直接放好。 */
function Thrown({ fresh }: { fresh: boolean }) {
  const el = useRef<HTMLSpanElement>(null);
  useDomLayoutEffect(() => {
    const hand = fresh && document.querySelector<HTMLElement>('.' + BALL_IN_HAND)?.getBoundingClientRect();
    if (hand && hand.width && el.current) throwBall(el.current, hand);
  }, []);
  return <span ref={el}><Ball /></span>;
}

/** 没对上的一轮：球落在离目标多远，就是差了多少。 */
const Drop = memo(function Drop({ shot, age, fresh }: { shot: FrlgShot; age: number; fresh: boolean }) {
  const at = dropAt(shot);
  const text = `第 ${fmtInt(shot.round)} 轮：${shotText(shot)}`;
  return (
    <li className="fs-drop" data-age={Math.min(age, 2)} title={text} style={{ '--x': at.x.toFixed(4), '--y': at.y.toFixed(4), zIndex: Math.max(1, 60 - age) } as CSSProperties}>
      <Thrown fresh={fresh} /><span className="sr">{text}</span>
    </li>
  );
});

export function FrlgField({ shots, caught, gold, left, words, children }: {
  /** 没对上的每一轮，旧的在前 */
  shots: FrlgShot[];
  /** 对上了或者抓到了：这一轮的球停在目标脚边 */
  caught: boolean;
  /** 出闪或命中，场地转成金色 */
  gold: boolean;
  /** 当前这段等待还剩几成，1 到 0。不在等时为 null */
  left: number | null;
  /** 场地边上写明四个方向的意思 */
  words: boolean;
  /** 站在正中的目标 */
  children: ReactNode;
}) {
  // 进页面时已经在场上的球不重放。
  const [seen] = useState({ shots: shots.length, caught });
  const from = Math.max(0, shots.length - KEEP);
  return (
    <div className="fs-field" data-gold={gold || undefined}>
      <i /><i /><i />
      <svg className="fs-arc" viewBox="0 0 100 100" aria-hidden="true" data-on={left !== null || undefined}>
        <circle cx="50" cy="50" r="48.6" pathLength="100" style={{ strokeDashoffset: 100 - (left ?? 0) * 100 }} />
      </svg>
      {words && <div className="fs-ways" aria-hidden="true"><span>Seed 早了</span><span>帧多了</span><span>Seed 晚了</span><span>帧少了</span></div>}
      {children}
      <ol className="fs-drops" aria-label="每一轮离目标差多少">
        {shots.slice(from).map((shot, i) => <Drop key={from + i} shot={shot} age={shots.length - 1 - from - i} fresh={from + i >= seen.shots} />)}
      </ol>
      {caught && <div className="fs-caught"><Thrown fresh={!seen.caught} /></div>}
      {gold && <div className="fs-sparks" aria-hidden="true">{Array.from({ length: 7 }, (_, i) => <b key={i} style={{ '--i': i } as CSSProperties} />)}</div>}
    </div>
  );
}
