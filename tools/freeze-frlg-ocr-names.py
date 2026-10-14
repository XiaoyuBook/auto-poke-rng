"""Development-only oracle: freeze name sessions and real generated ECS wrappers.

Expected values come exclusively from the pinned Python tree and audited ECS
package. Existing rows are immutable. Only measured wall-clock durations vary.
"""
import copy
import hashlib
import io
import json
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
PACKAGE = ROOT.parent / 'auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip'
DESTINATION = ROOT / 'tests/fixtures/frlg-ocr-names-reference.json'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
sessions, projects, runs = [], [], []


def normalize(event):
    event = copy.deepcopy(event)
    if 'elapsedMs' in event:
        assert isinstance(event['elapsedMs'], (int, float)) and event['elapsedMs'] >= 0
        event['elapsedMs'] = '<ELAPSED_MS>'
    return event


with tempfile.TemporaryDirectory(prefix='frlg-names-oracle-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]
    from frlg_planner.automation.frlg_ocr_names import OcrNameRuntime, materialize_ocr_names, _block, _encounter_context_hook
    from frlg_planner.automation.frlg_data_runtime import DataRuntime
    from frlg_planner.automation.frlg_wild_data_runtime import WildDataRuntime

    project = frozen / '中文 名称项目'
    shutil.copytree(ROOT / 'tests/fixtures/frlg-script-tables/project', project)
    with zipfile.ZipFile(PACKAGE) as package:
        original_main = package.read('files/NS火叶全自动一键乱数2.0.ecs').decode('utf-8-sig').replace('\r\n', '\n')
        for name in ('19_OCR_GEN3战斗场景名称.ecs', '20_识图_抓捕对象名称识别.ecs'):
            target = project / 'lib' / name
            target.parent.mkdir(exist_ok=True)
            target.write_bytes(package.read('files/lib/' + name))
    materialize_ocr_names(project)
    payload = json.loads((project / 'python_ocr_names.json').read_bytes())
    names = payload['names']
    data, wild = DataRuntime.from_project(project), WildDataRuntime.from_project(project)

    def session(identifier, calls, *, database=None, tables=True, missing_name=False, broken_packed=False):
        records = []
        row = dict(id=identifier, calls=[], tables=tables)
        if database is not None:
            row['names'] = database
        if missing_name:
            row['missing_name'] = True
        if broken_packed:
            row['broken_packed'] = True
        used_data, used_wild = copy.deepcopy(data), copy.deepcopy(wild)
        if missing_name:
            used_data.names['en']['25'] = 'UNKNOWN'
        if broken_packed:
            used_wild.tables[0][0] = 0
        runtime = OcrNameRuntime(names if database is None else database,
            lambda **event: records.append(normalize(event)),
            data_runtime=used_data if tables else None, wild_runtime=used_wild if tables else None)
        callbacks = runtime.extern_functions()
        for name, args in calls:
            call = dict(name=name, args=args)
            try:
                call['result'] = callbacks[name](*args)
            except Exception as error:
                call['error'] = dict(type=type(error).__name__, message=str(error))
            row['calls'].append(call)
        row['diagnostics'] = records
        sessions.append(row)

    def recognition(raw):
        return [('OCR名称V2后处理', [raw]), ('OCR名称候选数量', []),
                *[('OCR名称候选读取', [i]) for i in (-2147483648, -1, *range(13), 2147483647)]]

    raw_cases = names + ['HAGNEHITE', 'P1KACHU', 'PIKACH', 'IPKACHU', 'Wild GOLBAT appeared!',
        'ZZZZZZZZZ', "FARFETCHD", 'NIDORANXR', 'NIDORANL', 'NIDORANO', 'NIDORANA', 'NIDORANQ',
        'NIDORAN', 'NIDORANZ', 'NIDORANWA', 'NIDORANX', '|SATUQ|HATU|HNATUY|', '', ' ', '\t\r\n',
        '\u001c', '\u0085\u2000\u3000', '\u200b', '😀PIKACHU', '皮卡丘', 'éE\u0301', 'WZ- .\'',
        'A' * 63, 'A' * 64, 'A' * 65, '😀' * 64, '😀' * 65]
    rng = random.Random(42)
    for _ in range(160):
        name = rng.choice(names)
        for _ in range(rng.randint(1, 2)):
            i = rng.randrange(len(name))
            name = name[:i] + ('' if rng.random() < .35 else rng.choice('ABCDEFGHIJKLMNOPQRSTUVWXYZ')) + name[i+1:]
            if not name:
                break
        raw_cases.append(name)
    calls = [('OCR名称候选数量', []), ('OCR名称遇敌筛选启用', [])]
    for raw in raw_cases:
        calls += recognition(raw)
    calls += [('OCR名称开始识别', []), ('OCR名称候选数量', [])]
    session('unscoped-exact-alias-seeded-errors-and-unicode', calls)

    calls = []
    for key in wild.keys:
        game, method, location = key // 65536, key // 256 % 256, key % 256
        calls += [('OCR名称设置遇敌环境', [game, 2, method, location]), ('OCR名称遇敌筛选启用', [])]
        calls += recognition('MAGNEMITE')
        calls += [('OCR名称开始识别', []), ('OCR名称候选数量', [])]
    session('all-630-encounter-tables', calls)
    calls = []
    for context in ((1,2,101,17),(2,2,101,17),(1,2,101,3),(2,2,101,3),
                    (1,2,102,99),(1,1,101,17),(1,2,199,17),(1,2,101,255),
                    (-2147483648,2,101,17),(1,2147483647,101,17)):
        calls += [('OCR名称设置遇敌环境', list(context)), ('OCR名称候选数量', []), ('OCR名称遇敌筛选启用', [])]
        for raw in ('NIDORAN', 'NIDORANXR', 'CATERPIE', 'PIKACHU', '', 'A'*65, 'HAGNEHITE'):
            calls += recognition(raw)
    session('scope-replacement-alias-and-invalid-context', calls)
    calls = []
    # The catalog's 3号道路 id is 20 (id 3 above is retained as its original case).
    for context in ((1,2,101,20),(2,2,101,20),(1,2,101,17)):
        calls += [('OCR名称设置遇敌环境', list(context))]
        for raw in ('NIDORAN', 'NIDORANXR', 'NIDORAN♀', 'NIDORAN♂', '|SATUQ|HATU|HNATUY|'):
            calls += recognition(raw)
    session('scoped-nidoran-alias-precedence', calls)
    assert any(row.get('mode') == 'scoped_alias' for row in sessions[-1]['diagnostics'])
    scoped = [('OCR名称设置遇敌环境', [1,2,101,17]), *recognition('CATERPIE')]
    session('missing-tables', scoped, tables=False)
    session('incomplete-names', scoped, database=['CATERPIE', 'PIKACHU'])
    session('incomplete-data', scoped, missing_name=True)
    # First table is selected from the frozen catalog, so the corrupted slot is reachable.
    key = wild.keys[0]
    session('incomplete-packed', [('OCR名称设置遇敌环境', [key//65536,2,key//256%256,key%256]), *recognition('PIKACHU')], broken_packed=True)
    tiny = ['AAA', 'AAB', 'ABA', 'BAA', 'AA', 'BBA', 'BAB', 'ABB', 'AAC', 'ACA', 'CAA',
            'AAA', '😀甲', '😀乙', '甲😀', 'É', 'E\u0301', 'NIDORAN♀', 'NIDORAN♂', ' ']
    session('stable-ties-duplicates-codepoints', [call for raw in ('A', 'AABA', 'AXA', '😀', '😀丙', 'E', '', 'NIDORANZ') for call in recognition(raw)], database=tiny)

    variants = ['{', '[]', 'null', 'true', '1', '"root"', '{}', '\ufeff{}',
        '{"migration_version":2}', '{"migration_version":1}',
        *[json.dumps({'migration_version': 1, 'names': value}, ensure_ascii=False) for value in
          (None, True, 7, [], [''], [1], ['A'*32], ['😀'*32], ['😀'*31], ['A']*1000,
           ['A']*1001, 'ABA', {'BA': 1, 'AB': 2}, ['B','A','B'], names)],
        '{"migration_version":true,"names":["A"]}',
        '{"migration_version":1.0,"names":["A"]}',
        '{\n "migration_version": 1, "names": ["皮卡丘",]\n}',
        '{"migration_version":1,"names":["A"]} trailing']
    for index, text in enumerate(variants):
        row = dict(id='snapshot-'+str(index), text=text)
        (project / 'python_ocr_names.json').write_text(text, encoding='utf8', newline='\n')
        try:
            records = []
            runtime = OcrNameRuntime.from_project(project, lambda **event: records.append(normalize(event)))
            row['results'] = [runtime.correct('AB'), runtime.extern_functions()['OCR名称候选数量']()]
            row['diagnostics'] = records
        except Exception as error:
            row['error'] = dict(type=type(error).__name__, message=str(error))
        projects.append(row)

    (project / 'python_ocr_names.json').write_text(json.dumps(payload, ensure_ascii=False), encoding='utf8')
    generated = (project / 'lib/20_识图_抓捕对象名称识别.ecs').read_text(encoding='utf8')
    wrapper = _block(generated, 'OCR名称验证候选') + '\n' + _block(generated, '识别抓捕对象名称优先OCR')
    # Freeze actual generated wrappers, while OCR and image decisions are deterministic ECS functions.
    # This exercises interpreter imports, EXTERN callbacks, ordered sprite choices and stale-state clearing.
    declarations = '''EXTERN FUNC OCR名称V2后处理($raw: STRING): STRING FROM "python:frlg_ocr_names"
EXTERN FUNC OCR名称候选数量(): INT FROM "python:frlg_ocr_names"
EXTERN FUNC OCR名称开始识别(): INT FROM "python:frlg_ocr_names"
EXTERN FUNC OCR名称设置遇敌环境($g: INT,$t: INT,$m: INT,$l: INT): INT FROM "python:frlg_ocr_names"
EXTERN FUNC OCR名称遇敌筛选启用(): INT FROM "python:frlg_ocr_names"
EXTERN FUNC OCR名称候选读取($i: INT): STRING FROM "python:frlg_ocr_names"
EXTERN FUNC 英文名称查图鉴编号($name: STRING): INT FROM "python:frlg_data"
'''
    for file in (project / 'lib').glob('*.ecs'):
        file.unlink()  # Only this temporary oracle project, never user scripts.
    for identifier, raw, fallback, accepted, previous in [
        ('rare-image-match', 'CATERPIE', '', 25, ''),
        ('scoped-fallback', None, 'MAGNEMITE', 13, ''),
        ('rejected-fallback', 'MAGNEMITE', 'PIKACHU', 0, ''),
        ('unavailable-clears-previous', None, '', 25, 'PIKACHU')]:
        read = 'RETURN ""' if raw is None else 'RETURN OCR名称V2后处理('+json.dumps(raw)+')'
        stubs = '\nFUNC OCR识别抓捕对象名称(): STRING\n'+read+'\nENDFUNC\n'
        stubs += 'FUNC OCR名称闪光匹配度确认($dex: INT,$threshold: INT): INT\nPRINT "IMAGE=" & $dex\nIF $dex == '+str(accepted)+'\nRETURN 1\nENDIF\nRETURN 0\nENDFUNC\n'
        stubs += 'FUNC 识别抓捕对象名称($threshold: INT): STRING\nPRINT "FALLBACK=" & $threshold\nRETURN '+json.dumps(fallback)+'\nENDFUNC\n'
        library = declarations + wrapper + stubs
        text = 'IMPORT "名称确认.ecs"\n$x=OCR名称设置遇敌环境(1,2,101,17)\n'
        if previous:
            text += '$previous=OCR名称V2后处理('+json.dumps(previous)+')\n'
        text += '$result=识别抓捕对象名称优先OCR(85)\nPRINT "RESULT=" & $result\n'
        runs.append(dict(id=identifier, text=text, files={'lib/名称确认.ecs':library}))
    runs.append(dict(id='scope-change', files={'lib/名称确认.ecs':declarations}, text='''IMPORT "名称确认.ecs"
$x=OCR名称设置遇敌环境(1,2,101,17)
$name=OCR名称V2后处理("MAGNEMITE")
$count=OCR名称候选数量()
PRINT "FOREST=" & $count
$x=OCR名称设置遇敌环境(1,2,102,99)
$name=OCR名称V2后处理("TENTACOOL")
$count=OCR名称候选数量()
PRINT "LABYRINTH=" & $count
$x=OCR名称设置遇敌环境(1,1,102,99)
$name=OCR名称V2后处理("MAGNEMITE")
PRINT "STATIC=" & $name
'''))
    wild_declarations = '''EXTERN FUNC 查找野生遇敌表索引($g: INT,$m: INT,$l: INT): INT FROM "python:frlg_wild_data"
EXTERN FUNC 取野生遇敌槽打包值($table: INT,$slot: INT): INT FROM "python:frlg_wild_data"
EXTERN FUNC 野生遇敌槽编号($method: INT,$value: INT): INT FROM "python:frlg_wild_data"
'''
    loader = _encounter_context_hook(_block(original_main, '加载野生遇敌槽数据'))
    globals_text = '$游戏版本=1\n$遭遇类型=2\n$遭遇方法=101\n$遭遇地点=17\n$野生槽验证启用=0\n$野生遇敌表索引=-1\n$游戏版本文本="火红"\n$遭遇方法名称="陆地"\n$遭遇地点名称="森林"\n'
    globals_text += '$当前野生槽打包表='+json.dumps([0]*12)+'\n$当前野生百分槽表='+json.dumps([0]*100)+'\n'
    flow = globals_text + loader + '''
$x=加载野生遇敌槽数据()
$name=OCR名称V2后处理("MAGNEMITE")
$count=OCR名称候选数量()
PRINT "FOREST=" & $count
$遭遇方法=102
$遭遇地点=99
$x=加载野生遇敌槽数据()
$name=OCR名称V2后处理("TENTACOOL")
$count=OCR名称候选数量()
PRINT "LABYRINTH=" & $count
$遭遇类型=1
$x=加载野生遇敌槽数据()
$name=OCR名称V2后处理("MAGNEMITE")
PRINT "STATIC=" & $name
'''
    without_scope = '\n'.join(line for line in declarations.splitlines() if 'EXTERN FUNC OCR名称设置遇敌环境' not in line)+'\n'
    runs.append(dict(id='actual-flow-loader-refresh', files={'lib/名称确认.ecs':without_scope+wild_declarations}, text='IMPORT "名称确认.ecs"\n'+flow))
    runs.append(dict(id='bad-snapshot-before-acquire', files={}, text='A DOWN\nX 1',
        snapshot='{"migration_version":2}', expected_status='failed'))
    runs.append(dict(id='missing-snapshot-no-fallback', files={'lib/名称确认.ecs':declarations},
        text='IMPORT "名称确认.ecs"\n$name=OCR名称V2后处理("PIKACHU")\nX 1', snapshot=None, expected_status='failed'))
    for row in runs:
        if 'snapshot' not in row:
            (project / 'python_ocr_names.json').write_text(json.dumps(payload, ensure_ascii=False), encoding='utf8')
        elif row['snapshot'] is None:
            (project / 'python_ocr_names.json').unlink(missing_ok=True)
        else:
            (project / 'python_ocr_names.json').write_text(row['snapshot'], encoding='utf8')
        for name, text in row['files'].items():
            (project / name).write_text(text, encoding='utf8', newline='\n')
        process = subprocess.Popen([sys.executable, '-X', 'utf8', '-u', str(frozen / 'runtime/python/script_host.py')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf8', cwd=frozen)
        timer = threading.Timer(20, process.kill); timer.start()
        try:
            process.stdin.write(json.dumps(dict(text=row['text'], name='入口.ecs', scriptDir=str(project), rootDirectory=str(project), diagnostics=True), ensure_ascii=False)+'\n')
            process.stdin.flush()
            events = []
            for line in process.stdout:
                event = json.loads(line)
                # Keep business/log/request ordering and source positions. Host protocol suites
                # separately freeze preflight engine identities and the 10Hz progress stream.
                if event.get('event') in ('request','script.started','script.log','script.done') or event.get('kind','').startswith('ocr.'):
                    event = normalize(event)
                    event.pop('hostTimestamp', None); event.pop('monotonicNs', None)
                    events.append(event)
                if event.get('event') == 'request':
                    process.stdin.write(json.dumps(dict(id=event['id'], result={}))+ '\n'); process.stdin.flush()
                if event.get('event') == 'script.done':
                    break
            process.stdin.close(); process.wait(timeout=5)
            assert process.returncode == 0 and not process.stderr.read()
            assert events[-1]['event'] == 'script.done' and events[-1]['status'] == row.get('expected_status', 'completed'), events
            row['events'] = events
        finally:
            timer.cancel()
            if process.poll() is None:
                process.kill(); process.wait()

result = dict(reference_revision=REVISION, package_sha256=hashlib.sha256(PACKAGE.read_bytes()).hexdigest(),
    random_seed=42, payload=payload, sessions=sessions, projects=projects, runs=runs)
if DESTINATION.exists():
    previous = json.loads(DESTINATION.read_bytes())
    assert result['payload'] == previous['payload']
    for section in ('sessions','projects','runs'):
        current = {row['id']:row for row in result[section]}
        for row in previous[section]:
            assert current[row['id']] == row, 'Refusing changed oracle: '+row['id']
DESTINATION.write_text(json.dumps(result, ensure_ascii=False, indent=2)+'\n', encoding='utf8', newline='\n')
print(f'Frozen {len(sessions)} sessions / {sum(len(row["calls"]) for row in sessions)} calls, {len(projects)} snapshots, {len(runs)} real host scripts')
