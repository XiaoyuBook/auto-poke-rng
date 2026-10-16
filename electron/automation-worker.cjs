const { spawn } = require('node:child_process');
const { runtimeExecutable } = require('./runtime-path.cjs');
function startWorker(config, { event = () => {}, request = async () => { throw Error('未知自动流程请求'); }, spawnProcess = spawn } = {}) {
  const executable = runtimeExecutable();
  const args = ['--role','automation','--run','--parent-pid',String(process.pid)];
  const child = spawnProcess(executable, args, {
    windowsHide:true, stdio:['pipe','pipe','pipe'], env:{...process.env,OPENCV_LOG_LEVEL:'ERROR'},
  });
  let fragments=[], bufferedLength=0, diagnostic='', completed=false, stopped=false, result, settle;
  const done=new Promise(resolve=>{settle=resolve;});
  const send=message=>{if(!child.stdin.destroyed&&!completed)child.stdin.write(JSON.stringify(message)+'\n');};
  const finish=value=>{if(completed)return;completed=true;clearTimeout(startup);settle(value);child.stdin.end();};
  const startup=setTimeout(()=>{finish({status:'failed',message:'自动流程运行时启动超时'});child.kill();},30000);
  child.stdout.setEncoding('utf8');child.stderr.setEncoding('utf8');
  child.stderr.on('data',chunk=>{diagnostic=(diagnostic+chunk).slice(-4000);});
  child.stdin.on('error',error=>finish({status:stopped?'stopped':'failed',message:error.message}));
  child.once('error',error=>finish({status:'failed',message:error.message}));
  child.once('close',code=>finish({status:stopped?'stopped':'failed',message:diagnostic||`自动流程运行时退出 (${code})`}));
  child.stdout.on('data',chunk=>{
    if(bufferedLength+chunk.length>64*1024*1024){finish({status:'failed',message:'自动流程响应超过限制'});child.kill();return;}
    let start=0,end;
    // Scan only new bytes; a large result line is joined once when complete.
    while((end=chunk.indexOf('\n',start))>=0){
      const part=chunk.slice(start,end);
      const line=fragments.length?(fragments.push(part),fragments.join('')):part;
      fragments=[];bufferedLength=0;start=end+1;
      let message;try{message=JSON.parse(line);}catch{finish({status:'failed',message:'自动流程返回无效数据'});child.kill();return;}
      if(completed)continue;
      if(message.event==='runtime.ready'){
        if(message.protocol!==1||message.role!=='automation'){finish({status:'failed',message:'自动流程运行时协议版本不匹配'});child.kill();}
        continue;
      }
      clearTimeout(startup);
      if(message.event==='request'){
        void (async()=>{try{if(stopped)throw Error('自动流程已停止');const value=await request(message.method,message.params);if(!stopped)send({id:message.id,result:value});}
          catch(error){send({id:message.id,error:error.message});}})();
      }else if(message.event==='done')finish({status:stopped?'stopped':message.status,message:message.message,result});
      else if(message.event==='result'){result=message.result;finish({status:stopped?'stopped':'completed',result});}
      else if(!stopped||message.event==='log')event(message);
    }
    if(start<chunk.length){const tail=chunk.slice(start);fragments.push(tail);bufferedLength+=tail.length;}
  });
  send(config);
  return {done,send,stop:async(reason='用户停止')=>{
    if(completed)return done;
    stopped=true;send({command:'stop',reason});
    const timer=setTimeout(()=>child.kill(),2000);
    try{return await done;}finally{clearTimeout(timer);}
  }};
}
module.exports={startWorker};
