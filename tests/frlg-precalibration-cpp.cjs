const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { FrlgRngClient } = require('../electron/frlg-rng-client.cjs');
const reference = require('./fixtures/frlg-precalibration-reference.json');

function normalize(value, validateTimestamp = false) {
  if (Array.isArray(value)) return value.map(item => normalize(item, validateTimestamp));
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, item]) => {
    if (key === 'updated_at') {
      if (validateTimestamp) {
        assert.equal(typeof item, 'string');
        assert.ok(Number.isFinite(Date.parse(item)), 'updated_at remains an ISO UTC timestamp');
      }
      return [key, '<UTC_TIMESTAMP>'];
    }
    return [key, normalize(item, validateTimestamp)];
  }));
  return value;
}

test('C++ calibration preserves frozen marker, context, legacy store and failure behavior', async t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '预校准 差分-'));
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, row] of reference.cases.entries()) await t.test(row.id, async () => {
      const directory = path.join(root, String(index));
      fs.mkdirSync(directory);
      const manifest = path.join(directory, 'plan.json'), calibrationStore = path.join(directory, 'precalibration.json');
      fs.writeFileSync(manifest, JSON.stringify(row.manifest));
      if (row.store !== null) fs.writeFileSync(calibrationStore, JSON.stringify(row.store));
      const before = fs.existsSync(calibrationStore) ? fs.readFileSync(calibrationStore) : null;
      const call = () => client.call('frlg.finalize', { manifest, calibrationStore, log: row.log });
      if (row.error) {
        await assert.rejects(call, error => error.code === 'INVALID_ARGUMENT' && error.message === row.error.message);
        assert.deepEqual(fs.existsSync(calibrationStore) ? fs.readFileSync(calibrationStore) : null, before, 'failed updates never alter existing bytes');
      } else assert.deepEqual(normalize(await call(), true), row.result);
      assert.deepEqual(fs.existsSync(calibrationStore) ? normalize(JSON.parse(fs.readFileSync(calibrationStore, 'utf8'))) : null, row.store_after);
      assert.equal(fs.readdirSync(directory).some(name => name.endsWith('.tmp')), false);
    });
  } finally {
    await client.close();
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('production finalization uses C++ with an unavailable Python executable and preserves malformed stores', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '原生 校准-'));
  const prior = process.env.AUTO_POKE_PYTHON;
  process.env.AUTO_POKE_PYTHON = path.join(root, 'not-installed-python.exe');
  const client = new FrlgRngClient();
  try {
    const row = reference.cases.find(item => item.id === 'full');
    const manifest = path.join(root, 'plan.json'), calibrationStore = path.join(root, 'precalibration.json');
    fs.writeFileSync(manifest, JSON.stringify(row.manifest));
    assert.deepEqual(normalize(await client.call('finalize', { manifest, calibrationStore, log: row.log }), true), row.result);
    assert.equal(client.child, null, 'finalization never starts the temporary Python generator');
    assert.ok(client.native.child.spawnargs.includes('--role') && client.native.child.spawnargs.includes('rng'));
    for (const broken of ['{broken', '\ufeff{}']) {
      fs.writeFileSync(calibrationStore, broken);
      await assert.rejects(client.call('finalize', { manifest, calibrationStore, log: row.log }), /预校准记录读取失败，原文件保留:/);
      assert.equal(fs.readFileSync(calibrationStore, 'utf8'), broken);
    }
  } finally {
    await client.close();
    if (prior === undefined) delete process.env.AUTO_POKE_PYTHON; else process.env.AUTO_POKE_PYTHON = prior;
    fs.rmSync(root, { recursive: true, force: true });
  }
});
