const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { launchElectron, withGuiServer } = require('../tools/start-gui.cjs');

test('the actual GUI launcher displays the native Electron window and closes normally', { timeout: 20000 }, async () => {
  const root = path.resolve(__dirname, '..');
  const output = fs.mkdtempSync(path.join(os.tmpdir(), 'auto-poke-visible-window-'));
  const profile = path.join(output, 'profile');
  fs.mkdirSync(path.join(profile, 'scripts'), { recursive: true });
  const resultFile = path.join(output, 'result.json');
  const bootstrap = path.join(output, 'main.cjs');
  await withGuiServer(root, async server => {
    const address = 'http://127.0.0.1:' + server.httpServer.address().port;
    fs.writeFileSync(bootstrap, `
      const { app, BrowserWindow, dialog } = require('electron');
      const fs = require('node:fs');
      process.env.AUTO_POKE_TEST_DEVICES = '1';
      app.setPath('userData', ${JSON.stringify(profile)});
      dialog.showErrorBox = (title, content) => { console.error(title, content); app.exit(1); };
      const timeout = setTimeout(() => {
        console.error('The workspace did not become visible or did not close normally.');
        app.exit(1);
      }, 10000);
      app.on('will-quit', () => clearTimeout(timeout));
      const load = BrowserWindow.prototype.loadURL;
      BrowserWindow.prototype.loadURL = function (url) {
        const original = new URL(url);
        return load.call(this, ${JSON.stringify(address)} + original.pathname + original.search);
      };
      app.on('browser-window-created', (_, window) => {
        const initiallyVisible = window.isVisible();
        let readyToShow = false;
        window.once('ready-to-show', () => { readyToShow = true; });
        window.webContents.once('did-finish-load', async () => {
          try {
            for (let attempt = 0; attempt < 40; attempt++) {
              const rendered = await window.webContents.executeJavaScript("Boolean(document.querySelector('.app-shell')) && !document.getElementById('startup-screen')");
              if (readyToShow && rendered) {
                const result = { initiallyVisible, readyToShow, rendered, visible: window.isVisible(), minimized: window.isMinimized() };
                fs.writeFileSync(${JSON.stringify(resultFile)}, JSON.stringify(result));
                // Do not replace show() or call it again: that would mask the
                // Windows startup-info bug this test is intended to detect.
                if (!result.visible || result.minimized) { console.error(result); app.exit(1); return; }
                window.close();
                return;
              }
              await new Promise(resolve => setTimeout(resolve, 50));
            }
            throw Error('Workspace did not render.');
          } catch (error) { console.error(error); app.exit(1); }
        });
      });
      require(${JSON.stringify(path.join(root, 'electron/main.cjs'))});
    `);
    // The same child-process function used by start-gui.bat, including its real
    // Windows launch options. Playwright launches alone do not cover this path.
    await launchElectron(root, [bootstrap]);
  }, { port: 0 });
  assert.deepEqual(JSON.parse(fs.readFileSync(resultFile, 'utf8')), {
    initiallyVisible: false, readyToShow: true, rendered: true, visible: true, minimized: false,
  });
  console.log('Native window visibility evidence:', resultFile);
});
