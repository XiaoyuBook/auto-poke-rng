// Development-only verification. Never imported by Electron or packaged runtime.
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const root = path.resolve(__dirname, '..');
const python = process.env.AUTO_POKE_REFERENCE_PYTHON || path.join(root, '.deps/script-python/Scripts/python.exe');
const node = process.execPath;
const pythonRun = (...args) => [python, ['-X', 'utf8', ...args]];
const nodeRun = (...args) => [node, args];
const suites = {
  fingerprints: [nodeRun('tools/vendor-frlg-runtime.mjs', '--check'), nodeRun('tools/vendor-project-xs.mjs', '--check'), nodeRun('tools/snapshot-bdsp-automation.mjs', '--check')],
  compute: [nodeRun('--test', '--test-concurrency=1', 'tests/pokefinder-native.cjs', 'tests/pokefinder-iv.cjs', 'tests/rng-client-regressions.cjs', 'tests/frlg-rng-host.cjs', 'tests/frlg-compute.cjs')],
  scripts: [nodeRun('--test', '--test-concurrency=1', 'tests/frlg-execution.cjs', 'tests/frlg-execution-python.cjs')],
  recognition: [pythonRun('-m', 'unittest', 'discover', '-s', 'runtime/tests', '-p', 'test_*.py')],
  automation: [nodeRun('tools/test-automation.cjs', '--reference'), nodeRun('tools/test-automation.cjs'), nodeRun('tools/test-automation-adapters.cjs')],
  devices: [['powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'tools/test-runtime.ps1']]],
  frontend: [nodeRun('node_modules/vitest/vitest.mjs', 'run', '--maxWorkers=1')],
  performance: [pythonRun('tests/frlg-compute-cases.py', '--benchmark'), pythonRun('tools/profile-frlg-planner.py', '--timing-only', '--repeat', '3'), pythonRun('tools/profile-frlg-planner.py', '--timing-only', '--min-advances', '0', '--max-advances', '10000', '--repeat', '3')],
};
const selected = process.argv.slice(2);
if (selected.includes('--list')) { console.log(Object.keys(suites).join('\n')); process.exit(0); }
for (const name of selected) if (!suites[name]) throw new Error(`Unknown baseline suite: ${name}`);
const output = path.join(root, 'node_modules/.tmp/cpp-migration/baseline');
fs.mkdirSync(output, { recursive: true });
let failed = false;
for (const name of selected.length ? selected : Object.keys(suites)) {
  const report = { suite: name, timestamp: new Date().toISOString(), node: process.version,
    revision: spawnSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).stdout.trim(),
    referenceSha256: crypto.createHash('sha256').update(fs.readFileSync(path.join(root, 'tests/fixtures/frlg-compute-reference.json'))).digest('hex'), runs: [] };
  for (const [command, args] of suites[name]) {
    console.log(`[${name}] ${command} ${args.join(' ')}`);
    const start = performance.now();
    const run = spawnSync(command, args, { cwd: root, windowsHide: true, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024, timeout: 600000,
      env: { ...process.env, PYTHONUTF8: '1', PYTHONDONTWRITEBYTECODE: '1' } });
    report.runs.push({ command, args, status: run.status, signal: run.signal, seconds: (performance.now() - start) / 1000,
      stdout: run.stdout, stderr: run.stderr, error: run.error?.message });
    fs.writeFileSync(path.join(output, `${name}.json`), JSON.stringify(report, null, 2) + '\n');
    console.log(`  exit=${run.status}, ${report.runs.at(-1).seconds.toFixed(3)}s; ${path.relative(root, path.join(output, `${name}.json`))}`);
    failed ||= run.status !== 0;
  }
}
process.exitCode = failed ? 1 : 0;
