const {spawn,execFileSync}=require('node:child_process');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const {playback}=require('../tests/bdsp-tid-fixture.cjs');
const reference=loadFixture('bdsp-tid-host-reference.zip').reference;
const root=path.resolve(__dirname,'..'),directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 TID性能对照-'));
const python=process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
(async()=>{
  try{
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python','runtime/clients','third_party/Project_Xs'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const[name,bytes]of Object.entries(archive)){
      const file=path.join(directory,name);if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
    }
    const frames=playback(directory);
    const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),referenceRevision:reference.reference_revision,
      scope:'Three alternating new processes per language/input. Identical production Session/JSONL plus deterministic camera and clocks; 31,534 image reads, real OpenCV detector/recovery, ID generation and waiting arithmetic. External scripts receive null replies. Every protocol event matches the frozen old host exactly. Timed wall duration includes process startup/output; virtual game time is not a performance claim. Native replay binary contains the same production host code; it is not the shipping executable or final app. OS caches uncontrolled; no persistent-process mode for one-shot workflows.',rows:[]};
    for(const identifier of ['script-to-name','zero-wait']){
      const row=reference.cases.find(row=>row.id===identifier),timings={python:[],cpp:[]};
      for(let iteration=0;iteration<3;iteration++)for(const native of [false,true]){
        let readyMs,totalMs;const events=[],started=performance.now();
        const program=native?path.join(root,'runtime/build/Release/bdsp-tid-session-replay.exe'):python;
        const args=native?['--fixture',frames]:['-X','utf8','-u',path.join(root,'tools/bdsp-tid-reference-host.py'),directory,frames];
        const child=spawn(program,args,{cwd:directory,windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,OPENCV_LOG_LEVEL:'ERROR',PYTHONUTF8:'1',PYTHONDONTWRITEBYTECODE:'1'}});
        child.stdin.on('error',()=>{});let stderr='',buffer='';child.stderr.setEncoding('utf8');child.stderr.on('data',data=>stderr+=data);child.stdout.setEncoding('utf8');
        await new Promise((resolve,reject)=>{
          const timer=setTimeout(()=>{child.kill();reject(Error('benchmark timeout'));},60000);
          child.once('error',error=>{clearTimeout(timer);reject(error);});
          child.once('close',code=>{clearTimeout(timer);code===0?resolve():reject(Error(stderr+' exit '+code));});
          child.stdout.on('data',data=>{
            buffer+=data;let end;while((end=buffer.indexOf('\n'))>=0){
              const event=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);
              if(event.event==='runtime.ready'||event.event==='replay.stats')continue;
              if(event.event==='ready')readyMs=performance.now()-started;
              events.push(event);
              if(event.event==='request')child.stdin.write(JSON.stringify({id:event.id,result:null})+'\n');
              if(event.event==='done'){totalMs=performance.now()-started;child.stdin.end();}
            }
          });
          child.stdin.write(JSON.stringify(row.config)+'\n');
        });
        assert.deepEqual(events,row.expected.events);timings[native?'cpp':'python'].push({readyMs,totalMs});
      }
      report.rows.push({identifier,timings,exactEvents:row.expected.events.length});console.log(JSON.stringify(report.rows.at(-1)));
    }
    report.files=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(root,'runtime/bin/Release',name)).size}));
    report.nativeSubsetBytes=report.files.reduce((sum,row)=>sum+row.bytes,0);
    const output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-tid-performance.json');fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  }finally{await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
})().catch(error=>{console.error(error);process.exitCode=1;});
