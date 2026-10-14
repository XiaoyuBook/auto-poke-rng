const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {spawnSync}=require('node:child_process');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const fixture=loadFixture('frlg-workflows-reference.zip');
test('whole generated FRLG entries preserve every event, device request and execution trace',{timeout:120000},async t=>{
  const root=fs.mkdtempSync(path.join(os.tmpdir(),'火叶 完整流程-'));
  try{
    for(const [index,row]of fixture.reference.cases.entries())await t.test(row.id,()=>{
      const directory=path.join(root,String(index));fs.mkdirSync(directory);
      for(const [name,key]of Object.entries(row.files)){
        const file=path.join(directory,name);fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,fixture.blob(key));
      }
      const input=path.join(directory,'replay.json');fs.writeFileSync(input,JSON.stringify(row));
      const result=spawnSync(path.resolve(__dirname,'../runtime/build/Release/frlg-workflow-replay.exe'),[directory,input],
        {encoding:'utf8',windowsHide:true,timeout:30000,maxBuffer:32*1024*1024,env:{...process.env,AUTO_POKE_PYTHON:'Z:/missing-python.exe'}});
      assert.equal(result.status,0,result.stderr+String(result.error||''));assert.equal(result.stderr,'');
      const actual=JSON.parse(result.stdout);
      const report=path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/workflow-'+row.id.replaceAll('/','-')+'.json');
      fs.mkdirSync(path.dirname(report),{recursive:true});fs.writeFileSync(report,JSON.stringify(actual,null,2));
      assert.deepEqual(actual,row.expected);
    });
  }finally{fs.rmSync(root,{recursive:true,force:true});}
});
