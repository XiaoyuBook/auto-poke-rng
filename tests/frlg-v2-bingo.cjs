const { test } = require('node:test');
const assert = require('node:assert/strict');
const { FrlgV2Bingo } = require('../electron/frlg-v2-bingo.cjs');
const sent = { seed_ms: 55790, f1: 0, tv: 44, f2: 76, menu: false };
const evidence = (seed, r, q = 0) => ({ joint_known: true, confidence: 'independent_landing', seed_index_known: seed !== null,
  seed_error: seed, adv_error: q * 313 + r, q, r });
const decision = (seq, observation, request = sent, extra = {}) => ({ attempts: seq, run_attempts: seq, evidence_epoch_start: 0,
  round_id: `attempt-${seq}`, last_executed_request: request, next_request: request, observation, ...extra });
const total = state => state.grid.flat().reduce((sum, cell) => sum + cell.count, 0);

test('V2 Bingo scopes actual observations to one request and window without legacy prediction or voting', () => {
  const view = new FrlgV2Bingo();
  let state = view.observe(decision(1, evidence(1, 64, 1)));
  assert.equal(total(state), 1); assert.equal(state.current.hitFrame, 377);
  assert.equal(state.current.frame, 64); assert.equal(state.axes.frame.at(-1), 64);
  assert.equal(state.grid.flat().find(cell => cell.seed === 1 && cell.frame === 64).count, 1);
  assert.equal(state.prediction, undefined); assert.equal(state.stable.type, 0); assert.equal(state.calibration, undefined);
  assert.deepEqual(view.observe(decision(1, evidence(1, 64, 1))), state, 'repeated reports do not multiply an attempt');
  assert.deepEqual(view.start({ seq: 1, request: sent }), state, 'a late duplicate begin cannot hide a completed landing');
  const candidate = { ...sent, f2: 74 };
  state = view.start({ seq: 2, request: candidate });
  assert.equal(total(state), 0); assert.equal(state.current.hasPoint, false); assert.equal(state.current.pending, true);
  state = view.observe(decision(2, evidence(0, 1), candidate));
  assert.equal(total(state), 1); assert.equal(state.current.frame, 1);
  state = view.observe(decision(3, evidence(-1, 62), sent));
  assert.equal(total(state), 2, 'returning A keeps only actual A observations, never B projections');
  for (let seq = 4; seq <= 27; seq++) state = view.observe(decision(seq, { confidence: 'unknown' }, sent));
  assert.equal(total(state), 0); assert.equal(state.scope.completed, 24); assert.equal(state.unconfirmedCount, 24);
});

test('unknown candidates, Seed aliases, success and restore never invent a centre hit or leave a stale highlight', () => {
  const view = new FrlgV2Bingo(); view.observe(decision(1, evidence(0, 1)));
  let state = view.observe(decision(2, { confidence: 'seed_only', joint_known: false, seed_error: 0, q: null, r: null }));
  assert.equal(total(state), 1); assert.equal(state.current.hasPoint, false); assert.equal(state.tv.hasCurrent, false);
  assert.equal(state.current.seedKnown, true); assert.equal(state.current.frameKnown, false);
  state = view.observe(decision(3, evidence(null, 0, 23)));
  assert.equal(total(state), 1); assert.equal(state.scope.unlocated, 1); assert.equal(state.current.frameKnown, true);
  assert.equal(state.current.hasPoint, false); assert.equal(state.tv.cells.find(cell => cell.frame === 23).count, 1);
  assert.equal(state.current.hitFrame, 23 * 313, 'a known ADV remains visible even without a known Seed coordinate');
  state = view.observe(decision(4, evidence(0, 0), sent, { state: 'SUCCESS', action: 'SUCCESS' }));
  assert.equal(total(state), 1); assert.equal(state.current.success, true); assert.equal(state.current.hasPoint, false);
  assert.equal(state.current.seedKnown, false); assert.equal(state.current.frameKnown, false);
  assert.equal(state.scope.successes, 1);
  state = view.observe(decision(20, evidence(0, 0), sent, { evidence_epoch_start: 20, run_attempts: 0 }));
  assert.equal(total(state), 0); assert.equal(state.observed, false, 'restored rows do not become this run’s diagram evidence');
  assert.deepEqual(view.observe(decision(19, evidence(0, 0))), state, 'older reports cannot revive stale evidence');
  assert.deepEqual(view.observe(decision(21, evidence(0, 0), sent, { evidence_epoch_start: 22 })), state, 'an invalid epoch cannot inject evidence');
});

test('the complete 53-round real run is a presentation audit of sent requests, not a counterfactual calibration replay', () => {
  const fixture = require('./fixtures/frlg-policy3-success-20261020.json'), view = new FrlgV2Bingo();
  const seen = [];
  for (const row of fixture.rounds) {
    view.start({ seq: row.seq, request: row.request });
    const e = row.original_evidence, success = row.original_action === 'SUCCESS';
    const observation = { ...e, confidence: e.joint_known ? 'independent_landing' : 'unknown',
      seed_error: e.seed_index === null ? null : e.seed_index - fixture.target_seed_index };
    const input = decision(row.seq, observation, row.request, { evidence_epoch_start: 129, run_attempts: row.run_seq,
      action: row.original_action, next_request: row.original_next_request });
    const state = view.observe(input); seen.push(row);
    const sameRequest = other => ['seed_ms', 'f1', 'tv', 'f2', 'menu'].every(key => row.request[key] === other.request[key]);
    const expected = seen.filter(other => other.seq > row.seq - 24 && sameRequest(other));
    const located = expected.filter(other => other.original_evidence.joint_known && other.original_action !== 'SUCCESS');
    assert.equal(state.scope.completed, expected.length); assert.equal(total(state), located.length);
    assert.deepEqual(view.observe(input), state, 'each real round contributes at most once');
    if (success) {
      assert.equal(state.current.hasPoint, false); assert.equal(state.current.frameKnown, false);
      assert.equal(state.scope.request.seedMs, 55805); assert.equal(state.scope.request.f2, 74);
    }
  }
});
