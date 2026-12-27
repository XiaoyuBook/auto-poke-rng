import type { Phase, RoundOutcome, StopReport, TidConfig } from '../contract/types';
import { blinkWait, type SampleBackend } from './backend';
import { setState } from '../store';

/**
 * 样例导演：按后端发事件的顺序，把一次完整的运行压缩成一两分钟回放。检查动效和制作视频都用它，玩家的软件里不加载。
 * 数据全部是样例；计时只用 `setTimeout` 和 `Date.now()`，出片脚本冻结时钟后每次回放逐帧相同。
 *
 * 地址参数 `&play=<结局>` 让页面上的「开始」按钮触发回放；再加 `&from=<阶段>` 则打开页面就直接从那一步演起。
 * 脚本里也可以调用 `window.__director.play({ kind: 'tid', rounds: ['named'], from: 'waitTrigger' })`。
 */

/** 一轮怎样收场。前五种属于定点，后三种属于自动 TID，`user` 表示一直等到有人点停止。 */
export type Ending = 'shiny' | 'guard' | 'miss' | 'none' | 'error' | 'named' | 'late' | 'absent' | 'user' | 'solved';
export interface Cut {
  /** `capture` 是手动测种与校正：点「开始」后逐次眨眼，结局只有 `solved` 和 `error`。 */
  kind: 'hunt' | 'tid' | 'capture';
  /** 依次演的各轮，最后一轮收场后停机。默认定点先落空一轮再出闪，自动 TID 先未命中一轮再取名。 */
  rounds?: Ending[];
  /** 从这一步演起，前面的步骤按平时的用时补齐。不给时从头演。 */
  from?: Phase;
  /** 快慢倍率，2 是快一倍。 */
  speed?: number;
}

const HUNT_ENDINGS: readonly Ending[] = ['shiny', 'guard', 'miss', 'none', 'error', 'user'];
/** 实机上各步大致的用时，单位毫秒；跳步时补给前面的步骤。 */
const USUAL: Partial<Record<Phase, number>> = { seedScript: 61_000, capture: 328_000, search: 1_700, advance: 214_000, waitTrigger: 96_000, shiny: 38_000, ocr: 4_300, reverse: 41_000, naming: 9_000 };
const SEEDS: [string, string][] = [['52894F4C57C832DD', 'FB09215F46310E06'], ['E4C1A9077B2D53F0', '19A0BC77D3E2F481']];
/** 回放被打断：换了一场，或者有人点了停止。 */
const CUT = Symbol('cut');

/** 把地址参数里的结局换成一场回放，认不出时为空。 */
export function cutFor(play: string | null, from: string | null, page: string | null): Cut | undefined {
  if (!play) return undefined;
  const rounds = play.split(',') as Ending[], kind = page === 'capture' ? 'capture' : page === 'tid' || rounds.some((r) => !HUNT_ENDINGS.includes(r)) ? 'tid' : 'hunt';
  return { kind, rounds, from: (from as Phase) || undefined };
}

export class Director {
  private gen = 0;
  constructor(private b: SampleBackend) {}

  /** 等页面上的「开始」按钮，点了才演。 */
  arm(cut: Cut) {
    if (cut.kind === 'capture') { this.b.manualTake = { fail: cut.rounds?.[0] === 'error' }; return; }
    // 样例的定点配置缺一份撞闪脚本，留着演示补齐缺项。要从「开始」演起时先补上，按钮才点得动。
    if (cut.kind === 'hunt') { const { hunt } = this.b; this.b.hunt = { ...hunt, scripts: { ...hunt.scripts, shiny: hunt.scripts.shiny ?? '阿尔宙斯.txt' } }; }
    this.b.directed = (kind, runId) => {
      if ((kind === 'tid') !== (cut.kind === 'tid')) return false;
      void this.roll(cut, runId);
      return true;
    };
  }
  /** 立刻开演，演完或被打断时结束。 */
  play(cut: Cut) { if (cut.kind === 'capture') { this.arm(cut); return Promise.resolve(); } return this.roll(cut, cut.kind === 'tid' ? 'R7T2Q' : 'R3M9A'); }
  stop() { this.gen += 1; }

