/**
 * 目标色：从目标精灵的图标里取出占主导的色相，整个窗口的底色跟着它走。
 * 明度由样式固定，这里只给色相和浓度，因此换任何精灵都不影响文字对比度。
 */

/** `h` 为 OKLCH 色相（0–360 度），`c` 为浓度系数（0–1），样式里乘到各级底色的彩度上。 */
export interface Tint { h: number; c: number }

/** 没有目标时用软件图标（谢米）的青绿。 */
export const BRAND_TINT: Tint = { h: 185, c: 0.75 };

/** 底色专用的色相：黄、橙压暗就是褐色，这一段整体挪到梅紫；其余原样。彩度设下限，灰色精灵也不发灰。 */
export function baseTint({ h, c }: Tint): Tint {
  const k = Math.max(0.62, Math.min(1, c));
  if (h >= 30 && h < 112) return { h: 338 + ((h - 30) / 82) * 10, c: k * 0.92 };
  if (h >= 112 && h < 135) return { h: 145, c: k };
  return { h, c: k };
}

/** 「跟精灵走」的底色：和精灵同一家的深色，并且避开圆片的颜色。金、橙配可可，绿配松林，蓝配深海，红紫配梅。 */
export const ownBase = (h: number) => (h >= 35 && h < 135 ? { h: 42, k: 0.3, l: -0.022 } : h >= 135 && h < 195 ? { h: 172, k: 0.42, l: -0.02 } : h >= 195 && h < 285 ? { h: 256, k: 0.72, l: 0.02 } : { h: 318, k: 0.62, l: 0.035 });

/** 精灵背后圆片的颜色：按立绘主色取对比色，配置页与运行页共用。 */
export const plateColor = (hue?: number) => (hue === undefined ? '#ff5f97' : hue >= 35 && hue < 135 ? '#12a67d' : hue >= 195 && hue < 285 ? '#ff9a4d' : '#ff5f97');

const linear = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);

/** sRGB（0–255）转 OKLCH。 */
export function rgbToOklch(r8: number, g8: number, b8: number): { l: number; c: number; h: number } {
  const r = linear(r8 / 255), g = linear(g8 / 255), b = linear(b8 / 255);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const bb = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  return {
    l: 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    c: Math.hypot(a, bb),
    h: ((Math.atan2(bb, a) * 180) / Math.PI + 360) % 360,
  };
}

const BINS = 24;
/** 彩度低于此值的像素视为灰、黑描边或白，不参与取色。 */
const MIN_CHROMA = 0.035;

/**
 * 从 RGBA 像素取主色。按色相分成 24 格、以彩度加权，取相邻两格合计最重的一段再求加权平均色相。
 * 整只精灵都接近灰阶时返回低浓度的冷灰，不硬凑一个颜色；没有不透明像素时返回 null。
 */
export function dominantTint(data: ArrayLike<number>): Tint | null {
  const weight = new Float64Array(BINS);
  const sin = new Float64Array(BINS);
  const cos = new Float64Array(BINS);
  let opaque = 0;
  for (let i = 0; i + 3 < data.length; i += 4) {
    if (data[i + 3] < 128) continue;
    opaque += 1;
    const { l, c, h } = rgbToOklch(data[i], data[i + 1], data[i + 2]);
    if (c < MIN_CHROMA || l < 0.2) continue;
    const bin = Math.min(BINS - 1, Math.floor((h / 360) * BINS));
    const rad = (h * Math.PI) / 180;
    weight[bin] += c;
    sin[bin] += Math.sin(rad) * c;
    cos[bin] += Math.cos(rad) * c;
  }
  if (!opaque) return null;
  let best = 0;
  let top = -1;
  for (let i = 0; i < BINS; i += 1) {
    const sum = weight[i] + weight[(i + 1) % BINS];
    if (sum > top) { top = sum; best = i; }
  }
  // 平均到每个不透明像素的彩度：小面积点缀色只染一点，通体有色的精灵才染到底。
  const strength = top / opaque;
  if (strength < 0.006) return { h: 260, c: 0.25 };
  const next = (best + 1) % BINS;
  const h = ((Math.atan2(sin[best] + sin[next], cos[best] + cos[next]) * 180) / Math.PI + 360) % 360;
  return { h: deepenYellow(h), c: Math.min(1, 0.45 + strength * 9) };
}

/** 黄色压暗后会发绿发闷（橄榄色）。底色都是暗色，把 70–125 度这一段向橙色收，暗金才像金；两端保持连续。 */
function deepenYellow(h: number): number {
  if (h <= 70 || h >= 125) return h;
  // 70–100 度压到 70 附近，100–125 度再线性接回原色相。
  return h <= 100 ? 70 + (h - 70) * 0.2 : 76 + ((h - 100) / 25) * 49;
}
