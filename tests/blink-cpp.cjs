const {test}=require('node:test');
const assert=require('node:assert/strict');
const {spawnSync}=require('node:child_process');
const path=require('node:path');
const fs=require('node:fs');
const {createHash}=require('node:crypto');
const {NativeJsonl}=require('./native-jsonl.cjs');
const reference=require('./fixtures/blink/reference.json');
test('blink replay assets retain their frozen fingerprints',()=>{
  for(const asset of Object.values(reference.assets))assert.equal(createHash('sha256').update(fs.readFileSync(path.join(__dirname,'fixtures/blink',asset.file))).digest('hex'),asset.sha256);
});
test('native blink recovery matches frozen player, NPC, noisy and Munchlax states',async()=>{
  const worker=new NativeJsonl('blink');
  try {
    for(const row of reference.cases.filter(x=>x.kind==='recover')) {
      if(row.error)await assert.rejects(worker.call('blink.recover',row.params),error=>error.message===row.error.message,row.id);
      else assert.deepEqual(await worker.call('blink.recover',row.params),row.result,row.id);
    }
  }finally{await worker.close();}
});
test('native detector, timeline, image and full frame replay match frozen Python',()=>{
  const result=spawnSync(path.resolve(__dirname,'../runtime/build/Release/blink-tests.exe'),
    [path.join(__dirname,'fixtures/blink/reference.json')],{encoding:'utf8',windowsHide:true,timeout:30000,maxBuffer:4*1024*1024});
  assert.equal(result.status,0,result.stderr||result.error?.message);assert.match(result.stdout,/0 failures/);
});