  private async roll(cut: Cut, runId: string) {
    if (cut.kind === 'capture') return;
    const { b } = this, gen = (this.gen += 1), speed = cut.speed ?? 1, tid = cut.kind === 'tid';
    const rounds = cut.rounds ?? (tid ? ['absent', 'named'] : ['miss', 'shiny']);
    const loop = tid ? b.tid.loop : b.hunt.loop;
    b.run = { runId, kind: cut.kind, round: 1, phase: 'idle', startPoint: tid ? b.tid.start : b.hunt.start, summary: null as never };
    // 跳步时假装已经跑了一阵子，用时和「上次用时」都有数可看。
    b.emit({ type: 'run.started', runId, kind: cut.kind, startPoint: b.run.startPoint, loop, startedAt: Date.now() - (cut.from ? 412_000 : 0) });
    let skip = !!cut.from;
    const scene: Scene = {
      b, tid, runId,
      wait: async (ms) => {
        const off = () => this.gen !== gen || b.run?.runId !== runId;
        if (off()) throw CUT;
        if (skip) return;
        await new Promise((r) => setTimeout(r, ms / speed));
        if (off()) throw CUT;
      },
      phase: (p) => { b.setPhase(p); if (p === cut.from) { skip = false; caughtUp(p); } },
      quiet: () => skip,
      speed,
    };
    try {
      for (const [i, ending] of rounds.entries()) {
        const last = i === rounds.length - 1;
        // 从中途演起时，前面几轮已经结束，直接排进底部那一排。
        if (cut.from && !last) { finished(scene, i + 1, ending); continue; }
        b.run.round = i + 1;
        const report = await (tid ? tidRound : huntRound)(scene, i + 1, ending, last);
        if (report) b.finishRun(report);
        else await scene.wait(500);
        if (report) return;
      }
    } catch (error) { if (error !== CUT) throw error; }
  }
}

/** 跳步之后补上前面各步的用时，画面和真的走过来一样。 */
function caughtUp(at: Phase) {
  const order = Object.keys(USUAL) as Phase[], past = Object.fromEntries(order.slice(0, order.indexOf(at)).map((p) => [p, USUAL[p]]));
  setState((s) => (s.task ? { task: { ...s.task, phaseTimes: past, lastPhaseTimes: USUAL } } : {}));
}

interface Scene { b: SampleBackend; tid: boolean; runId: string; speed: number; wait: (ms: number) => Promise<void>; phase: (p: Phase) => void; quiet: () => boolean }

const species = (b: SampleBackend) => b.hunt.target.species;
const delayOf = ({ b, tid }: Scene, round: number) => (tid ? b.tid.delay : 100 + ((round * 2) % 3) - 1);
function finished(s: Scene, round: number, ending: Ending) {
  const at = Date.now() - 400_000 + round * 60_000, outcome: RoundOutcome = ending === 'absent' ? 'noCandidate' : ending === 'late' ? 'missedTrigger' : ending === 'none' ? 'noCandidate' : 'notShiny';
  s.b.run!.round = round;
  s.b.beginRound({ ...s.b.newRound(round, s.tid ? 'tid' : 'hunt', s.tid ? 0 : species(s.b), delayOf(s, round), at), outcome, endedAt: at + 58_000, seed0: SEEDS[0][0], seed1: SEEDS[0][1], ...(outcome === 'notShiny' ? { actualDelay: delayOf(s, round) + 1 } : {}) });
}
async function blinks(s: Scene, total: number) {
  for (let i = 0; i <= total; i += 1) {
    if (!s.quiet()) s.b.emit({ type: 'capture.progress', runId: s.runId, round: s.b.run!.round, mode: s.tid ? 'tid' : 'seed', done: i, total });
    await s.wait(blinkWait(i, total));
  }
}
async function capture(s: Scene, round: number) {
  s.phase('seedScript');
  await s.wait(5_200);
  s.phase('capture');
  await blinks(s, s.tid ? 64 : 40);
  const [seed0, seed1] = s.tid ? s.b.tidSeed : SEEDS[(round - 1) % 2];
  s.b.updateRound({ seed0, seed1 });
  s.b.emit({ type: 'capture.lastSuccessfulSeed', lastSuccessfulSeed: { seed0, seed1, source: s.tid ? 'tid' : 'hunt' } });
}
/** 一帧一帧数到触发帧。`frame` 是一帧多少毫秒，`after` 是触发之后到目标帧还有多久，不知道时不给。 */
async function countdown(s: Scene, target: number, trigger: number, frames: number, frame: number, after?: number) {
  let left = frames * frame;
  const show = () => s.b.showProgress({ baseAdv: 0, currentAdv: trigger - Math.round(left / frame), targetAdv: target, triggerAdv: trigger, etaMs: left / s.speed, ...(after === undefined ? {} : { targetEtaMs: (left + after) / s.speed }) });
  s.phase('waitTrigger');
  show();
  while (left > 0) { await s.wait(frame); left = Math.max(0, left - frame); if (!s.quiet()) show(); }
  return show;
}
const stop = (s: Scene, round: number, report: Pick<StopReport, 'phase' | 'code' | 'title' | 'detail'> & Partial<StopReport>): StopReport => ({ runId: s.runId, round, evidence: [], candidateIds: [], suggestions: [], ...report });

