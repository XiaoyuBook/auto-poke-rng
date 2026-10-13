// Development benchmark only: frozen old worker vs official C++ inference.
const {execFileSync}=require('node:child_process');
const fs=require('node:fs');
const path=require('node:path');
const os=require('node:os');
const assert=require('node:assert/strict');
const {NativeJsonl}=require('../tests/native-jsonl.cjs');
const reference=require('../tests/fixtures/ocr/reference.json');
const root=path.resolve(__dirname,'..');
execFileSync('git',['diff','--quiet',reference.reference_revision,'--','runtime/python/ocr_service.py','runtime/python/easycon/native/ocr.py',
  'runtime/python/automation_ocr.py','runtime/python/auto_bdsp_rng/automation/auto_rng/pokemon_info_ocr.py','runtime/python/auto_bdsp_rng/automation/auto_rng/ocr_regions.py'],{cwd:root});
async function measure(row,kind) {
  const start=performance.now();
  const worker=new NativeJsonl('ocr',kind==='cpp'?{cwd:os.tmpdir()}:{cwd:os.tmpdir(),executable:process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe'),
    args:['-X','utf8','-u',path.join(root,'runtime/python/ocr_service.py')],env:{PYTHONUTF8:'1',PYTHONDONTWRITEBYTECODE:'1'}});
  try {
    const imageBase64=fs.readFileSync(path.join(root,'tests/fixtures/ocr',reference.assets[row.image].file)).toString('base64');
    const milliseconds=[];
    for(let i=0;i<3;++i) {
      const began=i===0?start:performance.now();
      const result=await worker.call('ocr.inspect',{...row.params,imageBase64});
      milliseconds.push(performance.now()-began);assert.deepEqual(result,row.result,kind+':'+row.id);
    }
    return {milliseconds,coldIncludesProcessStartup:true,exactResult:true};
  }finally{await worker.close();}
}
(async()=>{
  const report={timestamp:new Date().toISOString(),platform:os.version(),cpu:os.cpus()[0].model,referenceRevision:reference.reference_revision,
    measurement:'serial full JSONL requests, first includes startup, then two warm requests; exact equality asserted before reporting',rows:[]};
  for(const id of ['layout-zh-light24/reader','screen-ja-0-small12/reader','business-stats/all/1']) {
    const row=reference.cases.find(x=>x.id===id);const python=await measure(row,'python'),cpp=await measure(row,'cpp');
    report.rows.push({id,python,cpp});console.log(`${id}: Python ${python.milliseconds.map(x=>x.toFixed(3)).join('/')} ms; C++ ${cpp.milliseconds.map(x=>x.toFixed(3)).join('/')} ms; exact result`);
  }
  const release=path.join(root,'runtime/bin/Release');
  report.nativeSubsetFiles=fs.readdirSync(release,{recursive:true}).filter(name=>fs.statSync(path.join(release,name)).isFile()).map(name=>({name,bytes:fs.statSync(path.join(release,name)).size}));
  report.nativeSubsetBytes=report.nativeSubsetFiles.reduce((s,f)=>s+f.bytes,0);
  const output=path.join(root,'node_modules/.tmp/cpp-migration/ocr-performance.json');fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
})().catch(error=>{console.error(error);process.exitCode=1;});
