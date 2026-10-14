const { test } = require('node:test');
const assert = require('node:assert/strict');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const reference = require('./fixtures/frlg-cpp-planner-reference.json');
test('native FRLG planner preserves frozen full results, ordering, errors and warm runs', async () => {
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const row of reference.cases) {
      if (row.error) {
        await assert.rejects(client.call(row.method, row.input, 120000), error => {
          assert.equal(error.message, row.error.message, row.id);return true;
        });
      } else {
        const actual = await client.call(row.method, row.input, 120000);
        if (row.method === 'frlg.validate') { assert.match(actual.source, /frlg$/);delete actual.source; }
        assert.deepEqual(actual, row.result, row.id);
      }
    }
    const golden = reference.cases.find(r => r.id === 'golden/golbat');
    assert.deepEqual(await client.call('frlg.search', golden.input), golden.result);
  } finally { await client.close(); }
});
