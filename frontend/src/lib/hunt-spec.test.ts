import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { TargetFilter } from '../contract/types';
import { HuntConfigView } from '../pages/Hunt';
import { ScriptStage, SeedParams } from '../pages/HuntStage';
import { TargetPanel } from '../pages/HuntTarget';
import { SeedPick } from '../ui/SeedPick';
import { DEFAULT_HUNT_DELAY, DEFAULT_HUNT_PROFILE, huntTransitionHint, normalizeHuntConfig } from './hunt';
import { activeFields, emptyGroup, groupConflicts, groupParts, normalizeSizeRange, normalizeTargetFilter } from './target';
import { SPECIES } from '../data/game';
import { fmtInt } from './format';

type HuntConfigInput = Parameters<typeof normalizeHuntConfig>[0];
const base: HuntConfigInput = {
  target: { species: 493, groups: [{ shiny: 'either' }] }, seedConfigId: 'config_bebe.json',
  range: 100_000, maxWait: 500, start: 'capture', loop: { kind: 'once' },
  delay: DEFAULT_HUNT_DELAY, scripts: {}, starterAuto: false, shinyThresholdSec: 4,
  escapeContinue: false, correction: { maxAdv: 900_000, attempts: 2, onFail: 'nextRound', reseedAttempts: 1 },
  transitionReserve: 500_000,
};

function renderConfig(patch: Partial<HuntConfigInput>) {
  const cfg = normalizeHuntConfig({ ...base, ...patch });
  return renderToStaticMarkup(createElement(HuntConfigView, {
    cfg, savedConfig: cfg, setCfg: () => {}, dirty: false, applySaved: () => {},
  }));
}

const viaConfig = {
  id: 'config_starter_room.json', kind: 'transition' as const, roi: { x: 1, y: 2, w: 16, h: 16 },
  threshold: 0.8, hasTemplate: true, onePkNpc: false, npc: 0, usedBy: [],
  advanced: { timeDelay: 0, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 },
};

