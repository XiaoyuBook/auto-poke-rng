const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const cp=require('node:child_process');
const launches=[],originalSpawn=cp.spawn;
cp.spawn=(executable,args,options)=>{launches.push({executable,args});return originalSpawn(executable,args,options);};
const {ScriptRunner,addSequenceApi}=require('../electron/script-runner.cjs');
const {RuntimeClient}=require('../electron/runtime-client.cjs');
cp.spawn=originalSpawn;
const source=[
  'FUNC 识别抓捕对象名称优先OCR($threshold: INT): STRING','    RETURN "PIKACHU"','ENDFUNC',
  'FUNC CheckCaptureShiny($dex: INT, $threshold: INT): INT','    RETURN 0','ENDFUNC',
  'FUNC 钓鱼(): INT','    A DOWN','    WAIT 5500','    $name = 识别抓捕对象名称优先OCR(85)',
  '    $shiny = CheckCaptureShiny(25, 85)','    A 1','    RETURN 1','ENDFUNC',
].join('\n');
async function exited(child) {
  if(!child||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('audio diagnostic child did not exit'));},5000);child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
async function until(predicate,message,timeout=5000) {
  const end=Date.now()+timeout;
  while(Date.now()<end){if(await predicate())return;await new Promise(resolve=>setTimeout(resolve,20));}
  throw Error(message);
}
test('production audio diagnostic consumes native PCM without Python and preserves all controller actions',{timeout:45000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'音频 原生隔离-')),executable=path.join(directory,'poke-runtime.exe');
  for(const file of ['poke-runtime.exe','opencv_world4120.dll','licenses','frlg-audio'])fs.cpSync(path.resolve(__dirname,'../runtime/bin/Release',file),path.join(directory,file),{recursive:true});
  fs.mkdirSync(path.join(directory,'lib'));fs.writeFileSync(path.join(directory,'lib/17_获取_野生目标.ecs'),source);
  const text='$r=钓鱼()\nPRINT "DONE=" & $r\nX 1';fs.writeFileSync(path.join(directory,'音频.ecs'),text);
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'],previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
  const controller=addSequenceApi(new RuntimeClient({role:'controller',testMode:true})),audio=new RuntimeClient({role:'audio',testMode:true});
  let descriptor={status:'idle'},runner,events,done,onEvent=()=>{};const children=[],requests=[];
  const call=controller.call.bind(controller);controller.call=(method,params,...rest)=>{
    if(['controller.sequence','controller.key','controller.stick'].includes(method)){
      const copy=JSON.parse(JSON.stringify(params));delete copy.owner;delete copy.operationId;requests.push({method,params:copy});
    }
    return call(method,params,...rest);
  };
  async function connected(){await audio.call('audio.start',{deviceId:'synthetic',sampleRate:48000,channels:2,packetMs:10});await until(async()=>{descriptor=await audio.call('audio.status');return descriptor.status==='connected';},'audio not connected');}
  async function start(enabled=true){events=[];let complete;done=new Promise(resolve=>complete=resolve);
    runner=new ScriptRunner({controller,rootDirectory:directory,getAudio:()=>descriptor,emit:event=>{events.push(event);onEvent(event);if(event.event==='script.done')complete(event);}});
    await runner.start({text,path:'音频.ecs',audioDiagnostic:enabled});const child=runner.current?.child;children.push(child);return child;
  }
  async function released(){const state=await controller.call('controller.status');assert.equal(state.report.buttons,0);assert.equal(state.report.hat,8);const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});}
  const line=()=>events.filter(event=>event.event==='script.log'&&event.message.includes('窗口=')).map(event=>event.message).join('\n');
  const noLateInput=packets=>{for(const packet of packets)assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128]);};
  const audit={scope:'Native script/controller/audio roles in isolated directory; synthetic audio and simulated OCR/image answers, no physical hardware validation',runs:[]};
  try{
    await controller.call('controller.connect',{port:'mock'});await connected();
    let disabledRequests;
    for(const enabled of [false,true])await t.test(enabled?'enabled-normal':'disabled-control-baseline',async()=>{
      const first=requests.length,child=await start(enabled),timer=setTimeout(()=>void runner.stop('audio replay timeout'),10000);
      try{
        if(enabled){
          await until(()=>events.some(event=>event.event==='script.progress'&&event.text.includes('WAIT 5500')),'audio window not entered');
          const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
            `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{windowsHide:true,encoding:'utf8',timeout:10000});
          assert.equal(probe.status,0,probe.stderr);audit.modules=JSON.parse(probe.stdout);
          for(const module of audit.modules){assert.doesNotMatch(module.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);}
        }
        assert.equal((await done).status,'completed');await released();
        if(enabled){assert.deepEqual(requests.slice(first),disabledRequests);assert.match(line(),/未检出闪光音效/);assert.match(line(),/threshold=0.85/);assert.match(line(),/reader_mode=batch/);assert.match(line(),/window_seconds=5.500/);}
        else{disabledRequests=requests.slice(first);assert.equal(line(),'');}
        assert.ok(events.some(event=>event.event==='script.log'&&event.message.trim()==='DONE=1'));
        audit.runs.push({enabled,status:'completed',diagnostic:line(),sameControllerActions:enabled});
      }finally{clearTimeout(timer);await runner.stop();await exited(child);}
    });
    await t.test('audio session stops independently; script still completes',async()=>{
      const child=await start(),timer=setTimeout(()=>void runner.stop('audio failure timeout'),10000);
      try{
        await until(()=>events.some(event=>event.event==='script.progress'&&event.text.includes('WAIT 5500')),'source failure window not entered');
        await audio.call('audio.stop');
        assert.equal((await done).status,'completed');assert.match(line(),/无法判定/);assert.match(line(),/音频读取失败或会话已变化/);await released();
        audit.runs.push({id:'audio-source-stop',status:'completed',diagnostic:line()});
      }finally{clearTimeout(timer);await runner.stop();await exited(child);}
    });
    await t.test('cancel pending wait; diagnostics cannot send later input',async()=>{
      await connected();const child=await start();
      try{
        await until(()=>events.some(event=>event.event==='script.progress'&&event.text.includes('WAIT 5500')),'cancel window not entered');
        const before=(await controller.call('controller.debug')).history.length;
        await runner.stop();assert.equal((await done).status,'cancelled');noLateInput((await controller.call('controller.debug')).history.slice(before));await released();
        assert.ok(!events.some(event=>event.event==='script.log'&&event.message.startsWith('DONE=')));
        audit.runs.push({id:'cancel',status:'cancelled',neutralOnly:true,leaseReleased:true});
      }finally{await runner.stop();await exited(child);}
    });
    for(const launch of launches)assert.equal(launch.executable,executable);audit.launches=launches;
    const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/audio-diagnostic-isolation.json');fs.mkdirSync(path.dirname(report),{recursive:true});fs.writeFileSync(report,JSON.stringify(audit,null,2));
  }finally{
    await runner?.stop();await audio.close();await controller.close();await Promise.all(children.map(exited));
    for(const [key,value]of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
