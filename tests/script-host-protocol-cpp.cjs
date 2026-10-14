const { test } = require('node:test');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { NativeJsonl } = require('./native-jsonl.cjs');
const reference = require('./fixtures/script-host-protocol-reference.json');

async function replay(row, directory) {
  const child = spawn(path.resolve(__dirname, '../runtime/bin/Release/poke-runtime.exe'), ['--role', 'script', '--run', '--parent-pid', String(process.pid)],
    { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, OPENCV_LOG_LEVEL: 'ERROR', AUTO_POKE_PYTHON: 'Z:/no-python/python.exe' } });
  const events = []; let buffer = '', stderr = '';
  child.stderr.on('data', data => { stderr += data.toString('utf8'); });
  child.stdout.setEncoding('utf8');
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => { child.kill(); reject(Error(row.id + ': host timeout')); }, 10000);
    const fail = error => { clearTimeout(timer); child.kill(); reject(error); };
    child.on('error', fail); child.stdin.on('error', fail);
    child.once('exit', code => {
      clearTimeout(timer);
      if (code || !events.some(event => event.event === 'script.done')) reject(Error(`${row.id}: exit ${code}: ${stderr}`)); else resolve();
    });
    child.stdout.on('data', data => {
      buffer += data; let end;
      while ((end = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, end); buffer = buffer.slice(end + 1);
        let message; try { message = JSON.parse(line); } catch (error) { fail(error); return; }
        if (message.event === 'runtime.ready') {
          assert.equal(message.role, 'script'); assert.equal(message.protocol, 1);
          child.stdin.write(JSON.stringify({ text: row.text, name: '入口.ecs', scriptDir: directory, rootDirectory: directory, video: row.video || {}, audio: row.audio || null, diagnostics: row.diagnostics || false }) + '\n');
          continue;
        }
        events.push(message);
        if (message.event === 'script.done') { if (!child.stdin.writableEnded) child.stdin.end(); }
        if (message.event === 'request') {
          if (message.method === row.stop_method) {
            if (row.eof) child.stdin.end(); else child.stdin.write('{"command":"stop"}\n');
          } else child.stdin.write(JSON.stringify({ id: message.id, ...(message.method === row.error_method ? { error: '模拟设备断开' } : { result: { owner: 'test-owner' } }) }) + '\n');
        }
      }
    });
  });
  assert.equal(stderr, '');
  for (const event of events) {
    if (event.kind === 'script.preflight') {
      assert.ok(event.runtimeFiles.some(file => file.source === 'poke-runtime.exe'));
      for (const file of event.runtimeFiles) {
        assert.ok(!file.source.includes('..') && !path.isAbsolute(file.source) && !/\.py[co]?$/i.test(file.source));
        assert.equal(file.sha256, crypto.createHash('sha256').update(fs.readFileSync(path.resolve(__dirname, '../runtime/bin/Release', file.source))).digest('hex'));
      }
      event.runtimeFiles = '<RUNTIME_FILES>';
    }
    if ('hostTimestamp' in event) { assert.ok(Number.isSafeInteger(event.hostTimestamp) && event.hostTimestamp > 0); event.hostTimestamp = '<UTC_MS>'; }
    if ('monotonicNs' in event) { assert.match(event.monotonicNs, /^[0-9]+$/); assert.ok(BigInt(event.monotonicNs) > 0n); event.monotonicNs = '<MONOTONIC_NS>'; }
    if ('elapsedMs' in event) { assert.ok(Number.isFinite(event.elapsedMs) && event.elapsedMs >= 0); event.elapsedMs = '<ELAPSED_MS>'; }
  }
  return events;
}

test('native host preserves frozen preflight, terminal diagnostics, requests and cancellation', async t => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '宿主协议 中文-'));
  try { for (const row of reference.cases) await t.test(row.id, async () => assert.deepEqual(await replay(row, directory), row.events)); }
  finally { fs.rmSync(directory, { recursive: true, force: true }); }
});

test('native phase diagnostics preserve fixed-clock marker order, interruption and wait thresholds', async t => {
  const client = new NativeJsonl('script');
  try { for (const row of reference.phases) await t.test(row.id, async () => assert.deepEqual(await client.call('script.phases', row), row.events)); }
  finally { await client.close(); }
});