async function huntRound(s: Scene, round: number, ending: Ending, last: boolean): Promise<StopReport | undefined> {
  const { b } = s, delay = delayOf(s, round), id = species(b);
  b.beginRound(b.newRound(round, 'hunt', id, delay));
  await capture(s, round);
  s.phase('search');
  await s.wait(1_700);
  if (ending === 'none') { b.updateRound({ outcome: 'noCandidate', endedAt: Date.now(), candidateCount: 0 }); return undefined; }
  const rows = b.fixtureCandidates(id, 11 + round, 1_900 + round * 50, round), lock = rows[4 + (round % 2)];
  if (ending === 'guard') Object.assign(lock, { shiny: lock.shiny === 'none' ? 'star' : lock.shiny });
  lock.tags = ['locked'];
  b.candidates.set(`${s.runId}:${round}`, rows);
  b.updateRound({ candidateCount: rows.length, lockedAdv: lock.adv });
  b.emit({ type: 'target.locked', runId: s.runId, round, candidate: lock, researched: false });
  s.phase('advance');
  // 随包的过帧脚本开头会报出三种翻法各翻几次，换算与脚本相同：先留 300 帧，再由大到小除尽。
  if (!s.quiet()) { let left = Math.max(0, lock.adv - 300); for (const [name, step] of [['全国图鉴', 7_500], ['神奥图鉴', 2_500], ['翻页', 180]] as const) { b.log('script', `${name}${Math.floor(left / step)}次`); left %= step; } }
  await s.wait(3_600);
  if (ending === 'error') {
    b.updateRound({ outcome: 'scriptError', endedAt: Date.now() });
    return stop(s, round, { phase: 'advance', code: 'scriptError', title: '定点任务执行出错', detail: '过帧脚本「bdsp过帧.txt」第 12 行执行失败。' });
  }
  // 与样例的等待场景一致：触发帧提前「闪帧 36 ＋ delay」。
  const flash = b.run!.summary.frozen.scriptWaitFrames, trigger = lock.adv - delay - flash, after = 14_000;
  const show = await countdown(s, lock.adv, trigger, 14, 1_018, after);
  if (ending === 'user') return s.wait(3_600_000).then(() => undefined);
  s.phase('shiny');
  show();
  await s.wait(after - 900);
  s.phase('ocr');
  await s.wait(ending === 'shiny' ? 6_100 : 4_300);
  if (ending === 'shiny') {
    const threshold = b.run!.summary.frozen.shinyThresholdSec ?? 5, measured = threshold + 1.12;
    b.updateRound({ outcome: 'shiny', endedAt: Date.now() });
    return stop(s, round, { phase: 'ocr', code: 'shinyFound', title: '检测到疑似闪光', detail: '对话间隔已达阈值，请于游戏内核对。', evidence: [{ label: '对话间隔', value: `${measured.toFixed(3)} 秒`, tone: 'good', compare: { measured, threshold, unit: '秒', higherMeans: '达到即视为疑似闪光' } }] });
  }
  b.emit({ type: 'progress.clear', runId: s.runId });
  s.phase('reverse');
  await s.wait(3_200);
  if (ending === 'guard') {
    const rowId = `reverse:0:${lock.adv}`, ref = { snapshotId: `${s.runId}:${round}:sample`, rowId };
    rows.push({ ...lock, ...ref, id: `${round}:${rowId}`, source: 'reverse', tags: ['unique'] });
    b.updateRound({ outcome: 'reverseGuard', endedAt: Date.now(), candidateCount: rows.length });
    return stop(s, round, { phase: 'reverse', code: 'reverseGuard', title: '反查唯一匹配为闪光', detail: '自动流程已停止。请于游戏内确认，并核对判闪阈值。', candidateIds: [`${round}:${rowId}`], candidateRefs: [ref] });
  }
  b.updateRound({ outcome: 'notShiny', actualDelay: delay + 1, endedAt: Date.now() });
  if (!last) return undefined;
  await s.wait(2_000);
  return stop(s, round, { phase: 'reverse', code: 'completed', title: '本轮结束', detail: '已判定本轮未出闪。' });
}

