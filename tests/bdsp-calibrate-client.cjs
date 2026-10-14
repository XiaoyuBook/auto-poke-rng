const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {startWorker}=require('../electron/automation-worker.cjs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const reference=require('./frlg-generator-fixture.cjs').loadFixture('bdsp-services-reference.zip').reference;
const root=path.resolve(__dirname,'..');
async function exited(child){
  if(!child.pid||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('automation did not exit'));},5000);
    child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
test('production calibration uses native shared frames and the existing OCR request boundary without Python',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 对白校准-'));
  for(const file of ['poke-runtime.exe','opencv_world4120.dll'])fs.copyFileSync(path.join(root,'runtime/bin/Release',file),path.join(directory,file));
  const executable=path.join(directory,'poke-runtime.exe');
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'];
  const previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  const image=path.join(__dirname,'fixtures/ocr/layout-en-light24.png');
  const launches=[],children=[],sessions=[];
  const spawnProcess=(program,args,options)=>{launches.push({program,args});const child=cp.spawn(program,args,{...options,cwd:directory});children.push(child);return child;};
  let active;
  try{
    for(const species of [150,387,390,393])await t.test('species-'+species,async()=>{
      const video=await publisher.call('start',{path:image});const requests=[],events=[];
      active=startWorker({command:'calibrate',species,video},{spawnProcess,event:event=>events.push(event),request:async(method,params)=>{
        assert.equal(method,'ocr');assert.equal(params.operation,'text');assert.deepEqual(Object.keys(params).sort(),['field','imageBase64','operation']);
        const png=Buffer.from(params.imageBase64,'base64');assert.deepEqual([...png.subarray(0,8)],[137,80,78,71,13,10,26,10]);
        requests.push(params.field);
        return {text:requests.length===1?(species===150?'出現了！':'上吧！'):(species===150?'去吧！':'戰鬥')};
      }});
      const result=await active.done;assert.equal(result.status,'completed',result.message);
      assert.deepEqual(events,[{event:'ready'}]);assert.deepEqual(requests,species===150?['shiny_dialog','shiny_dialog']:['shiny_dialog','starter_battle']);
      assert.ok(Number.isFinite(result.result.interval)&&result.result.interval>=0);
      assert.equal(result.result.suggested,Number((result.result.interval*1.2).toFixed(3)));
      await exited(children.at(-1));sessions.push({species,result,requests});
    });
    for(const action of ['hold','stale','stop'])await t.test('video-'+action,async()=>{
      const video=await publisher.call('start',{path:image});await publisher.call(action);let requests=0;
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,request:async()=>{requests++;return {text:'去吧'};}});
      const result=await active.done;assert.equal(result.status,'failed');
      assert.equal(result.message,reference.host_cases.find(row=>row.action===action).events.at(-1).message);
      assert.equal(requests,0);await exited(children.at(-1));
    });
    await t.test('OCR failure propagates with the old diagnostic',async()=>{
      const video=await publisher.call('start',{path:image});
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,request:async()=>{throw Error('识别服务已退出');}});
      const result=await active.done;assert.equal(result.status,'failed');assert.equal(result.message,'Dialog OCR inference failed: 识别服务已退出');await exited(children.at(-1));
    });
    for(const row of reference.host_cases.filter(row=>row.id.startsWith('ocr-response/')))await t.test(row.id,async()=>{
      const video=await publisher.call('start',{path:image});const requests=[],events=[];
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,event:event=>events.push(event),request:async(method,params)=>{
        requests.push({method,params});if(row.response.error)throw Error(row.response.error);return row.response.result;
      }});
      const result=await active.done;assert.equal(result.status,'failed');assert.equal(result.message,row.events.at(-1).message);
      assert.deepEqual(events,[{event:'ready'}]);
      assert.deepEqual(requests,row.events.filter(event=>event.event==='request').map(({method,params})=>({method,params})));
      await exited(children.at(-1));
    });
    await t.test('cancel in an outstanding OCR request rejects late replies and releases the worker',async()=>{
      const video=await publisher.call('start',{path:image});let entered,reply;
      const pending=new Promise(resolve=>{entered=resolve;});let calls=0;
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,request:async()=>{
        calls++;entered();return new Promise(resolve=>{reply=resolve;});
      }});
      await Promise.race([pending,active.done.then(result=>{throw Error(JSON.stringify(result));})]);
      const child=children.at(-1);
      const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
        `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
        {encoding:'utf8',windowsHide:true,timeout:10000});
      assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
      for(const module of modules){assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);}
      const result=await active.stop();assert.equal(result.status,'stopped');assert.deepEqual(await active.stop(),result);
      reply({text:'出现了！'});await exited(child);assert.equal(calls,1);
      sessions.push({cancelled:true,lateReplyIgnored:true,modules});
    });
    await t.test('unexpected worker exit fails and the next worker starts independently',async()=>{
      const video=await publisher.call('start',{path:image});let entered;
      const pending=new Promise(resolve=>{entered=resolve;});
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,request:async()=>{entered();return new Promise(()=>{});}});
      await Promise.race([pending,active.done.then(result=>{throw Error(JSON.stringify(result));})]);
      children.at(-1).kill();assert.equal((await active.done).status,'failed');await exited(children.at(-1));
      let calls=0;
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,request:async()=>({text:++calls===1?'出现了！':'去吧'})});
      assert.equal((await active.done).status,'completed');await exited(children.at(-1));
    });
    for(const input of ['malformed','eof'])await t.test(input+' stdin cancels an outstanding request',async()=>{
      const video=await publisher.call('start',{path:image});const messages=[];
      const child=spawnProcess(executable,['--role','automation','--run'],{windowsHide:true,stdio:['pipe','pipe','pipe'],env:process.env});
      const done=new Promise((resolve,reject)=>{
        const timeout=setTimeout(()=>{child.kill();reject(Error('raw calibration timeout'));},5000);let buffer='';
        child.once('error',error=>{clearTimeout(timeout);reject(error);});
        child.once('exit',()=>{clearTimeout(timeout);if(!messages.some(row=>row.event==='done'))reject(Error('calibration exited without terminal event'));});
        child.stdout.setEncoding('utf8');child.stdout.on('data',chunk=>{
          buffer+=chunk;let end;
          while((end=buffer.indexOf('\n'))>=0){
            const message=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);messages.push(message);
            if(message.event==='request'){if(input==='eof')child.stdin.end();else child.stdin.write('{malformed\n');}
            if(message.event==='done'){clearTimeout(timeout);child.stdin.end();resolve(message);}
          }
        });
      });
      child.stdin.write(JSON.stringify({command:'calibrate',species:150,video})+'\n');
      assert.deepEqual(await done,{event:'done',status:'stopped',message:'Dialog OCR inference failed: 自动流程已停止'});
      await exited(child);assert.deepEqual(messages.map(row=>row.event),['runtime.ready','ready','request','done']);
    });
    await t.test('immediate and repeated stop do not issue OCR work',async()=>{
      const video=await publisher.call('start',{path:image});let calls=0;
      active=startWorker({command:'calibrate',species:150,video},{spawnProcess,request:async()=>{calls++;return {text:''};}});
      const result=await active.stop();assert.equal(result.status,'stopped');assert.deepEqual(await active.stop(),result);
      await exited(children.at(-1));assert.equal(calls,0);
    });
    for(const launch of launches){assert.equal(launch.program,executable);assert.deepEqual(launch.args.slice(0,3),['--role','automation','--run']);}
    const report=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-calibrate-isolation.json');
    fs.mkdirSync(path.dirname(report),{recursive:true});fs.writeFileSync(report,JSON.stringify({scope:'calibration only; real shared frames; replayed OCR text; not hardware or complete BDSP automation',launches,sessions},null,2));
  }finally{
    await active?.stop();await publisher.close();await Promise.all(children.map(exited));
    for(const [key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});

test('missing native calibration runtime fails visibly without Python fallback',async()=>{
  const previous=process.env.AUTO_POKE_RUNTIME;process.env.AUTO_POKE_RUNTIME='Z:/missing-native.exe';const launches=[];
  try{
    const worker=startWorker({command:'calibrate',species:150},{spawnProcess:(program,args,options)=>{launches.push(program);return cp.spawn(program,args,options);}});
    const result=await worker.done;assert.equal(result.status,'failed');assert.match(result.message,/ENOENT/);assert.deepEqual(launches,['Z:/missing-native.exe']);
  }finally{if(previous===undefined)delete process.env.AUTO_POKE_RUNTIME;else process.env.AUTO_POKE_RUNTIME=previous;}
});
