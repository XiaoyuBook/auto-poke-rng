import type { FrlgPlanRequest, FrlgTargets } from '../contract/types';
import { frlgSay } from './frlg-words';

/** 选目标时用到的 `frlg.targets`：哪些不能选、为什么，以及开跑前准备什么。原因由后端给出，这里只换成界面用语。 */

type Target = Pick<FrlgPlanRequest, 'category' | 'location' | 'pokemon'>;

/** 目标所在的一组。还没读到或后端没有列出时为空。 */
export const targetGroup = (all: FrlgTargets[], t: Target) =>
  all.find((g) => g.category === t.category && g.location === t.location && g.pokemon.includes(t.pokemon));

/**
 * 整个版本还没有一个目标能自动运行：目前只有日版，规划器支持它的御三家，流程不支持。
 * 这时目标照常可选，留着搜方案。只要有一个能运行，其余不能运行的就不可选，英文四个版本都是如此。
 */
export const searchOnly = (all: FrlgTargets[]) => all.length > 0 && all.every((g) => g.reason);

/**
 * 未知图腾任何版本都不可选。日版的非御三家同样搜不了方案（`searchable` 为假），但仍可选，
 * 选中后由 `FrlgReady` 写明原因。
 */
const locked = (all: FrlgTargets[], group: FrlgTargets | undefined) =>
  (group?.reason && (group.pokemon.includes('Unown') || !searchOnly(all)) ? frlgSay(group.reason) : '');

/** #104：能选、能运行，但未经实机验证。只取后端给出的标记，不按版本或主机推断。 */
export const targetUnverified = (all: FrlgTargets[], t: Target) => !!targetGroup(all, t)?.unverified;

/** 不能选的原因，能选时为空串。没有列出的照常可选，启动前还有资格检查。 */
export const targetWhy = (all: FrlgTargets[], t: Target) => locked(all, targetGroup(all, t));

/** 地点里没有一个目标能选时的原因，否则为空串。各目标原因不同时取第一个。 */
export function locationWhy(all: FrlgTargets[], location: string): string {
  const here = all.filter((g) => g.location === location).map((g) => locked(all, g));
  return here.every(Boolean) ? here[0] ?? '' : '';
}
