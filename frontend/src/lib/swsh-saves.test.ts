import { describe, expect, it } from 'vitest';
import type { SwshSave, SwshSaves } from '../contract/types';
import { SAVE_LIMIT, SAVE_NAME_MAX } from './saves';
import { activeSwshSave, cardId, newSwshSave, normalizeSwshSaves, swshSaveError, swshSavesError } from './swsh-saves';

const save = (patch: Partial<SwshSave> = {}): SwshSave => ({ id: '1', name: '存档 1', version: 'SW', tid: 12345, sid: 54321, shinyCharm: false, markCharm: false, ...patch });

describe('剑盾存档（SPEC-SWSH）', () => {
  it('卡片 ID 由内部编号换算并补足 6 位，编号没填好时不显示', () => {
    expect(cardId(12345, 54321)).toBe('993401');
    expect(cardId(0, 0)).toBe('000000');
    expect(cardId(7, 0)).toBe('000007');
    expect(cardId(65535, 65535)).toBe('967295');
    for (const [tid, sid] of [[NaN, 1], [1, NaN], [65536, 0], [-1, 0], [1.5, 0]]) expect(cardId(tid, sid)).toBeNull();
  });

  it('误填的 6 位卡片 ID 被拒绝，并说明填错了什么', () => {
    expect(swshSaveError(save())).toBeNull();
    expect(swshSaveError(save({ tid: 993401 }))).toContain('6 位 ID 不能填在这里');
    expect(swshSaveError(save({ sid: 65536 }))).toContain('内部 SID 最大为 65535');
    expect(swshSaveError(save({ tid: NaN }))).toBe('请填写内部 TID。');
    expect(swshSaveError(save({ name: '  ' }))).toBe('请填写存档名称。');
    expect(swshSaveError(save({ name: '长'.repeat(SAVE_NAME_MAX + 1) }))).toContain('不得超过');
  });

  it('列表可以为空，非空时当前存档必须在列表里', () => {
    const ok = (value: SwshSaves) => expect(swshSavesError(value)).toBeNull();
    ok({ active: '', saves: [] });
    ok({ active: '2', saves: [save(), save({ id: '2' })] });
    expect(swshSavesError({ active: '1', saves: [] })).toContain('不在列表');
    expect(swshSavesError({ active: '', saves: [save()] })).toContain('不在列表');
    expect(swshSavesError({ active: '1', saves: [save(), save()] })).toBe('存档编号重复。');
    expect(swshSavesError({ active: '0', saves: Array.from({ length: SAVE_LIMIT + 1 }, (_, i) => save({ id: `${i}` })) })).toContain('最多');
    expect(swshSavesError({ active: '1', saves: [save({ tid: 70000 })] })).toContain('存档 1：');
  });

  it('新存档的内部编号留空，由玩家填写；版本沿用当前存档，编号与名称不重复', () => {
    const list: SwshSaves = { active: '2', saves: [save(), save({ id: '2', name: '存档 3', version: 'SH' })] };
    const next = newSwshSave(list);
    expect(next).toMatchObject({ id: '3', name: '存档 4', version: 'SH', shinyCharm: false, markCharm: false });
    expect([next.tid, next.sid]).toEqual([NaN, NaN]);
    expect(swshSaveError(next)).not.toBeNull();
    expect(activeSwshSave(list)?.id).toBe('2');
    expect(activeSwshSave({ active: '', saves: [] })).toBeUndefined();
  });

  it('保存前去掉名称首尾的空白，只留已知字段', () => {
    const extra = { ...save({ name: ' 主力 ' }), draft: true } as SwshSave;
    expect(normalizeSwshSaves({ active: '1', saves: [extra] })).toEqual({ active: '1', saves: [save({ name: '主力' })] });
  });
});
