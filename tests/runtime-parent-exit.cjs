const {test}=require('node:test');
const assert=require('node:assert/strict');
const {spawn}=require('node:child_process');
const {once}=require('node:events');
const {NativeJsonl}=require('./native-jsonl.cjs');

for(const role of ['script','controller'])test(`${role} exits when its watched parent dies with stdin still open`,async()=>{
  const parent=spawn(process.execPath,['-e','process.stdin.resume()'],{windowsHide:true,stdio:['pipe','ignore','ignore']});
  await once(parent,'spawn');
  const worker=new NativeJsonl(role,{args:['--role',role,...(role==='script'?['--run']:['--test-mode']),'--parent-pid',String(parent.pid)]});
  try{
    await worker.ready;
    const exited=once(worker.child,'exit');
    parent.kill();
    const timer=setTimeout(()=>worker.child.kill(),5000);
    try{const [code,signal]=await exited;assert.equal(code,0);assert.equal(signal,null);}
    finally{clearTimeout(timer);}
    assert.equal(worker.stderr,'');
  }finally{parent.kill();await worker.close();}
});
