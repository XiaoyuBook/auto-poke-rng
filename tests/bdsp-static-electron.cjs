// Actual React/IPC/worker/RNG/ORT/ECS/controller. Success has fixed camera and
// clock boundaries in the production Session; cancellation also uses shipping
// PKFRAME1. No worker events, candidates or OCR answers are substituted.
const {app,BrowserWindow,ipcMain}=require('electron');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const root=path.resolve(__dirname,'..'),output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-static-electron');
fs.mkdirSync(output,{recursive:true});app.setPath('userData',fs.mkdtempSync(path.join(output,'profile-')));
const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 定点页面隔离-'));
for(const name of ['poke-runtime.exe','opencv_world4120.dll','onnxruntime.dll','onnxruntime_providers_shared.dll','ocr-models','licenses'])fs.cpSync(path.join(root,'runtime/bin/Release',name),path.join(directory,name),{recursive:true});
const replayExe=path.join(directory,'bdsp-static-session-replay.exe');fs.copyFileSync(path.join(root,'runtime/build/Release/bdsp-static-session-replay.exe'),replayExe);
const fixture=loadFixture('bdsp-static-host-reference.zip').reference.cases[0],images={};
for(const script of Object.values(fixture.config.scripts)){const file=path.join(directory,script.path);fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,script.text);}
for(const name of ['open-frame','closed-frame','screen']){images[name]=path.join(directory,name+'.png');fs.copyFileSync(path.join(root,'tests/fixtures/blink',name+'.png'),images[name]);}
const ocrFixture=loadFixture('bdsp-calibration-images.zip');
for(const row of ocrFixture.reference.cases){images[row.id]=path.join(directory,row.id+'.png');fs.writeFileSync(images[row.id],ocrFixture.blob(row.image));}
const frameFile=path.join(directory,'定点帧.json');fs.writeFileSync(frameFile,JSON.stringify({images,frames:loadFixture('bdsp-capture-reference.zip').reference.cases.find(row=>row.id==='player/normal').input.frames,service_images:['appear','send-out']}));
Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:path.join(directory,'poke-runtime.exe'),AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});delete process.env.AUTO_POKE_OCR_MODELS;
const launches=[],children=[],events=[],originalSpawn=cp.spawn;let useReplay=true,automationChild;
cp.spawn=(program,args,options)=>{
  if(args[0]==='--role'&&args[1]==='automation'&&args.includes('--run')&&useReplay){program=replayExe;args=[...args,'--fixture',frameFile];}
  const child=originalSpawn(program,args,{...options,cwd:directory});children.push(child);launches.push({program,args});
  if(args[1]==='automation'){automationChild=child;let buffer='';child.stdout.setEncoding('utf8');child.stdout.on('data',chunk=>{buffer+=chunk;let end;while((end=buffer.indexOf('\n'))>=0){events.push(JSON.parse(buffer.slice(0,end)));buffer=buffer.slice(end+1);}});}
  return child;
};
const {registerDevices}=require('../electron/devices.cjs');
const {registerAutomation}=require('../electron/automation.cjs');
const {registerRng}=require('../electron/rng-client.cjs');
const {registerBlink}=require('../electron/blink-client.cjs');
const {registerScriptFiles}=require('../electron/script-files.cjs');
const {registerPanelWindows}=require('../electron/panel-windows.cjs');
const {NativeJsonl}=require('./native-jsonl.cjs');
cp.spawn=originalSpawn;app.commandLine.appendSwitch('disable-gpu');
let devices,automation,rng,blink,publisher;
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const timer=setTimeout(()=>{console.error('Static Electron timeout');app.exit(1);},90000);
app.whenReady().then(async()=>{
  const main=new BrowserWindow({width:1500,height:940,show:false,webPreferences:{preload:path.join(root,'electron/preload.cjs'),contextIsolation:true,sandbox:true,offscreen:true,backgroundThrottling:false}});
  const js=async code=>{
    const value=await main.webContents.executeJavaScript(`(async()=>{try{return {ok:true,value:await eval(${JSON.stringify(code)})};}catch(error){return {ok:false,message:error.stack||String(error)};}})()`,true);
    if(!value.ok)throw Error(value.message+'\nRenderer expression: '+code);return value.value;
  };
  const until=async(action,name)=>{for(let i=0;i<600;++i){if(await action())return;await delay(25);}throw Error(name+': '+JSON.stringify(automation?.getState().state)+' / '+await js('document.body.innerText'));};
  const click=async text=>{await until(()=>js(`Boolean(Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}&&x.getClientRects().length&&!x.matches(':disabled')))`),'enabled '+text);await js(`Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}&&x.getClientRects().length&&!x.matches(':disabled')).click()`);};
  const loadWindow=(window,query={})=>window.loadFile(path.join(root,'dist/index.html'),{query});
  ipcMain.handle('app:metadata',()=>({name:'Auto Poke RNG',version:'test',platform:'win32'}));ipcMain.handle('frlg-automation:state',()=>null);ipcMain.handle('qq:state',()=>null);
  registerPanelWindows({getMainWindow:()=>main,loadWindow});registerScriptFiles({getMainWindow:()=>main,rootDirectory:directory});
  devices=registerDevices({ipcMain,getWindows:()=>BrowserWindow.getAllWindows(),rootDirectory:directory,testMode:true});
  rng=registerRng({ipcMain,getMainWindow:()=>main,isAutomationBusy:()=>devices.isAutomationBusy()});
  const searches=[],generate=rng.generate;rng.generate=async(...args)=>{const result=await generate(...args);searches.push({input:args[0],rows:result});return result;};
  const reads=[],read=devices.ocr.read.bind(devices.ocr);devices.ocr.read=async(...args)=>{const result=await read(...args);reads.push({options:args[2],result});return result;};
  blink=registerBlink({ipcMain,getMainWindow:()=>main,getVideo:()=>devices.getState().video,isAutomationBusy:()=>devices.isAutomationBusy()});
  publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  const video=await publisher.call('start',{path:images['open-frame']});const state=devices.getState.bind(devices);devices.getState=()=>({...state(),video});
  const send=main.webContents.send.bind(main.webContents);main.webContents.send=(channel,...args)=>{if(channel==='devices:state')args[0]={...args[0],video};return send(channel,...args);};
  automation=registerAutomation({ipcMain,getMainWindow:()=>main,getWindows:()=>BrowserWindow.getAllWindows(),devices,rng,blink,userData:app.getPath('userData')});
  await loadWindow(main);
  const selectedBlink={...fixture.config.blink,name:'固定测种',eye:'data:image/png;base64,'+fixture.config.blink.eye};
  await js(`localStorage.setItem('auto-poke-rng:bdsp-blink-configs',JSON.stringify([${JSON.stringify(selectedBlink)}]));true`);
  await js(`(async()=>{const state=await window.desktop.automation.getState(),config=state.config.static;Object.assign(config.parameters,{target:'Shaymin',max_advances:10,fixed_delay:0,blink_name:'固定测种',record_shiny:false,shiny_threshold_seconds:1,starter_automation:false});config.parameters.filters[0].shiny=255;config.delayConfig.baseline_delay=0;config.scripts=${JSON.stringify(Object.fromEntries(Object.entries(fixture.config.scripts).map(([key,value])=>[key,value.path])))};await window.desktop.automation.save({kind:'static',scope:'config',values:config,expectedId:state.staticGroups.activeId});await window.desktop.automation.saveOcr(state.config.ocr.map(row=>({...row,rect:{x:0,y:0,width:500,height:200}})));})()`);
  await loadWindow(main);await until(()=>js(`Boolean(document.querySelector('[aria-label^="切换游戏"]'))`),'application ready');await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);
  await until(()=>js(`Boolean(document.querySelector('[role=menuitemradio]'))`),'game picker');await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(x=>x.textContent.includes('珍钻复刻')).click()`);await click('自动流程');
  await js(`window.desktop.devices.controller.connect('mock')`);await until(()=>devices.getState().controller.status==='connected','mock controller');
  const finish=async status=>{
    await until(()=>automation.getState().state.status===status,status);await until(()=>js(`document.querySelector('#automation-panel-static .automation-flow-card')?.dataset.status===${JSON.stringify(status)}`),'rendered '+status);
    assert.equal(devices.isAutomationBusy(),false);const report=(await devices.controller.call('controller.status')).report;assert.equal(report.buttons,0);assert.equal(report.hat,8);
    const {owner}=await devices.controller.call('controller.acquire');await devices.controller.call('controller.release',{owner});return structuredClone(automation.getState().state);
  };
  await click('开始');const complete=await finish('completed');assert.equal(automationChild.spawnfile,replayExe);assert.equal(complete.progress.result_kind,'non_shiny');
  assert.equal(searches.length,1);assert.equal(searches[0].rows.length,11);assert.equal(reads.length,2);
  for(let index=0;index<2;++index)assert.deepEqual(reads[index].result,ocrFixture.reference.cases.find(row=>row.id===(index?'send-out':'appear')).expected);
  assert.ok(events.some(row=>row.event==='capture'&&row.stage==='complete'));assert.ok(events.some(row=>row.event==='shiny'&&row.status==='not_shiny'));
  const candidates=events.find(row=>row.event==='history'&&row.name==='candidates_found').args[0];
  assert.deepEqual(candidates,searches[0].rows.map(row=>({...row,pid:parseInt(row.pid,16),ec:parseInt(row.ec,16)})));
  fs.writeFileSync(path.join(output,'complete.png'),(await main.webContents.capturePage()).toPNG());
  const sessions=[{scope:'complete native Session, PokeFinder, ORT, ECS and mock controller with fixed camera/clock',state:complete,searches,reads}];
  const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',`[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${devices.ocr.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{encoding:'utf8',windowsHide:true,timeout:10000});
  assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);assert.ok(modules.some(row=>row.ModuleName.toLowerCase()==='onnxruntime.dll'));
  for(const row of modules){assert.doesNotMatch(row.ModuleName,/python/i);assert.doesNotMatch(row.FileName,/\.deps|auto-poke-rng\\runtime/i);}
  useReplay=false;events.length=0;await click('开始');await until(()=>events.some(row=>row.event==='capture'&&row.stage==='capturing'),'shipping capture');await click('停止');sessions.push({scope:'shipping host and PKFRAME1 capture cancellation',state:await finish('stopped')});
  useReplay=true;events.length=0;fs.writeFileSync(path.join(directory,fixture.config.scripts.hit.path),'B DOWN\nWAIT 10000\nX 50\n');await click('开始');
  await until(async()=>((await devices.controller.call('controller.status')).report.buttons&2)!==0,'held B in hit script');const before=(await devices.controller.call('controller.debug')).history.length;
  await click('停止');sessions.push({scope:'hit-script cancellation releases held key and lease',state:await finish('stopped')});
  for(const packet of (await devices.controller.call('controller.debug')).history.slice(before))assert.deepEqual(packet.bytes,[0,0,1,8,4,2,1,128],'no X after cancellation');
  useReplay=false;events.length=0;await click('开始');await until(()=>events.some(row=>row.event==='capture'&&row.stage==='capturing'),'capture before disconnect');
  await js(`window.desktop.devices.controller.disconnect()`);await until(()=>automation.getState().state.status==='failed','disconnected task failed');assert.equal(devices.isAutomationBusy(),false);
  fs.writeFileSync(path.join(directory,fixture.config.scripts.hit.path),fixture.config.scripts.hit.text);await js(`window.desktop.devices.controller.connect('mock')`);await until(()=>devices.getState().controller.status==='connected','reconnected controller');useReplay=true;events.length=0;await click('开始');await finish('completed');
  for(const launch of launches)assert.ok([path.join(directory,'poke-runtime.exe'),replayExe,path.join(root,'runtime/build/Release/script-frame-source.exe')].includes(launch.program),JSON.stringify(launch));
  fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({scope:'React/native full services with fixed camera/clock; shipping PKFRAME1/cancel; mock controller; no real Switch/final package claim',sessions,launches,modules},null,2));
  console.log('PASS: actual static page, full native Session/PokeFinder/ORT/ECS, capture cancellation, held-key release, disconnect/recovery and isolated dependencies');
}).catch(error=>{console.error(error);process.exitCode=1;}).finally(async()=>{
  clearTimeout(timer);await automation?.close();await Promise.allSettled([devices?.close(),rng?.close(),blink?.close(),publisher?.close()]);
  for(const child of children)if(child.pid&&child.exitCode===null&&child.signalCode===null){child.kill();await new Promise(resolve=>child.once('exit',resolve));}
  await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});app.exit(process.exitCode||0);
});
