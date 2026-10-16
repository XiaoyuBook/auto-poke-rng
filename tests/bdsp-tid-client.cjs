const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {startWorker}=require('../electron/automation-worker.cjs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const capture=require('./frlg-generator-fixture.cjs').loadFixture('bdsp-capture-reference.zip').reference;
const root=path.resolve(__dirname,'..');
async function exited(child){
  if(!child.pid||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('automation did not exit'));},5000);child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
test('production TID host uses native capture, preserves script failures and cancels outstanding work without Python',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 TID隔离-'));
  for(const file of ['poke-runtime.exe','opencv_world4120.dll'])fs.copyFileSync(path.join(root,'runtime/bin/Release',file),path.join(directory,file));
  const executable=path.join(directory,'poke-runtime.exe');
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'];const previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const launches=[],children=[],sessions=[];
  const spawnProcess=(program,args,options)=>{launches.push({program,args});const child=cp.spawn(program,args,{...options,cwd:directory});children.push(child);return child;};
  const publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  const config={...capture.cases.find(row=>row.id==='tid/normal').input.config,kind:'tid',scriptRoot:directory,
    parameters:{start:'script',frame_threshold:8,target_display_tids:[123456],delay:0,loop_mode:'single',loop_count:1},
    scripts:{seed:{path:'中文 空格/测种.ecs',text:'A 100\n'},name:{path:'取名.ecs',text:'X 50\n'}}};
  let active;
  const awaitEvent=(promise)=>Promise.race([promise,active.done.then(result=>{throw Error('ended before expected event: '+JSON.stringify(result));})]);
  try{
    for(const row of require('./frlg-generator-fixture.cjs').loadFixture('bdsp-utilities-reference.zip').reference.cases.filter(row=>row.id.endsWith('command-before-kind')))
      await t.test(row.id,async()=>{
        active=startWorker(row.config,{spawnProcess});
        assert.deepEqual(await active.done,{status:'completed',result:row.expected.result});await exited(children.at(-1));
      });
    await t.test('failed seed script preserves the error and never starts capture',async()=>{
      const events=[],requests=[];
      active=startWorker(config,{spawnProcess,event:row=>events.push(row),request:async(method,params)=>{requests.push({method,params});throw Error('模拟控制器断开');}});
      assert.deepEqual(await active.done,{status:'failed',message:'模拟控制器断开',result:undefined});
      assert.deepEqual(requests,[{method:'script',params:{text:'A 100\n',name:'中文 空格/测种.ecs',scriptId:null}}]);
      assert.deepEqual(events.filter(row=>row.event==='progress').map(row=>row.progress.phase),['运行测种脚本','失败']);await exited(children.at(-1));
    });
    await t.test('capture starts through the real shared-frame reader and cancellation releases it',async()=>{
      config.video=await publisher.call('start',{path:path.join(root,'tests/fixtures/blink/open-frame.png')});
      const events=[],requests=[];let entered;const pending=new Promise(resolve=>{entered=resolve;});
      active=startWorker(config,{spawnProcess,event:row=>{events.push(row);if(row.event==='capture'&&row.stage==='capturing')entered();},request:async(method,params)=>{requests.push({method,params});return {};}});
      await awaitEvent(pending);const child=children.at(-1);
      const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
        `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{encoding:'utf8',windowsHide:true,timeout:10000});
      assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
      for(const module of modules){assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);}
      const result=await active.stop('视频源\n 断开；测试');assert.equal(result.status,'stopped');assert.deepEqual(await active.stop('重复停止'),result);await exited(child);
      assert.equal(requests.length,1);assert.equal(requests[0].method,'script');
      const logs=events.filter(row=>row.event==='log'&&row.message.startsWith('已请求停止'));
      assert.equal(logs.length,1);assert.match(logs[0].message,/原因=视频源 断开\/测试；阶段=TID\/SID测种/);
      assert.equal(events.filter(row=>row.event==='capture'&&row.stage==='complete').length,0);
      const start=events.find(row=>row.event==='capture'&&row.stage==='start');assert.equal(start.target,64);assert.match(start.captureId,/^[0-9a-f]{32}$/);
      sessions.push({capture:true,events,modules});
    });
    await t.test('capture errors retry through the existing zoom OCR request before the next seed script',async()=>{
      const video=await publisher.call('start',{path:path.join(root,'tests/fixtures/blink/open-frame.png')});
      const events=[],requests=[];let entered,release;const pending=new Promise(resolve=>{entered=resolve;});
      active=startWorker({...config,video,blink:{...config.blink,sourceWidth:99},parameters:{...config.parameters,start:'capture'}},{spawnProcess,event:row=>events.push(row),request:async(method,params)=>{
        requests.push({method,params});assert.equal(method,'ocr');assert.deepEqual(Object.keys(params).sort(),['operation','sharedImage']);
        entered();return new Promise(resolve=>{release=resolve;});
      }});
      await awaitEvent(pending);const result=await active.stop();assert.equal(result.status,'stopped');release({text:''});await exited(children.at(-1));
      assert.equal(requests.length,1);assert.ok(events.some(row=>row.event==='log'&&row.message==='TID/SID 测种失败: RuntimeError: 画面分辨率已改变，请重新框选；捕获服务将重新运行测种脚本'));
    });
    await t.test('capture recovery exits zoom through a fixed controller action before rerunning the seed script',async()=>{
      const video=await publisher.call('start',{path:path.join(root,'tests/fixtures/blink/open-frame.png')});
      const requests=[];let ocr=0,entered;const pending=new Promise(resolve=>{entered=resolve;});
      active=startWorker({...config,video,blink:{...config.blink,sourceWidth:99},parameters:{...config.parameters,start:'capture'}},{spawnProcess,request:async(method,params)=>{
        requests.push({method,params});
        if(method==='ocr')return {text:++ocr<=2?'缩放 锁定':''};
        if(method==='controller_action')return null;
        entered();return new Promise(()=>{});
      }});
      await awaitEvent(pending);
      assert.deepEqual(requests.map(row=>row.method),['ocr','ocr','controller_action','ocr','ocr','script']);
      assert.deepEqual(requests[2].params,{action:'exit_zoom'});
      assert.deepEqual(requests.at(-1).params,{text:config.scripts.seed.text,name:config.scripts.seed.path,scriptId:null});
      assert.equal((await active.stop()).status,'stopped');await exited(children.at(-1));
    });
    await t.test('stopping a pending script ignores late responses and the next worker is independent',async()=>{
      const requests=[],events=[];let entered,reply;const pending=new Promise(resolve=>{entered=resolve;});
      active=startWorker(config,{spawnProcess,event:row=>events.push(row),request:async(method,params)=>{requests.push({method,params});entered();return new Promise(resolve=>{reply=resolve;});}});
      await awaitEvent(pending);assert.equal((await active.stop('用户停止')).status,'stopped');reply({});await exited(children.at(-1));assert.equal(requests.length,1);
      assert.equal(events.filter(row=>row.event==='capture').length,0);
      active=startWorker({...config,scripts:{name:config.scripts.name}},{spawnProcess});assert.equal((await active.done).message,'测种脚本未配置');await exited(children.at(-1));
    });
    for(const input of ['malformed','eof','exit'])await t.test(input+' interrupts a pending seed script',async()=>{
      let entered;const pending=new Promise(resolve=>{entered=resolve;});
      active=startWorker(config,{spawnProcess,request:async()=>{entered();return new Promise(()=>{});}});await awaitEvent(pending);
      if(input==='exit')children.at(-1).kill();else if(input==='eof')children.at(-1).stdin.end();else children.at(-1).stdin.write('{malformed\n');
      assert.equal((await active.done).status,input==='exit'?'failed':'stopped');await exited(children.at(-1));
    });
    await t.test('immediate stop sends no script request',async()=>{
      let calls=0;active=startWorker(config,{spawnProcess,request:async()=>{calls++;return {};}});
      assert.equal((await active.stop()).status,'stopped');await exited(children.at(-1));assert.equal(calls,0);
    });
    for(const launch of launches){assert.equal(launch.program,executable);assert.deepEqual(launch.args.slice(0,3),['--role','automation','--run']);}
    fs.writeFileSync(path.join(root,'node_modules/.tmp/cpp-migration/bdsp-tid-isolation.json'),JSON.stringify({scope:'Production TID entry, real shared frame capture/error, cancellation and script requests; full capture/search/wait deterministic replay tested separately; no hardware claim',launches,sessions},null,2));
  }finally{
    await active?.stop();await publisher.close();await Promise.all(children.map(exited));
    for(const [key,value] of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
test('missing native TID host fails without fallback',async()=>{
  const previous=process.env.AUTO_POKE_RUNTIME;process.env.AUTO_POKE_RUNTIME='Z:/missing-tid-runtime.exe';const launches=[];
  try{const worker=startWorker({kind:'tid'},{spawnProcess:(program,args,options)=>{launches.push(program);return cp.spawn(program,args,options);}});
    const result=await worker.done;assert.equal(result.status,'failed');assert.match(result.message,/ENOENT/);assert.deepEqual(launches,['Z:/missing-tid-runtime.exe']);
  }finally{if(previous===undefined)delete process.env.AUTO_POKE_RUNTIME;else process.env.AUTO_POKE_RUNTIME=previous;}
});
