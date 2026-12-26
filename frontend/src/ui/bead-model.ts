import type { Phase, RoundSummary } from '../contract/types';
import { isBlinkPhase, pastTrigger, projectedAdv, targetEtaNow, type TaskView } from '../store';

/**
 * 运行页舞台上的一场。`seedout`（球变成 Seed）和 `next`（收进前几轮）只是过场，后端没有对应阶段，
 * 由舞台自己插入。
 */
export type BeadSeg = 'seed' | 'capture' | 'seedout' | 'search' | 'advance' | 'wait' | 'shiny' | 'naming' | 'ocr' | 'reverse' | 'next'
  | 'stopShiny' | 'stopGuard' | 'stopError' | 'stopOther';

export interface Box { x: number; y: number; w: number; h: number }

/** 传给舞台的一份快照，全部来自后端数据；没有的帧数记 0。 */
export interface BeadState {
  seg: BeadSeg;
  round: number;
  /** 已数到的眨眼和总数。 */
  done: number; total: number;
  /** 本轮测出的 Seed0 与 Seed1 连写，共 32 位；还没测出时为空。 */
  seed: string;
  /** 符合条件的个体数，以及是否已选定目标。重新搜索期间上一次的结果不算。 */
  found: number;
  locked: boolean;
  /** 自动 TID 锁定的六位号码，写在台子上方的一串球上；定点任务和还没锁定时为空。 */
  number: string;
  cur: number; trigger: number; target: number;
  /** 撞闪脚本的 _闪帧 与本轮冻结的 delay，单位帧。 */
  flash: number; delay: number;
  /** 判闪阈值，单位秒。 */
  need: number;
  /** 本轮反查出的实测 delay 与冻结值之差，还没查出时为空。 */
  diff?: number;
  /** 已经跑完的轮次和各自的实测 delay。每轮冻结的 delay 可能不同，差几帧由舞台按现在的 delay 算。 */
  rounds: Array<{ round: number; actual?: number }>;
}

const SEEDING: ReadonlySet<Phase> = new Set(['idle', 'seedScript', 'capture', 'reseed']);
const SHINY_CODES: ReadonlySet<string> = new Set(['shinyFound', 'starterShiny']);

/** 当前任务该演哪一场。没有可数内容的阶段落到翻涌的球堆（还没有 Seed）或帧流（已经有 Seed）。 */
export function beadSeg(task: Pick<TaskView, 'status' | 'phase' | 'progress' | 'capture' | 'report'>, bad: boolean, now?: number): BeadSeg {
  if (task.status === 'stopped') {
    if (task.report && SHINY_CODES.has(task.report.code)) return 'stopShiny';
    if (task.report?.code === 'reverseGuard') return 'stopGuard';
    return bad ? 'stopError' : 'stopOther';
  }
  if (isBlinkPhase(task.phase) && task.capture && task.capture.total > 0) return 'capture';
  if (task.phase === 'search') return 'search';
  if (task.phase === 'reverse' || task.phase === 'escape') return 'reverse';
  // 判闪可能在到达目标之前就开始，剩下的帧先走完。
  if (task.phase === 'ocr') return pastTrigger(task) && targetEtaNow(task.progress, now) > 0 ? 'shiny' : 'ocr';
  if (task.phase === 'shiny') return task.progress ? 'shiny' : 'advance';
  // SPEC-24：取名脚本运行期间后端不报还剩几帧，只表示正在进行，不能画成已经命中。
  if (task.phase === 'naming') return 'naming';
  if (task.phase === 'waitTrigger' || task.phase === 'starterDialog') return task.progress ? 'wait' : 'advance';
  return SEEDING.has(task.phase) ? 'seed' : 'advance';
}

const diffOf = (r: Pick<RoundSummary, 'actualDelay' | 'frozen'>) => (r.actualDelay === undefined ? undefined : r.actualDelay - r.frozen.delay);

/** 已经跑完、排在底部的轮次，旧的在前。正在跑（或停在）的这一轮不算。 */
export const finishedRounds = (task: Pick<TaskView, 'history' | 'summary'>) =>
  task.history.filter((r) => r.round !== task.summary?.round).sort((a, b) => a.round - b.round);

export function beadState(task: TaskView, { bad, need, number = '' }: { bad: boolean; need: number; number?: string }): BeadState {
  const s = task.summary, p = task.progress;
  const blink = isBlinkPhase(task.phase) ? task.capture : undefined;
  const stale = task.phase === 'search' && task.searchSnapshot?.snapshotId === task.searchFrom;
  return {
    seg: beadSeg(task, bad), round: task.round,
    done: blink?.done ?? 0, total: blink?.total ?? 0,
    seed: task.capturedSeed ?? '', found: stale ? 0 : task.searchSnapshot?.rawCount ?? s?.candidateCount ?? 0, number,
    // SPEC-22：自动 TID 只上报锁定的 Adv，号码要另查行表，不能等号码到了才算锁定。
    locked: !stale && (!!task.locked || (task.kind === 'tid' && s?.lockedAdv !== undefined)),
    // 过了触发帧后按预计时间推算，其余时候只用后端上报的帧数。
    cur: p ? (pastTrigger(task) ? projectedAdv(p) : p.currentAdv) : 0, trigger: p?.triggerAdv ?? 0, target: p?.targetAdv ?? task.locked?.adv ?? s?.lockedAdv ?? 0,
    flash: s?.frozen.scriptWaitFrames ?? 0, delay: s?.frozen.delay ?? 0, need,
    diff: s && diffOf(s), rounds: finishedRounds(task).map((r) => ({ round: r.round, actual: r.actualDelay })),
  };
}

/** 决定这一场的球怎么摆的输入。同一场内它变了（重试换了总数、顺延到下一个目标）就要重摆，不能留着旧的颗数和帧号。 */
export function layoutKey(seg: BeadSeg | '', s: BeadState): string {
  if (seg === 'capture') return `${s.total} ${s.locked}`;
  if (seg === 'wait' || seg === 'shiny' || seg === 'naming') return [s.trigger, s.target, s.flash, s.delay, s.number].join(' ');
  if (seg === 'ocr') return String(s.need);
  if (seg === 'advance' || seg === 'reverse') return `${s.target} ${s.locked}`;
  if (seg.startsWith('stop')) return s.number;
  return '';
}
