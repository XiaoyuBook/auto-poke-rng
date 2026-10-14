const {test}=require('node:test');
const assert=require('node:assert/strict');
const {spawnSync}=require('node:child_process');
const path=require('node:path');
test('BDSP reference routes upstream contracts and local extension assertions to their frozen implementations',()=>{
  const run=spawnSync(process.execPath,['tools/test-automation.cjs','--reference','-k',
    'runs_advance_script_then_reidentifies_when_request_is_within_threshold or records_shiny_only_when_enabled'],
    {cwd:path.resolve(__dirname,'..'),encoding:'utf8',windowsHide:true,timeout:60000,maxBuffer:8*1024*1024});
  assert.equal(run.status,0,run.stdout+run.stderr+String(run.error||''));
  assert.match(run.stdout,/upstream reference: 494793ed/);
  assert.match(run.stdout,/application reference: 3f2916c8/);
  assert.match(run.stdout,/1 passed/);
  assert.match(run.stdout,/3 passed/);
});
