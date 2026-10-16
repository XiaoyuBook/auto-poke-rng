const {test}=require('node:test');
const assert=require('node:assert/strict');
const path=require('node:path');
const {spawnSync}=require('node:child_process');
const {NativeJsonl}=require('./native-jsonl.cjs');
const {request,reference}=require('./image-label-fixtures.cjs');
test('shared script/preflight/OCR-label and Unicode behavior matches the frozen engine',()=>{
  const result=spawnSync(path.resolve(__dirname,'../runtime/build/Release/image-label-tests.exe'),
    [path.join(__dirname,'fixtures/image-labels/reference.json')],{encoding:'utf8',windowsHide:true,timeout:30000});
  assert.equal(result.status,0,result.stderr||result.error?.message);assert.match(result.stdout,/0 failures/);
});
test('frozen Python image-label behavior, full scores and decisions',async t=>{
  const worker=new NativeJsonl('image');
  try {
    await worker.ready;
    for(const row of reference.cases)await t.test(row.id,async()=>{
      const params=request(row);
      if(row.error)await assert.rejects(worker.call(row.method,params),error=>error.message===row.error.message);
      else {
        assert.deepEqual(await worker.call(row.method,params),row.result);
        assert.deepEqual(await worker.call(row.method,params),row.result,'cached template must be identical');
      }
    });
    assert.equal(worker.stderr,'');
  }finally{await worker.close();}
});
test('production image-label client uses the native worker with Python unavailable',async()=>{
  const {ImageLabelMatcher}=require('../electron/image-label-matcher.cjs');
  const before=process.env.AUTO_POKE_PYTHON;
  process.env.AUTO_POKE_PYTHON=path.join(__dirname,'does-not-exist-python.exe');
  const matcher=new ImageLabelMatcher();
  try {
    for(const id of ['random/0/5','offset/4/14','constant/white/11','range/past-right']) {
      const row=reference.cases.find(x=>x.id===id);
      if(row.error)await assert.rejects(matcher.match(request(row)),error=>error.message===row.error.message);
      else assert.deepEqual(await matcher.match(request(row)),row.result);
    }
    matcher.close();
    await assert.rejects(matcher.match(request(reference.cases[0])),/已关闭/);
  }finally {matcher.close();if(before===undefined)delete process.env.AUTO_POKE_PYTHON;else process.env.AUTO_POKE_PYTHON=before;}
});
test('matcher rejects missing native runtime, limits concurrency and cancels its children',async()=>{
  const {ImageLabelMatcher}=require('../electron/image-label-matcher.cjs');
  const params=request(reference.cases[0]);
  await assert.rejects(new ImageLabelMatcher({executable:path.join(__dirname,'missing-runtime.exe')}).match(params),/原生运行时尚未构建/);
  const matcher=new ImageLabelMatcher();
  const first=matcher.match(params),second=matcher.match(params);
  const results=Promise.allSettled([first,second]);
  await assert.rejects(matcher.match(params),/正在进行/);
  matcher.close();
  for(const result of await results)assert.equal(result.status,'rejected');
  assert.equal(matcher.children.size,0);
});

test('preview returns while its worker is alive and reuses that process',async()=>{
  const {ImageLabelMatcher}=require('../electron/image-label-matcher.cjs');
  const matcher=new ImageLabelMatcher();
  try{
    const row=reference.cases.find(x=>x.id==='screen/5');
    assert.deepEqual(await matcher.match(request(row)),row.result);
    assert.equal(matcher.children.size,1,'completed previews should retain an idle worker');
    const [child]=matcher.children;
    assert.equal(child.exitCode,null);
    assert.deepEqual(await matcher.match(request(row)),row.result);
    assert.equal([...matcher.children][0],child);
    const exited=require('node:events').once(child,'exit');child.kill();await exited;
    assert.deepEqual(await matcher.match(request(row)),row.result);
    assert.notEqual([...matcher.children][0],child,'a dead worker must restart');
  }finally{matcher.close();}
});

test('preview pool deadlines and close reject pending work and release their slots',async t=>{
  const {ImageLabelMatcher}=require('../electron/image-label-matcher.cjs');
  t.mock.timers.enable({apis:['setTimeout']});
  const clients=[];
  const matcher=new ImageLabelMatcher({createClient:options=>{
    assert.equal(options.maxResponseLength,64*1024);
    const client={terminate:t.mock.fn(),call:()=>new Promise((resolve,reject)=>{client.resolve=resolve;client.reject=reject;})};
    clients.push(client);return client;
  }});
  const params=request(reference.cases[0]);
  const first=matcher.match(params),second=matcher.match(params);
  const firstError=assert.rejects(first,/超时/),secondError=assert.rejects(second,/超时/);
  await assert.rejects(matcher.match(params),/正在进行/);
  t.mock.timers.tick(15000);
  await Promise.all([firstError,secondError]);
  for(const client of clients)assert.equal(client.terminate.mock.callCount(),1);
  const retry=matcher.match(params),retryError=assert.rejects(retry,/已关闭/);
  matcher.close();await retryError;
  assert.equal(clients.length,3);
  // Old replies after timeout cannot replace the retry's cancellation result.
  for(const client of clients)client.resolve({stale:true});
  await assert.rejects(matcher.match(params),/已关闭/);
});
