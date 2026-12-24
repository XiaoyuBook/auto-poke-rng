/** 运行页舞台画布共用的颜色和缓动。颜色是 0–255 的三个数。 */
export type RGB = [number, number, number];
export const mix = (a: RGB, b: RGB, t: number) => a.map((v, i) => v + (b[i] - v) * t) as RGB;
export const css = (c: RGB, a = 1) => (a >= 1 ? `rgb(${c.map(Math.round).join()})` : `rgba(${c.map(Math.round).join()},${a})`);
export const isLight = (c: RGB) => c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11 > 150;
export const clamp = (v: number, a = 0, b = 1) => Math.max(a, Math.min(b, v));
export const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
export const ease = (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2);
/** 冲过头一点再回来。 */
export const back = (t: number) => 1 + 2.5 * (t - 1) ** 3 + 1.5 * (t - 1) ** 2;
/** 匀速走向目标，`sec` 是从 0 到 1 的秒数。返回新值。 */
export const slide = (v: number, to: number, d: number, sec: number, snap = false) => (snap || Math.abs(to - v) <= d / sec ? to : v + (Math.sign(to - v) * d) / sec);
/** 随底色变化的一组颜色。 */
export interface Theme { bg: RGB; off: RGB; past: RGB; text: RGB; lit: RGB; coral: RGB; mint: RGB; gold: RGB }
