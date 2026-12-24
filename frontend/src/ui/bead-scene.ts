import type { LoadedSprite } from './common';
import type { ScreenState } from '../lib/screen';
import { plateColor } from '../lib/target-tint';
import { BELT, LANE_COLS, LANE_FIT, LANE_ROWS, beltFrom, laneCol, layLane, layoutKey, nextOnBelt, type BeadSeg, type BeadState, type Box, type Lane } from './bead-model';

/**
 * 运行页的数珠舞台：同一批珠子贯穿一轮。滚筒里翻搅 → 排成一次次眨眼 → 变成 32 位 Seed → 铺开搜索 → 逐帧倒数 → 收进前几轮。
 * 只负责画，不持有业务状态；坐标以运行页左上角为原点，单位 CSS 像素，时间单位毫秒。
 */
type RGB = [number, number, number];

/** 舞台向页面询问的位置和通知页面的变化。 */
export interface BeadHooks {
  /** 运行页在窗口里的位置。 */
  stage: () => Box;
  /** 珠子活动的区域。 */
  field: () => Box;
  /** 目标精灵停靠的位置：运行时在标题左边，停机后在报告右边。 */
  dock: () => Box | null;
  /** 底部某一轮的圆珠。 */
  slot: (round: number) => Box | null;
  /** 精灵离开标题旁边时标题左移补位。 */
  away: (on: boolean) => void;
  /** 底色铺成亮黄后文字要换成深色。 */
  ink: (dark: boolean, light?: boolean) => void;
}

interface Bead {
  x: number; y: number; r: number; vx: number; vy: number; vr: number;
  /** 目标位置与半径。 */
  tx: number; ty: number; tr: number;
  color: RGB; toColor: RGB; alpha: number; toAlpha: number;
  /** 出发前还要等的毫秒数。 */
  wait: number;
  label: string; ink: number; toInk: number;
  /** 竖直压扁的比例和眨眼进度（-1 为不在眨）。 */
  squash: number; blink: number;
  /** 不走弹簧的珠子：滚筒里、掉落中、随帧流移动。 */
  free: '' | 'drum' | 'fall' | 'flow';
  /** 正飞向目标并消失。 */
  fly: boolean;
  /** 等待时代表的帧号；搜索时所在的格子和列。 */
  adv: number; cell: number; col: number;
}
interface Caption { text: string | (() => string); x: () => number; y: number; color: RGB; on: boolean; alpha: number }
interface Put { x?: number; y?: number; r?: number; color?: RGB; alpha?: number; label?: string; ink?: number; wait?: number }

/** 珠子总数：搜索铺满 27×14 格，等待时上排 13 颗加下排最多 360 颗。 */
export const BEADS = 380;
const SEA_W = 27, SEA_H = 14, SEA = SEA_W * SEA_H;
const DRUM = 40;
/** 下排轮流使用的珠子：看得见的一屏，加上正飞向目标的几列。 */
const LANE_SLOTS = LANE_FIT + LANE_ROWS * 12;
const FLOW_ROWS = 9, FLOW_COLS = 17, FLOW = FLOW_ROWS * FLOW_COLS;
/** 珠子变成 Seed 后停留、锁定目标后停留、换轮收珠的时长。 */
const SEED_HOLD = 1000, LOCK_HOLD = 1300, NEXT_HOLD = 1550;
/** 焦点不在本窗口时两帧之间至少隔这么久。略小于 1/30 秒，60 Hz 屏幕上正好隔一帧画一次。 */
const SLOW_FRAME = 30;
/** 停机后珠子最多动这么久，之后停画，挂着不占用。 */
const SETTLE = 5200;

const hex = (s: string): RGB => [1, 3, 5].map((i) => parseInt(s.slice(i, i + 2), 16)) as RGB;
const C = {
  bg: hex('#17174a'), off: hex('#34378a'), dim: hex('#26286c'), sky: hex('#4dc8ff'), lilac: hex('#bfa6ff'), gold: hex('#ffd23f'), coral: hex('#ff7b5a'),
  mint: hex('#4fe0ab'), white: [255, 255, 255] as RGB, past: hex('#7f86e8'), ash: hex('#8e3a72'), night: hex('#5a1030'), text: [255, 255, 255] as RGB, coralTx: hex('#ff7b5a'), mintTx: hex('#4fe0ab'), ink: hex('#17174a'), shade: [10, 8, 50] as RGB,
};
/** 随底色变化的几种颜色，原地改写，已经在用的珠子一起跟着变。 */
const THEMED = { bg: '--base', off: '--bead-off', dim: '--bead-dim', past: '--bead-past', text: '--bead-text', coralTx: '--coral-tx', mintTx: '--mint-tx', ink: '--bead-ink' } as const;
const probe = () => {
  const el = document.body.appendChild(document.createElement('i')), g = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true })!;
  el.style.display = 'none';
  const read = (name: string) => { el.style.color = `var(${name})`; g.fillStyle = getComputedStyle(el).color; g.fillRect(0, 0, 1, 1); return [...g.getImageData(0, 0, 1, 1).data].slice(0, 3) as RGB; };
  return { read, done: () => el.remove() };
};
const PARTY = [C.sky, C.lilac, C.mint, C.coral, C.gold];
const CONFETTI = [C.sky, C.coral, C.mint, C.lilac, C.white, C.bg];
/** 出闪底色：一般用亮黄，黄色系的闪光精灵改用蓝紫，免得融进底色。 */
const SUN = { yellow: { bg: '#ffd23f', halo: '#ffe37d' }, violet: { bg: '#5b45ff', halo: '#7f6dff' } };

const clamp = (v: number, a = 0, b = 1) => Math.max(a, Math.min(b, v));
const mix = (a: RGB, b: RGB, t: number) => a.map((v, i) => v + (b[i] - v) * t) as RGB;
const css = (c: RGB) => `rgb(${c.map((v) => Math.round(v)).join()})`;
const ease = (t: number) => (t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2);
const back = (t: number) => 1 + 2.5 * (t - 1) ** 3 + 1.5 * (t - 1) ** 2;
/** 精灵背后圆片的颜色，按立绘主色取对比色，让深色和同色系的精灵都站得出来。 */
const plate = (hue?: number) => hex(plateColor(hue));
/** 0–1 之间看起来随机、但每次相同的数。 */
const noise = (i: number, k: number) => ((i * k) % 100) / 100;

const newBead = (): Bead => ({
  x: 0, y: -40, r: 0, vx: 0, vy: 0, vr: 0, tx: 0, ty: -40, tr: 0, color: [...C.off], toColor: C.off, alpha: 0, toAlpha: 0, wait: 0,
  label: '', ink: 0, toInk: 0, squash: 1, blink: -1, free: '', fly: false, adv: 0, cell: 0, col: 0,
});

