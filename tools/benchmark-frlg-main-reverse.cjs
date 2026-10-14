// Development-only oracle. Both production hosts receive the same frozen ECS
// text and sidecars; assertions are outside the measured request interval.
const {spawn,execFileSync}=require('node:child_process');
const {createInterface}=require('node:readline');
const {unzipSync}=require('fflate');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {loadFixture}=require('../tests/frlg-generator-fixture.cjs');
const {reference}=loadFixture('frlg-main-reverse-reference.zip');
const root=path.resolve(__dirname,'..');
const directory=fs.mkdtempSync(path.join(os.tmpdir(),'主反查 性能对照-'));
const project=path.join(directory,'project');
const release=path.join(root,'runtime/bin/Release');
async function measure(row,kind) {
  const start=performance.now();let runStart,completed,stderr='';
  const executable=kind==='cpp'?path.join(release,'poke-runtime.exe'):
    process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe');
  const args=kind==='cpp'?['--role','script','--run']:['-X','utf8','-u',path.join(directory,'reference/runtime/python/script_host.py')];
  const child=spawn(executable,args,{cwd:directory,windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,PYTHONDONTWRITEBYTECODE:'1',OPENCV_LOG_LEVEL:'ERROR'}});
  const reader=createInterface({input:child.stdout}),events=[];
  const config={text:row.text,name:'主反查.ecs',scriptDir:project,rootDirectory:project};
  child.stderr.setEncoding('utf8');child.stderr.on('data',value=>stderr+=value);
  await new Promise((resolve,reject)=>{
    const timer=setTimeout(()=>{child.kill();reject(Error('main reverse benchmark timeout'));},60000);
    child.once('error',error=>{clearTimeout(timer);reject(error);});
    child.once('exit',code=>{clearTimeout(timer);code||completed===undefined?reject(Error(`exit ${code}: ${stderr}`)):resolve();});
    reader.on('line',line=>{
      try {
        const event=JSON.parse(line);
        if(event.event==='runtime.ready') {child.stdin.write(JSON.stringify(config)+'\n');return;}
        if(event.event==='script.started')runStart=performance.now();
        if(event.event==='script.done')completed=performance.now();
        if(event.event!=='script.progress')events.push(event);
        if(event.event==='request')child.stdin.write(JSON.stringify({id:event.id,result:{}})+'\n');
        if(event.event==='script.done')child.stdin.end();
      }catch(error){child.kill();reject(error);}
    });
    if(kind==='python')child.stdin.write(JSON.stringify(config)+'\n');
  });
  reader.close();assert.equal(stderr,'');assert.deepEqual(events,row.events);
  return {totalMs:completed-start,executionMs:completed-runStart,exactEvents:true};
}
(async()=>{
  try {
    const archive=unzipSync(execFileSync('git',['archive','--format=zip',reference.reference_revision,'runtime/python','runtime/clients'],{cwd:root,maxBuffer:64*1024*1024}));
    for(const [name,bytes]of Object.entries(archive)) {
      const file=path.join(directory,'reference',name);
      if(name.endsWith('/'))fs.mkdirSync(file,{recursive:true});
      else{fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,bytes);}
    }
    fs.mkdirSync(project);fs.copyFileSync(path.join(root,'tests/fixtures/frlg-script-tables/project/seed_tables.json'),path.join(project,'seed_tables.json'));
    for(const name of ['python_vote.json','python_main_reverse.json'])fs.writeFileSync(path.join(project,name),'{}');
    const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,platform:os.version(),referenceRevision:reference.reference_revision,
      measurement:'Same production JSONL script host input; process spawn to script.done and script.started to script.done. Three fresh processes per language, alternating Python/C++. OS cache is uncontrolled; these are repeated production runs, not a persistent-host cache benchmark. Controller requests acknowledged by the same deterministic mock. Exact full non-progress events checked outside timing.',rows:[]};
    for(const id of ['generated-formal','recorded-caterpie-bridge']) {
      const row=reference.runs.find(row=>row.id===id),python=[],cpp=[];
      for(let i=0;i<3;++i){python.push(await measure(row,'python'));cpp.push(await measure(row,'cpp'));}
      report.rows.push({id,python,cpp});
      console.log(`${id}: Python ${python.map(x=>x.totalMs.toFixed(3)).join('/')} ms; C++ ${cpp.map(x=>x.totalMs.toFixed(3)).join('/')} ms`);
    }
    report.nativeSubsetFiles=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(release,name)).size}));
    report.projectDataFiles=['seed_tables.json','python_vote.json','python_main_reverse.json'].map(name=>({name,bytes:fs.statSync(path.join(project,name)).size}));
    report.nativeSubsetBytes=report.nativeSubsetFiles.reduce((sum,file)=>sum+file.bytes,0);
    report.scope='Scanner/script-host subset only. No inference or physical hardware; not a final Electron distribution. Existing combined executable requires OpenCV; this stage adds no DLL.';
    const output=path.join(root,'node_modules/.tmp/cpp-migration/main-reverse-performance.json');fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  }finally{await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
})().catch(error=>{console.error(error);process.exitCode=1;});
