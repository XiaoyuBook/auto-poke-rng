"""Freeze real generated sidecars and their public lookup callbacks from Git.

The downloaded ECS package is pinned by its ZIP SHA; native tests need neither
the package checkout nor the development-only Python reference runtime.
"""
import copy
import hashlib
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
PACKAGE = ROOT.parent / 'auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip'
DESTINATION = ROOT / 'tests/fixtures/frlg-script-tables'
archive = subprocess.check_output(['git','archive','--format=zip',REVISION,'runtime/python'],cwd=ROOT)
cases, projects = [], []
random_source = random.Random(731)


def save(file, value):
    data = (json.dumps(value,ensure_ascii=False,indent=2) + '\n').encode()
    if file.exists():
        assert file.read_bytes() == data, 'Refusing changed frozen file: ' + str(file)
    file.parent.mkdir(parents=True,exist_ok=True)
    file.write_bytes(data)


with tempfile.TemporaryDirectory(prefix='frlg-tables-reference-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'),str(frozen / 'runtime/python/frlg_planner')]
    from automation.easycon118 import (materialize_python_seed_tables,materialize_python_data_libs,
        materialize_python_catalog_libs,materialize_python_text_libs,materialize_python_wild_data_libs)
    from frlg_planner.automation.seed_table_runtime import SeedTableRuntime
    from frlg_planner.automation.frlg_data_runtime import DataRuntime
    from frlg_planner.automation.frlg_catalog_runtime import CatalogRuntime
    from frlg_planner.automation.frlg_text_runtime import TextRuntime
    from frlg_planner.automation.frlg_wild_data_runtime import WildDataRuntime

    project = frozen / '真实 中文项目'
    with zipfile.ZipFile(PACKAGE) as package:
        for name in package.namelist():
            if name.startswith('files/lib/') and name.endswith('.ecs'):
                target = project / name.removeprefix('files/')
                target.parent.mkdir(parents=True,exist_ok=True)
                target.write_bytes(package.read(name))
    for materialize in (materialize_python_seed_tables,materialize_python_data_libs,materialize_python_catalog_libs,
                        materialize_python_text_libs,materialize_python_wild_data_libs):
        materialize(project)
    classes = dict(seed_tables=SeedTableRuntime,python_data=DataRuntime,python_catalog=CatalogRuntime,
                   python_text=TextRuntime,python_wild_data=WildDataRuntime)
    payloads = {name:json.loads((project / (name+'.json')).read_bytes()) for name in classes}
    for name,payload in payloads.items():
        save(DESTINATION / 'project' / (name+'.json'),payload)
    callbacks = {}
    for cls in classes.values():
        callbacks.update(cls.from_project(project).extern_functions())

    def record(name,args):
        row = dict(name=name,args=args)
        try:
            row['result'] = callbacks[name](*args)
        except Exception as error:
            row['error'] = dict(type=type(error).__name__,message=str(error))
        cases.append(row)

    # Every seed and every mode; invalid indexes/modes, game-specific aliases.
    for game,key,zh in ((1,'fr','火红'),(2,'lg','叶绿')):
        maximum = payloads['seed_tables']['games'][key]['max_index']
        record('取Seed最大索引',[game]); record('取Seed最大索引_'+zh,[])
        for index in [-1,*range(maximum+1),maximum+1]:
            for name in ('取MS','取RawTime'):
                record(name,[game,index])
            for mode in range(-1,12):
                record('取SeedHEX',[game,index,mode])
        for index in (-1,0,maximum,maximum+1):
            for name in ('取MS','取RawTime'):
                record(name+'_'+zh,[index])
            for mode in (-1,0,10,11):
                record('取SeedHEX_'+zh,[index,mode])
    for game in (-2147483648,-1,0,3,2147483647):
        for name,args in [('取Seed最大索引',[game]),('取MS',[game,0]),('取RawTime',[game,0]),('取SeedHEX',[game,0,0])]:
            record(name,args)
    for value in ('','0x','0X','0','FFFF','ffff','0X70Fe','10000','0_1','+1','-1',' 1','1 ','１２','😀','\x00','00000000000000000000000000000000000000000000000001'):
        record('HEX转十进制',[value])
    names=payloads['python_data']['names']
    for species in [-2147483648,-1,*range(388),999,2147483647]:
        for name in ('目标英文名称','取性别阈值'):
            record(name,[species])
        for game in (-1,0,1,2,3):
            for name in ('目标名称','目标中文名称','取种族HP','取种族ATK','取种族DEF','取种族SPA','取种族SPD','取种族SPE'):
                record(name,[game,species])
    for value in sorted(set(names['english_to_id'])|set(names['input_to_id'])|{'尼多兰♀','尼多兰♂','bulbasaur','NOPE','','😀',' 妙蛙种子'}):
        for name in ('英文名称查图鉴编号','目标宝可梦名称查图鉴编号'):
            record(name,[value])
    catalog = payloads['python_catalog']
    for section,normalize,label in (('versions','规范化游戏版本','游戏版本名称'),('methods','规范化遭遇方法','目标遭遇方法名称'),('locations','规范化遭遇地点','目标遭遇地点名称')):
        for value in [*catalog[section]['normalize'],'','unknown','😀','火红 ',' firered']:
            record(normalize,[value])
        for value in [-1,0,*map(int,catalog[section]['names']),2147483647]:
            record(label,[value])
    combinations=[]
    for value in catalog['targets']['keys']:
        if value>=0:
            location=value%256; value//=256; method=value%256; value//=256
            combinations.append([value//400,value%400,method,location])
    combinations += [[g,s,4,0] for g in (-1,0,1,2,3) for s in (35,63,123,127,137,147,386)]
    combinations += [[random_source.randint(-2147483648,2147483647) for _ in range(4)] for _ in range(64)]
    for args in combinations:
        for name in ('目标组合编码','查找目标组合索引','目标是否支持','目标默认等级','目标最低等级','目标最高等级','目标出现率','目标默认计算方法','调试_目标组合存在'):
            record(name,args)
        record('是否游戏角目标',args[:3]); record('游戏角目标等级',args[:2])
    for name,table in payloads['python_text']['tables'].items():
        for value in [-2147483648,-1,*range(32),*map(int,table),2147483647]:
            record(name,[value])
    for value in payloads['python_wild_data']['keys']:
        location=value%256; value//=256; method=value%256; game=value//256
        record('野生遇敌表编码',[game,method,location]); record('查找野生遇敌表索引',[game,method,location])
    for index in range(-1,632):
        for slot in range(-1,14):
            record('取野生遇敌槽打包值',[index,slot])
    for method in (0,100,101,102,103,201,202,203,204):
        for value in [-2147483648,-101,-100,-1,*range(101),2147483647]:
            record('野生遇敌槽编号',[method,value])

    # Small sidecars isolate damaged-file behavior and first-match precedence.
    def project_case(name, kind, payload=None, *, raw=None, calls=()):
        directory=frozen / 'case'
        directory.mkdir(exist_ok=True)
        file=directory / (kind+'.json')
        text=json.dumps(payload,ensure_ascii=False) if raw is None else raw
        file.write_bytes(text.encode('utf8'))
        row=dict(id=name,kind=kind,text=text,calls=[])
        try:
            instance=classes[kind].from_project(directory)
            functions=instance.extern_functions()
            for function,args in calls:
                result=dict(name=function,args=args)
                try: result['result']=functions[function](*args)
                except Exception as error: result['error']=dict(type=type(error).__name__,message=str(error))
                row['calls'].append(result)
        except Exception as error:
            row['error']=dict(type=type(error).__name__,message=str(error).replace(str(directory),'<root>'))
        projects.append(row)

    for kind in classes:
        for raw in ('{','[]','null','{}','\ufeff{}','{"migration_version":2}'):
            project_case(kind+'/'+repr(raw),kind,raw=raw)
        minimal=copy.deepcopy(payloads[kind])
        if kind=='seed_tables':
            minimal['games']={game:dict(max_index=2,ms=[10,20,30],raw_time=[100,200,300],modes=[['0010','0010','FFFF']]*11) for game in ('fr','lg')}
        elif kind=='python_data':
            minimal.update(names={'target':{'1':{'default':'默认','games':{'1':'中文😀'}}}},stats={'取种族HP':{'default':'3','values':{'1':{'games':{'2':'99'}}}}},gender={'default':'-1','values':{'1':'２５５'}})
        elif kind=='python_catalog':
            code=((1*400+1)*256+101)*256
            minimal.update(targets={'keys':[code,code+1,code],'default_level':[50,60,70]},versions={},methods={},locations={})
        elif kind=='python_text': minimal['tables']={'性格文本':{'1':'顽皮😀'}}
        else: minimal.update(keys=[0]*630,packed_tables=[[]]*9)
        probes={
            'seed_tables':[('取SeedHEX',[1,1,0]),('取MS',[2,2]),('取MS',[2,3])],
            'python_data':[('目标名称',[1,1]),('目标名称',[2,1]),('取种族HP',[2,1]),('取种族HP',[3,1]),('取性别阈值',[1])],
            'python_catalog':[('查找目标组合索引',[1,1,101,1]),('目标默认等级',[1,1,101,1]),('目标最高等级',[1,1,101,1])],
            'python_text':[('性格文本',[1]),('性格文本',[2]),('性别文本',[0])],
            'python_wild_data':[('查找野生遇敌表索引',[0,0,0]),('取野生遇敌槽打包值',[629,11])],
        }[kind]
        project_case(kind+'/minimal-first-wins',kind,minimal,calls=probes)
        for section in {'seed_tables':['games'],'python_data':['names','stats','gender'],'python_catalog':['targets','versions','methods','locations'],'python_text':['tables'],'python_wild_data':['keys','packed_tables']}[kind]:
            for value in (None,[],{}):
                damaged=copy.deepcopy(minimal); damaged[section]=value
                project_case(kind+'/section-'+section+'-'+repr(value),kind,damaged,calls=probes)
    payload=dict(reference_revision=REVISION,package_sha256=hashlib.sha256(PACKAGE.read_bytes()).hexdigest(),random_seed=731,cases=cases,projects=projects)
    save(DESTINATION / 'reference.json',payload)
    print(f'Frozen {len(cases)} table calls, {len(projects)} project variants, {len(callbacks)} callbacks')
