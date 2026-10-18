const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const childProcess = require('node:child_process');
const { loadFixture, copySource, explicitLegacy, legacyContract, compareLegacyFiles } = require('./frlg-generator-fixture.cjs');

// Observe actual process creation, including short-lived attempted Python starts.
const launched = [];
const originalSpawn = childProcess.spawn;
childProcess.spawn = (executable, args, options) => {
  launched.push({ executable, args });
  return originalSpawn(executable, args, options);
};
const { FrlgRngClient } = require('../electron/frlg-rng-client.cjs');
const { ScriptRunner } = require('../electron/script-runner.cjs');
childProcess.spawn = originalSpawn;
const root = path.resolve(__dirname, '..');
const fixture = loadFixture('frlg-generator-local-fixes-reference.zip');
const clientReference = require('./fixtures/frlg-generator-client-local-fixes-reference.json');

function parameters(directory, id = 'wild/formal', name = 'output 中文') {
  const row = fixture.reference.cases.find(item => item.id === id);
  const source = path.join(directory, 'source 中文'), output = path.join(directory, name);
  const calibrationStore = path.join(directory, 'store.json');
  const normalize = value => {
    if (typeof value === 'string') return value.replaceAll(source, '<SOURCE>').replaceAll(output, '<OUTPUT>').replaceAll(calibrationStore, '<STORE>');
    if (Array.isArray(value)) return value.map(normalize);
    if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)]));
    return value;
  };
  return { row, normalize, params: { request: row.plan.request, options: explicitLegacy(row.options), source, output, calibrationStore } };
}

test('production search, prepare and script validation use isolated C++ artifacts without Python', async () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '完整生成 原生发布-'));
  const previous = Object.fromEntries(['PATH', 'AUTO_POKE_RUNTIME', 'AUTO_POKE_PYTHON', 'AUTO_POKE_FRLG_DATA', 'PYTHONPATH', 'VIRTUAL_ENV'].map(key => [key, process.env[key]]));
  const files = ['poke-runtime.exe', 'opencv_world4120.dll', 'frlg'];
  const runtimeDirectory = path.dirname(require('../electron/runtime-path.cjs').runtimeExecutable());
  for (const name of files) fs.cpSync(path.join(runtimeDirectory, name), path.join(directory, name), { recursive: true });
  Object.assign(process.env, { PATH: path.join(process.env.SystemRoot, 'System32'), AUTO_POKE_RUNTIME: path.join(directory, 'poke-runtime.exe'),
    AUTO_POKE_PYTHON: path.join(directory, 'python-not-installed.exe'), AUTO_POKE_FRLG_DATA: path.join(directory, 'isolated-data'), PYTHONPATH: '', VIRTUAL_ENV: '' });
  const client = new FrlgRngClient();
  const runner = new ScriptRunner({ rootDirectory: directory, controller: { call() { assert.fail('generation and validation must not touch the controller'); } } });
  const launchStart = launched.length;
  try {
    copySource(fixture, path.join(directory, 'source 中文'));
    for (const id of ['wild/formal', 'wild/timeline']) {
      const { row, params, normalize } = parameters(directory, id, id.replace('/', '-') + ' 中文');
      assert.deepEqual(await client.call('search', row.plan.request), clientReference.cases.find(item => item.id === id).search);
      const preparing = client.call('prepare', params);
      assert.equal(client.isBusy(), true);
      const generated = await preparing;
      assert.equal(client.isBusy(), false);
      assert.deepEqual(legacyContract(normalize(generated)), legacyContract(row.result));
      compareLegacyFiles(fixture, params.output, row.files, normalize);
      assert.deepEqual(await runner.validate({ path: path.relative(directory, generated.main).replaceAll('\\', '/'), text: fs.readFileSync(generated.main, 'utf8') }),
        { event: 'script.validation', valid: true });
      await assert.rejects(client.call('prepare', params), /本次运行目录已存在，拒绝覆盖/);
      compareLegacyFiles(fixture, params.output, row.files, normalize);
    }
    const inspection = childProcess.spawnSync(path.join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe'), ['-NoProfile', '-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${client.native.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      { encoding: 'utf8', windowsHide: true, timeout: 10000 });
    assert.equal(inspection.status, 0, inspection.stderr);
    const modules = JSON.parse(inspection.stdout);
    for (const module of modules) {
      assert.doesNotMatch(module.ModuleName, /python|onnxruntime|boost/i);
      assert.doesNotMatch(module.FileName, /\.deps|runtime\\python|auto-poke-rng\\runtime/i);
    }
    const processes = launched.slice(launchStart);
    assert.equal(processes.length, 3, 'one RNG process and two production script-validation processes');
    for (const process of processes) assert.equal(process.executable, path.join(directory, 'poke-runtime.exe'));
    fs.mkdirSync(path.join(root, 'node_modules/.tmp/cpp-migration'), { recursive: true });
    fs.writeFileSync(path.join(root, 'node_modules/.tmp/cpp-migration/frlg-generator-isolation.json'), JSON.stringify({
      scope: 'Production FRLG search, project generation and script validation; complete script execution remains pending',
      directory, files, modules, processes, cases: ['wild/formal', 'wild/timeline'], resultsEqual: true, isolatedDirectoryRemovedAfterTest: true,
    }, null, 2) + '\n');
  } finally {
    runner.cancelValidation?.();
    await client.close();
    for (const [key, value] of Object.entries(previous)) if (value === undefined) delete process.env[key]; else process.env[key] = value;
    fs.rmSync(directory, { recursive: true, force: true });
  }
});

test('cancel and timeout terminate generation, reject stale plans and allow a fresh native retry', async () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '生成取消 中文-'));
  const previous = process.env.AUTO_POKE_FRLG_DATA;
  process.env.AUTO_POKE_FRLG_DATA = path.join(directory, 'isolated-data');
  const client = new FrlgRngClient();
  try {
    const { row, params, normalize } = parameters(directory);
    copySource(fixture, params.source);
    await assert.rejects(client.call('prepare', params), /方案已失效/);
    assert.equal(fs.existsSync(params.output), false);
    await client.call('search', row.plan.request);
    const preparing = client.call('prepare', { ...params, output: path.join(directory, 'cancelled') });
    const cancelled = assert.rejects(preparing, /取消/);
    assert.equal(client.isBusy(), true);
    await client.close(); await cancelled;
    assert.equal(client.isBusy(), false);
    assert.equal(client.lastPlan, null);
    await assert.rejects(client.call('prepare', params), /方案已失效/);
    await client.call('search', row.plan.request);
    await assert.rejects(client.call('prepare', { ...params, output: path.join(directory, 'timed-out') }, 1), /FRLG RNG 搜索超时/);
    assert.equal(client.lastPlan, null, 'timeout invalidates the same plan as the old worker');
    assert.equal(client.isBusy(), false);
    await client.call('search', row.plan.request);
    assert.deepEqual(legacyContract(normalize(await client.call('prepare', params))), legacyContract(row.result));
    compareLegacyFiles(fixture, params.output, row.files, normalize);
  } finally {
    await client.close();
    if (previous === undefined) delete process.env.AUTO_POKE_FRLG_DATA; else process.env.AUTO_POKE_FRLG_DATA = previous;
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
