/** SPEC-39：全自动页的文案与判断。只依据后端给出的状态，不推测没有上报的进度。 */
import type { FullAutoConfig, FullAutoMode, HuntTarget, LoopMode, NamingResult, Phase, TargetFilter } from '../contract/types';
import type { TaskView } from '../store';
import { SPECIES, spName } from '../data/game';
import type { FlowStep } from '../ui/RunFlow';
import { tid6 } from './format';

export const STARTERS = [387, 390, 393] as const;
export const PARK = SPECIES.filter((s) => s.group === '玫瑰公园');
/** 已在石台前实机验证过撞帧与反查的宝可梦。 */
const PARK_TESTED = [249];
export const parkUntested = (id: number) => !PARK_TESTED.includes(id);
/** 还没有反查过的宝可梦所用的 delay（帧），与后端一致。 */
const PARK_DELAY = 100;
export const parkDelay = (c: FullAutoConfig) => c.park.delays[c.park.target.species] ?? PARK_DELAY;
export const wantsTid = (mode: FullAutoMode) => mode === 'both' || mode === 'tid';
export const wantsStarter = (mode: FullAutoMode) => mode === 'both' || mode === 'starter';

/** 这种跑法要刷的宝可梦与条件。 */
export const goalOf = (c: FullAutoConfig): HuntTarget => (c.mode === 'park' ? c.park.target : c.starter);
export const withGoal = (c: FullAutoConfig, p: Partial<HuntTarget>): FullAutoConfig =>
  (c.mode === 'park' ? { ...c, park: { ...c.park, target: { ...c.park.target, ...p } } } : { ...c, starter: { ...c.starter, ...p } });
/** 编辑的是第一组条件。其余组来自手工改过的文件，保存时原样留下。 */
export const goalFilter = (c: FullAutoConfig): TargetFilter => goalOf(c).groups[0] ?? {};
export const mustShine = (f: TargetFilter) => !!f.shiny && f.shiny !== 'any' && f.shiny !== 'none';
export const withFilter = (c: FullAutoConfig, patch: Partial<TargetFilter>): FullAutoConfig =>
  withGoal(c, { groups: [{ ...goalFilter(c), ...patch }, ...goalOf(c).groups.slice(1)] });
export const ivLimited = (f: TargetFilter) => !!f.ivMin?.some((v) => v > 0) || !!f.ivMax?.some((v) => v < 31);

/** 目标一句话，分成号码前后和精灵三段，精灵名由页面着色。 */
export function goalText(c: FullAutoConfig): { before: string; shiny: boolean; mon?: string } {
  const ids = c.targets.length > 1 ? `${c.targets.length} 个号码中的任意一个` : c.targets.length ? tid6(c.targets[0]) : '目标号码';
  const shiny = mustShine(goalFilter(c)), mon = spName(goalOf(c).species);
  if (c.mode === 'tid') return { before: `刷到 ${ids} 就停下`, shiny: false };
  if (c.mode === 'park') return { before: '在玫瑰公园的石台前，带走', shiny, mon };
  return { before: c.mode === 'both' ? `刷到 ${ids}，再带走` : '从湖口存档开始，带走', shiny, mon };
}

export const loopText = (loop: LoopMode) => (loop.kind === 'infinite' ? '刷到为止' : loop.kind === 'once' ? '单次' : `${loop.count} 轮`);
/** 轮数与数字互换，0 表示刷到为止。 */
export const loopCount = (loop: LoopMode) => (loop.kind === 'infinite' ? 0 : loop.kind === 'once' ? 1 : loop.count);
export const toLoop = (n: number): LoopMode => (n <= 0 ? { kind: 'infinite' } : n === 1 ? { kind: 'once' } : { kind: 'count', count: n });

/**
 * SPEC-33/36/37：开始前要知道的后果。删除存档不可恢复，页面须一直显示这一句，不能收进悬停说明。
 * `wipe` 表示会删除存档。
 */
export function consequence(c: FullAutoConfig): { text: string; wipe: boolean } {
  if (c.mode === 'park') return { text: '没刷到就用大师球捉住、看完能力再读档重来，不存档、不删档', wipe: false };
  if (c.mode === 'starter') return { text: '没刷到就读回湖口存档，不删档', wipe: false };
  // SPEC-13/36：不是由程序打开的游戏，不知道该删哪份存档，也没有办法重开。
  if (c.start === 'capture') return { text: '号码只跑一轮，没命中就停下，不删档', wipe: false };
  if (c.tidLoop.kind === 'once') return { text: '号码只跑一轮，没命中也不删档', wipe: false };
  return { text: '号码没命中，会删掉本轮新建的存档，再从头开始', wipe: true };
}
/** 开始前主机要停在哪里。 */
export const startState = (c: FullAutoConfig) => (c.mode === 'park' ? '存档须停在石台前，带着石板和大师球，队伍空一格，光标停在珍钻上'
  : c.mode === 'starter' ? '湖口存档须是读取后尚未选择宝可梦的那一份'
  : c.start === 'capture' ? '游戏须停在小卡比兽眨眼的画面' : '主机须停在桌面、没有软件在运行，光标所在用户不能有珍钻存档');

