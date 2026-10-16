const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { ScriptRunner, addSequenceApi } = require('../electron/script-runner.cjs');
const { bdspActions } = require('../electron/bdsp-controller-actions.cjs');

// Compare the former ScriptRunner entry with the resident sequence entry, using
// the production native controller in mock mode. Keep every real-time wait and
// the controller's 30ms report pacing; no serial port or game is touched.
const scripts = {
  reverse_page: 'RIGHT 100\nWAIT 2000\n',
  exit_zoom: 'WAIT 2000\nHOME DOWN\nWAIT 100\nHOME UP\nWAIT 50\nHOME DOWN\nWAIT 100\nHOME UP\nWAIT 1000\n',
  record_shiny: 'CAPTURE 5000\n',
};
const median = values => values.toSorted((a, b) => a - b)[Math.floor(values.length / 2)];

async function main() {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'bdsp-fixed-actions-'));
  fs.writeFileSync(path.join(directory, 'fixed.ecs'), 'PRINT 1\n');
  const controller = addSequenceApi(new RuntimeClient({ role: 'controller', testMode: true }));
  const call = controller.call.bind(controller);
  let actions = [], requests = [];
  controller.call = (method, args = {}, ...rest) => {
    requests.push(method);
    if (method === 'controller.sequence') actions.push(...args.actions);
    if (method === 'controller.key') actions.push({ kind: 'button', key: args.key, down: args.down });
    return call(method, args, ...rest);
  };
  let finished;
  const runner = new ScriptRunner({ controller, rootDirectory: directory,
    emit: message => { if (message.event === 'script.done') finished(message); } });
  const rows = [];
  try {
    await controller.call('controller.connect', { port: 'mock' });
    for (const [action, text] of Object.entries(scripts)) {
      const samples = { ecs: [], direct: [] };
      for (let round = 0; round < 3; round++) for (const mode of round % 2 ? ['direct', 'ecs'] : ['ecs', 'direct']) {
        await controller.call('controller.reset');
        await new Promise(resolve => setTimeout(resolve, 35));
        actions = []; requests = [];
        const started = performance.now();
        let firstPressMs, scriptProcesses = 0;
        const pressed = event => {
          if (firstPressMs === undefined && event.event === 'controller.state'
              && (event.state.report.buttons !== 0 || event.state.report.hat !== 8)) firstPressMs = performance.now() - started;
        };
        controller.on('event', pressed);
        try {
          if (mode === 'ecs') {
            const completion = new Promise(resolve => { finished = resolve; });
            await runner.start({ text, path: 'fixed.ecs', diagnostics: true });
            assert.ok(runner.current?.child?.pid);scriptProcesses++;
            assert.equal((await completion).status, 'completed');
          } else await controller.sequence({ actions: bdspActions(action) });
          const elapsedMs = performance.now() - started;
          assert.deepEqual(actions, bdspActions(action), action + ' action trace');
          const state = await call('controller.status');
          assert.deepEqual(state.report, { buttons: 0, hat: 8, lx: 128, ly: 128, rx: 128, ry: 128 });
          assert.equal(state.running, false);assert.equal(state.owned, false);
          samples[mode].push({ elapsedMs, firstPressMs, scriptProcesses, controllerRequests: requests.length,
            sequenceRequests: requests.filter(method => method === 'controller.sequence').length });
        } finally { controller.off('event', pressed); }
      }
      const beforeMs = median(samples.ecs.map(row => row.elapsedMs));
      const afterMs = median(samples.direct.map(row => row.elapsedMs));
      rows.push({ action, waitsMs: bdspActions(action).reduce((sum, row) => sum + (row.duration_ms || 0), 0),
        beforeMs, afterMs, savedMs: beforeMs - afterMs,
        firstPressBeforeMs: median(samples.ecs.map(row => row.firstPressMs)),
        firstPressAfterMs: median(samples.direct.map(row => row.firstPressMs)), samples });
      console.log(action + ': ' + beforeMs.toFixed(2) + ' -> ' + afterMs.toFixed(2) + ' ms');
    }
    const output = path.resolve(process.argv[2] || 'node_modules/.tmp/bdsp-controller-actions.json');
    fs.mkdirSync(path.dirname(output), { recursive: true });
    fs.writeFileSync(output, JSON.stringify({ scope: 'Native Release ScriptRunner (diagnostics enabled) versus resident native controller sequence; mock serial device, real waits and 30ms pacing. Three alternating samples each. All action traces and final neutral states checked.', rows }, null, 2) + '\n');
    console.log(output);
  } finally {
    await runner.stop();await controller.close();
    await fs.promises.rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
}
main().catch(error => { console.error(error);process.exitCode = 1; });
