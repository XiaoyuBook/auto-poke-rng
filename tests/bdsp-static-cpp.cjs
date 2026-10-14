const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path'),fs=require('node:fs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-static-reference.zip').reference;
function semantic(value){
  if(Array.isArray(value))return value.map(semantic);
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[
    key,key==='_queue'&&Array.isArray(item)?item.toSorted((a,b)=>a[0]-b[0]||a[1]-b[1]||a[2]-b[2]):semantic(item)]));
  return value;
}
test('BDSP complete static runner preserves all frozen service calls and events',{timeout:120000},async t=>{
  const client=new NativeJsonl('bdsp-static-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-static-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      const actual=await client.call('replay',row.input);
      try{assert.deepEqual(semantic(actual),semantic(row.expected));}
      catch(error){fs.writeFileSync(path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-static-'+row.id.replaceAll('/','-')+'.json'),JSON.stringify({input:row.input,actual,expected:row.expected},null,2));throw error;}
    });
  }finally{await client.close();}
});
