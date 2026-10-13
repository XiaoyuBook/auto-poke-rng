const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {createHash}=require('node:crypto');
const {spawnSync}=require('node:child_process');
const {NativeJsonl}=require('./native-jsonl.cjs');
const root=path.resolve(__dirname,'fixtures/ocr');
const reference=JSON.parse(fs.readFileSync(path.join(root,'reference.json'),'utf8'));

test('native OCR matches frozen production text, boxes, scores, ROI and BDSP business results',async t=>{
  const assets={};
  for(const [key,entry] of Object.entries(reference.assets)) {
    const data=fs.readFileSync(path.join(root,entry.file));
    assert.equal(createHash('sha256').update(data).digest('hex'),entry.sha256,key);
    assets[key]=data.toString('base64');
  }
  const worker=new NativeJsonl('ocr');t.after(()=>worker.close());await worker.ready;
  for(const row of reference.cases) {
    await t.test(row.id,async()=>{
      const result=worker.call(row.method,{...row.params,imageBase64:assets[row.image]});
      if(row.error)await assert.rejects(result,error=>error.message===row.error.message,JSON.stringify(row.error));
      else assert.deepEqual(await result,row.result);
    });
  }
});

test('native OCR business rules retain frozen Unicode, numeric and crop decisions',()=>{
  const result=spawnSync(path.resolve(__dirname,'../runtime/build/Release/ocr-business-tests.exe'),[path.join(root,'business-reference.json')],{encoding:'utf8',windowsHide:true,timeout:30000});
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.match(result.stdout,/202 frozen OCR business cases; 0 failures/);
});

test('invalid native OCR requests report protocol errors without poisoning later requests',async t=>{
  const worker=new NativeJsonl('ocr');t.after(()=>worker.close());
  await assert.rejects(worker.call('ocr.inspect',{}),/OCR 请求无效/);
  await assert.rejects(worker.call('ocr.inspect',{imageBase64:'!!!!'}),/有效的 Base64/);
  await assert.rejects(worker.call('ocr.inspect',{imageBase64:'YWJj'}),/OCR 图像无效/);
  const imageBase64=fs.readFileSync(path.join(root,'layout-negative-0.png')).toString('base64');
  assert.deepEqual(await worker.call('ocr.inspect',{imageBase64}),{text:'',confidence:0});
});
