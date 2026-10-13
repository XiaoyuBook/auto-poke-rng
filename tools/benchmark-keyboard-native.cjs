const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawn, execFileSync} = require('node:child_process');
const root = path.resolve(__dirname, '..');
const reference = '3f2916c806a031de94b1380cac6dbbd9747fb6c1';
const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'keyboard-oracle-'));
const script = path.join(directory, 'keyboard_host.py');
fs.writeFileSync(script, execFileSync('git', ['show', `${reference}:runtime/python/keyboard_host.py`], {cwd:root}));
async function measure(native) {
  const executable = native ? path.join(root, 'runtime/bin/Release/poke-runtime.exe') : path.join(root, '.deps/script-python/Scripts/python.exe');
  const start = performance.now();
  const child = spawn(executable, native ? ['--role', 'keyboard'] : ['-u', script], {windowsHide:true, stdio:['pipe', 'pipe', 'pipe'], env:{...process.env, PYTHONUTF8:'1'}});
  let buffer = '', stderr = '', readyMs, stopped = false;
  const timer = setTimeout(() => child.kill(), 10000);
  child.stderr.on('data', data => { stderr += data; });
  child.stdout.on('data', data => {
    buffer += data;
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const value = JSON.parse(buffer.slice(0, newline)); buffer = buffer.slice(newline + 1);
      if (value.event === 'ready') {
        readyMs = performance.now() - start;
        child.stdin.end(JSON.stringify(native ? {version:1, id:2, method:'keyboard.stop', params:{}} : {command:'stop'}) + '\n');
      }
      if (value.event === 'stopped') stopped = true;
    }
  });
  child.stdin.write(JSON.stringify(native ? {version:1, id:1, method:'keyboard.start', params:{keys:[135], enabled:false}} : {command:'start', keys:[135], enabled:false}) + '\n');
  await new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', code => { clearTimeout(timer); code === 0 ? resolve() : reject(Error(`Keyboard exited ${code}: ${stderr}`)); });
  });
  assert.ok(Number.isFinite(readyMs)); assert.equal(stopped, true); assert.equal(stderr, '');
  return {hookReadyMs:readyMs, fullLifecycleMs:performance.now() - start};
}
(async () => {
  try {
    const python = [], cpp = [];
    // Each sample starts a fresh process. OS file cache is not forcibly cleared.
    for (let i = 0; i < 3; ++i) { python.push(await measure(false)); cpp.push(await measure(true)); }
    const files = Object.fromEntries(['poke-runtime.exe', 'opencv_world4120.dll'].map(name => [name, fs.statSync(path.join(root, 'runtime/bin/Release', name)).size]));
    const report = {reference, cpu:os.cpus()[0].model, input:{keys:[135], enabled:false}, python, cpp, files,
      scope:'Fresh-process ready and graceful stop; not physical input latency. First run then warm OS cache; not forced cold cache.'};
    const output = path.join(root, 'node_modules/.tmp/cpp-migration/keyboard-performance.json');
    fs.mkdirSync(path.dirname(output), {recursive:true}); fs.writeFileSync(output, JSON.stringify(report, null, 2) + '\n');
    console.log(JSON.stringify(report, null, 2));
  } finally { fs.rmSync(directory, {recursive:true, force:true}); }
})().catch(error => {console.error(error); process.exitCode = 1;});
