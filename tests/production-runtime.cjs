const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.resolve(__dirname,'..');
const os=require('node:os');

test('production setup and Electron contain no Python launcher or oracle dependency',()=>{
  assert.equal(require('../electron/automation-worker.cjs').pythonPath,undefined);
  const scripts=require('../package.json').scripts;
  assert.equal(scripts['setup:runtime'],'npm run build:runtime');
  assert.ok(scripts['setup:reference'].includes('setup-python-reference.ps1'));
  for(const name of fs.readdirSync(path.join(root,'electron')).filter(name=>name.endsWith('.cjs'))){
    const source=fs.readFileSync(path.join(root,'electron',name),'utf8');
    assert.doesNotMatch(source,/pythonPath|AUTO_POKE_PYTHON|runtime[\\/]python|script-python|require\([^)]*python-reference/i,name);
  }
});

test('runtime resolution preserves overrides and packaged mode cannot fall back to a checkout',()=>{
  const file=path.join(root,'electron/runtime-path.cjs'),source=fs.readFileSync(file,'utf8');
  const load=(packaged,env={})=>{
    const module={exports:{}};
    // Test the default checkout independently of this machine's optional
    // runtime/active-runtime.json deployment selection.
    const testFs={...fs,existsSync:file=>file===path.join(root,'runtime/active-runtime.json')?false:fs.existsSync(file)};
    vm.runInNewContext(source,{module,exports:module.exports,__dirname:path.join(root,'electron'),process:{env,resourcesPath:'C:/独立 分发/resources'},require:name=>name==='electron'?{app:{isPackaged:packaged}}:name==='node:fs'?testFs:require(name)},{filename:file});
    return module.exports.runtimeExecutable;
  };
  assert.equal(load(false)(),path.join(root,'runtime/bin/Release/poke-runtime.exe'));
  assert.equal(load(true)(),path.join('C:/独立 分发/resources/runtime/poke-runtime.exe'));
  assert.equal(load(true,{AUTO_POKE_RUNTIME:'C:/明确/runtime.exe'})(),'C:/明确/runtime.exe');
  assert.equal(load(true,{AUTO_POKE_RUNTIME:'C:/明确/runtime.exe'})('C:/测试/runtime.exe'),'C:/测试/runtime.exe');
});

test('release whitelist rejects executable Python, development files and escaping require dependencies',()=>{
  const {checkProductionFiles,checkAppRequires}=require('../tools/release-common.cjs');
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'release-audit-'));
  try {
    for(const name of ['python312.dll','python.exe','worker.py','worker.pyd','runtime/python/host.json','tests/helper.cjs','.deps/helper.dll','script-frame-source.exe']) {
      const file=path.join(directory,name);fs.mkdirSync(path.dirname(file),{recursive:true});fs.writeFileSync(file,'test input');
      assert.throws(()=>checkProductionFiles(directory),/Development\/Python file/,name);fs.unlinkSync(file);
    }
    fs.mkdirSync(path.join(directory,'electron'),{recursive:true});
    const entry=path.join(directory,'electron/main.cjs');
    fs.writeFileSync(entry,"require('node:fs'); require('electron'); require('../src/static-delay-defaults.json');");
    assert.throws(()=>checkAppRequires(directory),/Cannot find module/,'missing lazily needed JSON must fail staging');
    fs.mkdirSync(path.join(directory,'src'));fs.writeFileSync(path.join(directory,'src/static-delay-defaults.json'),'{}');
    assert.deepEqual(checkAppRequires(directory),['src/static-delay-defaults.json']);
    fs.writeFileSync(entry,"require(process.env.MODULE);");
    assert.throws(()=>checkAppRequires(directory),/Unreviewed dynamic require/);
    fs.writeFileSync(entry,"require('./definitely-missing.cjs');");
    assert.throws(()=>checkAppRequires(directory),/Cannot find module/);
  } finally {fs.rmSync(directory,{recursive:true,force:true});}
});
