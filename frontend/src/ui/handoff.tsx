import { useEffect, useLayoutEffect, useRef } from 'react';
import { setUi } from '../store';
import { Sprite } from './common';

// 服务端渲染（测试）没有布局副作用，改用 useEffect 避免告警。
export const useDomLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect;

/** 同名元素上一次卸载时的位置与时刻，供接手的元素从那里展开。 */
const lastBoxes = new Map<string, { rect: DOMRect; at: number }>();

/**
 * 同一样东西换到另一个位置时，从旧位置平滑移过去。只做一次变换，不改布局尺寸。
 * 返回的属性要放在换位的那个元素上。
 */
export function useHandoff<T extends HTMLElement>(name: string) {
  const ref = useRef<T>(null);
  useDomLayoutEffect(() => {
    const el = ref.current;
    if (!el || typeof el.animate !== 'function') return;
    // 接手时旧元素可能还没卸载（同一次提交里先挂新的），优先取它的实际位置。
    const other = [...document.querySelectorAll<HTMLElement>(`[data-handoff="${name}"]`)].find((node) => node !== el);
    const last = lastBoxes.get(name);
    const from = other?.getBoundingClientRect() ?? (last && performance.now() - last.at < 400 ? last.rect : null);
    const to = el.getBoundingClientRect();
    const scale = Number(getComputedStyle(document.documentElement).getPropertyValue('--motion-scale')) || 0;
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (from?.width && to.width && scale > 0 && !reduced) {
      el.animate([
        { transformOrigin: '0 0', transform: `translate(${from.left - to.left}px, ${from.top - to.top}px) scale(${from.width / to.width}, ${from.height / to.height})` },
        { transformOrigin: '0 0', transform: 'none' },
      ], { duration: 420 * scale, easing: 'cubic-bezier(0.2, 0.8, 0.2, 1)' });
    }
    return () => { lastBoxes.set(name, { rect: el.getBoundingClientRect(), at: performance.now() }); };
  }, [name]);
  return { ref, 'data-handoff': name };
}

/** 目标精灵：配置页的目标卡与运行页的页首各放一个，点开始和返回配置时从一处移到另一处。 */
export function TargetTile({ id, shiny, label, className }: { id: number; shiny?: boolean; label?: string; className: string }) {
  return <span className={className} {...useHandoff<HTMLSpanElement>('target')}><Sprite id={id} size="lg" shiny={shiny} label={label} /></span>;
}

/** 运行页挂载期间登记：监看栏在任何窗口宽度下都停在右侧，顶栏不重复显示信标。 */
export function useRunPage() {
  useDomLayoutEffect(() => {
    setUi({ runPage: true });
    return () => setUi({ runPage: false });
  }, []);
}
