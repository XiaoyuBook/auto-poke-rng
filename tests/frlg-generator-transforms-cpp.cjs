const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture, copySource, editSource, compareFiles } = require('./frlg-generator-fixture.cjs');

test('native project overlays match preserved FRLG fixes and OCR transformations', async t => {
  const fixture = loadFixture('frlg-generator-transforms-local-fixes-reference.zip');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '原生流程 补丁-'));
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, row] of fixture.reference.cases.entries()) await t.test(row.id, async () => {
      const directory = path.join(root, String(index));
      copySource({ ...fixture, reference: { source: row.source } }, directory);
      editSource(directory, row.edits);
      const call = () => client.call('frlg.materialize_libraries', { directory, stages: [row.stage] });
      if (row.error) await assert.rejects(call, error => error.code === 'INVALID_ARGUMENT' && error.message === row.error.message);
      else assert.deepEqual((await call())[row.stage], row.result);
      compareFiles(fixture, directory, row.files);
    });
  } finally {
    await client.close();
    fs.rmSync(root, { recursive: true, force: true });
  }
});
