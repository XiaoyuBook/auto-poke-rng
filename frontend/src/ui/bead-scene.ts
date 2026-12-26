import type { LoadedSprite } from './common';
import type { ScreenState } from '../lib/screen';
import { fmtInt } from '../lib/format';
import { Shot } from './shot';
import { churn, drawMark, drawStand, type Stand } from './stage-art';
import { layoutKey, type BeadSeg, type BeadState, type Box } from './bead-model';
import { back, clamp, css, ease, isLight, mix, type RGB } from './paint';

/**
 * 运行页的舞台：同一批精灵球贯穿一轮。乱成一团 → 每测到一次归位一批 → 飞出 32 位 Seed → 就地搜索 → 选中的那颗出手、落在台子上（`Shot`）→ 收进前几轮。
 * 只负责画，不持有业务状态；坐标以运行页左上角为原点，单位 CSS 像素，时间单位毫秒。
 */

/** 舞台向页面询问的位置和通知页面的变化。 */
export interface BeadHooks {
  /** 运行页在窗口里的位置。 */
  stage: () => Box;
  /** 珠子活动的区域。 */
  field: () => Box;
  /** 目标精灵停靠的位置：运行时在标题左边，停机后在报告右边。 */
  dock: () => Box | null;
  /** 停机报告里留给目标号码的位置，自动 TID 才有。 */
  number?: () => Box | null;
  /** 底部某一轮的圆珠。 */
  slot: (round: number) => Box | null;
  /** 精灵离开标题旁边时标题左移补位。 */
  away: (on: boolean) => void;
  /** 底色铺成亮黄后文字要换成深色；`light` 表示铺成深色后浅底也要换成白字。 */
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
  /** 不走弹簧的球：翻涌的、掉落中的、随帧流移动的。 */
  free: '' | 'fall' | 'flow' | 'swarm';
  /** 精灵球下半有多暗，0 是白的。 */
  calm: number;
  /** 等待时代表的帧号，翻涌时是放开了多久；搜索时所在的格子和列。 */
  adv: number; cell: number; col: number;
}
interface Caption { text: string | (() => string); x: () => number; y: number | (() => number); color: RGB; on: boolean; alpha: number; side?: 'left' | 'right'; /** 只在说得上话的时候显示。 */ show?: () => boolean }
interface Put { x?: number; y?: number; r?: number; color?: RGB; alpha?: number; label?: string; ink?: number; wait?: number }

/** 珠子总数，搜索那一片用 360 颗。 */
export const BEADS = 380;
/** 一颗球演完一整轮时，乱成一团的和排整齐的是同一批，正好 360 颗；按区域形状挑排法，让球尽量大。 */
export const MESS = 360, GRIDS = [[20, 18], [24, 15], [30, 12], [36, 10], [40, 9]];
const FLOW_ROWS = 9, FLOW_COLS = 17, FLOW = FLOW_ROWS * FLOW_COLS;
/** 珠子变成 Seed 连同停留、锁定目标后停留、换轮收珠的时长。 */
const SEED_HOLD = 1550, LOCK_HOLD = 1300, NEXT_HOLD = 1550;
/** 号码串里相邻两颗的间距和整串的宽，单位是球的半径，和页面上的号码球（`NumberBalls`）一致。 */
const DIGIT_PITCH = 106 / 47, DIGIT_SPAN = DIGIT_PITCH * 5 + 2;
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
/** 台子和飞行用的颜色，和上面是同一批数组，换底色时一起变。 */
const TONES = { ...C, lit: C.sky, pink: C.coral };
const probe = () => {
  const el = document.body.appendChild(document.createElement('i')), g = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true })!;
  el.style.display = 'none';
  const read = (name: string) => { el.style.color = `var(${name})`; g.fillStyle = getComputedStyle(el).color; g.fillRect(0, 0, 1, 1); return [...g.getImageData(0, 0, 1, 1).data].slice(0, 3) as RGB; };
  return { read, done: () => el.remove() };
};
/** 浅底色上精灵球下半用的灰白，纯白会融进底色。 */
const PALE: RGB = [214, 220, 240];
const PARTY = [C.sky, C.lilac, C.mint, C.coral, C.gold];
const CONFETTI = [C.sky, C.coral, C.mint, C.lilac, C.white, C.bg];
/** 出闪底色：一般用亮黄，黄色系的闪光精灵改用蓝紫，免得融进底色。 */
const SUN = { yellow: { bg: '#ffd23f', halo: '#ffe37d' }, violet: { bg: '#5b45ff', halo: '#7f6dff' } };

/** 0–1 之间看起来随机、但每次相同的数。 */
const noise = (i: number, k: number) => ((i * k) % 100) / 100;

const newBead = (): Bead => ({
  x: 0, y: -40, r: 0, vx: 0, vy: 0, vr: 0, tx: 0, ty: -40, tr: 0, color: [...C.off], toColor: C.off, alpha: 0, toAlpha: 0, wait: 0,
  label: '', ink: 0, toInk: 0, free: '', calm: 0, adv: 0, cell: 0, col: 0,
});