async function tidRound(s: Scene, round: number, ending: Ending, last: boolean): Promise<StopReport | undefined> {
  const { b } = s, config: TidConfig = b.tid;
  b.beginRound(b.newRound(round, 'tid', 0, config.delay));
  await capture(s, round);
  s.phase('search');
  await s.wait(1_900);
  if (ending === 'absent') {
    b.updateRound({ outcome: 'noCandidate', endedAt: Date.now() });
    if (!last) return undefined;
    return stop(s, round, { phase: 'search', code: 'noCandidate', outcome: 'noCandidate', title: '未找到可达的目标号码', detail: `Adv 0 至 ${b.tid.range} 之内，没有可及时触发的目标号码。` });
  }
  b.computeTid(s.runId, round);
  const table = b.tidTables.get(`${s.runId}:${round}`)!, target = table.matches[0], trigger = target - config.delay;
  b.emit({ type: 'tid.rows', runId: s.runId, round, total: table.rows.length, matches: table.matches });
  b.updateRound({ candidateCount: table.matches.length, lockedAdv: target });
  const show = await countdown(s, target, trigger, 16, 860);
  if (ending === 'user') return s.wait(3_600_000).then(() => undefined);
  const row = table.rows.find((r) => r.adv === target)!, result = (status: 'done' | 'skippedLate', actualAdv: number) => b.emit({ type: 'naming.result', result: { runId: s.runId, round, status, targetTid: row.display, targetAdv: target, triggerAdv: trigger, actualAdv, waitedMs: 13_760 } });
  if (ending === 'late') {
    result('skippedLate', trigger + 2);
    b.updateRound({ outcome: 'missedTrigger', endedAt: Date.now() });
    if (!last) return s.wait(1_600).then(() => undefined);
    return stop(s, round, { phase: 'waitTrigger', code: 'missedTrigger', outcome: 'missedTrigger', title: '已错过触发帧', detail: `已错过触发帧 ${trigger}，实际 Adv ${trigger + 2}。` });
  }
  s.phase('naming');
  show();
  await s.wait(8_600);
  if (ending === 'error') {
    b.updateRound({ outcome: 'scriptError', endedAt: Date.now() });
    return stop(s, round, { phase: 'naming', code: 'scriptError', outcome: 'scriptError', title: 'TID 任务执行出错', detail: '取名脚本「取名.txt」第 8 行执行失败。' });
  }
  result('done', trigger);
  b.updateRound({ outcome: 'named', endedAt: Date.now() });
  return stop(s, round, { phase: 'naming', code: 'completed', outcome: 'named', title: '取名脚本已执行完毕', detail: '请于游戏内核对训练家卡片上的号码。' });
}
