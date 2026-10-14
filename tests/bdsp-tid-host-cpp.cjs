const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const reference=require('./frlg-generator-fixture.cjs').loadFixture('bdsp-tid-host-reference.zip').reference;
const {playback}=require('./bdsp-tid-fixture.cjs');
test('complete production BDSP TID session preserves every event, image read, wait and script request',{timeout:60000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 TID完整宿主-'));
  const frames=playback(directory);
  try{
    for(const row of reference.cases)await t.test(row.id,async()=>{
      const events=[];let stats,requests=0,stderr='';
      const child=cp.spawn(path.resolve(__dirname,'../runtime/build/Release/bdsp-tid-session-replay.exe'),['--fixture',frames],{cwd:directory,windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,OPENCV_LOG_LEVEL:'ERROR'}});
      child.stdin.on('error',()=>{});child.stderr.setEncoding('utf8');child.stderr.on('data',value=>stderr+=value);child.stdout.setEncoding('utf8');let buffer='';
      const done=new Promise((resolve,reject)=>{
        const timer=setTimeout(()=>{child.kill();reject(Error('TID replay timeout'));},30000);
        child.once('error',error=>{clearTimeout(timer);reject(error);});child.once('close',code=>{clearTimeout(timer);code===0?resolve():reject(Error(stderr+' exit '+code));});
        child.stdout.on('data',chunk=>{
          buffer+=chunk;let end;
          while((end=buffer.indexOf('\n'))>=0){
            const event=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);
            if(event.event==='runtime.ready')continue;
            if(event.event==='replay.stats'){const {event:_,...value}=event;stats=value;continue;}
            events.push(event);
            if(event.event==='request')child.stdin.write(JSON.stringify({id:event.id,...(++requests===row.options.script_error_at?{error:'模拟控制器断开'}:{result:null})})+'\n');
            if(event.event==='done')child.stdin.end();
          }
        });
      });
      child.stdin.write(JSON.stringify(row.config)+'\n');await done;
      const result={events,...stats};
      try{assert.deepEqual(result,row.expected);}catch(error){fs.writeFileSync(path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-tid-host-'+row.id+'.json'),JSON.stringify(result,null,2));throw error;}
    });
  }finally{await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
});
