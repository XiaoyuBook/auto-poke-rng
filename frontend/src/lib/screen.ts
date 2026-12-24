/** 窗口现在的状态：正在用、开着但焦点在别处、看不见（最小化、被切走）。 */
export type ScreenState = 'front' | 'back' | 'hidden';

export const screenState = (): ScreenState => (typeof document === 'undefined' ? 'front' : document.hidden ? 'hidden' : document.hasFocus?.() === false ? 'back' : 'front');

/** 窗口状态变化时通知，返回取消监听的函数。 */
export function watchScreen(changed: (state: ScreenState) => void) {
  if (typeof document === 'undefined') return () => {};
  const on = () => changed(screenState());
  document.addEventListener('visibilitychange', on);
  globalThis.addEventListener?.('focus', on);
  globalThis.addEventListener?.('blur', on);
  return () => {
    document.removeEventListener('visibilitychange', on);
    globalThis.removeEventListener?.('focus', on);
    globalThis.removeEventListener?.('blur', on);
  };
}
