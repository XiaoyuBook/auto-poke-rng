import type { Phase, RoundSummary } from '../contract/types';
import { isBlinkPhase, pastTrigger, projectedAdv, targetEtaNow, type TaskView } from '../store';

/**
 * 数珠舞台上的一场。`seedout`（珠子变成 Seed）和 `next`（收进前几轮）只是过场，后端没有对应阶段，
 * 由舞台自己插入。
 */
export type BeadSeg = 'seed' | 'capture' | 'seedout' | 'search' | 'advance' | 'wait' | 'shiny' | 'ocr' | 'reverse' | 'next'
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
  cur: number; trigger: number; target: number;
  /** 撞闪脚本的 _闪帧 与本轮冻结的 delay，单位帧。 */
  flash: number; delay: number;
  /** 判闪阈值，单位秒。 */
  need: number;
  /** 本轮反查出的实测 delay 与冻结值之差，还没查出时为空。 */
  diff?: number;
  rounds: Array<{ round: number; diff?: number }>;
}

const SEEDING: ReadonlySet<Phase> = new Set(['idle', 'seedScript', 'capture', 'reseed']);
const SHINY_CODES: ReadonlySet<string> = new Set(['shinyFound', 'starterShiny']);

/** 当前任务该演哪一场。没有可数内容的阶段落到滚筒（还没有 Seed）或帧流（已经有 Seed）。 */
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
  if (task.phase === 'waitTrigger' || task.phase === 'starterDialog') return task.progress ? 'wait' : 'advance';
  return SEEDING.has(task.phase) ? 'seed' : 'advance';
}

const diffOf = (r: Pick<RoundSummary, 'actualDelay' | 'frozen'>) => (r.actualDelay === undefined ? undefined : r.actualDelay - r.frozen.delay);

/** 已经跑完、排在底部的轮次，旧的在前。正在跑（或停在）的这一轮不算。 */
export const finishedRounds = (task: Pick<TaskView, 'history' | 'summary'>) =>
  task.history.filter((r) => r.round !== task.summary?.round).sort((a, b) => a.round - b.round);

export function beadState(task: TaskView, { bad, need }: { bad: boolean; need: number }): BeadState {
  const s = task.summary, p = task.progress;
  const blink = isBlinkPhase(task.phase) ? task.capture : undefined;
  const stale = task.phase === 'search' && task.searchSnapshot?.snapshotId === task.searchFrom;
  return {
    seg: beadSeg(task, bad), round: task.round,
    done: blink?.done ?? 0, total: blink?.total ?? 0,
    seed: task.capturedSeed ?? '', found: stale ? 0 : task.searchSnapshot?.rawCount ?? s?.candidateCount ?? 0, locked: !stale && !!task.locked,
    // 过了触发帧后按预计时间推算，其余时候只用后端上报的帧数。
    cur: p ? (pastTrigger(task) ? projectedAdv(p) : p.currentAdv) : 0, trigger: p?.triggerAdv ?? 0, target: p?.targetAdv ?? task.locked?.adv ?? s?.lockedAdv ?? 0,
    flash: s?.frozen.scriptWaitFrames ?? 0, delay: s?.frozen.delay ?? 0, need,
    diff: s && diffOf(s), rounds: finishedRounds(task).map((r) => ({ round: r.round, diff: diffOf(r) })),
  };
}

/** 决定这一场珠子怎么摆的输入。同一场内它变了（重试换了总数、顺延到下一个目标）就要重摆，不能留着旧的颗数和帧号。 */
export function layoutKey(seg: BeadSeg | '', s: BeadState): string {
  if (seg === 'capture') return `${s.total} ${s.locked}`;
  if (seg === 'wait' || seg === 'shiny') return [s.trigger, s.target, s.flash, s.delay].join(' ');
  if (seg === 'ocr') return String(s.need);
  if (seg === 'advance' || seg === 'reverse') return `${s.target} ${s.locked}`;
  return '';
}

/** 上排显示的珠子数：离启动还差的帧，一颗一帧。 */
export const BELT = 13;
/** 下排固定 8 行 17 列，一颗永远是一帧，大小不随总数变。放不下时像传送带往前走。 */
export const LANE_ROWS = 8, LANE_COLS = 17, LANE_FIT = LANE_ROWS * LANE_COLS;

export interface Lane {
  /** 上排：间距、半径、中心高度。 */
  p13: number; r13: number; top: number;
  /** 下排：起始高度、间距、总帧数、一共多少列。 */
  y0: number; p: number; n: number; cols: number;
  /** 目标精灵的圆心与半径。 */
  tx: number; ty: number; tr: number;
}

/** 上排是到启动还差的帧，下排是启动后到目标的帧，右边是目标。全部放在 `b` 之内，精灵不越过下排的上沿。 */
export function layLane(b: Box, frames: number, small: boolean): Lane {
  const n = Math.max(1, Math.round(frames)), p13 = b.w / BELT, r13 = Math.min(p13 * 0.45, b.h * 0.1);
  const top = b.y + r13 + 2, y0 = top + r13 + (small ? 10 : 22), h = Math.max(LANE_ROWS, b.y + b.h - y0 - (small ? 20 : 28));
  const want = Math.min(b.w * 0.135, b.h * 0.24), p = Math.min((b.w - want * 2.35 - 14) / LANE_COLS, h / LANE_ROWS), tr = Math.min(want, (p * LANE_ROWS) / 2);
  return { p13, r13, top, y0, p, n, cols: Math.ceil(n / LANE_ROWS), tr, tx: b.x + b.w - tr * 1.18, ty: y0 + (p * LANE_ROWS) / 2 };
}

/** 走过 `gone` 帧后，最左边是第几列。剩下的都放得下时停住，最后一段逐颗数完。 */
export const laneCol = (gone: number, cols: number) => Math.max(0, Math.min(Math.floor(gone / LANE_ROWS), cols - LANE_COLS));

/**
 * 上排第一颗代表的帧号。等待几千帧时整排像传送带往前走，最后 13 帧停住原地倒数，
 * 这样最右一颗始终不超过触发帧。
 */
export const beltFrom = (cur: number, trigger: number) => Math.min(cur + 1, trigger - BELT + 1);

/** 走过的珠子补到队尾后代表的帧号。后面已经排到触发帧时不再补，留在自己那一格表示已走过。 */
export function nextOnBelt(adv: number, cur: number, trigger: number) {
  if (adv > cur) return adv;
  const next = adv + Math.ceil((cur + 1 - adv) / BELT) * BELT;
  return next <= trigger ? next : next - BELT;
}
