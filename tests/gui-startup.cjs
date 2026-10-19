// Exercise both actual renderer modes: build-only tests miss dev CommonJS errors.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { _electron } = require('playwright-core');

const root = path.resolve(__dirname, '..');
const output = fs.mkdtempSync(path.join(os.tmpdir(), 'auto-poke-gui-startup-'));
const env = { ...process.env };
delete env.ELECTRON_RUN_AS_NODE;

async function check(mode, address) {
  const profile = path.join(output, 'profile');
  fs.mkdirSync(path.join(profile, 'scripts'), { recursive: true });
  fs.writeFileSync(path.join(profile, 'scripts/startup.rng'), '# Startup fixture\nA 50\n');
  const bootstrap = path.join(output, mode, 'main.cjs');
  fs.mkdirSync(path.dirname(bootstrap), { recursive: true });
  fs.writeFileSync(bootstrap, `
    const { app, BrowserWindow, dialog } = require('electron');
    app.setPath('userData', ${JSON.stringify(profile)});
    app.commandLine.appendSwitch('force-device-scale-factor', '1');
    dialog.showErrorBox = (title, content) => { console.error(title, content); app.exit(1); };
    globalThis.startupTest = { shown: 0, visibleAtCreation: null };
    app.on('browser-window-created', (_, window) => { globalThis.startupTest.visibleAtCreation = window.isVisible(); });
    // Keep rendering QA off the desktop. gui-window-visible.cjs separately
    // checks native visibility through the actual launcher without this stub.
    BrowserWindow.prototype.show = function () { globalThis.startupTest.shown++; };
    const load = BrowserWindow.prototype.loadURL;
    BrowserWindow.prototype.loadURL = function (url) {
      const original = new URL(url);
      return load.call(this, ${JSON.stringify(address)} + original.pathname + original.search);
    };
    require(${JSON.stringify(path.join(root, 'electron/main.cjs'))});
  `);
  const started = performance.now();
  const app = await _electron.launch({ executablePath: require('electron'), args: [bootstrap], cwd: root, env, timeout: 30000 });
  const errors = [];
  try {
    const page = await app.firstWindow();
    page.setDefaultTimeout(20000);
    const screenshot = async name => {
      const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString('base64'));
      fs.writeFileSync(path.join(output, mode, name + '.png'), Buffer.from(png, 'base64'));
    };
    const onError = error => errors.push(String(error));
    const onConsole = message => { if (message.type() === 'error') errors.push(message.text()); };
    page.on('pageerror', onError);
    page.on('console', onConsole);
    await page.locator('.app-shell').waitFor();
    await page.locator('#startup-screen').waitFor({ state: 'detached' });
    const readyMs = Math.round(performance.now() - started);
    console.log(`${mode}: first workspace ready in ${readyMs} ms`);
    assert.equal(page.url(), address + '/');
    assert.equal(await page.title(), 'Auto Poke RNG');
    assert.equal(await page.locator('vite-error-overlay').count(), 0);
    if (mode === 'built') assert.equal(await page.evaluate(() => localStorage.getItem('gui-startup-preservation-test')), 'kept');
    else await page.evaluate(() => localStorage.setItem('gui-startup-preservation-test', 'kept'));
    await page.getByRole('button', { name: '选择脚本：startup', exact: true }).click();
    await page.getByRole('textbox', { name: '脚本内容' }).waitFor();
    const timing = await page.evaluate(() => ({
      ready: performance.getEntriesByName('auto-poke:ready')[0]?.startTime,
      requests: performance.getEntriesByType('resource').length,
      bytes: performance.getEntriesByType('resource').reduce((sum, entry) => sum + entry.decodedBodySize, 0),
    }));
    const windowState = await app.evaluate(() => globalThis.startupTest);
    assert.equal(windowState.visibleAtCreation, false);
    assert.ok(windowState.shown > 0, 'Window requests display after its first paint');
    assert.deepEqual(errors, [], 'Renderer boots without module/import errors');

    // A primary navigation interaction, with the editor draft intact on return.
    const navigation = page.getByRole('navigation', { name: '工作区', exact: true });
    await navigation.getByRole('button', { name: '首页', exact: true }).click();
    await page.locator('.frlg-home-workspace').waitFor();
    await navigation.getByRole('button', { name: '自动流程', exact: true }).click();
    await page.locator('.frlg-automation-workspace').waitFor();
    await navigation.getByRole('button', { name: '脚本编辑', exact: true }).click();
    assert.match(await page.getByRole('textbox', { name: '脚本内容' }).innerText(), /Startup fixture/);
    await screenshot('ready');
    console.log(`${mode}: navigation passed`);

    // Hold the entry module to prove the animation works before React is loaded.
    const entry = mode === 'dev' ? '**/src/main.tsx' : /\/assets\/index-[^/]+\.js(?:\?.*)?$/;
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    const delayEntry = async route => { await gate; await route.continue(); };
    await page.route(entry, delayEntry);
    try {
      await page.reload({ waitUntil: 'commit' });
      await page.getByText('正在准备工作区…', { exact: true }).waitFor();
      const initial = await page.locator('.startup-spinner').evaluate(element => getComputedStyle(element).transform);
      await page.waitForFunction(previous => getComputedStyle(document.querySelector('.startup-spinner')).transform !== previous, initial);
      assert.equal(await page.locator('.app-shell').count(), 0);
      await screenshot('loading');
      await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(1100, 680));
      await page.waitForFunction(() => innerWidth === 1100);
      await screenshot('loading-small');
      await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setContentSize(1440, 920));
    } finally { release(); }
    await page.locator('.app-shell').waitFor();
    await page.locator('#startup-screen').waitFor({ state: 'detached' });
    await page.unroute(entry, delayEntry);
    console.log(`${mode}: delayed loading passed`);
    assert.deepEqual(errors, [], 'Navigation and delayed loading remain healthy');

    // Loading failures must offer a useful recovery, not leave a black screen.
    page.off('pageerror', onError);
    page.off('console', onConsole);
    const abortEntry = route => route.abort('failed');
    await page.route(entry, abortEntry);
    await page.reload({ waitUntil: 'domcontentloaded' });
    await page.getByText('工作区加载失败', { exact: true }).waitFor();
    await page.getByRole('button', { name: '重新加载', exact: true }).waitFor();
    await screenshot('failure');
    await page.unroute(entry, abortEntry);
    await page.getByRole('button', { name: '重新加载', exact: true }).click();
    await page.locator('.app-shell').waitFor();
    await page.locator('#startup-screen').waitFor({ state: 'detached' });
    return { mode, address, readyMs, timing, checks: ['identity', 'nonblank', 'no overlay', 'no renderer errors', 'navigation', 'animated first frame', 'load failure and retry'] };
  } catch (error) {
    console.error(`${mode}:`, error, errors);
    throw error;
  } finally {
    // Exit the isolated QA process even if a deliberate failed navigation has
    // left outstanding renderer IPC. Native test services watch their parent PID.
    await app.evaluate(({ app }) => app.exit(0)).catch(() => {});
  }
}

(async () => {
  const { createServer, preview } = await import('vite');
  const evidence = { output, browser: 'Browser plugin not available; Playwright Electron', results: [] };
  let port = 0;
  for (const mode of ['dev', 'built']) {
    const options = { root, cacheDir: path.join(output, 'vite-cache'), logLevel: 'error',
      [mode === 'dev' ? 'server' : 'preview']: { host: '127.0.0.1', port, strictPort: true, open: false } };
    const server = mode === 'dev' ? await createServer(options) : await preview(options);
    if (mode === 'dev') await server.listen();
    try {
      port = server.httpServer.address().port;
      const address = 'http://127.0.0.1:' + port;
      evidence.results.push(await check(mode, address));
      console.log(JSON.stringify(evidence.results.at(-1)));
    } finally { await server.close(); }
  }
  fs.writeFileSync(path.join(output, 'results.json'), JSON.stringify(evidence, null, 2));
  console.log('Startup QA evidence:', output);
})().catch(error => { console.error(error); console.error('Evidence directory:', output); process.exitCode = 1; });
