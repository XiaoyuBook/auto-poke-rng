const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {OcrClient}=require('../electron/ocr-client.cjs');
const reference=require('../tests/fixtures/ocr/reference.json');
const root=path.resolve(__dirname,'..');
const median=values=>[...values].sort((a,b)=>a-b)[Math.floor(values.length/2)];
(async()=>{
  const ocr=new OcrClient();
  const report={measurement:'Persistent production OcrClient, same PNG sent once per field versus once per page; includes JSON transport, decode and inference. Alternating 1 warmup + 5 samples, exact field-result equality.',rows:[]};
  try {
    await ocr.start();
    for(const [id,fields] of [['business-notes/all/0',['nature','characteristic']],['business-stats/all/1',['hp','attack','defense','sp_attack','sp_defense','speed']]]) {
      const row=reference.cases.find(x=>x.id===id),input=fs.readFileSync(path.join(root,'tests/fixtures/ocr',reference.assets[row.image].file)).toString('base64');
      const samples={individual:[],page:[]};let expected;
      for(let round=0;round<6;++round)for(const mode of (round%2?['page','individual']:['individual','page'])) {
        const start=performance.now();let result;
        if(mode==='page')result=await ocr.read(input,'',{...row.params,operation:'fields',fields});
        else {result={results:[]};for(const field of fields)result.results.push({field,...await ocr.read(input,'',{...row.params,operation:'field',field})});}
        const elapsed=performance.now()-start;
        if(!expected)expected=result;assert.deepEqual(result,expected);
        if(round)samples[mode].push(elapsed);
      }
      const medians=Object.fromEntries(Object.entries(samples).map(([mode,values])=>[mode,median(values)]));
      report.rows.push({id,fields,requestsBefore:fields.length,requestsAfter:1,samples,medians,exactResult:expected});console.log(id,medians);
    }
    fs.writeFileSync(path.join(root,'docs/evidence/performance-fixes-ocr-regions-2026-10-16.json'),JSON.stringify(report,null,2)+'\n');
  } finally {await ocr.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
