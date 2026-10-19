const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { createHash } = require('node:crypto');
const { RuntimeClient } = require('../electron/runtime-client.cjs');
const { loadFixture, copySource } = require('./frlg-generator-fixture.cjs');

test('native V2 synthetic decision scenarios and signed decomposition', () => {
  const result = spawnSync(path.resolve(__dirname, '../runtime/build/Release/frlg-calibration-tests.exe'), [path.resolve(__dirname,'fixtures/frlg-policy3-real.json')],
    { encoding: 'utf8', windowsHide: true, timeout: 30000 });
  assert.equal(result.status, 0, result.stderr + String(result.error || ''));
  assert.match(result.stdout, /2,000,001 signed decompositions passed/);
});

test('V2 native refinement does not stop at an old common-region choice while multiple landings remain',async()=>{
  const {reference}=loadFixture('frlg-main-reverse-reference.zip');
  const row=reference.sessions.find(row=>row.id==='refine-prior-common-trust');
  assert.equal(row.expected.refinement.refinement_metrics.commonTrusted,1,'legacy fixture actually selected a common-region winner');
  const worker=new RuntimeClient({role:'script'});
  try {
    const result=await worker.call('script.reverse',{root:path.resolve(__dirname,'fixtures/frlg-script-tables/project'),
      initial:row.initial,calls:row.calls,independent_refinement:true});
    assert.equal(result.refinement.refinement_metrics.points,2);
    assert.equal(result.refinement.refinement_metrics.commonTrusted,0);
    assert.equal(result.refinement.refinement_metrics.independent,0);
    assert.equal(result.results.at(-1).result,-1,'indistinguishable candidates remain unresolved');
    const scan=reference.sessions.find(item=>item.expected.state['本轮候选命中计数']>0
      &&!item.calls.some(call=>call.name==='Python细分开始'));
    assert.ok(scan,'fixture includes an ordinary scanner without adaptive-refinement ownership');
    const buffered=await worker.call('script.reverse',{root:path.resolve(__dirname,'fixtures/frlg-script-tables/project'),
      initial:scan.initial,calls:scan.calls,independent_refinement:true});
    assert.ok(buffered.refinement.refinement_candidates.length>0,'V2 also retains raw candidates for non-adaptive starter scans');
  }finally{await worker.close();}
});

test('frozen real empty windows recover through independent search hints, preserving ambiguity and the original range', { timeout: 120000 }, async () => {
  const evidence = require('../docs/evidence/FRLG_V2_EMPTY_CANDIDATES_2026-10-18.json');
  // These five table JSON objects are semantically identical to the run copies.
  const root = path.resolve(__dirname, 'fixtures/frlg-script-tables/project');
  const worker = new RuntimeClient({ role: 'script' });
  const scan = (row, extra = {}) => worker.call('script.reverse', { root, initial: row.constraints,
    calls: [{ name: 'Python反查执行入口', args: ['执行反查扫描'] }], independent_refinement: true, ...extra });
  const points = output => output.refinement.refinement_candidates
    .map(row => [row['种子索引'], row['当前消耗帧'], row['当前反查算法']])
    .sort((a,b) => a[0]-b[0] || a[1]-b[1] || a[2]-b[2]);
  try {
    for (let i = 0; i < 4; i += 2) {
      const narrow = evidence.replay_cases[i], expanded = evidence.replay_cases[i + 1];
      const empty = await scan(narrow);
      assert.deepEqual(points(empty), [], 'reproduce the actual empty initial scan');
      assert.ok(empty.logs.some(log => log.includes('当前范围未匹配')));
      const hint = { centre: 30141, source: 'test_prior_independent_observation_search_only' };
      const recovered = await scan(narrow, { search_prediction: hint });
      assert.deepEqual(points(recovered), expanded.expected_landings, 'same raw constraints find the recorded far landing(s)');
      assert.equal(recovered.state['目标消耗帧'], 22905, 'hint never rewrites the target');
      assert.ok(recovered.logs.some(log => log.includes('21905..23905') && log.includes('29141..31141')));
      // A wrong hint must never manufacture an observed landing.
      assert.deepEqual(points(await scan(narrow, { search_prediction: { centre: 50000 } })), []);
    }
    const unique = evidence.replay_cases[2];
    const initial = { ...unique.constraints, 有效最小消耗帧: 30100, 有效最大消耗帧: 30200 };
    const overlap = await scan(unique, { initial, search_prediction: { centre: 22935 } });
    assert.deepEqual(points(overlap), evidence.replay_cases[3].expected_landings, 'overlapping windows scan each ADV once');
    const missedHint = await scan(unique, { initial, search_prediction: { centre: 1000 } });
    assert.ok(points(missedHint).some(point => point[0] === 1490 && point[1] === 30141), 'bad hint cannot remove a valid original-range candidate');
    const legacy = await scan(unique, { independent_refinement: false, search_prediction: { centre: 30141 } });
    assert.equal(legacy.state['本轮候选命中计数'], 0, 'legacy scanning ignores the V2 hint');
  } finally { await worker.close(); }
});

