const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture, copySource, editSource, explicitLegacy, legacyContract, compareLegacyFiles } = require('./frlg-generator-fixture.cjs');

test('native FRLG prepare matches complete projects from preserved local fixes', async t => {
  const fixture = loadFixture('frlg-generator-local-fixes-reference.zip');
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '完整生成 中文-'));
  const dataRoot = process.env.AUTO_POKE_FRLG_DATA;
  process.env.AUTO_POKE_FRLG_DATA = path.join(directory, 'isolated-user-data');
  const client = new RuntimeClient({ role: 'rng' });
  const compiler = new RuntimeClient({ role: 'script' });
  try {
    for (const [index, row] of fixture.reference.cases.entries()) await t.test(row.id, async () => {
      const source = path.join(directory, String(index), 'source 中文');
      const output = path.join(directory, String(index), 'output 中文');
      const calibrationStore = path.join(directory, String(index), 'store.json');
      copySource(fixture, source);
      if (row.source_edit) editSource(source, [row.source_edit]);
      if (row.store !== null) fs.writeFileSync(calibrationStore, JSON.stringify(row.store));
      const normalize = value => {
        if (typeof value === 'string') return value.replaceAll(source, '<SOURCE>').replaceAll(output, '<OUTPUT>').replaceAll(calibrationStore, '<STORE>');
        if (Array.isArray(value)) return value.map(normalize);
        if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)]));
        return value;
      };
      const call = () => client.call('frlg.prepare', { nativePlan: row.plan, request: row.plan.request,
        source, output, calibrationStore, options: explicitLegacy(row.options) });
      if (row.error) await assert.rejects(call, error => normalize(error.message) === row.error.message);
      else {
        const flags = { ignoreMain: !!row.options.update_precalibration, ignoreOldCache: row.store !== null };
        const generated = await call();
        assert.equal(generated.options.controller_version, 1);
        assert.equal(generated.options.controller_selection_version, 2);
        if (row.store !== null) {
          const manifest = JSON.parse(fs.readFileSync(generated.manifest, 'utf8'));
          assert.equal(manifest.precalibration.loaded, null, 'unknown historical totals do not auto-load');
          assert.equal(generated.options.precalibration_frame_ns1, null);
          assert.equal(generated.options.precalibration_seed_ns1, row.options.precalibration_seed_ns1);
        }
        assert.deepEqual(legacyContract(normalize(generated), flags), legacyContract(row.result, flags));
        compareLegacyFiles(fixture, output, row.files, normalize, flags);
        assert.deepEqual(await compiler.call('script.validate', {
          text: fs.readFileSync(path.join(output, 'main.ecs'), 'utf8'), name: 'main.ecs',
          scriptDir: output, rootDirectory: directory,
        }), { event: 'script.validation', valid: true }, 'complete generated project compiles natively');
      }
    });
  } finally {
    await client.close();
    await compiler.close();
    if (dataRoot === undefined) delete process.env.AUTO_POKE_FRLG_DATA;
    else process.env.AUTO_POKE_FRLG_DATA = dataRoot;
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