describe('定点配置行为规格', () => {
  // SPEC-02: 零禁用，任意正数预留都在包含等号的近端进入过场。
  it('预留为 0 时只走普通过帧', () => {
    expect(huntTransitionHint(0)).toBe('设为 0 时不过场，按普通过帧处理。');
  });

  it.each([1, 500, 100_000, 500_000])('预留 %i 帧时，先过帧逼近预留，再进过场', (reserve) => {
    const hint = huntTransitionHint(reserve);
    expect(hint).toBe(`距目标 ${fmtInt(reserve)} 帧以内即过场；更远时先以过帧脚本推进至此范围，校正后再过场。`);
  });

  // SPEC-03: 过场配置开着和关着都能编辑、能用，两种采法各写明采几眨。
  it.each([false, true])('过场配置写明两种采法各记录几次眨眼，开关可改（%s）', (onePkNpc) => {
    const html = renderToStaticMarkup(createElement(SeedParams, { c: { ...viaConfig, onePkNpc } }));
    expect(html).toContain('过场后有宝可梦走动时开启，记录 20 次眨眼；关闭时记录 7 次');
    const toggle = html.match(/<input[^>]*data-testid="par-onepk"[^>]*>/)![0];
    expect(toggle.includes('checked=""')).toBe(onePkNpc);
    expect(toggle).not.toContain('disabled');
  });

  // SPEC-03: 时间延迟等五项只有「1 PK NPC 校正」成功后才读。关着时收起，时间延迟没填好会挡住开始，仍要露出来改。
  // 固定用的那几份只读，跟着开关显示。逐个走完开关、对错、用途和锁定的组合。
  it.each([false, true].flatMap((onePkNpc) => [0, 0.25, -1, NaN, Infinity].flatMap((timeDelay) =>
    (['normal', 'tid', 'transition'] as const).flatMap((kind) => [false, true].map((locked) => ({ onePkNpc, timeDelay, kind, locked }))))))(
    '开关 $onePkNpc、时间延迟 $timeDelay、$kind、锁定 $locked 时五项时序参数同进同出', ({ onePkNpc, timeDelay, kind, locked }) => {
      const c = { ...viaConfig, kind, onePkNpc, advanced: { ...viaConfig.advanced, timeDelay }, ...(locked ? { locked: ['advanced' as const] } : {}) };
      const html = renderToStaticMarkup(createElement(SeedParams, { c }));
      const bad = !locked && !(Number.isFinite(timeDelay) && timeDelay >= 0);
      expect(html).toContain('NPC 数');
      expect(html).toContain('1 PK NPC 校正');
      for (const label of ['时间延迟', '帧数延迟', '帧数延迟 2', 'Timeline NPC 数', '宝可梦 NPC 数']) expect(html.includes(`<span>${label}</span>`), label).toBe(onePkNpc || bad);
      expect(html.includes('时间延迟须为不小于 0 的秒数')).toBe(bad);
      expect(/<input/.test(html)).toBe(!locked);
    });

  // SPEC-03: 配置列表的数量和顺序不能造成隐式选择，失效 ID 也不能偷偷换文件。
  it.each([0, 1, 3].flatMap((count) => [undefined, 'deleted.json'].map((id) => ({ count, id }))))(
    '有 $count 份过场配置且保存 ID 为 $id 时需要显式选择', ({ count, id }) => {
      const list = Array.from({ length: count }, (_, i) => i ? { ...viaConfig, id: `other-${i}.json` } : viaConfig);
      const html = renderToStaticMarkup(createElement(SeedPick, { id, list, kinds: ['transition'], scope: 'hunt.transition', testId: 'transition-config', label: '过场后用的测种配置', placeholder: '请选择过场配置', onPick: () => {} }));
      expect(html).toContain(id ? 'deleted（未找到）' : '请选择过场配置');
      expect(html).not.toContain('config_starter_room');
      // 没有选中的配置时，框眼睛和新增都没有对象。
      for (const name of ['edit', 'new']) expect(html.match(new RegExp(`<button[^>]*data-testid="transition-config-${name}"[^>]*>`))![0]).toContain('disabled');
    },
  );

  // SPEC-20: 历史录像路径（含不合法值）全部忽略，其余插槽以及显式 false 不变。
  it.each(['C:/old/record.ecs', null, 42, { invalid: true }].flatMap((record) =>
    [undefined, true, false].map((enabled) => ({ record, enabled })),
  ))('去掉历史录像槽，保留自动录像设置 $enabled', ({ record, enabled }) => {
    const scripts = { seed: 'seed.ecs', sync_switch: 'switch.ecs', sync_shiny: 'shiny.ecs' };
    const config = { ...base, autoRecordOnShiny: enabled, scripts: { ...scripts, record } };
    const saved = normalizeHuntConfig(config);
    expect(saved).toEqual({ ...config, autoRecordOnShiny: enabled ?? true, scripts, profile: DEFAULT_HUNT_PROFILE });
    expect(config.scripts.record).toEqual(record);
    expect(normalizeHuntConfig(saved)).toEqual(saved);
  });

  // SPEC-09: 全范围 0–255 的身高/体重不算体型筛选，规范化后应与界面摘要和有效字段保持一致。
  it('规范化目标条件会清除 0–255 全范围的身高/体重并保留真正收窄的区间', () => {
    const SEED = 0x5eed0909;
    let state = SEED;
    const nextInt = (max: number) => {
      state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
      return state % max;
    };
    const genRange = (): [number, number] | undefined => {
      switch (nextInt(6)) {
        case 0: return undefined;
        case 1: return [0, 255];
        case 2: return [0, 254];
        case 3: return [1, 255];
        case 4: {
          const v = nextInt(256);
          return [v, v];
        }
        default: {
          const a = nextInt(256);
          const b = nextInt(256);
          return [Math.min(a, b), Math.max(a, b)];
        }
      }
    };
    const narrows = (r?: [number, number]) => r !== undefined && (r[0] > 0 || r[1] < 255);

    const cases: TargetFilter[][] = [
      // 实机复现反例：残留 [0, 255] 的身高/体重字段。
      [{ shiny: 'either', height: [0, 255] }],
      [{ shiny: 'either', weight: [0, 255] }],
      [{ shiny: 'either', height: [0, 255], weight: [0, 255] }],
      [{ shiny: 'either', height: [0, 255] }, { shiny: 'star', weight: [0, 255] }],
      // 边界区间。
      [{ shiny: 'either', height: [0, 254] }],
      [{ shiny: 'either', height: [1, 255] }],
      [{ shiny: 'either', weight: [0, 0] }],
      [{ shiny: 'either', weight: [255, 255] }],
      [{ shiny: 'either', height: [0, 255], weight: [0, 254] }],
    ];
    for (let i = 0; i < 100; i += 1) {
      const len = 1 + nextInt(4);
      const groups: TargetFilter[] = [];
      for (let j = 0; j < len; j += 1) {
        const g: TargetFilter = { shiny: 'either' };
        const h = genRange();
        const w = genRange();
        if (h) g.height = h;
        if (w) g.weight = w;
        groups.push(g);
      }
      cases.push(groups);
    }

    for (const [idx, groups] of cases.entries()) {
      const original = groups.map((g) => ({
        ...g,
        ...(g.height ? { height: [...g.height] as [number, number] } : {}),
        ...(g.weight ? { weight: [...g.weight] as [number, number] } : {}),
      }));
      const input: HuntConfigInput = { ...base, target: { species: 481, groups } };
      const normalized = normalizeHuntConfig(input);
      expect(input.target.groups, `seed=${SEED} case=${idx} 不应修改原草稿`).toEqual(original);
      expect(normalized.target.groups, `seed=${SEED} case=${idx}`).toHaveLength(groups.length);
      normalized.target.groups.forEach((g, gi) => {
        const src = groups[gi]!;
        expect(g.height, `seed=${SEED} case=${idx} group=${gi} height`).toEqual(narrows(src.height) ? src.height : undefined);
        expect(g.weight, `seed=${SEED} case=${idx} group=${gi} weight`).toEqual(narrows(src.weight) ? src.weight : undefined);
        expect(g.height !== undefined).toBe(activeFields(g).includes('height'));
        expect(g.weight !== undefined).toBe(activeFields(g).includes('weight'));
        expect(g.height !== undefined).toBe(groupParts(g).some((p) => p.k === 'height'));
        expect(g.weight !== undefined).toBe(groupParts(g).some((p) => p.k === 'weight'));
      });
      expect(normalizeHuntConfig(normalized), `seed=${SEED} case=${idx} 幂等`).toEqual(normalized);
    }

    // 目标面板中 RangePair 的边界：null/undefined 或回到 0–255 均应清除为 undefined，避免写回残留区间。
    expect(normalizeSizeRange(null, null)).toBeUndefined();
    expect(normalizeSizeRange(undefined, 255)).toBeUndefined();
    expect(normalizeSizeRange(0, undefined)).toBeUndefined();
    expect(normalizeSizeRange(0, 255)).toBeUndefined();
    expect(normalizeSizeRange(0, 254)).toEqual([0, 254]);
    expect(normalizeSizeRange(1, 255)).toEqual([1, 255]);
    expect(normalizeSizeRange(1, null)).toEqual([1, 255]);
    expect(normalizeSizeRange(null, 254)).toEqual([0, 254]);
    expect(Object.hasOwn(normalizeTargetFilter({ shiny: 'either', height: [0, 255], weight: [0, 255] }), 'height')).toBe(false);
    expect(Object.hasOwn(normalizeTargetFilter({ shiny: 'either', height: [0, 255], weight: [0, 255] }), 'weight')).toBe(false);
  });
});

