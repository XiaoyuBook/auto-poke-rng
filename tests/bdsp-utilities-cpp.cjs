const {test}=require('node:test');
const assert=require('node:assert/strict');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('bdsp-utilities-reference.zip').reference;

test('BDSP delay and TID commands preserve every frozen result and diagnostic',{timeout:120000},async t=>{
  const worker=new NativeJsonl('automation');
  try {
    await worker.ready;
    for(const row of fixture.cases) await t.test(row.id,async()=>{
      let actual;
      try { actual={result:await worker.call('automation.command',row.config,30000)}; }
      catch(error){actual={error:{type:error.code,message:error.message}};}
      assert.deepEqual(actual,row.expected);
    });
    const repeat=fixture.cases.find(row=>row.id==='delay/median/weighted/half');
    assert.deepEqual(await worker.call('automation.command',repeat.config),repeat.expected.result,'no cross-command state');
    await t.test('unchanged upstream PokeFinder id8 corpus',async()=>{
      // Preserve full 64-bit literals before JSON.parse can round them.
      const source=require('node:fs').readFileSync(require('node:path').join(__dirname,'../third_party/PokeFinder/Test/Gen8/id8.json'),'utf8');
      const upstream=JSON.parse(source.replace(/("seed[01]"\s*:)\s*(\d+)/g,'$1"$2"'));
      for(const row of upstream.generate){
        const seed=[row.seed0,row.seed1].flatMap(value=>BigInt(value).toString(16).padStart(16,'0').match(/.{8}/g));
        const actual=await worker.call('automation.command',{command:'tid-preview',seed,frame_threshold:row.results.length-1});
        assert.deepEqual(actual.id_states.map(({display_tid,...rest})=>({...rest,displayTID:display_tid})),row.results,row.name);
      }
    });
    assert.equal(worker.stderr,'');
  }finally{await worker.close();}
});
