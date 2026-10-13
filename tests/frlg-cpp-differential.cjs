const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

test('C++ FRLG kernels and routes match all 467 immutable reference digests', () => {
  const python = process.env.AUTO_POKE_REFERENCE_PYTHON || path.resolve(__dirname, '../.deps/script-python/Scripts/python.exe');
  const result = spawnSync(python, ['-X', 'utf8', path.join(__dirname, 'frlg-cpp-parity.py')], {
    windowsHide: true, encoding: 'utf8', timeout: 120000, env: { ...process.env, PYTHONDONTWRITEBYTECODE: '1' },
  });
  assert.equal(result.status, 0, result.stdout + result.stderr + (result.error?.message || ''));
  assert.match(result.stdout, /all 467 frozen corpus cases/);
});
