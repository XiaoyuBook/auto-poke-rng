// Offline coverage for complete flows and shared frames, using frozen Python
// sources. Run serially after a Release build; no physical devices are touched.
const {spawn,spawnSync,execFileSync}=require('node:child_process');
const {createInterface}=require('node:readline');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {unzipSync}=require('fflate');
const {NativeJsonl}=require('../tests/native-jsonl.cjs');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const root=path.resolve(__dirname,'..'),base=path.join(root,'node_modules/.tmp/cpp-migration');
fs.mkdirSync(base,{recursive:true});
const directory=fs.mkdtempSync(path.join(base,'software-workflows-'));
const python=process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
const adapter=path.join(__dirname,'benchmark-software-workflows.py');
const env={...process.env,PYTHONDONTWRITEBYTECODE:'1',OPENCV_LOG_LEVEL:'ERROR',AUTO_POKE_OCR_MODELS:path.join(root,'.deps/ocr-models')};
const release=path.join(root,'runtime/bin/Release'),build=path.join(root,'runtime/build/Release');
const groups=new Set(process.argv.slice(2));
for(const group of groups)assert.ok(['sessions','starter','workflow','video'].includes(group),'Unknown benchmark group: '+group);
const enabled=group=>groups.size===0||groups.has(group);
const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),
  scope:'Serial offline software comparisons. Session requests include JSONL transport and complete snapshots; fresh session state each time. Full workflow replay includes process/import/compile, virtual devices and full trace verification. Shared-frame cases use actual production script hosts, PKFRAME1, OpenCV and ORT. No physical input, capture drivers or long-run p95/p99 claim.',rows:[]};
const output=path.join(base,'software-workflows-performance'+(groups.size?'-'+[...groups].join('-'):'')+'.json');
const median=a=>[...a].sort((a,b)=>a-b)[Math.floor(a.length/2)];
function save(row){report.rows.push(row);fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');
  console.log(row.id,JSON.stringify(Object.fromEntries(['python','cpp'].map(kind=>[kind,median(row[kind].map(x=>typeof x==='number'?x:x.totalMs))]))));}
