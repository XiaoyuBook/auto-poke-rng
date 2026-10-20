const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn, spawnSync } = require('node:child_process');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { inspectFrlgProject } = require('../electron/frlg-project-guard.cjs');
const { normalizeFrlgControllerOptions } = require('../shared/frlg-controller-options.cjs');
const { loadFixture, copySource } = require('./frlg-generator-fixture.cjs');
const electrode = require('./fixtures/frlg-electrode-plan.json');
const runtime = require('../electron/runtime-path.cjs').runtimeExecutable();
function sourcePackage(directory) {
  if (process.env.FRLG_DEFAULT_SOURCE) fs.cpSync(process.env.FRLG_DEFAULT_SOURCE, directory, { recursive: true });
  else copySource(loadFixture('frlg-generator-reference.zip'), directory);
}

function virtualReplay(output, row) {
  const input = path.join(output, 'virtual-input.json'); fs.writeFileSync(input, JSON.stringify(row));
  const result = spawnSync(path.resolve(__dirname, '../runtime/build/Release/frlg-workflow-replay.exe'), [output, input],
    { encoding: 'utf8', windowsHide: true, timeout: 30000, maxBuffer: 32 * 1024 * 1024 });
  assert.equal(result.status, 0, result.stderr + String(result.error || ''));
  const events = JSON.parse(result.stdout).events;
  assert.equal(events.at(-1).status, 'completed', JSON.stringify(events.at(-1)));
  return events;
}
async function rejectedByNativeHost(directory, text) {
  const events = [], child = spawn(runtime, ['--role', 'script', '--run', '--parent-pid', String(process.pid)], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
  let buffer = '';
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => { child.kill(); reject(Error('native guard timed out')); }, 10000);
    child.once('error', reject);
    child.once('exit', code => { clearTimeout(timer); code ? reject(Error('native guard exited ' + code)) : resolve(); });
    child.stdout.setEncoding('utf8'); child.stdout.on('data', data => {
      buffer += data; let end;
      while ((end = buffer.indexOf('\n')) >= 0) {
        const message = JSON.parse(buffer.slice(0, end)); buffer = buffer.slice(end + 1);
        if (message.event === 'runtime.ready') child.stdin.write(JSON.stringify({ text, name: 'main.ecs', scriptDir: directory, rootDirectory: directory }) + '\n');
        else { events.push(message); if (message.event === 'script.done') child.stdin.end(); }
      }
    });
  });
  assert.equal(events.some(event => event.event === 'request'), false, 'stale project rejected before requesting hardware');
  assert.equal(events.at(-1).status, 'failed');
  return events;
}

