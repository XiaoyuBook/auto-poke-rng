const {test}=require('node:test');
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),cp=require('node:child_process');
const {startWorker}=require('../electron/automation-worker.cjs');
const {loadFixture}=require('./frlg-generator-fixture.cjs');
const root=path.resolve(__dirname,'..');
test('complete starter Session uses the real observer, script actions and shiny/reverse services',{timeout:120000},async t=>{
  const directory=fs.mkdtempSync(path.join(os.tmpdir(),'御三家 接管并发-')),children=[],images={};let active;
  const executable=path.join(directory,'poke-runtime.exe');
  fs.copyFileSync(path.join(root,'runtime/build/Release/bdsp-static-session-replay.exe'),executable);
  fs.copyFileSync(path.join(root,'runtime/bin/Release/opencv_world4120.dll'),path.join(directory,'opencv_world4120.dll'));
  for(const name of ['open-frame','closed-frame','screen']){images[name]=path.join(directory,name+'.png');fs.copyFileSync(path.join(root,'tests/fixtures/blink',name+'.png'),images[name]);}
  const crop=loadFixture('bdsp-starter-reference.zip').reference.cases.find(row=>row.id==='crop/1');images.dialog=path.join(directory,'对白.png');fs.writeFileSync(images.dialog,Buffer.from(crop.input.image,'base64'));
  const capture=loadFixture('bdsp-capture-reference.zip').reference.cases.find(row=>row.id==='player/normal');
  const frameFile=path.join(directory,'帧.json');fs.writeFileSync(frameFile,JSON.stringify({images,frames:capture.input.frames,service_images:['dialog'],pace_ms:2,controller_seconds:true}));
  const base=loadFixture('bdsp-static-host-reference.zip').reference.cases[0].config;
  const keys=['AUTO_POKE_RUNTIME','AUTO_POKE_PYTHON','PATH','PYTHONPATH','VIRTUAL_ENV'],previous=Object.fromEntries(keys.map(key=>[key,process.env[key]]));
  Object.assign(process.env,{AUTO_POKE_RUNTIME:executable,AUTO_POKE_PYTHON:'Z:/missing-python.exe',PATH:path.join(process.env.SystemRoot,'System32'),PYTHONPATH:'',VIRTUAL_ENV:''});
  const spawnProcess=(program,args,options)=>{const child=cp.spawn(program,[...args,'--fixture',frameFile,'--real-threads'],{...options,cwd:directory});children.push(child);return child;};
  const exited=async child=>{if(child.exitCode!==null||child.signalCode!==null)return;await new Promise((resolve,reject)=>{const timer=setTimeout(()=>{child.kill();reject(Error('starter observer not joined'));},5000);child.once('exit',()=>{clearTimeout(timer);resolve();});});};
  t.after(async()=>{await active?.stop();for(const child of children)if(child.exitCode===null&&child.signalCode===null)child.kill();});
  try{
    for(const scenario of ['complete','cancel-observer','cancel-press','position-failure'])await t.test(scenario,async()=>{
      const requests=[],events=[];let presses=0,ocr=0,dialogReads=0,releaseSelect,stopBoundary;const reached=new Promise(resolve=>{stopBoundary=resolve;});
      const config={...base,species:387,parameters:{...base.parameters,starter_automation:true,fixed_delay:0,shiny_threshold_seconds:1,auto_reverse:true}};
      active=startWorker(config,{spawnProcess,event:event=>events.push(event),request:async(method,params)=>{
        requests.push({method,params});
        if(method==='delay_profile')return {config:{strategy:'fixed',baseline_delay:0},samples:[]};
        if(method==='search')return [{advances:params.reverse?403:401,pid:'00000001',ec:'00000000',ivs:[31,31,31,31,31,31],stats:[1,2,3,4,5,6],nature:3}];
        if(method==='ocr'){
          if(params.operation==='notes')return {nature:'固执',characteristic:null};
          if(params.operation==='stats')return {stats:{HP:1,攻击:2,防御:3,特攻:4,特防:5,速度:6}};
          if(params.field)return {text:++ocr===1?'去吧':'战斗'};
          if(++dialogReads===1)return {text:''}; // initial zoom check
          if(scenario==='cancel-observer'){stopBoundary();return new Promise(()=>{});}
          return {text:presses===0?'怎么回事刚才那两人':presses===8?'想还也不知道是谁博士':presses===10?'搞什么啊':presses>=12?'要选哪一只':'过渡对话'};
        }
        if(method==='starter_action'){
          if(params.action==='press'){++presses;if(scenario==='cancel-press'){stopBoundary();return new Promise(()=>{});}}
          if(params.action==='position'&&scenario==='position-failure')throw Error('模拟光标定位失败');
          if(params.action==='select')return new Promise(resolve=>{releaseSelect=resolve;});
        }
        if(method==='stop_script'){assert.ok(releaseSelect);releaseSelect(null);}
        return null;
      }});
      let deadline;
      const timedOut=new Promise((_,reject)=>{deadline=setTimeout(()=>{void active.stop();reject(Error('Starter boundary timeout: '+JSON.stringify({last:events.at(-1),presses,ocr,dialogReads,requests:requests.slice(-2)})));},45000);});
      let result;
      try{
        if(scenario.startsWith('cancel')){await Promise.race([reached,timedOut,active.done.then(value=>{throw Error(JSON.stringify(value));})]);await active.stop();}
        result=await Promise.race([active.done,timedOut]);await exited(children.at(-1));
      }finally{clearTimeout(deadline);await active.stop();await exited(children.at(-1));}
      if(scenario==='complete'){
        assert.equal(result.status,'completed',JSON.stringify(result));assert.equal(presses,12);
        assert.deepEqual(requests.filter(row=>row.method==='starter_action'&&row.params.action==='press').map(row=>row.params.durationMs),[200,200,200,200,200,200,200,200,100,200,100,200]);
        const position=requests.findIndex(row=>row.method==='starter_action'&&row.params.action==='position'),select=requests.findIndex(row=>row.method==='starter_action'&&row.params.action==='select');
        assert.ok(position>0&&select>position);assert.equal(ocr,2);assert.deepEqual(requests.find(row=>row.method==='delay_record').params.candidates,[2]);
        assert.ok(events.some(row=>row.event==='progress'&&row.progress.starter_stage==='confirm'));
      }else{
        assert.equal(result.status,scenario.startsWith('cancel')?'stopped':'failed');if(scenario==='position-failure')assert.match(result.message,/模拟光标定位失败/);
        assert.ok(!requests.some(row=>row.method==='starter_action'&&row.params.action==='select'));
        if(scenario==='cancel-press')assert.equal(presses,1);if(scenario==='cancel-observer')assert.equal(presses,0);
      }
      fs.writeFileSync(path.join(root,'node_modules/.tmp/cpp-migration/bdsp-starter-host-'+scenario+'.json'),JSON.stringify({scope:'Real background observer and Session/flow; fixed frame/clock and external OCR/controller answers, not hardware',result,events,requests}));
    });
  }finally{
    await active?.stop();for(const child of children){if(child.exitCode===null&&child.signalCode===null)child.kill();await exited(child);}
    for(const [key,value] of Object.entries(previous))if(value===undefined)delete process.env[key];else process.env[key]=value;
    await fs.promises.rm(directory,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
