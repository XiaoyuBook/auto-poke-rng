const {test}=require('node:test');
const assert=require('node:assert/strict');
const {RuntimeClient}=require('../electron/runtime-client.cjs');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
async function until(read,predicate,label){
  const end=Date.now()+5000;while(Date.now()<end){const value=await read();if(predicate(value))return value;await delay(20);}throw Error(label);
}
test('JPEG encoding follows subscribers while raw capture, reconnect and snapshots remain live',{timeout:20000},async t=>{
  const client=new RuntimeClient({testMode:true});t.after(()=>client.close());
  const debug=()=>client.call('video.debug');
  const start=async()=>{
    await client.call('video.start',{deviceId:'synthetic',width:1280,height:720,fps:30});
    return until(()=>client.call('video.status'),x=>x.status==='connected','video connect');
  };
  let state=await start();
  await until(debug,x=>x.frameSequence>=4,'capture without preview');
  assert.equal((await debug()).previewEncodes,0,'capture alone must not encode JPEG');
  const open=async()=>{
    const abort=new AbortController();t.after(()=>abort.abort());
    const response=await fetch(state.previewUrl,{signal:abort.signal});assert.equal(response.status,200);
    const reader=response.body.getReader();assert.ok((await reader.read()).value.length);return {abort,reader};
  };
  const first=await open(),second=await open();
  const active=await until(debug,x=>x.streams===2&&x.previewEncodes>0,'two subscribers');
  const later=await until(debug,x=>x.frameSequence>=active.frameSequence+4,'preview frames');
  assert.ok(later.previewEncodes-active.previewEncodes<=later.frameSequence-active.frameSequence+1,'subscribers share one encoder');
  first.abort.abort();await until(debug,x=>x.streams===1,'first subscriber release');
  second.abort.abort();const idle=await until(debug,x=>x.streams===0&&!x.encoding,'last subscriber release');
  const raw=await until(debug,x=>x.frameSequence>=idle.frameSequence+4,'raw capture stays live');
  assert.equal(raw.previewEncodes,idle.previewEncodes,'no new encoding while unsubscribed');
  const snapshot=await fetch(state.baseUrl+'/snapshot.png',{headers:{Authorization:'Bearer '+state.token}});
  const png=Buffer.from(await snapshot.arrayBuffer());assert.equal(png.subarray(0,8).toString('hex'),'89504e470d0a1a0a');
  const resumed=await open();const oldUrl=state.previewUrl;
  assert.ok((await debug()).previewEncodes>idle.previewEncodes);
  await client.call('video.stop');resumed.abort.abort();await until(debug,x=>x.streams===0,'stop releases streams');
  state=await start();assert.equal((await fetch(oldUrl)).status,409);
  const newStream=await open();assert.equal((await debug()).streams,1);newStream.abort.abort();
  await client.call('video.stop');
});
