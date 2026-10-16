const {test}=require('node:test');
const assert=require('node:assert/strict');
const {EventEmitter}=require('node:events');
const {PassThrough}=require('node:stream');
const {startWorker}=require('../electron/automation-worker.cjs');

function fixture(options={}){
  const child=new EventEmitter();
  child.stdout=new PassThrough();child.stderr=new PassThrough();child.stdin=new PassThrough();
  child.kill=()=>{child.killed=true;};
  const worker=startWorker({command:'tid-preview'},{...options,spawnProcess:()=>child});
  return {child,worker};
}
const ready=JSON.stringify({event:'runtime.ready',role:'automation',protocol:1})+'\n';

test('long JSONL results scan each input block once, including UTF-8 boundaries',async()=>{
  const {child,worker}=fixture();
  const result={text:'中文😀'.repeat(10000)};
  const bytes=Buffer.from(ready+JSON.stringify({event:'result',result})+'\n');
  const original=String.prototype.indexOf;let scanUnits=0;
  String.prototype.indexOf=function(search,start=0){
    if(search==='\n')scanUnits+=this.length-start;
    return original.call(this,search,start);
  };
  try{for(let i=0;i<bytes.length;i+=1024)child.stdout.write(bytes.subarray(i,i+1024));}
  finally{String.prototype.indexOf=original;}
  assert.deepEqual(await worker.done,{status:'completed',result});
  assert.ok(scanUnits<=bytes.length*2,`rescanned ${scanUnits} units for ${bytes.length} input bytes`);
});

test('split lines retain event ordering, request replies and result boundaries',async()=>{
  const events=[];const requests=[];const {child,worker}=fixture({event:message=>events.push(message),request:async(method,params)=>{requests.push([method,params]);return 7;}});
  let sent='';child.stdin.on('data',chunk=>{sent+=chunk;});
  child.stdout.write(ready+'{"event":"log","message":"a"}\n{"event":"req');
  child.stdout.write('uest","id":9,"method":"probe","params":{"x":1}}\n');
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(requests,[['probe',{x:1}]]);
  assert.match(sent,/"id":9,"result":7/);
  child.stdout.write('{"event":"log","message":"b"}\n{"event":"done","status":"completed"}\n');
  assert.equal((await worker.done).status,'completed');
  assert.deepEqual(events.map(e=>e.message),['a','b']);
});

for(const [name,input,message] of [
  ['invalid JSON',ready+'invalid\n',/无效数据/],
  ['wrong protocol','{"event":"runtime.ready","protocol":2,"role":"automation"}\n',/版本不匹配/],
  ['oversized partial line','x'.repeat(64*1024*1024+1),/超过限制/],
])test(name,async()=>{
  const {child,worker}=fixture();
  for(let i=0;i<input.length;i+=1024*1024)child.stdout.write(input.slice(i,i+1024*1024));
  const result=await worker.done;
  assert.equal(result.status,'failed');assert.match(result.message,message);assert.equal(child.killed,true);
});

test('close with an incomplete result fails, and stopped runs ignore late business events',async()=>{
  const first=fixture();first.child.stdout.write(ready+'{"event":"result"');first.child.emit('close',1);
  assert.equal((await first.worker.done).status,'failed');
  const events=[];const {child,worker}=fixture({event:message=>events.push(message)});
  child.stdout.write(ready);const stopping=worker.stop();
  child.stdout.write('{"event":"progress"}\n{"event":"log","message":"stopping"}\n{"event":"result","result":3}\n');
  assert.equal((await stopping).status,'stopped');assert.deepEqual(events.map(e=>e.event),['log']);
});
