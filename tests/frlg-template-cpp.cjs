const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture, explicitLegacy, legacyContract } = require('./frlg-generator-fixture.cjs');

test('native FRLG main templates preserve explicit legacy routes and all run options', async t => {
  const fixture = loadFixture('frlg-template-reference.zip');
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '模板 配置-'));
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, row] of fixture.reference.cases.entries()) await t.test(row.id, async () => {
      const store = path.join(directory, `${index}.json`);
      if (row.store !== null) fs.writeFileSync(store, JSON.stringify(row.store));
      const call = () => client.call('frlg.configure_template', { plan: row.plan, options: explicitLegacy(row.options),
        template: fixture.blob(row.source).toString('utf8'), calibrationStore: store });
      if (row.error) await assert.rejects(call, error => error.code === 'INVALID_ARGUMENT' && error.message === row.error.message);
      else {
        const result = await call();
        const flags = { ignoreOldCache: row.store !== null };
        assert.deepEqual(legacyContract({ options: result.options }, flags), legacyContract({ options: row.effective_options }, flags));
        assert.deepEqual(legacyContract({ precalibration: { ...result.precalibration, source_path: '<STORE>' } }, flags), legacyContract({ precalibration: row.precalibration }, flags));
        if (row.store !== null) assert.equal(result.precalibration.loaded, null);
        if (row.options.update_precalibration) {
          assert.match(result.text, /\$消耗帧实际执行修正量 = \$消耗帧预校准修正/);
          assert.doesNotMatch(result.text, /\$消耗帧实际执行修正量 \+= \$消耗帧预校准修正/);
        } else assert.equal(createHash('sha256').update(result.text).digest('hex'), row.text, 'exact unchanged main-template text');
      }
    });
  } finally {
    await client.close();
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
