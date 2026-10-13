const {test} = require('node:test');
const assert = require('node:assert/strict');
const {NativeJsonl} = require('./native-jsonl.cjs');
const fixture = require('./fixtures/frlg-script-compute.json');

test('FRLG calculation EXTERN callbacks match frozen int32, game and reverse-IV inputs', async () => {
  const worker = new NativeJsonl('script');
  try {
    await worker.ready;
    const actual = await worker.call('script.compute', {calls: fixture.cases.map(({name,args}) => ({name,args}))});
    assert.equal(actual.length, fixture.cases.length);
    for (const [index, row] of fixture.cases.entries()) {
      assert.deepEqual(actual[index], row.error ? {error:row.error} : {result:row.result}, row.id);
    }
    assert.deepEqual(await worker.call('script.compute', {calls: fixture.cases.map(({name,args}) => ({name,args}))}), actual, 'repeated calls preserve every result');
    for (const row of fixture.runs) {
      const actual = await worker.call('script.compute_run', {text:row.text,source:row.source});
      assert.deepEqual(actual, {output:row.output,...(row.error ? {error:row.error} : {})}, row.id);
    }
    assert.equal(worker.stderr, '');
  } finally { await worker.close(); }
});