test('default native generation upgrades old Electrode settings, isolates 314 caches and rejects stale projects', { timeout: 120000 }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'frlg-default-v2-')), source = path.join(root, 'source');
  sourcePackage(source);
  const client = new RuntimeClient({ role: 'rng' });
  try {
    for (const [index, options] of [{}, { controller_version: 1 }, { controller_version: 2, policy_version: 1 }, { controller_version: 2, policy_version: 2 }, { controller_version: 1, precalibration_frame_ns2: 1631, update_precalibration: true }].entries()) {
      const calibrationStore = path.join(root, 'old-store.json'); fs.writeFileSync(calibrationStore, '{legacy-unknown-context');
      const output = path.join(root, String(index));
      const generated = await client.call('frlg.prepare', { nativePlan: electrode, request: electrode.request, source, output, calibrationStore, options });
      const text = fs.readFileSync(generated.main, 'utf8'), project = await inspectFrlgProject(generated.main, text);
      assert.equal(project.controllerVersion, 2); assert.equal(project.tvAdvPerFrame, 313);
      assert.equal(generated.options.policy_version, 3, 'ordinary old policy settings upgrade to current policy');
      assert.equal(generated.options.controller_selection_version, 2);
      assert.equal(generated.options.precalibration_frame_ns2, null);
      assert.match(text, /V2已初始化 = V2初始化\(/);
      assert.doesNotMatch(text, /消耗帧实际执行修正量 \+= \$消耗帧预校准/);
      assert.equal(fs.readFileSync(calibrationStore, 'utf8'), '{legacy-unknown-context');
      const old = JSON.parse(fs.readFileSync(generated.manifest));
      const configPath = path.join(output, 'calibration_v2.json');
      const currentConfigText = fs.readFileSync(configPath, 'utf8');
      for (const version of [1,2]) {
        const oldPolicy = JSON.parse(currentConfigText); oldPolicy.policy_version = version;
        fs.writeFileSync(configPath, JSON.stringify(oldPolicy));
        await assert.rejects(inspectFrlgProject(generated.main, text), /policy=3/);
        assert.ok((await rejectedByNativeHost(output, text)).some(event => /policy=3/.test(event.message || '')),
          'native host rejects old policy before requesting hardware');
      }
      fs.writeFileSync(configPath, currentConfigText);
      delete old.easycon118_options.controller_selection_version; old.easycon118_options.controller_version = 1;
      fs.writeFileSync(generated.manifest, JSON.stringify(old));
      await assert.rejects(inspectFrlgProject(generated.main, text), /过期/);
      const rejection = await rejectedByNativeHost(output, text);
      assert.ok(rejection.some(event => /过期/.test(event.message || '')));
    }
    assert.equal(normalizeFrlgControllerOptions({ controller_version: 1 }).controller_version, 2);
    assert.equal(normalizeFrlgControllerOptions({ controller_version: 2, policy_version: 1 }).policy_version, 3);
    assert.equal(normalizeFrlgControllerOptions({ controller_version: 2, controller_selection_version:2, policy_version:2 }).policy_version,3);
    assert.equal(normalizeFrlgControllerOptions({ controller_version: 1, controller_selection_version: 2 }).controller_version, 1);
    for (const [name, plan, options, error] of [
      ['item', electrode, { item_rng_mode: true }, /道具连续存档/],
      ['togepi', { ...electrode, request: { ...electrode.request, pokemon: 'Togepi' } }, {}, /波克比/],
      ['scalar', electrode, { controller_version: 2, controller_selection_version: 2, precalibration_frame_ns2: 1631 }, /旧版标量/],
      ['k314', electrode, { tv_adv_per_frame: 314 }, /313/],
    ]) await assert.rejects(client.call('frlg.prepare', { nativePlan: plan, request: plan.request, source, output: path.join(root, name), calibrationStore: path.join(root, 'store'), options }), error);
  } finally { await client.close(); fs.rmSync(root, { recursive: true, force: true }); }
});

test('explicit legacy total correction saves the executed request and replaces the 675 baseline on restart', { timeout: 120000 }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'frlg-total-cache-')), source = path.join(root, 'source');
  sourcePackage(source);
  const workflows = loadFixture('frlg-workflows-reference.zip');
  const row = workflows.reference.cases.find(row => row.id === 'home-normal-shiny/formal');
  const original = JSON.parse(workflows.blob(row.files['plan.json']));
  const client = new RuntimeClient({ role: 'rng' }), calibrationStore = path.join(root, 'old-store.json');
  fs.writeFileSync(calibrationStore, '{old-unproven-cache');
  try {
    let previous;
    for (let i = 0; i < 2; i++) {
      const options = { controller_version: 1, controller_selection_version: 2, update_precalibration: true,
        ...(i === 0 ? { precalibration_frame_ns1: 1631 } : {}) };
      const generated = await client.call('frlg.prepare', { nativePlan: original.plan, request: original.plan.request, source, output: path.join(root, String(i)), calibrationStore, options });
      let text = fs.readFileSync(generated.main, 'utf8').replace(/^\$第0轮游戏设置检查 = [^\n]+$/m, '$第0轮游戏设置检查 = 0');
      fs.writeFileSync(generated.main, text);
      const events = virtualReplay(path.dirname(generated.main), row);
      const log = events.filter(event => event.event === 'script.log').map(event => event.message).join('\n');
      const result = await client.call('frlg.finalize', { manifest: generated.manifest, calibrationStore, log });
      assert.equal(result.calibrationUpdated, true, log.slice(-1000));
      assert.equal(result.record.frame_ns1, 1631, 'restored total is 1631, never 2306');
      assert.equal(result.record.frame_semantics, 'total_executed_correction');
      if (i) assert.deepEqual(result.record.executed_request, previous, 'same virtual timing baseline reproduces the exact executed request');
      previous = result.record.executed_request;
      assert.equal(fs.readFileSync(calibrationStore, 'utf8'), '{old-unproven-cache');
    }
    const library = path.join(source, 'lib', fs.readdirSync(path.join(source, 'lib')).find(name => name.endsWith('.ecs')));
    fs.appendFileSync(library, '\n# changed timing-library identity\n');
    const changed = await client.call('frlg.prepare', { nativePlan: original.plan, request: original.plan.request, source,
      output: path.join(root, 'changed-library'), calibrationStore, options: { controller_version: 1, controller_selection_version: 2, update_precalibration: true } });
    assert.equal(JSON.parse(fs.readFileSync(changed.manifest)).precalibration.loaded, null, 'changed source libraries cannot silently reuse an exact legacy total');
  } finally { await client.close(); fs.rmSync(root, { recursive: true, force: true }); }
});

