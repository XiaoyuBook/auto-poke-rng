const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawnSync} = require('node:child_process');
const {NativeJsonl} = require('./native-jsonl.cjs');
const root = path.resolve(__dirname, '..');

test('native keyboard matches every frozen callback transition', () => {
  const result = spawnSync(path.join(root, 'runtime/build/Release/keyboard-tests.exe'),
    [path.join(__dirname, 'fixtures/keyboard-reference.json')], {encoding:'utf8', windowsHide:true, timeout:10000});
  assert.equal(result.error, undefined);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /1047 transitions; 0 failures/);
});

test('isolated native keyboard owns and releases a real hook without Python', async () => {
  const isolated = fs.mkdtempSync(path.join(os.tmpdir(), '键盘 原生隔离-'));
  const files = ['poke-runtime.exe', 'opencv_world4120.dll'];
  for (const file of files) fs.copyFileSync(path.join(root, 'runtime/bin/Release', file), path.join(isolated, file));
  const worker = new NativeJsonl('keyboard', {executable:path.join(isolated, 'poke-runtime.exe'), cwd:isolated,
    env:{PATH:path.join(process.env.SystemRoot, 'System32'), AUTO_POKE_PYTHON:path.join(isolated, 'no-python.exe'), PYTHONPATH:'', VIRTUAL_ENV:''}});
  try {
    // F24 is the only mapped key; ordinary typing remains available.
    await worker.call('keyboard.start', {keys:[135], enabled:false});
    assert.equal(worker.events.filter(e => e.event === 'ready').length, 1);
    await assert.rejects(worker.call('keyboard.start', {keys:[135]}), /already running/);
    await worker.call('keyboard.keys', {keys:[134, 135]});
    await worker.call('keyboard.enabled', {value:true});
    await worker.call('keyboard.enabled', {value:false});
    const probe = spawnSync(path.join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe'), ['-NoProfile', '-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${worker.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {encoding:'utf8', windowsHide:true, timeout:10000});
    assert.equal(probe.status, 0, probe.stderr);
    const modules = JSON.parse(probe.stdout);
    for (const module of modules) {
      assert.doesNotMatch(module.ModuleName, /python|onnxruntime/i);
      assert.doesNotMatch(module.FileName, /\.deps|runtime\\python/i);
    }
    await worker.call('keyboard.stop');
    assert.equal(worker.events.filter(e => e.event === 'stopped').length, 1);
    await worker.call('keyboard.start', {keys:[135], enabled:false});
    await worker.call('keyboard.stop');
    assert.equal(worker.events.filter(e => e.event === 'stopped').length, 2);
    assert.equal(worker.stderr, '');
    const output = path.join(root, 'node_modules/.tmp/cpp-migration/keyboard-isolation.json');
    fs.mkdirSync(path.dirname(output), {recursive:true});
    fs.writeFileSync(output, JSON.stringify({files, modules, realHookStartStopRestart:true, isolatedDirectoryRemovedAfterTest:true}, null, 2) + '\n');
  } finally {
    await worker.close();
    fs.rmSync(isolated, {recursive:true, force:true});
  }
});
