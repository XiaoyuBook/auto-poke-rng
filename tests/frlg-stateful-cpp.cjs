const { test } = require('node:test');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const path = require('node:path');

const executable = process.env.AUTO_POKE_RUNTIME || path.resolve(__dirname, '../runtime/bin/Release/poke-runtime.exe');
const project = path.resolve(__dirname, 'fixtures/frlg-script-tables/project');

function runNativeScript(text) {
  const child = spawn(executable, ['--role', 'script', '--run', '--parent-pid', String(process.pid)], {
    windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, OPENCV_LOG_LEVEL: 'ERROR' },
  });
  const events = [], requests = [];
  let buffer = '', stderr = '';
  let resolveDone, rejectDone;
  const done = new Promise((resolve, reject) => { resolveDone = resolve; rejectDone = reject; });
  const timer = setTimeout(() => { child.kill(); rejectDone(new Error('native stateful script timeout')); }, 15000);
  child.stdout.setEncoding('utf8');
  child.stderr.setEncoding('utf8');
  child.stderr.on('data', chunk => { stderr += chunk; });
  child.stdout.on('data', chunk => {
    buffer += chunk;
    let end;
    while ((end = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, end); buffer = buffer.slice(end + 1);
      const message = JSON.parse(line);
      if (message.event) {
        events.push(message);
        if (message.event === 'runtime.ready') {
          child.stdin.write(JSON.stringify({
            text, name: 'stateful-probe.rng', scriptDir: project, rootDirectory: project,
          }) + '\n');
        }
        if (message.event === 'request') {
          requests.push(message);
          child.stdin.write(JSON.stringify({ id: message.id, result: { owner: 'stateful-test' } }) + '\n');
        }
        if (message.event === 'script.done') {
          clearTimeout(timer); resolveDone({ events, requests, stderr }); child.stdin.end();
        }
      }
    }
  });
  child.once('error', error => { clearTimeout(timer); rejectDone(error); });
  child.once('exit', code => {
    if (code && !events.some(event => event.event === 'script.done')) {
      clearTimeout(timer); rejectDone(new Error(`native stateful script exited ${code}: ${stderr}`));
    }
  });
  return done;
}

test('native script host executes stateful FRLG EXTERN callbacks through JSONL lifecycle', async () => {
  const text = [
    'EXTERN FUNC 投票设置配置($a: INT, $b: INT, $c: INT, $d: INT, $e: INT, $f: INT, $g: INT, $h: INT, $i: INT, $j: INT, $k: INT): INT FROM "python:frlg_stateful"',
    '$v = 投票设置配置(2, 5, 0, 1, 0, 2, 1, 2, 5, 4, 3)',
    'PRINT $v',
  ].join('\n');
  const result = await runNativeScript(text);
  const done = result.events.find(event => event.event === 'script.done');
  assert.equal(done.status, 'completed', done.message);
  assert.ok(result.events.some(event => event.event === 'script.started'));
  assert.ok(result.events.some(event => event.event === 'script.log' && event.message.trim() === '1'));
  assert.equal(result.requests.filter(request => request.method === 'script.acquire').length, 1);
  assert.equal(result.stderr, '');
});
