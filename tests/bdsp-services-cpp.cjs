const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-services-reference.zip').reference;

test('frozen BDSP service traces preserve all times, events, errors and cancellation boundaries',{timeout:120000},async t=>{
  const client=new NativeJsonl('bdsp-services-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-services-replay.exe'),args:[]});
  try{
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      const actual=await client.call('replay',row);
      if(JSON.stringify(actual)!==JSON.stringify(row.expected)){
        const file=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-services',row.id.replaceAll('/','-')+'.json');
        fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,JSON.stringify(actual,null,2));
      }
      assert.deepEqual(actual,row.expected);
    });
  }finally{await client.close();}
});
