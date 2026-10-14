const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {startWorker}=require('../electron/automation-worker.cjs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const root=path.resolve(__dirname,'..');
const reference=loadFixture('bdsp-static-host-reference.zip').reference;
async function exited(child){
  if(!child?.pid||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('static host failed to release threads'));},5000);child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
test('static production selection is native without a Python fallback',async()=>{
  const previous=process.env.AUTO_POKE_RUNTIME;process.env.AUTO_POKE_RUNTIME='Z:/missing-static-native.exe';const launches=[];
  try{const worker=startWorker({kind:'static'},{spawnProcess:(program,args,options)=>{launches.push({program,args});return cp.spawn(program,args,options);}});
    assert.equal((await worker.done).status,'failed');assert.equal(launches.length,1);assert.equal(launches[0].program,'Z:/missing-static-native.exe');assert.deepEqual(launches[0].args.slice(0,3),['--role','automation','--run']);
  }finally{if(previous===undefined)delete process.env.AUTO_POKE_RUNTIME;else process.env.AUTO_POKE_RUNTIME=previous;}
});
test('isolated static host cancels capture and owns concurrent shiny requests through teardown',{timeout:90000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 定点并发隔离-'));
  for(const name of ['poke-runtime.exe','opencv_world4120.dll'])fs.copyFileSync(path.join(root,'runtime/bin/Release',name),path.join(directory,name));
  const replayExe=path.join(directory,'bdsp-static-session-replay.exe');fs.copyFileSync(path.join(root,'runtime/build/Release/bdsp-static-session-replay.exe'),replayExe);
  const executable=path.join(directory,'poke-runtime.exe'),images={};
  for(const name of ['open-frame','closed-frame','screen']){images[name]=path.join(directory,name+'.png');fs.copyFileSync(path.join(root,'tests/fixtures/blink',name+'.png'),images[name]);}
  const frameFile=path.join(directory,'完整定点帧.json');fs.writeFileSync(frameFile,JSON.stringify({images,frames:loadFixture('bdsp-capture-reference.zip').reference.cases.find(row=>row.id==='player/normal').input.frames}));
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'];const previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const children=[],launches=[],sessions=[];let active,useReplay=false;
  const spawnProcess=(program,args,options)=>{
    assert.equal(program,executable,'production dispatch must select the native EXE');
    if(useReplay){program=replayExe;args=[...args,'--fixture',frameFile,'--real-threads'];}
    launches.push({program,args});const child=cp.spawn(program,args,{...options,cwd:directory});children.push(child);return child;
  };
  const publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  const base=structuredClone(reference.cases.find(row=>row.id==='known-miss').config);
  const pending=()=>{let resolve;const promise=new Promise(value=>{resolve=value;});return {promise,resolve};};
  const awaitEvent=promise=>Promise.race([promise,active.done.then(value=>{throw Error('ended before boundary: '+JSON.stringify(value));})]);
  const profile={config:{strategy:'fixed',baseline_delay:100},samples:[]};
  const rows=[{advances:103,pid:'F1234567',ec:'00000000',ivs:[31,31,31,31,31,31],stats:[150,100,90,110,80,120],nature:3}];
  const standard=method=>method==='delay_profile'?profile:method==='search'?rows:null;
  try{
    await t.test('real PKFRAME1 capture cancels and cannot advance to the hit script',async()=>{
      const video=await publisher.call('start',{path:images['open-frame']});const captured=pending(),events=[],requests=[];
      active=startWorker({...base,video},{spawnProcess,event:event=>{events.push(event);if(event.event==='capture'&&event.stage==='capturing')captured.resolve();},request:async(method,params)=>{requests.push({method,params});return standard(method);}});
      await awaitEvent(captured.promise);const child=children.at(-1);
      const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',`[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{encoding:'utf8',windowsHide:true,timeout:10000});
      assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
      for(const module of modules){assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);}
      const result=await active.stop();assert.equal(result.status,'stopped');assert.deepEqual(await active.stop(),result);await exited(child);
      assert.equal(requests.filter(row=>row.method==='script').length,1);assert.ok(!events.some(row=>row.event==='capture'&&row.stage==='complete'));
      sessions.push({scope:'shipping capture/cancel',result,requests,modules});
    });
    useReplay=true;
    for(const outcome of ['miss','shiny','unknown'])await t.test('real script thread: '+outcome,async()=>{
      const events=[],requests=[];let release,scriptId,ocr=0,scriptReturned=false;const started=pending();
      const config={...base,parameters:{...base.parameters,shiny_threshold_seconds:outcome==='shiny'?.05:.2}};
      active=startWorker(config,{spawnProcess,event:event=>{
        events.push(event);if(event.event==='shiny'&&event.kind==='result'&&outcome!=='miss'){assert.equal(event.status,outcome);release?.();}
      },request:async(method,params)=>{
        requests.push({method,params});
        if(method==='script'&&params.scriptId){scriptId=params.scriptId;started.resolve();await new Promise(resolve=>{release=resolve;});scriptReturned=true;return null;}
        if(method==='ocr'){await started.promise;++ocr;return {text:ocr===1?'出现了！':outcome==='unknown'?'':'去吧'};}
        if(method==='stop_script'){assert.equal(params.scriptId,scriptId);release();return null;}
        return standard(method);
      }});
      const result=await active.done;assert.equal(result.status,'completed',JSON.stringify(result));await exited(children.at(-1));assert.equal(scriptReturned,true);
      assert.equal(requests.filter(row=>row.method==='stop_script').length,outcome==='miss'?1:0);
      assert.equal(events.filter(row=>row.event==='shiny'&&row.kind==='script'&&row.status==='done').length,1);
      assert.ok(events.some(row=>row.event==='shiny'&&row.kind==='result'&&row.status===(outcome==='miss'?'not_shiny':outcome)));
      sessions.push({scope:'real hit thread, fixed camera/clock, '+outcome,result,events,requests});
    });
    for(const boundary of ['stop','eof','malformed','exit'])await t.test(boundary+' while hit script and OCR are both waiting',async()=>{
      const hit=pending(),ocr=pending(),requests=[],replies=[];
      active=startWorker(base,{spawnProcess,request:async(method,params)=>{
        requests.push({method,params});if(method==='script'&&params.scriptId||method==='ocr'){
          (method==='ocr'?ocr:hit).resolve();return new Promise(resolve=>{replies.push(resolve);});
        }return standard(method);
      }});
      await awaitEvent(Promise.all([hit.promise,ocr.promise]));const child=children.at(-1);
      if(boundary==='stop')await active.stop();else if(boundary==='eof')child.stdin.end();else if(boundary==='malformed')child.stdin.write('{bad-json\n');else child.kill();
      const result=await active.done;assert.equal(result.status,boundary==='exit'?'failed':'stopped');for(const reply of replies)reply({text:'迟到结果'});await exited(child);
      assert.equal(requests.filter(row=>row.method==='script').length,2);assert.equal(requests.filter(row=>row.method==='stop_script').length,0);
      sessions.push({scope:boundary+' concurrent pending requests',result,requests});
    });
    await t.test('roamer ignores unrelated battle events and starts OCR only for the active script',async()=>{
      const hit=pending(),requests=[];let id,release,ocr=0;
      const config={...base,species:481,scripts:{...base.scripts,hit:{...base.scripts.hit,text:'_瞬移精灵槽位=1\nB 30\n'}}};
      active=startWorker(config,{spawnProcess,request:async(method,params)=>{
        requests.push({method,params});if(method==='script'&&params.scriptId){id=params.scriptId;hit.resolve();return new Promise(resolve=>{release=resolve;});}
        if(method==='ocr')return {text:++ocr===1?'出现了！':'去吧'};
        if(method==='stop_script'){release(null);return null;}return standard(method);
      }});
      await awaitEvent(hit.promise);active.send({event:'battle',scriptId:'old-script'});
      await new Promise(resolve=>setTimeout(resolve,120));assert.equal(ocr,0);
      active.send({event:'battle',scriptId:id});assert.equal((await active.done).status,'completed');await exited(children.at(-1));assert.equal(ocr,2);
    });
    useReplay=false;
    await t.test('fresh worker fails missing scripts without inheriting prior cancellation',async()=>{
      active=startWorker({...base,scripts:{...base.scripts,hit:null}},{spawnProcess});assert.equal((await active.done).message,'请选择撞闪脚本');await exited(children.at(-1));
    });
    fs.writeFileSync(path.join(root,'node_modules/.tmp/cpp-migration/bdsp-static-isolation.json'),JSON.stringify({scope:'shipping capture and isolated real asynchronous Session tasks; full success uses fixed camera/clock, no hardware claim',launches,sessions},null,2));
  }finally{
    await active?.stop();await publisher.close();await Promise.all(children.map(exited));
    for(const [key,value] of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
