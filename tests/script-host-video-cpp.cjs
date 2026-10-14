const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createHash } = require('node:crypto');
const { spawn } = require('node:child_process');
const { NativeJsonl } = require('./native-jsonl.cjs');
const reference = require('./fixtures/script-host-video-reference.json');
const runtime = path.resolve(__dirname, '../runtime/bin/Release');
const sha = bytes => createHash('sha256').update(bytes).digest('hex');

function normalize(value) {
  if (Array.isArray(value)) return value.map(normalize);
  if (!value || typeof value !== 'object') return value;
  return Object.fromEntries(Object.entries(value).map(([key, item]) => {
    if (key === 'hostTimestamp') { assert.ok(Number.isSafeInteger(item) && item > 0); return [key, '<UTC_MS>']; }
    if (key === 'timestampNs' || key === 'monotonicNs') { assert.match(item, /^[0-9]+$/); assert.ok(BigInt(item) > 0n); return [key, key === 'timestampNs' ? '<FRAME_NS>' : '<MONOTONIC_NS>']; }
    if (key === 'elapsedMs') { assert.ok(Number.isFinite(item) && item >= 0); return [key, '<ELAPSED_MS>']; }
    if (key === 'runtimeFiles') {
      assert.ok(item.some(file => file.source === 'poke-runtime.exe'));
      for (const file of item) { assert.ok(!file.source.includes('..') && !path.isAbsolute(file.source)); assert.equal(file.sha256, sha(fs.readFileSync(path.join(runtime, file.source)))); }
      return [key, '<RUNTIME_FILES>'];
    }
    return [key, normalize(item)];
  }));
}

async function replay(row, scripts, video, publisher) {
  const child = spawn(path.join(runtime, 'poke-runtime.exe'), ['--role', 'script', '--run', '--parent-pid', String(process.pid)], {
    windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, OPENCV_LOG_LEVEL: 'ERROR', AUTO_POKE_PYTHON: 'Z:/python-missing.exe', AUTO_POKE_OCR_MODELS: path.resolve(__dirname, '../.deps/ocr-models') },
  });
  let buffer = '', stderr = ''; const events = [], progress = [];
  child.stdout.setEncoding('utf8'); child.stderr.setEncoding('utf8');
  child.stderr.on('data', data => { stderr += data; });
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => { child.kill(); reject(Error(row.id + ': timeout')); }, 25000);
    const fail = error => { clearTimeout(timer); child.kill(); reject(error); };
    child.on('error', fail); child.stdin.on('error', fail);
    child.once('exit', code => { clearTimeout(timer); if (code || events.at(-1)?.event !== 'script.done') reject(Error(`${row.id}: exit ${code}: ${stderr}`)); else resolve(); });
    child.stdout.on('data', data => {
      buffer += data; let end;
      while ((end = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, end); buffer = buffer.slice(end + 1);
        let event; try { event = JSON.parse(line); } catch (error) { fail(error); return; }
        if (event.event === 'runtime.ready') {
          child.stdin.write(JSON.stringify({ text: row.text, name: '入口.ecs', rootDirectory: scripts, scriptDir: scripts, video, diagnostics: true }) + '\n');
          continue;
        }
        if (event.event === 'script.progress') { progress.push(event); continue; }
        if (event.event === 'script.done') { if (progress.length) events.push(progress.at(-1)); events.push(event); child.stdin.end(); continue; }
        events.push(event);
        if (event.event === 'request') void (async () => {
          if (event.id === row.before_request) await publisher.call(row.frame_action);
          child.stdin.write(JSON.stringify({ id: event.id, result: {} }) + '\n');
        })().catch(fail);
      }
    });
  });
  assert.equal(stderr, '');
  return normalize(events);
}

test('script host preserves real OCR, label scores, diagnostics and frame failure control boundaries', async t => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '脚本图像 中文-'));
  try {
    for (const row of reference.cases) await t.test(row.id, async () => {
      const scripts = path.join(directory, row.id); fs.mkdirSync(scripts, { recursive: true });
      if (row.labels) {
        fs.mkdirSync(path.join(scripts, 'ImgLabel'));
        for (const [name, label] of Object.entries(row.labels)) fs.writeFileSync(path.join(scripts, 'ImgLabel', name + '.IL'), JSON.stringify(label));
      }
      const image = path.join(__dirname, 'fixtures', row.image);
      assert.equal(sha(fs.readFileSync(image)), row.image_sha256);
      const publisher = new NativeJsonl('script-frame-source', { executable: path.resolve(__dirname, '../runtime/build/Release/script-frame-source.exe'), args: [] });
      try {
        const video = await publisher.call('start', { path: image });
        assert.deepEqual(await replay(row, scripts, video, publisher), row.events);
        assert.equal(publisher.stderr, '');
      } finally { await publisher.close(); }
    });
  } finally { fs.rmSync(directory, { recursive: true, force: true }); }
});
