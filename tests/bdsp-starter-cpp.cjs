const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path'),fs=require('node:fs'),crypto=require('node:crypto');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-starter-reference.zip').reference;
function semantic(value){
  if(Array.isArray(value))return value.map(semantic);
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[
    key,key==='queue'&&Array.isArray(item)?item.toSorted((a,b)=>a[0]-b[0]||a[1]-b[1]):semantic(item)]));
  return value;
}
test('BDSP starter flow preserves actual recorded-helper timing, state, presses and crop pixels',{timeout:120000},async t=>{
  const client=new NativeJsonl('bdsp-starter-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-starter-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      let input=row.input,expected=row.expected;
      if(input.method==='crop'){
        input={method:'crop',png:[...Buffer.from(input.image,'base64')]};
        expected=expected&&{shape:expected.shape,pixels_sha256:crypto.createHash('sha256').update(Buffer.from(expected.pixels,'base64')).digest('hex')};
      }
      const actual=await client.call('replay',input);
      try{assert.deepEqual(semantic(actual),semantic(expected));}
      catch(error){fs.writeFileSync(path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-starter-'+row.id.replaceAll('/','-')+'.json'),JSON.stringify({input,actual,expected},null,2));throw error;}
    });
  }finally{await client.close();}
});
