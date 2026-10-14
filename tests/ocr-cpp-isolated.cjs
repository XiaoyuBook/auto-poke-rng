const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {spawnSync}=require('node:child_process');
const {NativeJsonl}=require('./native-jsonl.cjs');
const reference=require('./fixtures/ocr/reference.json');

test('isolated OCR Release uses packaged DLLs/models and no Python or developer directories',async()=>{
  const root=path.resolve(__dirname,'..'),source=path.join(root,'runtime/bin/Release');
  const isolated=fs.mkdtempSync(path.join(os.tmpdir(),'原生 OCR 发布-'));
  const files=['poke-runtime.exe','opencv_world4120.dll','onnxruntime.dll','onnxruntime_providers_shared.dll','ocr-models','licenses'];
  for(const file of files)fs.cpSync(path.join(source,file),path.join(isolated,file),{recursive:true});
  const worker=new NativeJsonl('ocr',{executable:path.join(isolated,'poke-runtime.exe'),cwd:isolated,
    env:{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_OCR_MODELS:undefined,AUTO_POKE_PYTHON:path.join(isolated,'no-python.exe'),PYTHONPATH:'',VIRTUAL_ENV:''}});
  try {
    for(const id of ['layout-zh-light24/reader','layout-ja-light24/boxes','layout-negative-0/reader','business-notes/all/0','business-stats/all/2']) {
      const row=reference.cases.find(x=>x.id===id);
      const imageBase64=fs.readFileSync(path.join(__dirname,'fixtures/ocr',reference.assets[row.image].file)).toString('base64');
      assert.deepEqual(await worker.call(row.method,{...row.params,imageBase64}),row.result,id);
    }
    const probe=spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${worker.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {encoding:'utf8',windowsHide:true,timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    for(const dll of ['opencv_world4120.dll','onnxruntime.dll'])assert.ok(modules.some(m=>m.ModuleName.toLowerCase()===dll));
    for(const m of modules) {
      assert.doesNotMatch(m.ModuleName,/python/i);assert.doesNotMatch(m.FileName,/\.deps|runtime\\python/i);
      if(/^(opencv|onnxruntime|poke-runtime)/i.test(m.ModuleName))assert.ok(m.FileName.toLowerCase().startsWith(isolated.toLowerCase()+path.sep));
    }
    assert.equal(worker.stderr,'');
    const output=path.join(root,'node_modules/.tmp/cpp-migration/ocr-isolation.json');fs.mkdirSync(path.dirname(output),{recursive:true});
    fs.writeFileSync(output,JSON.stringify({scope:'OCR worker only; complete application migration remains in progress',timestamp:new Date().toISOString(),
      directory:isolated,files,modules,exactResult:true,pythonInstalledInDirectory:false,isolatedDirectoryRemovedAfterTest:true},null,2)+'\n');
  }finally{await worker.close();fs.rmSync(isolated,{recursive:true,force:true});}
});
