import type { FrlgPlanRequest } from '../contract/types';

/** 能自动领取的定点，火红 13 个，叶绿把飞天螳螂换成凯罗斯，与 `crates/frlg_automation/src/flow/routes/gift.rs` 相同。没有战斗，准备事项和野生不同。 */
const GIFTS: Record<string, readonly string[]> = {
  Fossil: ['Omanyte', 'Kabuto', 'Aerodactyl'],
  Gift: ['Hitmonlee', 'Hitmonchan', 'Magikarp', 'Lapras', 'Eevee'],
  GameCorner: ['Abra', 'Clefairy', 'Dratini', 'Scyther', 'Pinsir', 'Porygon'],
};

export function frlgGift(request: Pick<FrlgPlanRequest, 'method' | 'category' | 'pokemon'>): boolean {
  return !request.method.includes('Wild') && !!GIFTS[request.category]?.includes(request.pokemon);
}
