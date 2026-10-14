const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { spawnSync } = require('node:child_process');
const { unzipSync } = require('fflate');

test('native FRLG executes preserved shiny stops, ball selection, bounded stat rereads and success hooks', { timeout: 120000 }, () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'FRLG 修复回放-'));
  try {
    const zip = unzipSync(fs.readFileSync(path.join(__dirname, 'fixtures/frlg-local-fixes-reference.zip')));
    for (const [name, bytes] of Object.entries(zip)) {
      const file = path.join(directory, name); fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, bytes);
    }
    const reference = JSON.parse(Buffer.from(zip['reference.json']));
    const result = spawnSync(path.resolve(__dirname, '../runtime/build/Release/frlg-local-fixes-replay.exe'), [directory],
      { encoding: 'utf8', windowsHide: true, timeout: 110000, maxBuffer: 4 * 1024 * 1024 });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.match(result.stdout, new RegExp(`${reference.cases.length} local FRLG execution probes; 0 failures`));
  } finally { fs.rmSync(directory, { recursive: true, force: true }); }
});
