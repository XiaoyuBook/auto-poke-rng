const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawnSync} = require('node:child_process');
const {NativeJsonl} = require('./native-jsonl.cjs');
const reference = require('./fixtures/ecs-reference.json');
const root = path.resolve(__dirname, '..');

test('isolated compiler validates real ECS resources without Python or source-tree dependencies', async () => {
  const isolated = fs.mkdtempSync(path.join(os.tmpdir(), 'ECS 原生隔离-'));
  const files = ['poke-runtime.exe', 'opencv_world4120.dll'];
  for (const file of files) fs.copyFileSync(path.join(root, 'runtime/bin/Release', file), path.join(isolated, file));
  const worker = new NativeJsonl('script', {executable:path.join(isolated, 'poke-runtime.exe'), cwd:isolated,
    env:{PATH:path.join(process.env.SystemRoot, 'System32'), AUTO_POKE_PYTHON:path.join(isolated, 'missing-python.exe'), PYTHONPATH:'', VIRTUAL_ENV:''}});
  const cases = reference.cases.filter(row => row.id.startsWith('resource/') || (row.kind === 'compile' && !row.libraries && !row.error));
  try {
    for (const row of cases) {
      const result = await worker.call(row.kind === 'parse' ? 'ecs.parse' : 'ecs.compile', {text:row.text, source:row.source});
      assert.deepEqual(result, row.result, row.id);
    }
    fs.mkdirSync(path.join(isolated, 'lib'));
    fs.writeFileSync(path.join(isolated, 'lib/中文.ecs'), '\ufeffFUNC sum($x:INT):INT\r\nRETURN $x+3\r\nENDFUNC');
    assert.deepEqual(await worker.call('script.validate', {text:'IMPORT "中文.ecs"\nRETURN sum(7)', name:'入口.ecs', scriptDir:isolated, rootDirectory:isolated}),
      {event:'script.validation', valid:true});
    const inspection = spawnSync(path.join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe'), ['-NoProfile', '-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${worker.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {encoding:'utf8', windowsHide:true, timeout:10000});
    assert.equal(inspection.status, 0, inspection.stderr);
    const modules = JSON.parse(inspection.stdout);
    for (const module of modules) {
      assert.doesNotMatch(module.ModuleName, /python|onnxruntime|boost/i);
      assert.doesNotMatch(module.FileName, /\.deps|runtime\\python|auto-poke-rng\\runtime/i);
    }
    assert.equal(worker.stderr, '');
    fs.writeFileSync(path.join(root, 'node_modules/.tmp/cpp-migration/ecs-compiler-isolation.json'),
      JSON.stringify({files, modules, cases:cases.map(row => row.id), importValidated:true, isolatedDirectoryRemovedAfterTest:true}, null, 2) + '\n');
  } finally { await worker.close(); fs.rmSync(isolated, {recursive:true, force:true}); }
});
