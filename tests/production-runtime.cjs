const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.resolve(__dirname,'..');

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
    vm.runInNewContext(source,{module,exports:module.exports,__dirname:path.join(root,'electron'),process:{env,resourcesPath:'C:/独立 分发/resources'},require:name=>name==='electron'?{app:{isPackaged:packaged}}:require(name)},{filename:file});
    return module.exports.runtimeExecutable;
  };
  assert.equal(load(false)(),path.join(root,'runtime/bin/Release/poke-runtime.exe'));
  assert.equal(load(true)(),path.join('C:/独立 分发/resources/runtime/poke-runtime.exe'));
  assert.equal(load(true,{AUTO_POKE_RUNTIME:'C:/明确/runtime.exe'})(),'C:/明确/runtime.exe');
  assert.equal(load(true,{AUTO_POKE_RUNTIME:'C:/明确/runtime.exe'})('C:/测试/runtime.exe'),'C:/测试/runtime.exe');
});
