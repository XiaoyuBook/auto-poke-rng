const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {spawnSync}=require('node:child_process');
const {NativeJsonl}=require('./native-jsonl.cjs');
const reference=require('./fixtures/blink/reference.json');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function until(check,message){for(let i=0;i<150;++i){if(await check())return;await delay(20);}throw Error(message);}

test('isolated native blink reads existing shared frames, stops, restarts and detects source loss',async()=>{
  const root=path.resolve(__dirname,'..');const isolated=fs.mkdtempSync(path.join(os.tmpdir(),'眨眼 原生隔离-'));
  const files=['poke-runtime.exe','opencv_world4120.dll'];for(const name of files)fs.copyFileSync(path.join(root,'runtime/bin/Release',name),path.join(isolated,name));
  const env={PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_PYTHON:path.join(isolated,'no-python.exe'),PYTHONPATH:'',VIRTUAL_ENV:''};
  const options={executable:path.join(isolated,'poke-runtime.exe'),cwd:isolated,env};
  const video=new NativeJsonl('video',{...options,testMode:true}),blink=new NativeJsonl('blink',options);
  try {
    const row=reference.cases.find(x=>x.id==='recover/0/0');assert.deepEqual(await blink.call('blink.recover',row.params),row.result);
    await video.call('video.start',{deviceId:'synthetic',width:320,height:240,fps:60});
    let state;
    await until(async()=>{state=await video.call('video.status');return state.status==='connected';},'synthetic source did not connect');
    const config={mode:'preview',eye:fs.readFileSync(path.join(__dirname,'fixtures/blink/eye.png')).toString('base64'),
      roi:{x:20,y:150,width:160,height:60},sourceWidth:320,sourceHeight:240,threshold:.9,npc:0,video:{sharedMemory:state.sharedMemory}};
    await blink.call('blink.start',config);
    await until(()=>blink.events.some(x=>x.event==='progress'),'native preview produced no match');
    await assert.rejects(blink.call('blink.start',config),/already running/);
    await blink.call('blink.stop');const stopped=blink.events.length;await delay(180);assert.equal(blink.events.length,stopped,'events after stop');
    await blink.call('blink.start',config);await until(()=>blink.events.length>stopped+1,'restart produced no frames');
    const probe=spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${blink.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {encoding:'utf8',windowsHide:true,timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    for(const m of modules){assert.doesNotMatch(m.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(m.FileName,/\.deps|runtime\\python/i);}
    await video.call('video.stop');await until(()=>blink.events.some(x=>x.event==='error'&&/stopped|stale/.test(x.message)),'source loss not reported');
    await blink.call('blink.stop');
    await video.call('video.start',{deviceId:'synthetic',width:320,height:240,fps:60});
    await until(async()=>{state=await video.call('video.status');return state.status==='connected';},'source restart did not connect');
    config.video.sharedMemory=state.sharedMemory;const beforeRestart=blink.events.length;
    await blink.call('blink.start',config);await until(()=>blink.events.slice(beforeRestart).some(x=>x.event==='progress'),'reader did not reconnect');
    video.child.kill();await until(()=>blink.events.slice(beforeRestart).some(x=>x.event==='error'&&/stopped|stale|publication/.test(x.message)),'writer crash not reported');
    await blink.call('blink.stop');assert.equal(blink.stderr,'');
    const output=path.join(root,'node_modules/.tmp/cpp-migration/blink-isolation.json');fs.mkdirSync(path.dirname(output),{recursive:true});
    fs.writeFileSync(output,JSON.stringify({scope:'manual blink worker and synthetic video, not BDSP automation or physical capture',files,modules,
      exactRecovery:true,sharedFramePreview:true,stopAndRestart:true,sourceLoss:true,writerCrash:true,isolatedDirectoryRemovedAfterTest:true},null,2)+'\n');
  }finally{await blink.close();await video.close();fs.rmSync(isolated,{recursive:true,force:true});}
});
