const {test}=require('node:test');
const assert=require('node:assert/strict');
const path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const {reference}=loadFixture('frlg-egg-reverse-reference.zip');
test('native egg reverse preserves frozen returns, errors, full candidates, inheritance and state',{timeout:120000},async t=>{
  const worker=new NativeJsonl('script');
  try {
    for(const row of reference.sessions)await t.test(row.id,async()=>{
      const params={calls:row.calls,project:path.join(__dirname,'fixtures/frlg-script-tables/project'),withData:row.with_data};
      assert.deepEqual(await worker.call('script.egg_reverse',params),row.expected);
      assert.deepEqual(await worker.call('script.egg_reverse',params),row.expected,'fresh session in warm process');
    });
    assert.equal(worker.stderr,'');
  }finally{await worker.close();}
});
