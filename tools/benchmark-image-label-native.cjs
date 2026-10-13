const {spawn,execFileSync}=require('node:child_process');
const fs=require('node:fs');
const path=require('node:path');
const os=require('node:os');
const assert=require('node:assert/strict');
const {ImageLabelMatcher}=require('../electron/image-label-matcher.cjs');
const {request,reference}=require('../tests/image-label-fixtures.cjs');
const root=path.resolve(__dirname,'..');
execFileSync('git',['diff','--quiet',reference.reference_revision,'--','runtime/python/image_label_preview.py','runtime/python/easycon/native/image_labels.py'],{cwd:root});
function oldMatch(params){return new Promise((resolve,reject)=>{
  const child=spawn(process.env.AUTO_POKE_REFERENCE_PYTHON||path.join(root,'.deps/script-python/Scripts/python.exe'),
    ['-X','utf8','-u',path.join(root,'runtime/python/image_label_preview.py')],{cwd:os.tmpdir(),windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,PYTHONDONTWRITEBYTECODE:'1'}});
  let output='',error='';child.on('error',reject);child.stdin.on('error',reject);
  child.stdout.setEncoding('utf8');child.stdout.on('data',s=>output+=s);child.stderr.setEncoding('utf8');child.stderr.on('data',s=>error+=s);
  child.on('close',code=>{try{assert.equal(code,0,error);const result=JSON.parse(output);assert.equal(result.ok,true);resolve(result.result);}catch(e){reject(e);}});
  child.stdin.end(JSON.stringify(params));
});}
(async()=>{
  const matcher=new ImageLabelMatcher();
  const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,referenceRevision:reference.reference_revision,
    measurement:'serial complete one-shot workers, all trials include process startup; exact output asserted',rows:[]};
  try {
    for(const id of ['screen/5','screen/14','screen/11']) {
      const row=reference.cases.find(x=>x.id===id),params=request(row),measurements={id,python:[],cpp:[]};
      for(const kind of ['python','cpp'])for(let i=0;i<3;++i){const start=performance.now();const actual=await (kind==='python'?oldMatch(params):matcher.match(params));
        measurements[kind].push(performance.now()-start);assert.deepEqual(actual,row.result,kind+':'+id);}
      report.rows.push(measurements);console.log(measurements);
    }
    report.workerFiles=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(root,'runtime/bin/Release',name)).size}));
    report.workerBytes=report.workerFiles.reduce((sum,file)=>sum+file.bytes,0);
    const output=path.join(root,'node_modules/.tmp/cpp-migration/image-label-performance.json');fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');
  }finally{matcher.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
