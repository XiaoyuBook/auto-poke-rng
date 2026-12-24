import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';

const HOST = '.hint-i, .tipped[data-tip]';
const GAP = 8, EDGE = 8, DELAY = 150;
/** 气泡从图标左边一点开始往右写，不去盖住左侧的菜单。 */
const LEAD = 20;

/** 气泡左上角放在哪：优先在图标上方，放不下就到下方，始终整个留在窗口内。单位 px。 */
export function tipPlace(at: Pick<DOMRect, 'left' | 'top' | 'bottom'>, tip: { width: number; height: number }, win: { w: number; h: number }) {
  const above = at.top - GAP - tip.height;
  return {
    left: Math.max(EDGE, Math.min(win.w - EDGE - tip.width, at.left - LEAD)),
    top: above >= EDGE ? above : Math.max(EDGE, Math.min(win.h - EDGE - tip.height, at.bottom + GAP)),
  };
}

/**
 * 全窗口共用的说明气泡。说明图标常放在会滚动的区域里，气泡跟着图标排版就会被滚动区裁掉，
 * 所以统一画在页面最外层：默认在图标上方，放不下就到下方，左右始终留在窗口内。
 */
export function TipLayer() {
  const [tip, setTip] = useState<{ text: string; at: DOMRect } | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let host: Element | null = null, timer = 0;
    const hide = () => { clearTimeout(timer); host = null; setTip(null); };
    const show = (target: EventTarget | null, wait: number) => {
      const next = target instanceof Element ? target.closest(HOST) : null;
      if (next === host) return;
      hide();
      if (!next) return;
      host = next;
      timer = window.setTimeout(() => {
        const text = next.getAttribute('data-tip') ?? next.querySelector('.hint-tip')?.textContent ?? '';
        if (text && next.isConnected) setTip({ text, at: next.getBoundingClientRect() });
      }, wait);
    };
    const over = (e: PointerEvent) => show(e.target, DELAY);
    // 键盘移过来的焦点立即显示；鼠标点出来的焦点已经由悬停处理。
    const focus = (e: FocusEvent) => { if (e.target instanceof Element && e.target.matches(':focus-visible')) show(e.target, 0); };
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') hide(); };
    document.addEventListener('pointerover', over);
    document.documentElement.addEventListener('pointerleave', hide);
    document.addEventListener('focusin', focus);
    document.addEventListener('focusout', hide);
    // 图标自己跟着滚动时先收起，停稳后鼠标还在图标上就重新显示；日志这类别处的滚动不影响。
    const scroll = (e: Event) => {
      const was = host;
      if (!was || !(e.target instanceof Node) || !e.target.contains(was)) return;
      hide();
      if (was.matches(':hover')) show(was, DELAY);
    };
    document.addEventListener('scroll', scroll, true);
    document.addEventListener('keydown', key, true);
    window.addEventListener('resize', hide);
    return () => {
      clearTimeout(timer);
      document.removeEventListener('pointerover', over);
      document.documentElement.removeEventListener('pointerleave', hide);
      document.removeEventListener('focusin', focus);
      document.removeEventListener('focusout', hide);
      document.removeEventListener('scroll', scroll, true);
      document.removeEventListener('keydown', key, true);
      window.removeEventListener('resize', hide);
    };
  }, []);
  useLayoutEffect(() => {
    if (!tip) return setPos(null);
    setPos(tipPlace(tip.at, box.current!.getBoundingClientRect(), { w: innerWidth, h: innerHeight }));
  }, [tip]);
  if (!tip) return null;
  return createPortal(<div ref={box} className="tip-pop" role="tooltip" data-testid="tip" style={pos ?? { left: 0, top: 0, visibility: 'hidden' }}>{tip.text}</div>, document.body);
}
