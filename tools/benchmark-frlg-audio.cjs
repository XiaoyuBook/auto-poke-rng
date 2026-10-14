const {spawn,execFileSync}=require('node:child_process');
const {createInterface}=require('node:readline');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const {NativeJsonl}=require('../tests/native-jsonl.cjs');
const fixture=loadFixture('frlg-audio-reference.zip'),{reference}=fixture;
const root=path.resolve(__dirname,'..'),directory=fs.mkdtempSync(path.join(os.tmpdir(),'音频 性能对照-'));
const rows=reference.cases.filter(row=>['opponent-with-comparison','late-opponent','post-cutoff-excluded'].includes(row.id));
(async()=>{
  let child,worker,reader;
  try{
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python','runtime/clients'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const [name,bytes]of Object.entries(archive)){const file=path.join(directory,name);if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}}
    const blobs=path.join(directory,'blobs');fs.mkdirSync(blobs);
    for(const hash of new Set([...Object.values(reference.references),...rows.map(row=>row.params.actual.blob)]))fs.writeFileSync(path.join(blobs,hash),fixture.blob(hash));
    let reply,rejectReply,ready;
    const started=performance.now(),initialized=new Promise(resolve=>ready=resolve);
    child=spawn(process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe'),['-X','utf8','-u',path.join(__dirname,'benchmark-frlg-audio-reference.py'),directory],{windowsHide:true,stdio:['pipe','pipe','pipe']});
    let stderr='';child.stderr.setEncoding('utf8');child.stderr.on('data',text=>stderr+=text);child.once('error',error=>{rejectReply?.(error);ready(error);});
    child.once('exit',code=>{rejectReply?.(Error(`audio oracle exit ${code}: ${stderr}`));});
    reader=createInterface({input:child.stdout});reader.on('line',line=>{const result=JSON.parse(line);if(result.event)ready();else reply(result);});
    await initialized;const pythonStartupMs=performance.now()-started;
    const cppStarted=performance.now();worker=new NativeJsonl('script');await worker.ready;const cppStartupMs=performance.now()-cppStarted;
    const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),referenceRevision:reference.reference_revision,pythonStartupMs,cppStartupMs,
      scope:'Window-kernel JSONL requests only, not script wait time or final application. Both read the identical PCM and WAV files for each request, construct packets and evaluate the same frozen window. 3 alternating requests; first request distinguished from warm process requests. OS cache uncontrolled. Exact published results checked outside timing.',rows:[]};
    for(const row of rows){
      const params={blobs,references:reference.references,kind:row.kind,params:row.params},python=[],cpp=[];
      for(let i=0;i<3;i++){
        let start=performance.now();
        const expected=await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('audio benchmark timeout'));},30000);reply=value=>{clearTimeout(timer);resolve(value);};rejectReply=reject;child.stdin.write(JSON.stringify(params)+'\n');});
        python.push(performance.now()-start);assert.deepEqual(expected,row.expected);
        start=performance.now();const actual=await worker.call('script.audio_diagnostic',params);cpp.push(performance.now()-start);assert.deepEqual(actual,row.expected);
      }
      report.rows.push({id:row.id,pythonMs:python,cppMs:cpp,exactPublishedResult:true});console.log(`${row.id}: Python ${python.map(x=>x.toFixed(3)).join('/')} ms; C++ ${cpp.map(x=>x.toFixed(3)).join('/')} ms`);
    }
    assert.equal(stderr,'');assert.equal(worker.stderr,'');
    const release=path.join(root,'runtime/bin/Release');report.files=['poke-runtime.exe','opencv_world4120.dll','frlg-audio/shiny-effect-original.wav','frlg-audio/shiny-effect-enhanced.wav'].map(name=>({name,bytes:fs.statSync(path.join(release,name)).size}));report.nativeSubsetBytes=report.files.reduce((sum,row)=>sum+row.bytes,0);
    const output=path.join(root,'node_modules/.tmp/cpp-migration/audio-performance.json');fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  }finally{
    if(child){child.stdin.end();if(child.exitCode===null)await new Promise(resolve=>{const timer=setTimeout(()=>{child.kill();resolve();},3000);child.once('exit',()=>{clearTimeout(timer);resolve();});});}
    reader?.close();await worker?.close();await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
})().catch(error=>{console.error(error);process.exitCode=1;});
