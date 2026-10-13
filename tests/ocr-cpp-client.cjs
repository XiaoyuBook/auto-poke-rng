const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {OcrClient}=require('../electron/ocr-client.cjs');
const reference=require('./fixtures/ocr/reference.json');
test('the production OCR client uses native inference when Python is unavailable',async t=>{
  const previous=process.env.AUTO_POKE_PYTHON;process.env.AUTO_POKE_PYTHON='Z:/python-not-installed.exe';
  const client=new OcrClient();t.after(async()=>{await client.close();if(previous===undefined)delete process.env.AUTO_POKE_PYTHON;else process.env.AUTO_POKE_PYTHON=previous;});
  for(const id of ['layout-zh-light24/reader','business-notes/all/0','business-stats/all/1']) {
    const row=reference.cases.find(x=>x.id===id);
    const image=fs.readFileSync(path.join(__dirname,'fixtures/ocr',reference.assets[row.image].file)).toString('base64');
    const result=await client.read(image,row.params.language||'',row.params);
    assert.deepEqual(result,row.result);
    assert.match(client.child.spawnfile,/poke-runtime\.exe$/i);
    assert.ok(client.child.spawnargs.includes('ocr'));
    assert.ok(!client.child.spawnargs.some(x=>/\.py$/i.test(x)));
  }
});

test('a missing native OCR executable fails explicitly',async()=>{
  const client=new OcrClient({executable:'Z:/no-native-runtime.exe'});
  await assert.rejects(client.start(),/OCR 原生运行时尚未构建/);
  assert.equal(client.child,null);
});

test('native OCR cancels in-flight inference and can immediately restart',async t=>{
  const client=new OcrClient();t.after(()=>client.close());await client.start();
  const row=reference.cases.find(x=>x.id==='shape-2200x768/reader');
  const input=fs.readFileSync(path.join(__dirname,'fixtures/ocr',reference.assets[row.image].file)).toString('base64');
  const pending=client.read(input);const rejected=assert.rejects(pending,/关闭/);
  await new Promise(setImmediate);assert.equal(client.pending.size,1);
  await client.close();await rejected;
  const blank=fs.readFileSync(path.join(__dirname,'fixtures/ocr/layout-negative-0.png')).toString('base64');
  assert.deepEqual(await client.read(blank),{text:'',confidence:0});
});
