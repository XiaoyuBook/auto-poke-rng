const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const cp = require('node:child_process');
const launches=[], originalSpawn=cp.spawn;
cp.spawn=(executable,args,options)=>{launches.push({executable,args});return originalSpawn(executable,args,options);};
const {ScriptRunner,addSequenceApi}=require('../electron/script-runner.cjs');
const {RuntimeClient}=require('../electron/runtime-client.cjs');
cp.spawn=originalSpawn;
const reference=require('./fixtures/frlg-ocr-names-reference.json');
const root=path.resolve(__dirname,'..');
const business=event=>['script.started','script.log','script.done'].includes(event.event)||event.kind?.startsWith('ocr.');
function normalize(events) {
  return events.filter(business).map(event=>{
    const value=JSON.parse(JSON.stringify(event)); delete value.runId;
    if ('elapsedMs' in value) {assert.ok(Number.isFinite(value.elapsedMs)&&value.elapsedMs>=0);value.elapsedMs='<ELAPSED_MS>';}
    if ('hostTimestamp' in value) {assert.ok(Number.isSafeInteger(value.hostTimestamp)&&value.hostTimestamp>0);delete value.hostTimestamp;}
    if ('monotonicNs' in value) {assert.match(value.monotonicNs,/^[0-9]+$/);delete value.monotonicNs;}
    // The existing Electron adapter adds an empty terminal message.
    if (value.event==='script.done' && value.message==='') delete value.message;
    return value;
  });
}
test('isolated production ScriptRunner preserves real OCR name/image wrappers and releases cancelled input', {timeout:60000}, async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'名称纠错 发布隔离-'));
  const executable=path.join(directory,'poke-runtime.exe');
  for (const file of ['poke-runtime.exe','opencv_world4120.dll','licenses']) fs.cpSync(path.join(root,'runtime/bin/Release',file),path.join(directory,file),{recursive:true});
  for (const file of ['python_data.json','python_wild_data.json']) fs.copyFileSync(path.join(__dirname,'fixtures/frlg-script-tables/project',file),path.join(directory,file));
  const keys=['PATH','AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PYTHONPATH','VIRTUAL_ENV'];
  const previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{PATH:path.join(process.env.SystemRoot,'System32'),AUTO_POKE_RUNTIME:executable,
    AUTO_POKE_PYTHON:path.join(directory,'python-unavailable.exe'),PYTHONPATH:'',VIRTUAL_ENV:''});
  const controller=addSequenceApi(new RuntimeClient({role:'controller',testMode:true}));
  let runner, events, completed, resolved, onEvent=()=>{};
  const sessions=[];
  async function execute(row, suffix='') {
    if (row.snapshot===null) fs.rmSync(path.join(directory,'python_ocr_names.json'),{force:true});
    else fs.writeFileSync(path.join(directory,'python_ocr_names.json'),row.snapshot??JSON.stringify(reference.payload));
    for (const [name,text] of Object.entries(row.files)) {fs.mkdirSync(path.dirname(path.join(directory,name)),{recursive:true});fs.writeFileSync(path.join(directory,name),text);}
    const text=row.text+suffix; fs.writeFileSync(path.join(directory,'入口.ecs'),text);
    events=[];completed=new Promise(resolve=>{resolved=resolve;});
    runner=new ScriptRunner({controller,rootDirectory:directory,emit:event=>{events.push(event);onEvent(event);if(event.event==='script.done')resolved(event);}});
    await runner.start({text,path:'入口.ecs',diagnostics:true});
  }
  const released=async()=>{
    const status=await controller.call('controller.status');assert.equal(status.report.buttons,0);assert.equal(status.report.hat,8);
    const {owner}=await controller.call('controller.acquire');await controller.call('controller.release',{owner});
  };
  try {
    await controller.call('controller.connect',{port:'mock'});
    for (const row of reference.runs) await t.test(row.id,async()=>{
      await execute(row);
      const timer=setTimeout(()=>void runner.stop('OCR name replay timeout'),10000);
      try {
        await completed;
        assert.deepEqual(normalize(events),row.events.filter(business));
        if(row.id==='bad-snapshot-before-acquire') assert.ok(!events.some(event=>event.kind==='controller.request'));
        await released();sessions.push({id:row.id,status:events.at(-1).status,exactBusinessParity:true,leaseReleased:true});
      } finally {clearTimeout(timer);await runner.stop();}
    });
    const row=reference.runs.find(row=>row.id==='scope-change');
    let waiting;
    const waitPoint=new Promise(resolve=>{waiting=resolve;});
    onEvent=event=>{if(event.event==='script.progress'&&event.text==='WAIT 60000')waiting();};
    await execute(row,'\nA DOWN\nWAIT 60000\nX 1');
    const timer=setTimeout(()=>waiting(),10000);
    await waitPoint;clearTimeout(timer);
    assert.ok(!events.some(event=>event.event==='script.done'));
    const probe=cp.spawnSync(path.join(process.env.SystemRoot,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-Command',
      `[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); (Get-Process -Id ${runner.current.child.pid}).Modules | Select-Object ModuleName,FileName | ConvertTo-Json -Compress`],
      {windowsHide:true,encoding:'utf8',timeout:10000});
    assert.equal(probe.status,0,probe.stderr);const modules=JSON.parse(probe.stdout);
    for(const module of modules) {
      assert.doesNotMatch(module.ModuleName,/python|onnxruntime|rapidfuzz/i);
      assert.doesNotMatch(module.FileName,/\.deps|auto-poke-rng\\runtime/i);
      if(/poke-runtime|opencv/i.test(module.ModuleName)) assert.ok(module.FileName.toLowerCase().startsWith(directory.toLowerCase()+path.sep));
    }
    await runner.stop();await completed;
    assert.equal(events.at(-1).status,'cancelled');await released();
    assert.ok(!events.some(event=>event.kind==='controller.request'&&event.params?.actions?.some(action=>action.key==='X')));
    // A newly started run receives a fresh candidate list and encounter context.
    onEvent=()=>{};await execute(reference.runs.find(row=>row.id==='unavailable-clears-previous'));await completed;
    assert.deepEqual(normalize(events),reference.runs.find(row=>row.id==='unavailable-clears-previous').events.filter(business));await released();
    for(const launch of launches) assert.equal(launch.executable,executable);
    const report=path.join(root,'node_modules/.tmp/cpp-migration/ocr-names-isolation.json');
    fs.mkdirSync(path.dirname(report),{recursive:true});
    fs.writeFileSync(report,JSON.stringify({scope:'production ScriptRunner; frozen OCR text and image decisions, mock controller; no physical device validation',sessions,
      modules,launches,cancelledWithoutLaterInput:true,isolatedDirectoryRemovedAfterTest:true},null,2));
  } finally {
    await runner?.stop();await controller.close();
    for(const [key,value] of Object.entries(previous)) if(value===undefined) delete process.env[key];else process.env[key]=value;
    fs.rmSync(directory,{recursive:true,force:true});
  }
});
