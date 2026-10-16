const {app,BrowserWindow,ipcMain}=require('electron');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {registerDevices}=require('../electron/devices.cjs');
// Render detached production panels offscreen so capturePage has a compositor
// without showing test windows on the user's desktop.
const Module=require('node:module'),load=Module._load;
Module._load=function(id,...args){
  const exports=load.call(this,id,...args);
  return id==='electron'?{...exports,BrowserWindow:new Proxy(BrowserWindow,{construct(Target,[options]){
    return new Target({...options,webPreferences:{...options.webPreferences,offscreen:true,backgroundThrottling:false}});
  }})}:exports;
};
const {registerPanelWindows}=require('../electron/panel-windows.cjs');
Module._load=load;
const {registerScriptFiles}=require('../electron/script-files.cjs');
const root=path.resolve(__dirname,'..');
process.env.AUTO_POKE_PYTHON=path.join(root,'node_modules/.tmp/no-image-label-python.exe');
const output=path.join(root,'node_modules/.tmp/video-label-regressions');
fs.mkdirSync(output,{recursive:true});
const fixture=fs.mkdtempSync(path.join(output,'run-'));
app.setPath('userData',path.join(fixture,'profile'));app.disableHardwareAcceleration();
app.on('window-all-closed',()=>{});
app.on('browser-window-created',(_event,window)=>window.on('show',()=>window.hide()));
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const js=(window,code)=>window.webContents.executeJavaScript(code,true).catch(error=>{throw Error(code+'\n'+error.message);});
async function until(predicate,name){for(let i=0;i<150;i++){if(await predicate())return;await delay(30);}throw Error(name);}
const click=(window,label)=>js(window,`document.querySelector('[aria-label="${label}"]').click()`);
const button=(window,text)=>js(window,`Array.from(document.querySelectorAll('button')).find(b=>b.textContent===${JSON.stringify(text)}).click()`);
const png='iVBORw0KGgoAAAANSUhEUgAAAAMAAAADCAIAAADZSiLoAAAAG0lEQVQIHWNkYmRgBgNGbi5OZjBgFBEWYgYDAAdxAJTQaRgKAAAAAElFTkSuQmCC';
let devices,manager;
const timeout=setTimeout(()=>{console.error('Video label Electron regression timed out');app.exit(1);},45000);
app.whenReady().then(async()=>{
  const main=new BrowserWindow({show:false,width:1440,height:920,webPreferences:{preload:path.join(root,'electron/preload.cjs'),contextIsolation:true,sandbox:true,backgroundThrottling:false}});
  const scripts=path.join(fixture,'scripts');
  for(const folder of ['BDSP','FRLG']){
    fs.mkdirSync(path.join(scripts,folder,'ImgLabel'),{recursive:true});
    fs.writeFileSync(path.join(scripts,folder,folder+'.rng'),'# fixture');
    fs.writeFileSync(path.join(scripts,folder,'ImgLabel',folder+'.IL'),JSON.stringify({searchMethod:5,threshold:95,ImgBase64:png,RangeX:0,RangeY:0,RangeWidth:20,RangeHeight:20,TargetX:1,TargetY:1,TargetWidth:3,TargetHeight:3}));
  }
  const loadWindow=(window,query={})=>window.loadFile(path.join(root,'dist/index.html'),{query});
  ipcMain.handle('app:metadata',()=>({platform:'win32',version:'test'}));
  manager=registerPanelWindows({getMainWindow:()=>main,loadWindow});
  registerScriptFiles({getMainWindow:()=>main,getLabelWindows:()=>[manager.getVideoWindow()],rootDirectory:scripts});
  devices=registerDevices({ipcMain,getWindows:()=>BrowserWindow.getAllWindows(),rootDirectory:scripts,testMode:true});
  await loadWindow(main);
  await until(()=>js(main,`Boolean(document.querySelector('[aria-label="文件夹：BDSP"]'))`),'script library ready');
  await js(main,`(()=>{const folder=document.querySelector('[aria-label="文件夹：BDSP"]');if(folder.getAttribute('aria-expanded')!=='true')folder.click();})()`);
  await until(()=>js(main,`Boolean(document.querySelector('[aria-label="选择脚本：BDSP"]'))`),'BDSP script visible');
  await click(main,'选择脚本：BDSP');
  await until(()=>js(main,`localStorage.getItem('auto-poke-rng:label-folder')==='BDSP'`),'main directory');
  await js(main,`window.desktop.devices.video.connect({deviceId:'synthetic',backend:'msmf',width:320,height:240,fps:30})`);
  await until(()=>devices.getState().video.status==='connected','synthetic video');
  await js(main,`window.desktop.devices.video.snapshot()`);
  await js(main,`window.desktop.panels.setVideoLabelsOpen(true)`);
  await js(main,`window.desktop.panels.open('video')`);
  let video=manager.getVideoWindow();
  const hasLabel=name=>js(video,`Array.from(document.querySelectorAll('.label-library-item')).some(x=>x.textContent===${JSON.stringify(name)})`);
  await until(()=>hasLabel('BDSP'),'detached BDSP labels');
  await button(video,'BDSP');
  await until(()=>js(video,`document.querySelector('[aria-label="标签名称"]').value==='BDSP'`),'BDSP loaded');
  const reference=await js(video,`document.querySelector('.snapshot-video').src`);
  await button(video,'搜索测试');
  await until(()=>js(video,`Boolean(document.querySelector('[alt="实时匹配画面"]'))`),'native preview search');
  await until(()=>js(video,`(()=>{const image=document.querySelector('[alt="实时匹配画面"]');return image?.complete && image.naturalWidth>0;})()`),'native preview image decoded');
  fs.writeFileSync(path.join(output,'native-preview.png'),(await video.webContents.capturePage()).toPNG());
  assert.equal(await js(video,`document.querySelector('.snapshot-video').src`),reference);
  await js(video,`(()=>{const input=document.querySelector('[aria-label="最低匹配度"]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'90');input.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  await button(video,'保存标签');
  const savedPath=path.join(scripts,'BDSP/ImgLabel/BDSP.IL');
  await until(()=>JSON.parse(fs.readFileSync(savedPath,'utf8')).threshold===90,'saved to BDSP');
  assert.equal(JSON.parse(fs.readFileSync(savedPath,'utf8')).ImgBase64,png);
  assert.equal(fs.existsSync(path.join(scripts,'ImgLabel')),false);
  await js(main,`(()=>{const folder=document.querySelector('[aria-label="文件夹：FRLG"]');if(folder.getAttribute('aria-expanded')!=='true')folder.click();})()`);
  await until(()=>js(main,`Boolean(document.querySelector('[aria-label="选择脚本：FRLG"]'))`),'FRLG script visible');
  await click(main,'选择脚本：FRLG');
  await until(()=>hasLabel('FRLG'),'live directory synchronization');
  assert.equal(await js(video,`document.querySelector('[aria-label="标签名称"]').value`),'');
  await button(video,'FRLG');
  await until(()=>js(video,`document.querySelector('[aria-label="标签名称"]').value==='FRLG'`),'FRLG loaded');
  await button(video,'保存标签');
  await until(()=>js(video,`document.querySelector('[role="status"]').textContent.includes('已保存标签')`),'saved to FRLG');
  await click(video,'收回主窗口');
  await until(()=>video.isDestroyed(),'video docked');
  await js(main,`window.desktop.panels.open('video')`);video=manager.getVideoWindow();
  await until(()=>hasLabel('FRLG'),'reopened directory');
  console.log('PASS: detached label directory read/save/switch/reopen, native preview, and static reference preservation');
}).then(async()=>{clearTimeout(timeout);manager?.closeAll();await devices?.close();app.exit(0);})
  .catch(async error=>{console.error(error);clearTimeout(timeout);manager?.closeAll();await devices?.close();app.exit(1);});
