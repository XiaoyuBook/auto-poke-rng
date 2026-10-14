// Development-only differential benchmark, with the oracle frozen by Git ID.
const {spawn,execFileSync}=require('node:child_process');
const {createInterface}=require('node:readline');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const reference=require('../tests/fixtures/frlg-ocr-names-reference.json');
const root=path.resolve(__dirname,'..');
const directory=fs.mkdtempSync(path.join(os.tmpdir(),'名称性能 对照-'));
const project=path.join(directory,'project');
async function measure(row,kind) {
  const started=performance.now();
  const executable=kind==='cpp'?path.join(root,'runtime/bin/Release/poke-runtime.exe'):
    process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
  const args=kind==='cpp'?['--role','script']:['-X','utf8','-u',path.join(root,'tools/frlg-ocr-names-reference-worker.py'),path.join(directory,'reference')];
  const child=spawn(executable,args,{cwd:directory,windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,PYTHONDONTWRITEBYTECODE:'1'}});
  const reader=createInterface({input:child.stdout});let pending,stderr='';
  child.stderr.on('data',value=>{stderr+=value.toString('utf8');});
  child.on('error',error=>pending?.reject(error));child.on('exit',code=>pending?.reject(Error(`exit ${code}: ${stderr}`)));
  reader.on('line',line=>{try{const value=JSON.parse(line);if(value.id)pending?.resolve(value);}catch(error){pending?.reject(error);}});
  const milliseconds=[];
  try {
    for(let i=0;i<3;++i) {
      const params={root:project,calls:row.calls.map(({name,args})=>({name,args}))};
      const start=i===0?started:performance.now();
      const result=await new Promise((resolve,reject)=>{
        const timer=setTimeout(()=>reject(Error('OCR name benchmark timeout')),30000);
        pending={resolve:value=>{clearTimeout(timer);value.ok?resolve(value.result):reject(Error(JSON.stringify(value.error)));},reject:error=>{clearTimeout(timer);reject(error);}};
        child.stdin.write(JSON.stringify({version:1,id:i+1,method:'script.ocr_names',params})+'\n');
      });
      milliseconds.push(performance.now()-start);
      assert.deepEqual(result.results,row.calls.map(call=>call.error?{error:call.error}:{result:call.result}));
      assert.deepEqual(result.diagnostics.map(event=>{
        if('elapsedMs' in event){assert.ok(Number.isFinite(event.elapsedMs)&&event.elapsedMs>=0);event.elapsedMs='<ELAPSED_MS>';}
        return event;
      }),row.diagnostics);
    }
    assert.equal(stderr,'');return {milliseconds,exactResults:true};
  } finally {pending=null;reader.close();child.kill();if(child.exitCode===null)await new Promise(resolve=>child.once('exit',resolve));}
}
(async()=>{
  try {
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const [name,bytes] of Object.entries(archive)) {
      const file=path.join(directory,'reference',name);
      if(name.endsWith('/')) fs.mkdirSync(file,{recursive:true});
      else {fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
    }
    fs.mkdirSync(project);
    fs.writeFileSync(path.join(project,'python_ocr_names.json'),JSON.stringify(reference.payload));
    for(const file of ['python_data.json','python_wild_data.json']) fs.copyFileSync(path.join(root,'tests/fixtures/frlg-script-tables/project',file),path.join(project,file));
    const report={timestamp:new Date().toISOString(),platform:os.version(),cpu:os.cpus()[0].model,referenceRevision:reference.reference_revision,
      measurement:'Same JSONL request and complete result/diagnostic response; sample 1 includes process startup, samples 2 and 3 use the same process but a fresh name session (no result cache). Assertions outside timing.',rows:[]};
    for(const id of ['unscoped-exact-alias-seeded-errors-and-unicode','all-630-encounter-tables']) {
      const row=reference.sessions.find(row=>row.id===id);
      const python=await measure(row,'python'),cpp=await measure(row,'cpp');report.rows.push({id,calls:row.calls.length,python,cpp});
      console.log(`${id}: Python ${python.milliseconds.map(x=>x.toFixed(3)).join('/')} ms; C++ ${cpp.milliseconds.map(x=>x.toFixed(3)).join('/')} ms`);
    }
    const release=path.join(root,'runtime/bin/Release');
    report.nativeSubsetFiles=['poke-runtime.exe','opencv_world4120.dll','licenses/RapidFuzz-LICENSE.txt'].map(name=>({name,bytes:fs.statSync(path.join(release,name)).size}));
    report.nativeSubsetBytes=report.nativeSubsetFiles.reduce((sum,file)=>sum+file.bytes,0);
    report.scope='Name-session module only; no inference/hardware or final Electron package. Existing combined executable requires OpenCV; RapidFuzz adds no DLL.';
    const output=path.join(root,'node_modules/.tmp/cpp-migration/ocr-names-performance.json');fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  } finally {fs.rmSync(directory,{recursive:true,force:true});}
})().catch(error=>{console.error(error);process.exitCode=1;});
