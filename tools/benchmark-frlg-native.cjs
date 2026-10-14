// Compare complete old/new JSONL calls on identical frozen inputs, including
// startup in the first sample. Never used by the production application.
const { spawn, execFileSync } = require('node:child_process');
const { createInterface } = require('node:readline');
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const os = require('node:os');
const root = path.resolve(__dirname, '..');
const reference = require('../tests/fixtures/frlg-cpp-planner-reference.json');
execFileSync('git', ['diff', '--quiet', reference.reference_revision, '--',
  'runtime/python/frlg_planner/rng', 'runtime/python/frlg_planner/automation/planner.py',
  'runtime/python/frlg_planner/automation/seed_modes.py'], { cwd: root });
const output = path.join(root, 'node_modules/.tmp/cpp-migration/frlg-performance.json');

async function measure(row, kind) {
  const firstStart = performance.now();
  const command = kind === 'cpp' ? path.join(root, 'runtime/bin/Release/poke-runtime.exe')
    : process.env.AUTO_POKE_REFERENCE_PYTHON || path.join(root, '.deps/script-python/Scripts/python.exe');
  const args = kind === 'cpp' ? ['--role', 'rng'] : ['-X', 'utf8', '-u', path.join(root, 'runtime/python/frlg_rng_host.py')];
  const child = spawn(command, args, { cwd: os.tmpdir(), windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, PYTHONUTF8: '1', PYTHONDONTWRITEBYTECODE: '1' } });
  let pending, stderr = '';
  child.stderr.setEncoding('utf8');child.stderr.on('data', value => { stderr += value; });
  const reader = createInterface({ input: child.stdout });
  reader.on('line', line => { try { const response = JSON.parse(line);if (response.id) pending?.resolve(response); }
    catch (error) { pending?.reject(error); } });
  child.on('error', error => pending?.reject(error));
  child.on('exit', code => pending?.reject(Error(`Host exited (${code}): ${stderr}`)));
  const samples = [];
  try {
    for (let i = 0; i < 3; ++i) {
      const start = i === 0 ? firstStart : performance.now();
      const response = await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(Error('benchmark timed out')), 120000);
        pending = { resolve: value => { clearTimeout(timer);resolve(value); }, reject: error => { clearTimeout(timer);reject(error); } };
        child.stdin.write(JSON.stringify({ version: 1, id: i + 1, method: kind === 'cpp' ? 'frlg.search' : 'search', params: row.input }) + '\n');
      });
      samples.push(performance.now() - start);
      assert.equal(response.ok, true, JSON.stringify(response));
      assert.deepEqual(response.result, row.result, `${kind}: ${row.id}`);
      pending = null;
    }
    assert.equal(stderr, '', 'diagnostic stream must not hide errors');
  } finally { reader.close();child.kill();await new Promise(resolve => child.exitCode !== null ? resolve() : child.once('exit', resolve)); }
  return { milliseconds: samples, coldIncludesProcessStartup: true, exactResult: true };
}

(async () => {
  const report = { timestamp: new Date().toISOString(), platform: os.version(), cpu: os.cpus()[0].model,
    referenceRevision: reference.reference_revision, measurement: 'wall-clock full JSONL response; first cold process then two warm requests', rows: [] };
  for (const id of ['golden/golbat', 'slow/golbat', 'golden/starter']) {
    const fixture = reference.cases.find(row => row.id === id);
    const python = await measure(fixture, 'python');
    const cpp = await measure(fixture, 'cpp');
    report.rows.push({ id, python, cpp });
    console.log(`${id}: Python ${python.milliseconds.map(x => x.toFixed(3)).join('/')} ms; C++ ${cpp.milliseconds.map(x => x.toFixed(3)).join('/')} ms; complete result equal`);
  }
  const directory = path.join(root, 'runtime/bin/Release');
  report.nativeSubsetFiles = fs.readdirSync(directory, { recursive: true }).filter(name => fs.statSync(path.join(directory, name)).isFile()).map(name => ({ name, bytes: fs.statSync(path.join(directory, name)).size }));
  report.nativeSubsetBytes = report.nativeSubsetFiles.reduce((sum, file) => sum + file.bytes, 0);
  fs.mkdirSync(path.dirname(output), { recursive: true });
  fs.writeFileSync(output, JSON.stringify(report, null, 2) + '\n');
  console.log(output);
})().catch(error => { console.error(error);process.exitCode = 1; });
