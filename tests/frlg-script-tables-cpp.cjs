const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {NativeJsonl} = require('./native-jsonl.cjs');
const fixture = require('./fixtures/frlg-script-tables/reference.json');

test('native FRLG generated sidecars preserve all rows, sentinels, precedence and diagnostics',async () => {
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'脚本 表数据-'));
  const worker=new NativeJsonl('script');
  const outcome=row => row.error ? {error:row.error} : {result:row.result};
  try {
    const root=path.join(directory,'完整项目');
    fs.cpSync(path.join(__dirname,'fixtures/frlg-script-tables/project'),root,{recursive:true});
    for(let start=0;start<fixture.cases.length;start+=2000) {
      const batch=fixture.cases.slice(start,start+2000);
      const actual=await worker.call('script.tables',{root,calls:batch.map(({name,args})=>({name,args}))});
      assert.deepEqual(actual,batch.map(outcome),'table calls from '+start);
    }
    for(const [index,row] of fixture.projects.entries()) {
      const root=path.join(directory,String(index));fs.mkdirSync(root);
      fs.writeFileSync(path.join(root,row.kind+'.json'),row.text);
      const params={root,calls:row.calls.map(({name,args})=>({name,args}))};
      const normalize=value => JSON.parse(JSON.stringify(value).split(JSON.stringify(root).slice(1,-1)).join('<root>'));
      if(row.error) await assert.rejects(worker.call('script.tables',params),error=>
        assert.deepEqual(normalize({type:error.code,message:error.message}),row.error,row.id)===undefined);
      else assert.deepEqual(await worker.call('script.tables',params),row.calls.map(outcome),row.id);
    }
    assert.equal(worker.stderr,'');
  } finally {await worker.close();fs.rmSync(directory,{recursive:true,force:true});}
});
