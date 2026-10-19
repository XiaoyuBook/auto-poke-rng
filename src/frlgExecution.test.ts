// @vitest-environment jsdom
import { afterEach, expect, it } from 'vitest';
import { loadFrlgRunOptions, frlgEffectiveRunOptions, normalizeFrlgControllerOptions } from './frlgExecution';
afterEach(() => localStorage.clear());
it('migrates missing/old settings, persists V2 and keeps unrelated route preferences', () => {
  for (const value of [null, {}, { controller_version: 1, precalibration_frame_ns2: 1631, seed_startup_scheme: 1, update_precalibration: true }]) {
    localStorage.setItem('auto-poke-frlg-run:old', JSON.stringify(value));
    const result = loadFrlgRunOptions('old');
    expect(result).toMatchObject({ controller_version: 2, controller_selection_version: 2, policy_version: 3, tv_adv_per_frame: 313 });
    expect(result).not.toHaveProperty('precalibration_frame_ns2');
    expect(JSON.parse(localStorage.getItem('auto-poke-frlg-run:old')!)).toEqual(result);
    if (value?.controller_version === 1) expect(result).toMatchObject({ seed_startup_scheme: 1, update_precalibration: true });
  }
});
it('honors only a new explicit legacy choice and normalizes the outgoing request again', () => {
  const explicit = { controller_version: 1 as const, controller_selection_version: 2 as const, precalibration_frame_ns2: 1631 };
  expect(normalizeFrlgControllerOptions(explicit)).toEqual(explicit);
  const route = { method: 'Wild4', category: 'Wild', location: 'Cerulean Cave 1F' };
  expect(frlgEffectiveRunOptions(route, { controller_version: 1 })).toMatchObject({ controller_version: 2, tv_adv_per_frame: 313 });
  expect(frlgEffectiveRunOptions(route, explicit)).toMatchObject(explicit);
});