const TID_STEPS: FlowStep[] = [
  { key: 'open', label: '打开游戏', phases: ['seedScript'] },
  { key: 'seed', label: '测种', phases: ['capture', 'search'] },
  { key: 'wait', label: '等待', phases: ['waitTrigger'] },
  { key: 'name', label: '取名并核对', phases: ['naming'] },
];
const starterSteps = (species: number): FlowStep[] => [
  { key: 'load', label: '读回存档', phases: ['seedScript'] },
  { key: 'eyes', label: '测种', phases: ['capture', 'reseed', 'search'] },
  { key: 'pick', label: `带走${spName(species)}`, phases: ['starterDialog', 'waitTrigger', 'shiny'] },
  { key: 'judge', label: '看是否闪光', phases: ['ocr', 'reverse', 'escape'] },
];
const PARK_STEPS: FlowStep[] = [
  { key: 'open', label: '打开游戏', phases: ['seedScript'] },
  { key: 'seed', label: '测种', phases: ['capture', 'reseed', 'search'] },
  { key: 'advance', label: '过帧', phases: ['advance', 'transition', 'correction'] },
  { key: 'hit', label: '撞帧', phases: ['waitTrigger', 'shiny'] },
  { key: 'judge', label: '看闪光', phases: ['ocr'] },
  { key: 'reverse', label: '捕捉反查', phases: ['reverse', 'escape'] },
];
type Part = 'tid' | 'starter' | 'park';
export interface AutoStep extends FlowStep { part: Part }
/** 整次运行的步骤。后端把存档、战斗和读号码都算在取名一段里，所以只列一步。 */
export function autoSteps(mode: FullAutoMode, species: number, opens: boolean): AutoStep[] {
  return [
    ...(wantsTid(mode) ? TID_STEPS.filter((s) => opens || s.key !== 'open').map((s) => ({ ...s, part: 'tid' as const })) : []),
    ...(mode === 'park' ? PARK_STEPS.map((s) => ({ ...s, part: 'park' as const })) : []),
    ...(wantsStarter(mode) ? starterSteps(species).map((s) => ({ ...s, part: 'starter' as const })) : []),
  ];
}
export const partOf = (kind: TaskView['kind']): Part => (kind === 'hunt' ? 'park' : kind);
export const stepAt = (steps: AutoStep[], kind: TaskView['kind'], phase: Phase) => steps.findIndex((s) => s.part === partOf(kind) && s.phases.includes(phase));

/** SPEC-36：实际落点比目标晚几帧，负数为早。没有命中目标附近的号码时为空。 */
export const lateBy = (n: NamingResult) => (n.landedAdv == null ? undefined : n.landedAdv - n.targetAdv);
/** 下一轮建议的 delay：实际落点与开始取名那一帧之差，与停机报告里的说法一致。 */
export const suggestedDelay = (n: NamingResult) => (n.landedAdv == null || n.landedAdv < n.triggerAdv ? undefined : n.landedAdv - n.triggerAdv);
export const lateText = (d: number) => (d === 0 ? '落在目标帧' : `${d < 0 ? '早' : '晚'}了 ${Math.abs(d)} 帧`);

/** 停下后显示哪一种画面。 */
export type AutoEnd = 'tidHit' | 'continuing' | 'starterHit' | 'miss' | 'stopped' | 'finished' | 'error';
export function endOf(t: TaskView): AutoEnd {
  const n = t.naming, report = t.report;
  // 读数属于已经结束的这一轮才算数：取名之后才点停止时，不能当成没命中。
  if (t.kind === 'tid' && n?.readTid != null && report?.code !== 'user') {
    if (n.readTid !== n.targetTid) return 'miss';
    return t.fullAuto === 'both' && !t.continueError ? 'continuing' : 'tidHit';
  }
  if (report?.code === 'starterShiny' || report?.code === 'shinyFound' || report?.code === 'reverseGuard') return 'starterHit';
  if (report?.code === 'user') return 'stopped';
  return report?.code === 'completed' || report?.code === 'noCandidate' ? 'finished' : 'error';
}
/** 停在取名且原因与名字、拼音有关时，直接给出改名字的入口。 */
export const nameTrouble = (t: TaskView) => t.kind === 'tid' && t.report?.phase === 'naming' && /拼音|名字|候选/.test(t.report.detail);