test('ordinary Electrode start invokes native V2 and restores its successful actual request with no reverse', { timeout: 120000 }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'electrode-native-v2-')), source = path.join(root, 'source');
  sourcePackage(source);
  const template = loadFixture('frlg-workflows-reference.zip').reference.cases.find(row => row.id === 'home-normal-shiny/formal');
  const observations = template.observations.map(observation => observation.kind === 'ocr'
    ? { ...observation, value: observation.value.replace('GOLBAT', 'ELECTRODE') }
    : observation.name?.startsWith('042_大嘴蝠') ? { ...observation, name: observation.name.replace('042_大嘴蝠', '101_顽皮雷弹') } : { ...observation });
  // Recovery reads one model's four labels; the classifier later reads both.
  for (let i = 0; i < observations.length - 3; i++) if (observations[i].name === '主页'
      && observations[i + 2].name === 'HOME_BUFFER正确退出' && observations[i + 3].name === '错误退出') {
    for (let j = 0; j < 4; j++) observations[i + j].name += '_NS2';
  }
  const row = { ...template, observations };
  const client = new RuntimeClient({ role: 'rng' }), calibrationStore = path.join(root, 'cache.json');
  try {
    let successfulRequest;
    for (let i = 0; i < 2; i++) {
      // Deliberately send this user's old controller/default settings on both starts.
      const generated = await client.call('frlg.prepare', { nativePlan: electrode, request: electrode.request, source,
        output: path.join(root, String(i)), calibrationStore, options: { controller_version: 1, precalibration_frame_ns2: 1631, update_precalibration: true, calibration_max_attempts: 1 } });
      const text = fs.readFileSync(generated.main, 'utf8').replace(/^\$第0轮游戏设置检查 = [^\n]+$/m, '$第0轮游戏设置检查 = 0');
      fs.writeFileSync(generated.main, text);
      const events = virtualReplay(path.dirname(generated.main), row);
      const init = events.find(event => event.message?.startsWith('FRLG_CALIBRATION_INIT|'));
      assert.ok(init, 'the generated ordinary start invokes the native V2 initialization: ' + events.filter(event => event.event === 'script.log').map(event => event.message).join('\n').slice(-6500));
      const identity = JSON.parse(init.message.slice('FRLG_CALIBRATION_INIT|'.length));
      assert.equal(identity.controller_version, 2); assert.equal(identity.policy_version, 3); assert.equal(identity.tv_adv_per_frame, 313);
      assert.equal(identity.phase_evidence_version, 2);
      assert.equal(identity.evidence_epoch_start, i === 1 ? 1 : 0);
      assert.equal(identity.restored, i === 1);
      if (i === 0) {
        assert.equal(identity.elapsed_budget+identity.startup_prior,identity.initial_budget);
        assert.equal(identity.startup_prior,-5558-2*313-47);
        assert.equal(identity.startup_model,'legacy_tv_route_prior_unvalidated');
        // Six-argument initialization remains valid within the current policy.
        // Preserve their budget and label missing provenance as unknown.
        const compatible = await client.call('frlg.prepare', { nativePlan: electrode, request: electrode.request, source,
          output: path.join(root,'six-argument-policy3'),calibrationStore:path.join(root,'six-store.json'),
          options:{update_precalibration:false,calibration_max_attempts:1} });
        const compatibleText=fs.readFileSync(compatible.main,'utf8')
          .replace(/^\$第0轮游戏设置检查 = [^\n]+$/m,'$第0轮游戏设置检查 = 0')
          .replace(', $elapsed: INT, $prior: INT, $model: INT','')
          .replace(', $V2墙钟预算, $V2启动先验, $V2启动模型)',')');
        assert.match(compatibleText,/EXTERN FUNC V2初始化\([^\n]+\$minimum: INT\): INT/);
        fs.writeFileSync(compatible.main,compatibleText);
        const compatibleEvent=virtualReplay(path.dirname(compatible.main),row).find(event=>event.message?.startsWith('FRLG_CALIBRATION_INIT|'));
        assert.ok(compatibleEvent);
        const compatibleInit=JSON.parse(compatibleEvent.message.slice('FRLG_CALIBRATION_INIT|'.length));
        assert.equal(compatibleInit.initial_budget,identity.initial_budget);
        assert.deepEqual(compatibleInit.first_request,identity.first_request);
        assert.equal(compatibleInit.elapsed_budget,null);assert.equal(compatibleInit.startup_prior,null);
        assert.equal(compatibleInit.startup_model,'six_arg_budget_only');
        // Reproduce the policy-1 cold-start arithmetic under the exact same
        // virtual timings. This is a budget comparison, not a real shiny claim.
        const uncorrected = await client.call('frlg.prepare', { nativePlan: electrode, request: electrode.request, source,
          output: path.join(root, 'zero-tv-priors'), calibrationStore: path.join(root, 'zero-store.json'),
          options: { update_precalibration: false, calibration_max_attempts: 1 } });
        const oldBudgetText = fs.readFileSync(uncorrected.main, 'utf8')
          .replace(/^\$第0轮游戏设置检查 = [^\n]+$/m, '$第0轮游戏设置检查 = 0')
          .replace(/^( *)\$TV帧基础补偿 = [^\n]+$/gm, '$1$TV帧基础补偿 = 0')
          .replace(/^\$TV首轮固定推进圈数 = [^\n]+$/m, '$TV首轮固定推进圈数 = 0')
          .replace(/^\$TV首轮固定推进相位 = [^\n]+$/m, '$TV首轮固定推进相位 = 0');
        fs.writeFileSync(uncorrected.main, oldBudgetText);
        const oldInitEvent = virtualReplay(path.dirname(uncorrected.main), row)
          .find(event => event.message?.startsWith('FRLG_CALIBRATION_INIT|'));
        assert.ok(oldInitEvent);
        const oldInit = JSON.parse(oldInitEvent.message.slice('FRLG_CALIBRATION_INIT|'.length));
        assert.equal(oldInit.initial_budget - identity.initial_budget, 5558 + 2 * 313 + 47,
          'TV route prior and re-derived fixed advancement are applied once, instead of being erased');
        assert.ok(events.some(event => event.message?.includes('初始预算') && event.message.includes('等待实际落点验证')),
          events.filter(event => event.message?.includes('V2')).map(event => event.message).join('\n'));
      }
      const snapshot = JSON.parse(fs.readFileSync(path.join(path.dirname(generated.main), 'calibration_v2_checkpoint.json')));
      assert.equal(snapshot.state, 'SUCCESS');
      assert.ok(events.some(event => event.message?.startsWith('FRLG_CALIBRATION_V2|')
        && JSON.parse(event.message.slice('FRLG_CALIBRATION_V2|'.length)).action === 'SUCCESS'
        && JSON.parse(event.message.slice('FRLG_CALIBRATION_V2|'.length)).target_species_id === 101));
      assert.equal(snapshot.records.at(-1).evidence.adv_error, null, 'no invented reverse landing on shiny');
      assert.equal(fs.existsSync(path.join(path.dirname(generated.main), 'calibration_v2_reads.jsonl')), false);
      if (i) {
        assert.deepEqual(identity.first_request, successfulRequest, 'same request restored directly, without 314/313 baseline arithmetic');
        assert.deepEqual(snapshot.reachability_prior.request, successfulRequest, 'confirmed success persists only as an exact-request reachability prior');
        assert.equal(snapshot.reachability_prior.source, 'confirmed_target_shiny_previous_run');
        assert.deepEqual(snapshot.f1_trials, [], 'old parity trials never become current-run votes');
      }
      successfulRequest = snapshot.success.executed_request;
    }
  } finally { await client.close(); fs.rmSync(root, { recursive: true, force: true }); }
});
