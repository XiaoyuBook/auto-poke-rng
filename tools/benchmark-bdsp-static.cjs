const {spawn,execFileSync}=require('node:child_process');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const reference=loadFixture('bdsp-static-host-reference.zip').reference;
const root=path.resolve(__dirname,'..'),directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 定点性能对照-'));
const python=process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
(async()=>{
  try{
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python','runtime/clients','third_party/Project_Xs'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const[name,bytes]of Object.entries(archive)){
      const file=path.join(directory,name);if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
    }
    const images={};for(const name of ['open-frame','closed-frame','screen']){images[name]=path.join(directory,name+'.png');fs.copyFileSync(path.join(root,'tests/fixtures/blink',name+'.png'),images[name]);}
    const frames=path.join(directory,'定点帧.json');fs.writeFileSync(frames,JSON.stringify({images,frames:loadFixture('bdsp-capture-reference.zip').reference.cases.find(row=>row.id===reference.capture_source).input.frames}));
    const stats={HP:150,攻击:100,防御:90,特攻:110,特防:80,速度:120};
    const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),referenceRevision:reference.reference_revision,
      scope:'Three alternating fresh processes per language/input. Identical production Session/JSONL, 19,019 real OpenCV image reads/recovery, Runner/waiting/shiny/reverse, fixed clocks/camera/script scheduler and external OCR/search/script answers. Every event exactly matches the frozen old host. Includes startup/output, not virtual game duration or real OCR/control latency. Same-code replay EXE, not final package. OS caches uncontrolled; one-shot workflow has no persistent-process mode.',rows:[]};
    for(const identifier of ['known-miss','reverse-after-miss']){
      const row=reference.cases.find(row=>row.id===identifier),timings={python:[],cpp:[]};
      for(let iteration=0;iteration<3;iteration++)for(const native of [false,true]){
        let readyMs,totalMs;const events=[],started=performance.now(),counts={};
        const child=spawn(native?path.join(root,'runtime/build/Release/bdsp-static-session-replay.exe'):python,
          native?['--fixture',frames]:['-X','utf8','-u',path.join(root,'tools/bdsp-static-reference-host.py'),directory,frames],
          {cwd:directory,windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,OPENCV_LOG_LEVEL:'ERROR',PYTHONUTF8:'1',PYTHONDONTWRITEBYTECODE:'1'}});
        child.stdin.on('error',()=>{});let stderr='',buffer='';child.stderr.setEncoding('utf8');child.stderr.on('data',data=>stderr+=data);child.stdout.setEncoding('utf8');
        await new Promise((resolve,reject)=>{
          const timer=setTimeout(()=>{child.kill();reject(Error('benchmark timeout'));},60000);
          child.once('error',error=>{clearTimeout(timer);reject(error);});
          child.once('close',code=>{clearTimeout(timer);code===0?resolve():reject(Error(stderr+' exit '+code));});
          child.stdout.on('data',data=>{
            buffer+=data;let end;while((end=buffer.indexOf('\n'))>=0){
              const event=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);
              if(event.event==='runtime.ready'||event.event==='replay.stats')continue;
              if(event.event==='ready')readyMs=performance.now()-started;events.push(event);
              if(event.event==='request'){
                const {method,params}=event;counts[method]=(counts[method]||0)+1;let result=null;
                if(method==='delay_profile')result={config:{strategy:'fixed',baseline_delay:100},samples:[]};
                else if(method==='search')result=[{advances:params.reverse?105:103,pid:'F1234567',ec:'00000000',ivs:[31,31,31,31,31,31],stats:Object.values(stats),nature:3}];
                else if(method==='ocr'){
                  if(params.operation==='notes')result={nature:'固执',characteristic:'经常睡午觉',characteristic_match_failed:false};
                  else if(params.operation==='stats')result={stats:params.expansion>=(row.options.expansion||0)?stats:{}};
                  else result={text:params.field==='shiny_dialog'?(counts.ocr===1?'出现了！':'去吧'):''};
                }
                child.stdin.write(JSON.stringify({id:event.id,result})+'\n');
              }
              if(event.event==='done'){totalMs=performance.now()-started;child.stdin.end();}
            }
          });
          child.stdin.write(JSON.stringify(row.config)+'\n');
        });
        assert.equal(events.length,row.expected.events.length);for(let index=0;index<events.length;index++)assert.deepEqual(events[index],row.expected.events[index],identifier+' event '+index);
        timings[native?'cpp':'python'].push({readyMs,totalMs});
      }
      report.rows.push({identifier,timings,exactEvents:row.expected.events.length});console.log(JSON.stringify(report.rows.at(-1)));
    }
    report.files=['poke-runtime.exe','opencv_world4120.dll','onnxruntime.dll','onnxruntime_providers_shared.dll'].map(name=>({name,bytes:fs.statSync(path.join(root,'runtime/bin/Release',name)).size}));
    report.workerSubsetBytes=report.files.slice(0,2).reduce((sum,row)=>sum+row.bytes,0);
    const output=path.join(root,'node_modules/.tmp/cpp-migration/bdsp-static-performance.json');fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  }finally{await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
})().catch(error=>{console.error(error);process.exitCode=1;});
