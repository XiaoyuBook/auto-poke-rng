const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { RuntimeClient } = require('../electron/runtime-client.cjs');

function fixture(directory, times, invalid = 0) {
  const header = Buffer.alloc(4 + times.length * 2);header.writeUInt32LE(times.length);
  times.forEach((time, i) => header.writeUInt16LE(time, 4 + i * 2));
  const pieces = [header];
  for (const mode of ['mono_h_a', 'stereo_h_a', 'mono_h_start']) {
    const entries = Buffer.alloc(4 + times.length * 3);entries.writeUInt32LE(times.length);
    times.forEach((_, i) => { entries.writeUInt16LE([17, 18, 17][i], 4 + i * 3);entries[6 + i * 3] = invalid; });
    pieces.push(Buffer.from(mode + '\0'), entries);
  }
  const manifest = { format_version: 1, files: {}, games: { fr: { record_count: times.length }, lg: { record_count: times.length } } };
  for (const name of ['fr_eng_nx.bin', 'lg_eng_nx.bin', '02_Seed表_火红_NX.ecs', '03_Seed表_叶绿_NX.ecs']) {
    const content = name.endsWith('.bin') ? Buffer.concat(pieces) : Buffer.from('PRINT "中文测试"\n');
    fs.writeFileSync(path.join(directory, name), content);
    manifest.files[name] = { size: content.length, sha256: createHash('sha256').update(content).digest('hex') };
  }
  fs.writeFileSync(path.join(directory, 'manifest.json'), JSON.stringify(manifest));
}

test('active Seed tables preserve repeated occurrences, cache invalidation and Unicode paths', async () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'frlg 中文 空格-'));
  const current = path.join(directory, 'seed_tables/current');fs.mkdirSync(current, { recursive: true });
  const previous = process.env.AUTO_POKE_FRLG_DATA;process.env.AUTO_POKE_FRLG_DATA = directory;
  const client = new RuntimeClient({ role: 'rng' });
  try {
    fixture(current, [5, 20, 2]);
    const request = { game: 'fr_nx', seed: '0011', seed_mode: null };
    const first = await client.call('frlg.exact_seed', request);
    assert.deepEqual(first, { seed: '0011', seed_mode: 0, seed_time: 5739, reachable_mode_count: 3,
      settings: { sound: 'mono', button_mode: 'h', seed_button: 'a', extra_button: 'none' } });
    fixture(current, [9, 10, 4]);
    assert.deepEqual(await client.call('frlg.exact_seed', request), first, 'legacy per-process cache remains stable until cleared');
    await client.call('frlg.clear_cache');
    assert.equal((await client.call('frlg.exact_seed', request)).seed_time, 5741);
    fixture(current, [9, 10, 4], 2);
    await client.call('frlg.clear_cache');
    await assert.rejects(client.call('frlg.exact_seed', request), /Ten Lines NX Seed 模式 mono_h_a 含未知无效标志 2/);
  } finally {
    await client.close();
    if (previous === undefined) delete process.env.AUTO_POKE_FRLG_DATA; else process.env.AUTO_POKE_FRLG_DATA = previous;
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