function archive(revision,name,extra=[]){
  const destination=path.join(directory,name);
  const files=unzipSync(execFileSync('git',['archive','--format=zip',revision,'runtime/python','runtime/clients',...extra],{cwd:root,maxBuffer:128*1024*1024}));
  for(const [name,bytes]of Object.entries(files)){
    const file=path.join(destination,name);if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});
    else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
  }
  return destination;
}
function semantic(value){
  if(Array.isArray(value))return value.map(semantic);
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[
    key,key==='queue'&&Array.isArray(item)?item.toSorted((a,b)=>a[0]-b[0]||a[1]-b[1]):semantic(item)]));
  return value;
}
async function sessionRows(mode,frozen,native,cases,revision){
  const old=new NativeJsonl(mode,{executable:python,args:['-X','utf8','-u',adapter,mode,frozen],env});
  try{
    await old.ready;await native.ready;
    for(const entry of cases){
      const row={id:entry.id,referenceRevision:revision,measurement:'Five warm requests, alternating order; one untimed request per language; fresh business session in every request. Process startup excluded.',python:[],cpp:[],exactResults:true};
      if(entry.method==='script.vote')row.tableScope=entry.input.root?
        (entry.input.loadAllTables?'Both languages construct all five sidecar runtimes.':'Python callback oracle constructs Seed only; native diagnostic endpoint constructs all five sidecars. See vote-matched-tables and vote-compute rows.'):
        'No sidecars. These operations never query Seed tables; full output must still equal the original oracle.';
      for(let round=-1;round<5;++round)for(const kind of round%2?['python','cpp']:['cpp','python']){
        const start=performance.now();const value=await (kind==='python'?old:native).call(entry.method,entry.input,60000);
        const elapsed=performance.now()-start;assert.deepEqual(semantic(value),semantic(entry.expected),entry.id+' '+kind);
        if(round>=0)row[kind].push(elapsed);
      }
      save(row);
    }
  }finally{await old.close();await native.close();}
}
function fullWorkflow(kind,frozen,project,input,expected){
  const started=performance.now();
  const result=spawnSync(kind==='python'?python:path.join(build,'frlg-workflow-replay.exe'),
    kind==='python'?['-X','utf8','-u',adapter,'workflow',frozen,project,input]:[project,input],
    {cwd:directory,env,windowsHide:true,encoding:'utf8',timeout:60000,maxBuffer:32*1024*1024});
  const elapsed=performance.now()-started;
  assert.equal(result.status,0,result.stderr||String(result.error));assert.equal(result.stderr,'');
  assert.deepEqual(JSON.parse(result.stdout),expected);
  return elapsed;
}
function normalizeVideo(value){
  if(Array.isArray(value))return value.map(normalizeVideo);
  if(!value||typeof value!=='object')return value;
  const volatile={hostTimestamp:'<UTC_MS>',timestampNs:'<FRAME_NS>',monotonicNs:'<MONOTONIC_NS>',elapsedMs:'<ELAPSED_MS>',runtimeFiles:'<RUNTIME_FILES>'};
  return Object.fromEntries(Object.entries(value).map(([key,item])=>[key,volatile[key]??normalizeVideo(item)]));
}
async function videoHost(kind,row,frozen,project,video){
  const start=performance.now();let execution,completed,stderr='';
  const child=spawn(kind==='python'?python:path.join(release,'poke-runtime.exe'),kind==='python'?
    ['-X','utf8','-u',path.join(frozen,'runtime/python/script_host.py')]:['--role','script','--run','--parent-pid',String(process.pid)],
    {cwd:directory,env,windowsHide:true,stdio:['pipe','pipe','pipe']});
  const reader=createInterface({input:child.stdout}),events=[],progress=[];
  const config={text:row.text,name:'入口.ecs',scriptDir:project,rootDirectory:project,video,diagnostics:true};
  child.stderr.setEncoding('utf8');child.stderr.on('data',data=>stderr+=data);
  await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>{child.kill();reject(Error(row.id+' timeout'));},60000);
    const fail=error=>{clearTimeout(timer);child.kill();reject(error);};
    child.once('error',fail);child.stdin.on('error',fail);
    child.once('exit',code=>{clearTimeout(timer);code||completed===undefined?reject(Error(`${row.id} exit ${code}: ${stderr}`)):resolve();});
    reader.on('line',line=>{try{
      const event=JSON.parse(line);
      if(event.event==='runtime.ready'){child.stdin.write(JSON.stringify(config)+'\n');return;}
      if(event.event==='script.started')execution=performance.now();
      if(event.event==='script.progress'){progress.push(event);return;}
      if(event.event==='script.done'){completed=performance.now();if(progress.length)events.push(progress.at(-1));child.stdin.end();}
      events.push(event);
      if(event.event==='request')child.stdin.write(JSON.stringify({id:event.id,result:{}})+'\n');
    }catch(error){fail(error);}});
    if(kind==='python')child.stdin.write(JSON.stringify(config)+'\n');
  });
  reader.close();assert.equal(stderr,'');assert.deepEqual(normalizeVideo(events),row.events,row.id+' '+kind);
  return {totalMs:completed-start,executionMs:completed-execution,exactEvents:true};
}
(async()=>{
  const bingo=loadFixture('frlg-bingo-reference.zip').reference;
  const vote=require('../tests/fixtures/frlg-vote-reference.json');
  const starters=loadFixture('bdsp-starter-main-reference.zip').reference;
  const workflows=loadFixture('frlg-workflows-reference.zip');
  const videos=require('../tests/fixtures/script-host-video-reference.json');
  const frozen=archive(bingo.reference_revision,'reference');
  assert.equal(vote.reference_revision,bingo.reference_revision);assert.equal(workflows.reference.reference_revision,bingo.reference_revision);
  assert.equal(videos.reference_revision,bingo.reference_revision);
  const callbackCases=[];
  for(const id of ['stable-grid-outside-clear-True','random-731-0']){
    const row=bingo.sessions.find(row=>row.id===id);callbackCases.push({id:'bingo/'+id,method:'script.bingo',input:{calls:row.calls,structured:row.structured},expected:row.expected});
  }
  for(const id of ['random-731-0','common-seed-table-True']){
    const row=vote.sessions.find(row=>row.id===id);callbackCases.push({id:'vote/'+id,method:'script.vote',input:{root:row.with_seed?path.join(root,'tests/fixtures/frlg-script-tables/project'):'',calls:row.calls.map(({name,args})=>({name,args}))},
      expected:{calls:row.calls.map(({result,error})=>error?{error}:{result}),state:row.state}});
  }
  // These callbacks never consult seed tables. Keep the complete expected
  // results, and isolate session computation from project table construction.
  const pureVote=callbackCases.find(row=>row.id==='vote/random-731-0');
  callbackCases.push({...pureVote,id:'vote-compute/random-731-0',input:{...pureVote.input,root:''}});
  for(const entry of callbackCases.filter(row=>row.id.startsWith('vote/')))
    callbackCases.push({...entry,id:entry.id.replace('vote/','vote-matched-tables/'),input:{...entry.input,loadAllTables:true}});
  if(enabled('sessions'))await sessionRows('sessions',frozen,new NativeJsonl('script'),callbackCases,bingo.reference_revision);
  if(enabled('starter')){
    const starterFrozen=archive(starters.reference_revision,'starter-reference',['third_party/Project_Xs','tests/automation/test_starter_flow.py']);
    await sessionRows('starter',starterFrozen,new NativeJsonl('bdsp-starter-replay',{executable:path.join(build,'bdsp-starter-replay.exe'),args:[]}),
      ['normal/387/40','normal/390/40','normal/393/40','flow/cursor-late'].map(id=>{const row=starters.cases.find(row=>row.id===id);return {id:'starter/'+id,method:'replay',input:row.input,expected:row.expected};}),starters.reference_revision);
  }
  if(enabled('workflow'))for(const id of ['starter-shiny/formal','starter-shiny/timeline','capture-reverse-exact/formal','capture-reverse-exact/timeline']){
    const row=workflows.reference.cases.find(row=>row.id===id),project=path.join(directory,'flows',id);
    for(const [name,key]of Object.entries(row.files)){const file=path.join(project,name);fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,workflows.blob(key));}
    const input=path.join(project,'replay.json');fs.writeFileSync(input,JSON.stringify(row));
    const result={id:'workflow/'+id,referenceRevision:workflows.reference.reference_revision,measurement:'Three alternating fresh processes to complete replay output; includes full trace recording/verification, compile and bindings. Virtual device WAIT advances time without sleeping.',python:[],cpp:[],traceCount:row.expected.trace_count,exactEventsAndTrace:true};
    for(let round=0;round<3;++round)for(const kind of round%2?['cpp','python']:['python','cpp'])result[kind].push(fullWorkflow(kind,frozen,project,input,row.expected));
    save(result);
  }
  if(enabled('video'))for(const id of ['ocr/layout-en-light24','ocr/layout-zh-light24','label/valid-method5','frame/reuse-latest']){
    const row=videos.cases.find(row=>row.id===id),project=path.join(directory,'video',id);
    fs.mkdirSync(project,{recursive:true});
    if(row.labels){fs.mkdirSync(path.join(project,'ImgLabel'));for(const [name,label]of Object.entries(row.labels))fs.writeFileSync(path.join(project,'ImgLabel',name+'.IL'),JSON.stringify(label));}
    const publisher=new NativeJsonl('script-frame-source',{executable:path.join(build,'script-frame-source.exe'),args:[]});
    try{
      const video=await publisher.call('start',{path:path.join(root,'tests/fixtures',row.image)});
      const result={id:'shared-frame/'+id,referenceRevision:videos.reference_revision,measurement:'Three alternating fresh production hosts; total spawn to script.done and execution script.started to script.done; diagnostics enabled; one live synthetic PKFRAME1 publisher shared by both.',python:[],cpp:[]};
      for(let round=0;round<3;++round)for(const kind of round%2?['cpp','python']:['python','cpp'])result[kind].push(await videoHost(kind,row,frozen,project,video));
      save(result);
    }finally{await publisher.close();}
  }
  console.log(output);
})().catch(error=>{console.error(error);process.exitCode=1;});
