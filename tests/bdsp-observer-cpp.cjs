const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-observer-reference.zip').reference;
test('BDSP observer retains two readings, generation changes, stale errors and exact expiration',async t=>{
  const client=new NativeJsonl('bdsp-observer-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-observer-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>assert.deepEqual(await client.call('replay',row.input),row.expected));
  }finally{await client.close();}
});
test('real observer threads do not block the clock or publish stale generations',async()=>{
  const client=new NativeJsonl('bdsp-observer-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-observer-replay.exe'),args:[]});
  try{
    assert.deepEqual(await client.call('threaded',{},10000),{
      slow_read_nonblocking:true,closed_no_publication:true,paused_no_reads:true,resumed_reads:true,
      stale_discarded:true,requires_two_fresh:true,two_fresh_published:true,
    });
  }finally{await client.close();}
});
