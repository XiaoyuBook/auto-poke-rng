// Development-only oracle. Production contains neither this extraction nor Python.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawn, execFileSync} = require('node:child_process');
const {unzipSync} = require('fflate');
const root = path.resolve(__dirname, '..');
const reference = '3f2916c806a031de94b1380cac6dbbd9747fb6c1';
const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'ecs-compiler-oracle-'));
const zip = execFileSync('git', ['archive', '--format=zip', reference, 'runtime/python'], {cwd:root, maxBuffer:64 * 1024 * 1024});
for (const [name, bytes] of Object.entries(unzipSync(zip))) {
  if (name.endsWith('/')) continue;
  const filename = path.resolve(directory, name);
  assert.ok(filename.startsWith(directory + path.sep));
  fs.mkdirSync(path.dirname(filename), {recursive:true}); fs.writeFileSync(filename, bytes);
}
const scriptDir = path.join(directory, '输入 中文'); fs.mkdirSync(scriptDir);
const inputs = [
  {id:'small', text:'$a=1\nFOR 5\n$a+=1\nNEXT\nRETURN $a'},
  {id:'many-statements', text:Array.from({length:2500}, (_, i) => `$v${i}=${i}`).join('\n')},
  {id:'diagnostic', text:'# first line\nWAIT true'},
];
async function measure(native, input) {
  const start = performance.now();
  const executable = path.join(root, native ? 'runtime/bin/Release/poke-runtime.exe' : '.deps/script-python/Scripts/python.exe');
  const child = spawn(executable, native ? ['--role', 'script'] : ['-u', path.join(directory, 'runtime/python/script_host.py')],
    {windowsHide:true, stdio:['pipe', 'pipe', 'pipe'], env:{...process.env, PYTHONUTF8:'1', PYTHONDONTWRITEBYTECODE:'1'}});
  let buffer = '', stderr = '', response, responseMs;
  const timer = setTimeout(() => child.kill(), 15000);
  child.stderr.on('data', data => {stderr += data;});
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', data => {
    buffer += data; let end;
    while ((end = buffer.indexOf('\n')) >= 0) {
      const message = JSON.parse(buffer.slice(0, end)); buffer = buffer.slice(end + 1);
      if (native ? message.id === 1 && message.ok : message.event === 'script.validation') {
        response = native ? message.result : message; responseMs = performance.now() - start;
      }
    }
  });
  const config = {text:input.text, name:'入口.ecs', scriptDir, rootDirectory:scriptDir};
  child.stdin.end(JSON.stringify(native ? {version:1, id:1, method:'script.validate', params:config} : {command:'validate', ...config}) + '\n');
  await new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', code => {clearTimeout(timer); code === 0 ? resolve() : reject(Error(`Compiler exited ${code}: ${stderr}`));});
  });
  assert.ok(response); assert.equal(stderr, '');
  return {response, responseMs, lifecycleMs:performance.now() - start};
}
(async () => {
  try {
    const measurements = [];
    for (const input of inputs) {
      const python = [], cpp = [];
      for (let i = 0; i < 3; ++i) {
        const a = await measure(false, input), b = await measure(true, input);
        assert.deepEqual(b.response, a.response);
        python.push(a); cpp.push(b);
      }
      measurements.push({...input, python, cpp});
    }
    const files = Object.fromEntries(['poke-runtime.exe', 'opencv_world4120.dll'].map(name => [name, fs.statSync(path.join(root, 'runtime/bin/Release', name)).size]));
    const report = {reference, cpu:os.cpus()[0].model, measurements, files,
      scope:'Production compiler request/response and full process lifecycle, fresh process each sample, OS cache not flushed; not script execution.'};
    const output = path.join(root, 'node_modules/.tmp/cpp-migration/ecs-compiler-performance.json');
    fs.mkdirSync(path.dirname(output), {recursive:true}); fs.writeFileSync(output, JSON.stringify(report, null, 2) + '\n');
    console.log(JSON.stringify({files, measurements:measurements.map(({id, python, cpp}) => ({id, python, cpp}))}, null, 2));
  } finally {fs.rmSync(directory, {recursive:true, force:true});}
})().catch(error => {console.error(error); process.exitCode = 1;});
