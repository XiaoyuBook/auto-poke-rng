import { Component, createRef, type ReactNode } from 'react';

/** 一步在换步前的样子，坐标都相对这一步自己的左上角，单位 CSS 像素。 */
interface Shot { height: number; body: DOMRect; title?: { x: number; y: number; size: number; text: string }; dotY: number; bg: string; shadow: string; fill: number; value: string; done: boolean; content?: HTMLElement; ghost?: HTMLElement }
interface Snapshot { shots?: Shot[]; heights?: number[]; watching?: boolean }

/** 内容自然撑开的高度，不受正在播放的高度动画影响。 */
function natural(li: Element) {
  const body = part(li, '.step-b')!;
  const inner = [...body.children].filter((el) => !el.classList.contains('step-ghost')).map((el) => el.getBoundingClientRect().bottom);
  return Math.max(0, ...inner) - body.getBoundingClientRect().top;
}

/** 起步轻、收尾长，卡片像被推到位后慢慢停住。 */
const EASE = 'cubic-bezier(0.32, 0.72, 0, 1)';
const MOVE = 580;
/** 高度变化期间裁掉多出的内容。四周留一点余量，标题先于高度移动时不会被切掉。 */
const clip = { overflow: 'clip', overflowClipMargin: '3px', borderRadius: '14px' };
/** 一步在滚动区里露出多少像素才算玩家正看着它（要高过固定的页首）。 */
const PEEK = 120;

const part = (li: Element, name: string) => li.querySelector<HTMLElement>(name);
function titleOf(li: Element, origin: DOMRect): Shot['title'] {
  const el = part(li, '.step-open h2') ?? part(li, '.step-l');
  if (!el) return undefined;
  const box = el.getBoundingClientRect();
  return { x: box.left - origin.left, y: box.top + box.height / 2 - origin.top, size: parseFloat(getComputedStyle(el).fontSize) || 13, text: el.textContent ?? '' };
}
function shoot(li: Element): Shot {
  const origin = li.getBoundingClientRect();
  const body = part(li, '.step-b')!;
  const box = body.getBoundingClientRect();
  return {
    height: box.height, body: box, title: titleOf(li, origin), dotY: part(li, '.step-dot')!.getBoundingClientRect().top - origin.top,
    bg: getComputedStyle(body).backgroundColor, shadow: getComputedStyle(body).boxShadow, fill: parseFloat(part(li, '.step-fill')?.style.height ?? '') || 0, value: part(li, '.step-v')?.textContent ?? '', done: li.classList.contains('done'),
    content: part(li, '.step-open') ?? undefined,
  };
}
/** 换下来的内容留一份影子用于淡出，去掉测试与讲解定位标记，读屏和点击都碰不到。 */
function ghostOf(content: HTMLElement, width: number) {
  const ghost = content.cloneNode(true) as HTMLElement;
  for (const el of [ghost, ...ghost.querySelectorAll('*')]) for (const name of ['id', 'data-testid', 'data-tour', 'role', 'aria-live']) el.removeAttribute(name);
  ghost.className = 'step-ghost';
  ghost.setAttribute('aria-hidden', 'true');
  ghost.style.width = `${width}px`;
  return ghost;
}

/**
 * 流程的换步动画。`stage` 变化时，走完的一步收回成一行、标题缩回标签位置、连线流到下一步，下一步从那一行展开。
 * 只播放表现，不推迟也不改动真实状态：几个阶段连着到来时，从当前画面的位置接着走。
 * `--motion-scale` 为 0 或系统要求减少动效时直接到位，滚动跟随照常。
 */
export class FlowMotion extends Component<{ stage: string; current: number; stopped: boolean; children: ReactNode }> {
  private list = createRef<HTMLOListElement>();
  private running: Animation[] = [];
  /** 各步正在播放的高度动画，以及最近一次量到的自然高度。 */
  private growing = new Map<Element, Animation>();
  private targets: number[] = [];
  private ghosts: HTMLElement[] = [];
  private watch?: ResizeObserver;

