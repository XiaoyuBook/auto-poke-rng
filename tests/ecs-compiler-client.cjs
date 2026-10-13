const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {ScriptRunner} = require('../electron/script-runner.cjs');

test('production script validation uses native JSONL with Python unavailable', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), '原生 语法检查-'));
  const previous = process.env.AUTO_POKE_PYTHON;
  process.env.AUTO_POKE_PYTHON = path.join(root, 'absent-python.exe');
  const runner = new ScriptRunner({rootDirectory:root, controller:{call(){throw Error('Compile must not touch devices');}}});
  try {
    fs.writeFileSync(path.join(root, '入口.ecs'), '# disk content is not the editor');
    fs.mkdirSync(path.join(root, 'lib'));
    fs.writeFileSync(path.join(root, 'lib/数学.ecs'), '\ufeffFUNC sum($x:INT):INT\nRETURN $x+4\nENDFUNC');
    assert.deepEqual(await runner.validate({path:'入口.ecs', text:'IMPORT "数学.ecs"\n$value=sum(3)\npress A'}), {event:'script.validation', valid:true});
    assert.deepEqual(await runner.validate({path:'入口.ecs', text:'# line 1\nWAIT true'}),
      {event:'script.validation', valid:false, diagnostic:{source:'入口.ecs', line:2, column:1, message:'表达式需要 INT，实际为 BOOL'}});
    assert.equal((await runner.validate({path:'入口.ecs', text:'#' + 'a'.repeat(1024 * 1024 - 1)})).valid, true,
      'the existing 1MiB editor limit remains accepted after JSONL envelope encoding');
  } finally {
    runner.cancelValidation?.();
    if (previous === undefined) delete process.env.AUTO_POKE_PYTHON; else process.env.AUTO_POKE_PYTHON = previous;
    fs.rmSync(root, {recursive:true, force:true});
  }
});
