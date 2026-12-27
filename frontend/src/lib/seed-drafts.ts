import type { SeedConfig } from '../contract/types';
import { api, getState, refreshSeedConfigs, setState } from '../store';
import { validSeedTimeDelay } from './seedConfig';

/** 在任务配置页上直接改的测种参数。先留在草稿里，和任务配置一起保存或放弃。 */
export type SeedPatch = Pick<SeedConfig, 'threshold' | 'npc' | 'onePkNpc' | 'advanced'>;
/** `kind` 决定归哪一页管。列表重读期间是空的，不能靠它反查。 */
export type SeedDrafts = Record<string, SeedPatch & Pick<SeedConfig, 'kind'>>;

const pick = ({ threshold, npc, onePkNpc, advanced }: SeedPatch): SeedPatch => ({ threshold, npc, onePkNpc, advanced });
const same = (a: SeedPatch, b: SeedPatch) => a.threshold === b.threshold && a.npc === b.npc && a.onePkNpc === b.onePkNpc
  && (Object.keys(a.advanced) as (keyof SeedPatch['advanced'])[]).every((k) => Object.is(a.advanced[k], b.advanced[k]));

export const withDraft = (c: SeedConfig, drafts: SeedDrafts): SeedConfig => (drafts[c.id] ? { ...c, ...drafts[c.id] } : c);

/** 改回和已保存的一样时草稿自动消失。 */
export function editSeedDraft(c: SeedConfig, patch: Partial<SeedPatch>) {
  setState(({ seedDrafts }) => {
    const next = { ...pick(withDraft(c, seedDrafts)), ...patch }, { [c.id]: _, ...rest } = seedDrafts;
    return { seedDrafts: same(next, pick(c)) ? rest : { ...rest, [c.id]: { ...next, kind: c.kind } } };
  });
}
export const dropSeedDrafts = (...ids: string[]) => setState(({ seedDrafts }) => ({ seedDrafts: Object.fromEntries(Object.entries(seedDrafts).filter(([id]) => !ids.includes(id))) }));

/** TID 的测种配置只在 TID 页保存和放弃，其余的归定点页，互不牵连。 */
export const draftsOf = (page: 'tid' | 'hunt', drafts: SeedDrafts): SeedDrafts =>
  Object.fromEntries(Object.entries(drafts).filter(([, draft]) => (draft.kind === 'tid') === (page === 'tid')));

/** 时间延迟没填好的那几份，写进文件会被后端拒绝。 */
export const badSeedDrafts = (drafts: SeedDrafts) => Object.keys(drafts).filter((id) => !validSeedTimeDelay(drafts[id].advanced.timeDelay));
export const badTimeText = (id: string) => `「${id.replace(/\.json$/i, '')}」的时间延迟须为不小于 0 的秒数`;

/**
 * 逐份写回文件，保存期间又改过的那几项仍留作草稿。`only` 是本次运行要用的几份：开始时只写它们，
 * 换下来的配置不动，其中有没填好的就一份都不写并抛出原因。不给时写这一页的全部，没填好的跳过并返回它们的名字。
 */
export async function saveSeedDrafts(page: 'tid' | 'hunt', only?: string[]): Promise<string[]> {
  // 刚重连时列表是空的，先读回来，免得把草稿当成已删除的配置丢掉。
  const seedConfigs = getState().seedConfigs.length ? getState().seedConfigs : await refreshSeedConfigs();
  const drafts = Object.fromEntries(Object.entries(draftsOf(page, getState().seedDrafts)).filter(([id]) => !only || only.includes(id)));
  const bad = badSeedDrafts(drafts);
  if (only && bad.length) throw new Error(badTimeText(bad[0]));
  for (const [id, draft] of Object.entries(drafts)) {
    if (bad.includes(id)) continue;
    const base = seedConfigs.find((c) => c.id === id);
    if (!base) { dropSeedDrafts(id); continue; }
    const saved = await api().request('config.saveSeed', { config: { ...base, ...draft }, mode: 'update' });
    setState((s) => ({ seedConfigs: s.seedConfigs.map((c) => (c.id === saved.id ? saved : c)) }));
    if (getState().seedDrafts[id] === draft) dropSeedDrafts(id);
  }
  return bad;
}
