const fs=require('node:fs');
const path=require('node:path');
const assert=require('node:assert/strict');
const {RuntimeClient}=require('../electron/runtime-client.cjs');
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
(async()=>{
  const client=new RuntimeClient({testMode:true});const aborts=[];
  const until=async predicate=>{for(let i=0;i<250;++i){const value=await client.call('video.debug');if(predicate(value))return value;await delay(20);}throw Error('Preview state timeout');};
  try {
    await client.call('video.start',{deviceId:'synthetic',width:1920,height:1080,fps:30});
    let state;for(let i=0;i<100;++i){state=await client.call('video.status');if(state.status==='connected')break;await delay(20);}assert.equal(state.status,'connected');
    const rows=[];
    const sample=async name=>{
      const before=await client.call('video.debug'),start=performance.now();await delay(1500);const after=await client.call('video.debug');
      rows.push({name,elapsedMs:performance.now()-start,frames:after.frameSequence-before.frameSequence,encodes:after.previewEncodes-before.previewEncodes,encodeMs:after.previewEncodeMs-before.previewEncodeMs});
    };
    await sample('no-subscribers');
    for(let i=0;i<2;++i){const abort=new AbortController();aborts.push(abort);const r=await fetch(state.previewUrl,{signal:abort.signal});await r.body.getReader().read();}
    await until(x=>x.streams===2);await sample('two-subscribers');
    aborts.forEach(x=>x.abort());await until(x=>x.streams===0&&!x.encoding);await sample('after-unsubscribe');
    const report={measurement:'Synthetic 1920x1080 30fps capture; 960px JPEG preview; encoding work counts and accumulated encoder wall time across 1.5s intervals. Capture remains active throughout.',rows};
    const output=process.argv[2]||'node_modules/.tmp/preview-demand.json';fs.writeFileSync(path.resolve(output),JSON.stringify(report,null,2)+'\n');console.log(report);
  } finally {aborts.forEach(x=>x.abort());await client.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
