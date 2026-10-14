const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture } = require('./frlg-generator-fixture.cjs');

test('native FRLG main templates preserve both controllers and all run options', async t => {
  const fixture = loadFixture('frlg-template-reference.zip');
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '模板 配置-'));
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, row] of fixture.reference.cases.entries()) await t.test(row.id, async () => {
      const store = path.join(directory, `${index}.json`);
      if (row.store !== null) fs.writeFileSync(store, JSON.stringify(row.store));
      const call = () => client.call('frlg.configure_template', { plan: row.plan, options: row.options,
        template: fixture.blob(row.source).toString('utf8'), calibrationStore: store });
      if (row.error) await assert.rejects(call, error => error.code === 'INVALID_ARGUMENT' && error.message === row.error.message);
      else {
        const result = await call();
        assert.deepEqual(result.options, row.effective_options);
        assert.deepEqual({ ...result.precalibration, source_path: '<STORE>' }, row.precalibration);
        assert.equal(createHash('sha256').update(result.text).digest('hex'), row.text, 'exact main-template text');
      }
    });
  } finally {
    await client.close();
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
