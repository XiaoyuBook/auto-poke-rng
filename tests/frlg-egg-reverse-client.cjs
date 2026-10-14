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
const {reference}=loadFixture('frlg-egg-reverse-reference.zip');
const normalize=events=>events.filter(event=>event.event.startsWith('script.')&&event.event!=='script.progress').map(event=>{
  const value=JSON.parse(JSON.stringify(event));delete value.runId;if(value.message==='')delete value.message;return value;
});
async function exited(child) {
  if(!child||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('egg child did not exit'));},5000);child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
test('production egg reverse executes generated libraries without Python and releases failed or cancelled input',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'孵蛋 反查隔离-'));
  const executable=path.join(directory,'poke-runtime.exe');
  for(const file of ['poke-runtime.exe','opencv_world4120.dll','licenses'])fs.cpSync(path.resolve(__dirname,'../runtime/bin/Release',file),path.join(directory,file),{recursive:true});
  fs.mkdirSync(path.join(directory,'lib'));fs.writeFileSync(path.join(directory,'lib/28_反查_孵蛋.ecs'),reference.library);
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'],previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const controller=addSequenceApi(new RuntimeClient({role:'controller',testMode:true}));let runner,events,done,onEvent=()=>{};const children=[];
  async function start(row,text=row.text) {
    for(const file of ['python_egg_reverse.json','python_data.json']) {
      const target=path.join(directory,file);
      if(row.missing===file)fs.rmSync(target,{force:true});
      else if(file==='python_data.json')fs.copyFileSync(path.join(__dirname,'fixtures/frlg-script-tables/project',file),target);
      else fs.writeFileSync(target,'{}');
    }
    fs.writeFileSync(path.join(directory,'孵蛋.ecs'),text);events=[];let complete;
    done=new Promise(resolve=>complete=resolve);
    runner=new ScriptRunner({controller,rootDirectory:directory,emit:event=>{events.push(event);onEvent(event);if(event.event==='script.done')complete(event);}});
    await runner.start({text,path:'孵蛋.ecs'});const child=runner.current?.child;children.push(child);return child;
  }
  async function released() {
    const status=await controller.call('controller.status');assert.equal(status.report.buttons,0);assert.equal(status.report.hat,8);
    const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});
  }
  function neutral(packets) {for(const packet of packets)assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128],'no input after error or cancellation');}
  try {
    await controller.call('controller.connect',{port:'mock'});
    for(const row of reference.runs)await t.test(row.id,async()=>{
      const before=(await controller.call('controller.debug')).history.length;
      const child=await start(row),timer=setTimeout(()=>void runner.stop('egg replay timeout'),10000);
      try {
        await done;assert.deepEqual(normalize(events),normalize(row.events));await released();
        if(row.events.at(-1).status==='failed')neutral((await controller.call('controller.debug')).history.slice(before));
      } finally {clearTimeout(timer);await runner.stop();await exited(child);}
    });
    await t.test('cancel inside the cross product scan; restart has fresh state',async()=>{
      const row=reference.runs.find(row=>row.id==='generated-candidates');
      const text=row.text.replace('$r=孵蛋反查_执行(0,4660,4660,0,2,0,2,0,0,11,70,5)',
        'A DOWN\n$r=孵蛋反查_执行(0,4660,4660,0,20000,0,20000,0,0,11,70,5)');
      assert.notEqual(text,row.text);let reached;
      const scanning=new Promise(resolve=>reached=resolve);
      onEvent=event=>{if(event.event==='script.progress'&&event.text.includes('0,20000,0,20000'))reached();};
      const child=await start(row,text),timer=setTimeout(()=>reached(),10000);
      try {
        await scanning;
        assert.ok(!events.some(event=>event.event==='script.done'));
        assert.ok(events.some(event=>event.event==='script.progress'&&event.text.includes('0,20000,0,20000')));
        const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
          `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
          {windowsHide:true,encoding:'utf8',timeout:10000});
        assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
        for(const module of modules){assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);}
        const before=(await controller.call('controller.debug')).history.length;
        await runner.stop();assert.equal((await done).status,'cancelled');await released();
        neutral((await controller.call('controller.debug')).history.slice(before));await exited(child);
        onEvent=()=>{};const restarted=await start(row);await done;await exited(restarted);
        assert.deepEqual(normalize(events),normalize(row.events));await released();
        const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/egg-reverse-isolation.json');fs.mkdirSync(path.dirname(report),{recursive:true});
        fs.writeFileSync(report,JSON.stringify({scope:'production egg reverse and mock controller, no physical hardware validation',modules,launches,
          exactCandidateAndErrorParity:true,cancelledDuringNativeCallback:true,noInputAfterCancellation:true,leaseReleased:true,restartFreshState:true},null,2));
      } finally {clearTimeout(timer);await runner.stop();await exited(child);}
    });
    for(const launch of launches)assert.equal(launch.executable,executable);
  }finally {
    await runner?.stop();await controller.close();await Promise.all(children.map(exited));
    for(const [key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
