"""Freeze support checks and egg Seed wait semantics from the pinned runtime."""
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

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/frlg-script-flow-reference.json'
archive = subprocess.check_output(['git','archive','--format=zip',REVISION,'runtime/python','runtime/clients'],cwd=ROOT)
cases, runs = [], []
with tempfile.TemporaryDirectory(prefix='frlg-flow-oracle-') as temporary:
    frozen=Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0]=[str(frozen/'runtime/python'),str(frozen/'runtime/python/frlg_planner')]
    from frlg_planner.automation.frlg_flow_runtime import FlowRuntime, EggFlowRuntime
    from frlg_planner.automation.seed_table_runtime import SeedTableRuntime
    from frlg_planner.automation.frlg_catalog_runtime import CatalogRuntime
    project=frozen/'中文 孵蛋工程'
    shutil.copytree(ROOT/'tests/fixtures/frlg-script-tables/project',project)
    (project/'python_flow.json').write_text('{}',encoding='utf8')
    seed,catalog=SeedTableRuntime.from_project(project),CatalogRuntime.from_project(project)
    logs=[]
    callbacks={**FlowRuntime().extern_functions(),**EggFlowRuntime(seed_runtime=seed,catalog_runtime=catalog,emit=logs.append).extern_functions()}
    def record(name,args):
        logs.clear(); row=dict(name=name,args=args)
        try: row['result']=callbacks[name](*args)
        except Exception as error: row['error']=dict(type=type(error).__name__,message=str(error))
        row['logs']=logs[:];cases.append(row)
    for species in (-2147483648,-1,0,*range(1,388),999,2147483647):
        for method in (0,1,4,11,101,102,103,201,202,203,999):
            record('目标获取是否支持',[species,method,0])
    for location in (-2147483648,-1,*range(256),2147483647):
        record('是否狩猎地带',[location]);record('目标获取是否支持',[999,999,location])
    helper='孵蛋测试_查找Seed等待MS'
    for game,version in ((1,'火红'),(2,'叶绿')):
        maximum=seed.get_max_index(game)
        for mode in range(10):
            for index in (0,1,maximum//2,maximum):
                target=seed.get_seed_hex(game,index,mode)
                for model in (1,2):
                    for delta in (-2147483648,-1,0,1,2147483647):
                        record(helper,[version,target,mode,model,delta,-delta if delta!=-2147483648 else 2147483647,delta])
    for version in ('','unknown','火红 ',' firered','firered','fr','FR','Leaf Green','lg','叶绿'):
        for target in ('','0x','0xFFFF','ffff','0_1','１２','-1',' 1','1 ','😀','65536'):
            record(helper,[version,target,0,1,0,0,0])
    for mode in (-2147483648,-1,10,2147483647):
        for model in (-2147483648,0,1,2,3,2147483647):
            record(helper,['bad','bad',mode,model,0,0,0])
    for model in (-2147483648,0,3,2147483647): record(helper,['bad','bad',0,model,0,0,0])
    rng=random.Random(731)
    for _ in range(64):
        game=rng.choice((1,2));mode=rng.randrange(10);index=rng.randrange(seed.get_max_index(game)+1)
        record(helper,['火红' if game==1 else '叶绿',seed.get_seed_hex(game,index,mode),mode,rng.choice((1,2)),
            rng.randint(-2147483648,2147483647),rng.randint(-2147483648,2147483647),rng.randint(-2147483648,2147483647)])
    missing=[]
    for key,seed_value,catalog_value in (('seed',None,catalog),('catalog',seed,None),('both',None,None)):
        values=[];runtime=EggFlowRuntime(seed_runtime=seed_value,catalog_runtime=catalog_value,emit=values.append)
        for args in (['火红','0000',0,1,0,0,0],['火红','0000',10,1,0,0,0],['火红','0000',0,3,0,0,0]):
            values.clear(); row=dict(missing=key,args=args)
            try: row['result']=runtime.find_seed_wait_ms(*args)
            except Exception as error: row['error']=dict(type=type(error).__name__,message=str(error))
            row['logs']=values[:];missing.append(row)
    declarations='''EXTERN FUNC 目标获取是否支持($s: INT,$m: INT,$l: INT): INT FROM "python:frlg_flow"
EXTERN FUNC 是否狩猎地带($l: INT): INT FROM "python:frlg_flow"
EXTERN FUNC 孵蛋测试_查找Seed等待MS($version: STRING,$seed: STRING,$mode: INT,$model: INT,$a: INT,$b: INT,$base: INT): INT FROM "python:frlg_flow"
'''
    selected=[cases[-1],cases[-20],next(row for row in cases if row['name']==helper),
        next(row for row in cases if row['name']==helper and row.get('result',0)>2147483647)]
    text=declarations+'\n'.join('$value='+row['name']+'('+','.join(json.dumps(x,ensure_ascii=False) for x in row['args'])+')\nPRINT "WAIT_RESULT=" & $value' for row in selected)
    runs=[dict(id='wait-results-and-i32-boundary',text=text),dict(id='missing-table-before-input',text=declarations+'$value=孵蛋测试_查找Seed等待MS("火红","0000",0,1,0,0,0)\nX 1',missing='seed'),
        dict(id='missing-flow-no-fallback',text=declarations+'$value=是否狩猎地带(54)\nX 1',missing='flow')]
    for row in runs:
        temporary_file=None
        if row.get('missing'):
            filename='seed_tables.json' if row['missing']=='seed' else 'python_flow.json'
            temporary_file=project/filename;backup=temporary_file.read_bytes();temporary_file.unlink()
        process=subprocess.Popen([sys.executable,'-X','utf8','-u',str(frozen/'runtime/python/script_host.py')],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,encoding='utf8',cwd=frozen)
        timer=threading.Timer(20,process.kill);timer.start();events=[]
        try:
            process.stdin.write(json.dumps(dict(text=row['text'],name='孵蛋.ecs',scriptDir=str(project),rootDirectory=str(project)),ensure_ascii=False)+'\n');process.stdin.flush()
            for line in process.stdout:
                event=json.loads(line)
                if event.get('event')!='script.progress':events.append(event)
                if event.get('event')=='request':process.stdin.write(json.dumps(dict(id=event['id'],result={}))+'\n');process.stdin.flush()
                if event.get('event')=='script.done':break
            process.stdin.close();process.wait(timeout=5);assert process.returncode==0 and not process.stderr.read()
            assert events[-1]['status']==('failed' if row.get('missing') else 'completed'),events
            row['events']=events
        finally:
            timer.cancel()
            if process.poll() is None:process.kill();process.wait()
            if temporary_file:temporary_file.write_bytes(backup)
result=dict(reference_revision=REVISION,random_seed=731,cases=cases,missing=missing,runs=runs)
if DESTINATION.exists():assert json.loads(DESTINATION.read_bytes())==result,'Refusing changed frozen flow behavior'
DESTINATION.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n',encoding='utf8',newline='\n')
print(f'Frozen {len(cases)} flow calls, {len(missing)} missing-table calls, {len(runs)} host scripts')
