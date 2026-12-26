/**
 * 火红叶绿玩家存档：游戏键拆分与组合、校验和缺省存档。
 * 校验规则与 Rust `parse_saves`（`bdsp_core_gateway/src/frlg.rs`）一致，样例后端和编辑框共用。
 */
import type { FrlgPlanRequest, FrlgSave, FrlgSaves } from '../contract/types';
import { VERSIONS } from '../data/versions';
import { SAVE_LIMIT, SAVE_NAME_MAX } from './saves';

export type FrlgVersion = 'FR' | 'LG';
export type FrlgLanguage = 'en' | 'ja';
export type FrlgConsole = 'nx' | 'nx2';

/** 游戏键的三个部分：版本、语言与机型。 */
export interface FrlgGameParts { version: FrlgVersion; language: FrlgLanguage; console: FrlgConsole }

const SAVE_ID_MAX = 40;
const MAX_ID = 65535;

export const FRLG_VERSION_LABELS: Record<FrlgVersion, string> = { FR: VERSIONS.FR.name, LG: VERSIONS.LG.name };
export const FRLG_LANGUAGE_LABELS: Record<FrlgLanguage, string> = { en: '英文', ja: '日文' };
export const FRLG_CONSOLE_LABELS: Record<FrlgConsole, string> = { nx: 'Switch', nx2: 'Switch 2' };

/** 组合游戏键，如 `{LG, ja, nx2}` → `lg_jpn_nx2`。 */
export function frlgGameKey({ version, language, console }: FrlgGameParts): string {
  return `${version.toLowerCase()}${language === 'ja' ? '_jpn' : ''}_${console}`;
}

/** 拆分游戏键；不是火红叶绿的键返回 null。 */
export function frlgGameParts(game: string): FrlgGameParts | null {
  const match = /^(fr|lg)(_jpn)?_(nx2?)$/.exec(game);
  if (!match) return null;
  return { version: match[1].toUpperCase() as FrlgVersion, language: match[2] ? 'ja' : 'en', console: match[3] as FrlgConsole };
}

/** 存档的版本，键无效时按火红。 */
export const frlgSaveVersion = (save: Pick<FrlgSave, 'game'>): FrlgVersion => frlgGameParts(save.game)?.version ?? 'FR';

/** 「火红英文版，Switch 2」形式的游戏说明，未知的键原样返回。 */
export function frlgGameLabel(game: string): string {
  const parts = frlgGameParts(game);
  if (!parts) return game;
  return `${FRLG_VERSION_LABELS[parts.version]}${FRLG_LANGUAGE_LABELS[parts.language]}版，${FRLG_CONSOLE_LABELS[parts.console]}`;
}

const validId = (value: unknown) => Number.isInteger(value) && (value as number) >= 0 && (value as number) <= MAX_ID;

/** 单个存档的问题，没有问题返回 null。`games` 为后端支持的游戏键。 */
export function frlgSaveError(save: FrlgSave, games: readonly string[]): string | null {
  const name = save.name.trim();
  if (!name) return '请填写存档名称。';
  if ([...name].length > SAVE_NAME_MAX) return `存档名称不得超过 ${SAVE_NAME_MAX} 个字。`;
  if (!games.includes(save.game)) return '尚不支持此版本、语言与机型的组合。';
  if (!validId(save.tid) || !validId(save.sid)) return 'TID 与 SID 须为 0 至 65535 的整数。';
  return null;
}

/** 整个列表的问题，没有问题返回 null。 */
export function frlgSavesError(value: FrlgSaves, games: readonly string[]): string | null {
  if (!value.saves.length || value.saves.length > SAVE_LIMIT) return `存档数量须为 1 至 ${SAVE_LIMIT} 个。`;
  const ids = value.saves.map((save) => save.id.trim());
  if (ids.some((id) => !id || [...id].length > SAVE_ID_MAX)) return '存档编号无效。';
  if (new Set(ids).size !== ids.length) return '存档编号重复。';
  for (const save of value.saves) {
    const error = frlgSaveError(save, games);
    if (error) return `${save.name.trim() || '未命名存档'}：${error}`;
  }
  if (!ids.includes(value.active.trim())) return '当前存档不在列表之中。';
  return null;
}

/** 去除名称和编号的首尾空白，只保留已知字段，保存前调用。 */
export function normalizeFrlgSaves(value: FrlgSaves): FrlgSaves {
  return {
    active: value.active.trim(),
    saves: value.saves.map(({ id, name, game, tid, sid }) => ({ id: id.trim(), name: name.trim(), game, tid, sid })),
  };
}

export function activeFrlgSave(value: FrlgSaves | null | undefined): FrlgSave | undefined {
  return value?.saves.find((save) => save.id === value.active);
}

/**
 * 设置里还没有存档时显示的缺省存档：沿用上次启动保存的请求中的游戏与 ID，没有则为火红英文版 Switch、ID 为 0。
 * 只用于显示和搜索，玩家改动存档后才写入设置。
 */
export function defaultFrlgSaves(request: Partial<FrlgPlanRequest> | undefined, games: readonly string[]): FrlgSaves {
  const game = request?.game && games.includes(request.game) ? request.game : games[0] ?? 'fr_nx';
  const tid = validId(request?.tid) ? (request?.tid as number) : 0;
  const sid = validId(request?.sid) ? (request?.sid as number) : 0;
  return { active: '1', saves: [{ id: '1', name: '存档 1', game, tid, sid }] };
}

/** 新存档：编号取未用过的最小数字，名称取未用过的「存档 N」，版本与 ID 沿用当前存档（与珍钻复刻 `newSave` 相同）。 */
export function newFrlgSave(value: FrlgSaves): FrlgSave {
  const used = new Set(value.saves.map((save) => save.id));
  let n = 1;
  while (used.has(String(n))) n++;
  const names = new Set(value.saves.map((save) => save.name));
  let k = value.saves.length + 1;
  while (names.has(`存档 ${k}`)) k++;
  const base = activeFrlgSave(value) ?? value.saves[0];
  return { id: String(n), name: `存档 ${k}`, game: base?.game ?? 'fr_nx', tid: base?.tid ?? 0, sid: base?.sid ?? 0 };
}
