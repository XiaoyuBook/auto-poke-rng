const {test}=require('node:test');
const assert=require('node:assert/strict');
const path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const {reference}=loadFixture('frlg-main-reverse-reference.zip');

test('native main reverse preserves every candidate, shared vote state, ordering and refinement decisions',{timeout:120000},async t=>{
  const worker=new NativeJsonl('script');
  try {
    for(const row of reference.sessions)await t.test(row.id,async()=>{
      const params={root:path.resolve(__dirname,'fixtures/frlg-script-tables/project'),initial:row.initial,calls:row.calls,cancel_at:row.cancel_at};
      assert.deepEqual(await worker.call('script.reverse',params,60000),row.expected);
      assert.deepEqual(await worker.call('script.reverse',params,60000),row.expected,'new session in warm process');
    });
    assert.equal(worker.stderr,'');
  }finally{await worker.close();}
});
