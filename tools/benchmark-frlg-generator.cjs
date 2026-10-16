// Development-only frozen Python oracle; never part of the production runtime.
const { spawn, execFileSync } = require('node:child_process');
const { createInterface } = require('node:readline');
const { unzipSync } = require('fflate');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const assert = require('node:assert/strict');
const { loadFixture, copySource, compareFiles } = require('../tests/frlg-generator-fixture.cjs');
const root = path.resolve(__dirname, '..');
const fixture = loadFixture('frlg-generator-local-fixes-reference.zip');
const reference = require('../tests/fixtures/frlg-generator-client-local-fixes-reference.json');
const directory = fs.mkdtempSync(path.join(os.tmpdir(), '生成性能 对照-'));

async function measure(row, kind) {
  const base = path.join(directory, kind, row.id);
  const source = path.join(base, 'source'), calibrationStore = path.join(base, 'store.json');
  copySource(fixture, source);
  const started = performance.now();
  const executable = kind === 'cpp' ? path.join(root, 'runtime/bin/Release/poke-runtime.exe')
    : process.env.AUTO_POKE_REFERENCE_PYTHON || path.join(root, '.deps/script-python/Scripts/python.exe');
  const args = kind === 'cpp' ? ['--role', 'rng'] : ['-X', 'utf8', '-u', path.join(directory, 'reference/runtime/python/frlg_rng_host.py')];
  const child = spawn(executable, args, { cwd: directory, windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, AUTO_POKE_FRLG_DATA: path.join(base, 'data'), FRLG_AUTO_RNG_ROOT: '', PYTHONDONTWRITEBYTECODE: '1' } });
  let pending, counter = 0, stderr = '';
  child.stderr.on('data', data => { stderr += data.toString('utf8'); });
  child.on('error', error => pending?.reject(error));
  child.on('exit', code => pending?.reject(Error(`Host exited (${code}): ${stderr}`)));
  const reader = createInterface({ input: child.stdout });
  reader.on('line', line => { try { const result = JSON.parse(line); if (result.id) pending?.resolve(result); } catch (error) { pending?.reject(error); } });
  const call = (method, params) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(Error('Generator benchmark timed out')), 120000);
    pending = { resolve: response => { clearTimeout(timer); response.ok ? resolve(response.result) : reject(Error(JSON.stringify(response.error))); },
      reject: error => { clearTimeout(timer); reject(error); } };
    child.stdin.write(JSON.stringify({ version: 1, id: ++counter, method: (kind === 'cpp' ? 'frlg.' : '') + method, params }) + '\n');
  });
  const milliseconds = [];
  try {
    const plan = await call('search', row.plan.request);
    assert.deepEqual(plan, reference.cases.find(item => item.id === row.id).search);
    for (let index = 0; index < 6; ++index) {
      const output = path.join(base, 'output-' + index);
      const normalize = value => {
        if (typeof value === 'string') return value.replaceAll(source, '<SOURCE>').replaceAll(output, '<OUTPUT>').replaceAll(calibrationStore, '<STORE>');
        if (Array.isArray(value)) return value.map(normalize);
        if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)]));
        return value;
      };
      const start = index === 0 ? started : performance.now();
      const result = await call('prepare', { request: row.plan.request, ...(kind === 'cpp' ? { nativePlan: plan } : {}),
        source, output, calibrationStore, options: row.options });
      milliseconds.push(performance.now() - start);
      assert.deepEqual(normalize(result), row.result);
      compareFiles(fixture, output, row.files, normalize);
    }
    return { milliseconds, exactResultsAndFiles: true };
  } finally {
    pending = null; reader.close(); child.kill();
    if (child.exitCode === null) await new Promise(resolve => child.once('exit', resolve));
  }
}

(async () => {
  try {
    const archive = unzipSync(execFileSync('git', ['archive', '--format=zip', reference.reference_revision, 'runtime/python'], { cwd: root, maxBuffer: 64 * 1024 * 1024 }));
    for (const [name, bytes] of Object.entries(archive)) {
      const file = path.join(directory, 'reference', name);
      if (name.endsWith('/')) fs.mkdirSync(file, { recursive: true });
      else { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, bytes); }
    }
    const report = { timestamp: new Date().toISOString(), platform: os.version(), cpu: os.cpus()[0].model,
      referenceRevision: reference.reference_revision, measurement: 'Full JSONL wall time; first sample includes process start + direct search + prepare, next five are warm prepare calls; full files verified outside timing', rows: [] };
    for (const id of ['wild/formal', 'wild/timeline']) {
      const row = fixture.reference.cases.find(item => item.id === id);
      const python = await measure(row, 'python'), cpp = await measure(row, 'cpp');
      report.rows.push({ id, python, cpp });
      console.log(`${id}: Python ${python.milliseconds.map(value => value.toFixed(3)).join('/')} ms; C++ ${cpp.milliseconds.map(value => value.toFixed(3)).join('/')} ms`);
    }
    const release = path.join(root, 'runtime/bin/Release');
    report.nativeSubsetFiles = ['poke-runtime.exe', 'opencv_world4120.dll',
      ...fs.readdirSync(path.join(release, 'frlg'), { recursive: true }).map(name => path.join('frlg', name))]
      .filter(name => fs.statSync(path.join(release, name)).isFile()).map(name => ({ name, bytes: fs.statSync(path.join(release, name)).size }));
    report.nativeSubsetBytes = report.nativeSubsetFiles.reduce((total, item) => total + item.bytes, 0);
    report.scope = 'FRLG planning and project generation native subset, not the final Electron distribution';
    const output = path.join(root, 'node_modules/.tmp/cpp-migration/frlg-generator-performance.json');
    fs.mkdirSync(path.dirname(output), { recursive: true }); fs.writeFileSync(output, JSON.stringify(report, null, 2) + '\n');
    console.log(output);
  } finally { fs.rmSync(directory, { recursive: true, force: true }); }
})().catch(error => { console.error(error); process.exitCode = 1; });
