const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {ScriptRunner,addSequenceApi}=require('../electron/script-runner.cjs');
const {RuntimeClient}=require('../electron/runtime-client.cjs');
const reference=require('./fixtures/frlg-vote-reference.json');
const normalize=events=>events.filter(event=>['script.started','script.log','script.done'].includes(event.event)).map(event=>{
  const value=JSON.parse(JSON.stringify(event));delete value.runId;if(value.message==='')delete value.message;return value;
});
async function exited(child) {
  if(!child||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>{child.kill();reject(Error('Vote script did not exit after completion'));},5000);
    child.once('exit',()=>{clearTimeout(timer);resolve();});
  });
}
test('isolated production Vote retains negative arithmetic and located index errors without later input', {timeout:30000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'投票 隔离回放-'));
  for(const file of ['poke-runtime.exe','opencv_world4120.dll','licenses'])fs.cpSync(path.resolve(__dirname,'../runtime/bin/Release',file),path.join(directory,file),{recursive:true});
  fs.copyFileSync(path.join(__dirname,'fixtures/frlg-script-tables/project/seed_tables.json'),path.join(directory,'seed_tables.json'));
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'],previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:path.join(directory,'poke-runtime.exe'),AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const controller=addSequenceApi(new RuntimeClient({role:'controller',testMode:true}));let runner;
  const children=[];
  try{
    await controller.call('controller.connect',{port:'mock'});
    for(const row of reference.runs)await t.test(row.id,async()=>{
      const snapshot=path.join(directory,'python_vote.json');if(row.missing_vote)fs.rmSync(snapshot,{force:true});else fs.writeFileSync(snapshot,'{}');
      fs.writeFileSync(path.join(directory,'投票.ecs'),row.text);const events=[];let resolve;
      const done=new Promise(complete=>resolve=complete);
      runner=new ScriptRunner({controller,rootDirectory:directory,emit:event=>{events.push(event);if(event.event==='script.done')resolve();}});
      const before=(await controller.call('controller.debug')).history.length;
      await runner.start({text:row.text,path:'投票.ecs'});const child=runner.current?.child;children.push(child);
      const timer=setTimeout(()=>void runner.stop('vote replay timeout'),10000);
      try{
        await done;assert.deepEqual(normalize(events),normalize(row.events));
        const status=await controller.call('controller.status');assert.equal(status.report.buttons,0);assert.equal(status.report.hat,8);
        if(row.failed)for(const packet of (await controller.call('controller.debug')).history.slice(before))assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128],'no X after failure');
        const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});
      }finally{clearTimeout(timer);await runner.stop();await exited(child);}
    });
  }finally{
    await runner?.stop();await controller.close();await Promise.all(children.map(exited));
    for(const [key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
