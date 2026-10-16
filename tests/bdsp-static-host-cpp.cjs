const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const reference=loadFixture('bdsp-static-host-reference.zip').reference;
test('whole static host preserves capture, scripts, shiny timing, reverse and recording',{timeout:120000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'珍钻 定点完整宿主-'));
  const images={};for(const name of ['open-frame','closed-frame','screen']){images[name]=path.join(directory,name+'.png');fs.copyFileSync(path.join(__dirname,'fixtures/blink',name+'.png'),images[name]);}
  const frames=path.join(directory,'定点帧.json');fs.writeFileSync(frames,JSON.stringify({images,frames:loadFixture('bdsp-capture-reference.zip').reference.cases.find(row=>row.id===reference.capture_source).input.frames}));
  const statsValues={HP:150,攻击:100,防御:90,特攻:110,特防:80,速度:120};
  const searchRow={advances:103,pid:'F1234567',ec:'00000000',ivs:[31,31,31,31,31,31],stats:Object.values(statsValues),nature:3};
  try{
    for(const row of reference.cases)await t.test(row.id,async()=>{
      const events=[],counts={};let stats,stderr='',buffer='';const options=row.options;
      const child=cp.spawn(path.resolve(__dirname,'../runtime/build/Release/bdsp-static-session-replay.exe'),['--fixture',frames],{cwd:directory,windowsHide:true,stdio:['pipe','pipe','pipe'],env:{...process.env,OPENCV_LOG_LEVEL:'ERROR'}});
      child.stdin.on('error',()=>{});child.stderr.setEncoding('utf8');child.stderr.on('data',value=>stderr+=value);child.stdout.setEncoding('utf8');
      const done=new Promise((resolve,reject)=>{
        const timer=setTimeout(()=>{child.kill();reject(Error('Static replay timeout'));},30000);
        child.once('error',error=>{clearTimeout(timer);reject(error);});child.once('close',code=>{clearTimeout(timer);code===0?resolve():reject(Error(stderr+' exit '+code));});
        child.stdout.on('data',chunk=>{
          buffer+=chunk;let end;while((end=buffer.indexOf('\n'))>=0){const event=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);
            if(event.event==='runtime.ready')continue;if(event.event==='replay.stats'){const {event:_,...value}=event;stats=value;continue;}events.push(event);
            if(event.event==='request'){
              const method=event.method,params=event.params;counts[method]=(counts[method]||0)+1;let result=null;
              if(options.cancel_method===method&&counts[method]===(options.at||1))child.stdin.write(JSON.stringify({command:'stop'})+'\n');
              if(options.error_method===method&&counts[method]===(options.at||1)){child.stdin.write(JSON.stringify({id:event.id,error:'模拟控制器断开'})+'\n');continue;}
              if(method==='delay_profile')result={config:{strategy:'fixed',baseline_delay:options.delay??100},samples:[]};
              else if(method==='search')result=options.empty_search?[]:[{...searchRow,advances:params.reverse?105:103}];
              else if(method==='ocr'){
                if(params.operation==='notes')result={nature:'固执',characteristic:'经常睡午觉',characteristic_match_failed:false};
                else if(params.operation==='stats')result={stats:params.expansion>=(options.expansion||0)?statsValues:{}};
                else result={text:params.field==='shiny_dialog'?(options.unknown?'':counts.ocr===1?'出现了！':'去吧'):''};
              }
              child.stdin.write(JSON.stringify({id:event.id,result})+'\n');
            }
            if(event.event==='done')child.stdin.end();
          }
        });
      });
      child.stdin.write(JSON.stringify(row.config)+'\n');await done;const result={events,...stats};
      try{
        assert.deepEqual(result.state,row.expected.state,'frame ownership/counts');
        assert.deepEqual(result.clock,row.expected.clock,'final clocks');
        assert.deepEqual(result.sleeps,row.expected.sleeps,'all sleeps');
        const expected=structuredClone(row.expected.events);
        for(const event of expected)if(event.event==='request'&&event.method==='script'){
          if(event.params.name==='反查翻页'){
            assert.equal(event.params.text,'RIGHT 100\nWAIT 2000\n');event.method='controller_action';event.params={action:'reverse_page'};
          }else if(event.params.name==='auto_capture'){
            assert.equal(event.params.text,'CAPTURE 5000\n');event.method='controller_action';event.params={action:'record_shiny'};
          }
        }
        for(let index=0;index<Math.max(events.length,expected.length);index++)assert.deepEqual(events[index],expected[index],'event '+index);
      }catch(error){fs.writeFileSync(path.resolve(__dirname,'../node_modules/.tmp/cpp-migration/bdsp-static-host-'+row.id+'.json'),JSON.stringify(result));throw error;}
    });
  }finally{await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});}
});
