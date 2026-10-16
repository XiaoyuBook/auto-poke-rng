// Real React start/stop -> production IPC/worker/ScriptRunner/controller.
// The complete success uses the identical native Session with test-only frame
// and clock injection; capture cancellation uses the shipping executable and
// a real PKFRAME1 mapping. Neither path runs Python or simulates worker events.
const {app,BrowserWindow,ipcMain}=require('electron');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const {playback}=require('./bdsp-tid-fixture.cjs');
const root=path.resolve(__dirname,'..'),output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-tid-electron');
fs.mkdirSync(output,{recursive:true});app.setPath('userData',fs.mkdtempSync(path.join(output,'profile-')));
const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 TID页面隔离-'));
for(const name of ['poke-runtime.exe','opencv_world4120.dll','licenses'])fs.cpSync(path.join(root,'runtime/bin/Release',name),path.join(directory,name),{recursive:true});
const replayExe=path.join(directory,'bdsp-tid-session-replay.exe');fs.copyFileSync(path.join(root,'runtime/build/Release/bdsp-tid-session-replay.exe'),replayExe);
const fixture=loadFixture('bdsp-tid-host-reference.zip').reference.cases.find(row=>row.id==='script-to-name');
for(const script of Object.values(fixture.config.scripts)){const target=path.join(directory,script.path);fs.mkdirSync(path.dirname(target),{recursive:true});fs.writeFileSync(target,script.text);}
const frameFile=playback(directory);
Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:path.join(directory,'poke-runtime.exe'),AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
const launches=[],children=[],originalSpawn=cp.spawn,workerEvents=[];let useReplay=true,automationChild;
cp.spawn=(program,args,options)=>{
  if(args[0]==='--role'&&args[1]==='automation'&&args.includes('--run')){
    if(useReplay){program=replayExe;args=[...args,'--fixture',frameFile];}
  }
  const child=originalSpawn(program,args,{...options,cwd:directory});children.push(child);launches.push({program,args});
  if(args[1]==='automation'){
    automationChild=child;let buffer='';child.stdout.setEncoding('utf8');child.stdout.on('data',chunk=>{
      buffer+=chunk;let end;while((end=buffer.indexOf('\n'))>=0){workerEvents.push(JSON.parse(buffer.slice(0,end)));buffer=buffer.slice(end+1);}
    });
  }
  return child;
};
const {registerDevices}=require('../electron/devices.cjs');
const {registerAutomation}=require('../electron/automation.cjs');
const {registerRng}=require('../electron/rng-client.cjs');
const {registerBlink}=require('../electron/blink-client.cjs');
const {registerScriptFiles}=require('../electron/script-files.cjs');
const {registerPanelWindows}=require('../electron/panel-windows.cjs');
const {NativeJsonl}=require('./native-jsonl.cjs');
cp.spawn=originalSpawn;
app.commandLine.appendSwitch('disable-gpu');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let devices,automation,rng,blink,publisher;
const timer=setTimeout(()=>{console.error('BDSP TID Electron timeout');app.exit(1);},90000);
app.whenReady().then(async()=>{
  const main=new BrowserWindow({width:1500,height:940,show:false,webPreferences:{preload:path.join(root,'electron/preload.cjs'),contextIsolation:true,sandbox:true,offscreen:true,backgroundThrottling:false}});
  const js=code=>main.webContents.executeJavaScript(code,true);
  const until=async(action,name)=>{for(let i=0;i<400;i++){if(await action())return;await delay(25);}throw Error(name+': '+JSON.stringify(automation?.getState().state)+' / '+await js('document.body.innerText'));};
  const click=async text=>{
    await until(()=>js(`Boolean(Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}&&x.getClientRects().length&&!x.matches(':disabled')))`),'enabled '+text);
    await js(`Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}&&x.getClientRects().length&&!x.matches(':disabled')).click()`);
  };
  const loadWindow=(window,query={})=>window.loadFile(path.join(root,'dist/index.html'),{query});
  ipcMain.handle('app:metadata',()=>({name:'Auto Poke RNG',version:'test',platform:'win32'}));ipcMain.handle('frlg-automation:state',()=>null);ipcMain.handle('qq:state',()=>null);
  registerPanelWindows({getMainWindow:()=>main,loadWindow});registerScriptFiles({getMainWindow:()=>main,rootDirectory:directory});
  devices=registerDevices({ipcMain,getWindows:()=>BrowserWindow.getAllWindows(),rootDirectory:directory,testMode:true});
  rng=registerRng({ipcMain,getMainWindow:()=>main,isAutomationBusy:()=>devices.isAutomationBusy()});
  blink=registerBlink({ipcMain,getMainWindow:()=>main,getVideo:()=>devices.getState().video,isAutomationBusy:()=>devices.isAutomationBusy()});
  publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  const video=await publisher.call('start',{path:path.join(directory,'open-frame.png')});
  const state=devices.getState.bind(devices);devices.getState=()=>({...state(),video});
  const send=main.webContents.send.bind(main.webContents);main.webContents.send=(channel,...args)=>{if(channel==='devices:state')args[0]={...args[0],video};return send(channel,...args);};
  automation=registerAutomation({ipcMain,getMainWindow:()=>main,getWindows:()=>BrowserWindow.getAllWindows(),devices,rng,blink,userData:app.getPath('userData')});
  await loadWindow(main);
  const selectedBlink={...fixture.config.blink,name:'固定测种',eye:'data:image/png;base64,'+fixture.config.blink.eye};
  await js(`localStorage.setItem('auto-poke-rng:bdsp-blink-configs',JSON.stringify([${JSON.stringify(selectedBlink)}]));true`);
  await js(`(async()=>{const state=await window.desktop.automation.getState();await window.desktop.automation.save({kind:'tid',scope:'parameters',values:{...state.config.tid.parameters,...${JSON.stringify(fixture.config.parameters)}}});await window.desktop.automation.save({kind:'tid',scope:'scripts',values:${JSON.stringify(Object.fromEntries(Object.entries(fixture.config.scripts).map(([key,value])=>[key,value.path])))}});})()`);
  await loadWindow(main);await until(()=>js(`Boolean(document.querySelector('[aria-label^="切换游戏"]'))`),'application ready');
  await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);await until(()=>js(`Boolean(document.querySelector('[role=menuitemradio]'))`),'game picker');
  await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(x=>x.textContent.includes('珍钻复刻')).click()`);
  await click('自动流程');await click('切换到自动 TID');
  await js(`window.desktop.devices.controller.connect('mock')`);
  await until(()=>devices.getState().controller.status==='connected','mock controller');
  const finish=async status=>{
    await until(()=>automation.getState().state.status===status,status);
    await until(()=>js(`document.querySelector('#automation-panel-tid .automation-status-card').dataset.status===${JSON.stringify(status)}`),'rendered '+status);
    assert.equal(devices.isAutomationBusy(),false);
    const report=(await devices.controller.call('controller.status')).report;assert.equal(report.buttons,0);assert.equal(report.hat,8);
    const {owner}=await devices.controller.call('controller.acquire');await devices.controller.call('controller.release',{owner});
    return structuredClone(automation.getState().state);
  };
  await click('开始');const complete=await finish('completed');
  assert.equal(automationChild.spawnfile,replayExe);
  const expected=fixture.expected.events.filter(row=>row.event==='progress').at(-1).progress;
  const {wait_target_wall,...actual}=complete.progress;assert.deepEqual(actual,expected);
  assert.ok(workerEvents.some(row=>row.event==='capture'&&row.stage==='complete'&&row.target===64));
  assert.deepEqual(workerEvents.filter(row=>row.event==='request').map(({method,params})=>({method,params})),fixture.expected.events.filter(row=>row.event==='request').map(({method,params})=>({method,params})));
  await until(()=>js(`document.querySelectorAll('#automation-panel-tid .automation-tid-results tbody tr').length===9`),'ID results');
  fs.writeFileSync(path.join(output,'complete.png'),(await main.webContents.capturePage()).toPNG());
  const sessions=[{scope:'full Session with fixed camera and clock; real ECS/mock controller',state:complete}];

  // Exercise the largest production preview in the real renderer, then page
  // through it. The unit regression separately counts work during countdowns.
  useReplay=false;
  await js(`(()=>{const input=document.querySelector('[aria-label="TID 搜索范围"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'250000');input.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  await click('使用当前 Seed 生成');
  await until(()=>js(`Array.from(document.querySelectorAll('button')).some(x=>x.textContent==='全部 TID · 250001')`),'250001 preview rows');
  assert.equal(await js(`document.querySelectorAll('.automation-tid-results tbody tr').length`),50);
  await click('下一页');
  assert.equal(await js(`document.querySelector('.automation-tid-results tbody tr td').textContent`),'50');
  await js(`document.querySelector('.automation-tid-results').scrollIntoView({behavior:'instant',block:'start'})`);
  await js(`new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`);
  fs.writeFileSync(path.join(output,'large-preview.png'),(await main.webContents.capturePage()).toPNG());
  await js(`(()=>{const input=document.querySelector('[aria-label="TID 搜索范围"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(String(fixture.config.parameters.frame_threshold))});input.dispatchEvent(new Event('input',{bubbles:true}));})()`);

  useReplay=false;workerEvents.length=0;await click('开始');
  await until(()=>workerEvents.some(row=>row.event==='capture'&&row.stage==='capturing'),'shipping capture');
  assert.equal(automationChild.spawnfile,path.join(directory,'poke-runtime.exe'));
  const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
    `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${automationChild.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{encoding:'utf8',windowsHide:true,timeout:10000});
  assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
  for(const row of modules){assert.doesNotMatch(row.ModuleName,/python|onnxruntime/i);assert.doesNotMatch(row.FileName,/\.deps|auto-poke-rng\\runtime/i);}
  await click('停止');sessions.push({scope:'shipping host/PKFRAME1 capture cancellation',state:await finish('stopped'),modules});
  assert.equal(workerEvents.filter(row=>row.event==='request'&&row.method==='script').length,1);

  useReplay=true;workerEvents.length=0;fs.writeFileSync(path.join(directory,fixture.config.scripts.name.path),'B DOWN\nWAIT 10000\nX 50\n');
  await click('开始');await until(async()=>((await devices.controller.call('controller.status')).report.buttons&2)!==0,'held B in name script');
  const before=(await devices.controller.call('controller.debug')).history.length;await click('停止');sessions.push({scope:'cancel real native name script; held button and lease released',state:await finish('stopped')});
  for(const packet of (await devices.controller.call('controller.debug')).history.slice(before))assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128],'no X after cancellation');
  assert.ok(!workerEvents.some(row=>row.event==='done'&&row.status==='completed'));

  useReplay=false;workerEvents.length=0;await click('开始');await until(()=>workerEvents.some(row=>row.event==='capture'&&row.stage==='capturing'),'disconnect capture');
  await js(`window.desktop.devices.controller.disconnect()`);await until(()=>automation.getState().state.status==='failed','controller disconnect terminates TID');
  assert.equal(devices.isAutomationBusy(),false);assert.equal(workerEvents.filter(row=>row.event==='request'&&row.method==='script').length,1);
  sessions.push({scope:'mock controller disconnect during shipping capture',state:structuredClone(automation.getState().state)});
  fs.writeFileSync(path.join(directory,fixture.config.scripts.name.path),fixture.config.scripts.name.text);await js(`window.desktop.devices.controller.connect('mock')`);
  await until(()=>devices.getState().controller.status==='connected','reconnected controller');
  useReplay=true;workerEvents.length=0;await click('开始');await finish('completed');
  for(const launch of launches)assert.ok([path.join(directory,'poke-runtime.exe'),replayExe,path.join(root,'runtime/build/Release/script-frame-source.exe')].includes(launch.program),JSON.stringify(launch));
  fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({scope:'Native TID React/IPC/full session replay plus shipping shared frames, mock controller; not real Switch or final distributable',sessions,launches},null,2));
  console.log('PASS: React TID start/stop, complete native workflow, 9 exact IDs, script/held-key cancellation, disconnect/restart, isolated launches and DLLs');
}).catch(error=>{console.error(error);process.exitCode=1;}).finally(async()=>{
  clearTimeout(timer);await automation?.close();await Promise.allSettled([devices?.close(),rng?.close(),blink?.close(),publisher?.close()]);
  for(const child of children)if(child.pid&&child.exitCode===null&&child.signalCode===null){child.kill();await new Promise(resolve=>child.once('exit',resolve));}
  await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});app.exit(process.exitCode||0);
});
