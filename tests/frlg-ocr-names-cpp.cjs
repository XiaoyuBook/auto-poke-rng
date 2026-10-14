const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {NativeJsonl} = require('./native-jsonl.cjs');
const reference = require('./fixtures/frlg-ocr-names-reference.json');

function prepare(root, row = {}) {
  fs.mkdirSync(root, {recursive:true});
  fs.writeFileSync(path.join(root, 'python_ocr_names.json'), row.text ?? JSON.stringify({ ...reference.payload, names: row.names ?? reference.payload.names }));
  if (row.tables !== false) {
    for (const file of ['python_data.json','python_wild_data.json']) {
      const value = JSON.parse(fs.readFileSync(path.join(__dirname,'fixtures/frlg-script-tables/project',file)));
      if (row.missing_name && file === 'python_data.json') value.names.en['25'] = 'UNKNOWN';
      if (row.broken_packed && file === 'python_wild_data.json') value.packed_tables[0][0] = 0;
      fs.writeFileSync(path.join(root,file),JSON.stringify(value));
    }
  }
}
function normalize(records) {
  return records.map(record => {
    const value = structuredClone(record);
    if ('elapsedMs' in value) {
      assert.ok(Number.isFinite(value.elapsedMs) && value.elapsedMs >= 0);
      value.elapsedMs = '<ELAPSED_MS>';
    }
    return value;
  });
}
test('native OCR name sessions preserve winners, all ranked scores, scope replacement and state clearing', async t => {
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'名称会话 中文-'));
  const worker=new NativeJsonl('script');
  try {
    for (const row of reference.sessions) await t.test(row.id,async()=>{
      const root=path.join(directory,row.id); prepare(root,row);
      const actual=await worker.call('script.ocr_names',{root,calls:row.calls.map(({name,args})=>({name,args}))});
      assert.deepEqual(actual.results,row.calls.map(call=>call.error?{error:call.error}:{result:call.result}));
      assert.deepEqual(normalize(actual.diagnostics),row.diagnostics);
      // A second session must be independent even when the same process and files are warm.
      const repeated=await worker.call('script.ocr_names',{root,calls:row.calls.map(({name,args})=>({name,args}))});
      assert.deepEqual(repeated.results,actual.results);
      assert.deepEqual(normalize(repeated.diagnostics),row.diagnostics);
    });
    for (const row of reference.projects) await t.test(row.id,async()=>{
      const root=path.join(directory,row.id); prepare(root,{...row,tables:false});
      const params={root,calls:[{name:'OCR名称V2后处理',args:['AB']},{name:'OCR名称候选数量',args:[]}]};
      if (row.error) await assert.rejects(worker.call('script.ocr_names',params),error=>{
        assert.deepEqual({type:error.code,message:error.message},row.error); return true;
      });
      else {
        const actual=await worker.call('script.ocr_names',params);
        assert.deepEqual(actual.results,row.results.map(result=>({result})));
        assert.deepEqual(normalize(actual.diagnostics),row.diagnostics);
      }
    });
    assert.equal(worker.stderr,'');
  } finally { await worker.close(); fs.rmSync(directory,{recursive:true,force:true}); }
});
