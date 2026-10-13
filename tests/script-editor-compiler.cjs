const {app, BrowserWindow, ipcMain} = require('electron');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {registerDevices} = require('../electron/devices.cjs');
const {registerScriptFiles} = require('../electron/script-files.cjs');
const {editorHelpers} = require('./editor-helpers.cjs');
const root = path.resolve(__dirname, '..');
const output = path.join(root, 'node_modules/.tmp/ecs-compiler-review');
fs.mkdirSync(output, {recursive:true});
process.env.AUTO_POKE_PYTHON = path.join(output, 'missing-python.exe');
app.setPath('userData', path.join(output, 'profile'));
app.commandLine.appendSwitch('disable-gpu');
let devices;
const timer = setTimeout(() => app.exit(1), 30000);
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(read, label) {
  for (let i = 0; i < 160; ++i) {if (await read()) return; await delay(35);}
  throw Error('Timed out: ' + label);
}
app.whenReady().then(async () => {
  ipcMain.handle('app:metadata', () => ({name:'test', version:'test', platform:'win32'}));
  const window = new BrowserWindow({width:1440, height:920, show:false, webPreferences:{
    preload:path.join(root, 'electron/preload.cjs'), contextIsolation:true, nodeIntegration:false, sandbox:true, backgroundThrottling:false}});
  const scriptRoot = fs.mkdtempSync(path.join(output, '脚本 '));
  fs.writeFileSync(path.join(scriptRoot, '入口.ecs'), 'IMPORT "数学.ecs"\nRETURN sum(3)');
  fs.mkdirSync(path.join(scriptRoot, 'lib'));
  fs.writeFileSync(path.join(scriptRoot, 'lib/数学.ecs'), 'FUNC sum($v:INT):INT\nRETURN $v+4\nENDFUNC');
  registerScriptFiles({getMainWindow:() => window, rootDirectory:scriptRoot});
  devices = registerDevices({ipcMain, getWindows:() => [window], rootDirectory:scriptRoot, testMode:true});
  const js = code => window.webContents.executeJavaScript(code, true);
  const {edit} = editorHelpers(window);
  await window.loadFile(path.join(root, 'dist/index.html'));
  window.showInactive();
  await until(() => js('Boolean(document.querySelector(".cm-content"))'), 'editor');
  await js('document.querySelector("[aria-label=\\"选择脚本：入口\\"]").click()');
  await until(() => js('Boolean(document.querySelector(".syntax-status.valid"))'), 'native import validation');
  await edit('# Unicode 𠮷😀\nWAIT true');
  await until(() => js('Boolean(document.querySelector(".syntax-status.invalid"))'), 'diagnostic');
  assert.match(await js('document.querySelector(".syntax-status").textContent'), /表达式需要 INT，实际为 BOOL/);
  assert.equal(await js('document.querySelector(".cm-lineNumbers .has-syntax-error").textContent'), '2');
  await js('[...document.querySelectorAll("button")].find(x => x.textContent === "定位错误").click()');
  assert.equal(await js('window.getSelection().toString()'), 'WAIT true');
  fs.writeFileSync(path.join(output, 'native-diagnostic.png'), (await window.webContents.capturePage()).toPNG());
  fs.writeFileSync(path.join(scriptRoot, 'lib/数学.ecs'), 'FUNC sum($v:INT):INT\nBAD_COMMAND\nRETURN $v\nENDFUNC');
  await edit('RETURN sum(2)');
  await until(() => js('document.querySelector(".syntax-status")?.textContent.includes("lib/数学.ecs:2")'), 'library location');
  assert.equal(await js('document.querySelectorAll(".has-syntax-error").length'), 0);
  await devices.close(); clearTimeout(timer);
  console.log('PASS: actual editor import, Unicode input, native diagnostic, source navigation and library location with Python unavailable.');
  app.exit(0);
}).catch(async error => {console.error(error); await devices?.close(); app.exit(1);});
