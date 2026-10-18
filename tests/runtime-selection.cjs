const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const vm = require('node:vm');
const { createHash } = require('node:crypto');
const source = fs.readFileSync(path.resolve(__dirname, '../electron/runtime-path.cjs'), 'utf8');
test('new application resolves a verified staged runtime; malformed selection never falls back', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'runtime-selection-'));
  const directory = path.join(root, 'runtime/bin/current/Release'); fs.mkdirSync(directory, { recursive: true });
  const executable = path.join(directory, 'poke-runtime.exe'), selection = path.join(root, 'runtime/active-runtime.json');
  fs.writeFileSync(executable, 'synthetic binary identity');
  const sha256 = createHash('sha256').update(fs.readFileSync(executable)).digest('hex');
  const module = { exports: {} };
  vm.runInNewContext(source, { __dirname: path.join(root, 'electron'), module, process: { env: {}, resourcesPath: 'packaged-resources' },
    require: name => name === 'electron' ? { app: { isPackaged: false } } : require(name) });
  try {
    const resolve = module.exports.runtimeExecutable;
    assert.equal(resolve(), path.join(root, 'runtime/bin/Release/poke-runtime.exe'));
    fs.writeFileSync(selection, JSON.stringify({ schema: 1, executable: 'bin/current/Release/poke-runtime.exe', sha256 }));
    assert.equal(resolve(), executable);
    fs.writeFileSync(selection, JSON.stringify({ schema: 1, executable: '../outside/poke-runtime.exe', sha256 }));
    assert.throws(() => resolve(), /清单无效/);
    fs.writeFileSync(selection, JSON.stringify({ schema: 1, executable: 'bin/current/Release/poke-runtime.exe', sha256: '0'.repeat(64) }));
    assert.throws(() => resolve(), /指纹不匹配/);
    assert.equal(resolve('explicit.exe'), 'explicit.exe');
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});
