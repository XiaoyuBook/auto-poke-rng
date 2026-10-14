const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('frlg-audio-reference.zip'),{reference}=fixture;
function materialize(value,directory){
  if(Array.isArray(value))for(const item of value)materialize(item,directory);
  else if(value&&typeof value==='object')for(const [key,item]of Object.entries(value)){
    if(key==='blob'&&typeof item==='string')fs.writeFileSync(path.join(directory,item),fixture.blob(item));
    else materialize(item,directory);
  }
}
test('native log-only audio preserves published verdicts, scores, windows, WAVs and source gates',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'音频 冻结回放-'));
  materialize(reference,directory);
  for(const hash of Object.values(reference.references))fs.writeFileSync(path.join(directory,hash),fixture.blob(hash));
  const worker=new NativeJsonl('script');
  const numerical={featureValues:0,maxFeatureAbsoluteError:0,maxRawScoreAbsoluteError:0,publishedResults:'exact',offsets:'exact'};
  try{
    for(const row of reference.cases)await t.test(row.id,async()=>{
      const actual=await worker.call('script.audio_diagnostic',{blobs:directory,references:reference.references,kind:row.kind,params:row.params});
      if(row.expected.error)assert.deepEqual(actual,row.expected);
      else if(row.kind==='features'){
        assert.deepEqual(actual.result.shape,row.expected.result.shape);
        const bytes=fixture.blob(row.expected.result.blob);
        assert.equal(actual.result.values.length,bytes.length/4);
        for(let i=0;i<actual.result.values.length;i++){
          const error=Math.abs(actual.result.values[i]-bytes.readFloatLE(i*4));
          numerical.featureValues++;numerical.maxFeatureAbsoluteError=Math.max(numerical.maxFeatureAbsoluteError,error);
          assert.ok(error<=2e-6,`${row.id} feature ${i}`);
        }
      }else if(row.kind==='score'){
        assert.equal(actual.result[1],row.expected.result[1]);
        const error=Math.abs(actual.result[0]-row.expected.result[0]);numerical.maxRawScoreAbsoluteError=Math.max(numerical.maxRawScoreAbsoluteError,error);
        assert.ok(error<=2e-6,`${actual.result[0]} vs ${row.expected.result[0]}`);
      }else assert.deepEqual(actual,row.expected);
    });
    for(const row of reference.traces)await t.test('clock-'+row.id,async()=>{
      assert.deepEqual(await worker.call('script.audio_trace',{blobs:directory,references:reference.references,trace:row}),row.expected);
    });
    assert.equal(worker.stderr,'');
    const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/audio-numerical-parity.json');fs.mkdirSync(path.dirname(report),{recursive:true});fs.writeFileSync(report,JSON.stringify(numerical,null,2));
  }finally{await worker.close();await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
});
