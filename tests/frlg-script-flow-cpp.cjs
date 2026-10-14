const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawn,spawnSync}=require('node:child_process');
const {NativeJsonl}=require('./native-jsonl.cjs');
const reference=require('./fixtures/frlg-script-flow-reference.json');
function isolate(directory) {
  for(const file of ['poke-runtime.exe','opencv_world4120.dll','licenses']) fs.cpSync(path.resolve(__dirname,'../runtime/bin/Release',file),path.join(directory,file),{recursive:true});
  return {executable:path.join(directory,'poke-runtime.exe'),cwd:directory,env:{...process.env,PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_PYTHON:'Z:/unavailable-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''}};
}
function prepare(directory,missing) {
  fs.mkdirSync(directory,{recursive:true});
  for(const file of ['seed_tables.json','python_catalog.json']) {
    if((missing==='seed'||missing==='both')&&file==='seed_tables.json') continue;
    if((missing==='catalog'||missing==='both')&&file==='python_catalog.json') continue;
    fs.copyFileSync(path.join(__dirname,'fixtures/frlg-script-tables/project',file),path.join(directory,file));
  }
  if(missing!=='flow') fs.writeFileSync(path.join(directory,'python_flow.json'),'{}');
}
test('native FRLG flow preserves support decisions, first Seed match, wide arithmetic and ordered logs',async()=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'流程差分 中文-')),worker=new NativeJsonl('script',isolate(directory));
  const outcome=({result,error,logs})=>({...error?{error}:{result},logs});
  try {
    const root=path.join(directory,'完整');prepare(root);
    for(let i=0;i<reference.cases.length;i+=500) {
      const batch=reference.cases.slice(i,i+500);
      assert.deepEqual(await worker.call('script.flow',{root,calls:batch.map(({name,args})=>({name,args}))}),batch.map(outcome),'flow batch '+i);
    }
    for(const row of reference.missing) {
      const root=path.join(directory,row.missing);prepare(root,row.missing);
      assert.deepEqual(await worker.call('script.flow',{root,calls:[{name:'孵蛋测试_查找Seed等待MS',args:row.args}]}),[outcome(row)]);
    }
    assert.equal(worker.stderr,'');
    const probe=spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${worker.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{windowsHide:true,encoding:'utf8',timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    for(const module of modules) {
      assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);
      if(/poke-runtime|opencv/i.test(module.ModuleName)) assert.ok(module.FileName.toLowerCase().startsWith(directory.toLowerCase()+path.sep));
    }
    const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/flow-isolation.json');
    fs.mkdirSync(path.dirname(report),{recursive:true});fs.writeFileSync(report,JSON.stringify({scope:'pure flow helper JSONL and table reads, no devices/inference',calls:reference.cases.length+reference.missing.length,modules},null,2));
  } finally {await worker.close();fs.rmSync(directory,{recursive:true,force:true});}
});
test('production native script host executes flow callbacks and retains located errors',async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'孵蛋脚本 中文-'));
  const isolated=isolate(directory);
  try {for(const row of reference.runs) await t.test(row.id,async()=>{
    const root=path.join(directory,row.id);prepare(root,row.missing);
    const child=spawn(isolated.executable,['--role','script','--run','--parent-pid',String(process.pid)],
      {windowsHide:true,stdio:['pipe','pipe','pipe'],env:isolated.env,cwd:isolated.cwd});
    const events=[];let buffer='',stderr='';child.stderr.on('data',data=>stderr+=data.toString('utf8'));child.stdout.setEncoding('utf8');
    await new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>{child.kill();reject(Error('flow host timeout'));},10000);
      child.on('error',reject);child.on('exit',code=>{clearTimeout(timer);code?reject(Error(stderr)):resolve();});
      child.stdout.on('data',data=>{buffer+=data;let end;while((end=buffer.indexOf('\n'))>=0){
        const event=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);
        if(event.event==='runtime.ready'){child.stdin.write(JSON.stringify({text:row.text,name:'孵蛋.ecs',scriptDir:root,rootDirectory:root})+'\n');continue;}
        if(event.event!=='script.progress')events.push(event);
        if(event.event==='request')child.stdin.write(JSON.stringify({id:event.id,result:{}})+'\n');
        if(event.event==='script.done')child.stdin.end();
      }});
    });
    assert.equal(stderr,'');assert.deepEqual(events,row.events);
  });} finally {fs.rmSync(directory,{recursive:true,force:true});}
});
