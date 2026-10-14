const {test}=require('node:test');
const assert=require('node:assert/strict'),path=require('node:path'),fs=require('node:fs');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-static-core-reference.zip').reference;
// A heap's backing-array layout is not observable behavior. Compare the whole
// future schedule in (time, kind, sequence) order; retain every exact value.
function semantic(value){
  if(Array.isArray(value))return value.map(semantic);
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[
    key,key==='_queue'&&Array.isArray(item)?item.toSorted((a,b)=>a[0]-b[0]||a[1]-b[1]||a[2]-b[2]):semantic(item)]));
  return value;
}
test('BDSP static parameters, decisions and shared live counters match frozen Python exactly',{timeout:120000},async t=>{
  const client=new NativeJsonl('bdsp-static-core-replay',{executable:path.resolve(__dirname,'../runtime/build/Release/bdsp-static-core-replay.exe'),args:[]});
  try{
    await client.ready;
    for(const row of fixture.cases)await t.test(row.id,async()=>{
      const actual=await client.call('replay',row.input);
      try{
        if(row.id.startsWith('immediate/timeline/wide-')){
          // Historical recorder evidence: the immediate-copy pass accidentally
          // handed its already wire-encoded integer dict back to Python int().
          // Keep those three records unchanged, verify that exact failure, and
          // compare native output to the independently executed numeric input.
          const original=fixture.cases.find(item=>item.id===row.id.slice('immediate/'.length));
          assert.deepEqual(row.input,original.input);
          const empty={current_advances:0,timeline_npc:0,pokemon_npc:0,white_delay:0,advance_delay:0,advance_delay_2:0,_timeline_start_at:0,_started:false,_delay2_countdown:10,_rng:null,_queue:null,_sequence:0};
          assert.deepEqual(row.expected,{result:{results:[
            {error:{type:'TypeError',message:"int() argument must be a string, a bytes-like object or a real number, not 'dict'"},state:empty},
            ...Array.from({length:2},()=>({error:{type:'RuntimeError',message:'timeline counter has not been reset'},state:empty})),
          ],events:[],clock:100,checks:0,stopped:false}});
          assert.deepEqual(semantic(actual),semantic(original.expected));
        }else assert.deepEqual(semantic(actual),semantic(row.expected));
      }
      catch(error){fs.writeFileSync(path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-static-core-failure.json'),JSON.stringify({id:row.id,input:row.input,actual,expected:row.expected},null,2));throw error;}
    });
  }finally{await client.close();}
});
