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
  const report={timestamp:new Date().toISOString(),cpu:os.cpus()[0].model,referenceRevision:reference.reference_revision,
    measurement:'Production matcher; three fresh services per method, each with one cold request and four warm requests. Python remains one-shot. Serial timing to usable result, exact output asserted outside timing.',rows:[]};
  for(const id of ['screen/5','screen/14','screen/11']) {
    const row=reference.cases.find(x=>x.id===id),params=request(row),measurements={id,python:[],cppCold:[],cppWarm:[]};
    for(let round=0;round<3;++round){
      let start=performance.now();const python=await oldMatch(params);
      measurements.python.push(performance.now()-start);assert.deepEqual(python,row.result,id);
      const matcher=new ImageLabelMatcher();
      try{for(let i=0;i<5;++i){start=performance.now();const actual=await matcher.match(params);
        measurements[i===0?'cppCold':'cppWarm'].push(performance.now()-start);assert.deepEqual(actual,row.result,id);}}
      finally{const exits=[...matcher.children].map(child=>new Promise(resolve=>child.once('exit',resolve)));matcher.close();await Promise.all(exits);}
    }
    report.rows.push(measurements);console.log(measurements);
  }
  report.workerFiles=['poke-runtime.exe','opencv_world4120.dll'].map(name=>({name,bytes:fs.statSync(path.join(root,'runtime/bin/Release',name)).size}));
  report.workerBytes=report.workerFiles.reduce((sum,file)=>sum+file.bytes,0);
  const output=path.join(root,'node_modules/.tmp/cpp-migration/image-label-performance.json');fs.mkdirSync(path.dirname(output),{recursive:true});fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');
})().catch(error=>{console.error(error);process.exitCode=1;});
