const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {startWorker}=require('../electron/automation-worker.cjs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const fixture=require('./frlg-generator-fixture.cjs').loadFixture('bdsp-utilities-reference.zip').reference;
async function exited(child) {
  if(!child.pid||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('automation utility did not exit'));},5000);
    child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
test('production utility worker uses an isolated native Release, preserves results and cancels without Python',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 计算隔离-'));
  for(const file of ['poke-runtime.exe','opencv_world4120.dll'])fs.copyFileSync(path.resolve(__dirname,'../runtime/bin/Release',file),path.join(directory,file));
  const executable=path.join(directory,'poke-runtime.exe');
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'];
  const previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const children=[],launches=[],events=[];
  const spawnProcess=(program,args,options)=>{
    launches.push({program,args});const child=cp.spawn(program,args,{...options,cwd:directory});children.push(child);return child;
  };
  let audit;
  try {
    for(const id of ['delay/mean/weighted/weights','delay/dense_interval/weighted/tie','delay/config-3','delay/metadata-17',
      'tid/edge-0-4','tid/edge-3-4097','tid/invalid-5','tid/ui-upper-bound'])await t.test(id,async()=>{
      const row=fixture.cases.find(row=>row.id===id);assert.ok(row);
      const worker=startWorker(row.config,{spawnProcess,event:message=>events.push(message)});
      try {
        const result=await worker.done;
        assert.deepEqual(result,row.expected.error?{status:'failed',message:row.expected.error.message,result:undefined}:
          {status:'completed',result:row.expected.result});
      }finally{await worker.stop();await exited(children.at(-1));}
    });
    await t.test('immediate stop, repeated stop and restart do not expose stale results',async()=>{
      const row=fixture.cases.find(row=>row.id==='tid/ui-upper-bound');
      const worker=startWorker(row.config,{spawnProcess,event:message=>events.push(message)});
      const result=await worker.stop();assert.equal(result.status,'stopped');
      assert.deepEqual(await worker.stop(),result);await exited(children.at(-1));
      const next=fixture.cases.find(row=>row.id==='tid/edge-0-4');
      const restarted=startWorker(next.config,{spawnProcess,event:message=>events.push(message)});
      assert.deepEqual(await restarted.done,{status:'completed',result:next.expected.result});await exited(children.at(-1));
    });
    assert.deepEqual(events,[],'old utility commands emit only result/done, not runtime.ready');
    for(const launch of launches){assert.equal(launch.program,executable);assert.deepEqual(launch.args.slice(0,3),['--role','automation','--run']);}
    audit=new NativeJsonl('automation',{executable,cwd:directory});
    const row=fixture.cases.find(row=>row.id==='delay/mean/weighted/weights');
    assert.deepEqual(await audit.call('automation.command',row.config),row.expected.result);
    const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${audit.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {encoding:'utf8',windowsHide:true,timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    for(const item of modules){assert.doesNotMatch(item.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(item.FileName,/\.deps|auto-poke-rng\\runtime/i);}
    const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-utilities-isolation.json');
    fs.mkdirSync(path.dirname(report),{recursive:true});fs.writeFileSync(report,JSON.stringify({scope:'delay/TID utilities only; no automatic workflow or hardware validation',
      modules,launches,exactResultParity:true,noUtilityEventsAdded:true,immediateCancellationAndRestart:true},null,2));
  }finally{
    await audit?.close();await Promise.all(children.map(exited));
    for(const[key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});

test('a missing native utility binary is a visible error and never falls back to Python',async()=>{
  const previous=process.env.AUTO_POKE_RUNTIME;process.env.AUTO_POKE_RUNTIME='Z:/missing-native.exe';
  const launches=[];
  try{
    const worker=startWorker({command:'delay-estimate',profile:{config:{},samples:[]}},{spawnProcess:(program,args,options)=>{
      launches.push(program);return cp.spawn(program,args,options);
    }});
    const result=await worker.done;assert.equal(result.status,'failed');assert.match(result.message,/ENOENT/);
    assert.deepEqual(launches,['Z:/missing-native.exe']);
  }finally{if(previous===undefined)delete process.env.AUTO_POKE_RUNTIME;else process.env.AUTO_POKE_RUNTIME=previous;}
});
