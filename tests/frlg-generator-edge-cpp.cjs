const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture, copySource, editSource, explicitLegacy, legacyContract, compareLegacyFiles } = require('./frlg-generator-fixture.cjs');

test('native generator preserves malformed projects and active Seed cache behavior', async t => {
  const fixture = loadFixture('frlg-generator-edge-local-fixes-reference.zip');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '生成边界 中文-'));
  const previous = process.env.AUTO_POKE_FRLG_DATA;
  process.env.AUTO_POKE_FRLG_DATA = path.join(root, 'isolated-data');
  const active = path.join(root, 'isolated-data', 'seed_tables', 'current');
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, row] of fixture.reference.cases.entries()) await t.test(row.id, async () => {
      const source = path.join(root, String(index), 'source 中文'), output = path.join(root, String(index), 'output 中文');
      const calibrationStore = path.join(root, String(index), 'store.json');
      copySource(fixture, source);
      editSource(source, row.edits);
      fs.rmSync(active, { recursive: true, force: true });
      for (const [name, key] of Object.entries(row.active_files)) {
        fs.mkdirSync(active, { recursive: true });
        fs.writeFileSync(path.join(active, name), fixture.blob(key));
      }
      const normalize = value => {
        if (typeof value === 'string') return value.replaceAll(source, '<SOURCE>').replaceAll(output, '<OUTPUT>')
          .replaceAll(calibrationStore, '<STORE>').replaceAll(active, '<ACTIVE>');
        if (Array.isArray(value)) return value.map(normalize);
        if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)]));
        return value;
      };
      const call = () => client.call('frlg.prepare', { nativePlan: row.plan, request: row.plan.request, source, output, calibrationStore, options: explicitLegacy(row.options) });
      if (row.error) await assert.rejects(call, error => normalize(error.message) === row.error.message);
      else assert.deepEqual(legacyContract(normalize(await call())), legacyContract(row.result));
      if (fs.existsSync(output)) compareLegacyFiles(fixture, output, row.files, normalize);
      else assert.equal(Object.keys(row.files).length, 0, 'original partial output must be retained');
    });
  } finally {
    await client.close();
    if (previous === undefined) delete process.env.AUTO_POKE_FRLG_DATA;
    else process.env.AUTO_POKE_FRLG_DATA = previous;
    fs.rmSync(root, { recursive: true, force: true });
  }
});
