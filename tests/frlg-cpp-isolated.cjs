const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const reference = require('./fixtures/frlg-cpp-planner-reference.json');

test('FRLG Release runs with only native artifacts in an independent Unicode directory', async () => {
  const root = path.resolve(__dirname, '..');
  const isolated = fs.mkdtempSync(path.join(os.tmpdir(), '原生 FRLG 发布-'));
  const source = path.join(root, 'runtime/bin/Release');
  const names = ['poke-runtime.exe', 'opencv_world4120.dll', 'frlg'];
  for (const name of names) fs.cpSync(path.join(source, name), path.join(isolated, name), { recursive: true });
  const envKeys = ['PATH', 'AUTO_POKE_PYTHON', 'AUTO_POKE_FRLG_DATA'];
  const previous = Object.fromEntries(envKeys.map(key => [key, process.env[key]]));
  const systemRoot = process.env.SystemRoot;
  process.env.PATH = path.join(systemRoot, 'System32');
  process.env.AUTO_POKE_PYTHON = path.join(isolated, 'python-is-not-installed.exe');
  process.env.AUTO_POKE_FRLG_DATA = path.join(isolated, 'data');
  const client = new RuntimeClient({ role: 'rng', executable: path.join(isolated, 'poke-runtime.exe') });
  try {
    for (const id of ['golden/golbat', 'slow/golbat', 'golden/starter', 'direct/advance-boundary/4294967296']) {
      const row = reference.cases.find(item => item.id === id);
      assert.deepEqual(await client.call('frlg.search', row.input, 30000), row.result);
    }
    const probe = spawnSync(path.join(systemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe'), ['-NoProfile', '-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${client.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      { encoding: 'utf8', windowsHide: true, timeout: 10000 });
    assert.equal(probe.status, 0, probe.stderr);
    const modules = JSON.parse(probe.stdout);
    assert.ok(modules.some(item => item.ModuleName.toLowerCase() === 'opencv_world4120.dll'));
    for (const item of modules) {
      assert.doesNotMatch(item.ModuleName, /python/i);
      assert.doesNotMatch(item.FileName, /\.deps|runtime\\python/i);
      if (/^(opencv|poke-runtime)/i.test(item.ModuleName)) assert.ok(item.FileName.toLowerCase().startsWith(isolated.toLowerCase()), `${item.FileName} must be loaded from ${isolated}`);
    }
    const output = path.join(root, 'node_modules/.tmp/cpp-migration/frlg-isolation.json');
    fs.mkdirSync(path.dirname(output), { recursive: true });
    fs.writeFileSync(output, JSON.stringify({ scope: 'FRLG calculation only; whole application migration is incomplete',
      timestamp: new Date().toISOString(), directory: isolated, files: names, modules, pythonInstalledInDirectory: false,
      isolatedDirectoryRemovedAfterTest: true, resultsEqual: true }, null, 2) + '\n');
  } finally {
    await client.close();
    for (const key of envKeys) if (previous[key] === undefined) delete process.env[key];else process.env[key] = previous[key];
    fs.rmSync(isolated, { recursive: true, force: true });
  }
});
