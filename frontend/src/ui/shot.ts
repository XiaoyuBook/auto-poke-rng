import type { Box } from './bead-model';
import { fmtInt } from '../lib/format';
import { back, clamp, css, ease, isLight, lerp, mix, slide, type RGB, type Theme } from './paint';
import { drawPokeball } from './pokeball';
import { drawBead, drawStand, plan, RIM, type Stand } from './stage-art';

/**
 * 一颗金色的球从选中演到落地。等待触发时前面的球一帧滚走一颗，轮到它就出手；
 * 飞行时一个圈是一帧，上升段是闪帧，下落段是 delay，飞到头正好是目标帧。
 * 反查出实测 delay 后，它落在台子对应的那一层，早了在左、晚了在右。
 * 只负责画；坐标以运行页左上角为原点，单位 CSS 像素，时间单位秒。
 */
type G = CanvasRenderingContext2D;
const WHITE: RGB = [255, 255, 255], BLACK: RGB = [0, 0, 0], NAVY: RGB = [28, 22, 54];
/** 等待时台子在远处，是落地时的几分之一。 */
const FAR = 0.44, FAR_SMALL = 0.62;
/** 队伍里看得见多少颗，飞行时看得见前面多少个圈。 */
const QUEUE = 10.4, RINGS = 13;

export interface ShotState { cur: number; trigger: number; target: number; flash: number; delay: number }
type Mode = 'off' | 'pick' | 'flow' | 'aim' | 'launch' | 'hit' | 'hover' | 'land' | 'slot';
/** 后端不报还剩几帧时，从出手飞到台子上方用几秒。 */
const LAUNCH = 1.9;

export class Shot {
  mode: Mode = 'off';
  /** 主角那颗球。 */
  readonly ball = { x: 0, y: 0, r: 0, turn: 0 };
  private from = { x: 0, y: 0, r: 0 };
  private to = { x: 0, y: 0, r: 0 };
  private mt = 9;
  private t = 0;
  private box: Box = { x: 0, y: 0, w: 1, h: 1 };
  private s: ShotState = { cur: 0, trigger: 0, target: 0, flash: 0, delay: 0 };
  private pos = 0;
  private v = 0;
  /** 台子在不在场，和淡入淡出的进度。 */
  private staged = false;
  private show = 0;
  /** 出手的队伍还在不在。 */
  private rail = 0;
  private hitAt = 9;
  private past: number[] = [];
  private diff?: number;
  private shape = { w: 1, h: 1 };
  /** 等待时离出手还差几帧开始亮出前面的圈。 */
  private near = 0;

  /** 台子上不标每一层差几帧：自动 TID 不反查实测值，标出来没有意义。 */
  plain = false;
  /** 台子下面给说明文字留的高度。 */
  foot = 30;
  place(box: Box, small: boolean) { this.box = box; this.foot = small ? 18 : 30; this.far = small ? FAR_SMALL : FAR; }
  private far = FAR;
  /** 现在走到第几帧，和台子放大到了几成。 */
  get now() { return this.pos; }
  get zoom() { return this.here.k; }
  /** 精灵立绘的宽高占长边的比例，用来让脚落在台面上。 */
  fit(w: number, h: number) { const m = Math.max(w, h, 1); this.shape = { w: w / m, h: h / m }; }
  get live() { return this.mode !== 'off' || this.show > 0; }
  /** 台子在场时精灵站在上面，不再画身后的印记。 */
  get onStage() { return this.staged; }
  get landed() { return this.mode === 'land'; }
  get fell() { return this.mode === 'land' && this.mt > 0.5; }

  private go(mode: Mode) { Object.assign(this.from, { x: this.ball.x, y: this.ball.y, r: this.ball.r }); this.mode = mode; this.mt = 0; }
  get big() { return Math.min(this.box.h * 0.085, this.box.w * 0.075, 34); }