  private step(i: number) { return this.list.current?.children[i] as HTMLElement | undefined; }
  private page() { return this.list.current?.closest('.live-page') ?? undefined; }
  private scale() {
    if (typeof document === 'undefined' || matchMedia('(prefers-reduced-motion: reduce)').matches) return 0;
    return Number(getComputedStyle(document.documentElement).getPropertyValue('--motion-scale')) || 0;
  }

  /** 收掉还没播完的动画和影子，布局回到真实状态。 */
  private settle = () => {
    this.running.forEach((a) => a.cancel());
    this.ghosts.forEach((el) => el.remove());
    this.running = []; this.ghosts = []; this.growing.clear();
    this.list.current?.style.removeProperty('min-height');
  };
  private heights() { return [...this.list.current!.children].map((li) => part(li, '.step-b')!.getBoundingClientRect().height); }
  /** 全部播完后收尾。期间又加了新动画时，由新的一批负责。 */
  private finish() {
    const batch = [...this.running];
    void Promise.allSettled(batch.map((a) => a.finished)).then(() => {
      if (this.running.length !== batch.length || this.running.some((a, i) => a !== batch[i])) return;
      this.settle();
      this.follow();
    });
  }
  /** 停机候选是另行读取的，读到后报告变高，再对齐一次。 */
  private follow() {
    this.watch?.disconnect();
    const now = this.step(this.props.current);
    if (!now || !this.props.stopped || typeof ResizeObserver === 'undefined') return;
    this.watch = new ResizeObserver(() => now.scrollIntoView({ block: 'nearest' }));
    this.watch.observe(now);
  }

  componentDidMount() {
    this.step(this.props.current)?.scrollIntoView({ block: 'nearest' });
    this.follow();
  }
  componentWillUnmount() { this.watch?.disconnect(); this.settle(); }

  getSnapshotBeforeUpdate(prev: FlowMotion['props']): Snapshot | null {
    const list = this.list.current;
    if (!list) return null;
    // 同一阶段里内容也会变高变矮（首份倒计时、锁定目标），只记当前高度。
    if (prev.stage === this.props.stage) return { heights: this.heights() };
    const page = this.page()?.getBoundingClientRect(), was = this.step(prev.current)?.getBoundingClientRect();
    // 玩家正看着当前一步时才跟到下一步，翻去看前几轮时不打断。停机总要带到报告处。
    // 同一步里换阶段不动滚动位置。
    const moved = prev.current !== this.props.current || prev.stopped !== this.props.stopped;
    const watching = moved && (this.props.stopped || !was || !page || (was.bottom > page.top + PEEK && was.top < page.bottom - PEEK));
    // 同一步换阶段时 React 会复用节点改写内容，影子要赶在改写之前留好。
    const shots = [...list.children].map((li) => { const shot = shoot(li); return { ...shot, ghost: shot.content && ghostOf(shot.content, shot.body.width) }; });
    return { shots, watching };
  }