// SPEC-21/32：原版 5d926c9 的 _STATIC_TEMPLATE_ROWS 独立列出保底数。目标提示必须与生成预设一致。
it('目标条件只在条件组不可能满足时提示无法命中', () => {
  for (const sp of SPECIES) {
    for (const group of [emptyGroup(sp.id), { shiny: 'star' as const }, { gender: 'genderless' as const }]) {
      const html = renderConfig({ target: { species: sp.id, groups: [group] } });
      expect(html.includes('无法命中'), `#${sp.id} ${JSON.stringify(group)}`).toBe(groupConflicts(sp.id, group).length > 0);
    }
  }
});

it('原版全部定点预设在条件里显示正确的保底 V 数', () => {
  const none = [133, 387, 390, 393, 440, 442, 447, 479];
  const three = [138, 140, 142, 144, 145, 146, 150, 151, 243, 244, 245, 249, 250, 345, 347, 377, 378, 379, 380, 381,
    382, 383, 384, 385, 408, 410, 425, 480, 481, 482, 483, 484, 485, 486, 487, 488, 491, 492, 493];
  for (const species of [...none, ...three]) {
    const value = { species, groups: [{ ivMin: [31, 0, 0, 0, 0, 0], characteristicIds: [1] }] };
    const html = renderToStaticMarkup(createElement(TargetPanel, { value, at: 0, onChange: () => {} }));
    const shown = none.includes(species) ? [] : ['保底 3V，即至少 3 项为 31。', '保底 3V 的宝可梦最高个体值必为 31，仅会出现以下 6 种个性，符合其一即可。'];
    expect([...new Set(html.match(/保底 \d+V[^。]*。/g) ?? [])].sort(), `#${species}`).toEqual(shown.sort());
  }
});

