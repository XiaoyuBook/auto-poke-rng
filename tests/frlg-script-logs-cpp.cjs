const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { NativeJsonl } = require('./native-jsonl.cjs');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { ScriptRunner, addSequenceApi } = require('../electron/script-runner.cjs');
const reference = require('./fixtures/frlg-script-logs-reference.json');

function normalize(events) {
  return events.map(({ runId, ...event }) => {
    if ('hostTimestamp' in event) {
      assert.ok(Number.isSafeInteger(event.hostTimestamp) && event.hostTimestamp > 0);
      event.hostTimestamp = '<UTC_MS>';
    }
    if ('monotonicNs' in event) {
      assert.match(event.monotonicNs, /^[0-9]+$/);
      assert.ok(BigInt(event.monotonicNs) > 0n);
      event.monotonicNs = '<MONOTONIC_NS>';
    }
    return event;
  });
}

test('native log policy preserves ordered frozen diagnostics and round evidence', async t => {
  const client = new NativeJsonl('script');
  try {
    for (const row of reference.cases) await t.test(row.id, async () => {
      assert.deepEqual(normalize(await client.call('script.logs', { config: row.config, messages: row.messages })), row.events);
    });
    assert.equal(client.stderr, '');
  } finally { await client.close(); }
});

test('production ScriptRunner delivers original plain, compact and full logs and releases its lease', async t => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '日志 原生回放-'));
  const previous = process.env.AUTO_POKE_PYTHON;
  process.env.AUTO_POKE_PYTHON = path.join(directory, 'python-unavailable.exe');
  const controller = addSequenceApi(new RuntimeClient({ role: 'controller', testMode: true }));
  let runner;
  try {
    await controller.call('controller.connect', { port: 'mock' });
    for (const row of reference.scripts) await t.test(row.id, async () => {
      fs.writeFileSync(path.join(directory, '日志.ecs'), row.config.text);
      const events = [];
      let complete;
      const done = new Promise(resolve => { complete = resolve; });
      runner = new ScriptRunner({ controller, rootDirectory: directory, emit: event => {
        events.push(event); if (event.event === 'script.done') complete(event);
      } });
      const timer = setTimeout(() => { void runner.stop('log replay timed out'); }, 10000);
      try {
        await runner.start({ text: row.config.text, path: '日志.ecs', diagnostics: true });
        const result = await done;
        assert.equal(result.status, 'completed', result.message);
        const logEvents = events.filter(event => event.event === 'script.round' || event.event === 'script.log'
          || (event.event === 'script.diagnostic' && event.kind === 'ecs.output'));
        assert.deepEqual(normalize(logEvents), row.events);
        assert.equal(events.filter(event => event.event === 'script.started').length, 1);
        const state = await controller.call('controller.status');
        assert.equal(state.report.buttons, 0); assert.equal(state.report.hat, 8);
        const { owner } = await controller.call('controller.acquire');
        assert.equal(typeof owner, 'string', 'a new owner can acquire the released lease');
        await controller.call('controller.release', { owner });
      } finally { clearTimeout(timer); await runner.stop(); }
    });
  } finally {
    await runner?.stop(); await controller.close();
    if (previous === undefined) delete process.env.AUTO_POKE_PYTHON; else process.env.AUTO_POKE_PYTHON = previous;
    fs.rmSync(directory, { recursive: true, force: true });
  }
});
