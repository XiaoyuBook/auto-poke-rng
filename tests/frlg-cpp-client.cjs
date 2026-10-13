const { test } = require('node:test');
const assert = require('node:assert/strict');
const { FrlgRngClient } = require('../electron/frlg-rng-client.cjs');
const plan = require('./fixtures/frlg-golbat-plan.json');

test('production FRLG planning uses C++ even when Python cannot be launched', async () => {
  const previous = process.env.AUTO_POKE_PYTHON;
  process.env.AUTO_POKE_PYTHON = 'Z:/no-python/python.exe';
  const client = new FrlgRngClient();
  try {
    assert.equal((await client.call('validate', plan.request)).valid, true);
    assert.deepEqual(await client.call('search', plan.request), plan);
    assert.equal(client.child, null, 'project-generation Python worker stays idle during planning');
    assert.ok(client.native.child.spawnargs.some(arg => arg.endsWith('poke-runtime.exe')));
  } finally {
    await client.close();
    if (previous === undefined) delete process.env.AUTO_POKE_PYTHON; else process.env.AUTO_POKE_PYTHON = previous;
  }
});

test('missing C++ planner fails explicitly instead of falling back to Python', async () => {
  const client = new FrlgRngClient({ executable: 'Z:/no-native/poke-runtime.exe' });
  try { await assert.rejects(client.call('search', plan.request), /运行时尚未构建/); }
  finally { await client.close(); }
});

test('cancelled planning cannot retain its result or contaminate an immediate retry', async () => {
  const client = new FrlgRngClient();
  try {
    const first = client.call('search', { ...plan.request, min_advances: 0, max_advances: 10000 });
    const cancelled = assert.rejects(first, /取消/);
    await client.close();
    await cancelled;
    assert.equal(client.lastPlan, null);
    assert.deepEqual(await client.call('search', plan.request), plan);
    await assert.rejects(client.call('prepare', { request: { ...plan.request, tid: 1 } }), /方案已失效/);
  } finally { await client.close(); }
});