test('generated V2 projects compile and execute whole native flows with virtual camera and device boundaries', { timeout: 120000 }, async t => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), '火叶 V2 生成执行-'));
  const source = path.join(directory, 'source');
  const fixture = loadFixture('frlg-generator-reference.zip');
  const workflows = loadFixture('frlg-workflows-reference.zip');
  copySource(fixture, source);
  const client = new RuntimeClient({ role: 'rng' });
  const compiler = new RuntimeClient({ role: 'script' });
  try {
    await t.test('FireRed/LeafGreen, language and NX variants have distinct V2 identities',async()=>{
      const keys=new Set();
      for(const [id,nx2] of [['wild/formal',false],['wild/formal',true],['wild-lg/formal',false],['wild-lg/formal',true],['starter-jpn/formal',false],['starter-jpn-lg/formal',false]]) {
        const row=fixture.reference.cases.find(row=>row.id===id);const plan=structuredClone(row.plan);
        plan.request.game=plan.request.game.replace(/nx2?$/,'nx'+(nx2?'2':''));
        const output=path.join(directory,'variants',String(keys.size));
        const calibrationStore=path.join(directory,'legacy-isolated.json');fs.writeFileSync(calibrationStore,'{old-invalid-schema');
        const generated=await client.call('frlg.prepare',{nativePlan:plan,request:plan.request,source,output,calibrationStore,
          options:{controller_version:2,update_precalibration:true}});
        const config=JSON.parse(fs.readFileSync(path.join(output,'calibration_v2.json'),'utf8'));
        const manifest=JSON.parse(fs.readFileSync(generated.manifest,'utf8'));
        for(const [name,hash] of Object.entries(manifest.runtime_overrides.non_target_shiny?.files || {}))
          assert.equal(createHash('sha256').update(fs.readFileSync(path.join(output,name))).digest('hex'),hash,'final override hashes describe executed files');
        assert.equal(keys.has(config.context.frame_key),false);keys.add(config.context.frame_key);
        assert.equal(config.context.seed_identity.nx_model,nx2?2:1);
        assert.equal(fs.readFileSync(calibrationStore,'utf8'),'{old-invalid-schema','old cache not loaded or changed');
        assert.deepEqual(await compiler.call('script.validate',{text:fs.readFileSync(generated.main,'utf8'),name:'main.ecs',scriptDir:output,rootDirectory:directory}),
          {event:'script.validation',valid:true});
      }
      const row=fixture.reference.cases.find(row=>row.id==='wild/formal');
      await assert.rejects(client.call('frlg.prepare',{nativePlan:row.plan,request:row.plan.request,source,
        output:path.join(directory,'invalid-k'),calibrationStore:path.join(directory,'invalid-store.json'),options:{controller_version:2,tv_adv_per_frame:314}}),/313/);
    });
    for (const entry of ['formal', 'timeline']) {
      for (const scenario of ['home-normal-shiny', 'non-target-shiny', 'capture-shiny', 'capture-reverse-exact', 'starter-shiny', 'static-shiny']) {
        await t.test(`${scenario}/${entry}`, async () => {
          const row = workflows.reference.cases.find(row => row.id === `${scenario}/${entry}`);
          const original = JSON.parse(workflows.blob(row.files['plan.json']));
          const output = path.join(directory, scenario, entry);
          const store = path.join(directory, scenario, entry + '-calibration.json');
          const generated = await client.call('frlg.prepare', { nativePlan: original.plan, request: original.plan.request,
            source, output, calibrationStore: store,
            options: { ...Object.fromEntries(Object.entries(original.easycon118_options).filter(([, value]) => value !== null)), entry,
              continue_capture_after_shiny: scenario === 'capture-shiny',
              controller_version: 2, update_precalibration: true, calibration_max_attempts: 1 } });
          let text = fs.readFileSync(generated.main, 'utf8');
          for (const [name, value] of Object.entries({ 第0轮游戏设置检查: 0, 调试日志输出: 0,
            ...(scenario === 'capture-reverse-exact' ? { Seed容差: 0, 最小TV消耗帧: 25295, 最大TV消耗帧: 25297 } : {}) })) {
            text = text.replace(new RegExp('^\\$' + name + ' = [^\\n]+$', 'm'), '$' + name + ' = ' + value);
          }
          fs.writeFileSync(generated.main, text);
          assert.deepEqual(await compiler.call('script.validate', { text, name: 'main.ecs', scriptDir: output, rootDirectory: directory }),
            { event: 'script.validation', valid: true });
          assert.match(text, /\$TV单次消耗帧 = 313/);
          const oldController = text.match(/FUNC 执行自动校准与等待更新\(\): INT\n([\s\S]*?)\nENDFUNC/)[1];
          assert.doesNotMatch(oldController, /重新计算|累计|投票决策|更新方案/);
          assert.match(text,/IF \$反查细分成功 == 1 or \$反查细分成功 == 3/,'unresolved refinement still supplies eligible partial evidence');
          const input = path.join(output, 'virtual-input.json');
          // Zubat in the old generic-name fixture is outside this encounter table.
          // Use an exact feasible non-target name for the current scoped recognizer.
          const observations = scenario === 'non-target-shiny' ? row.observations.map(observation => observation.kind === 'ocr'
            ? { ...observation, value: 'Wild MAGNETON appeared!' }
            : observation.name?.startsWith('042_大嘴蝠') ? { ...observation, name: observation.name.replace('042_大嘴蝠', '082_三合一磁怪') } : observation) : row.observations;
          fs.writeFileSync(input, JSON.stringify({ ...row, observations, allow_unconsumed: ['capture-shiny','non-target-shiny'].includes(scenario) }));
          const result = spawnSync(path.resolve(__dirname, '../runtime/build/Release/frlg-workflow-replay.exe'), [output, input],
            { encoding: 'utf8', windowsHide: true, timeout: 30000, maxBuffer: 32 * 1024 * 1024,
              env: { ...process.env, AUTO_POKE_PYTHON: 'Z:/missing-python.exe' } });
          assert.equal(result.status, 0, result.stderr + String(result.error || ''));
          const replay = JSON.parse(result.stdout);
          const done = replay.events.findLast(event => event.event === 'script.done');
          assert.equal(done.status, 'completed', JSON.stringify(done));
          if (scenario === 'capture-shiny') assert.equal(replay.observations_used, row.observations.length - 1,
            'confirmed battle success stops before the old ability-page read');
          const snapshot = JSON.parse(fs.readFileSync(path.join(output, 'calibration_v2_checkpoint.json'), 'utf8'));
          assert.equal(snapshot.attempts, 1);
          const saved = JSON.parse(fs.readFileSync(store + '.v2.json', 'utf8'));
          assert.equal(saved.schema, 2);
          assert.equal(fs.existsSync(store), false, 'V2 never writes legacy scalar cache');
          if (scenario.includes('shiny') && scenario !== 'non-target-shiny') {
            assert.equal(snapshot.state, 'SUCCESS');
            assert.deepEqual(snapshot.success.executed_request, snapshot.last_executed_request);
            assert.equal(snapshot.records.at(-1).evidence.adv_error, null);
            assert.equal(fs.existsSync(path.join(output,'calibration_v2_reads.jsonl')), false, 'success never calls the reverse scanner');
            assert.ok(snapshot.success.sent_waits.some(wait => ['f1','f2','tv'].includes(wait.axis)), 'actual sent waits retained');
            assert.equal(Object.keys(saved.successes).length, 1);
            assert.equal(Object.keys(saved.checkpoints).length, 0);
            const summary = await client.call('frlg.finalize', { calibrationStore: store, manifest: generated.manifest, log: '' });
            assert.equal(summary.calibrationUpdated, true);
            if(scenario==='home-normal-shiny'&&entry==='formal') {
              const resumedOutput=path.join(directory,'resumed');
              const resumed=await client.call('frlg.prepare',{nativePlan:original.plan,request:original.plan.request,source,output:resumedOutput,
                calibrationStore:store,options:{controller_version:2,update_precalibration:true,calibration_max_attempts:1}});
              let resumedText=fs.readFileSync(resumed.main,'utf8');
              resumedText=resumedText.replace(/^\$第0轮游戏设置检查 = [^\n]+$/m,'$第0轮游戏设置检查 = 0');
              fs.writeFileSync(resumed.main,resumedText);
              const resumedInput=path.join(resumedOutput,'virtual-input.json');fs.writeFileSync(resumedInput,JSON.stringify(row));
              const result=spawnSync(path.resolve(__dirname,'../runtime/build/Release/frlg-workflow-replay.exe'),[resumedOutput,resumedInput],
                {encoding:'utf8',windowsHide:true,timeout:30000,maxBuffer:32*1024*1024});
              assert.equal(result.status,0,result.stderr);
              const events=JSON.parse(result.stdout).events;assert.equal(events.at(-1).status,'completed',JSON.stringify(events.at(-1)));
              const checkpoint=JSON.parse(fs.readFileSync(path.join(resumedOutput,'calibration_v2_checkpoint.json'),'utf8'));
              assert.equal(checkpoint.run_attempts,1);assert.equal(checkpoint.attempts,2,'same-scene checkpoint actually restored through production bindings');
              assert.ok(events.some(e=>e.message?.includes('RESTORE_VERIFY')));
              const init=events.find(e=>e.message?.startsWith('FRLG_CALIBRATION_INIT|'));
              assert.ok(init,'production native initialization actually ran');
              const identity=JSON.parse(init.message.slice('FRLG_CALIBRATION_INIT|'.length));
              assert.equal(identity.restored,true);
              assert.deepEqual(identity.first_request,snapshot.success.executed_request,'V2 restores the actual request without adding an initial budget');
            }
          } else {
            assert.equal(Object.keys(saved.successes).length, 0, JSON.stringify({success:snapshot.success,events:replay.events.filter(e=>e.event==='script.round'||e.event==='script.log'&&/目标|出闪|闪光|名称|图鉴/.test(e.message))}));
            assert.equal(snapshot.success, null);
          }
          assert.ok(replay.events.some(event => event.event === 'script.log' && event.message.startsWith('FRLG_CALIBRATION_V2|')));
        });
      }
    }
  } finally {
    await client.close(); await compiler.close();
    fs.rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
