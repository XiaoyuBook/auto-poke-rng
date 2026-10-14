const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path'),fs=require('node:fs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-tid-reference.zip').reference;
test('BDSP TID complete workflow, retry, wait, stop and dormant reverse phases',{timeout:120000},async t=>{
  const client=new NativeJsonl('bdsp-tid-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-tid-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      const result=await client.call('replay',row.input);
      try{assert.deepEqual(result,row.expected);}
      catch(error){const file=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-tid-'+row.id.replaceAll('/','-')+'.json');fs.writeFileSync(file,JSON.stringify(result,null,2));throw error;}
    });
  }finally{await client.close();}
});
