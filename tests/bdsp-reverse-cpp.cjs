const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-reverse-reference.zip').reference;
test('BDSP reverse preserves complete request/history order, candidates, delays and EC characteristics',async t=>{
  const client=new NativeJsonl('bdsp-reverse-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-reverse-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>assert.deepEqual(await client.call(row.method,row.input),row.expected));
  }finally{await client.close();}
});