  /** 搜索选中的那颗，从原来的位置长大。 */
  pick(x: number, y: number, r: number) { Object.assign(this.ball, { x, y, r, turn: 0 }); this.to = { x, y, r: this.big * 1.25 }; this.staged = false; this.go('pick'); }
  move(x: number, y: number) { Object.assign(this.ball, { x, y }); }
  /** 过帧的球变成出手的队伍时各自去哪。 */
  lineUp(i: number) { const q = this.queue((i * 7) % 11); return { x: q.x, y: q.y }; }
  /** 过帧：停在队尾，前面的球流走。返回球流能用到的右边界。 */
  flow(): number {
    const b = this.box, r = this.big * 1.25;
    this.to = { x: b.x + b.w - r * 1.35, y: b.y + b.h / 2, r };
    if (this.mode === 'off') Object.assign(this.ball, { x: this.to.x, y: this.to.y, r: 0 });
    if (this.mode !== 'flow') this.go('flow');
    this.staged = false;
    return this.to.x - r * 1.35;
  }
  /** 等待和飞行。`again` 表示只换了数字。 */
  aim(s: ShotState, past: number[], again: boolean) {
    this.s = s;
    this.past = past;
    this.staged = true;
    if (this.mode === 'aim' && again) return;
    this.diff = undefined;
    this.pos = s.cur; this.v = 0;
    const p = this.at(0, s.cur - s.trigger);
    if (this.mode === 'off') Object.assign(this.ball, p);
    this.go('aim');
  }
  set(s: ShotState) { this.s = s; }
  /** 脚本已经启动，但后端不报还剩几帧：飞到台子上方绕着圈等结果，不落下来，免得看成已经命中。 */
  launch(s: ShotState) {
    this.s = s; this.past = []; this.staged = true; this.diff = undefined;
    if (this.mode === 'launch' || this.mode === 'hover') return;
    if (this.mode === 'off') { this.hover(s, []); return; }
    this.pos = Math.min(this.pos, s.trigger); this.v = 0;
    this.go('launch');
  }
  /** 到达目标帧：球落在台子正中，弹开。 */
  hit(s: ShotState, past: number[]) {
    this.s = s; this.past = past; this.staged = true; this.diff = undefined;
    if (this.mode === 'hit') return;
    if (this.mode === 'off') this.show = 1; else this.hitAt = 0;
    this.pos = Math.max(this.pos, s.target); this.v = 0;
    this.go('hit');
  }
  /** 反查还没结果：球绕着目标飞，影子扫过每一层。 */
  hover(s: ShotState, past: number[]) {
    this.s = s; this.past = past; this.staged = true;
    if (this.mode === 'hover' || this.mode === 'land') return;
    this.diff = undefined;
    if (this.mode === 'off') this.show = 1;
    this.pos = s.target;
    this.circle(true);
  }
  /** 开始绕圈。`fresh` 时在圈上冒出来，否则从现在的位置接过去。 */
  private circle(fresh: boolean) {
    this.t = 0;
    const p = this.orbit(0);
    if (fresh) Object.assign(this.ball, { x: p.x, y: p.y, r: 0 });
    this.go('hover');
  }
  /** 查出来差几帧，落到那一层。 */
  land(diff: number) {
    if (this.mode === 'land') return;
    this.diff = diff;
    if (this.mode !== 'hover') Object.assign(this.ball, this.orbit(0));
    this.go('land');
  }
  /** 收进底部那一排，台子沉下去。 */
  leave(slot: { x: number; y: number; r: number } | null) {
    this.staged = false;
    if (!slot || this.mode !== 'land') { this.go('off'); return; }
    this.to = slot;
    this.go('slot');
  }
  hide() { this.staged = false; if (this.mode !== 'off') this.go('off'); }