  componentDidUpdate(_prev: FlowMotion['props'], _state: unknown, snap: Snapshot | null) {
    const list = this.list.current;
    if (!list || !snap) return;
    if (!snap.shots) { this.resize(snap.heights!); return; }
    const { shots } = snap;
    this.watch?.disconnect();
    this.settle();
    const page = this.page();
    const scrolled = page?.scrollTop ?? 0;
    if (snap.watching) this.step(this.props.current)?.scrollIntoView({ block: 'nearest' });
    const k = this.scale();
    if (!(k > 0) || typeof list.animate !== 'function') { this.follow(); return; }

    const steps = [...list.children] as HTMLElement[];
    const now = steps.map(shoot);
    this.targets = steps.map(natural);
    // 展开的一步从一行高开始长，先撑住最终高度，刚对齐的滚动位置才不会被浏览器收回去。
    list.style.minHeight = `${list.getBoundingClientRect().height}px`;
    const play = (el: Element, frames: Keyframe[], duration: number, delay = 0, { pseudoElement, easing = EASE }: { pseudoElement?: string; easing?: string } = {}) => {
      const a = el.animate(frames, { duration: duration * k, delay: delay * k, easing, fill: 'backwards', pseudoElement });
      this.running.push(a);
      return a;
    };
    const moved = (page?.scrollTop ?? 0) - scrolled;
    if (moved) play(list, [{ transform: `translateY(${moved}px)` }, { transform: 'none' }], MOVE);

    steps.forEach((li, i) => {
      const from = shots[i], to = now[i];
      if (!from) return;
      const body = part(li, '.step-b')!, dot = part(li, '.step-dot')!;
      if (Math.abs(from.height - to.height) > 1 || from.bg !== to.bg) {
        this.growing.set(body, play(body, [{ height: `${from.height}px`, backgroundColor: from.bg, boxShadow: from.shadow, ...clip }, { height: `${to.height}px`, backgroundColor: to.bg, boxShadow: to.shadow, ...clip }], MOVE));
      }
      if (Math.abs(from.dotY - to.dotY) > 0.5) {
        // 节点撑着这一行的最小高度，要跟着卡片一起长，只做位移会让下面的步骤先跳一下。
        const margin = parseFloat(getComputedStyle(dot).marginTop) || 0;
        play(dot, [{ marginTop: `${margin + from.dotY - to.dotY}px` }, { marginTop: `${margin}px` }], MOVE);
      }
      const title = part(li, '.step-open h2') ?? part(li, '.step-l');
      if (title && from.title && to.title && from.title.size !== to.title.size) {
        const ratio = from.title.size / to.title.size;
        play(title, [{ transformOrigin: '0 50%', transform: `translate(${from.title.x - to.title.x}px, ${from.title.y - to.title.y}px) scale(${ratio})` }, { transformOrigin: '0 50%', transform: 'none' }], MOVE);
      }
      const { ghost } = from;
      if (ghost) {
        // 标题自己会移动，影子里不再留一份。
        if (from.title?.size !== to.title?.size) ghost.querySelector('h2')?.style.setProperty('visibility', 'hidden');
        body.append(ghost);
        this.ghosts.push(ghost);
        const fade = ghost.animate([{ opacity: 1 }, { opacity: 0 }], { duration: (to.content ? 140 : 200) * k, easing: 'ease-out', fill: 'forwards' });
        this.running.push(fade);
      }
      // 新展开的内容按从上到下的顺序出现；标题先到位。
      if (to.content) {
        const items = to.content.querySelectorAll('.now-t > :not(h2), .now .big, .now > :not(.now-h), .report-ic, .report-h p, .report-m, .report > :not(.report-h, .shiny-art)');
        items.forEach((el, n) => play(el, [{ opacity: 0, transform: 'translateY(8px)' }, { opacity: 1, transform: 'none' }], 320, 140 + Math.min(n, 7) * 45));
        // 同一步里换阶段，新旧内容在同一位置：等旧的淡得差不多，整块再出现，随后才到的计数也包在里面。
        if (ghost && from.title?.size === to.title?.size) play(to.content, [{ opacity: 0 }, { opacity: 1 }], 260, 130);
      }
      // 刚走完：光从已经走到的位置流到下一步，结果跟着从左到右写出来。
      if (to.done && !from.done) {
        const value = part(li, '.step-v');
        if (value) play(value, [{ clipPath: 'inset(-4px 100% -4px 0)' }, { clipPath: 'inset(-4px 0 -4px 0)' }], 420, 160);
        const time = part(li, '.step-t');
        if (time) play(time, [{ opacity: 0 }, { opacity: 1 }], 260, 420);
        play(li, [{ backgroundSize: `100% ${from.fill}%` }, { backgroundSize: '100% 100%' }], 420, 0, { pseudoElement: '::after' });
        if (steps[i + 1]) play(steps[i + 1], [{ backgroundSize: '100% 0%' }, { backgroundSize: '100% 100%' }], 160, 300, { pseudoElement: '::before' });
      } else if (this.props.stopped && i === this.props.current && part(li, '.shiny-art')) {
        // 停在闪光上：立绘先是剪影，亮起来以后星光依次散开，和游戏里闪光登场的顺序一样。
        const art = part(li, '.shiny-art')!;
        play(art, [{ '--glow': 0 }, { '--glow': 0, offset: 0.4 }, { '--glow': 1 }] as Keyframe[], 1500, 120, { easing: 'linear' });
        play(art.querySelector('.sprite')!, [
          { filter: 'brightness(0)', opacity: 0, transform: 'translateX(18px) scale(0.94)', easing: EASE }, { filter: 'brightness(0)', opacity: 1, transform: 'none', offset: 0.44, easing: 'ease-in' },
          { filter: 'brightness(2.1)', opacity: 1, transform: 'scale(1.035)', offset: 0.6, easing: 'ease-out' }, { filter: 'brightness(1)', opacity: 1, transform: 'none' }], 1500, 120, { easing: 'linear' });
        art.querySelectorAll('.spark').forEach((el, n) => play(el, [
          { opacity: 0, transform: 'translate(-50%, -50%) scale(0) rotate(-40deg)' }, { opacity: 1, transform: 'translate(-50%, -50%) scale(1) rotate(0)', offset: 0.35 },
          { opacity: 0, transform: 'translate(-50%, -50%) scale(0.2) rotate(30deg)' }], 760, 960 + n * 95));
      } else if (to.value && !from.value) {
        const value = part(li, '.step-v');
        if (value) play(value, [{ opacity: 0 }, { opacity: 1 }], 260, 160);
      }
    });
    const report = this.props.stopped && this.step(this.props.current)?.querySelector('.step-open');
    if (report && typeof ResizeObserver !== 'undefined') {
      // 停机候选由报告自己读取，到达时流程不会重新渲染，只能从内容大小得知。
      this.watch = new ResizeObserver(() => this.resize(this.heights()));
      this.watch.observe(report);
    }
    this.finish();
  }

