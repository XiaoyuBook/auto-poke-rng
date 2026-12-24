import { useSyncExternalStore } from 'react';

/** 底色：own 跟着定点目标走，mine 是玩家自己调的，其余是配好的几种。 */
export const BASES = [
  { id: 'own', name: '跟目标走' }, { id: 'navy', name: '深海蓝' }, { id: 'steel', name: '雾蓝' }, { id: 'cobalt', name: '钴蓝' }, { id: 'pine', name: '松林绿' },
  { id: 'cocoa', name: '可可' }, { id: 'plum', name: '梅紫' }, { id: 'ink', name: '墨黑' }, { id: 'pearl', name: '珍珠白' },
] as const;
export type BaseId = (typeof BASES)[number]['id'] | 'mine';
/** `h` 色相 0–360，`k` 浓淡 0–1.4；只在自己调时生效，切到别的底色后仍记着。 */
export interface BaseChoice { id: BaseId; h: number; k: number }

const KEY = 'ui.base', OWN = 'ui.base.own';
const root = () => document.documentElement;
const load = (key: string) => { try { return JSON.parse(localStorage.getItem(key) ?? 'null'); } catch { return null; } };
const store = (key: string, v: unknown) => { try { localStorage.setItem(key, JSON.stringify(v)); } catch { /* 存不下只影响下次启动 */ } };
const watchers = new Set<() => void>();
let choice: BaseChoice = { id: 'own', h: 262, k: 0.7 };

function apply() {
  root().dataset.base = choice.id;
  root().style.setProperty('--my-h', String(choice.h));
  root().style.setProperty('--my-k', String(choice.k));
}
/** 首帧之前调用，避免启动时先闪一下默认底色。 */
export function initBase() {
  const saved = load(KEY) as Partial<BaseChoice> | null;
  if (saved && (saved.id === 'mine' || BASES.some((b) => b.id === saved.id))) choice = { ...choice, ...saved } as BaseChoice;
  const own = load(OWN) as { h: number; k: number; l: number } | null;
  if (own) setOwnBase(own);
  apply();
}
export function setBase(p: Partial<BaseChoice>) {
  choice = { ...choice, ...p };
  apply();
  store(KEY, choice);
  watchers.forEach((f) => f());
}
/** 定点目标变了。只由定点页调用：其他页面不改底色，切页时整窗颜色不变。 */
export function setOwnBase(v: { h: number; k: number; l: number }) {
  for (const k of ['h', 'k', 'l'] as const) root().style.setProperty(`--own-${k}`, String(v[k]));
  store(OWN, v);
}
export const useBase = () => useSyncExternalStore((on) => { watchers.add(on); return () => { watchers.delete(on); }; }, () => choice);