export class BeadScene {
  readonly beads: Bead[] = Array.from({ length: BEADS }, newBead);
  /** 目标精灵。`hop` 小于 1 时正在跳。 */
  readonly target = { x: 0, y: 0, r: 0, tx: 0, ty: 0, tr: 0, vx: 0, vy: 0, vr: 0, hop: 1 };
  /** 正在演的一场，可能比后端晚一小会儿。 */
  seg: BeadSeg | '' = '';
  private g: CanvasRenderingContext2D;
  private state?: BeadState;
  /** 换轮前最后一份快照，收珠时仍按上一轮的数字画。 */
  private held?: BeadState;
  private key = '';
  /** 当前这一场是按哪份输入摆的。 */
  private laid = '';
  /** 进入捕获时已有的 Seed。校正不会测出新的 Seed，不能把它当成刚算出来的再演一遍。 */
  private known = '';
  /** 这一场已经演了多久；动效关闭（倍率 0）时直接到位。 */
  private t = 0;
  private scale = 1;
  private round = 0;
  private lockAt = -1;
  private raf = 0;
  private last = 0;
  private still = 0;
  private screen: ScreenState = 'front';
  private W = 0;
  private H = 0;
  private stage: Box = { x: 0, y: 0, w: 0, h: 0 };
  private field: Box = { x: 0, y: 0, w: 0, h: 0 };
  private lane?: Lane;
  private caps: Caption[] = [];
  /** 精灵停在标题旁（或停机报告旁）时逐帧跟着页面元素走，入场动画和改窗口大小都不会错位。 */
  private docked = false;
  private moved = false;
  private homed = false;
  private burst = false;
  /** 已点亮的眨眼数、已飞进目标的颗数。 */
  private lit = 0;
  private eaten = 0;
  /** 下排已经摆出来的帧数，和当前卷到第几列（带小数，追着目标列走）。 */
  private shown = 0;
  private roll = 0;
  private flow = 0;
  private spin = 0;
  private drum = 0;
  private sun = 0;
  private guard = 0;
  private broken = 0;
  private art: LoadedSprite | null = null;
  private shiny: LoadedSprite | null = null;
  /** 刚从配置页过来时先画闪光配色，再渐变成普通配色。1 是全闪光。 */
  private glow = 0;

  constructor(private canvas: HTMLCanvasElement, private hooks: BeadHooks) {
    this.g = canvas.getContext('2d')!;
  }

  /** 从页面读取当前底色。`now` 时已在场的珠子直接换色，不渐变。 */
  theme(now = false) {
    const p = probe();
    for (const [key, name] of Object.entries(THEMED)) C[key as keyof typeof THEMED].splice(0, 3, ...p.read(name));
    p.done();
    if (now) for (const b of this.beads) b.color = [...b.toColor];
    this.wake();
  }
  /** 刚从配置页切过来：精灵从那里出发，闪光配色在途中渐变成普通配色。 */
  arrive(from: Box, shiny: boolean) {
    this.from = from;
    if (shiny) this.glow = 1.35;
  }
  /** 精灵现在画在哪，供配置页的精灵从这里接手。 */
  targetBox(): Box | null {
    const { x, y, r } = this.target, w = r * 2.35;
    return this.seg && r > 8 ? { x: x - w / 2, y: y - w / 2, w, h: w } : null;
  }
  private from?: Box;

  setArt(art: LoadedSprite | null, shiny: LoadedSprite | null) {
    this.art = art;
    this.shiny = shiny ?? art;
    this.wake();
  }

  /** 窗口或版面大小变化：按新尺寸重摆当前这一场，已经演过的不重演。 */
  resize(width: number, height: number, dpr: number) {
    const w = Math.round(width * dpr), h = Math.round(height * dpr);
    if (this.canvas.width !== w) this.canvas.width = w;
    if (this.canvas.height !== h) this.canvas.height = h;
    this.W = width;
    this.H = height;
    const old = this.field;
    this.measure();
    if (this.seg && (old.w !== this.field.w || old.h !== this.field.h)) this.enter(this.seg, this.seg, true);
    this.wake();
  }

  /** `scale` 是动效时长倍率，0 表示关闭动效。 */
  update(state: BeadState, scale: number) {
    // 页面每 0.1 秒重绘一次，数据没变时不能把已经停下的画布叫醒。
    const key = JSON.stringify(state) + scale;
    if (key === this.key) return;
    this.key = key;
    this.state = state;
    this.scale = scale;
    if (!this.seg) {
      this.measure();
      this.round = state.round;
      this.go(state.seg);
    }
    this.wake();
  }

