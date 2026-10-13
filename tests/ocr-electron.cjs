// Actual React button -> preload -> production IPC -> native OCR. Capture input
// is a fixed synthetic recording fixture; this is not a hardware accuracy test.
const {app,BrowserWindow,ipcMain}=require('electron');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {registerDevices}=require('../electron/devices.cjs');
const {registerAutomation}=require('../electron/automation.cjs');
const {registerRng}=require('../electron/rng-client.cjs');
const {registerBlink}=require('../electron/blink-client.cjs');
const {registerScriptFiles}=require('../electron/script-files.cjs');
const {registerPanelWindows}=require('../electron/panel-windows.cjs');
const reference=require('./fixtures/ocr/reference.json');
const root=path.resolve(__dirname,'..'),output=path.join(root,'node_modules/.tmp/ocr-review');
fs.mkdirSync(output,{recursive:true});app.setPath('userData',fs.mkdtempSync(path.join(output,'profile-')));
process.env.AUTO_POKE_PYTHON='Z:/python-is-not-installed.exe';
app.commandLine.appendSwitch('disable-gpu');
let devices,automation,rng,blink;
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const timer=setTimeout(()=>{console.error('Native OCR Electron timeout');app.exit(1);},50000);
app.whenReady().then(async()=>{
  const main=new BrowserWindow({width:1500,height:940,show:false,webPreferences:{preload:path.join(root,'electron/preload.cjs'),contextIsolation:true,sandbox:true,offscreen:true,backgroundThrottling:false}});
  const js=code=>main.webContents.executeJavaScript(code,true);
  const until=async(code,name)=>{for(let i=0;i<160;++i){if(await js(code))return;await delay(40);}fs.writeFileSync(path.join(output,'failure.png'),(await main.webContents.capturePage()).toPNG());throw Error(name+': '+await js(`document.querySelector('.ocr-workspace')?.innerText||document.body.innerText`));};
  const click=text=>js(`Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}&&x.getClientRects().length).click()`);
  const scripts=fs.mkdtempSync(path.join(output,'scripts-'));
  ipcMain.handle('app:metadata',()=>({name:'Auto Poke RNG',version:'test',platform:'win32'}));
  // Unrelated FRLG/notification pages remain idle in this OCR integration test.
  ipcMain.handle('frlg-automation:state',()=>null);ipcMain.handle('qq:state',()=>null);
  const loadWindow=(window,query={})=>window.loadFile(path.join(root,'dist/index.html'),{query});
  registerPanelWindows({getMainWindow:()=>main,loadWindow});registerScriptFiles({getMainWindow:()=>main,rootDirectory:scripts});
  devices=registerDevices({ipcMain,getWindows:()=>BrowserWindow.getAllWindows(),rootDirectory:scripts,testMode:true});
  rng=registerRng({ipcMain,getMainWindow:()=>main,isAutomationBusy:()=>false});
  blink=registerBlink({ipcMain,getMainWindow:()=>main,getVideo:()=>devices.getState().video,isAutomationBusy:()=>false});
  let currentImage='business-notes',captures=0;
  automation=registerAutomation({ipcMain,getMainWindow:()=>main,getWindows:()=>BrowserWindow.getAllWindows(),devices,rng,blink,userData:app.getPath('userData'),
    captureImage:async()=>{++captures;return fs.readFileSync(path.join(root,'tests/fixtures/ocr',reference.assets[currentImage].file)).toString('base64');}});
  await loadWindow(main);
  await until(`Boolean(document.querySelector('[aria-label^="切换游戏"]'))`,'app initialized');
  const notes=reference.cases.find(x=>x.id==='business-notes/all/0'),stats=reference.cases.find(x=>x.id==='business-stats/all/0');
  const regions={...notes.params.regions,...stats.params.regions};
  await js(`(async()=>{const state=await window.desktop.automation.getState();const regions=${JSON.stringify(regions)};await window.desktop.automation.saveOcr(state.config.ocr.map(row=>regions[row.id]?{...row,rect:Object.fromEntries(['x','y','width','height'].map((k,i)=>[k,regions[row.id][i]]))}:row));})()`);
  await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);
  await until(`Boolean(document.querySelector('[role=menuitemradio]'))`,'game picker');
  await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(x=>x.textContent.includes('珍钻复刻')).click()`);
  await click('闪光反查区域');await until(`document.querySelectorAll('.ocr-table tbody tr').length===10`,'OCR page');
  await until(`document.querySelector('.ocr-table tbody tr code')?.textContent==='20, 15, 280, 45'`,'saved ROI loaded');
  await click('测试当前项');await until(`document.querySelector('.ocr-table tbody tr .ocr-last-result').textContent==='固执'`,'native nature recognition');
  assert.equal(await js(`document.querySelector('.ocr-preview-text').textContent`),'固执');
  assert.match(devices.ocr.child.spawnfile,/poke-runtime\.exe$/i);
  await click('个性');await click('测试当前项');await until(`document.querySelectorAll('.ocr-last-result')[1].textContent==='经常睡午觉'`,'native traditional characteristic');
  currentImage='business-stats';await click('HP');await click('测试当前项');await until(`document.querySelectorAll('.ocr-last-result')[2].textContent==='109'`,'native HP maximum');
  assert.equal(captures,3);
  const plain=reference.cases.find(x=>x.id==='layout-ja-light24/reader');const encoded=fs.readFileSync(path.join(root,'tests/fixtures/ocr',reference.assets[plain.image].file)).toString('base64');
  assert.deepEqual(await js(`window.desktop.devices.video.ocr(${JSON.stringify(encoded)},'ja')`),plain.result);
  fs.writeFileSync(path.join(output,'native-ocr.png'),(await main.webContents.capturePage()).toPNG());
  console.log('PASS: React OCR page, saved regions, actual IPC, native inference, traditional text, HP, image editor OCR, Python unavailable');
}).catch(error=>{console.error(error);process.exitCode=1;}).finally(async()=>{
  clearTimeout(timer);await automation?.close();await Promise.allSettled([devices?.close(),rng?.close(),blink?.close()]);app.exit(process.exitCode||0);
});