  // ───────── 远近 ─────────
  private get total() { return Math.max(1, this.s.target - this.s.trigger); }
  /** 落地时的台子。`diffs` 里有以前几轮，这一轮的排在最后。 */
  private get full() {
    const b = this.box, list = this.past.slice(-24), now = this.diff === undefined ? [] : [clamp(this.diff, -3, 3)];
    // 区域又扁又宽时台子跟着收窄，不然目标只剩很小一只。
    const h = b.h - this.foot, w = Math.min(b.w, h * 1.9), off = (b.w - w) / 2, p = plan(w, h, [...list.filter((d) => Math.abs(d) <= 3), ...now]);
    return off ? { ...p, cx: p.cx + off, spots: p.spots.map((q) => ({ ...q, x: q.x + off })) } : p;
  }
  /** 球离地多高（像素）：先升到最高，再越落越快。`u` 是出手后的帧数。 */
  private height(u: number) {
    const n = this.total, up = Math.min(n * 0.6, Math.max(this.s.flash, Math.min(8, n * 0.12))), top = this.box.h * 1.05;
    if (u <= 0 || u >= n) return 0;
    return u < up ? top * Math.sin((u / up) * Math.PI * 0.5) : top * (1 - ((u - up) / (n - up)) ** 1.7);
  }
  private get u() { return this.pos - this.s.trigger; }
  /** 台子现在的位置、大小和倾斜。越接近目标帧越大，最后停成配置页那个样子。 */
  private get here() {
    const b = this.box, p = this.full, n = this.total, u = clamp(this.u, 0, n), d = (rem: number) => Math.log(1 + rem / 18);
    const k = 1 / (1 + ((1 / this.far - 1) * d(n - u)) / d(n)), m = (k - this.far) / (1 - this.far), h = this.height(u);
    const x = lerp(b.x + b.w * 0.64, b.x + p.cx, m), y = lerp(b.y + b.h * 0.36, b.y + p.y[0], m) + h * 0.65 * k * (1 - m), tilt = lerp(0.27, p.tilt, m) + (0.17 * h) / (b.h * 1.05);
    const ys = [y]; for (let i = 0; i < 3; i += 1) ys.push(ys[i] + p.wall[i] * k);
    return { p, k, m, x, y, stand: { x, y: ys, rx: RIM.map((v) => v * p.rx * k), wall: p.wall.map((v) => v * k), band: p.band * k, tilt, delay: this.s.delay } };
  }
  /** 台子上目标精灵的位置：长边多长，脚踩在哪。 */
  hero() {
    const b = this.box, { p, k, x, y } = this.here, size = Math.min((b.w * 0.84) / this.shape.w, (p.y[0] - 8) / this.shape.h, 440) * k, tall = size * this.shape.h;
    return { x, y: y + p.rx * 0.03 * k - tall / 2, size, tall, k };
  }
  /** 台面正中在哪、台子缩到了几成。号码按它摆在台子上方。 */
  perch() { const { p, k, x, y } = this.here; return { x, y, k, room: p.y[0] }; }
  /** 出手位置，没算升高。 */
  private get pad() { const b = this.box; return { x: b.x + b.w * 0.27, y: b.y + b.h * 0.8 }; }
  /** 第 `e` 帧之后的那个点在哪，`u` 是现在出手了多少帧。`e` 为 0 就是球自己。 */
  private at(e: number, u: number) {
    const n = this.total, w = clamp(u, 0, n), { p, x, y, k } = this.here, a = this.pad, off = clamp(w / 3), end = ease(clamp(1 - (n - w) / 11)) ** 1.4;
    // 出手后往中间靠一点；最后十来帧飞离镜头，落到台面上。
    const land = { x, y: y + p.rx * 0.2 * p.tilt * k }, bx = lerp(lerp(a.x, this.box.x + this.box.w * 0.36, ease(off)), land.x, end), by = lerp(lerp(a.y, this.box.y + this.box.h * 0.74, ease(off)), land.y, end);
    const s = e >= 0 ? 1 / (1 + e * 0.26) : 1 / Math.max(0.35, 1 + e * 0.5), cam = this.height(w) * 0.65;
    return { x: lerp(land.x, bx, s), y: lerp(land.y, by, s) - (this.height(Math.min(n, w + e)) - cam) * s * (1 - end), r: lerp(this.big, p.rx * 0.075, end) * s, s, end };
  }
  /** 队伍里离出手还有 `k` 帧的位置。 */
  private queue(k: number) {
    const b = this.box, a = this.pad, s = k >= 0 ? 1 / (1 + k * 0.13) : 1;
    const x = k >= 0 ? lerp(b.x + b.w * 1.5, a.x, s) : a.x + k * this.big * 2.5, y = k >= 0 ? lerp(b.y + b.h * 0.4, a.y, s) : a.y + k * k * this.big * 1.8;
    return { x, y, s, r: this.big * s };
  }
  private orbit(t: number) {
    const { p, x, y } = this.here, a = Math.PI * 0.5 + t * 2.1, hh = this.hero().tall;
    return { x: x + Math.cos(a) * p.rx * 0.74, y: y - hh * 0.42 + Math.sin(a) * p.rx * 0.74 * p.tilt - Math.sin(t * 3.1) * 5, r: p.rx * 0.085 * (1 + Math.sin(a) * 0.14), z: Math.sin(a), a };
  }

