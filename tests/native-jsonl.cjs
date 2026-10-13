// Test transport shared by native migration suites. No language-runtime fallback.
const {spawn}=require('node:child_process');
const path=require('node:path');
class NativeJsonl {
  constructor(role, {executable,args,env,cwd,testMode=false}={}) {
    this.pending=new Map();this.next=0;this.events=[];this.stderr='';
    this.child=spawn(executable||path.resolve(__dirname,'../runtime/bin/Release/poke-runtime.exe'),
      args||['--role',role,'--parent-pid',String(process.pid),...(testMode?['--test-mode']:[])],
      {windowsHide:true,cwd,env:{...process.env,OPENCV_LOG_LEVEL:'ERROR',...env},stdio:['pipe','pipe','pipe']});
    this.ready=new Promise((resolve,reject)=>{this.resolveReady=resolve;this.rejectReady=reject;});
    this.ready.catch(()=>{});
    this.timer=setTimeout(()=>this.fail(Error('Native startup timeout')),30000);
    this.child.on('error',error=>this.fail(error));
    this.child.on('exit',code=>this.fail(Error(`Native exit ${code}: ${this.stderr}`)));
    this.child.stdin.on('error',error=>this.fail(error));
    this.child.stderr.setEncoding('utf8');this.child.stderr.on('data',s=>this.stderr+=s);
    let buffer='';this.child.stdout.setEncoding('utf8');
    this.child.stdout.on('data',chunk=>{
      buffer+=chunk;let end;
      while((end=buffer.indexOf('\n'))>=0) {
        const line=buffer.slice(0,end);buffer=buffer.slice(end+1);
        let message;try{message=JSON.parse(line);}catch{this.fail(Error(`Non-JSON stdout: ${line}`));return;}
        if(message.event) {
          this.events.push(message);
          if(message.event.endsWith('.ready')) {clearTimeout(this.timer);this.resolveReady(message);}
          else if(message.event.endsWith('.fatal')||message.event.endsWith('.error')) this.fail(Error(message.message));
        } else {
          const pending=this.pending.get(message.id);if(!pending)continue;
          clearTimeout(pending.timer);this.pending.delete(message.id);
          if(message.ok)pending.resolve(message.result);
          else pending.reject(Object.assign(Error(message.error.message),{code:message.error.code,details:message.error}));
        }
      }
    });
  }
  fail(error) {
    clearTimeout(this.timer);this.rejectReady(error);
    for(const item of this.pending.values()){clearTimeout(item.timer);item.reject(error);}
    this.pending.clear();
  }
  async call(method,params={},timeout=30000) {
    await this.ready;const id=++this.next;
    return new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>{this.pending.delete(id);reject(Error(`Timeout: ${method}`));this.child.kill();},timeout);
      this.pending.set(id,{resolve,reject,timer});
      this.child.stdin.write(JSON.stringify({version:1,id,method,params})+'\n');
    });
  }
  async close() {
    this.fail(Error('Test worker closed'));this.child.stdin.end();
    if(this.child.exitCode!==null)return;
    await new Promise(resolve=>{const timer=setTimeout(()=>{this.child.kill();resolve();},2000);this.child.once('exit',()=>{clearTimeout(timer);resolve();});});
  }
}
module.exports={NativeJsonl};
