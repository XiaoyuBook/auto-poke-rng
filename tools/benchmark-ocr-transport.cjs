const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {NativeJsonl}=require('../tests/native-jsonl.cjs');
const {OcrClient}=require('../electron/ocr-client.cjs');
const reference=require('../tests/fixtures/ocr/reference.json');
const root=path.resolve(__dirname,'..');
const median=values=>[...values].sort((a,b)=>a-b)[Math.floor(values.length/2)];
(async()=>{
  const source=new NativeJsonl('script-frame-source',{executable:path.join(root,'runtime/build/Release/script-frame-source.exe'),args:[]});
  const ocr=new OcrClient();
  const report={measurement:'Persistent native publisher -> Electron OcrClient -> persistent native OCR, includes image preparation and both IPC hops; alternating warm requests, exact result equality',rows:[]};
  try {
    await ocr.start();
    const cases=['layout-zh-light24/reader','screen-ja-0-small12/reader','business-stats/all/1'].map(id=>{
      const row=reference.cases.find(x=>x.id===id);return {...row,path:path.join(root,'tests/fixtures/ocr',reference.assets[row.image].file)};
    });
    cases.push({id:'large-frame/starter_battle',path:path.join(root,'tests/fixtures/ocr/shape-2200x768.png'),params:{operation:'text',field:'starter_battle'}});
    cases.push({id:'720p-frame/starter_battle',path:path.join(root,'tests/fixtures/image-labels/collection-1280x720.png'),params:{operation:'text',field:'starter_battle'}});
    for(const row of cases) {
      const {id}=row;
      const video=await source.call('start',{path:row.path});
      let expected=row.result;
      const samples={png:[],shared:[]};
      for(let round=0;round<6;++round)for(const transport of (round%2?['shared','png']:['png','shared'])) {
        const start=performance.now();
        const input=await source.call('snapshot',{transport});
        const result=transport==='png'?await ocr.read(input.imageBase64,'',row.params):await ocr.readShared(input.sharedImage,'',row.params);
        const totalMs=performance.now()-start;
        if(expected===undefined)expected=result;
        assert.deepEqual(result,expected);
        if(round) samples[transport].push({totalMs,prepareMs:input.prepareMs,requestBytes:Buffer.byteLength(JSON.stringify(input))});
      }
      const medians=Object.fromEntries(Object.entries(samples).map(([name,rows])=>[name,{totalMs:median(rows.map(x=>x.totalMs)),prepareMs:median(rows.map(x=>x.prepareMs)),requestBytes:median(rows.map(x=>x.requestBytes))}]));
      report.rows.push({id,width:video.width,height:video.height,samples,medians,exactResult:expected});console.log(id,medians);
    }
    const output=path.join(root,'docs/evidence/performance-fixes-ocr-transport-2026-10-16.json');
    fs.writeFileSync(output,JSON.stringify(report,null,2)+'\n');console.log(output);
  } finally {await ocr.close();await source.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