  // ───────── 推进 ─────────
  step(d: number, snap: boolean): boolean {
    if (!this.live) return false;
    this.t += d;
    this.mt += snap ? 9 : d;
    this.hitAt += snap ? 9 : d;
    this.show = slide(this.show, this.staged ? 1 : 0, d, this.staged ? 0.4 : 0.3, snap);
    const s = this.s, gap = s.cur - this.pos;
    if (this.mode === 'aim') {
      if (snap || Math.abs(gap) > 60) { this.pos = s.cur; this.v = 0; } else {
        const n = d > 0.02 ? 3 : 2, h = d / n, w = this.u > 0 ? 11 : 9;
        for (let i = 0; i < n; i += 1) { this.v += ((s.cur - this.pos) * w * w - 2 * w * this.v) * h; this.pos += this.v * h; }
      }
      if (Math.abs(s.cur - this.pos) < 0.004 && Math.abs(this.v) < 0.02) { this.pos = s.cur; this.v = 0; }
    }
    if (this.mode === 'launch') {
      // 慢慢离手，越飞越快；最后一帧不走完，停在台子前面再绕上去。
      this.pos = lerp(s.trigger, s.target, clamp(this.mt / LAUNCH) ** 1.5);
      if (snap || this.mt >= LAUNCH) { this.pos = s.target; this.circle(snap); }
    }
    const left = s.trigger - this.pos, going = this.mode === 'aim' || this.mode === 'launch';
    this.rail = slide(this.rail, going && this.u < 5 ? 1 : 0, d, 0.35, snap);
    this.near = slide(this.near, going && left < 6 ? 1 : 0, d, 0.7, snap);
    const o = this.ball, blend = (to: { x: number; y: number; r: number }, sec: number, hop = 0) => {
      const f = clamp(this.mt / sec), e = 1 - (1 - f) ** 3;
      o.x = lerp(this.from.x, to.x, e); o.y = lerp(this.from.y, to.y, e) - Math.sin(f * Math.PI) * hop; o.r = lerp(this.from.r, to.r, e);
      return f < 1;
    };
    let live = this.show > 0 && this.show < 1;
    if (this.mode === 'pick') { const f = clamp(this.mt / 0.42); o.r = lerp(this.from.r, this.to.r, back(f)); live = f < 1; }
    else if (this.mode === 'flow') { live = blend(this.to, 0.5, 26); o.turn -= snap ? 0 : d * 3.4; }
    else if (going) {
      const q = this.u <= 0 ? this.queue(Math.min(QUEUE, Math.max(0, left))) : this.at(0, this.u), was = o.x;
      live = blend(q, 0.55) || this.v !== 0 || (this.near > 0 && this.near < 1) || (this.rail > 0 && this.rail < 1);
      // 滚着往前，出手后飞转，快落地时慢下来。
      if (!snap) o.turn += this.u <= 0 ? (o.x - was) / Math.max(6, o.r) : d * lerp(8.5, 3, this.at(0, this.u).end);
    } else if (this.mode === 'hit') { o.y -= d * 260; o.r = this.big * 0.4 * (1 - clamp(this.mt / 0.12)); live = this.mt < 0.2 || this.hitAt < 0.8; }
    else if (this.mode === 'hover') { blend(this.orbit(this.t), 0.45); if (!this.from.r) o.r = this.orbit(this.t).r * back(clamp(this.mt / 0.4)); o.turn += snap ? 0 : d * 4; live = true; }
    else if (this.mode === 'land') {
      const q = this.spot, f = clamp(this.mt / 0.52), g1 = clamp((this.mt - 0.52) / 0.28), g2 = clamp((this.mt - 0.8) / 0.18);
      o.x = lerp(this.from.x, q.x, ease(f)); o.y = lerp(this.from.y, q.y, f ** 2.2) - Math.sin(f * Math.PI) * 34 * (1 - f) - Math.sin(g1 * Math.PI) * 24 - Math.sin(g2 * Math.PI) * 8;
      o.r = lerp(this.from.r, q.r * 1.35, f);
      if (!snap) o.turn = lerp(o.turn % (Math.PI * 2), q.tilt, f < 1 ? d * 3 : 0.2);
      live = this.mt < 1.6;
    } else if (this.mode === 'slot') { if (!blend(this.to, 0.42, 40)) this.mode = 'off'; o.turn += d * 9; live = true; }
    return !snap && (live || this.mt < 0.7 || this.hitAt < 0.8 || (this.show > 0 && this.show < 1));
  }
  /** 这一轮落在台面上的位置。 */
  private get spot() { const { p } = this.here, q = p.spots.at(-1)!, b = this.box; return { x: b.x + q.x, y: b.y + q.y, r: q.r, z: q.z, tilt: (q.tilt * Math.PI) / 180 }; }
  /** 判闪的几颗球排在台子最外一层的正前面。 */
  front(i: number, n: number) {
    const { p, x, stand } = this.here, a = Math.PI * (n > 1 ? lerp(0.8, 0.2, i / (n - 1)) : 0.5), r = Math.min(p.rx * 0.082, (p.rx * 1.9) / n / 2.2);
    return { x: x + Math.cos(a) * p.rx * 0.93, y: stand.y[3] + Math.sin(a) * p.rx * 0.93 * p.tilt - r * 0.6, r };
  }

