const {test}=require('node:test');
const assert=require('node:assert/strict');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const {reference}=loadFixture('frlg-bingo-reference.zip');
test('native BINGO preserves every callback, internal state, GUI snapshot and standalone text',{timeout:60000},async t=>{
  const worker=new NativeJsonl('script');
  try {
    for(const row of reference.sessions)await t.test(row.id,async()=>{
      const params={calls:row.calls,structured:row.structured};
      assert.deepEqual(await worker.call('script.bingo',params),row.expected);
      assert.deepEqual(await worker.call('script.bingo',params),row.expected,'new BINGO session');
    });
    assert.equal(worker.stderr,'');
  }finally{await worker.close();}
});
