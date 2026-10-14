const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const cp=require('node:child_process');
const launches=[],originalSpawn=cp.spawn;
cp.spawn=(executable,args,options)=>{launches.push({executable,args});return originalSpawn(executable,args,options);};
const {ScriptRunner,addSequenceApi}=require('../electron/script-runner.cjs');
const {RuntimeClient}=require('../electron/runtime-client.cjs');
cp.spawn=originalSpawn;
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const {reference}=loadFixture('frlg-bingo-local-fixes-reference.zip');
const normalize=events=>events.filter(event=>event.event.startsWith('script.')&&event.event!=='script.progress').map(event=>{
  const value=JSON.parse(JSON.stringify(event));delete value.runId;if(value.message==='')delete value.message;return value;
});
async function exited(child) {
  if(!child||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('BINGO child did not exit'));},5000);child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
test('production BINGO keeps GUI-only rendering and sidecar errors in an isolated native project',{timeout:30000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'BINGO 中文隔离-'));
  const executable=path.join(directory,'poke-runtime.exe');
  for(const file of ['poke-runtime.exe','opencv_world4120.dll','licenses'])fs.cpSync(path.resolve(__dirname,'../runtime/bin/Release',file),path.join(directory,file),{recursive:true});
  fs.mkdirSync(path.join(directory,'lib'));fs.writeFileSync(path.join(directory,'lib/24_显示_BINGO.ecs'),reference.library);
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'],previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const controller=addSequenceApi(new RuntimeClient({role:'controller',testMode:true}));let runner;const children=[];
  try {
    await controller.call('controller.connect',{port:'mock'});
    for(const row of reference.runs)await t.test(row.id,async()=>{
      const snapshot=path.join(directory,'python_bingo.json');if(row.missing)fs.rmSync(snapshot,{force:true});else fs.writeFileSync(snapshot,'{}');
      fs.writeFileSync(path.join(directory,'BINGO.ecs'),row.text);const events=[];let resolve;
      const done=new Promise(complete=>resolve=complete);
      runner=new ScriptRunner({controller,rootDirectory:directory,emit:event=>{events.push(event);if(event.event==='script.done')resolve();}});
      const before=(await controller.call('controller.debug')).history.length;
      await runner.start({text:row.text,path:'BINGO.ecs'});const child=runner.current?.child;children.push(child);
      const timer=setTimeout(()=>void runner.stop('BINGO replay timeout'),10000);
      try {
        await done;assert.deepEqual(normalize(events),normalize(row.events));
        const status=await controller.call('controller.status');assert.equal(status.report.buttons,0);assert.equal(status.report.hat,8);
        if(row.missing)for(const packet of(await controller.call('controller.debug')).history.slice(before))assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128]);
        const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});
      } finally {clearTimeout(timer);await runner.stop();await exited(child);}
    });
    await t.test('cancel inside an excessive TV trust window releases input',async()=>{
      fs.writeFileSync(path.join(directory,'python_bingo.json'),'{}');
      const text='A DOWN\n$r=设置BINGO上下文(0,2000000000,0,0,0,0,0,100,1,0,1,20,2147483647,0)\n$r=记录BINGO命中()\n$r=BINGO当前命中是否在死区()\nX 1';
      fs.writeFileSync(path.join(directory,'BINGO.ecs'),text);const events=[];let complete,reached;
      const done=new Promise(resolve=>complete=resolve),scanning=new Promise(resolve=>reached=resolve);
      runner=new ScriptRunner({controller,rootDirectory:directory,emit:event=>{
        events.push(event);if(event.event==='script.done')complete(event);
        if(event.event==='script.progress'&&event.text.includes('BINGO当前命中是否在死区'))reached();
      }});
      await runner.start({text,path:'BINGO.ecs'});const child=runner.current?.child;children.push(child);
      const timer=setTimeout(()=>reached(),10000);
      try {
        await scanning;assert.ok(!events.some(event=>event.event==='script.done'));
        assert.ok(events.some(event=>event.event==='script.progress'&&event.text.includes('BINGO当前命中是否在死区')));
        const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
          `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
          {windowsHide:true,encoding:'utf8',timeout:10000});
        assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
        for(const module of modules){assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);}
        const before=(await controller.call('controller.debug')).history.length;
        await runner.stop();assert.equal((await done).status,'cancelled');
        assert.ok(events.some(event=>event.event==='script.bingo'));
        const status=await controller.call('controller.status');assert.equal(status.report.buttons,0);assert.equal(status.report.hat,8);
        for(const packet of(await controller.call('controller.debug')).history.slice(before))assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128]);
        const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});
        fs.writeFileSync(path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bingo-isolation.json'),JSON.stringify({scope:'production BINGO, mock controller; no physical hardware validation',modules,launches,
          exactGuiAndTextParity:true,cancelledDuringNativeCallback:true,noInputAfterCancellation:true,leaseReleased:true},null,2));
      } finally {clearTimeout(timer);await runner.stop();await exited(child);}
    });
    for(const launch of launches)assert.equal(launch.executable,executable);
  }finally {
    await runner?.stop();await controller.close();await Promise.all(children.map(exited));
    for(const [key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
