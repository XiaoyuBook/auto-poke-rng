"""Frozen sequential Vote/common-region states; no native-derived expectations."""
import io
import json
from pathlib import Path
import random
import shutil
import subprocess
import sys
import tempfile
import threading
import zipfile

ROOT=Path(__file__).resolve().parents[1]
REVISION='3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION=ROOT/'tests/fixtures/frlg-vote-reference.json'
archive=subprocess.check_output(['git','archive','--format=zip',REVISION,'runtime/python','runtime/clients'],cwd=ROOT)
sessions=[]
runs=[]
def encode(value):
    if isinstance(value,int) and not isinstance(value,bool) and abs(value)>9007199254740991:return {'integer':str(value)}
    if isinstance(value,(list,tuple)):return [encode(v) for v in value]
    if isinstance(value,dict):return {k:encode(v) for k,v in value.items()}
    return value
with tempfile.TemporaryDirectory(prefix='vote-oracle-') as temporary:
    frozen=Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as files:files.extractall(frozen)
    sys.path[:0]=[str(frozen/'runtime/python'),str(frozen/'runtime/python/frlg_planner')]
    from frlg_planner.automation.frlg_vote_runtime import CalibrationVoteSession
    from frlg_planner.automation.seed_table_runtime import SeedTableRuntime
    seed=SeedTableRuntime.from_project(ROOT/'tests/fixtures/frlg-script-tables/project')
    getters=[name for name in CalibrationVoteSession().extern_functions() if name.startswith('投票取')]
    get_calls=[(name,[]) for name in getters]
    def freeze(identifier,calls,with_seed=True):
        runtime=CalibrationVoteSession(seed_runtime=seed if with_seed else None)
        functions=runtime.extern_functions();results=[]
        for name,args in calls:
            row=dict(name=name,args=args)
            try:row['result']=functions[name](*args)
            except Exception as error:row['error']=dict(type=type(error).__name__,message=str(error))
            results.append(row)
        state={key:value for key,value in runtime.__dict__.items() if key not in ('seed_runtime','emit')}
        sessions.append(encode(dict(id=identifier,with_seed=with_seed,calls=results,state=state)))
    freeze('initial',get_calls)
    ordinary=[('投票设置配置',[2,5,0,1,0,2,1,2,5,4,3]),('投票投候选',[0,1,0,0,1,0,0]),
        ('投票设置帧窗',[1,0,0]),('投票决策',[0,0,0]),*get_calls,
        ('投票记真值解',[1,0]),('投票记真值解',[1,0]),('投票更新停糖',[]),*get_calls]
    freeze('normal-truth-stop',ordinary)
    for period in (-2147483648,-1,0,1,2,20,2147483647):
        calls=[('投票设置配置',[5,11,3,7,period,2,1,20,41,4,3]),('投票重置',[])]
        for raw,cumulative,tv in [(-1,0,1),(-2,0,1),(1,0,1),(2147483647,1,1),(-2147483648,-1,1),
                                  (-2147483648,2147483647,1),(2147483647,2147483647,2),(0,0,0)]:
            calls += [('算相位绝对',[raw,cumulative,tv]),('投票投候选',[raw,raw,cumulative,cumulative,1,tv,period]),
                ('投票设置帧窗',[raw,cumulative,tv]),('投票设置Seed窗',[raw,cumulative]),
                ('投票设置Seed校准样本',[raw,cumulative]),('投票设置圈窗',[raw,cumulative,tv]),
                ('投票设置TV帧窗',[raw,cumulative,tv]),('投票候选是否离群',[raw,cumulative,tv]),
                ('投票TV帧候选是否离群',[raw,cumulative,tv]),('投票Seed候选是否离群',[raw,cumulative]),
                ('投票查候选票堆',[raw,cumulative,tv]),('投票决策',[tv,cumulative,cumulative]),('投票更新停糖',[]),*get_calls]
        calls += [('投票重置',[]),*get_calls,('投票重置Seed校准',[]),*get_calls]
        freeze('period-'+str(period),calls)
    for window in (-2147483648,-30,-2,-1,0,1,2,2147483647):
        calls=[('投票设置配置',[3,7,1,3,20,window,window,2,5,4,3]),('投票重置',[])]
        for value in (-3,-2,0,0,1,3):calls.append(('投票投候选',[value,value,0,0,0,1,20]))
        for value in range(-4,5):calls.append(('投票查候选票堆',[value,0,1]))
        calls += [('投票决策',[1,0,0]),*get_calls]
        freeze('window-'+str(window),calls)
    freeze('expanded-config-without-reset',[
        ('投票设置配置',[157,315,6,13,20,2,1,20,41,4,3]),('投票投候选',[0,100,0,0,1,0,0]),*get_calls])
    rng=random.Random(731)
    for index in range(8):
        calls=[('投票设置配置',[rng.randint(-3,180),0,rng.randint(-2,8),0,rng.choice((0,20,40)),2,1,rng.randint(1,21),0,4,3]),('投票重置',[])]
        for _ in range(60):
            raw,cumulative,tv=rng.randint(-40,40),rng.randint(-20,20),rng.randrange(2)
            calls += [('投票投候选',[raw//4,raw,cumulative//4,cumulative,rng.randrange(2),tv,0]),('投票设置帧窗',[raw,cumulative,tv]),
                ('投票设置Seed窗',[raw//4,cumulative//4]),('投票设置Seed校准样本',[raw//4,cumulative//4]),
                ('投票设置TV帧窗',[raw,cumulative,tv]),('投票决策',[tv,cumulative,cumulative//4]),('投票记真值解',[rng.randrange(2),abs(raw)]),('投票更新停糖',[])]
        freeze('random-731-'+str(index),calls+get_calls)
    rounds=[[(100,10,1),(108,12,2)],[(102,11,3),(111,15,4)],[(99,9,5),(110,14,6)],[(200,99,7)]]
    for offset in (0,2147483600,-2147483648):
        calls=[('共同区设置严格模式',[1])]
        for pairs in rounds:
            calls.append(('共同区开始扫描',[]))
            for ms,adv,index in pairs:calls.append(('共同区收集配对',[ms+offset,adv+offset,index]))
            calls += [('共同区提交',[]),('共同区提交',[]),('共同区重算',[]),('共同区预测ADV',[50,offset]),('共同区候选加权距离',[8,13,2,3])]
        calls += [('共同区开始扫描',[]),('共同区收集配对',[104+offset,13+offset,8]),('共同区选择本轮配对',[])]
        for slot in (-2147483648,-2,-1,0,1,2147483647):
            calls += [('共同区取本轮索引',[slot]),('共同区取本轮ADV',[slot])]
        calls += [('投票重置',[]),('共同区预测ADV',[2147483647,-2147483648]),('共同区设置严格模式',[0]),('共同区提交',[])]
        freeze('common-majority-offset-'+str(offset),calls)
    calls=[('共同区设置严格模式',[1]),('共同区开始扫描',[])]
    for index in range(202):calls.append(('共同区收集配对',[index,index,index]))
    calls += [('共同区收集配对',[0,0,0]),('共同区提交',[]),('共同区选择本轮配对',[])]
    freeze('common-capacity-and-duplicate',calls)
    for enabled in (False,True):
        calls=[('共同区设置严格模式',[1])]
        for args in ([1,0,0,10,0,0],[1,0,-1,10,0,0],[1,0,2147483647,10,2147483647,2147483647],[2,10,-5,-2147483648,-2147483648,-2147483648]):
            calls += [('共同区开始扫描',[]),('共同区收集',args),('共同区提交',[]),('共同区选择本轮配对',[])]
        freeze('common-seed-table-'+str(enabled),calls,enabled)
    freeze('legacy-noop-helpers',[(name,args) for name,args in [('共同区排序',[0]),('共同区记录解释包络',[]),('共同区评价矩形',[]),('共同区记录最优窗口',[]),('共同区打印',[]),('投票打印直方图',[1])]])
    def program(identifier,calls,missing=False,failed=False):
        signatures={name:len(args) for name,args in calls}
        text='\n'.join('EXTERN FUNC '+name+'('+','.join('$a'+str(i)+': INT' for i in range(count))+'): INT FROM "python:frlg_vote"' for name,count in signatures.items())+'\n'
        text+='\n'.join('$result='+name+'('+','.join(str(value) for value in args)+')\nPRINT "RESULT=" & $result' for name,args in calls)
        runs.append(dict(id=identifier,text=text+'\nX 1',missing_vote=missing,failed=failed))
    program('negative-phase-and-calibration',[
        ('投票设置配置',[5,11,3,7,20,2,1,20,41,4,3]),('投票重置',[]),('投票设置帧窗',[-1,0,1]),('投票设置帧窗',[-1,0,1]),
        ('投票取剩余帧中心',[]),('投票设置Seed校准样本',[2147483647,2147483647]),('投票取Seed校准目标',[]),('算相位绝对',[-2147483648,-1,1])])
    program('common-negative-and-bad-index',[('共同区设置严格模式',[1]),('共同区收集配对',[100,10,5]),('共同区取本轮索引',[-1]),('共同区取本轮ADV',[-1]),('共同区取本轮索引',[1])],failed=True)
    program('config-without-reset-index-error',[('投票设置配置',[157,315,6,13,20,2,1,20,41,4,3]),('投票投候选',[0,100,0,0,1,0,0])],failed=True)
    program('missing-vote-no-input',[('投票取Seed中心',[])],missing=True,failed=True)
    project=frozen/'中文 投票会话'
    shutil.copytree(ROOT/'tests/fixtures/frlg-script-tables/project',project)
    for row in runs:
        snapshot=project/'python_vote.json'
        if row['missing_vote']:snapshot.unlink(missing_ok=True)
        else:snapshot.write_text('{}',encoding='utf8')
        process=subprocess.Popen([sys.executable,'-X','utf8','-u',str(frozen/'runtime/python/script_host.py')],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,encoding='utf8',cwd=frozen)
        timer=threading.Timer(20,process.kill);timer.start();events=[]
        try:
            process.stdin.write(json.dumps(dict(text=row['text'],name='投票.ecs',scriptDir=str(project),rootDirectory=str(project)),ensure_ascii=False)+'\n');process.stdin.flush()
            for line in process.stdout:
                event=json.loads(line)
                if event.get('event')!='script.progress':events.append(event)
                if event.get('event')=='request':process.stdin.write(json.dumps(dict(id=event['id'],result={}))+'\n');process.stdin.flush()
                if event.get('event')=='script.done':break
            process.stdin.close();process.wait(timeout=5);assert process.returncode==0 and not process.stderr.read()
            assert events[-1]['status']==('failed' if row['failed'] else 'completed'),events
            row['events']=events
        finally:
            timer.cancel()
            if process.poll() is None:process.kill();process.wait()
result=dict(reference_revision=REVISION,random_seed=731,sessions=sessions,runs=runs)
if DESTINATION.exists():
    previous=json.loads(DESTINATION.read_bytes());current={row['id']:row for row in sessions}
    for row in previous['sessions']:assert current[row['id']]==row,'Refusing changed Vote oracle: '+row['id']
    current_runs={row['id']:row for row in runs}
    for row in previous.get('runs',[]):assert current_runs[row['id']]==row,'Refusing changed host oracle: '+row['id']
DESTINATION.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf8',newline='\n')
print(f'Frozen {len(sessions)} sequential Vote sessions / {sum(len(row["calls"]) for row in sessions)} calls and full final state')