  /**
   * 同一阶段内内容变高变矮时从当前高度平滑过去，下面的步骤不跳。进入等待触发后首份倒计时紧跟着到，
   * 展开动画还没播完，要把它的终点改到新高度。停机动画期间读到停机候选也一样，并立即滚到能看全报告的位置；
   * 动画播完后的变化交给 `follow` 对齐。
   */
  private resize(before: number[]) {
    const list = this.list.current!, steps = [...list.children] as HTMLElement[];
    const after = steps.map(natural);
    const last = this.targets.length === after.length ? this.targets : before;
    this.targets = after;
    const k = this.scale();
    if (!(k > 0) || typeof list.animate !== 'function' || (this.props.stopped && !this.running.length)) return;
    const changed = steps.flatMap((li, i) => {
      if (Math.abs(after[i] - last[i]) <= 4) return [];
      const body = part(li, '.step-b')!, old = this.growing.get(body), { backgroundColor, boxShadow } = getComputedStyle(body);
      const left = old?.effect ? Number(old.effect.getComputedTiming().endTime) - Number(old.currentTime ?? 0) : 0;
      return [{ body, old, left, from: { height: `${before[i]}px`, backgroundColor, boxShadow, ...clip }, height: after[i] }];
    });
    if (!changed.length) return;
    // 先全部撤下旧动画再量，对齐时看到的才是最终高度。
    changed.forEach(({ old }) => old?.cancel());
    const add = (el: Element, frames: Keyframe[], options: KeyframeAnimationOptions) => { const a = el.animate(frames, { easing: EASE, ...options }); this.running.push(a); return a; };
    this.running = this.running.filter((a) => !changed.some(({ old }) => old === a));
    if (this.props.stopped) {
      const page = this.page(), scrolled = page?.scrollTop ?? 0;
      list.style.removeProperty('min-height');
      list.style.minHeight = `${list.getBoundingClientRect().height}px`;
      this.step(this.props.current)?.scrollIntoView({ block: 'nearest' });
      const moved = (page?.scrollTop ?? 0) - scrolled;
      if (moved) add(list, [{ transform: `translateY(${moved}px)` }, { transform: 'none' }], { duration: MOVE * k, composite: 'add' });
    }
    changed.forEach(({ body, left, from, height }) => {
      const { backgroundColor, boxShadow } = getComputedStyle(body);
      this.growing.set(body, add(body, [from, { height: `${height}px`, backgroundColor, boxShadow, ...clip }], { duration: Math.max(260 * k, left) }));
    });
    this.finish();
  }

  render() {
    return <ol ref={this.list} className="flow" aria-label="本轮流程" data-tour="run-timeline">{this.props.children}</ol>;
  }
}
