import { describe, expect, it } from 'vitest';
import type { StaticQuery } from '../contract/types';
import vectors from '../../../crates/test_corpus/rng/pokefinder_vectors.json';
import catalog from '../../sample-assets/iv-species-bdsp.json';
import { NATURES, speciesById } from '../data/game';
import { sampleIvs, sampleStatic, sampleTidRows } from './rng';

describe('样例推算与网关同源', () => {
  it('Seed 1/2 的 Adv 1 与网关用例的号码、走时一致', () => {
    // 数值取自 crates/bdsp_core_gateway/src/data/tid.rs 的 manual_tid_only_reports_arrival_with_a_measurement。
    const [zero, one] = sampleTidRows(['1', '2'], 2, 0, 1_000);
    expect(zero).toMatchObject({ adv: 0, elapsedMs: 0, arrivalAt: 1_000 });
    expect(one).toMatchObject({ adv: 1, display: 485707, elapsedMs: 12_285, arrivalAt: 13_285 });
  });
  it('锚点之前不计时，之后从零累计，手填 Seed 不给时刻', () => {
    const rows = sampleTidRows(['95A74698209C935D', '4FC98DC36EBBDFBE'], 200, 57);
    expect(rows.slice(0, 57).every((row) => row.elapsedMs === null)).toBe(true);
    expect(rows[57].elapsedMs).toBe(0);
    for (const [i, row] of rows.entries()) {
      expect(row.arrivalAt).toBeUndefined();
      expect(row.tsv).toBe((row.tid ^ row.sid) >>> 4);
      if (i > 57) { const step = row.elapsedMs! - rows[i - 1].elapsedMs!; expect(step).toBeGreaterThanOrEqual(3_284); expect(step).toBeLessThanOrEqual(12_286); }
    }
    expect(rows.find((row) => row.display === 123)?.adv).toBe(157);
  });
  // 与正式实现共用同一份 PokeFinder 标准结果，样例因此不会给出与实际不符的数值。
  const cases = vectors.static.filter(({ template: t }) => speciesById.has(t.species));
  it.each(cases.map((c) => [c.name, c] as const))('定点推算与 PokeFinder 标准结果一致：%s', (_, c) => {
    const q: StaticQuery = { seed0: c.seed[0], seed1: c.seed[1], initialAdv: c.initialAdvances, extraAdv: c.maxAdvances, offset: 0, species: c.template.species, lead: 'none',
      filter: { shiny: c.shinyFilter === null ? 'any' : (['none', 'star', 'square'] as const)[c.shinyFilter] } };
    const job = sampleStatic(q, vectors.profile), rows = job.scan(0, job.total).slice(0, c.take ?? undefined);
    expect(rows).toHaveLength(c.rows.length);
    c.rows.forEach((want, i) => expect(rows[i]).toMatchObject({
      adv: want.advances, ivs: want.ivs, nature: NATURES[want.nature], ability: want.ability, shiny: ['none', 'star', 'square'][want.shiny],
      gender: ['male', 'female', 'genderless'][want.gender], height: want.height, weight: want.weight,
      ec: want.ec.toString(16).toUpperCase().padStart(8, '0'), pid: want.pid.toString(16).toUpperCase().padStart(8, '0'),
    }));
  });
  it('分段推算与一次算完结果相同', () => {
    const job = sampleStatic({ seed0: '52894F4C57C832DD', seed1: 'FB09215F46310E06', initialAdv: 0, extraAdv: 40_000, offset: 0, species: 493, lead: 'none', filter: { shiny: 'either' } }, { tid: 12345, sid: 54321 });
    const whole = job.scan(0, job.total), parts = Array.from({ length: 5 }, (_, i) => job.scan(i * 9_000, 9_000)).flat();
    expect(whole.length).toBeGreaterThan(0);
    expect(parts).toEqual(whole);
    // 命运相遇的宝可梦出闪时一律为方闪。
    expect(new Set(whole.map((row) => row.shiny))).toEqual(new Set(['square']));
  });
  // 三组标准结果分别覆盖单次观测、多次观测、个性与觉醒力量。
  it.each(vectors.ivReverse.map((c, i) => [i, c] as const))('个体值反推与标准结果一致：第 %i 组', (_, c) => {
    const input = c.input as Parameters<typeof sampleIvs>[1], rows = sampleIvs(catalog.species[input.species - 1].slice(1) as number[], input);
    expect(rows).toHaveLength(c.rows.length);
    c.rows.forEach((want, i) => expect(rows[i]).toMatchObject(want));
  });
});