// SPEC-02: 过场预留帧数随过场脚本在舞台「脚本 → 过场」启用，按预留值区分禁用与正数提示且不重复展示。
it('过场预留帧数随过场脚本启用，按预留值区分禁用与说明且不重复提示', () => {
  const reserves = [0, 1, 500, 500_000, 2_147_483_647, 4_294_967_295];
  const scripts = [undefined, null, '', '达克莱伊过场.txt', 'subdir/custom.ecs'] as const;
  const noopLoad = { files: [], loading: false, error: '', reload: () => {} };
  for (const [species, starterAuto] of [[493, false], [393, false], [393, true]] as const) {
    const managed = starterAuto && species === 393;
    for (const transition of scripts) {
      for (const transitionReserve of reserves) {
        const cfg = normalizeHuntConfig({
          ...base,
          target: { species, groups: [{ shiny: 'either' }] },
          starterAuto,
          scripts: transition === undefined ? {} : { transition },
          transitionReserve,
        });
        const p = {
          cfg, set: () => {}, setScript: () => {}, starter: managed, canStarter: species === 393, syncText: '',
          threshold: 4, delay: { ...DEFAULT_HUNT_DELAY, nextEstimate: 100 }, setDelay: () => {},
          restore: () => {}, openDelay: () => {}, byId: () => undefined, badTime: undefined, eyeId: cfg.seedConfigId,
          seedCfgs: [], focus: null, editScope: undefined, bad: { target: false, eye: false, scripts: false, timing: false, more: false, seed: false },
          rows: { record: null, wake: null, search: null },
          escapeHint: '', starterNote: '御三家全自动使用内置脚本。', optsEl: null, statusEl: null, startEl: null, modals: null,
          zeroNeed: false, saveNote: '',
        };
        const html = renderToStaticMarkup(createElement(ScriptStage, {
          p, load: noopLoad, slot: 'transition', setSlot: () => {}, flash: 0,
        }));
        const enabled = !managed && Boolean(transition);
        const tag = `sp=${species} starter=${starterAuto} script=${String(transition)} reserve=${transitionReserve}`;
        expect(html.includes('data-testid="transition-part"'), tag).toBe(!managed);
        expect(html.includes('data-testid="transition-reserve"'), tag).toBe(!managed);
        if (managed) {
          expect(html, tag).toContain('沿用内置脚本');
          continue;
        }
        expect(html.includes('<fieldset disabled="">'), tag).toBe(!enabled);
        expect(html, tag).toContain(`value="${transitionReserve}"`);
        expect(html, tag).toContain('aria-label="过场预留帧数"');
        const hint = huntTransitionHint(transitionReserve);
        if (enabled) {
          expect(html.split(hint).length - 1, tag).toBe(1);
          expect(html.includes('选定过场脚本后生效。'), tag).toBe(false);
          expect(html.includes('过场后须据此重新校正，请选择一份。'), tag).toBe(transitionReserve > 0);
        } else {
          expect(html, tag).toContain('选定过场脚本后生效。');
          expect(html.includes(hint), tag).toBe(false);
          expect(html.includes('过场后须据此重新校正，请选择一份。'), tag).toBe(false);
        }
      }
    }
  }
});
