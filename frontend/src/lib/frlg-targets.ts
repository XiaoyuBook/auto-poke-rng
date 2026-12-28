import type { FrlgPlanRequest, FrlgTargets } from '../contract/types';
import { frlgSay } from './frlg-words';

/** 选目标时用到的 `frlg.targets`：哪些不能选、为什么，以及开跑前准备什么。原因由后端给出，这里只换成界面用语。 */

type Target = Pick<FrlgPlanRequest, 'category' | 'location' | 'pokemon'>;

/** 目标所在的一组。还没读到或后端没有列出时为空。 */
export const targetGroup = (all: FrlgTargets[], t: Target) =>
  all.find((g) => g.category === t.category && g.location === t.location && g.pokemon.includes(t.pokemon));

/** 日版只能搜索方案，这时目标照常可选，不把整个版本都锁住。 */
const SEARCH_ONLY = /^日版/;

/** 不能选的原因，能选时为空串。没有列出的照常可选，启动前还有资格检查。 */
export function targetWhy(all: FrlgTargets[], t: Target): string {
  const reason = targetGroup(all, t)?.reason;
  return reason && !SEARCH_ONLY.test(reason) ? frlgSay(reason) : '';
}

/** 地点里没有一个目标能选时的原因，否则为空串。各目标原因不同时取第一个。 */
export function locationWhy(all: FrlgTargets[], location: string): string {
  const here = all.filter((g) => g.location === location);
  const blocked = here.map((g) => (g.reason && !SEARCH_ONLY.test(g.reason) ? g.reason : ''));
  return here.length && blocked.every(Boolean) ? frlgSay(blocked[0]) : '';
}
