const {execFileSync}=require('node:child_process');
const fs=require('node:fs');
const path=require('node:path');
const os=require('node:os');
const assert=require('node:assert/strict');
const {NativeJsonl}=require('../tests/native-jsonl.cjs');
const reference=require('../tests/fixtures/blink/reference.json');
const root=path.resolve(__dirname,'..');
execFileSync('git',['diff','--quiet',reference.reference_revision,'--','runtime/python/blink_core.py','third_party/Project_Xs'],{cwd:root});
async function measure(row,kind){
  const start=performance.now();const worker=new NativeJsonl('blink',kind==='cpp'?{cwd:os.tmpdir()}:{cwd:os.tmpdir(),
    executable:process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe'),
    args:['-X','utf8','-u',path.join(root,'tools/benchmark-blink-reference.py')],env:{PYTHONDONTWRITEBYTECODE:'1'}});
  try {
    const milliseconds=[];for(let i=0;i<3;++i){const began=i===0?start:performance.now();const result=await worker.call('blink.recover',row.params);
      milliseconds.push(performance.now()-began);assert.deepEqual(result,row.result,kind+':'+row.id);}
    return {milliseconds,coldIncludesProcessStartup:true,exactResult:true};
  }finally{await worker.close();}
}
(async()=>{
  const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,referenceRevision:reference.reference_revision,
    measurement:'serial full JSONL recovery requests; first includes process startup, next two use the same worker; exact state/advance asserted',rows:[]};
  for(const id of ['recover/0/0','munchlax/0','noisy/0/100000']){
    const row=reference.cases.find(x=>x.id===id);const python=await measure(row,'python'),cpp=await measure(row,'cpp');report.rows.push({id,python,cpp});
    console.log(`${id}: Python ${python.milliseconds.map(x=>x.toFixed(3)).join('/')} ms; C++ ${cpp.milliseconds.map(x=>x.toFixed(3)).join('/')} ms`);
  }
  report.workerFiles=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(root,'runtime/bin/Release',name)).size}));
  report.workerBytes=report.workerFiles.reduce((sum,file)=>sum+file.bytes,0);
  const output=path.join(root,'node_modules/.tmp/cpp-migration/blink-performance.json');fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');
})().catch(error=>{console.error(error);process.exitCode=1;});
