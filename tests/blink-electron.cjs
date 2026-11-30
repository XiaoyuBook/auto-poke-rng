const { app, BrowserWindow, ipcMain, nativeImage, safeStorage } = require('electron');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { registerBlink } = require('../electron/blink-client.cjs');
const { registerRng } = require('../electron/rng-client.cjs');
const { registerDevices } = require('../electron/devices.cjs');
const { registerScriptFiles } = require('../electron/script-files.cjs');
const { registerPanelWindows } = require('../electron/panel-windows.cjs');
const { registerQQNotifications } = require('../electron/qq-notifications.cjs');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const root = path.resolve(__dirname, '..');
process.env.AUTO_POKE_PYTHON = path.join(root, 'node_modules/.tmp/no-blink-python.exe');
const output = path.join(root, 'node_modules/.tmp/blink-review');
fs.mkdirSync(output, { recursive: true });
app.setPath('userData', fs.mkdtempSync(path.join(output, 'profile-')));
app.commandLine.appendSwitch('disable-gpu');
let devices, blink, rng, notifications;
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const timer = setTimeout(() => { console.error('Blink Electron test timed out'); app.exit(1); }, 45000);
app.whenReady().then(async () => {
  const main = new BrowserWindow({ width: 1500, height: 940, show: false, webPreferences: { preload: path.join(root, 'electron/preload.cjs'), contextIsolation: true, sandbox: true } });
  const js = code => main.webContents.executeJavaScript(code, true);
  const until = async (code, name) => { for (let i = 0; i < 300; i++) { if (await js(code)) return; await delay(30); } throw Error(name); };
  const click = async text => js(`Array.from(document.querySelectorAll('button')).find(x=>x.textContent===${JSON.stringify(text)}).click()`);
  ipcMain.handle('app:metadata', () => ({ name: 'Auto Poke RNG', version: 'test', platform: 'win32' }));
  ipcMain.handle('automation:state', () => null);
  ipcMain.handle('automation:log', () => {});
  ipcMain.handle('frlg-automation:state', () => null);
  const loadWindow = (window, query = {}) => window.loadFile(path.join(root, 'dist/index.html'), { query });
  const panels=registerPanelWindows({ getMainWindow: () => main, loadWindow });
  const scriptRoot = fs.mkdtempSync(path.join(output, 'scripts-'));
  registerScriptFiles({ getMainWindow: () => main, rootDirectory: scriptRoot, getLabelWindows:()=>[panels.getVideoWindow()] });
  devices = registerDevices({ ipcMain, getWindows: () => BrowserWindow.getAllWindows(), rootDirectory: scriptRoot, testMode: true });
  rng = registerRng({ ipcMain, getMainWindow: () => main });
  blink = registerBlink({ ipcMain, getMainWindow: () => main, getVideo: () => devices.getState().video });
  notifications = registerQQNotifications({ ipcMain, getMainWindow: () => main, safeStorage, nativeImage, userData: app.getPath('userData') });
  await loadWindow(main); main.showInactive();
  await until(`Boolean(document.querySelector('[aria-label^="切换游戏"]'))`, 'app ready');
  let videoClient;const call=RuntimeClient.prototype.call;
  RuntimeClient.prototype.call=function(method,...args){if(method==='video.start')videoClient=this;return call.call(this,method,...args);};
  try { await js(`window.desktop.devices.video.connect({deviceId:'synthetic',backend:'msmf',width:640,height:480,fps:60})`); }
  finally {RuntimeClient.prototype.call=call;}
  await until(`document.querySelector('.live-video')?.naturalWidth===640`, 'real shared frame preview').catch(async error => {
    const { status, code, message, width, height } = devices.getState().video;
    throw Error(`${error.message}: ${JSON.stringify({ video: { status, code, message, width, height }, preview: await js(`document.querySelector('.preview-frame')?.textContent`) })}`);
  });
  const previewState=async predicate=>{
    for(let i=0;i<200;++i){const state=await videoClient.call('video.debug');if(predicate(state))return state;await delay(25);}
    throw Error('preview subscriber state did not settle: '+JSON.stringify({native:await videoClient.call('video.debug'),minimized:main.isMinimized(),visible:main.isVisible(),renderer:await js(`({hidden:document.hidden,hasPreviewSource:document.querySelector('.live-video')?.hasAttribute('src')})`)}));
  };
  await js(`window.desktop.panels.open('video')`);
  const detached=BrowserWindow.getAllWindows().find(window=>window!==main);
  await previewState(state=>state.streams===2);
  main.hide();await previewState(state=>state.streams===1);
  assert.equal(await js(`document.hidden && !document.querySelector('.live-video').hasAttribute('src')`),true);
  detached.hide();const paused=await previewState(state=>state.streams===0&&!state.encoding);
  const stillCapturing=await previewState(state=>state.frameSequence>=paused.frameSequence+5);
  assert.equal(stillCapturing.previewEncodes,paused.previewEncodes,'hidden windows leave capture running without JPEG work');
  main.showInactive();detached.showInactive();await previewState(state=>state.streams===2&&state.previewEncodes>paused.previewEncodes);
  await until(`document.querySelector('.live-video')?.naturalWidth===640 && document.querySelector('.live-video').hasAttribute('src')`,'preview restored');
  fs.writeFileSync(path.join(output,'preview-restored.png'),(await main.webContents.capturePage()).toPNG());
  // Closing the active child can leave the inactive parent occluded on Windows.
  // Return to the main window before expecting its visible preview subscription.
  detached.close();main.show();await previewState(state=>state.streams===1);
  main.minimize();await previewState(state=>state.streams===0&&!state.encoding);
  main.restore();await previewState(state=>state.streams===1);
  console.log('Real main/detached preview hide, unsubscribe, raw capture and resume checks passed');
  await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);
  await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(x=>x.textContent.includes('珍钻复刻')).click()`);
  const source = devices.getState().video.session;
  await js(`window.originalPreview=document.querySelector('.live-video'); window.originalLogs=document.querySelector('.persistent-logs');`);
  await click('眨眼捕获');
  const select = async text => {
    await click(text);
    await until(`Boolean(document.querySelector('.blink-frozen'))`, 'frozen selection');
  };
  const drag = async (x, y, width, height) => {
    const points = await js(`(() => { const r=document.querySelector('.blink-video-overlay svg').getBoundingClientRect();const s=Math.min(r.width/640,r.height/480);const ox=r.x+(r.width-640*s)/2,oy=r.y+(r.height-480*s)/2;return [{x:Math.round(ox+${x}*s),y:Math.round(oy+${y}*s)},{x:Math.round(ox+${x+width}*s),y:Math.round(oy+${y+height}*s)}]; })()`);
    main.webContents.sendInputEvent({ type: 'mouseDown', button: 'right', clickCount: 1, ...points[0] });
    main.webContents.sendInputEvent({ type: 'mouseMove', ...points[1] });
    main.webContents.sendInputEvent({ type: 'mouseUp', button: 'right', clickCount: 1, ...points[1] });
    await delay(60);
  };
  await select('截取眼睛');
  fs.writeFileSync(path.join(output, 'eye-selection.png'), (await main.webContents.capturePage()).toPNG());
  await drag(25, 334, 84, 28);
  await until(`document.querySelector('.blink-action-message')?.textContent.includes('已截取睁眼模板') && !document.querySelector('.blink-frozen')`, 'cropped template applied');
  await select('框选眼睛区域');
  await drag(18, 320, 128, 60);
  await until(`!document.querySelector('.blink-frozen')`, 'roi selected');
  await until(`Boolean(document.querySelector('.blink-roi') && document.querySelector('.blink-match'))`, 'live ROI and matched eye boxes');
  await until(`Number(document.querySelector('[aria-label="实时匹配分数"]')?.textContent) > .99`, 'live matching score');
  assert.equal(await js(`Boolean(document.querySelector('.blink-video-status [aria-label="眨眼匹配阈值"]')) && !document.querySelector('.blink-eye-strip')`), true, 'threshold and score stay in the video corner');
  assert.equal(blink.getState().status, 'idle', 'live overlay does not occupy the capture job');
  await click('另存为');
  await until(`Boolean(document.querySelector('.blink-name-dialog input'))`, 'preset name dialog');
  await js(`(()=>{const input=document.querySelector('.blink-name-dialog input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'彩条测试');input.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  await click('确认保存');
  await until(`document.querySelector('[aria-label^="预设状态"]')?.textContent==='已保存'`, 'preset saved');
  const saved = await js(`JSON.parse(localStorage.getItem('auto-poke-rng:bdsp-blink-configs'))[0]`);
  assert.equal(saved.sourceWidth, 640); assert.equal(saved.sourceHeight, 480);
  assert.ok(Math.abs(saved.roi.x - 18) <= 2 && Math.abs(saved.roi.width - 128) <= 3, 'letterboxed display uses native pixel coordinates');
  assert.equal(await js(`window.originalPreview===document.querySelector('.live-video') && window.originalLogs===document.querySelector('.persistent-logs')`), true);
  assert.equal(devices.getState().video.session, source, 'live observer does not reopen hardware');
  const compactLayout = async () => js(`(() => {
    const video=document.querySelector('.persistent-video').getBoundingClientRect();
    const seed=document.querySelector('.blink-video-seeds').getBoundingClientRect();
    const threshold=document.querySelector('.blink-video-status')?.getBoundingClientRect();
    const logs=document.querySelector('.persistent-logs');
    const logArea=logs.getBoundingClientRect();
    const config=document.querySelector('.blink-config-row');
    const configArea=config.getBoundingClientRect();
    const picker=config.querySelector('.blink-config-picker').getBoundingClientRect();
    const controls=[...config.querySelectorAll('select,input,button')].map(x=>x.getBoundingClientRect());
    const configButtons=[...config.querySelectorAll('.blink-config-actions > button')].map(x=>x.getBoundingClientRect());
    const buttons=[...document.querySelectorAll('.blink-capture-actions button')].map(x=>x.getBoundingClientRect());
    return {logsBelowVideo:!logs.hidden && logArea.top>=video.bottom,
      seedInVideo:seed.left>=video.left && seed.right<=video.right && seed.bottom<=video.bottom,
      badgesSeparate:!threshold || seed.right<=threshold.left || seed.top>=threshold.bottom,
      actionsOnTwoRows:buttons.length===4 && Math.abs(buttons[0].top-buttons[1].top)<2 && Math.abs(buttons[2].top-buttons[3].top)<2,
      configOnOneRow:controls.every(r=>Math.abs(r.bottom-controls[0].bottom)<2),
      configFits:controls.every(r=>r.left>=configArea.left-1 && r.right<=configArea.right+1 && r.top>=configArea.top-1 && r.bottom<=configArea.bottom+1),
      configWrapped:configButtons.length===6 && configButtons.every(r=>r.top>=picker.bottom-1 && Math.abs(r.top-configButtons[0].top)<2)};
  })()`);
  const wide = await compactLayout();
  assert.deepEqual({ ...wide, configOnOneRow: undefined, configWrapped: undefined }, { logsBelowVideo: true, seedInVideo: true, badgesSeparate: true, actionsOnTwoRows: true, configOnOneRow: undefined, configFits: true, configWrapped: undefined }, 'logs stay below the video while frame and Seed fit in its top-left corner');
  fs.writeFileSync(path.join(output, 'blink-preview-1500.png'), (await main.webContents.capturePage()).toPNG());
  await js(`document.querySelector('.blink-advanced').open=true;document.querySelector('.blink-scroll').scrollTop=240`);
  await delay(100);
  fs.writeFileSync(path.join(output, 'blink-advanced-1500.png'), (await main.webContents.capturePage()).toPNG());
  assert.equal((await compactLayout()).logsBelowVideo, true, 'parameter scrolling keeps the log panel visible');
  await js(`document.querySelector('.blink-scroll').scrollTop=0`);
  main.setSize(1280, 820); await delay(100);
  assert.equal((await compactLayout()).configFits, true, 'preset controls fit at medium widths');
  assert.equal(await js(`(() => {const s=document.querySelector('.blink-scroll');return s.scrollWidth<=s.clientWidth+1;})()`), true, 'advanced fields do not clip horizontally');
  fs.writeFileSync(path.join(output, 'blink-advanced-1280.png'), (await main.webContents.capturePage()).toPNG());
  await click('TID/SID 测种');
  await until(`window.desktop.blink.getState().then(x=>x.status==='capturing')`, 'TID/SID capture starts');
  assert.equal(await js(`(() => { const buttons=[...document.querySelectorAll('.blink-capture-actions button')]; return buttons[1].textContent==='停止' && !buttons[1].disabled && buttons[0].disabled && buttons[2].disabled; })()`), true, 'active capture button becomes stop while the other modes are disabled');
  assert.equal(await js(`(() => { const row=document.querySelector('.blink-video-status-row').getBoundingClientRect(), progress=document.querySelector('.blink-video-progress'); return progress.textContent.includes('0 / 64') && progress.getBoundingClientRect().top>=row.bottom; })()`), true, 'capture count appears below the video threshold');
  assert.equal(await js(`document.querySelector('.blink-footer')===null`), true, 'the old status footer is removed');
  await click('停止'); await until(`window.desktop.blink.getState().then(x=>x.status==='stopped')`, 'stop TID/SID capture');
  await click('捕捉 Seed');
  await until(`window.desktop.blink.getState().then(x=>x.status==='capturing')`, 'capture starts');
  assert.equal(await js(`(() => { const buttons=[...document.querySelectorAll('.blink-capture-actions button')]; return buttons[0].textContent==='停止' && !buttons[0].disabled && buttons[1].disabled && buttons[2].disabled; })()`), true, 'Seed capture keeps its own stop button');
  await click('首页');
  assert.equal(blink.getState().status, 'capturing', 'BDSP page changes preserve the job');
  await click('眨眼捕获');
  main.setSize(1100, 720); await delay(100);
  assert.equal(await js(`(() => {const s=document.querySelector('.blink-scroll');return s.scrollWidth<=s.clientWidth+1;})()`), true, 'narrow workspace must not clip controls horizontally');
  assert.equal((await compactLayout()).configFits, true, 'configuration input and buttons fit in a small window');
  assert.equal(await js(`(()=>{const row=document.querySelector('.blink-config-row');return row.scrollWidth<=row.clientWidth+1;})()`), true, 'preset actions wrap instead of clipping in a small window');
  assert.equal(await js(`(() => {const r=document.querySelector('.blink-capture-actions button').getBoundingClientRect();return r.top>=0 && r.bottom<innerHeight && document.querySelector('.blink-video-progress')?.textContent.includes('/ 40');})()`), true, 'active stop and video progress remain reachable in a small window');
  fs.writeFileSync(path.join(output, 'blink-compact-1100.png'), (await main.webContents.capturePage()).toPNG());
  await js(`window.desktop.devices.video.disconnect()`);
  await until(`window.desktop.blink.getState().then(x=>x.status==='error')`, 'disconnect stops worker');
  assert.match(blink.getState().message, /视频|Video/);
  assert.equal(devices.getState().controller.status, 'idle');
  // Invalid source errors must be visible, with no fabricated seed result.
  assert.equal(blink.getState().result, null);
  // Isolated renderer fixture: verify long Seed values in the video at the narrow width.
  // This does not represent recovery from the synthetic video used above.
  main.webContents.send('blink:state', { revision: blink.getState().revision + 1000, mode: 'recover', status: 'completed', captured: 40, target: 40, message: '布局测试结果', result: {
    words: ['FFFFFFFF', 'FFFFFFFF', '87654321', '12345678'], pair: ['FFFFFFFFFFFFFFFF', '8765432112345678'], mode: 'recover', matchedAdvance: null, capturedAt: 1234, blinks: [], intervals: [],
  } });
  await until(`document.querySelector('[aria-label="捕获 Seed 0"]').textContent==='FFFFFFFFFFFFFFFF'`, 'result layout fixture');
  await delay(100);
  assert.equal(await js(`(() => {
    const badge=document.querySelector('.blink-video-seeds'), area=badge.getBoundingClientRect();
    return badge.scrollWidth<=badge.clientWidth+1 &&
      [...badge.querySelectorAll('code')].every(x=>x.getBoundingClientRect().right<=area.right+1);
  })()`), true, 'full hexadecimal seeds remain readable in the video at a small window width');
  fs.writeFileSync(path.join(output, 'blink-result-1100.png'), (await main.webContents.capturePage()).toPNG());
  const trackingFixture = { revision: blink.getState().revision + 2000, mode: 'recover', status: 'tracking', captured: 40, target: 40, message: '正在持续推进',
    result: { words: ['FFFFFFFF', 'FFFFFFFF', '87654321', '12345678'], pair: ['FFFFFFFFFFFFFFFF', '8765432112345678'], mode: 'recover', matchedAdvance: null, capturedAt: 1234, blinks: [], intervals: [] },
    tracking: { advances: 189, phase: 'tracking', nextIn: .5, countdown: null } };
  main.webContents.send('blink:state', trackingFixture);
  await until(`document.querySelector('.run-state')?.textContent==='当前帧数 189'`, 'BDSP tracking status');
  await js(`window.switchingPreview=document.querySelector('.preview-frame')`);
  const changeGame = async label => {
    await js(`document.querySelector('[aria-label^="切换游戏"]').click()`);
    await js(`Array.from(document.querySelectorAll('[role=menuitemradio]')).find(x=>x.textContent.includes(${JSON.stringify(label)})).click()`);
  };
  for (const [index, label] of ['火叶', '剑盾'].entries()) {
    await changeGame(label);
    await until(`document.querySelector('.run-state')?.textContent==='待命' && document.querySelector('.video-roi-host')?.hidden`, `${label} hides BDSP status`);
    main.webContents.send('blink:state', { ...trackingFixture, revision: trackingFixture.revision + index + 1 });
    await js(`new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`);
    if (label === '火叶') {
      await click('自动流程');
      await until(`Boolean(document.querySelector('.frlg-automation-workspace'))`, 'FRLG automation ready');
    } else {
      assert.equal(await js(`document.querySelector('.topbar h1').textContent==='首页' && Boolean(document.querySelector('[aria-label="剑盾首页"]')) && !document.querySelector('.frlg-home-workspace') && [...document.querySelectorAll('.sidebar-nav button')].map(button=>button.textContent).join(',')==='首页,脚本编辑'`), true, 'SWSH keeps its dedicated home and only supported navigation');
      await click('打开脚本编辑');
      await until(`document.querySelector('.topbar h1').textContent==='脚本编辑' && !document.querySelector('[aria-label="剑盾首页"]')`, 'SWSH shared script editor opens from its home');
    }
    assert.equal(await js(`!document.querySelector('.blink-video-overlay, .automation-video-overlay, .video-roi-overlay') && document.querySelector('.video-roi-host').hidden && document.querySelector('.run-state').textContent==='待命' && !document.querySelector('.run-state .status-dot.success')`), true, `${label} keeps BDSP Seed, frame count and recognition overlays out of view`);
    assert.equal(await js(`window.switchingPreview===document.querySelector('.preview-frame') && window.originalLogs===document.querySelector('.persistent-logs')`), true, 'switching games preserves the shared video and logs');
    fs.writeFileSync(path.join(output, `blink-switch-${index === 0 ? 'frlg' : 'swsh'}-1100.png`), (await main.webContents.capturePage()).toPNG());
    await changeGame('珍钻复刻');
    await click('眨眼捕获');
    await until(`document.querySelector('[aria-label="捕获 Seed 0"]')?.textContent==='FFFFFFFFFFFFFFFF' && document.querySelector('.run-state')?.textContent==='当前帧数 189'`, 'returning to BDSP preserves its capture result');
  }
  await Promise.all([blink.close(), devices.close(), rng.close()]); notifications.close();
  clearTimeout(timer); console.log('Blink Electron shared-frame, selection, lifecycle and layout checks passed'); app.exit(0);
}).catch(async error => {
  console.error(error);
  await Promise.allSettled([blink?.close(), devices?.close(), rng?.close()]); notifications?.close();
  clearTimeout(timer); app.exit(1);
});
