import type { DelaySample } from '../contract/types';
import { css, isLight, mix, type RGB, type Theme } from './paint';

/** 目标站的台子：一颗躺平的大精灵球，一层差一帧。配置页用页面元素画，运行页在画布上画同一个形状。 */
type G = CanvasRenderingContext2D;
const DEEP: RGB = [10, 8, 50], BLUE: RGB = [43, 58, 140], WHITE: RGB = [255, 255, 255], INK: RGB = [34, 26, 66];

/** 最多看最近多少轮；台子外圈一共几层（差 1、2、3 帧）。 */
export const TAKE = 24, REACH = 3;
/** 各层外沿占最大半径的比例，从中间的钮起。 */
export const RIM = [0.42, 0.62, 0.82, 1.02];

export interface Spot { x: number; y: number; r: number; z: number; d: number; i: number; tilt: number }
export interface Plan { cx: number; rx: number; /** 俯视的压扁程度。 */ tilt: number; /** 各层台面中心的高度，和最下沿。 */ y: number[]; low: number; wall: number[]; band: number; spots: Spot[] }
/** 精灵在正方形画框里的实际占比与底部留白。 */
export interface ArtShape { w: number; h: number; low: number }

/**
 * 计算精灵在正方形画框里的实际占比与底部留白。
 * 像素图标由 PixelSprite 先裁去透明边再按 0.92 倍居中绘制，须按裁后比例计算；
 * 若按原始 68×56 整图算，会把画框放大两倍多，导致低矮窗口下精灵压住标题与条件。
 */
export function artShape(bounds: { y: number; w: number; h: number }, naturalW: number, naturalH: number, pixel = false): ArtShape {
  if (pixel) {
    const n = Math.max(bounds.w, bounds.h, 1);
    const w = (0.92 * bounds.w) / n, h = (0.92 * bounds.h) / n;
    return { w, h, low: (1 - h) / 2 };
  }
  const n = Math.max(naturalW, naturalH, 1);
  return { w: bounds.w / n, h: bounds.h / n, low: 0.5 + (naturalH / 2 - bounds.y - bounds.h) / n };
}

/** 计算台子上精灵画框的尺寸与整体上移量，确保精灵和点击热区在任意窗口比例下都不压到上方标题与条件。 */
export function heroLayout(boxW: number, y0: number, shape: ArtShape) {
  const room = Math.max(0, y0 - 6);
  // 可见高度按 shape.h 计，画框透明顶边最多允许向上探出 10%，避免扁平精灵的热区盖住标题与条件。
  const effH = Math.max(shape.h, 1 - shape.low - 0.1);
  const size = Math.min((boxW * 0.84) / shape.w, room / effH, 440);
  const up = Math.max(0, room - size * effH) * 0.46;
  return { size, up };
}

/** 摆好台子和球。`diffs` 是每一轮的实测减去这次要用的。 */
export function plan(w: number, h: number, diffs: number[]): Plan {
  // 窗口很矮时台子不跟着缩，改成更扁，数字才看得清。
  const rx = Math.min(w * 0.475, Math.max(h * 0.46, Math.min(w * 0.4, 176)), 420), tilt = Math.min(0.36, Math.max(0.2, ((0.56 * h) / rx - 0.31) / 2.04));
  const step = rx * 0.062, wall = [rx * 0.125, step, step, step], ball = rx * 0.053, band = Math.max(8, rx * 0.05), y = [0, 0, 0, h - step - rx * tilt * RIM[REACH]];
  for (let k = REACH - 1; k >= 0; k -= 1) y[k] = y[k + 1] - wall[k];
  const seen = new Map<number, number>(), rough = (n: number, m: number) => ((Math.sin(n * 127.1 + m * 311.7) * 43758.5453) % 1 + 1) % 1 - 0.5;
  const spots = diffs.map((d, i): Spot => {
    const k = Math.abs(d), n = seen.get(d) ?? 0, mid = (k ? (RIM[k] + RIM[k - 1]) / 2 : RIM[0] * 0.8) * rx, deep = mid * tilt;
    seen.set(d, n + 1);
    let a: number, layer: number;
    if (k) {
      // 从横带两端往前、往后轮流排。前面不挡住钮上的数字，后面不躲到上一层背后，排满了往上叠。
      const gap = (ball * 1.98) / mid, near = Math.asin(Math.min(0.9, (band + ball * 1.62) / deep)), far = Math.asin(Math.min(0.9, (band + ball * 0.1) / deep));
      const room = (from: number, to: number) => Math.max(1, Math.floor((to - from) / gap) + 1), nf = room(near, 1.24), nb = room(far, [0, 0.72, 1, 1.1][k]), per = nf + nb;
      const slot = n % per, both = Math.min(nf, nb) * 2, front = slot < both ? slot % 2 === 0 : nf > nb, at = slot < both ? slot >> 1 : slot - both + Math.min(nf, nb);
      layer = Math.floor(n / per);
      a = front ? near + at * gap : -far - at * gap;
      if (d < 0) a = Math.PI - a;
    } else {
      // 正好命中的绕着目标脚边，从正前方往两边排成一圈。
      const count = Math.floor((Math.PI * 2 * mid) / (ball * 2.3)), slot = n % count;
      layer = Math.floor(n / count);
      a = Math.PI / 2 + Math.ceil(slot / 2) * (slot % 2 ? 1 : -1) * ((Math.PI * 2) / count);
    }
    // 是一颗颗落下来的，位置和歪斜都差一点，不排成整齐的一串。
    const z = Math.sin(a), r = ball * (1 + z * 0.12), off = 1 + rough(i, 1) * (k ? 0.05 : 0.12);
    return { x: w / 2 + Math.cos(a) * mid * off, y: y[k] + z * deep * off - r * 0.74 - layer * ball * 1.55, r, z, d, i, tilt: rough(i, 2) * 56 };
  });
  return { cx: w / 2, rx, tilt, y, low: h, wall, band, spots };
}

