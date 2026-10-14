const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture, copySource, editSource, compareFiles } = require('./frlg-generator-fixture.cjs');

for (const archive of ['frlg-generator-libraries-reference.zip', 'frlg-generator-libraries-edge-reference.zip'])
test('native generator libraries: ' + archive, async t => {
  const fixture = loadFixture(archive);
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '原生生成 库-'));
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, row] of fixture.reference.cases.entries()) await t.test(row.id, async () => {
      const directory = path.join(root, String(index));
      copySource(fixture, directory, row.removed);
      editSource(directory, row.edits);
      const call = () => client.call('frlg.materialize_libraries', { directory, stages: row.stages });
      if (row.error) await assert.rejects(call, error => error.message === row.error.message &&
        error.code === (row.error.type === 'FileNotFoundError' ? 'FILE_NOT_FOUND' : 'INVALID_ARGUMENT'));
      else {
        assert.deepEqual(await call(), row.result);
        compareFiles(fixture, directory, row.files);
      }
    });
  } finally {
    await client.close();
    fs.rmSync(root, { recursive: true, force: true });
  }
});
