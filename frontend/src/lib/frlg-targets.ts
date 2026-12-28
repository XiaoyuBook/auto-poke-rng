import type { FrlgPlanRequest, FrlgTargets } from '../contract/types';
import { frlgSay } from './frlg-words';

/** 选目标时用到的 `frlg.targets`：哪些不能选、为什么，以及开跑前准备什么。原因由后端给出，这里只换成界面用语。 */

type Target = Pick<FrlgPlanRequest, 'category' | 'location' | 'pokemon'>;

/** 目标所在的一组。还没读到或后端没有列出时为空。 */
export const targetGroup = (all: FrlgTargets[], t: Target) =>
  all.find((g) => g.category === t.category && g.location === t.location && g.pokemon.includes(t.pokemon));

/**
 * 整个版本还没有一个目标能自动运行（叶绿、Switch 1 和日版）：这时只用来搜方案，目标照常可选，
 * 锁住的话连默认机型 Switch 1 也一个都选不了。只要有一个能运行，其余不能运行的就不可选。
 */
export const searchOnly = (all: FrlgTargets[]) => all.length > 0 && all.every((g) => g.reason);

/** 连方案也搜不了的目标，任何版本都不可选。 */
const NO_SEARCH = /^未知图腾/;

const locked = (all: FrlgTargets[], reason: string | null | undefined) =>
  (reason && (NO_SEARCH.test(reason) || !searchOnly(all)) ? frlgSay(reason) : '');

/** 不能选的原因，能选时为空串。没有列出的照常可选，启动前还有资格检查。 */
export const targetWhy = (all: FrlgTargets[], t: Target) => locked(all, targetGroup(all, t)?.reason);

/** 地点里没有一个目标能选时的原因，否则为空串。各目标原因不同时取第一个。 */
export function locationWhy(all: FrlgTargets[], location: string): string {
  const here = all.filter((g) => g.location === location).map((g) => locked(all, g.reason));
  return here.every(Boolean) ? here[0] ?? '' : '';
}