/** 台子上算数的样本：没有排除、并且能确定到一个值的最近几轮，新的在前。`before` 只要这个时刻（毫秒）之前的。 */
export const sampleValues = (rows: DelaySample[], before = Infinity) =>
  rows.filter((r) => !r.excluded && r.candidates.length === 1 && !(Date.parse(r.observedAt) >= before)).map((r) => r.candidates[0]).slice(0, TAKE);

/** 台子的中心、各层的高度和外沿、台上的球。坐标由使用的一方约定。 */
export interface Stand { x: number; y: number[]; rx: number[]; wall: number[]; band: number; tilt: number; delay: number; balls: Array<{ x: number; y: number; r: number; hit: boolean }> }

/** `text` 是数字的浓度，`hot` 给出某一层亮成金色的程度，`after` 在画完一层之后调用，用来画这层背面的球。 */
export function drawStand(g: G, c: Theme, s: Omit<Stand, 'balls'>, { alpha = 1, text = 1, hot = () => 0, mark, after }: { alpha?: number; text?: number; hot?: (k: number) => number; /** 哪个 delay 的数字写成金色。 */ mark?: number; after?: (k: number) => void } = {}) {
  if (alpha < 0.01) return;
  const pale = isLight(c.bg), full = s.rx[0] / RIM[0];
  g.save();
  g.globalAlpha *= alpha;
  g.textAlign = 'center'; g.textBaseline = 'middle';
  const base = g.globalAlpha;
  for (let k = s.rx.length - 1; k >= 0; k -= 1) {
    const rx = s.rx[k], ry = rx * s.tilt, x = s.x, y = s.y[k], wall = s.wall[k], top = mix(k ? mix(c.off, c.bg, [0, 0, 0.24, 0.46][k]) : c.lit, c.gold, hot(k));
    g.fillStyle = css(pale && k ? mix(top, BLUE, 0.14) : mix(top, DEEP, 0.3));
    g.beginPath(); g.moveTo(x - rx, y); g.lineTo(x - rx, y + wall); g.ellipse(x, y + wall, rx, ry, 0, Math.PI, 0, true); g.lineTo(x + rx, y); g.closePath(); g.fill();
    g.fillStyle = css(top); g.beginPath(); g.ellipse(x, y, rx, ry, 0, 0, 7); g.fill();
    if (k) {
      g.save(); g.clip();
      g.fillStyle = css(pale ? mix(top, BLUE, 0.1) : mix(top, DEEP, 0.38)); g.fillRect(x - rx, y - s.band, rx * 2, s.band * 2);
      g.restore();
    }
    const size = k ? Math.min(17, full * 0.066) : s.wall[0] * 0.72;
    if (text > 0.02 && size > 6) {
      g.globalAlpha = base * text;
      g.font = `500 ${size.toFixed(1)}px MiSans, sans-serif`;
      const say = (v: number, tx: number, ty: number, color: RGB) => { if (v >= 0) { g.fillStyle = css(v === mark && k ? c.gold : color); g.fillText(String(v), tx, ty); } };
      if (!k) say(s.delay, x, y + ry + wall * 0.5, WHITE);
      else for (const d of [-1, 1]) say(s.delay + d * k, x + (d * (s.rx[k] + s.rx[k - 1])) / 2, y + 1, c.text);
      g.globalAlpha = base;
    }
    after?.(k);
  }
  g.restore();
}

