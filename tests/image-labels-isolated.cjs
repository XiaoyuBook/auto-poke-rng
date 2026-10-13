const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {spawnSync}=require('node:child_process');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {request,reference}=require('./image-label-fixtures.cjs');
test('isolated image worker uses only the native executable and OpenCV',async()=>{
  const root=path.resolve(__dirname,'..');
  const isolated=fs.mkdtempSync(path.join(os.tmpdir(),'图像 标签隔离-'));
  const files=['poke-runtime.exe','opencv_world4120.dll'];
  for(const file of files)fs.copyFileSync(path.join(root,'runtime/bin/Release',file),path.join(isolated,file));
  const worker=new NativeJsonl('image',{executable:path.join(isolated,'poke-runtime.exe'),cwd:isolated,
    env:{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_PYTHON:path.join(isolated,'no-python.exe'),PYTHONPATH:'',VIRTUAL_ENV:''}});
  try {
    for(const id of ['random/0/5','offset/4/14','constant/white/11','mask/transparent']) {
      const row=reference.cases.find(x=>x.id===id);assert.deepEqual(await worker.call(row.method,request(row)),row.result);
    }
    const probe=spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${worker.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {encoding:'utf8',windowsHide:true,timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    assert.ok(modules.some(m=>m.ModuleName.toLowerCase()==='opencv_world4120.dll'));
    for(const m of modules){assert.doesNotMatch(m.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(m.FileName,/\.deps|runtime\\python/i);}
    assert.equal(worker.stderr,'');
    const output=path.join(root,'node_modules/.tmp/cpp-migration/image-label-isolation.json');fs.mkdirSync(path.dirname(output),{recursive:true});
    fs.writeFileSync(output,JSON.stringify({scope:'image worker; script host migration pending',files,modules,exactResult:true,
      isolatedDirectoryRemovedAfterTest:true},null,2)+'\n');
  }finally{await worker.close();fs.rmSync(isolated,{recursive:true,force:true});}
});
