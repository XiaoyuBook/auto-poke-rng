const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path'),fs=require('node:fs'),crypto=require('node:crypto');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const legacy=loadFixture('bdsp-starter-reference.zip').reference;
const fixture=loadFixture('bdsp-starter-main-reference.zip').reference;
const selection='A 50\nWAIT 800\nUP 50\nWAIT 100\nA 50\n';
test('main timing oracle changes only the final confirmation script from the frozen migration baseline',()=>{
  assert.equal(legacy.reference_revision,'3f2916c806a031de94b1380cac6dbbd9747fb6c1');
  assert.equal(fixture.reference_revision,'f664079eb145504bde8f0f0e679fe6a511f1c5e7');
  assert.equal(fixture.cases.length,legacy.cases.length);
  let changed=0;
  for(const [index,row] of fixture.cases.entries()){
    const before=legacy.cases[index];
    assert.deepEqual(row.input,before.input,row.id);
    if(Object.hasOwn(before.expected??{},'result')){
      assert.equal(before.expected.result,'A 30\nUP 30\nA 30\n');
      assert.equal(row.expected.result,selection,row.id);
      assert.deepEqual(row,{...before,expected:{...before.expected,result:selection}},row.id);
      changed++;
    }else assert.deepEqual(row,before,row.id);
  }
  assert.equal(changed,14,'twelve species/delay combinations and two successful boundary cases');
});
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
