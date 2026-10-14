const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createHash } = require('node:crypto');
const cp = require('node:child_process');
const launches = [], originalSpawn = cp.spawn;
cp.spawn = (executable, args, options) => { launches.push({ executable, args, cwd: options?.cwd }); return originalSpawn(executable, args, options); };
const { ScriptRunner, addSequenceApi } = require('../electron/script-runner.cjs');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { NativeJsonl } = require('./native-jsonl.cjs');
cp.spawn = originalSpawn;
const reference = require('./fixtures/script-host-video-reference.json');
const root = path.resolve(__dirname, '..');
const sha = file => createHash('sha256').update(fs.readFileSync(file)).digest('hex');
const until = async predicate => {
  const end = Date.now() + 15000;
  while (!predicate()) { if (Date.now() > end) throw Error('production script event timeout'); await new Promise(resolve => setTimeout(resolve, 20)); }
};
function normalize(value) {
  if (Array.isArray(value)) return value.map(normalize);
  if (!value || typeof value !== 'object') return value;
  const result = {};
  for (const [key, item] of Object.entries(value)) {
    if (key === 'runId') continue;
    result[key] = key === 'hostTimestamp' ? '<UTC_MS>' : key === 'monotonicNs' ? '<MONOTONIC_NS>'
      : key === 'timestampNs' ? '<FRAME_NS>' : key === 'elapsedMs' ? '<ELAPSED_MS>' : normalize(item);
  }
  return result;
}
const recognition = event => event.event === 'script.log' || event.event === 'script.image-result'
  || (event.event === 'script.diagnostic' && ['ocr.inference.begin', 'ocr.inference.end', 'ecs.output', 'video.frame'].includes(event.kind));