export class BeadScene {
  readonly beads: Bead[] = Array.from({ length: BEADS }, newBead);
  /** 自动 TID 的六位目标号码，一颗一位。不从大片的球里借，那一片散开重排时号码不受影响。 */
  readonly digits: Bead[] = Array.from({ length: 6 }, newBead);
  private readonly all = [...this.beads, ...this.digits];
  /** 把号码串起来的线露出来多少。 */
  private thread = 0;
  /** 没有目标精灵：自动 TID 的主角是号码。 */
  private bare = false;
  /** 目标精灵。 */
  readonly target = { x: 0, y: 0, r: 0, tx: 0, ty: 0, tr: 0, vx: 0, vy: 0, vr: 0 };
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
  private caps: Caption[] = [];
  /** 精灵停在标题旁（或停机报告旁）时逐帧跟着页面元素走，入场动画和改窗口大小都不会错位。 */
  private docked = false;
  private homed = false;
  private burst = false;
  /** 已经归位到第几次观测；判闪时是一共几颗。 */
  private lit = 0;
  private flow = 0;
  private sun = 0;
  private guard = 0;
  private broken = 0;
  private art: LoadedSprite | null = null;
  private shiny: LoadedSprite | null = null;
  /** 刚从配置页过来时先画闪光配色，再渐变成普通配色。1 是全闪光。 */
  private glow = 0;

  private shot = new Shot();
  /** 刚从配置页离开的台子，和它散开了多久（秒）。 */
  private stand?: Stand;
  private standT = 9;
  /** 球翻涌的时间和左边界；`wave` 是最近一次排齐之后过了多久。 */
  private boil = 0;
  private edge = 0;
  private wave = 9;
  /** 金色球停在右边时，其余的球只能用到这里。 */
  private right = 0;
  /** 目标身后印记的浓度，站上台子时没有。 */
  private em = 1;
  /** 配置页那些以前的实测 delay。 */
  samples: number[] = [];

  constructor(private canvas: HTMLCanvasElement, private hooks: BeadHooks) {
    this.g = canvas.getContext('2d')!;
  }

  /** 从页面读取当前底色。`now` 时已在场的珠子直接换色，不渐变。 */
  theme(now = false) {
    const p = probe();
    for (const [key, name] of Object.entries(THEMED)) C[key as keyof typeof THEMED].splice(0, 3, ...p.read(name));
    p.done();
    if (now) for (const b of this.all) b.color = [...b.toColor];
    this.wake();
  }
  /** 刚从配置页切过来：精灵从那里出发，闪光配色在途中渐变成普通配色。 */
  arrive(from: Box, shiny: boolean) {
    this.from = from;
    this.fresh = 0;
    if (shiny) this.glow = 1.35;
  }
  /** 配置页的台子刚离开时的样子，测种那一场从它开始。 */
  welcome(stand: Stand) { this.stand = stand; this.standT = 0; }
  /** 从配置页过来多久了。身后的印记等精灵快到位时才长出来，不会突然出现一大块。 */
  private fresh = 9999;
  private get born() { return this.scale ? back(clamp((this.fresh - 190) / 330)) : 1; }
  /** 精灵现在画在哪，供配置页的精灵从这里接手。 */
  targetBox(): Box | null {
    const { x, y, r } = this.target, w = r * 2.35;
    return this.seg && r > 8 ? { x: x - w / 2, y: y - w / 2, w, h: w } : null;
  }
  private from?: Box;

  /** 自动 TID：台子上方是号码串，台子不标每层差几帧。要在第一次 `update` 之前设好。 */
  forNumber() {
    this.bare = true;
    this.shot.plain = true;
    this.shot.fit(1, 0.5);
  }

