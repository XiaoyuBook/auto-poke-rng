// End-to-end verification of the delivered executable. The test driver and
// fixtures live outside the application; no production service is replaced.
const fs = require('node:fs'), path = require('node:path'), os = require('node:os'), assert = require('node:assert/strict');
const { _electron } = require('playwright-core');
const { root, releaseDirectory, run, json, sha256 } = require('../tools/release-common.cjs');
const { audit } = require('../tools/audit-release.cjs');
const { loadFixture, copySource, compareFiles } = require('./frlg-generator-fixture.cjs');
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(predicate, label, timeout = 30000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { if (await predicate()) return; await delay(40); }
  throw Error('Timed out: ' + label);
}
async function main() {
  const original = releaseDirectory(process.argv[2]), auditReport = audit(original);
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '原生 成品验收-'));
  const application = path.join(directory, '应用 中文'), profile = path.join(directory, '用户 配置');
  const output = fs.mkdtempSync(path.join(path.dirname(original), 'verification-'));
  fs.cpSync(original, application, { recursive: true });
  for (const row of auditReport.files) assert.equal(sha256(path.join(application, row.file)), row.sha256, row.file);
  fs.mkdirSync(profile);
  const preload = path.join(directory, 'observer.cjs');
  fs.copyFileSync(path.join(__dirname, 'release-audit-preload.cjs'), preload);
  const scripts = path.join(profile, 'scripts'); fs.mkdirSync(scripts);
  const generator = loadFixture('frlg-generator-local-fixes-reference.zip');
  const generatorSource = path.join(directory, '冻结生成输入'); copySource(generator, generatorSource);
  const scriptPackage = process.env.FRLG_SCRIPT_PACKAGE || path.resolve(root, '../auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip');
  assert.equal(sha256(scriptPackage), generator.reference.package_sha256, 'Frozen real user package, including all 1154 labels');
  const { unpackArchive } = require('../electron/script-repository.cjs');
  const installed = unpackArchive(fs.readFileSync(scriptPackage));
  for (const [name, bytes] of Object.entries(installed.files)) {
    const file = path.join(scripts, installed.manifest.installFolder, name); fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, bytes);
  }
  const tidFixture = loadFixture('bdsp-tid-host-reference.zip').reference.cases[0];
  const staticFixture = loadFixture('bdsp-static-host-reference.zip').reference.cases[0];
  for (const fixture of [tidFixture, staticFixture]) for (const script of Object.values(fixture.config.scripts)) {
    const file = path.join(scripts, script.path); fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, script.text);
  }
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(AUTO_POKE_|PYTHON|VIRTUAL_ENV$|CONDA|NODE_|ELECTRON_)/i.test(key) && !/^path$/i.test(key)));
  Object.assign(env, { PATH: path.join(process.env.SystemRoot, 'System32'), AUTO_POKE_TEST_DEVICES: '1',
    AUTO_POKE_PYTHON: 'Z:/python-not-installed.exe', PYTHONPATH: '', VIRTUAL_ENV: '',
    APPDATA: path.join(directory, 'appdata'), LOCALAPPDATA: path.join(directory, 'localappdata'),
    RELEASE_TEST_PROFILE: profile, RELEASE_TEST_TRACE: path.join(output, 'process-trace.json') });
  let electron, page;
  const evidence = { scope: 'Shipping executable/main/React/IPC/native services; fixed old-oracle images, synthetic video/audio and mock serial. No real Switch/card/device accuracy claim.',
    original, isolatedDirectory: directory, sourceManifest: auditReport.files, checks: [], modules: [] };
  const launch = async () => {
    electron = await _electron.launch({ executablePath: path.join(application, 'Auto Poke RNG.exe'),
      args: ['--user-data-dir=' + env.RELEASE_TEST_PROFILE, '--disable-gpu'], cwd: directory, env, timeout: 30000 });
    electron.process().stderr.on('data', bytes => fs.appendFileSync(path.join(output, 'electron-stderr.log'), bytes));
    page = await electron.firstWindow();
    page.on('pageerror', error => evidence.rendererErrors = [...(evidence.rendererErrors || []), String(error)]);
    await page.waitForFunction(() => Boolean(window.desktop && document.querySelector('[aria-label^="切换游戏"]')));
    const meta = await electron.evaluate(({ app }) => ({ packaged: app.isPackaged, appPath: app.getAppPath(), userData: app.getPath('userData'), resourcesPath: process.resourcesPath }));
    assert.equal(meta.packaged, true); assert.equal(meta.userData, env.RELEASE_TEST_PROFILE);
    assert.equal(meta.appPath, path.join(application, 'resources/app'));
    await electron.evaluate((_electron, observer) => {
      const appRequire = process.getBuiltinModule('node:module').createRequire(process.resourcesPath + '/app/package.json');
      appRequire(observer);
    }, preload);
    assert.equal(await page.evaluate(() => window.desktop.getMetadata().then(value => value.version)), require('../package.json').version);
    return meta;
  };
  const call = (method, arg) => page.evaluate(({ method, arg }) => {
    const names = method.split('.'); let owner = window.desktop;
    for (const name of names.slice(0, -1)) owner = owner[name];
    return owner[names.at(-1)](arg);
  }, { method, arg });
  const messages = () => electron.evaluate(() => globalThis.releaseTrace.messages);
  const released = async () => {
    const state = await electron.evaluate(async () => {
      const controller = globalThis.releaseClients.find(client => client.role === 'controller');
      const status = await controller.call('controller.status');
      const { owner } = await controller.call('controller.acquire'); await controller.call('controller.release', { owner });
      return status;
    });
    assert.equal(state.report.buttons, 0); assert.equal(state.report.hat, 8);
  };
  const inspectModules = async label => {
    const processes = await electron.evaluate(() => [{ pid: process.pid, role: 'electron' }, ...globalThis.releaseTrace.launches
      .filter(row => row.pid && !row.exited).map(row => ({ pid: row.pid, role: row.args[row.args.indexOf('--role') + 1] }))]);
    const powershell = path.join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe');
    for (const childInfo of processes) {
      assert.ok(Number.isInteger(childInfo.pid));
      const command = `[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${childInfo.pid} -ErrorAction Stop).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`;
      let modules;
      try { modules = JSON.parse(run(powershell, ['-NoProfile', '-Command', command])); }
      catch (error) {
        const ended = await electron.evaluate((_electron, pid) => globalThis.releaseTrace.launches.find(row => row.pid === pid), childInfo.pid);
        if (!ended?.exited) throw error;
        evidence.modules.push({ label, ...childInfo, endedBeforeInspection: true, code: ended.code, signal: ended.signal });
        continue;
      }
      for (const item of modules) {
        assert.doesNotMatch(item.ModuleName, /python/i);
        const name = item.FileName.toLowerCase();
        assert.ok(name.startsWith(application.toLowerCase() + path.sep) || name.startsWith(process.env.SystemRoot.toLowerCase() + path.sep), 'External DLL: ' + item.FileName);
        // msvcp_win.dll is a Windows OS component; the redistributable CRT has
        // numeric version names (msvcp140*, vcruntime140*, concrt140*).
        if (/^(msvcp\d|vcruntime\d|concrt\d|onnxruntime|opencv)/i.test(item.ModuleName)) assert.ok(name.startsWith(application.toLowerCase() + path.sep), 'Runtime DLL must be app-local: ' + name);
      }
      evidence.modules.push({ label, ...childInfo, modules });
    }
  };
  try {
    evidence.metadata = await launch(); evidence.checks.push('packaged startup and isolated profile');
    await call('devices.controller.connect', 'mock');
    await call('devices.video.connect', { deviceId: 'synthetic', backend: 'msmf', width: 640, height: 480, fps: 30 });
    await call('devices.audio.connect', { deviceId: 'synthetic' });
    await until(async () => { const state = await call('devices.getState'); return state.video.status === 'connected' && state.audio.status === 'connected'; }, 'synthetic sources');
    await page.waitForFunction(() => document.querySelector('.live-video')?.naturalWidth === 640);
    const snapshot = await call('devices.video.captureFrame'); assert.match(snapshot.url, /^data:image\/png;base64,/);
    evidence.checks.push('independent controller/video/audio processes, shared-frame preview and PNG');

    const rng = { seed0: '1234567887654321', seed1: '8765432112345678', initialAdvances: 0, maxAdvances: 0, offset: 0, lead: 255,
      target: 'Turtwig', profile: { version: 'BD', tid: 12345, sid: 54321 }, filter: {} };
    const rows = await call('rng.staticGenerate', rng); assert.equal(rows[0].ec, '220345D0'); assert.deepEqual(rows[0].stats, [20, 12, 12, 11, 12, 8]);
    const plans = require('./fixtures/frlg-generator-client-reference.json').cases;
    for (const row of plans) assert.deepEqual(await call('frlgRng.search', row.search.request), row.search);
    evidence.checks.push('BDSP PokeFinder and full FRLG formal/timeline search responses match frozen oracle');

    const ocr = require('./fixtures/ocr/reference.json'), sample = ocr.cases.find(row => row.id === 'layout-ja-light24/reader');
    const encoded = fs.readFileSync(path.join(__dirname, 'fixtures/ocr', ocr.assets[sample.image].file)).toString('base64');
    assert.deepEqual(await page.evaluate(async ({ encoded }) => window.desktop.devices.video.ocr(encoded, 'ja'), { encoded }), sample.result);
    const images = require('./fixtures/image-labels/reference.json'), image = images.cases[0];
    const imageBase64 = fs.readFileSync(path.join(__dirname, 'fixtures/image-labels', images.assets[image.params.imageAsset].file)).toString('base64');
    const label = { ...image.params.label };
    if (label.imageAsset) { label.imageBase64 = fs.readFileSync(path.join(__dirname, 'fixtures/image-labels', images.assets[label.imageAsset].file)).toString('base64'); delete label.imageAsset; }
    const matched = await page.evaluate(({ imageBase64, label }) => window.desktop.devices.video.matchLabel(imageBase64, label), { imageBase64, label });
    assert.deepEqual(matched, image.result);
    evidence.checks.push('real ORT Japanese text/confidence and OpenCV score/coordinates match old golden outputs');

    let offset;
    const ecs = require('./fixtures/ecs-reference.json');
    for (const id of ['int/+/2147483647/1', 'int///-7/3', 'int/%/-7/3', 'help/run/condition', 'help/run/input']) {
      const row = ecs.cases.find(row => row.id === id), text = row.text;
      fs.writeFileSync(path.join(scripts, '兼容 中文.ecs'), text);
      assert.equal((await call('devices.execution.validate', { path: '兼容 中文.ecs', text })).valid, true);
      offset = (await messages()).length;
      await call('devices.execution.start', { path: '兼容 中文.ecs', text });
      await until(async () => (await messages()).slice(offset).some(row => row.message.event === 'script.done'), 'ECS completed: ' + id);
      const trace = (await messages()).slice(offset).map(row => row.message);
      assert.equal(trace.find(row => row.event === 'script.done').status, 'completed');
      assert.deepEqual(trace.filter(row => row.event === 'script.log').map(row => row.message), row.result.output);
      await released();
    }
    const hold = 'B DOWN\nWAIT 60000\nX 50\n'; fs.writeFileSync(path.join(scripts, '停止.ecs'), hold);
    offset = (await messages()).length;
    await call('devices.execution.start', { path: '停止.ecs', text: hold });
    await until(async () => (await messages()).slice(offset).some(row => row.message.event === 'script.progress' && row.message.text === 'WAIT 60000'), 'held B');
    const before = await electron.evaluate(async () => (await globalThis.releaseClients.find(x => x.role === 'controller').call('controller.debug')).history.length);
    await call('devices.execution.stop'); await released();
    const after = await electron.evaluate(async () => (await globalThis.releaseClients.find(x => x.role === 'controller').call('controller.debug')).history);
    for (const packet of after.slice(before)) assert.deepEqual(packet.bytes, [0, 0, 1, 8, 4, 2, 1, 128]);
    evidence.checks.push('ECS int32 wrap/negative arithmetic/Unicode, complete and cancel, no X after stop, neutral report and free lease');

    const utilities = loadFixture('bdsp-utilities-reference.zip').reference;
    const tid = utilities.cases.find(row => row.id === 'tid/edge-0-4');
    evidence.utilityInput = tid.config;
    const preview = await call('automation.tidPreview', { seed: tid.config.seed, frame_threshold: tid.config.frame_threshold });
    assert.deepEqual(preview, tid.expected.result);

    const blink = { ...tidFixture.config.blink, eye: 'data:image/png;base64,' + tidFixture.config.blink.eye, sourceWidth: 640, sourceHeight: 480, name: '成品验证' };
    await call('blink.start', blink);
    await until(async () => (await call('blink.getState')).status === 'capturing', 'blink capturing');
    await call('blink.stop');
    evidence.checks.push('BDSP TID preview and real shared-frame blink capture cancellation');

    for (const [kind, fixture] of [['tid', tidFixture], ['static', staticFixture]]) {
      const state = await call('automation.getState'), config = structuredClone(state.config[kind]);
      Object.assign(config.parameters, kind === 'tid' ? fixture.config.parameters : { target: 'Shaymin', max_advances: 10, fixed_delay: 0,
        blink_name: blink.name, record_shiny: false, shiny_threshold_seconds: 1, starter_automation: false });
      if (kind === 'static') { config.parameters.filters[0].shiny = 255; config.delayConfig.baseline_delay = 0; }
      config.scripts = Object.fromEntries(Object.entries(fixture.config.scripts).map(([key, value]) => [key, value.path]));
      if (kind === 'static') await call('automation.save', { kind, scope: 'config', values: config, expectedId: state.staticGroups.activeId });
      else for (const scope of ['parameters', 'scripts']) await call('automation.save', { kind, scope, values: config[scope] });
      offset = (await messages()).length;
      await call('automation.start', { kind, config, blink, profile: { version: 'BD', tid: 12345, sid: 54321 } });
      await until(async () => {
        const state = await call('automation.getState');
        if (state.state.status === 'failed') throw Error(kind + ': ' + state.state.message);
        return (await messages()).slice(offset).some(row => row.message.event === 'capture' && row.message.stage === 'capturing');
      }, kind + ' capture');
      await inspectModules(kind + '-capture');
      await call('automation.stop'); await released();
      assert.equal((await call('automation.getState')).state.status, 'stopped');
    }
    evidence.checks.push('shipping BDSP TID/static hosts, real PKFRAME1, cancellation and lease release');

    await call('overlay.setMapping', { A: 'F24' });
    await call('overlay.show'); await call('overlay.setActive', true);
    await until(async () => (await call('overlay.getState')).active, 'native keyboard hook started');
    await inspectModules('keyboard');
    await call('overlay.setActive', false); await call('overlay.hide'); await released();
    evidence.checks.push('packaged native keyboard hook start/stop (F24 only; no real key injection)');

    // Actual visible FRLG React search and start buttons, using frozen existing user library.
    await call('devices.video.disconnect');
    await call('devices.video.connect', { deviceId: 'synthetic', backend: 'msmf', width: 1920, height: 1080, fps: 30 });
    await until(async () => (await call('devices.getState')).video.status === 'connected', 'FRLG 1920x1080 source');
    await page.locator('[title="首页"]').click();
    await page.locator('.frlg-save-editor > summary').click();
    await page.getByLabel('火叶存档 SID', { exact: true }).fill('38448');
    await page.getByRole('button', { name: '保存当前存档', exact: true }).click();
    await page.locator('[title="自动流程"]').click();
    await page.getByRole('button', { name: '目标设置', exact: true }).click();
    await page.getByRole('region', { name: '遭遇目标', exact: true }).getByLabel('搜索方法', { exact: true }).selectOption('All Wild Methods');
    await page.getByLabel('野生遭遇地点', { exact: true }).selectOption('Cerulean Cave 1F');
    await page.getByLabel('火叶自动目标宝可梦', { exact: true }).selectOption('Golbat');
    await page.getByRole('button', { name: '搜索并生成方案', exact: true }).click();
    await page.locator('.frlg-recommendation-card').waitFor();
    const content = await page.locator('.frlg-recommendation-card').innerText();
    for (const value of ['7422', '25,296', 'IV 30 / 28 / 31 / 31 / 31 / 30']) assert.ok(content.includes(value), value);
    await page.getByRole('button', { name: '开始运行', exact: true }).click();
    await until(async () => { const state = await call('frlgAutomation.getState'); if (state.status === 'failed') throw Error(state.message); return state.status === 'running'; }, 'generated FRLG ECS');
    await page.getByRole('button', { name: '停止', exact: true }).click();
    await until(async () => (await call('frlgAutomation.getState')).status === 'stopped', 'FRLG stopped'); await released();
    evidence.checks.push('React FRLG search/generate/start/stop using existing Chinese user script library');
    await page.screenshot({ path: path.join(output, 'frlg-packaged.png') });

    // Full generated file contract through the packaged RNG client, with old oracle bytes.
    for (const id of ['wild/formal', 'wild/timeline']) {
      const row = generator.reference.cases.find(row => row.id === id), source = generatorSource;
      const destination = path.join(scripts, id.replace('/', '-') + ' 生成'), calibrationStore = path.join(profile, 'old-compatible.json');
      const params = { request: row.plan.request, options: row.options, source, output: destination, calibrationStore };
      const result = await electron.evaluate(async (_electron, params) => {
        const appRequire = process.getBuiltinModule('node:module').createRequire(process.resourcesPath + '/app/package.json');
        const { FrlgRngClient } = appRequire('./electron/frlg-rng-client.cjs');
        const client = new FrlgRngClient();
        try { await client.call('search', params.request); return await client.call('prepare', params); } finally { await client.close(); }
      }, params);
      const normalize = value => {
        if (typeof value === 'string') return value.replaceAll(source, '<SOURCE>').replaceAll(destination, '<OUTPUT>').replaceAll(calibrationStore, '<STORE>');
        if (Array.isArray(value)) return value.map(normalize);
        return value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)])) : value;
      };
      assert.deepEqual(normalize(result), row.result); compareFiles(generator, destination, row.files, normalize);
    }
    evidence.checks.push('all formal/timeline generated files match old bytes/JSON; no development client loaded');
    await inspectModules('final');
    const saved = (await call('automation.getState')).config;
    const launchTrace = await electron.evaluate(() => globalThis.releaseTrace);
    for (const row of launchTrace.launches) assert.equal(row.program, path.join(application, 'resources/runtime/poke-runtime.exe'));
    for (const row of launchTrace.messages) assert.equal(row.nonProtocol, undefined, JSON.stringify(row));
    const roles = new Set(launchTrace.launches.map(row => row.args[row.args.indexOf('--role') + 1]));
    for (const role of ['video', 'audio', 'controller', 'rng', 'ocr', 'image', 'script', 'blink', 'automation', 'keyboard']) assert.ok(roles.has(role), 'Untested runtime role: ' + role);
    for (const role of ['electron', 'video', 'audio', 'controller', 'rng', 'ocr', 'automation', 'keyboard']) assert.ok(evidence.modules.some(row => row.role === role && row.modules?.length), 'No loaded DLL evidence for ' + role);
    await electron.close(); electron = null;
    evidence.processTrace = path.join(output, 'process-trace.json');
    const savedTrace = JSON.parse(fs.readFileSync(evidence.processTrace));
    for (const child of savedTrace.launches) assert.equal(child.exited, true, 'Child still running when the application quit: ' + child.pid);
    const electronBuiltins = new Set(['electron', 'electron/common', 'electron/main']);
    for (const file of savedTrace.loadedModules) assert.ok(electronBuiltins.has(file) || file === preload || file.toLowerCase().startsWith(application.toLowerCase() + path.sep), 'External JS module ' + file);
    env.RELEASE_TEST_TRACE = path.join(output, 'restart-trace.json');
    await launch(); assert.deepEqual((await call('automation.getState')).config, saved);
    const library = await call('scripts.list'); assert.ok(JSON.stringify(library).includes('兼容 中文'));
    await electron.close(); electron = null;
    evidence.checks.push('configuration and existing/generated scripts retained across packaged restart');
    assert.deepEqual(evidence.rendererErrors || [], []);

    // Missing resources must fail even while the development checkout and its
    // Python/models remain installed. Only our verified temporary copy changes.
    env.RELEASE_TEST_PROFILE = path.join(directory, '缺失资源 负例'); fs.mkdirSync(env.RELEASE_TEST_PROFILE);
    const models = path.join(application, 'resources/runtime/ocr-models'), absentModels = path.join(directory, 'models-held');
    fs.renameSync(models, absentModels);
    try {
      env.RELEASE_TEST_TRACE = path.join(output, 'missing-models-trace.json');
      await launch();
      await assert.rejects(page.evaluate(encoded => window.desktop.devices.video.ocr(encoded, 'ja'), encoded), /缺少 PP-OCRv6/);
      await electron.close(); electron = null;
    } finally { if (electron) { await electron.close(); electron = null; } fs.renameSync(absentModels, models); }
    const runtime = path.join(application, 'resources/runtime/poke-runtime.exe'), absentRuntime = path.join(directory, 'runtime-held.exe');
    fs.renameSync(runtime, absentRuntime);
    try {
      env.RELEASE_TEST_TRACE = path.join(output, 'missing-runtime-trace.json');
      await launch(); await assert.rejects(call('rng.staticGenerate', rng), /运行时尚未构建/);
      await electron.close(); electron = null;
    } finally { if (electron) { await electron.close(); electron = null; } fs.renameSync(absentRuntime, runtime); }
    for (const name of ['missing-models-trace.json', 'missing-runtime-trace.json']) {
      const trace = JSON.parse(fs.readFileSync(path.join(output, name)));
      for (const child of trace.launches) assert.equal(child.program, runtime, 'No development/Python fallback');
    }
    evidence.checks.push('missing packaged models/runtime fail without source-directory or Python fallback');
    evidence.passed = true; json(path.join(output, 'report.json'), evidence);
    console.log(JSON.stringify({ passed: true, output, checks: evidence.checks }, null, 2));
  } catch (error) {
    evidence.error = String(error.stack || error); json(path.join(output, 'report.json'), evidence);
    if (page && !page.isClosed()) await page.screenshot({ path: path.join(output, 'failure.png') }).catch(() => {});
    throw error;
  } finally {
    if (electron) await electron.close().catch(() => {});
    // Retain the isolated failed run for diagnosis; successful evidence is in output.
    if (evidence.passed) fs.rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}
main().catch(error => { console.error(error); process.exitCode = 1; });
