const {test}=require('node:test');
const assert=require('node:assert/strict');
const path=require('node:path');
const {spawnSync}=require('node:child_process');

test('Windows runtime setup verifies SDK checksums when Node inherits a newer PowerShell module path',{timeout:120000},()=>{
  const shell=path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe');
  const env={...process.env,PSModulePath:[path.join(__dirname,'fixtures/powershell-module-shadow'),process.env.PSModulePath||''].join(path.delimiter)};
  const result=spawnSync(shell,['-NoProfile','-ExecutionPolicy','Bypass','-File','tools/build-runtime.ps1','-ConfigureOnly'],
    {cwd:path.resolve(__dirname,'..'),env,encoding:'utf8',windowsHide:true,timeout:110000});
  assert.equal(result.status,0,result.stdout+result.stderr+String(result.error||''));
  assert.match(result.stdout,/Build files have been written/);
});