const pics = new Map<string, HTMLCanvasElement>();
/** 一颗小精灵球，`turn` 是转过的角度。按颜色存一张图，一帧里可以画很多颗。 */
export function drawBead(g: G, x: number, y: number, r: number, color: RGB, turn = 0, low: RGB = WHITE) {
  if (r < 0.5) return;
  const key = css(color) + css(low);
  let c = pics.get(key);
  if (!c) {
    if (pics.size > 80) pics.clear();
    c = Object.assign(document.createElement('canvas'), { width: 100, height: 100 });
    const p = c.getContext('2d')!;
    p.translate(50, 50);
    p.fillStyle = css(low); p.beginPath(); p.arc(0, 0, 47, 0, 7); p.fill();
    p.fillStyle = css(color); p.beginPath(); p.arc(0, 0, 47, Math.PI, 0); p.fill();
    p.fillStyle = css(INK); p.fillRect(-47, -4, 94, 8);
    p.beginPath(); p.arc(0, 0, 16, 0, 7); p.fill();
    p.fillStyle = '#fff'; p.beginPath(); p.arc(0, 0, 9.4, 0, 7); p.fill();
    pics.set(key, c);
  }
  const z = (r / 47) * 100;
  g.save(); g.translate(x, y); g.rotate(turn); g.drawImage(c, -z / 2, -z / 2, z, z); g.restore();
  if (r > 7) { g.fillStyle = 'rgba(255, 255, 255, 0.36)'; g.beginPath(); g.ellipse(x - r * 0.36, y - r * 0.55, r * 0.24, r * 0.12, -0.55, 0, 7); g.fill(); }
}

/**
 * 一团球翻涌的速度场，单位 px/s。没有源也没有汇，球怎么转都不会越聚越密，到边上顺着走、不出界。
 * `b` 是这团球占的范围，`t` 是秒。
 */
export function churn(x: number, y: number, t: number, b: { x: number; y: number; w: number; h: number }, speed: number): [number, number] {
  const hw = b.w / 2, hh = b.h / 2, cx = b.x + hw, cy = b.y + hh, m = Math.min(hw, hh) * speed, u = (x - cx) / hw, v = (y - cy) / hh, u2 = u * u, v2 = v * v;
  // 流函数是「边上为零的罩子 e」乘「三个慢慢转的波 s」，速度是它的旋度。每帧要算几百颗，直接写出导数。
  const e = 1 - u2 * u2 - v2 * v2, p = 2.3 * u + 1.4 * v + 0.8 * t, q = -1.9 * u + 2.8 * v - 1.05 * t + 2, r = 3.7 * u - 2.3 * v + 1.5 * t + 4;
  const s = 0.9 + 0.95 * Math.sin(p) + 0.85 * Math.sin(q) + 0.6 * Math.sin(r), cp = 0.95 * Math.cos(p), cq = 0.85 * Math.cos(q), cr = 0.6 * Math.cos(r);
  const du = -4 * u2 * u * s + e * (2.3 * cp - 1.9 * cq + 3.7 * cr), dv = -4 * v2 * v * s + e * (1.4 * cp + 2.8 * cq - 2.3 * cr), out = e < 0.03 ? 3 : 0;
  return [(dv / hh) * m + (cx - x) * out, -(du / hw) * m + (cy - y) * out];
}

/** 精灵球印记：上下两半加中间一颗钮，中间的缝露出底色。 */
export function drawMark(g: G, x: number, y: number, r: number, top: RGB, low: RGB, alpha = 1) {
  if (r < 1 || alpha < 0.01) return;
  const gap = r * 0.075, hole = r * 0.36, a = Math.asin(gap / r), b = Math.asin(Math.min(1, gap / hole));
  g.save();
  g.globalAlpha *= alpha;
  g.fillStyle = css(top);
  g.beginPath(); g.arc(x, y, r, Math.PI + a, -a); g.arc(x, y, hole, -b, Math.PI + b, true); g.closePath(); g.fill();
  g.fillStyle = css(low);
  g.beginPath(); g.arc(x, y, r, a, Math.PI - a); g.arc(x, y, hole, Math.PI - b, b, true); g.closePath(); g.fill();
  g.fillStyle = css(top);
  g.beginPath(); g.arc(x, y, r * 0.225, 0, 7); g.fill();
  g.restore();
}