  destroy() {
    cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  /**
   * 窗口状态变化时调整画的快慢。玩家多半挂着去做别的事：看不见时停画，开着但焦点在别处时每秒约 30 帧。
   * 重新看得见时直接摆成后端现在的样子，不补演错过的过场。
   */
  pace(screen: ScreenState) {
    const back = this.screen === 'hidden' && screen !== 'hidden', s = this.state;
    this.screen = screen;
    if (screen === 'hidden') return this.destroy();
    if (back && s && this.seg && (this.seg !== s.seg || this.round !== s.round)) {
      this.round = s.round;
      this.seg = '';
      this.go(s.seg);
    }
    this.wake();
  }

  private wake() {
    this.still = 0;
    if (this.raf || this.screen === 'hidden') return;
    this.last = performance.now();
    this.raf = requestAnimationFrame(this.tick);
  }
  private tick = (now: number) => {
    this.raf = 0;
    if (!this.state || !this.W) return;
    if (this.screen === 'back' && now - this.last < SLOW_FRAME) {
      this.raf = requestAnimationFrame(this.tick);
      return;
    }
    // 动画帧的时间戳可能早于刚记下的时刻，窗口从后台回来时又会差很久，两头都要限住。
    // 上限要留够：电脑忙、每秒只画几帧时，过场仍按真实时间走完，不会越拖越落后。
    const busy = this.step(clamp(now - this.last, 0, 500));
    this.last = now;
    this.draw();
    this.still = busy ? 0 : this.still + 1;
    // 画面不再变化就停画，等下一份数据再叫醒：玩家平时挂在后台，不该一直占用显卡。
    if (this.still < 3) this.raf = requestAnimationFrame(this.tick);
  };

  /** 推进 `ms` 毫秒，返回画面是否还在变化。 */
  step(ms: number): boolean {
    const dt = ms / (this.scale || 1);
    this.t += dt;
    this.follow();
    this.events();
    return this.move(Math.min(0.05, dt / 1000));
  }

  private measure() {
    this.stage = this.hooks.stage();
    this.field = this.hooks.field();
  }
  private get small() { return this.field.h < 190; }
  private dockAt() {
    const box = this.hooks.dock();
    return box ? { x: box.x + box.w / 2, y: box.y + box.h / 2, r: box.h / 2.35 } : { x: 64, y: 66, r: 40 };
  }

  // ───────── 换场 ─────────
  private go(seg: BeadSeg) {
    const prev = this.seg;
    this.seg = seg;
    this.t = 0;
    this.lockAt = -1;
    this.docked = false;
    this.measure();
    this.enter(seg, prev);
    // 中途打开页面时直接在原位长出来，不从角落飞进来。
    if (prev) return;
    const T = this.target, b = this.field;
    this.place(T.tx, T.ty, T.tr);
    // 精灵不在标题旁时，从配置页的位置飞过来；在标题旁时跟着页面元素的入场动画走。
    if (this.from && this.scale && (!this.docked || seg.startsWith('stop'))) Object.assign(T, { x: this.from.x + this.from.w / 2, y: this.from.y + this.from.h / 2, r: this.from.h / 2.35 });
    this.beads.forEach((p, i) => {
      if (!p.free) Object.assign(p, { x: p.tx, y: p.ty, r: 0 });
      else if (p.free === 'flow') Object.assign(p, { x: b.x + noise(i, 37) * this.room(), y: b.y + noise(i, 61) * b.h });
    });
  }

  /** 跟随后端的阶段。只在三处多停一下，让上一场的结果看得见；停机一律立刻切换。 */
  private follow() {
    const s = this.state!, seg = this.seg;
    if (s.seg.startsWith('stop')) {
      if (seg !== s.seg) this.go(s.seg);
      return;
    }
    if (seg === 'next') {
      if (this.t > NEXT_HOLD) this.go(s.seg);
      return;
    }
    if (s.round !== this.round) {
      const played = this.round > 0 && seg !== 'seed' && !seg.startsWith('stop');
      this.round = s.round;
      if (played && this.scale) return this.go('next');
    }
    if (this.scale) {
      if (s.seg === 'search' && seg === 'capture' && s.seed && s.seed !== this.known) return this.go('seedout');
      if (seg === 'seedout') {
        if (this.t > SEED_HOLD) this.go('search');
        return;
      }
      // 搜索往往不到一秒，至少扫一遍，再停下来让玩家看清选中了哪一颗。
      if (seg === 'search' && (s.seg === 'search' || s.locked)) {
        // 选中之后又重新搜索：放回整片帧海，等新结果。
        if (this.lockAt >= 0 && !s.locked) return this.go('search');
        if (this.lockAt < 0 && s.locked && this.t > 800) {
          this.lockAt = this.t;
          this.pick();
        }
        if (this.lockAt < 0 ? s.locked : this.t < this.lockAt + LOCK_HOLD) return;
      }
    }
    if (seg !== s.seg && !(seg === 'search' && s.seg === 'search')) this.go(s.seg);
    else {
      if (layoutKey(seg, s) !== this.laid) this.enter(seg, seg, true);
      this.held = s;
    }
  }

  private put(i: number, o: Put) {
    const p = this.beads[i];
    if (!p) return;
    p.free = '';
    p.fly = false;
    if (o.x !== undefined) p.tx = o.x;
    if (o.y !== undefined) p.ty = o.y;
    if (o.r !== undefined) p.tr = o.r;
    if (o.color) p.toColor = o.color;
    if (o.alpha !== undefined) p.toAlpha = o.alpha;
    if (o.label !== undefined) p.label = o.label;
    p.toInk = o.ink ?? 0;
    p.wait = this.scale ? o.wait ?? 0 : 0;
  }
  private hide(from: number, to: number, at?: { x: number; y: number }) {
    for (let i = from; i < to; i += 1) this.put(i, { ...at, r: 0, alpha: 0 });
  }
  private aim(x: number, y: number, r: number) { Object.assign(this.target, { tx: x, ty: y, tr: r }); }
  private place(x: number, y: number, r: number) { Object.assign(this.target, { x, y, r, tx: x, ty: y, tr: r, vx: 0, vy: 0, vr: 0 }); }
  private caption(list: Array<Pick<Caption, 'text' | 'x' | 'y' | 'color'>>) {
    for (const c of this.caps) c.on = false;
    this.caps.push(...list.map((c) => ({ ...c, on: true, alpha: 0 })));
  }

  /** 精灵停靠到页面给的位置。 */
  private dock(first: boolean) {
    this.docked = true;
    const at = this.dockAt();
    if (first) this.place(at.x, at.y, at.r);
    else this.aim(at.x, at.y, at.r);
  }
  /** 精灵移到珠子右边。 */
  private beside() {
    const b = this.field, r = Math.min(b.w * 0.17, b.h * 0.34);
    this.docked = false;
    this.aim(b.x + b.w - r * 1.18, b.y + b.h / 2, r);
  }
  /** 珠子能用的宽度：精灵站在右边时让出它的位置。 */
  private room() { return this.docked ? this.field.w : this.target.tx - this.target.tr * 1.2 - this.field.x; }

  /** 摆好一场的珠子。`again` 表示同一场因为版面变化重摆。 */
  private enter(seg: BeadSeg, prev: BeadSeg | '', again = false) {
    const s = this.state!, stopping = seg.startsWith('stop');
    this.laid = layoutKey(seg, s);
    this.caption([]);
    if (!stopping) {
      this.burst = false;
      this.hooks.ink(false);
    }
    const first = !prev;
    if (seg === 'seed') this.enterDrum(first, again);
    else if (seg === 'capture') this.enterBlinks(first);
    else if (seg === 'seedout') this.enterSeed();
    else if (seg === 'search') this.enterSea(first, again);
    else if (seg === 'advance') this.enterFlow(first, again);
    else if (seg === 'wait' || seg === 'shiny') this.enterLanes(seg, prev, again);
    else if (seg === 'ocr') this.enterJudge(again);
    else if (seg === 'reverse') this.enterRuler(s);
    else if (seg === 'next') this.enterNext(prev);
    else {
      this.dock(first);
      if (seg === 'stopShiny') this.enterShiny(prev, again);
      else if (seg === 'stopError') this.enterBroken(again);
      else this.hide(0, BEADS, { x: this.target.tx, y: this.target.ty });
    }
    this.hooks.away(!this.docked);
  }

  private get drumR() { return Math.max(10, Math.min(this.field.h * 0.5 - 8, this.field.w * 0.3)); }
  private get center() { return { x: this.field.x + this.field.w / 2, y: this.field.y + this.field.h / 2 }; }

  /** 测种脚本：没有可数的进度，珠子在滚筒里翻搅。 */
  private enterDrum(first: boolean, again: boolean) {
    this.dock(first);
    this.hide(DRUM, BEADS);
    if (again && this.scale) return;
    const R = this.drumR, c = this.center;
    for (let i = 0; i < DRUM; i += 1) {
      const color = PARTY[i % PARTY.length];
      if (!this.scale) {
        const q = Math.sqrt((i + 0.5) / DRUM) * R * 0.84, a = i * 2.39996;
        this.put(i, { x: c.x + Math.cos(a) * q, y: c.y + Math.sin(a) * q, r: R * 0.108, alpha: 1, color });
        continue;
      }
      Object.assign(this.beads[i], newBead(), {
        free: 'drum', x: c.x + Math.sin(i * 2.7) * R * 0.3, y: c.y - R * (0.72 - 0.08 * Math.sin(i * 1.9)), vx: Math.sin(i * 4.1) * 120, vy: 60,
        r: R * 0.03, tr: R * 0.108, toAlpha: 1, color: [...color], toColor: color, wait: 120 + i * 17,
      });
    }
  }

  /** 捕获与校正：一颗珠子一次眨眼。 */
  private enterBlinks(first: boolean) {
    const s = this.state!, n = clamp(s.total, 1, BEADS);
    if (s.locked) this.beside();
    else this.dock(first);
    const b = this.field, w = this.room();
    const cols = Math.min(n, Math.max(Math.min(10, n), Math.ceil(Math.sqrt((n * w) / b.h) / 5) * 5)), rows = Math.ceil(n / cols);
    const p = Math.min(w / cols, b.h / rows, b.w / 10), x0 = b.x + (w - p * (cols - 1)) / 2, y0 = b.y + (b.h - p * (rows - 1)) / 2;
    this.lit = Math.min(n, s.done);
    this.known = s.seed;
    for (let i = 0; i < n; i += 1) {
      this.put(i, { x: x0 + (i % cols) * p, y: y0 + Math.floor(i / cols) * p, r: p * 0.44, color: i < this.lit ? C.sky : C.off, alpha: 1, wait: i * 9 });
    }
    this.hide(n, BEADS);
  }

  /** 眨眼数满：前 32 颗变成 Seed 的 32 位，多出来的并进去。 */
  private enterSeed() {
    const s = this.state!, b = this.field, p = b.w / 16, cy = this.center.y;
    for (let i = 0; i < 32; i += 1) {
      this.put(i, { x: b.x + p * ((i % 16) + 0.5), y: cy + (i < 16 ? -0.78 : 0.78) * p, r: p * 0.46, color: C.lilac, alpha: 1, label: s.seed[i] ?? '', ink: 1, wait: 60 + (i % 16) * 26 + (i > 15 ? 120 : 0) });
    }
    for (let i = 32; i < BEADS; i += 1) {
      const q = this.beads[24 + (i % 8)];
      this.put(i, { x: q.tx, y: q.ty, r: 0, alpha: 0, wait: i < DRUM ? 40 : 0 });
    }
    if (s.locked) this.beside();
    else this.dock(false);
  }

  /** 搜索：每颗 Seed 珠子炸成一把，铺成帧海。 */
  private enterSea(first: boolean, again: boolean) {
    const p = this.seaPitch, c = this.center;
    this.dock(first);
    for (let i = 0; i < SEA; i += 1) {
      const q = this.beads[i], from = this.beads[i % 32];
      if (i >= 32 && !again) Object.assign(q, { x: from.x, y: from.y, vx: 0, vy: 0, r: from.r * 0.4, color: [...from.color], alpha: 0.9 });
      q.cell = (i * 97) % SEA;
      q.col = q.cell % SEA_W;
      this.put(i, { x: c.x + (q.col - (SEA_W - 1) / 2) * p, y: c.y + (Math.floor(q.cell / SEA_W) - (SEA_H - 1) / 2) * p, r: p * 0.27, color: C.off, alpha: 1, wait: (i % 32) * 5 });
    }
    this.hide(SEA, BEADS);
    if (again && this.lockAt >= 0) this.pick();
  }
  private get seaPitch() { return Math.min(this.field.w / SEA_W, this.field.h / SEA_H); }

  /** 锁定目标：符合条件的亮成金色，选中的那一颗长成精灵。金色颗数只示意有几个，不代表所在帧。 */
  private pick() {
    const s = this.state!, b = this.field, p = this.seaPitch, n = clamp(s.found, 1, 60);
    const hit = Array.from({ length: n }, (_, i) => (40 + i * 149) % SEA), me = hit[Math.min(n - 1, 4)], gold = new Set(hit);
    for (const q of this.beads.slice(0, SEA)) {
      const on = gold.has(q.cell);
      q.toColor = on ? C.gold : C.dim;
      q.tr = p * (on ? 0.42 : 0.12);
      q.toAlpha = on ? 1 : 0.5;
      if (q.cell !== me) continue;
      const r = Math.min(b.h * 0.2, b.w * 0.12);
      this.docked = false;
      this.aim(clamp(q.tx, b.x + r * 1.2, b.x + b.w - r * 1.2), clamp(q.ty, b.y + r * 1.2, b.y + b.h - r * 1.2), r);
    }
    this.hooks.away(true);
  }

  /** 过帧、过场和对话推进：后端不报当前帧，只表示正在往前走。 */
  private enterFlow(first: boolean, again: boolean) {
    const s = this.state!, b = this.field;
    if (s.locked || s.target) {
      const L = (this.lane = layLane(b, s.target - s.trigger, this.small));
      this.aim(L.tx, L.ty, L.tr);
      if (s.target) this.caption([this.goal(L)]);
    } else this.dock(first);
    for (const p of this.beads.slice(0, FLOW)) Object.assign(p, { free: 'flow', fly: false, toAlpha: 1, toInk: 0, wait: 0, tr: Math.min(b.w / 42, b.h / 22), toColor: C.sky });
    this.hide(FLOW, BEADS);
    if (!again) this.flow = 0;
  }

  private goal(L: Lane) { return { text: `目标 ${this.state!.target}`, x: () => L.tx, y: L.ty + L.tr * 1.18 + (this.small ? 9 : 16), color: C.text }; }

  /** 等待与撞闪：上排是到启动还差的帧，下排是启动后要走的帧。 */
  private enterLanes(seg: BeadSeg, prev: BeadSeg | '', again: boolean) {
    const wave = prev !== 'wait' && !again;
    const s = this.state!, b = this.field, L = (this.lane = layLane(b, s.target - s.trigger, this.small));
    this.aim(L.tx, L.ty, L.tr);
    // 中途打开或版面变化时，已经走过的帧直接空着，不重飞一遍。
    this.eaten = seg === 'shiny' && prev !== 'wait' ? this.walked(s, L) : 0;
    this.shown = this.eaten;
    this.roll = laneCol(this.eaten, L.cols);
    if (seg === 'wait') {
      const from = beltFrom(s.cur, s.trigger);
      for (let i = 0; i < BELT; i += 1) {
        this.beads[i].adv = from + i;
        this.put(i, { x: b.x + L.p13 * (i + 0.5), y: L.top, r: L.r13, alpha: 1, ink: 1, wait: wave ? i * 26 : 0 });
      }
      this.belt();
    } else this.hide(0, BELT);
    this.hide(BELT, BEADS, this.eaten ? { x: L.tx, y: L.ty } : undefined);
    this.feed(wave);
    const y = L.y0 + L.p * LANE_ROWS + (this.small ? 10 : 16), long = L.n > LANE_FIT, list: Parameters<BeadScene['caption']>[0] = [this.goal(L)];
    if (long) {
      // 画不下全部时，总数和剩余写成字，从左往右依次是闪帧、delay。
      const left = (from: number, count: number) => (this.eaten <= from ? '' : `，还剩 ${Math.max(0, from + count - this.eaten)}`);
      const size = this.small ? 13 : 15, wide = (n: number, k: number) => (k + String(n).length * 1.2) * size * 0.56, wf = s.flash > 0 ? wide(s.flash, 6) + (s.flash > LANE_FIT ? wide(s.flash, 6) : 0) : 0;
      if (s.flash > 0) list.push({ text: () => `闪帧 ${s.flash}${s.flash > LANE_FIT || this.eaten <= s.flash ? left(0, s.flash) : ''}`, x: () => b.x + wf / 2, y, color: C.coralTx });
      if (s.delay > 0) list.push({ text: () => `delay ${s.delay}${left(s.flash, s.delay)}`, x: () => b.x + wf + wide(s.delay, 9) * 0.9, y, color: C.mintTx });
    } else {
      const flash = Math.max(1, s.flash / LANE_ROWS), rest = Math.max(1, s.delay / LANE_ROWS);
      if (s.delay > 0) list.push({ text: `delay ${s.delay}`, x: () => b.x + L.p * Math.max(flash + rest / 2, s.flash > 0 ? 6 : 2), y, color: C.mintTx });
      if (s.flash > 0) list.push({ text: `闪帧 ${s.flash}`, x: () => b.x + Math.max(28, (L.p * flash) / 2), y, color: C.coralTx });
    }
    this.caption(list);
  }

  /** 把露出来的几列摆上珠子。右边还有没画出的帧时，最后两列逐渐变淡。 */
  private feed(wave = false) {
    const s = this.state!, L = this.lane!, b = this.field, first = this.shown, end = Math.min(L.n, (Math.ceil(this.roll) + LANE_COLS) * LANE_ROWS), enter = !wave && this.roll > 0 && !!this.scale;
    this.shown = Math.max(this.shown, this.eaten);
    for (; this.shown < end; this.shown += 1) {
      const i = this.shown, n = BELT + (i % LANE_SLOTS), c = Math.floor(i / LANE_ROWS) - this.roll, x = b.x + L.p * (c + 0.5), y = L.y0 + L.p * ((i % LANE_ROWS) + 0.5), color = i < s.flash ? C.coral : C.mint;
      if (enter && first > 0) Object.assign(this.beads[n], newBead(), { x, y, r: L.p * 0.41, color: [...color] });
      this.put(n, { x, y, r: L.p * 0.41, color, alpha: 1, wait: wave ? c * 20 + (i % LANE_ROWS) * 6 : 0 });
    }
    const more = this.shown < L.n || Math.ceil(this.roll) + LANE_COLS < L.cols;
    for (let i = Math.max(this.eaten, this.shown - LANE_ROWS * 4); i < this.shown; i += 1) {
      const p = this.beads[BELT + (i % LANE_SLOTS)], c = Math.floor(i / LANE_ROWS) - this.roll;
      if (!p.fly) p.toAlpha = more ? clamp((LANE_COLS - c) / 2.4, 0.15) : 1;
    }
  }

  /** 传送带往前走：珠子跟着整排平移，露出的空位补上新的。返回还在不在动。 */
  private rolling(d: number) {
    const L = this.lane!, to = laneCol(this.eaten, L.cols), gap = to - this.roll;
    if (gap < 0.002) return false;
    const step = this.scale && gap < LANE_COLS ? (gap < 0.02 ? gap : gap * (1 - Math.exp(-d * 11))) : gap;
    this.roll += step;
    for (let i = Math.max(0, this.eaten - LANE_ROWS * 4); i < this.shown; i += 1) {
      const p = this.beads[BELT + (i % LANE_SLOTS)];
      if (p.fly) continue;
      p.x -= step * L.p;
      p.tx -= step * L.p;
    }
    this.feed();
    return true;
  }

  /** 触发后已经走过的帧数。 */
  private walked(s: BeadState, L: Lane) { return clamp(Math.floor(s.cur - s.trigger), 0, L.n); }

  /** 判闪：后端判完才报间隔，珠子只来回亮，不逐秒点亮装作在读秒。 */
  private enterJudge(again: boolean) {
    const b = this.field, n = clamp(Math.ceil(this.state!.need), 1, 10);
    this.beside();
    if (!again) this.target.vr += 260;
    const p = Math.min(this.room() / n, b.h * 0.44);
    for (let i = 0; i < n; i += 1) {
      if (!again) Object.assign(this.beads[i], { x: this.target.x, y: this.target.y, r: 4, alpha: 1, color: [...C.white] });
      this.put(i, { x: b.x + p * (i + 0.5), y: this.center.y, r: p * 0.42, color: C.off, alpha: 1, wait: (n - 1 - i) * 45 });
    }
    this.hide(n, BEADS, { x: this.target.x, y: this.target.y });
    this.lit = n;
  }

  private get rail() {
    const b = this.field, p = b.w / 7, r = Math.min(p * 0.4, b.h * 0.13), gap = this.small ? 11 : 20;
    return { p, r, y: b.y + b.h - r - gap * 1.7, cap: b.y + b.h - gap * 0.7 };
  }
  /** 反查：七颗珠子是目标前后各三帧，精灵站在预计的那一帧上。 */
  private enterRuler(s: BeadState) {
    const b = this.field, k = this.rail;
    for (let i = 0; i < 7; i += 1) {
      const q = this.beads[i];
      if (q.alpha < 0.05) Object.assign(q, { x: this.beads[3].x, y: this.beads[3].y });
      this.put(i, { x: b.x + k.p * (i + 0.5), y: k.y, r: k.r, color: i === 3 ? C.sky : C.off, alpha: 1, label: s.target ? String(s.target - 3 + i) : '', ink: 1, wait: i * 30 });
    }
    this.hide(7, BEADS);
    const r = Math.min(b.h * 0.26, b.w * 0.14);
    this.aim(b.x + k.p * 3.5, k.y - k.r - r * 1.1, r);
    this.caption([{ text: '预计', x: () => b.x + k.p * 3.5, y: k.cap, color: C.sky }]);
    this.moved = false;
    this.land(s);
  }
  /** 查出实测 delay：精灵跳到实际命中的那一帧。偏出标尺时把最边上那颗改成真实帧号。 */
  private land(s: BeadState) {
    if (this.moved || s.diff === undefined) return;
    this.moved = true;
    const b = this.field, k = this.rail, at = clamp(s.diff, -3, 3), bead = this.beads[3 + at], x = b.x + k.p * (3.5 + at);
    this.target.tx = x;
    this.target.hop = 0;
    bead.toColor = C.gold;
    bead.vr += 120;
    if (s.target) bead.label = String(s.target + s.diff);
    this.caption(at ? [{ text: '预计', x: () => b.x + k.p * 3.5, y: k.cap, color: C.sky }, { text: '实际', x: () => x, y: k.cap, color: C.gold }] : [{ text: '和预计一致', x: () => x, y: k.cap, color: C.gold }]);
  }

  /** 换轮：反查过的先跳到实际位置，其余直接把场上的珠子收成底部的一颗。 */
  private enterNext(prev: BeadSeg | '') {
    this.homed = false;
    if (prev !== 'reverse' && prev !== 'next') {
      this.moved = false;
      return;
    }
    const last = this.state!.rounds.at(-1);
    if (this.held) this.land({ ...this.held, diff: this.held.diff ?? last?.diff });
  }

  private enterShiny(prev: BeadSeg | '', again: boolean) {
    if (!this.scale) {
      this.hide(0, BEADS);
      this.burst = true;
    } else if (!again && prev === 'ocr') for (let i = 0; i < this.lit; i += 1) this.beads[i].toColor = C.gold;
  }
  /** 出错：场上的珠子变暗，断线一样掉到底。 */
  private enterBroken(again: boolean) {
    if (again && this.scale) return;
    if (!this.scale) return this.hide(0, BEADS);
    const b = this.field, n = this.stage.h < 520 ? 70 : 149, size = this.stage.w > 720 ? 13 : this.stage.h < 520 ? 6.5 : 9.5;
    this.hide(n, BEADS);
    for (let i = 0; i < n; i += 1) {
      const p = this.beads[i];
      if (p.alpha < 0.3) Object.assign(p, { x: b.x + noise(i, 37) * b.w, y: b.y + noise(i, 61) * b.h });
      Object.assign(p, { free: 'fall', fly: false, vx: Math.sin(i * 12.9) * 60, vy: -40 - Math.abs(Math.sin(i * 7.7)) * 120, toColor: i % 3 ? C.ash : C.coral, toInk: 0, toAlpha: 1, wait: 0, tr: size * (1 + 0.5 * Math.abs(Math.sin(i * 3.3))) });
    }
  }
  /** 出闪：珠子从精灵身后炸开，落满底部。 */
  private explode() {
    const T = this.target, n = this.stage.h < 520 ? 60 : 88, size = this.stage.w > 720 ? 13 : this.stage.h < 520 ? 7 : 10.5;
    this.burst = true;
    this.hide(n, BEADS);
    T.vr += 300;
    for (let i = 0; i < n; i += 1) {
      const a = i * 2.399, v = 260 + ((i * 71) % 420), color = CONFETTI[i % CONFETTI.length];
      Object.assign(this.beads[i], newBead(), { free: 'fall', x: T.x + Math.cos(a) * 30, y: T.y + Math.sin(a) * 30, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 260, r: 2, tr: size * (0.75 + noise(i, 37) / 0.85), alpha: 1, toAlpha: 1, color: [...color], toColor: color });
    }
  }

  // ───────── 场内推进 ─────────
  private events() {
    const s = this.state!, { beads, target: T } = this;
    if (this.seg === 'capture') {
      const n = Math.min(BEADS, s.total, s.done);
      // 校正没匹配上会从 0 重新数，已经点亮的要跟着熄灭。
      for (; this.lit > n; this.lit -= 1) beads[this.lit - 1].toColor = C.off;
      for (; this.lit < n; this.lit += 1) {
        beads[this.lit].toColor = C.sky;
        if (this.scale) beads[this.lit].blink = 0;
      }
    } else if (this.seg === 'search' && this.lockAt < 0) {
      const at = ((this.t % 1100) / 1100) * (SEA_W + 4) - 2, p = this.seaPitch;
      for (const q of beads.slice(0, SEA)) {
        const near = !!this.scale && Math.abs(q.col - at) < 1.3;
        q.toColor = near ? C.sky : C.off;
        q.tr = p * (near ? 0.4 : 0.27);
      }
    } else if (this.seg === 'wait') this.belt();
    else if (this.seg === 'shiny' && this.lane) {
      for (const n = this.walked(s, this.lane); this.eaten < n; this.eaten += 1) {
        if (this.eaten >= this.shown) continue;
        // 传送带还在走时，走过的珠子在左端原地缩没；最后一屏停住后，才一颗颗飞向目标。
        if (laneCol(this.eaten, this.lane.cols) < this.lane.cols - LANE_COLS) {
          Object.assign(beads[BELT + (this.eaten % LANE_SLOTS)], { tr: 0, toAlpha: 0 });
          continue;
        }
        Object.assign(beads[BELT + (this.eaten % LANE_SLOTS)], { tx: T.tx, ty: T.ty, tr: this.lane.p * 0.2, toAlpha: 0, fly: true });
        // 卡顿后一次补上很多颗时，精灵也只弹这么大。
        T.vr = Math.min(T.vr + 9, 90);
      }
    } else if (this.seg === 'ocr') {
      const at = this.scale ? Math.floor(this.t / 260) % (this.lit + 2) : -1;
      for (let i = 0; i < this.lit; i += 1) {
        if (i === at && beads[i].toColor !== C.past) beads[i].vr += 26;
        beads[i].toColor = i === at ? C.past : C.off;
      }
    } else if (this.seg === 'reverse') this.land(s);
    else if (this.seg === 'next') this.gather();
    else if (this.seg === 'stopShiny' && !this.burst && this.t > 260) this.explode();
  }

  /** 上排走过一帧就落下一颗，后面的往前补。 */
  private belt() {
    const s = this.state!, L = this.lane!, b = this.field, from = beltFrom(s.cur, s.trigger);
    for (let i = 0; i < BELT; i += 1) {
      const p = this.beads[i], adv = nextOnBelt(p.adv, s.cur, s.trigger), x = b.x + L.p13 * (adv - from + 0.5);
      if (adv !== p.adv) Object.assign(p, { adv, x, y: L.top, r: 0, ink: 0, color: [...C.sky] });
      const gone = adv <= s.cur;
      if (gone && p.tr > 4 && this.scale) p.vr = 150;
      Object.assign(p, { tx: x, label: String(adv), tr: gone ? 4 : L.r13, toInk: gone ? 0 : 1, toColor: gone ? C.off : adv === s.trigger ? C.gold : C.sky });
    }
  }

  private gather() {
    const s = this.state!, T = this.target, slot = this.hooks.slot(s.rounds.at(-1)?.round ?? -1);
    if (this.homed || this.t < (this.moved ? 800 : 200)) return;
    const at = slot ? { x: slot.x + slot.w / 2, y: slot.y + slot.h / 2 } : { x: T.tx, y: T.ty };
    if (T.tr > 20 || !slot) {
      this.beads.forEach((p, i) => { if (p.toAlpha > 0) this.put(i, { ...at, r: 0, alpha: 0, wait: (i % 9) * 18 }); });
      this.caption([]);
    }
    if (slot) this.aim(at.x, at.y, slot.h / 2);
    if (this.t < NEXT_HOLD - 350) return;
    // 上一轮的珠子落定后，精灵从标题旁重新长出来，开始新一轮。
    this.homed = true;
    this.hooks.away(false);
    this.docked = true;
    const home = this.dockAt();
    this.place(home.x, home.y, 0);
    T.tr = home.r;
  }

  /** 推进弹簧、掉落和渐变，返回是否还有东西在动。 */
  private move(d: number): boolean {
    const { beads, target: T } = this, snap = !this.scale, seg = this.seg, stopping = seg.startsWith('stop');
    let energy = 0;
    if (this.docked) {
      const at = this.dockAt();
      // 入场时整页还在滑动，精灵要贴着页面走，不能落后半拍。
      if (snap || (!stopping && this.t < 750 && (this.from || (seg === 'seed' && this.round <= 1)))) this.place(at.x, at.y, at.r);
      else if (Math.abs(at.x - T.tx) + Math.abs(at.y - T.ty) + Math.abs(at.r - T.tr) > 0.5) this.aim(at.x, at.y, at.r);
      if (this.t < 750) energy += 9;
      else this.from = undefined;
    }
    if (seg === 'shiny' && this.lane && this.rolling(d)) energy += 9;
    if (seg === 'advance') {
      this.stream(d, snap);
      energy += 9;
    }
    const spring = <K extends string, V extends string>(o: Record<K | V, number>, k: K, v: V, to: number, w: number, h: number) => {
      if (snap) {
        o[k] = to as (typeof o)[K];
        o[v] = 0 as (typeof o)[V];
        return;
      }
      o[v] = (o[v] + ((to - o[k]) * w * w - 1.64 * w * o[v]) * h) as (typeof o)[V];
      o[k] = (o[k] + o[v] * h) as (typeof o)[K];
    };
    const loose = beads.filter((p) => p.free === 'drum' || p.free === 'fall'), falling = stopping && loose.length > 0;
    const n = d > 0.02 ? 3 : 2, h = d / n, pace = stopping ? 8 : seg === 'next' ? 12 : 8.5;
    for (let k = 0; k < n; k += 1) {
      for (const p of beads) {
        if (p.free) continue;
        if (p.wait > 0) {
          p.wait -= h * 1000;
          continue;
        }
        const w = seg === 'search' ? 11 : p.fly ? 10 : 13;
        spring(p, 'x', 'vx', p.tx, w, h);
        spring(p, 'y', 'vy', p.ty, w, h);
        spring(p, 'r', 'vr', p.tr, 17, h);
        p.r = Math.max(0, p.r);
      }
      spring(T, 'x', 'vx', T.tx, pace, h);
      spring(T, 'y', 'vy', T.ty, pace, h);
      spring(T, 'r', 'vr', T.tr, pace + 2, h);
      T.r = Math.max(0, T.r);
      if (loose.length && (!falling || this.t < SETTLE)) this.collide(loose, h);
    }
    if (falling && this.t >= SETTLE) for (const p of loose) p.vx = p.vy = p.vr = 0;
    T.hop = snap ? 1 : clamp(T.hop + d / 0.42);
    this.glow = snap ? 0 : Math.max(0, this.glow - d / 0.75);
    if (this.glow) energy += 9;
    const near = (rate: number) => (snap ? 1 : 1 - Math.exp(-d * rate));
    for (const p of beads) {
      if (p.wait > 0) {
        energy += 9;
        continue;
      }
      const m = near(9);
      for (let k = 0; k < 3; k += 1) p.color[k] += (p.toColor[k] - p.color[k]) * m;
      if (p.free !== 'flow') p.alpha += (p.toAlpha - p.alpha) * near(p.fly ? 5 : 10);
      p.ink += (p.toInk - p.ink) * near(12);
      if (p.blink >= 0) {
        p.blink += d / 0.26;
        p.squash = p.blink < 1 ? Math.max(0.08, Math.abs(1 - 2 * p.blink)) : 1;
        if (p.blink >= 1) p.blink = -1;
        energy += 9;
      }
      if (!p.free && (p.alpha > 0.02 || p.toAlpha > 0)) energy += Math.abs(p.vx) + Math.abs(p.vy) + Math.abs(p.vr) + Math.abs(p.toAlpha - p.alpha) * 20 + Math.abs(p.toColor[0] - p.color[0]) + Math.abs(p.toInk - p.ink);
    }
    for (const c of this.caps) {
      const to = c.on ? 1 : 0;
      c.alpha = snap ? to : clamp(c.alpha + (c.on ? d / 0.25 : -d / 0.12));
      if (c.alpha !== to) energy += 9;
    }
    this.caps = this.caps.filter((c) => c.on || c.alpha > 0);
    const fade = (v: number, on: boolean, ms: number) => {
      const to = on ? 1 : 0, next = snap ? to : clamp(v + (on ? (d * 1000) / ms : (-d * 1000) / 300));
      if (next !== to) energy += 9;
      return next;
    };
    this.sun = fade(this.sun, seg === 'stopShiny' && this.burst, 650);
    this.guard = fade(this.guard, seg === 'stopGuard', 600);
    this.broken = fade(this.broken, seg === 'stopError', 500);
    this.drum = fade(this.drum, seg === 'seed', 350);
    // 亮色铺过文字之后再换字色，早了会在深底上出现深字。
    if (stopping) this.hooks.ink((this.sun > 0.42 && this.sunny === SUN.yellow) || this.guard > 0.5, (this.sun > 0.42 && this.sunny === SUN.violet) || this.broken > 0.42);
    if (!snap) this.spin += d * 1.5 * this.drum;
    if (snap) return false;
    const looping = ['seed', 'seedout', 'search', 'ocr', 'next'].includes(seg) || (falling && this.t < SETTLE + 100) || (seg === 'stopShiny' && !this.burst);
    return looping || energy > 1.2 || T.hop < 1 || Math.abs(T.vx) + Math.abs(T.vy) + Math.abs(T.vr) > 0.6;
  }

  /** 过帧时的珠流：九排错开，从右往左走，两端淡出。 */
  private stream(d: number, snap: boolean) {
    const b = this.field, T = this.target, w = Math.max(60, this.docked ? b.w : T.tx - T.tr * 1.2 - b.x), p = w / FLOW_COLS;
    const gap = Math.min(p, b.h / 9.4), y0 = b.y + (b.h - gap * (FLOW_ROWS - 1)) / 2, lead = snap ? 1 : clamp(this.t / 490);
    if (!snap) this.flow += d * 300;
    for (let i = 0; i < FLOW; i += 1) {
      const q = this.beads[i];
      if (q.free !== 'flow') continue;
      const row = i % FLOW_ROWS, along = ((((Math.floor(i / FLOW_ROWS) + (row % 2) * 0.5) * p - this.flow) % w) + w) % w;
      const rate = (k: number) => (snap ? 1 : Math.min(1, d * k)), edge = clamp(Math.min(along, w - along) / (p * 1.6));
      q.x += (b.x + along - q.x) * (lead >= 1 ? 1 : clamp((d * 9) / (1.02 - lead)));
      q.y += (y0 + row * gap - q.y) * rate(9);
      q.r += (q.tr - q.r) * rate(8);
      q.alpha = lead >= 1 ? edge : q.alpha + (edge - q.alpha) * rate(8);
      q.vx = q.vy = q.vr = 0;
    }
  }

  /** 有重量的珠子：滚筒里翻搅，停机时落到窗口底部。 */
  private collide(all: Bead[], h: number) {
    const drum = this.seg === 'seed', R = this.drumR, c = this.center, floor = this.stage.h - 6, right = this.stage.w - 4;
    for (const p of all) if (p.wait > 0) p.wait -= h * 1000;
    const list = all.filter((p) => p.wait <= 0);
    for (const p of list) {
      p.vy += (drum ? 900 : 1500) * h;
      p.x += p.vx * h;
      p.y += p.vy * h;
      p.r += (p.tr - p.r) * Math.min(1, h * 7);
    }
    for (let i = 0; i < list.length; i += 1) {
      const a = list[i];
      for (let j = i + 1; j < list.length; j += 1) {
        const b = list[j], dx = b.x - a.x, dy = b.y - a.y, reach = a.r + b.r;
        if (Math.abs(dx) > reach || Math.abs(dy) > reach) continue;
        const q = Math.hypot(dx, dy) || 0.01;
        if (q >= reach) continue;
        const nx = dx / q, ny = dy / q, push = (reach - q) * 0.48, closing = (b.vx - a.vx) * nx + (b.vy - a.vy) * ny;
        a.x -= nx * push;
        a.y -= ny * push;
        b.x += nx * push;
        b.y += ny * push;
        if (closing >= 0) continue;
        const kick = closing * 0.61;
        a.vx += kick * nx;
        a.vy += kick * ny;
        b.vx -= kick * nx;
        b.vy -= kick * ny;
      }
    }
    for (const p of list) {
      if (drum) {
        const dx = p.x - c.x, dy = p.y - c.y, q = Math.hypot(dx, dy) || 1, limit = R - 6 - p.r;
        if (q > limit) {
          const nx = dx / q, ny = dy / q, out = p.vx * nx + p.vy * ny;
          p.x = c.x + nx * limit;
          p.y = c.y + ny * limit;
          if (out > 0) {
            p.vx -= 1.25 * out * nx;
            p.vy -= 1.25 * out * ny;
          }
          // 筒壁带着珠子转。
          const drag = (430 - (p.vx * -ny + p.vy * nx)) * 0.09;
          p.vx -= ny * drag;
          p.vy += nx * drag;
        }
        p.vx *= 0.998;
        p.vy *= 0.998;
        continue;
      }
      if (p.y > floor - p.r) {
        p.y = floor - p.r;
        p.vy *= -0.3;
        p.vx *= 0.9;
      }
      if (p.x < p.r + 4) {
        p.x = p.r + 4;
        p.vx *= -0.4;
      }
      if (p.x > right - p.r) {
        p.x = right - p.r;
        p.vx *= -0.4;
      }
      if (this.t > 1500) {
        p.vx *= 0.97;
        p.vy *= 0.985;
      }
      if (this.t > SETTLE - 1000) {
        p.vx *= 0.8;
        p.vy *= 0.8;
      }
    }
  }

  // ───────── 画 ─────────
  private get sunny() {
    const tint = this.shiny?.tint;
    return tint && tint.c > 0.35 && tint.h > 60 && tint.h < 120 ? SUN.violet : SUN.yellow;
  }
  private disc(x: number, y: number, r: number, color: RGB, alpha: number, squash = 1) {
    if (alpha < 0.01 || r < 0.4) return;
    const { g } = this;
    g.globalAlpha = alpha;
    g.fillStyle = css(mix(color, C.shade, 0.22));
    g.beginPath();
    g.ellipse(x, y, r, r * squash, 0, 0, 7);
    g.fill();
    g.fillStyle = css(color);
    g.beginPath();
    g.ellipse(x, y - r * 0.09 * squash, r * 0.98, r * 0.91 * squash, 0, 0, 7);
    g.fill();
    if (r > 7 && squash > 0.5) {
      g.fillStyle = 'rgba(255, 255, 255, 0.34)';
      g.beginPath();
      g.ellipse(x - r * 0.3, y - r * 0.5, r * 0.26, r * 0.14, -0.5, 0, 7);
      g.fill();
    }
    g.globalAlpha = 1;
  }
  private circle(x: number, y: number, r: number, color: string) {
    if (r <= 0) return;
    this.g.fillStyle = color;
    this.g.beginPath();
    this.g.arc(x, y, r, 0, 7);
    this.g.fill();
  }

  private draw() {
    const { g, target: T, stage: o } = this, d = this.canvas.width / this.W, far = Math.hypot(this.W, this.H);
    g.setTransform(d, 0, 0, d, 0, 0);
    g.fillStyle = css(mix(C.bg, C.night, ease(this.broken)));
    g.fillRect(0, 0, this.W, this.H);
    g.translate(o.x, o.y);
    g.textAlign = 'center';
    g.textBaseline = 'middle';
    if (this.drum > 0) {
      const c = this.center, r = Math.max(0, this.drumR * back(this.drum) + 4);
      g.globalAlpha = clamp(this.drum * 1.5);
      this.circle(c.x, c.y, r, css(C.dim));
      g.strokeStyle = css(C.past);
      g.lineWidth = 9;
      g.lineCap = 'round';
      for (let i = 0; i < 3; i += 1) {
        const a = this.spin + i * 2.0944;
        g.beginPath();
        g.arc(c.x, c.y, r, a, a + 1.75);
        g.stroke();
      }
      g.globalAlpha = 1;
    }
    if (this.guard > 0) {
      this.circle(T.x, T.y, ease(this.guard) * far, '#ffb21f');
      this.circle(T.x, T.y, T.r * 1.35 * back(this.guard), '#ffc95c');
    }
    if (this.sun > 0) {
      this.circle(T.x, T.y, ease(this.sun) * far, this.sunny.bg);
      this.circle(T.x, T.y, T.r * 1.35 * back(clamp(this.sun * 1.2)), this.sunny.halo);
    }
    for (const p of this.beads) {
      this.disc(p.x, p.y, p.r, p.color, p.alpha, p.squash);
      if (p.ink < 0.02 || !p.label || p.r <= 5) continue;
      g.globalAlpha = clamp(p.ink * p.alpha);
      g.fillStyle = css(p.toColor === C.off ? C.text : C.ink);
      const size = p.label.length > 1 ? Math.min(p.r * 0.7, (p.r * 3) / p.label.length) : p.r * 1.18;
      g.font = `500 ${size.toFixed(1)}px MiSans, sans-serif`;
      g.fillText(p.label, p.x, p.y + p.r * 0.02);
      g.globalAlpha = 1;
    }
    for (const c of this.caps) {
      g.globalAlpha = c.alpha;
      g.fillStyle = css(c.color);
      g.font = `500 ${this.small ? 13 : this.stage.w > 720 ? 18 : 15}px MiSans, sans-serif`;
      g.fillText(typeof c.text === 'string' ? c.text : c.text(), c.x(), c.y);
    }
    g.globalAlpha = 1;
    if (T.r > 1) this.drawTarget();
  }

  private drawTarget() {
    const { g, target: T } = this, y = T.y - Math.sin(T.hop * Math.PI) * this.field.h * 0.12, dark = ease(this.broken);
    const small = this.seg === 'next' ? clamp((T.r - 16) / 24) : 1;
    if (!this.sun && !this.guard) this.disc(T.x, y, T.r, mix(mix(plate(this.art?.tint?.h), C.past, 1 - small), C.ash, dark * 0.8), 1);
    const paint = (art: LoadedSprite | null, alpha: number) => {
      if (!art || alpha <= 0) return;
      const { bounds: k } = art, zoom = (T.r * 2.35) / Math.max(k.w, k.h), w = k.w * zoom, h = k.h * zoom;
      g.globalAlpha = alpha;
      // 没有立绘的机器用像素图标，放大时保持方正的像素。
      g.imageSmoothingEnabled = k.w > 80 || k.h > 80;
      g.drawImage(art.image, k.x, k.y, k.w, k.h, T.x - w / 2, y - h / 2 - T.r * 0.08, w, h);
      g.globalAlpha = 1;
    };
    if (this.sun > 0) {
      paint(this.art, 1 - this.sun * 2);
      paint(this.shiny, clamp(this.sun * 2));
    } else {
      paint(this.art, small * (1 - 0.55 * dark));
      paint(this.shiny, small * clamp(this.glow));
    }
    if (!this.guard) return;
    // 反查保护：左半是按脚本判定的普通配色，右半是反查到的闪光配色，等玩家核对。
    const lean = 14, top = y - T.r * 1.4, bottom = y + T.r * 1.35;
    g.save();
    g.beginPath();
    g.moveTo(T.x + lean, top);
    g.lineTo(T.x + this.W, top);
    g.lineTo(T.x + this.W, bottom);
    g.lineTo(T.x - lean, bottom);
    g.clip();
    this.circle(T.x, y, T.r * 1.36, '#fff0b8');
    paint(this.shiny, this.guard);
    g.restore();
    g.strokeStyle = `rgba(255, 255, 255, ${this.guard})`;
    g.lineWidth = 5;
    g.lineCap = 'round';
    g.beginPath();
    g.moveTo(T.x + lean, top);
    g.lineTo(T.x - lean, bottom);
    g.stroke();
  }
}
