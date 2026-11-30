const {app,BrowserWindow,ipcMain,safeStorage,nativeImage}=require('electron');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {registerDevices}=require('../electron/devices.cjs');
const {registerBlink}=require('../electron/blink-client.cjs');
const {registerRng}=require('../electron/rng-client.cjs');
const {registerAutomation}=require('../electron/automation.cjs');
const {registerScriptFiles}=require('../electron/script-files.cjs');
const {registerPanelWindows}=require('../electron/panel-windows.cjs');
const {registerQQNotifications}=require('../electron/qq-notifications.cjs');
// Verifies the task-oriented 自动定点 workspace in a real Electron window: optional
// features live in the step they affect, show missing vs active state, keep their
// settings when switched off, and stay usable at the supported window sizes.
const root=path.resolve(__dirname,'..'),output=path.join(root,'node_modules/.tmp/automation-groups-review');
fs.mkdirSync(output,{recursive:true});const userData=fs.mkdtempSync(path.join(output,'profile-'));
app.setPath('userData',userData);app.commandLine.appendSwitch('disable-gpu');
const scriptRoot=fs.mkdtempSync(path.join(output,'scripts-'));
for(const [folder,file,text] of [['测种','测种.txt','WAIT 10\n'],['过帧','过帧.txt','_目标帧数 = 300\nWAIT 10\n'],['撞帧','撞帧.txt','WAIT 10\n'],['逃跑','逃跑.txt','WAIT 10\n'],['反查','反查.txt','WAIT 10\n'],['过场','过场.txt','WAIT 10\n']]){
  fs.mkdirSync(path.join(scriptRoot,'珍钻复刻',folder),{recursive:true});fs.writeFileSync(path.join(scriptRoot,'珍钻复刻',folder,file),text);
}
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let devices,blink,rng,automation,notifications;
const timer=setTimeout(()=>{console.error('Automation groups test timed out');app.exit(1);},55000);
app.whenReady().then(async()=>{
  const main=new BrowserWindow({width:1500,height:940,show:false,webPreferences:{preload:path.join(root,'electron/preload.cjs'),contextIsolation:true,sandbox:true,backgroundThrottling:false,offscreen:true}});
  const js=code=>main.webContents.executeJavaScript(code,true);
  const until=async(code,label)=>{for(let i=0;i<180;i++){if(await js(code))return;await delay(30);}throw Error(label);};
  const clickAria=name=>js(`document.querySelector('[aria-label=${JSON.stringify(name)}]').click()`);
  const clickText=label=>js(`Array.from(document.querySelectorAll('button, summary')).find(element=>element.textContent.trim()===${JSON.stringify(label)}&&element.getClientRects().length)?.click()`);
  const setInput=(selector,value)=>js(`(()=>{const input=document.querySelector(${JSON.stringify(selector)});Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(value)});input.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  const setSelect=(selector,value)=>js(`(()=>{const select=document.querySelector(${JSON.stringify(selector)});select.value=${JSON.stringify(value)};select.dispatchEvent(new Event('change',{bubbles:true}));})()`);
  const shot=async name=>{await delay(120);fs.writeFileSync(path.join(output,name),(await main.webContents.capturePage()).toPNG());};
  const noOverflow=label=>js(`document.documentElement.scrollWidth<=document.documentElement.clientWidth+1`).then(value=>assert.equal(value,true,label));
  const chip=key=>js(`document.querySelector('#static-feature-${key} .state-chip')?.textContent`);
  ipcMain.handle('app:metadata',()=>({name:'Auto Poke RNG',version:'test',platform:'win32'}));
  registerPanelWindows({getMainWindow:()=>main,loadWindow:window=>window.loadFile(path.join(root,'dist/index.html'))});
  registerScriptFiles({getMainWindow:()=>main,rootDirectory:scriptRoot});
  devices=registerDevices({ipcMain,getWindows:()=>BrowserWindow.getAllWindows(),rootDirectory:scriptRoot,testMode:true});
  rng=registerRng({ipcMain,getMainWindow:()=>main,isAutomationBusy:()=>devices.isAutomationBusy()});
  blink=registerBlink({ipcMain,getMainWindow:()=>main,getVideo:()=>devices.getState().video,isAutomationBusy:()=>devices.isAutomationBusy()});
  notifications=registerQQNotifications({ipcMain,getMainWindow:()=>main,safeStorage,nativeImage,userData});
  automation=registerAutomation({ipcMain,getMainWindow:()=>main,getWindows:()=>BrowserWindow.getAllWindows(),devices,rng,blink,userData});
  await main.loadFile(path.join(root,'dist/index.html'));
  assert.equal(main.isVisible(),false,'visual validation must stay offscreen');
  await until(`Boolean(document.querySelector('[aria-label^="切换游戏"]'))`,'app ready');
  await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);
  await until(`Boolean(document.querySelector('[role=menuitemradio]'))`,'game picker');
  await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(item=>item.textContent.includes('珍钻复刻')).click()`);
  await clickText('自动流程');
  await until(`Boolean(document.querySelector('[aria-label="自动定点工作区"] .static-plan'))`,'workspace');
  assert.equal(await js(`document.querySelectorAll('.automation-group-sidebar, .automation-add-dialog').length`),0,'no separate add-feature sidebar');
  // Regression: view tabs inherited the generic chip button style and floated above the divider.
  assert.equal(await js(`(()=>{const list=document.querySelector('.view-tabs').getBoundingClientRect();return Array.from(document.querySelectorAll('.view-tabs [role=tab]')).every(tab=>{const s=getComputedStyle(tab),r=tab.getBoundingClientRect();return s.backgroundColor==='rgba(0, 0, 0, 0)'&&Math.abs(r.bottom-list.bottom)<=1.5;});})()`),true,'view tabs sit on the divider as underline tabs');
  // Regression: a select and a number/button control in the same grid row had different tops or heights.
  const misaligned=()=>js(`(()=>{const boxes=Array.from(document.querySelectorAll('.static-plan select, .static-plan input:not([type=checkbox]):not([type=radio]), .static-plan .automation-delay-trigger')).filter(e=>e.getClientRects().length).map(e=>{const r=e.getBoundingClientRect();return {e,top:Math.round(r.top),bottom:Math.round(r.bottom),h:Math.round(r.height)};});const bad=[];for(let i=0;i<boxes.length;i++)for(let j=i+1;j<boxes.length;j++){const a=boxes[i],b=boxes[j];if(Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>0&&(a.top!==b.top||a.h!==b.h))bad.push((a.e.getAttribute('aria-label')||a.e.className)+' / '+(b.e.getAttribute('aria-label')||b.e.className));}return bad;})()`);
  assert.deepEqual(await misaligned(),[],'controls sharing a row are aligned at 1500px');
  assert.deepEqual(await js(`Array.from(document.querySelectorAll('.plan-step-title h3'),h=>h.textContent)`),['目标','起点与测种','搜索与过帧','撞帧与判闪','未出闪后'],'steps follow the run order');
  assert.equal(await js(`document.querySelector('#static-step-outcome').contains(document.querySelector('#static-feature-escape'))&&document.querySelector('#static-step-outcome').contains(document.querySelector('#static-feature-reverse'))`),true,'non-shiny features sit in the non-shiny step');
  assert.equal(await js(`document.querySelector('#static-step-search').contains(document.querySelector('#static-feature-sync'))&&document.querySelector('#static-step-search').contains(document.querySelector('#static-feature-exit'))`),true,'search-stage features sit in the search step');
  assert.equal(await js(`Boolean(document.querySelector('[aria-label="撞帧脚本"]'))&&Boolean(document.querySelector('#static-step-shiny [aria-label="判闪阈值"]'))&&Boolean(document.querySelector('#static-step-shiny [aria-label="自动录像"]'))`),true,'hit script, threshold and recording are in the shiny step');
  assert.equal(await js(`document.querySelector('[aria-label="自动录像"]').getAttribute('aria-checked')`),'true');
  assert.equal(await js(`Boolean(document.querySelector('[aria-label="初始帧"]')||document.querySelector('[aria-label="Offset"]'))`),false);
  assert.equal(await js(`(()=>{const plan=document.querySelector('.static-plan').getBoundingClientRect(),ready=document.querySelector('.static-readiness').getBoundingClientRect();return ready.left>=plan.right||ready.bottom<=plan.top+1;})()`),true,'readiness sits beside (wide) or above (narrow) the plan');
  assert.equal(await js(`document.querySelector('.run-bar-hint').textContent.startsWith('还缺')`),true,'run bar names what is missing before devices are connected');
  await noOverflow('1500px overflow');
  await shot('static-prepare-wide.png');
  // Escape: selected but missing a script, then active, then off with its script retained.
  assert.equal(await chip('escape'),'未开启');
  await clickAria('启用逃跑续搜');
  assert.equal(await chip('escape'),'缺少逃跑脚本 · 本轮不执行');
  assert.equal(await js(`document.querySelector('.outcome-order li[data-skipped]')?.textContent.includes('缺少逃跑脚本，跳过')`),true,'skipped step is visible in the outcome order');
  await js(`document.querySelector('#static-feature-escape').scrollIntoView({block:'center'})`);await shot('static-escape-missing.png');
  await js(`document.querySelector('[aria-label="逃跑脚本"]').focus()`);
  await until(`Boolean(document.querySelector('[aria-label="逃跑脚本"] option[value="珍钻复刻/逃跑/逃跑.txt"]'))`,'escape script listed');
  await setSelect('[aria-label="逃跑脚本"]','珍钻复刻/逃跑/逃跑.txt');
  assert.equal(await chip('escape'),'开始后会启用');
  assert.equal(await js(`document.querySelector('.readiness-plan').textContent.includes('仍有更晚候选时逃跑续搜 → 结束运行')`),true,'readiness says this run will escape');
  await shot('static-escape-active.png');
  await clickAria('启用逃跑续搜');await clickText('保存配置');
  await until(`document.querySelector('.automation-save-status')?.textContent==='已保存'`,'saved with escape off');
  const flowId=automation.getState().staticGroups.activeId;
  const saved=automation.getState().staticGroups.items.find(item=>item.id===flowId).config;
  assert.equal(saved.scripts.escape,'珍钻复刻/逃跑/逃跑.txt','escape script survives switching the feature off');
  assert.deepEqual(saved.features.escape,{added:false,enabled:false});
  assert.equal(await js(`document.querySelector('#static-feature-escape .feature-row-retained')?.textContent.includes('逃跑/逃跑.txt')`),true,'retained script is shown');
  await clickAria('启用逃跑续搜');
  assert.equal(await js(`document.querySelector('[aria-label="逃跑脚本"]').value`),'珍钻复刻/逃跑/逃跑.txt','re-enabling restores the script');
  // Starter automation explains itself where it is enabled.
  await clickText('目标设置');await until(`Boolean(document.querySelector('.automation-target-dialog[open]'))`,'target dialog');
  await setSelect('[aria-label="自动定点宝可梦"]','Piplup');await clickText('完成设置');
  await until(`!document.querySelector('.automation-target-dialog')`,'target dialog closed');
  assert.equal(await js(`document.querySelector('#static-step-target').textContent.includes('波加曼')`),true,'starter target selected');
  await clickAria('御三家全自动');
  await until(`document.querySelector('[aria-label="御三家全自动"]').checked`,'starter automation enabled');
  assert.equal(await chip('escape'),'御三家全自动不适用');assert.equal(await chip('reverse'),'内置反查 · 会执行');
  assert.equal(await js(`Boolean(document.querySelector('[aria-label="撞帧脚本"]'))`),false,'starter needs no hit script');
  await js(`document.querySelector('#static-step-start').scrollIntoView({block:'start'})`);await shot('static-starter.png');
  await clickAria('御三家全自动');
  // Flow configurations keep separate feature states.
  await clickAria('新建流程配置');await until(`Boolean(document.querySelector('.automation-group-dialog input'))`,'create dialog');
  await setInput('.automation-group-dialog input','骑拉帝纳定点');await clickText('创建');
  await until(`document.querySelector('[aria-label="流程配置"]')?.selectedOptions[0]?.textContent==='骑拉帝纳定点'`,'created');
  assert.equal(await chip('escape'),'未开启','new flow starts with optional features off');
  await setSelect('[aria-label="流程配置"]',flowId);
  await until(`document.querySelector('[aria-label="流程配置"]')?.value===${JSON.stringify(flowId)}`,'original flow restored');
  // Supported window sizes.
  main.setSize(1100,680);await delay(250);
  await noOverflow('1100px overflow');
  assert.deepEqual(await misaligned(),[],'controls sharing a row are aligned at 1100px');
  assert.equal(await js(`(()=>{const rail=document.querySelector('.workspace-right-rail').getBoundingClientRect(),primary=document.querySelector('.workspace-primary').getBoundingClientRect();return rail.left>=primary.right-1&&rail.width>200;})()`),true,'video rail stays beside the task at 1100px');
  assert.equal(await js(`(()=>{const bar=document.querySelector('.run-bar').getBoundingClientRect();const start=Array.from(document.querySelectorAll('.run-bar button')).find(b=>b.textContent.includes('开始'));return start.getBoundingClientRect().right<=bar.right&&bar.top>=0;})()`),true,'run bar fits');
  await shot('static-prepare-1100x680.png');
  await js(`document.querySelector('.rail-toggle').click()`);await delay(200);
  assert.equal(await js(`document.querySelector('.workspace-right-rail').getBoundingClientRect().width<1&&Boolean(document.querySelector('.live-video, .preview-frame'))`),true,'collapsing the rail keeps the video mounted');
  await shot('static-prepare-1100-rail-collapsed.png');
  await js(`document.querySelector('.rail-toggle').click()`);await delay(150);
  main.setSize(800,700);await delay(250);
  await noOverflow('800px overflow');
  await shot('static-prepare-800x700.png');
  main.setSize(1500,940);await delay(250);
  // Real-state run view: status, metrics and a reachable stop control.
  const base=automation.getState(),flowContext={flowId,flowName:'默认流程',target:'草苗龟',loopMode:'count',loopCount:10,maxAdvances:100000,start:'script'};
  const mockFlow=(node,nextNode,phase,seq,transition=null)=>({runId:'visual-run',context:flowContext,node,nextNode,phase,roundIndex:3,attemptIndex:1,activityId:seq,transitionSeq:seq,transition,trace:[]});
  const mockState=(phase,flow,progress={},status='running')=>({...base.state,status,kind:'static',runId:'visual-run',message:'仅用于离屏界面验证',flow,
    progress:{phase,loop_index:3,activity_id:flow.activityId,attempt_index:1,seed_text:'1234 5678 9ABC DEF0',log_message:'',...progress},capture:null,shiny:null,activity:null,roundDelay:1442});
  const showFlow=async state=>{main.webContents.send('automation:state',{...base,state});await until(`document.querySelector('.automation-flow-copy strong')?.textContent!==''`,'flow state rendered');await delay(120);};
  await showFlow(mockState('等待触发',mockFlow('wait','hit','等待触发',7,{seq:7,from:'calibrate',to:'wait',roundIndex:3,at:Date.now()}),{current_advances:10309,trigger_advances:10403,raw_target_advances:11845,remaining_to_trigger:94}));
  await until(`document.querySelector('[role=tab][aria-selected=true]')?.textContent.startsWith('运行')`,'run view opens for a new run');
  assert.equal(await js(`document.querySelector('.automation-flow-copy strong')?.textContent`),'等待启动撞帧脚本');
  assert.equal(await js(`document.querySelector('[data-node="wait"]')?.dataset.state`),'current');
  assert.equal(await js(`document.querySelector('.run-metrics').textContent.includes('10,309')&&document.querySelector('.run-metrics').textContent.includes('94')`),true,'key numbers are shown');
  assert.equal(await js(`Boolean(document.querySelector('.run-bar-stop'))&&Boolean(document.querySelector('.run-indicator-stop'))`),true,'stop is in the run bar and the top bar');
  assert.equal(await js(`document.querySelector('.automation-target-settings')?.disabled ?? true`),true,'settings are read-only while running');
  await shot('static-run-wait.png');
  await showFlow(mockState('运行过帧脚本',mockFlow('advance','seed','运行过帧脚本',8),{requested_advances:12000}));
  assert.equal(await js(`document.querySelector('.automation-flow-route')?.dataset.route`),'advance-seed','advance-to-recapture route');
  main.setSize(1100,680);await delay(250);
  await noOverflow('narrow run view overflow');
  assert.equal(await js(`(()=>{const stop=document.querySelector('.run-indicator-stop').getBoundingClientRect();return stop.width>0&&stop.top>=0&&stop.bottom<=innerHeight;})()`),true,'stop stays visible in a small window');
  await shot('static-run-1100x680.png');
  main.setSize(1500,940);await delay(250);
  await showFlow(mockState('等待触发',mockFlow('wait','hit','等待触发',9),{remaining_to_trigger:94},'stopped'));
  assert.equal(await js(`document.querySelector('.automation-flow-route')===null`),true,'stopped flow has no active route');
  assert.equal(await js(`document.querySelector('.run-indicator')`),null,'indicator clears after stopping');
  main.webContents.send('automation:state',base);
  console.log('PASS: inline optional features, missing vs active state, retained settings, starter rules, flow configs, window sizes and real-state run view');
}).catch(error=>{console.error(error);process.exitCode=1;}).finally(async()=>{
  clearTimeout(timer);await automation?.close();notifications?.close();
  await Promise.allSettled([devices?.close(),blink?.close(),rng?.close()]);app.exit(process.exitCode||0);
});
