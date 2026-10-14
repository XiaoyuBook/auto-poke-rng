// Compare old/native one-shot calibration protocol with identical fixed camera
// pixels and scripted OCR replies. This measures service/transport overhead,
// not OCR accuracy, game timing or full-app performance.
const {spawn,execFileSync}=require('node:child_process');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {startWorker}=require('../electron/automation-worker.cjs');
const {NativeJsonl}=require('../tests/native-jsonl.cjs');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const reference=loadFixture('bdsp-services-reference.zip').reference;
const root=path.resolve(__dirname,'..'),directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 校准对照-'));
const python=process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
async function exited(child){
  if(!child.pid||child.exitCode!==null||child.signalCode!==null)return;
  await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('benchmark worker exit timeout'));},5000);
    child.once('exit',()=>{clearTimeout(timer);resolve();});});
}
(async()=>{
  let publisher;
  try{
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python','runtime/clients'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const[name,bytes]of Object.entries(archive)){
      const file=path.join(directory,name);if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});
      else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
    }
    publisher=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
    const video=await publisher.call('start',{path:path.join(root,'tests/fixtures/ocr/layout-en-light24.png')});
    const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),referenceRevision:reference.reference_revision,
      scope:'Three alternating new-process production JSONL requests per language/input. Timed from worker start to ready/parsed result; includes PNG encoding, IPC and the original 100ms polling interval. Fixed shared frame and scripted OCR replies. Request sequence, PNG bytes and ready event exact. Real measured intervals are dynamic, checked for finiteness/nonnegativity and exact threshold rounding; fixed-clock service parity covers their arithmetic. No OS cache control, no warm-process or whole-app/hardware claim.',rows:[]};
    for(const species of [150,387]){
      const timings={python:[],cpp:[]};let expectedRequests;
      for(let iteration=0;iteration<3;iteration++)for(const native of [false,true]){
        let child,readyMs;const requests=[],events=[],started=performance.now();
        const worker=startWorker({command:'calibrate',species,video},{
          spawnProcess:(program,args,options)=>child=spawn(native?program:python,native?args:['-X','utf8','-u',path.join(directory,'runtime/python/automation_host.py')],
            {...options,env:{...options.env,PYTHONDONTWRITEBYTECODE:'1',PYTHONUTF8:'1',PYTHONPATH:path.join(root,'third_party/Project_Xs/src')}}),
          event:event=>{events.push(event);if(event.event==='ready')readyMs=performance.now()-started;},
          request:async(method,params)=>{requests.push({method,params});return {text:requests.length===1?(species===150?'出现了！':'去吧'):(species===150?'上吧':'战斗')};}
        });
        try{
          const result=await worker.done,totalMs=performance.now()-started;
          assert.equal(result.status,'completed',result.message);assert.deepEqual(events,[{event:'ready'}]);assert.equal(requests.length,2);
          if(expectedRequests)assert.deepEqual(requests,expectedRequests);else expectedRequests=requests;
          assert.ok(Number.isFinite(result.result.interval)&&result.result.interval>=0);
          assert.equal(result.result.suggested,Number((result.result.interval*1.2).toFixed(3)));
          timings[native?'cpp':'python'].push({readyMs,totalMs,result:result.result});
        }finally{await worker.stop();await exited(child);}
      }
      report.rows.push({species,timings,exactRequests:true});console.log(JSON.stringify({species,timings}));
    }
    report.files=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(root,'runtime/bin/Release',name)).size}));
    report.nativeSubsetBytes=report.files.reduce((sum,row)=>sum+row.bytes,0);
    const output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-calibrate-performance.json');
    fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  }finally{await publisher?.close();await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
})().catch(error=>{console.error(error);process.exitCode=1;});
