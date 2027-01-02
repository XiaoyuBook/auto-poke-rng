/**
 * 剑盾玩家存档：校验、卡片 ID 换算与新建。
 * 校验规则与 Rust `check_saves`（`bdsp_core_gateway/src/swsh/settings.rs`）一致，样例后端和编辑框共用。
 */
import type { SwshSave, SwshSaves, SwshVersion } from '../contract/types';
import { SAVE_LIMIT, SAVE_NAME_MAX } from './saves';

const SAVE_ID_MAX = 40;
const MAX_ID = 65535;

export const SWSH_VERSION_LABELS: Record<SwshVersion, string> = { SW: '剑', SH: '盾' };

const validId = (value: number) => Number.isInteger(value) && value >= 0 && value <= MAX_ID;

/**
 * SPEC-SWSH：由内部 TID/SID 换算训练家卡上显示的 6 位 ID，只供玩家核对，不保存。
 * 任何一个不合法时返回 null。
 */
export function cardId(tid: number, sid: number): string | null {
  return validId(tid) && validId(sid) ? String((sid * 65536 + tid) % 1_000_000).padStart(6, '0') : null;
}

/** 单个存档的问题，没有问题返回 null。还没填的编号记为 `NaN`。 */
export function swshSaveError(save: SwshSave): string | null {
  const name = save.name.trim();
  if (!name) return '请填写存档名称。';
  if ([...name].length > SAVE_NAME_MAX) return `存档名称不得超过 ${SAVE_NAME_MAX} 个字。`;
  if (!(save.version in SWSH_VERSION_LABELS)) return '请选择游戏版本。';
  const ids = [['TID', save.tid], ['SID', save.sid]] as const;
  for (const [label, value] of ids) if (Number.isNaN(value)) return `请填写内部 ${label}。`;
  for (const [label, value] of ids) if (!validId(value)) return `内部 ${label} 最大为 65535。训练家卡上的 6 位 ID 不能填在这里。`;
  return null;
}

/** 整个列表的问题，没有问题返回 null。列表可以为空。 */
export function swshSavesError(value: SwshSaves): string | null {
  if (value.saves.length > SAVE_LIMIT) return `存档最多 ${SAVE_LIMIT} 个。`;
  const ids = value.saves.map((save) => save.id);
  if (ids.some((id) => !id.trim() || [...id].length > SAVE_ID_MAX)) return '存档编号无效。';
  if (new Set(ids).size !== ids.length) return '存档编号重复。';
  for (const save of value.saves) {
    const error = swshSaveError(save);
    if (error) return `${save.name.trim() || '未命名存档'}：${error}`;
  }
  if (value.saves.length ? !ids.includes(value.active) : value.active !== '') return '当前存档不在列表之中。';
  return null;
}

/** 去除名称首尾空白，只保留已知字段，保存前调用。 */
export function normalizeSwshSaves(value: SwshSaves): SwshSaves {
  return {
    active: value.active,
    saves: value.saves.map(({ id, name, version, tid, sid, shinyCharm, markCharm }) => ({ id, name: name.trim(), version, tid, sid, shinyCharm, markCharm })),
  };
}

export const activeSwshSave = (value: SwshSaves | null | undefined): SwshSave | undefined => value?.saves.find((save) => save.id === value.active);

/** 新存档：编号与名称取未用过的。SPEC-SWSH：内部 TID/SID 留空，由玩家填写，不沿用别的存档也不填 0。 */
export function newSwshSave(value: SwshSaves): SwshSave {
  const ids = new Set(value.saves.map((save) => save.id)), names = new Set(value.saves.map((save) => save.name));
  let n = 1;
  while (ids.has(String(n))) n++;
  let k = value.saves.length + 1;
  while (names.has(`存档 ${k}`)) k++;
  return { id: String(n), name: `存档 ${k}`, version: activeSwshSave(value)?.version ?? 'SW', tid: NaN, sid: NaN, shinyCharm: false, markCharm: false };
}
