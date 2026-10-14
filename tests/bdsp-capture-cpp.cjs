const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path'),fs=require('node:fs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-capture-reference.zip').reference;
test('whole BDSP capture sessions preserve images, recovery, seed events and cancellation',{timeout:120000},async t=>{
  const client=new NativeJsonl('bdsp-capture-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-capture-replay.exe'),args:[path.join(__dirname,'fixtures/blink')]});
  try{
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      const result=await client.call('replay',row.input);
      try{assert.deepEqual(result,row.expected);}
      catch(error){const file=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-capture-'+row.id.replaceAll('/','-')+'.json');fs.writeFileSync(file,JSON.stringify(result,null,2));throw error;}
    });
  }finally{await client.close();}
});
