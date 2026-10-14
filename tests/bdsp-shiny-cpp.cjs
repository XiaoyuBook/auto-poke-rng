const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-shiny-clock-reference.zip').reference;
test('corrected clock recording retains every initial input and the initial capture as evidence',()=>{
  const initial=loadFixture('bdsp-shiny-reference.zip').reference;
  assert.equal(initial.reference_revision,fixture.reference_revision);
  for(const row of initial.cases)assert.deepEqual(fixture.cases.find(value=>value.id===row.id)?.input,row.input);
  // The initial capture demonstrably mixed its virtual script clock with the
  // timer's import-bound wall clock. Preserve it; it is not an acceptance oracle.
  const first=initial.cases.find(row=>row.id==='normal-non-shiny').expected;
  assert.equal(first.result.interval_seconds,0);
  assert.equal(first.trace.find(row=>row.event==='sleep').seconds,.1);
  assert.equal(first.clock,100.1);
  assert.equal(fixture.cases.find(row=>row.id==='normal-non-shiny').expected.result.interval_seconds,100.1-100);
});
test('BDSP shiny monitoring preserves real keyword timing, script lifecycle and cancellation',async t=>{
  const client=new NativeJsonl('bdsp-shiny-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-shiny-replay.exe'),args:[]});
  try{await client.ready;for(const row of fixture.cases)await t.test(row.id,async()=>assert.deepEqual(await client.call('replay',row.input),row.expected));}
  finally{await client.close();}
});