  setArt(art: LoadedSprite | null, shiny: LoadedSprite | null) {
    this.art = art;
    this.shiny = shiny ?? art;
    if (art) this.shot.fit(art.bounds.w, art.bounds.h);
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
    this.fresh += dt;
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
    this.all.forEach((p, i) => {
      if (!p.free) Object.assign(p, { x: p.tx, y: p.ty, r: 0 });
      else if (p.free === 'flow') Object.assign(p, { x: b.x + noise(i, 37) * this.area.w, y: b.y + noise(i, 61) * b.h });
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
  private caption(list: Array<Omit<Caption, 'on' | 'alpha'>>) {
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
  // ───────── 一颗球演完一整轮 ─────────
  private get area(): Box { const b = this.field; return this.right ? { ...b, w: this.right - b.x } : b; }
  private get cells() {
    const b = this.area, size = ([w, h]: number[]) => Math.min(b.w / w, b.h / h), [w, h] = GRIDS.reduce((a, q) => (size(q) > size(a) ? q : a));
    return { w, h };
  }
  /** 格子的中心。格子按行编号。 */
  private spot(cell: number) {
    const { w, h } = this.cells, b = this.area, p = this.seaPitch;
    return { x: b.x + b.w / 2 + ((cell % w) - (w - 1) / 2) * p, y: b.y + b.h / 2 + (Math.floor(cell / w) - (h - 1) / 2) * p };
  }
  /** 这一格在第几次测到时归位：从左往右一列列排。 */
  private batch(cell: number) { const { w, h } = this.cells; return Math.floor((((cell % w) * h + Math.floor(cell / w)) * Math.max(1, this.state!.total)) / MESS); }
  /** 还乱着的那一片。 */
  private get mess(): Box { const b = this.area; return { x: this.edge, y: b.y, w: Math.max(30, b.x + b.w - this.edge), h: b.h }; }
  private get edgeAt() {
    const { w, h } = this.cells, b = this.area, p = this.seaPitch, x0 = b.x + (b.w - p * w) / 2, col = this.seg === 'capture' ? Math.ceil((this.lit * MESS) / Math.max(1, this.state!.total) / h) : 0;
    return col ? Math.min(x0 + col * p, x0 + p * (w - 1)) : b.x;
  }

  /** 测种与测 Seed：几百颗球乱成一团。每测到一次就有一批归位，测满时全部排齐。 */
  private enterMess(seg: BeadSeg, first: boolean) {
    const s = this.state!;
    this.dock(first);
    if (seg === 'capture' && s.locked) this.right = this.shot.flow();
    this.lit = seg === 'capture' ? Math.min(s.total, s.done) : 0;
    if (seg === 'capture') this.known = s.seed;
    if (first) this.edge = this.edgeAt;
    for (let i = 0; i < MESS; i += 1) {
      const q = this.beads[i];
      q.cell = (i * 97) % MESS;
      q.col = q.cell % this.cells.w;
      if (seg === 'capture' && this.batch(q.cell) < this.lit) this.settle(i, 0);
      else this.loosen(i);
    }
    this.hide(MESS, BEADS);
  }
  private settle(i: number, wait: number) {
    const q = this.beads[i], at = this.spot(q.cell);
    this.put(i, { ...at, r: this.seaPitch * 0.42, color: C.sky, alpha: 1, wait });
  }
  /** 放开一颗球，让它跟着翻涌。不在场的从 `from` 里冒出来，没给就在原地长大。 */
  private loosen(i: number, from?: Box) {
    const q = this.beads[i], b = this.mess, tone = PARTY[(i * 7) % PARTY.length], r = this.seaPitch * (0.3 + 0.2 * noise(i, 61));
    if (q.free === 'swarm') { q.tr = r; return; }
    const fresh = q.alpha < 0.05;
    Object.assign(q, { free: 'swarm', label: '', toInk: 0, toAlpha: 1, toColor: tone, tr: r, wait: 0, adv: 0 });
    if (!fresh) return;
    const a = i * 2.39996, m = Math.sqrt(((i * 53) % MESS) / MESS), home = this.stand?.balls[i];
    Object.assign(q, { r: 0, vx: 0, vy: 0, color: [...tone], alpha: this.scale ? 0 : 1 });
    if (home) Object.assign(q, { x: home.x, y: home.y, r: home.r, alpha: 1, color: [...(home.hit ? C.gold : C.past)], wait: 40 + (i % 12) * 16 });
    else if (this.stand) { const k = i % 4, S = this.stand; Object.assign(q, { x: S.x + Math.cos(a) * S.rx[k] * m, y: S.y[k] + Math.sin(a) * S.rx[k] * S.tilt * m, vx: Math.cos(a) * (80 + 260 * noise(i, 53)), vy: -180 - noise(i, 37) * 620, wait: this.scale ? 90 + (3 - k) * 70 + noise(i, 29) * 260 : 0 }); }
    else if (from) Object.assign(q, { x: from.x + from.w * (0.5 + Math.cos(a) * m * 0.5), y: from.y + from.h * (0.5 + Math.sin(a) * m * 0.5), vx: Math.cos(a) * (80 + 260 * noise(i, 53)), vy: -180 - noise(i, 37) * 620, wait: this.scale ? noise(i, 29) * 380 : 0 });
    else Object.assign(q, { x: b.x + b.w * (0.03 + 0.94 * (((i * 0.7548777) % 1))), y: b.y + b.h * (0.03 + 0.94 * ((i * 0.5698403) % 1)), wait: this.scale ? noise(i, 29) * 300 : 0 });
  }
  /** 推进翻涌的球。它们互相让开，不叠在一起。 */
  private churn(d: number, snap: boolean) {
    const list = this.beads.filter((p) => p.free === 'swarm'), to = this.edgeAt, slow = this.seg === 'capture';
    this.edge = snap ? to : this.edge + (to - this.edge) * (1 - Math.exp(-d * 4));
    if (!list.length) return false;
    if (snap) {
      const b = this.mess;
      list.forEach((p, i) => Object.assign(p, { x: b.x + b.w * (0.04 + 0.92 * ((i * 0.7548777) % 1)), y: b.y + b.h * (0.03 + 0.94 * ((i * 0.5698403) % 1)), r: p.tr, vx: 0, vy: 0, vr: 0, wait: 0 }));
      return true;
    }
    const b = this.mess, n = Math.min(4, Math.ceil(d / 0.017)), h = d / n;
    let on: Bead[] = [];
    for (let step = 0; step < n; step += 1) {
      this.boil += h * (slow ? 0.55 : 1);
      on = [];
      for (let i = 0; i < list.length; i += 1) {
        const p = list[i];
        if (p.wait > 0) { p.wait -= h * 1000; continue; }
        // 冲出来的劲头很快用完，之后只随着流动走。取半步处的流速，转圈时才不会越转越往外甩。
        const pull = (slow ? 42 : 112) * (0.75 + 0.5 * noise(i, 29)) * clamp(p.adv / 0.7), [u, v] = churn(p.x, p.y, this.boil, b, pull), [u2, v2] = churn(p.x + (u * h) / 2, p.y + (v * h) / 2, this.boil, b, pull), rest = Math.exp(-h * 4.2);
        p.adv += h;
        p.vx *= rest; p.vy *= rest; p.vr = 0;
        p.x += (u2 + p.vx) * h; p.y += (v2 + p.vy) * h; p.r += (p.tr - p.r) * Math.min(1, h * 7);
        on.push(p);
      }
      this.spread(on, h);
    }
    return true;
  }
  /** 挨得太近就往外让：贴住时让得快，只是偏密时慢慢匀开，整片始终一样满。 */
  private spread(on: Bead[], d: number) {
    on.sort((p, q) => p.x - q.x);
    const b = this.mess, reach = Math.min(Math.sqrt((b.w * b.h) / Math.max(1, on.length)) * 1.22, this.seaPitch * 1.6), soft = (1 - Math.exp(-d * 24)) * 0.5, hard = (1 - Math.exp(-d * 40)) * 0.5;
    for (let i = 0; i < on.length; i += 1) {
      const p = on[i];
      for (let j = i + 1; j < on.length && on[j].x - p.x < reach; j += 1) {
        const q = on[j], dx = q.x - p.x, dy = q.y - p.y;
        if (Math.abs(dy) > reach) continue;
        const far = Math.hypot(dx, dy) || 0.01;
        if (far >= reach) continue;
        const m = ((reach - far) * soft + Math.max(0, p.r + q.r + 0.6 - far) * hard) / far;
        p.x -= dx * m; p.y -= dy * m; q.x += dx * m; q.y += dy * m;
      }
      // 不出界：靠边的贴着边走。
      p.x = clamp(p.x, b.x + p.r, b.x + b.w - p.r); p.y = clamp(p.y, b.y + p.r, b.y + b.h - p.r);
    }
  }
  /** 测到一次，这一批归位；校正没对上从 0 重数时又散开。 */
  private sorted() {
    const s = this.state!, n = Math.min(s.total, s.done), p = this.seaPitch;
    if (n !== this.lit) {
      const was = this.lit;
      this.lit = n;
      for (let i = 0, k = 0; i < MESS; i += 1) {
        const at = this.batch(this.beads[i].cell);
        if (n > was && at >= was && at < n) { this.settle(i, (k % 24) * 16); k += 1; } else if (n < was && at >= n && at < was) this.loosen(i);
      }
      if (n > was) this.wave = 0;
    }
    const front = this.edgeAt - (this.wave - 0.25) * p * 26;
    for (const q of this.beads.slice(0, MESS)) if (!q.free) q.tr = p * (this.scale && Math.abs(q.tx - front) < p * 1.4 ? 0.5 : 0.42);
  }
  /** 全部排齐：从里面飞出 32 颗写成 Seed，其余原地变暗，等它们回来。 */
  private enterDigits() {
    const s = this.state!, b = this.field, p = b.w / 16, cy = this.center.y, sea = this.seaPitch;
    this.dock(false);
    for (let i = 0; i < 32; i += 1) this.put(i, { x: b.x + p * ((i % 16) + 0.5), y: cy + (i < 16 ? -0.78 : 0.78) * p, r: p * 0.46, color: C.gold, alpha: 1, label: s.seed[i] ?? '', ink: 1, wait: 420 + (i % 16) * 22 + (i > 15 ? 110 : 0) });
    for (let i = 32; i < MESS; i += 1) {
      const at = this.spot(this.beads[i].cell), over = Math.abs(at.y - cy) < p * 1.5;
      this.put(i, { ...at, r: sea * (over ? 0 : 0.24), color: C.off, alpha: over ? 0 : 1, wait: 400 + Math.abs(at.x - this.center.x) * 0.8 });
    }
    this.hide(MESS, BEADS);
  }
  private get shotState() { const s = this.state!; return { cur: s.cur, trigger: s.trigger, target: s.target, flash: s.flash, delay: s.delay }; }
  private get past() { const s = this.state!; return [...this.samples.map((v) => v - s.delay), ...s.rounds.flatMap((r) => (r.actual === undefined || r.round === s.round ? [] : [r.actual - s.delay]))]; }
  /** 等待、出手、判闪和反查，目标站在台子上。 */
  private enterShot(seg: BeadSeg, prev: BeadSeg | '', again: boolean) {
    const s = this.state!, shot = this.shot, b = this.field, T = this.target, size = this.small ? 13 : this.stage.w > 720 ? 18 : 15;
    this.docked = false;
    if (seg === 'wait' || seg === 'shiny' || seg === 'naming') {
      if (seg === 'naming') shot.launch(this.shotState);
      else shot.aim(this.shotState, this.past, again || prev === 'wait' || prev === 'shiny');
      this.beads.forEach((p, i) => { if (p.toAlpha > 0 || p.free) this.put(i, { ...shot.lineUp(i), r: 0, alpha: 0, wait: (i % 17) * 9 }); });
      const gap = size * 1.7, x = () => b.x + b.w, y = b.y + b.h - (this.small ? 9 : 14), left = (from: number, n: number) => { const rest = Math.max(0, from + n - Math.max(from, this.state!.cur)); return rest < n ? `，尚余 ${rest}` : ''; };
      const near = () => s.trigger - shot.now < 9 && shot.zoom < 0.94, tall = () => (this.art ? this.art.bounds.h / Math.max(this.art.bounds.w, this.art.bounds.h) : 1);
      const head = () => { const d = this.digitAt(0); return d ? d.y - d.r : T.y; };
      const list: Parameters<BeadScene['caption']>[0] = [{ text: this.goalText, x: () => T.x, y: () => (this.bare ? head() : T.y - T.r * (1.175 * tall() + 0.08)) - size * 0.9, color: C.text, show: () => shot.zoom < 0.62 && this.t > 420 }];
      if (s.flash > 0) list.push({ text: () => `闪帧 ${s.flash}${left(s.trigger, s.flash)}`, x, y: y - (s.delay > 0 ? gap : 0), color: C.coralTx, side: 'right', show: () => near() && shot.now < s.trigger + s.flash });
      if (s.delay > 0) list.push({ text: () => `delay ${s.delay}${left(s.trigger + s.flash, s.delay)}`, x, y, color: C.mintTx, side: 'right', show: near });
      this.caption(list);
    } else if (seg === 'ocr') {
      const n = clamp(Math.ceil(s.need), 1, 10), from = { x: shot.ball.x, y: shot.ball.y }, came = prev === 'shiny' || prev === 'wait';
      shot.hit(this.shotState, this.past);
      if (!again) T.vr += came ? 210 : 0;
      for (let i = 0; i < n; i += 1) {
        if (!again) Object.assign(this.beads[i], newBead(), { ...(came ? from : { x: b.x + b.w / 2, y: b.y + b.h * 0.7 }), vx: (i - (n - 1) / 2) * 90, vy: -420, r: 5, alpha: 1, color: [...C.gold] });
        this.put(i, { ...shot.front(i, n), color: C.sky, alpha: 1, wait: again ? 0 : i * 28 });
      }
      this.hide(n, BEADS);
      this.lit = n;
    } else {
      shot.hover(this.shotState, this.past);
      this.beads.forEach((p, i) => { if (p.toAlpha > 0 || p.free) this.put(i, { x: shot.ball.x, y: shot.ball.y, r: 0, alpha: 0, wait: (i % 9) * 22 }); });
      this.result(s);
    }
    this.stood();
  }
  /** 查出实测 delay，球落到对应的那一层。 */
  private result(s: BeadState) {
    if (s.diff === undefined) return;
    const d = s.diff, b = this.field;
    this.shot.land(d);
    this.caption([{ text: d ? `实测 delay ${s.delay + d}，${d < 0 ? '早' : '晚'} ${Math.abs(d)} 帧` : `实测 delay ${s.delay}，恰好命中`, x: () => b.x + b.w / 2, y: b.y + b.h - this.shot.foot * 0.36, color: C.text, show: () => this.shot.fell }]);
  }
  /** 号码的第 `i` 位该在哪：台子在场时浮在台子上方，停机后在报告留出的那一行。没有地方放时为空。 */
  private digitAt(i: number) {
    if (this.seg.startsWith('stop')) {
      const box = this.hooks.number?.();
      return box ? { x: box.x + box.h / 2 + (i * DIGIT_PITCH * box.h) / 2, y: box.y + box.h / 2, r: box.h / 2 } : null;
    }
    // 台子在远处时号码缩得慢一些，一直认得清。
    const { x, y, k, room } = this.shot.perch(), r = Math.min((this.field.w * 0.8) / DIGIT_SPAN, room * 0.2, 34) * k ** 0.55;
    return { x: x + (i - 2.5) * DIGIT_PITCH * r, y: y - r * 1.8, r };
  }
  /** 锁定后号码从选中的那颗球里迸出来排成一串，跟着台子走，停机时飞进报告。其余时候收起。 */
  private spell(on: boolean) {
    const s = this.state!, from = this.shot.ball;
    this.digits.forEach((p, i) => {
      const at = on && s.number ? this.digitAt(i) : null, fresh = p.toAlpha === 0;
      if (!at) { Object.assign(p, { tr: 0, toAlpha: 0, toInk: 0, wait: 0 }); return; }
      if (fresh && this.scale) Object.assign(p, { x: from.x, y: from.y, r: 0, vx: 0, vy: 0, vr: 0, alpha: 0, ink: 0 });
      Object.assign(p, { tx: at.x, ty: at.y, tr: at.r, toAlpha: 1, toInk: 1, label: s.number[i], toColor: this.seg === 'stopError' ? C.ash : C.sky, wait: fresh && this.scale ? 60 + i * 50 : 0 });
    });
  }
  /** 目标跟着台子走：离得越近越大。 */
  private stood() { const h = this.shot.hero(), r = h.size / 2.35; this.aim(h.x, h.y + r * 0.08, r); }
  /** 收尾：球进底部那一排，台子沉下去，新的一团球从那里冒出来。 */
  private restart() {
    const s = this.state!, b = this.field, slot = this.hooks.slot(s.rounds.at(-1)?.round ?? -1);
    if (this.homed || this.t < (this.shot.landed ? 1000 : 200)) return;
    this.homed = true;
    this.caption([]);
    this.shot.leave(slot ? { x: slot.x + slot.w / 2, y: slot.y + slot.h / 2, r: slot.h / 2 } : null);
    this.hooks.away(false);
    this.dock(false);
    this.lit = 0;
    this.edge = b.x;
    for (let i = 0; i < MESS; i += 1) { this.beads[i].cell = (i * 97) % MESS; this.loosen(i, { x: b.x + b.w * 0.14, y: b.y + b.h * 0.66, w: b.w * 0.72, h: b.h * 0.24 }); }
  }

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
    this.right = 0;
    this.shot.place(this.field, this.small);
    if (seg !== 'seed' && seg !== 'capture') this.stand = undefined;
    const act = seg === 'wait' || seg === 'shiny' || seg === 'naming' || seg === 'ocr' || seg === 'reverse';
    if (!act && seg !== 'next' && seg !== 'advance' && !(seg === 'search' && again) && !(seg === 'capture' && s.locked)) this.shot.hide();
    if (act) this.enterShot(seg, prev, again);
    else if (seg === 'seed' || seg === 'capture') this.enterMess(seg, first);
    else if (seg === 'seedout') this.enterDigits();
    else if (seg === 'search') this.enterSea(first, again);
    else if (seg === 'advance') this.enterFlow(first, again);
    else if (seg === 'next') this.enterNext(prev);
    else {
      this.dock(first);
      if (seg === 'stopShiny') this.enterShiny(prev, again);
      else if (seg === 'stopError') this.enterBroken(again);
      else this.hide(0, BEADS, { x: this.target.tx, y: this.target.ty });
    }
    this.spell(act || stopping);
    this.hooks.away(!this.docked);
  }

  private get center() { return { x: this.field.x + this.field.w / 2, y: this.field.y + this.field.h / 2 }; }

  /** 搜索：就用测 Seed 时排齐的那一片，一列列扫过去。 */
  private enterSea(first: boolean, again: boolean) {
    this.dock(first);
    const p = this.seaPitch, { w } = this.cells;
    for (let i = 0; i < MESS; i += 1) {
      const q = this.beads[i];
      q.cell = (i * 97) % MESS;
      q.col = q.cell % w;
      this.put(i, { ...this.spot(q.cell), r: p * 0.27, color: C.off, alpha: 1 });
    }
    this.hide(MESS, BEADS);
    if (again && this.lockAt >= 0) this.pick();
  }
  private get seaPitch() { const { w, h } = this.cells, b = this.area; return Math.min(b.w / w, b.h / h); }

  /** 锁定目标：符合条件的亮成金色，离中间最近的那一颗长大，后面都由它来演。金色颗数只示意有几个，不代表所在帧。 */
  private pick() {
    const s = this.state!, p = this.seaPitch, c = this.center, shot = this.shot, sea = this.beads.slice(0, MESS);
    const hit = Array.from({ length: clamp(s.found, 1, 60) }, (_, i) => (40 + i * 149) % MESS), off = (cell: number) => { const q = this.spot(cell); return Math.hypot(q.x - c.x, q.y - c.y); };
    const gold = new Set(hit), chosen = hit.reduce((a, q) => (off(q) < off(a) ? q : a)), me = sea.find((q) => q.cell === chosen)!, r = shot.big * 1.25;
    if (shot.mode !== 'pick') shot.pick(me.x, me.y, me.r);
    else shot.move(me.tx, me.ty);
    for (const q of sea) {
      const on = gold.has(q.cell), dx = Math.abs(q.tx - me.tx), dy = q.ty - me.ty;
      q.toColor = on ? C.gold : C.dim;
      q.tr = p * (on ? 0.42 : 0.12);
      // 给长大的球和它下面的字让出地方。
      const covered = Math.hypot(dx, dy) < r * 1.52 || (s.target > 0 && dx < 56 && Math.abs(dy - r - 17) < 13);
      q.toAlpha = covered ? 0 : on ? 1 : 0.5;
    }
    me.tr = 0;
    if (s.target) this.caption([{ ...this.goal, show: () => this.t > this.lockAt + 260 }]);
  }
  /** 自动 TID 的目标是号码，这里写的是它所在的帧，要写明是 Adv。 */
  private get goalText() { return `${this.bare ? '目标 Adv' : '目标'} ${fmtInt(this.state!.target)}`; }
  private get goal() { const { ball, big } = this.shot; return { text: this.goalText, x: () => ball.x, y: () => ball.y + big * 1.25 + (this.small ? 10 : 17), color: C.text }; }

  /** 过帧、过场和对话推进：后端不报当前帧，只表示正在往前走。 */
  private enterFlow(first: boolean, again: boolean) {
    const s = this.state!, b = this.field;
    this.dock(first);
    if (s.locked || s.target) {
      this.right = this.shot.flow();
      if (s.target) this.caption([this.goal]);
    } else this.shot.hide();
    for (const p of this.beads.slice(0, FLOW)) Object.assign(p, { free: 'flow', toAlpha: 1, toInk: 0, wait: 0, tr: Math.min(b.w / 42, b.h / 22), toColor: C.sky });
    this.hide(FLOW, BEADS);
    if (!again) this.flow = 0;
  }

  /** 换轮：反查过的先落到实际那一层，再收进底部那一排。 */
  private enterNext(prev: BeadSeg | '') {
    this.homed = false;
    this.docked = false;
    // 这一轮的实测值往往和换轮同时到，用上一轮的数字补上落点。
    const last = this.state!.rounds.at(-1);
    if (prev === 'reverse' && this.held) this.result({ ...this.held, diff: this.held.diff ?? (last?.actual === undefined ? undefined : last.actual - this.held.delay) });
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
      Object.assign(p, { free: 'fall', vx: Math.sin(i * 12.9) * 60, vy: -40 - Math.abs(Math.sin(i * 7.7)) * 120, toColor: i % 3 ? C.ash : C.coral, toInk: 0, toAlpha: 1, wait: 0, tr: size * (1 + 0.5 * Math.abs(Math.sin(i * 3.3))) });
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
    const s = this.state!, { beads } = this;
    if (this.seg === 'capture') this.sorted();
    else if (this.seg === 'wait' || this.seg === 'shiny') this.shot.set(this.shotState);
    else if (this.seg === 'reverse') {
      if (!this.shot.landed) this.result(s);
    } else if (this.seg === 'search' && this.lockAt < 0) {
      const at = ((this.t % 1100) / 1100) * (this.cells.w + 4) - 2, p = this.seaPitch;
      for (const q of beads.slice(0, MESS)) {
        const near = !!this.scale && Math.abs(q.col - at) < 1.3;
        q.toColor = near ? C.sky : C.off;
        q.tr = p * (near ? 0.4 : 0.27);
      }
    } else if (this.seg === 'ocr') {
      const at = this.scale ? Math.floor(this.t / 260) % (this.lit + 2) : -1;
      for (let i = 0; i < this.lit; i += 1) {
        if (i === at && beads[i].toColor !== C.gold) beads[i].vr += 26;
        beads[i].toColor = i === at ? C.gold : C.sky;
      }
    } else if (this.seg === 'next') this.restart();
    else if (this.seg === 'stopShiny' && !this.burst && this.t > 260) this.explode();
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
    this.wave += d;
    this.standT = snap ? 9 : this.standT + d;
    if (this.standT < 0.7) energy += 9;
    else this.stand = undefined;
    if (this.churn(d, snap)) energy += 9;
    if (this.shot.step(d, snap)) energy += 9;
    const to = this.shot.onStage && !this.docked ? 0 : 1;
    if (to !== this.em) { this.em = snap ? to : clamp(this.em + (to ? d / 0.3 : -d / 0.22)); energy += 9; }
    if (!this.docked && !stopping && seg !== 'next') this.stood();
    // 号码跟着台子或报告走。飞到位之后贴住，台子变大得再快也不落后。
    const seated = this.digits[0].toAlpha > 0, stick = snap ? 1 : clamp((this.t - 700) / 400);
    if (seated) this.digits.forEach((p, i) => { const at = this.digitAt(i); if (at) Object.assign(p, { tx: at.x, ty: at.y, tr: at.r }); });
    if (seg === 'capture' && this.wave < 1.4) energy += 9;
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
    const loose = beads.filter((p) => p.free === 'fall'), falling = stopping && loose.length > 0;
    const n = d > 0.02 ? 3 : 2, h = d / n, pace = stopping ? 8 : seg === 'next' ? 12 : 8.5;
    for (let k = 0; k < n; k += 1) {
      for (const p of this.all) {
        if (p.free) continue;
        if (p.wait > 0) {
          p.wait -= h * 1000;
          continue;
        }
        const w = seg === 'search' ? 11 : 13;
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
    if (seg === 'wait' || seg === 'shiny') {
      // 飞上台子之后贴住它，台子变大得再快也不落后。
      const k = clamp((this.t - 450) / 450);
      T.x += (T.tx - T.x) * k; T.y += (T.ty - T.y) * k; T.r += (T.tr - T.r) * k;
    }
    if (seated && stick > 0) for (const p of this.digits) { p.x += (p.tx - p.x) * stick; p.y += (p.ty - p.y) * stick; p.r += (p.tr - p.r) * stick; }
    if (falling && this.t >= SETTLE) for (const p of loose) p.vx = p.vy = p.vr = 0;
    this.glow = snap ? 0 : Math.max(0, this.glow - d / 0.75);
    if (this.glow) energy += 9;
    const near = (rate: number) => (snap ? 1 : 1 - Math.exp(-d * rate));
    for (const p of this.all) {
      if (p.wait > 0) {
        energy += 9;
        continue;
      }
      const m = near(9);
      for (let k = 0; k < 3; k += 1) p.color[k] += (p.toColor[k] - p.color[k]) * m;
      if (p.free !== 'flow') p.alpha += (p.toAlpha - p.alpha) * near(10);
      p.ink += (p.toInk - p.ink) * near(12);
      p.calm += ((p.toColor === C.off || p.toColor === C.dim || p.toColor === C.ash ? 1 : 0) - p.calm) * m;
      if (!p.free && (p.alpha > 0.02 || p.toAlpha > 0)) energy += Math.abs(p.vx) + Math.abs(p.vy) + Math.abs(p.vr) + Math.abs(p.toAlpha - p.alpha) * 20 + Math.abs(p.toColor[0] - p.color[0]) + Math.abs(p.toInk - p.ink);
    }
    for (const c of this.caps) {
      const on = c.on && (c.show?.() ?? true), to = on ? 1 : 0;
      c.alpha = snap ? to : clamp(c.alpha + (on ? d / 0.25 : -d / 0.12));
      if (c.alpha !== to) energy += 9;
    }
    this.caps = this.caps.filter((c) => c.on || c.alpha > 0);
    const fade = (v: number, on: boolean, ms: number) => {
      const to = on ? 1 : 0, next = snap ? to : clamp(v + (on ? (d * 1000) / ms : (-d * 1000) / 300));
      if (next !== to) energy += 9;
      return next;
    };
    this.thread = fade(this.thread, seated && this.t > 560, 260);
    this.sun = fade(this.sun, seg === 'stopShiny' && this.burst, 650);
    this.guard = fade(this.guard, seg === 'stopGuard', 600);
    this.broken = fade(this.broken, seg === 'stopError', 500);
    // 亮色铺过文字之后再换字色，早了会在深底上出现深字。
    if (stopping) this.hooks.ink((this.sun > 0.42 && this.sunny === SUN.yellow) || this.guard > 0.5, (this.sun > 0.42 && this.sunny === SUN.violet) || this.broken > 0.42);
    if (snap) return false;
    const looping = ['seed', 'seedout', 'search', 'ocr', 'next'].includes(seg) || (falling && this.t < SETTLE + 100) || (seg === 'stopShiny' && !this.burst);
    return looping || energy > 1.2 || Math.abs(T.vx) + Math.abs(T.vy) + Math.abs(T.vr) > 0.6;
  }

  /** 过帧时的珠流：九排错开，从右往左走，两端淡出。 */
  private stream(d: number, snap: boolean) {
    const b = this.field, w = Math.max(60, this.area.w), p = w / FLOW_COLS;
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

  /** 停机时有重量的珠子：互相碰撞，落到窗口底部。 */
  private collide(all: Bead[], h: number) {
    const floor = this.stage.h - 6, right = this.stage.w - 4;
    for (const p of all) if (p.wait > 0) p.wait -= h * 1000;
    const list = all.filter((p) => p.wait <= 0);
    for (const p of list) {
      p.vy += 1500 * h;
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
  /** 精灵球：上半是这颗的颜色，下半是白的。带字的转过来露出背面，腰带压低，字写在上面。 */
  private orb(p: Bead) {
    const { g } = this, { x, y, r, color, alpha } = p;
    if (alpha < 0.01 || r < 0.4) return;
    const low = mix(isLight(C.bg) ? PALE : C.white, mix(color, C.white, 0.3), p.calm), belt = mix([34, 26, 66], mix(color, [0, 0, 0], 0.45), p.calm), cut = p.label && p.ink > 0.02 ? 0.62 : 0, a = Math.asin(cut);
    g.save();
    g.globalAlpha = alpha;
    g.translate(x, y);
    g.fillStyle = css(low);
    g.beginPath(); g.arc(0, 0, r, 0, 7); g.fill();
    g.fillStyle = css(color);
    g.beginPath(); g.arc(0, 0, r, Math.PI - a, Math.PI * 2 + a); g.closePath(); g.fill();
    if (r > 2.6) {
      const half = Math.cos(a) * r, t = Math.max(0.9, r * 0.15);
      g.fillStyle = css(belt);
      g.fillRect(-half, cut * r - t / 2, half * 2, t);
      if (!cut) {
        g.beginPath(); g.arc(0, 0, r * 0.35, 0, 7); g.fill();
        g.fillStyle = css(low);
        g.beginPath(); g.arc(0, 0, r * 0.2, 0, 7); g.fill();
      }
      if (r > 7) { g.fillStyle = 'rgba(255, 255, 255, 0.36)'; g.beginPath(); g.ellipse(-r * 0.36, -r * 0.55, r * 0.24, r * 0.12, -0.55, 0, 7); g.fill(); }
    }
    g.restore();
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
    if (this.guard > 0) {
      this.circle(T.x, T.y, ease(this.guard) * far, '#ffb21f');
      this.circle(T.x, T.y, T.r * 1.35 * back(this.guard), '#ffc95c');
    }
    if (this.sun > 0) {
      this.circle(T.x, T.y, ease(this.sun) * far, this.sunny.bg);
      this.circle(T.x, T.y, T.r * 1.35 * back(clamp(this.sun * 1.2)), this.sunny.halo);
    }
    if (this.stand) this.crumble(this.stand);
    // 金色球还在球堆里时压在最上面，站上台子以后反过来，判闪的几颗排在台子前面。
    const over = ['pick', 'flow', 'slot', 'off'].includes(this.shot.mode);
    if (!over) this.shot.draw(g, TONES, () => this.drawTarget());
    for (let i = 0; i < BEADS; i += 1) this.face(this.beads[BEADS - 1 - i]);
    if (over) this.shot.draw(g, TONES, () => { if (this.bare || T.r > 1) this.drawTarget(); });
    for (const c of this.caps) {
      g.globalAlpha = c.alpha;
      g.fillStyle = css(c.color);
      g.font = `500 ${this.small ? 13 : this.stage.w > 720 ? 18 : 15}px MiSans, sans-serif`;
      g.textAlign = c.side ?? 'center';
      g.fillText(typeof c.text === 'string' ? c.text : c.text(), c.x(), typeof c.y === 'number' ? c.y : c.y());
    }
    g.textAlign = 'center';
    g.globalAlpha = 1;
  }
  /** 一颗球和写在上面的字。 */
  private face(p: Bead) {
    const { g } = this;
    this.orb(p);
    if (p.ink < 0.02 || !p.label || p.r <= 5) return;
    g.globalAlpha = clamp(p.ink * p.alpha);
    g.fillStyle = css(p.toColor === C.off ? C.text : C.ink);
    const size = p.label.length > 1 ? Math.min(p.r * 0.7, (p.r * 3) / p.label.length) : p.r * 1.18;
    g.font = `500 ${size.toFixed(1)}px MiSans, sans-serif`;
    g.fillText(p.label, p.x, p.y - p.r * 0.08);
    g.globalAlpha = 1;
  }
  /** 目标号码：线从球后面穿过，两头各露出一截。 */
  private drawNumber() {
    const { g, digits } = this, a = digits[0], b = digits[5], over = (a.r * 24) / 47;
    if (this.thread > 0.01 && a.r > 2) {
      g.globalAlpha = this.thread * a.alpha;
      g.strokeStyle = css(C.off); g.lineWidth = a.r * 0.21; g.lineCap = 'round';
      const mid = (a.x + b.x) / 2, half = ((b.x - a.x) / 2 + a.r + over) * ease(this.thread);
      g.beginPath(); g.moveTo(mid - half, a.y); g.lineTo(mid + half, b.y); g.stroke();
      g.globalAlpha = 1;
    }
    for (const p of digits) this.face(p);
  }
  /** 配置页的台子散成一团球：外面几层先收，数字先走。 */
  private crumble(s: Stand) {
    const f = this.standT / 0.62, k = (i: number) => 1 - ease(clamp(f * 1.5 - (3 - i) * 0.13)), y = s.y.map((v, i) => v + (1 - k(i)) * 14);
    drawStand(this.g, TONES, { ...s, y, rx: s.rx.map((v, i) => Math.max(0.1, v * k(i))), wall: s.wall.map((v, i) => v * k(i)) }, { alpha: clamp((1 - f) * 3), text: clamp(1 - f * 5) });
  }

  /** 目标身后的精灵球印记，和底色同一色系。站上台子时没有。 */
  private behind() {
    const T = this.target, dark = ease(this.broken), born = this.born * this.em;
    if (this.sun || this.guard || born <= 0) return;
    drawMark(this.g, T.x, T.y, T.r * 1.19 * born, mix(C.off, C.ash, dark * 0.8), mix(mix(C.off, C.bg, 0.45), C.ash, dark * 0.5), clamp(born * 1.5));
  }

  private drawTarget() {
    if (this.bare) return this.drawNumber();
    const { g, target: T } = this, { y } = T, dark = ease(this.broken);
    this.behind();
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
      paint(this.art, 1 - 0.55 * dark);
      paint(this.shiny, clamp(this.glow));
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