test('production ScriptRunner recognizes fixed frames in an isolated Release and releases input after frame failures', { timeout: 60000 }, async () => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '原生脚本 视频隔离-'));
  const files = ['poke-runtime.exe', 'opencv_world4120.dll', 'onnxruntime.dll', 'onnxruntime_providers_shared.dll', 'ocr-models', 'licenses'];
  for (const file of files) fs.cpSync(path.join(root, 'runtime/bin/Release', file), path.join(directory, file), { recursive: true });
  const previous = Object.fromEntries(['PATH', 'AUTO_POKE_RUNTIME', 'AUTO_POKE_PYTHON', 'AUTO_POKE_OCR_MODELS', 'PYTHONPATH', 'VIRTUAL_ENV'].map(key => [key, process.env[key]]));
  Object.assign(process.env, { PATH: path.join(process.env.SystemRoot, 'System32'), AUTO_POKE_RUNTIME: path.join(directory, 'poke-runtime.exe'),
    AUTO_POKE_PYTHON: path.join(directory, 'python-unavailable.exe'), PYTHONPATH: '', VIRTUAL_ENV: '' });
  delete process.env.AUTO_POKE_OCR_MODELS;
  const controller = addSequenceApi(new RuntimeClient({ role: 'controller', testMode: true }));
  const publisher = new NativeJsonl('script-frame-source', { executable: path.join(root, 'runtime/build/Release/script-frame-source.exe'), args: [] });
  const sessions = []; let runner, video, observer = () => {};
  const events = [];
  const execute = async text => {
    events.length = 0;
    fs.writeFileSync(path.join(directory, '入口.ecs'), text);
    runner = new ScriptRunner({ controller, rootDirectory: directory, getVideo: () => video, emit: event => { events.push(event); observer(event); } });
    await runner.start({ text, path: '入口.ecs', diagnostics: true });
  };
  const checkReleased = async () => {
    const state = await controller.call('controller.status');
    assert.equal(state.report.buttons, 0); assert.equal(state.report.hat, 8);
    const { owner } = await controller.call('controller.acquire');
    await controller.call('controller.release', { owner });
  };
  try {
    await controller.call('controller.connect', { port: 'mock' });
    for (const id of ['ocr/layout-en-light24', 'label/ocr', 'label/valid-method5']) {
      const row = reference.cases.find(item => item.id === id);
      const frame = path.join(directory, 'fixed.png'); fs.copyFileSync(path.join(__dirname, 'fixtures', row.image), frame);
      if (row.labels) {
        fs.mkdirSync(path.join(directory, 'ImgLabel'), { recursive: true });
        for (const [name, data] of Object.entries(row.labels)) fs.writeFileSync(path.join(directory, 'ImgLabel', name + '.IL'), JSON.stringify(data));
      }
      video = await publisher.call('start', { path: frame });
      await execute(row.text + '\nWAIT 60000\nX 1');
      await until(() => events.some(event => event.event === 'script.progress' && event.text === 'WAIT 60000') || events.some(event => event.event === 'script.done'));
      assert.ok(!events.some(event => event.event === 'script.done'), JSON.stringify(events.at(-1)));
      assert.deepEqual(normalize(events.filter(recognition)), row.events.filter(recognition));
      const models = events.find(event => event.kind === 'ocr.model');
      if (models) {
        assert.equal(models.files.length, 3);
        for (const model of models.files) assert.equal(model.sha256, sha(path.join(directory, 'ocr-models', model.name)));
      }
      const probe = cp.spawnSync(path.join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0/powershell.exe'), ['-NoProfile', '-Command',
        `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${runner.current.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
        { windowsHide: true, encoding: 'utf8', timeout: 10000 });
      assert.equal(probe.status, 0, probe.stderr); const modules = JSON.parse(probe.stdout);
      for (const module of modules) {
        assert.doesNotMatch(module.ModuleName, /python/i); assert.doesNotMatch(module.FileName, /\.deps|runtime\\python|auto-poke-rng\\runtime/i);
        if (/^(poke-runtime|opencv|onnxruntime)/i.test(module.ModuleName)) assert.ok(module.FileName.toLowerCase().startsWith(directory.toLowerCase() + path.sep));
      }
      if (id.startsWith('ocr') || id === 'label/ocr') assert.ok(modules.some(module => module.ModuleName.toLowerCase() === 'onnxruntime.dll'));
      await runner.stop(); assert.equal(events.at(-1).status, 'cancelled'); await checkReleased();
      sessions.push({ id, modules, recognitionEqual: true, cancelled: true });
    }
    const row = reference.cases.find(item => item.id === 'frame/hold');
    fs.writeFileSync(path.join(directory, 'ImgLabel', '标签.IL'), JSON.stringify(row.labels['标签']));
    for (const action of ['hold', 'stale', 'stop']) {
      video = await publisher.call('start', { path: path.join(__dirname, 'fixtures', row.image) });
      await execute('A DOWN\nWAIT 1000\n$a=@标签\nX 1');
      await until(() => events.some(event => event.event === 'script.progress' && event.text === 'WAIT 1000') || events.some(event => event.event === 'script.done'));
      assert.ok(!events.some(event => event.event === 'script.done'), JSON.stringify(events.at(-1)));
      await publisher.call(action);
      await runner.current.done;
      assert.equal(events.at(-1).status, 'failed');
      assert.match(events.at(-1).message, action === 'hold' ? /视频帧暂不可用/ : /Video source stopped or frame is stale/);
      assert.ok(!events.some(event => event.kind === 'controller.request' && event.params?.actions?.some(item => item.key === 'X')));
      await checkReleased();
      sessions.push({ id: 'frame/' + action, failed: true, leaseReleased: true });
    }
    const ocrRow = reference.cases.find(item => item.id === 'ocr/layout-en-light24');
    video = await publisher.call('start', { path: path.join(__dirname, 'fixtures', ocrRow.image) });
    const before = (await controller.call('controller.debug')).history.length;
    let stopping;
    observer = event => { if (event.kind === 'ocr.inference.begin') stopping = runner.stop(); };
    await execute(ocrRow.text);
    await until(() => events.some(event => event.event === 'script.done'));
    await stopping;
    assert.ok(stopping, 'cancellation was triggered during real model inference');
    assert.equal(events.at(-1).status, 'cancelled');
    const sent = (await controller.call('controller.debug')).history.slice(before);
    for (const packet of sent) assert.deepEqual(packet.bytes, [0, 0, 1, 8, 4, 2, 1, 128], 'only neutral releases may follow inference cancellation');
    await checkReleased();
    sessions.push({ id: 'cancel-inference', cancelled: true, leaseReleased: true, noLaterInput: true });
    for (const launch of launches) assert.ok([path.join(directory, 'poke-runtime.exe'), path.join(root, 'runtime/build/Release/script-frame-source.exe')].includes(launch.executable), JSON.stringify(launch));
    const report = path.join(root, 'node_modules/.tmp/cpp-migration/script-video-isolation.json');
    fs.mkdirSync(path.dirname(report), { recursive: true });
    fs.writeFileSync(report, JSON.stringify({ scope: 'production ScriptRunner OCR/image matching and frame failure release, mock controller only; no physical device validation', directory, files, sessions, launches, isolatedDirectoryRemovedAfterTest: true }, null, 2));
  } finally {
    await runner?.stop(); await controller.close(); await publisher.close();
    for (const [key, value] of Object.entries(previous)) if (value === undefined) delete process.env[key]; else process.env[key] = value;
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