  // ───────── 画 ─────────
  /** `target` 画目标精灵，夹在台子后排和前排的球中间。 */
  draw(g: G, c: Theme, target: () => void) {
    if (!this.live) return target();
    const { p, k, x, y, stand } = this.here, b = this.box, low: RGB = isLight(c.bg) ? [214, 220, 240] : WHITE, o = this.ball, sink = (1 - this.show) * (this.staged ? 26 : 50);
    const diff = this.diff === undefined ? undefined : clamp(this.diff, -3, 3), fell = this.mode === 'land' ? clamp((this.mt - 0.5) / 0.12) : 0;
    const past = p.spots.slice(0, p.spots.length - (this.diff === undefined ? 0 : 1)), spots = (behind: boolean, tier?: number) => {
      for (const q of past) if (q.z < 0.02 === behind && (tier === undefined || Math.abs(q.d) === tier)) drawBead(g, x + (b.x + q.x - x) * (k === 1 ? 1 : k), y + (b.y + q.y - (b.y + p.y[0])) * k, q.r * k, q.d ? c.past : mix(c.past, c.gold, 0.55), (q.tilt * Math.PI) / 180, low);
    };
    const fence = () => { g.save(); g.beginPath(); g.rect(b.x - 60, b.y - 90, b.w + 120, b.h + 94); g.clip(); };
    const mine = () => {
      if (o.r < 0.8 || this.mode === 'off') return;
      drawPokeball(g, o.x, o.y, o.r, { tilt: o.turn, top: c.gold });
    };
    const behind = (this.mode === 'hover' && this.orbit(this.t).z < 0) || (this.mode === 'land' && this.mt > 0.3 && this.spot.z < 0);
    if (this.show > 0.01) {
      const wave = (i: number) => Math.sin(clamp((this.hitAt - i * 0.075) / 0.34) * Math.PI) * 0.85;
      g.save(); g.translate(0, sink);
      drawStand(g, c, stand, { alpha: this.show, text: this.plain ? 0 : clamp((k - 0.62) / 0.2), mark: fell > 0.5 ? this.s.delay + diff! : undefined, hot: (i) => Math.max(wave(i), fell && Math.abs(diff!) === i ? fell * (i ? 0.38 : 0.3) : 0), after: (i) => { if (this.show > 0.6) spots(true, i); } });
      if (this.mode === 'hover' || (this.mode === 'land' && this.mt < 0.5)) this.shadow(g, stand, o.x, this.mode === 'hover' ? this.orbit(this.t).a : 0);
      g.restore();
    }
    if (behind) mine();
    target();
    if (this.show > 0.6 && this.staged) spots(false);
    if (this.mode === 'aim' || this.mode === 'launch' || this.rail > 0) {
      fence();
      if (this.near > 0 || this.u > 0) this.rings(g, c, true);
      if (this.rail > 0) this.ramp(g, c, low);
      if (!behind) mine();
      if (this.u > 0) this.rings(g, c, false);
      g.restore();
    } else if (!behind) mine();
  }
  /** 球绕飞时投在台面上的影子，落到哪一层就在哪一层的高度。 */
  private shadow(g: G, stand: Omit<Stand, 'balls'>, ox: number, a: number) {
    const rx = stand.rx[3] * 0.73, y = stand.y[2] + (this.mode === 'hover' ? Math.sin(a) * rx * stand.tilt : 0);
    g.fillStyle = css(BLACK, 0.22); g.beginPath(); g.ellipse(ox, y, this.ball.r * 0.95, this.ball.r * 0.36, 0, 0, 7); g.fill();
  }
  /** 飞行要穿过的圈，一个一帧：橙红是闪帧，薄荷绿是 delay。`ahead` 画还没到的，否则画刚穿过的。 */
  private rings(g: G, c: Theme, ahead: boolean) {
    const n = this.total, u = Math.max(0, this.u), R = this.big * 2.05, list: Array<[number, number]> = [];
    if (ahead) for (let i = Math.min(n, Math.floor(u + RINGS)); i > u; i -= 1) list.push([i, i - u]);
    else for (let i = Math.floor(u); i > Math.max(0, u - 1.1); i -= 1) list.push([i, i - u]);
    for (const [i, e] of list) {
      const q = this.at(e, u), tone = i <= this.s.flash ? c.coral : c.mint, pop = this.u > 0 ? 1 : back(clamp(this.near * 2.2 - e * 0.09));
      const a = (ahead ? clamp((RINGS - e) / 5) : clamp(1 + e / 0.72) * 0.7) * clamp(pop * 1.4) * (1 - q.end * 0.75), r = R * q.s * pop * (1 - q.end * 0.6), w = Math.max(1.2, R * 0.115 * q.s);
      if (a < 0.02 || r < 1) continue;
      g.lineWidth = w;
      g.globalAlpha = a;
      g.strokeStyle = css(mix(tone, c.bg, 0.42)); g.beginPath(); g.ellipse(q.x + w * 0.5, q.y + w * 0.7, r, r, 0, 0, 7); g.stroke();
      g.strokeStyle = css(mix(c.bg, tone, clamp(1.15 - e * 0.045))); g.beginPath(); g.ellipse(q.x, q.y, r, r, 0, 0, 7); g.stroke();
    }
    g.globalAlpha = 1;
  }
  /** 出手的队伍：前面每颗是一帧，走过一帧滚下去一颗。 */
  private ramp(g: G, c: Theme, low: RGB) {
    const s = this.s, u = this.u, R = this.big, drop = Math.max(0, this.height(Math.max(0, u))) * 0.65 + (1 - this.rail) * R * 2, left = s.trigger - this.pos, pale = isLight(c.bg);
    g.save(); g.translate(0, drop); g.globalAlpha = this.rail;
    // 滚道：上沿和下沿各走一遍，左端是出手的圆台。
    const top = pale ? c.off : mix(c.off, c.bg, 0.1), side = pale ? mix(top, [43, 58, 140], 0.14) : mix(top, [10, 8, 50], 0.34), pts = Array.from({ length: 15 }, (_, i) => this.queue(i * 0.9));
    const strip = (dy: number, color: RGB) => {
      g.fillStyle = css(color); g.beginPath();
      pts.forEach((q, i) => (i ? g.lineTo(q.x, q.y + q.r * 0.52 + dy * q.s) : g.moveTo(q.x, q.y + q.r * 0.52 + dy)));
      for (const q of [...pts].reverse()) g.lineTo(q.x, q.y + q.r * 1.42 + dy * q.s);
      g.closePath(); g.fill();
      const a = pts[0]; g.beginPath(); g.ellipse(a.x, a.y + a.r * 0.97 + dy, R * 1.5, R * 0.62, 0, 0, 7); g.fill();
    };
    strip(R * 0.42, side); strip(0, top);
    const hot = clamp(1 - left / 4), a = pts[0];
    g.fillStyle = css(mix(top, c.gold, hot * 0.9)); g.beginPath(); g.ellipse(a.x, a.y + a.r * 0.97, R * 1.12, R * 0.44, 0, 0, 7); g.fill();
    const gold = Math.min(QUEUE, Math.max(0, left)), say = (text: string, q: { x: number; y: number; s: number; r: number }, color: RGB, dy: number, size: number, alpha: number) => { g.globalAlpha = this.rail * alpha; g.fillStyle = css(color); g.font = `500 ${size.toFixed(1)}px MiSans, sans-serif`; g.textAlign = 'center'; g.textBaseline = 'middle'; g.fillText(text, q.x, q.y + dy); g.globalAlpha = this.rail; };
    for (let f = Math.min(s.trigger - 1, Math.ceil(this.pos + gold - 0.5)); f > this.pos - 1.2; f -= 1) {
      const e = f - this.pos;
      if (e > gold - 0.55) continue;
      const q = this.queue(e), fade = clamp(1 + e * 1.06);
      if (fade < 0.02) continue;
      g.globalAlpha = this.rail * fade;
      g.fillStyle = css(BLACK, 0.2); g.beginPath(); g.ellipse(q.x, q.y + q.r * 0.94, q.r * 0.86, q.r * 0.26, 0, 0, 7); if (e > -0.3) g.fill();
      drawBead(g, q.x, q.y, q.r, c.lit, (q.x - a.x) / Math.max(5, q.r) - e * 1.6, low);
      if (q.s <= 0.55 || e <= -0.4) continue;
      const no = fmtInt(f), size = Math.max(10, R * 0.5 * q.s);
      g.font = `500 ${size.toFixed(1)}px MiSans, sans-serif`;
      // 帧号位数多、窗口又小时写不下，只留近处的，不叠在一起。
      if (e < 0.6 || g.measureText(no).width * 1.08 + 4 < q.x - this.queue(e - 1).x) say(no, q, c.text, q.r * 1.62, size, clamp((q.s - 0.55) / 0.12) * clamp(1 + e * 2.4));
    }
    if (u <= 0) {
      const q = this.queue(gold);
      g.globalAlpha = this.rail; g.fillStyle = css(BLACK, 0.2); g.beginPath(); g.ellipse(q.x, q.y + q.r * 0.94, q.r * 0.86, q.r * 0.26, 0, 0, 7); g.fill();
      const size = Math.max(12, R * 0.52);
      say('启动', { ...q, x: Math.min(q.x, this.box.x + this.box.w - size * 1.3) }, isLight(c.bg) ? mix(c.gold, NAVY, 0.45) : c.gold, -q.r * 1.05 - size * 0.75, size, clamp(this.mt * 3 - 1) * clamp((left - 1.1) / 0.7));
    }
    g.restore();
    g.globalAlpha = 1;
  }
}
