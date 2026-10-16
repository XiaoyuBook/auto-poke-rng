const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-reverse-reference.zip').reference;
test('BDSP reverse preserves complete request/history order, candidates, delays and EC characteristics',async t=>{
  const client=new NativeJsonl('bdsp-reverse-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-reverse-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      const input=structuredClone(row.input),expected=structuredClone(row.expected);
      // The second script was the built-in page turn; retain its exact error/cancel boundary.
      for(const key of ['cancel_method','error_method'])if(input[key]==='script'&&input.at===2){input[key]='controller_action';input.at=1;}
      for(const event of expected.trace||[])if(event.event==='request'&&event.method==='script'&&event.params.name==='反查翻页'){
        assert.equal(event.params.text,'RIGHT 100\nWAIT 2000\n');
        event.method='controller_action';event.params={action:'reverse_page'};
      }
      assert.deepEqual(await client.call(row.method,input),expected);
    });
  }finally{await client.close();}
});
