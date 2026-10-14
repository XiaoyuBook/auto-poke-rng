const {test}=require('node:test');
const assert=require('node:assert/strict');
const path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const reference=require('./fixtures/frlg-vote-reference.json');
test('native Vote preserves sequential calculations, every callback and complete common-region state',async t=>{
  const worker=new NativeJsonl('script');
  try {
    for(const row of reference.sessions)await t.test(row.id,async()=>{
      const params={root:row.with_seed?path.resolve(__dirname,'fixtures/frlg-script-tables/project'):'',calls:row.calls.map(({name,args})=>({name,args}))};
      const expected={calls:row.calls.map(({result,error})=>error?{error}:{result}),state:row.state};
      assert.deepEqual(await worker.call('script.vote',params),expected);
      assert.deepEqual(await worker.call('script.vote',params),expected,'fresh repeated session');
    });
    assert.equal(worker.stderr,'');
  } finally {await worker.close();}
});
