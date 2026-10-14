// Real React calibration action -> production IPC -> native automation ->
// shared frames -> production native OCR. Only the camera uses synthetic PNGs.
const {app,BrowserWindow,ipcMain}=require('electron');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-calibration-images.zip');
const root=path.resolve(__dirname,'..'),output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-calibrate-electron');
fs.mkdirSync(output,{recursive:true});app.setPath('userData',fs.mkdtempSync(path.join(output,'profile-')));
const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 校准页面隔离-'));
for(const name of ['poke-runtime.exe','opencv_world4120.dll','onnxruntime.dll','onnxruntime_providers_shared.dll','ocr-models','licenses'])
  fs.cpSync(path.join(root,'runtime/bin/Release',name),path.join(directory,name),{recursive:true});
for(const row of fixture.reference.cases)fs.writeFileSync(path.join(directory,row.id+'.png'),fixture.blob(row.image));
Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:path.join(directory,'poke-runtime.exe'),AUTO_POKE_PYTHON:'Z:/missing-python.exe',PYTHONPATH:'',VIRTUAL_ENV:''});
delete process.env.AUTO_POKE_OCR_MODELS;
const launches=[],children=[],originalSpawn=cp.spawn;let calibrationChild;
cp.spawn=(program,args,options)=>{
  const child=originalSpawn(program,args,{...options,cwd:directory});launches.push({program,args});children.push(child);
  if(args[1]==='automation')calibrationChild=child;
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
let devices,automation,rng,blink,publisher;
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const timer=setTimeout(()=>{console.error('BDSP calibration Electron timeout');app.exit(1);},55000);
app.whenReady().then(async()=>{
  const main=new BrowserWindow({width:1500,height:940,show:false,webPreferences:{preload:path.join(root,'electron/preload.cjs'),contextIsolation:true,sandbox:true,offscreen:true,backgroundThrottling:false}});
  const js=code=>main.webContents.executeJavaScript(code,true);
  const until=async(code,name)=>{for(let i=0;i<200;++i){if(await js(code))return;await delay(40);}throw Error(name+': '+await js('document.body.innerText'));};
  const click=text=>js(`Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}&&x.getClientRects().length).click()`);
  ipcMain.handle('app:metadata',()=>({name:'Auto Poke RNG',version:'test',platform:'win32'}));
  ipcMain.handle('frlg-automation:state',()=>null);ipcMain.handle('qq:state',()=>null);
  const loadWindow=(window,query={})=>window.loadFile(path.join(root,'dist/index.html'),{query});
  registerPanelWindows({getMainWindow:()=>main,loadWindow});registerScriptFiles({getMainWindow:()=>main,rootDirectory:directory});
  devices=registerDevices({ipcMain,getWindows:()=>BrowserWindow.getAllWindows(),rootDirectory:directory,testMode:true});
  rng=registerRng({ipcMain,getMainWindow:()=>main,isAutomationBusy:()=>false});
  blink=registerBlink({ipcMain,getMainWindow:()=>main,getVideo:()=>devices.getState().video,isAutomationBusy:()=>false});
  publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  let video,pipeline=[],reads=[];const state=devices.getState.bind(devices),read=devices.ocr.read.bind(devices.ocr);
  devices.getState=()=>({...state(),video:video||state().video});
  devices.ocr.read=async(...args)=>{
    const row=fixture.reference.cases.find(row=>row.id===pipeline[reads.length]);assert.ok(row,'unexpected additional OCR request');
    assert.equal(args[2].field,row.params.field);
    const value=await read(...args);assert.deepEqual(value,row.expected);reads.push({id:row.id,field:args[2].field,result:value});
    if(reads.length<pipeline.length)await publisher.call('image',{path:path.join(directory,pipeline[reads.length]+'.png')});
    return value;
  };
  automation=registerAutomation({ipcMain,getMainWindow:()=>main,getWindows:()=>BrowserWindow.getAllWindows(),devices,rng,blink,userData:app.getPath('userData')});
  await loadWindow(main);await until(`Boolean(document.querySelector('[aria-label^="切换游戏"]'))`,'application ready');
  await js(`(async()=>{const state=await window.desktop.automation.getState();await window.desktop.automation.saveOcr(state.config.ocr.map(row=>({...row,rect:{x:0,y:0,width:500,height:200}})));})()`);
  await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);
  await until(`Boolean(document.querySelector('[role=menuitemradio]'))`,'game picker');
  await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(x=>x.textContent.includes('珍钻复刻')).click()`);
  await click('自动流程');await until(`Boolean(document.querySelector('[aria-label="自动定点工作区"]'))`,'automation workspace');
  const sessions=[];
  for(const target of ['Turtwig','Chimchar','Piplup','Giratina']){
    await click('目标设置');
    await js(`(()=>{const select=document.querySelector('[aria-label="自动定点宝可梦"]');select.value=${JSON.stringify(target)};select.dispatchEvent(new Event('change',{bubbles:true}));})()`);
    await click('完成设置');
    pipeline=target==='Giratina'?['appear','send-out']:['send-out','battle'];reads=[];
    video=await publisher.call('start',{path:path.join(directory,pipeline[0]+'.png')});
    await click('校准闪光判定');
    await until(`Boolean(Array.from(document.querySelectorAll('button')).find(x=>x.textContent==='采用建议阈值'&&!x.matches(':disabled')))`,'native calibrated result');
    assert.equal(automation.getState().state.status,'completed');assert.equal(reads.length,2);
    assert.equal(calibrationChild.spawnfile,path.join(directory,'poke-runtime.exe'));
    assert.equal(devices.ocr.child.spawnfile,path.join(directory,'poke-runtime.exe'));
    const summary=await js(`document.querySelector('#automation-section-shiny .automation-toolbar span').textContent`);
    const interval=Number(summary.match(/实测 ([\d.]+)/)[1]),suggested=Number(summary.match(/建议 ([\d.]+)/)[1]);
    assert.ok(Number.isFinite(interval)&&interval>=0);assert.ok(Number.isFinite(suggested)&&suggested>=0);
    sessions.push({target,reads,summary});await click('采用建议阈值');
    await until(`Number(document.querySelector('[aria-label="判闪阈值"]').value)===${suggested}`,'accepted threshold rendered');
    assert.equal(Number(await js(`document.querySelector('[aria-label="判闪阈值"]').value`)),suggested);
  }
  const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
    `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${devices.ocr.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],{encoding:'utf8',windowsHide:true,timeout:10000});
  assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
  assert.ok(modules.some(row=>row.ModuleName.toLowerCase()==='onnxruntime.dll'));
  for(const row of modules){assert.doesNotMatch(row.ModuleName,/python/i);assert.doesNotMatch(row.FileName,/\.deps|auto-poke-rng\\runtime/i);}
  for(const launch of launches)assert.ok([path.join(directory,'poke-runtime.exe'),path.join(root,'runtime/build/Release/script-frame-source.exe')].includes(launch.program),JSON.stringify(launch));
  fs.writeFileSync(path.join(output,'calibration.png'),(await main.webContents.capturePage()).toPNG());
  fs.writeFileSync(path.join(output,'report.json'),JSON.stringify({scope:'Real React calibration/native automation/shared frames/ORT; fixed synthetic images; not hardware or full automatic workflows',sessions,launches,modules},null,2));
  console.log('PASS: 4 React calibrations, 8 old-reader exact OCR results, native automation/ORT/shared frames in an isolated directory without Python');
}).catch(error=>{console.error(error);process.exitCode=1;}).finally(async()=>{
  clearTimeout(timer);await automation?.close();await Promise.allSettled([devices?.close(),rng?.close(),blink?.close(),publisher?.close()]);
  for(const child of children)if(child.pid&&child.exitCode===null&&child.signalCode===null){child.kill();await new Promise(resolve=>child.once('exit',resolve));}
  await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});app.exit(process.exitCode||0);
});
