// Same production worker protocol and inputs, frozen Python versus native C++.
const {spawn,execFileSync}=require('node:child_process');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {startWorker}=require('../electron/automation-worker.cjs');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const reference=loadFixture('bdsp-utilities-reference.zip').reference;
const root=path.resolve(__dirname,'..'),directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 性能对照-'));
const python=process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
const selected=['delay/mean/weighted/weights','delay/dense_interval/weighted/tie','tid/edge-0-4','tid/edge-3-4097','tid/ui-upper-bound'];
async function exited(child){
  if(!child.pid||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('benchmark worker exit timeout'));},5000);
    child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
(async()=>{
  try{
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const[name,bytes]of Object.entries(archive)){
      const file=path.join(directory,name);if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});
      else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
    }
    const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),referenceRevision:reference.reference_revision,
      scope:'Three alternating new-process production JSONL requests per language/input. Timed from worker start to parsed result; includes startup, calculation and JSON transport. Equality comparison and process cleanup are outside timing. Workers are one-shot, so there is no production warm-process metric. OS file cache uncontrolled. No hardware or full-app performance claim.',rows:[]};
    for(const id of selected){
      const row=reference.cases.find(row=>row.id===id),pythonMs=[],cppMs=[];
      for(let i=0;i<3;i++)for(const native of [false,true]){
        let child;
        const started=performance.now();
        const worker=startWorker(row.config,{spawnProcess:(program,args,options)=>child=spawn(native?program:python,
          native?args:['-X','utf8','-u',path.join(directory,'runtime/python/automation_host.py')],
          {...options,env:{...options.env,PYTHONDONTWRITEBYTECODE:'1',PYTHONUTF8:'1'}})});
        try{
          const result=await worker.done,elapsed=performance.now()-started;
          (native?cppMs:pythonMs).push(elapsed);assert.deepEqual(result,{status:'completed',result:row.expected.result});
        }finally{await worker.stop();await exited(child);}
      }
      report.rows.push({id,pythonMs,cppMs,exactResult:true});
      console.log(`${id}: Python ${pythonMs.map(x=>x.toFixed(3)).join('/')} ms; C++ ${cppMs.map(x=>x.toFixed(3)).join('/')} ms`);
    }
    const release=path.join(root,'runtime/bin/Release');
    report.files=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(release,name)).size}));
    report.nativeSubsetBytes=report.files.reduce((sum,row)=>sum+row.bytes,0);
    const output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-utilities-performance.json');
    fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  }finally{await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
})().catch(error=>{console.error(error);process.exitCode=1;});
