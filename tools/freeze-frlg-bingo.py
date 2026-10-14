"""Freeze all BINGO callbacks, state, text and GUI event ordering from Git."""
import copy
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import threading
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
LOCAL_FIXES = '--local-frlg-fixes' in sys.argv
if LOCAL_FIXES:
    REVISION = '7aa8bc6b61213a09cbb5c4264aa6b3082ddf9c70'
DESTINATION = ROOT / 'tests/fixtures/frlg-bingo-reference.zip'
if LOCAL_FIXES:
    DESTINATION = ROOT / 'tests/fixtures/frlg-bingo-local-fixes-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
sessions, runs = [], []


def call(name, *args):
    return dict(name=name, args=list(args))


with tempfile.TemporaryDirectory(prefix='bingo-oracle-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]
    from frlg_planner.automation.frlg_bingo_runtime import BingoSession

    def freeze(identifier, calls, structured=True):
        logs, updates, results = [], [], []
        session = BingoSession(emit=logs.append, update=lambda value: updates.append(copy.deepcopy(value))) if structured else BingoSession(emit=logs.append)
        callbacks = session.extern_functions()
        for operation in calls:
            try:
                results.append(dict(result=callbacks[operation['name']](*operation['args'])))
            except Exception as error:
                results.append(dict(error=dict(type=type(error).__name__, message=str(error))))
        state = {key: value for key, value in session.__dict__.items() if key not in ('emit', 'update')}
        sessions.append(dict(id=identifier, calls=calls, structured=structured, expected=dict(results=results, logs=logs, updates=updates, state=state)))

    zero = [call(name) for name in BingoSession().extern_functions() if name not in
        ('设置BINGO上下文', '设置BINGO簇', '设置BINGOTV帧轴', '设置BINGOSeed文本', '获取Seed死区', '获取Seed单边死区', 'BINGO归一化帧差',
         'PythonBINGO记录观察', 'PythonBINGO记录未消歧', 'PythonBINGOTV观察计入')]
    normal = [call('设置BINGO上下文', 0, 0, 2, -2, 2, 4, 100, 200, 1, 0, 0, 314, 1, 1),
        call('设置BINGO簇', 0, 1, 0, 1), call('设置BINGOTV帧轴', 1, 0, 1, 1),
        call('设置BINGOSeed文本', '０', '中文', '😀', 'é', '', 'a\nb', '引号"', '\\', '末尾'),
        call('获取Seed死区', 0), call('获取Seed单边死区', -2, 2), *zero]
    for structured in (True, False):
        freeze('initial-all-' + str(structured), zero, structured)
        freeze('normal-all-' + str(structured), normal, structured)
        calls = [call('获取Seed单边死区', -4, 4)]
        for hit_seed, hit_frame in ((1, 0), (0, 1), (0, 0), (-5, 0), (0, 5), (2147483647, -2147483648)):
            calls += [call('设置BINGO上下文', hit_seed, hit_frame, 4, -4, 4, 4, 100, 200, 1, 0, 0, 0, 0, 0)]
            for _ in range(11):
                calls += [call('记录BINGO命中'), call('检查BINGO稳定簇')]
            calls += [call('输出BINGO稳定簇触发原因'), call('输出BINGO')]
        calls += [call('清空BINGO记录'), call('输出BINGO'), call('读取BINGO次数')]
        freeze('stable-grid-outside-clear-' + str(structured), calls, structured)
    for cost in (-2147483648, -314, -1, 0, 1, 20, 314, 2147483647):
        calls = []
        for raw in (-2147483648, -632, -318, -314, -4, -1, 0, 4, 314, 630, 2147483647):
            calls += [call('设置BINGO上下文', 1, raw, 3, -3, 3, 20, 1, 100, 2, 10, 1, cost, 2, 2),
                call('BINGO归一化帧差', raw), call('记录BINGO命中'), call('获取Seed单边死区', -2, 2), call('BINGO当前命中是否在死区'),
                call('检查BINGO稳定簇'), call('输出BINGO')]
        freeze('tv-cost-' + str(cost), calls)
    for positive, negative, raw in ((-2147483648, 0, 0), (0, -2147483648, 2147483647), (2147483647, 0, -20), (0, 2147483647, 0)):
        # Huge windows either have no entries or match immediately in the old
        # loop. Avoid claiming an unexecuted billion-iteration oracle baseline.
        cost = 0 if negative == 2147483647 else 20
        freeze(f'tv-round-bounds-{positive}-{negative}', [call('设置BINGO上下文', 0, raw, 0, 0, 0, 0, 0, 100, 1, 0, 1, cost, positive, negative), call('BINGO归一化帧差', raw), call('记录BINGO命中')])
    rng = random.Random(731)
    for session in range(8):
        calls = []
        for _ in range(32):
            calls += [call('设置BINGO上下文', rng.randrange(-6, 7), rng.randrange(-635, 636), 3, -3, 3, 8, 100, 200, 1, 0, rng.randrange(2), 314, 2, 2),
                call('设置BINGO簇', rng.choice((-2147483648, -4, 0, 4, 2147483647)), rng.choice((-1, 0, 4, 2147483647)), rng.randrange(-4, 5), rng.randrange(-2, 6)),
                call('设置BINGOTV帧轴', rng.randrange(-1, 3), rng.randrange(-5, 6), rng.choice((-2147483648, 0, 2147483647)), rng.choice((-2147483648, 0, 2147483647))),
                call('记录BINGO命中'), call('记录BINGOTV帧命中'), call('检查BINGO稳定簇'), rng.choice(zero)]
        freeze('random-731-' + str(session), calls, structured=session % 2 == 0)
    for values in ([], ['中'], ['😀'] * 10, [1, True, None]):
        freeze('seed-text-' + str(len(values)), [call('设置BINGOSeed文本', *values), call('输出BINGO行')])

    if LOCAL_FIXES:
        for structured in (True, False):
            calls = []
            for round_number, (seed, frame, confirmed, seed_trusted, frame_trusted, frame_frozen, skipped) in enumerate([
                    (1, 316, 1, 1, 0, 1, 0), (1, 316, 1, 1, 1, 0, 0),
                    (0, 628, 1, 0, 0, 0, 1), (5, -626, 1, 1, 1, 0, 0),
                    (0, 157, 1, 1, 1, 0, 0), (0, -157, 0, 0, 1, 0, 0)], 1):
                observe = call('PythonBINGO记录观察', round_number, seed, frame, 1, 314, confirmed,
                               seed_trusted, frame_trusted, 1, frame_frozen, skipped)
                calls += [call('设置BINGO上下文', seed, frame, 4, -4, 4, 4, 100, 200, 1, 0, 1, 314, 0, 0),
                          call('设置BINGOTV帧轴', 1, 1, 0, 1)]
                if seed_trusted and frame_trusted:
                    calls += [call('记录BINGO命中')]
                calls += [observe, observe, call('PythonBINGOTV观察计入'), call('检查BINGO稳定簇'), call('输出BINGO')]
            calls += [call('PythonBINGO记录未消歧', 7), call('PythonBINGO记录未消歧', 7),
                      call('输出BINGO'), call('清空BINGO记录'),
                      call('PythonBINGO记录观察', 1, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0), call('输出BINGO')]
            freeze('local-observations-frozen-trusted-repeat-clear-' + str(structured), calls, structured)
        for period in (-1, 0, 1, 20, 314, 2147483647):
            calls = [call('PythonBINGO记录观察', index, 0, frame, 1, period, 1, 0, 0, 0, 0, 0)
                     for index, frame in enumerate((-2147483648, -632, -157, 0, 157, 628, 2147483647), 1)]
            freeze('local-observation-period-' + str(period), calls)

    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as generated:
        metadata = json.loads(generated.read('reference.json'))
        library = generated.read('blobs/' + metadata['cases'][0]['files']['lib/24_显示_BINGO.ecs']).decode('utf8')
    project = frozen / 'BINGO 中文工程'; (project / 'lib').mkdir(parents=True)
    (project / 'lib/24_显示_BINGO.ecs').write_text(library, encoding='utf8')
    host_cases = [('generated-gui-quiet', normal, False), ('tv-and-outside', sessions[6]['calls'], False),
                  ('missing-sidecar', [call('记录BINGO命中')], True)]
    if LOCAL_FIXES:
        observations = next(row['calls'] for row in sessions if row['id'] == 'local-observations-frozen-trusted-repeat-clear-True')
        host_cases.append(('local-observations-host', observations, False))
    for identifier, calls, missing in host_cases:
        text = '\n'.join('$r=' + row['name'] + '(' + ','.join(json.dumps(value, ensure_ascii=False) for value in row['args']) + ')\nPRINT "RESULT=" & $r' for row in calls) + '\nX 1'
        if LOCAL_FIXES:
            text = ('EXTERN FUNC PythonBINGO记录观察($轮次: INT, $Seed差: INT, $帧差: INT, $进入TV: INT, $周期: INT, $已确认: INT, $Seed可信: INT, $帧可信: INT, $TV可信: INT, $帧冻结: INT, $跳过: INT): INT FROM "python:frlg_bingo"\n'
                    'EXTERN FUNC PythonBINGO记录未消歧($轮次: INT): INT FROM "python:frlg_bingo"\n'
                    'EXTERN FUNC PythonBINGOTV观察计入(): INT FROM "python:frlg_bingo"\n' + text)
        snapshot = project / 'python_bingo.json'
        if missing:
            snapshot.unlink(missing_ok=True)
        else:
            snapshot.write_text('{}', encoding='utf8')
        row = dict(id=identifier, text=text, missing=missing)
        process = subprocess.Popen([sys.executable, '-X', 'utf8', '-u', str(frozen / 'runtime/python/script_host.py')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf8', cwd=frozen)
        timer = threading.Timer(30, process.kill); timer.start(); events = []
        try:
            process.stdin.write(json.dumps(dict(text=text, name='BINGO.ecs', scriptDir=str(project), rootDirectory=str(project)), ensure_ascii=False) + '\n'); process.stdin.flush()
            for line in process.stdout:
                event = json.loads(line)
                if event.get('event') != 'script.progress': events.append(event)
                if event.get('event') == 'request':
                    process.stdin.write(json.dumps(dict(id=event['id'], result={})) + '\n'); process.stdin.flush()
                if event.get('event') == 'script.done': break
            process.stdin.close(); process.wait(timeout=5)
            assert process.returncode == 0 and not process.stderr.read()
            assert events[-1]['status'] == ('failed' if missing else 'completed'), events[-1]
            row['events'] = events; runs.append(row)
        finally:
            timer.cancel()
            if process.poll() is None: process.kill(); process.wait()

result = dict(reference_revision=REVISION, random_seed=731, sessions=sessions, library=library, runs=runs)
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: old = json.loads(previous.read('reference.json'))
    for group in ('sessions', 'runs'):
        current = {row['id']: row for row in result[group]}
        for row in old[group]: assert current[row['id']] == row, 'Refusing changed BINGO oracle: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    entry = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); entry.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(entry, json.dumps(result, ensure_ascii=False, separators=(',', ':')) + '\n')
print(f'Frozen {len(sessions)} BINGO sessions / {sum(len(row["calls"]) for row in sessions)} calls / {len(runs)} host scripts; {DESTINATION.stat().st_size} bytes')
