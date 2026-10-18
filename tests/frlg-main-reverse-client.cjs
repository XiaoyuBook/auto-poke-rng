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
const {reference}=loadFixture('frlg-main-reverse-reference.zip');
const normalize=events=>events.filter(event=>event.event.startsWith('script.')&&event.event!=='script.progress').map(event=>{
  const value=JSON.parse(JSON.stringify(event));delete value.runId;
  if(value.event==='script.done'&&value.message==='')delete value.message;
  return value;
});
async function exited(child) {
  if(!child||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>{child.kill();reject(Error('main reverse script did not exit'));},5000);
    child.once('exit',()=>{clearTimeout(timer);resolve();});
  });
}
test('isolated production main reverse uses generated bridges and releases cancelled or failed input',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'主反查 发布隔离-'));
  const executable=path.join(directory,'poke-runtime.exe');
  const runtimeDirectory=path.dirname(require('../electron/runtime-path.cjs').runtimeExecutable());
  for(const file of ['poke-runtime.exe','opencv_world4120.dll','licenses'])fs.cpSync(path.join(runtimeDirectory,file),path.join(directory,file),{recursive:true});
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'],previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const controller=addSequenceApi(new RuntimeClient({role:'controller',testMode:true}));
  const children=[],sessions=[];let runner,events,done,onEvent=()=>{};
  async function start(row,text=row.text) {
    for(const file of ['seed_tables.json','python_vote.json','python_main_reverse.json']) {
      const target=path.join(directory,file);
      if(row.missing===file)fs.rmSync(target,{force:true});
      else if(file==='seed_tables.json')fs.copyFileSync(path.join(__dirname,'fixtures/frlg-script-tables/project',file),target);
      else fs.writeFileSync(target,'{}');
    }
    fs.writeFileSync(path.join(directory,'主反查.ecs'),text);events=[];let resolve;
    done=new Promise(complete=>resolve=complete);
    runner=new ScriptRunner({controller,rootDirectory:directory,emit:event=>{events.push(event);onEvent(event);if(event.event==='script.done')resolve(event);}});
    await runner.start({text,path:'主反查.ecs'});
    const child=runner.current?.child;children.push(child);return child;
  }
  async function released() {
    const state=await controller.call('controller.status');assert.equal(state.report.buttons,0);assert.equal(state.report.hat,8);
    const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});
  }
  function neutral(packets) {for(const packet of packets)assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128],'no input after failure/cancellation');}
  try {
    await controller.call('controller.connect',{port:'mock'});
    for(const row of reference.runs)await t.test(row.id,async()=>{
      const before=(await controller.call('controller.debug')).history.length;
      const child=await start(row);const timer=setTimeout(()=>void runner.stop('reverse replay timeout'),15000);
      try {
        await done;assert.deepEqual(normalize(events),normalize(row.events));await released();
        if(row.failed)neutral((await controller.call('controller.debug')).history.slice(before));
        sessions.push({id:row.id,status:events.at(-1).status,exactBusinessParity:true,leaseReleased:true});
      } finally {clearTimeout(timer);await runner.stop();await exited(child);}
    });
    const row=reference.runs.find(row=>row.id==='generated-formal');
    const text=row.text.replace('$有效最大消耗帧 = 32','$有效最大消耗帧 = 100000000').replace('$r=Python细分开始(1)','A DOWN\n$r=Python细分开始(1)');
    assert.notEqual(text,row.text);
    let reached;
    const scanning=new Promise(resolve=>reached=resolve);
    onEvent=event=>{if(event.event==='script.progress'&&event.text.includes('Python反查执行入口("执行反查扫描")'))reached();};
    const child=await start(row,text);const timer=setTimeout(()=>reached(),10000);
    await scanning;clearTimeout(timer);
    assert.ok(!events.some(event=>event.event==='script.done'));
    assert.ok(events.some(event=>event.event==='script.progress'&&event.text.includes('Python反查执行入口("执行反查扫描")')),'cancel inside native scan');
    const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {windowsHide:true,encoding:'utf8',timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    for(const module of modules) {
      assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);
      if(/poke-runtime|opencv/i.test(module.ModuleName))assert.ok(module.FileName.toLowerCase().startsWith(directory.toLowerCase()+path.sep));
    }
    const before=(await controller.call('controller.debug')).history.length;
    await runner.stop();assert.equal((await done).status,'cancelled');await exited(child);await released();
    neutral((await controller.call('controller.debug')).history.slice(before));
    assert.ok(!events.some(event=>event.event==='script.log'&&event.message.startsWith('DECISION=')));
    // A fresh script cannot inherit the cancelled scan's partial candidates.
    onEvent=()=>{};const restarted=await start(row);await done;await exited(restarted);assert.deepEqual(normalize(events),normalize(row.events));await released();
    for(const launch of launches)assert.equal(launch.executable,executable);
    const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/main-reverse-isolation.json');
    fs.writeFileSync(report,JSON.stringify({scope:'production ScriptRunner; exact generated scan bridges and mock controller, no physical device validation',sessions,
      modules,launches,cancelledDuringNativeScan:true,noInputAfterCancellation:true,restartFreshState:true},null,2));
  } finally {
    await runner?.stop();await controller.close();await Promise.all(children.map(exited));
    for(const [key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
