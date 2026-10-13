"""Freeze the public FRLG calculation EXTERN callbacks from the original Git object.

Development-only oracle; production builds and native tests never import Python.
"""
import inspect
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import types
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
SOURCE = 'runtime/python/frlg_planner/automation/frlg_compute_runtime.py'
reference = types.ModuleType('frozen_frlg_script_compute')
exec(compile(subprocess.check_output(['git', 'show', f'{REVISION}:{SOURCE}'], cwd=ROOT), SOURCE, 'exec'), reference.__dict__)
callbacks = reference.extern_functions()
random_source = random.Random(731)
cases = []


def record(name, args, suffix):
    row = dict(id=name + '/' + suffix, name=name, args=args)
    try:
        row['result'] = callbacks[name](*args)
    except Exception as error:
        row['error'] = dict(type=type(error).__name__, message=str(error))
    cases.append(row)


for name, callback in callbacks.items():
    count = len(inspect.signature(callback).parameters)
    advances = name.startswith('RNG前进N_')
    for index, value in enumerate([0, 1, -1, 2, -2, 31, 255, 65535, 65536, -65536, -(2**31), 2**31-1]):
        args = [value] * count
        if advances:
            args[-1] = min(value, 100)
        record(name, args, f'boundary-{index}')
    for index in range(64):
        args = [random_source.randint(-(2**31), 2**31-1) for _ in range(count)]
        if advances:
            args[-1] = random_source.randint(-2, 100)
        record(name, args, f'random-731-{index}')

# Conventional game ranges, positive and negative half ties, empty IV ranges,
# invalid denominators, and exact enumeration endpoints complement int32 stress.
for index in range(128):
    hi, lo = [random_source.randrange(65536) for _ in range(2)]
    for name in ('RNG下一HI', 'RNG下一LO', 'Static_PIDLO', 'Static_PIDHI', 'Static_IV1', 'Static_IV2', 'Static_性格', 'Static_未知图腾形态'):
        record(name, [hi, lo], f'game-{index}')
for index, (hi, lo, steps) in enumerate([(0, 0, 0), (65535, 65535, 1), (0x1234, 0x5678, 100000), (-1, -1, 100000)]):
    for name in ('RNG前进N_HI', 'RNG前进N_LO'):
        record(name, [hi, lo, steps], f'advance-{index}')
for nature in range(25):
    for stat in range(5):
        record('取性格倍率', [nature, stat], f'nature-{nature}-{stat}')
for index in range(96):
    base, effort, level, iv, nature, stat = [random_source.randrange(limit) for limit in (256, 256, 101, 32, 25, 5)]
    hp = reference.calculate_hp_stat(base, effort, level, iv)
    non_hp = reference.calculate_non_hp_stat(base, effort, level, iv, nature, stat)
    record('计算HP能力值', [base, effort, level, iv], f'stat-{index}')
    record('计算非HP能力值', [base, effort, level, iv, nature, stat], f'stat-{index}')
    for suffix in ('最小', '最大'):
        record('计算HP_IV' + suffix, [base, effort, level, hp], f'inverse-{index}')
        record('计算非HP_IV' + suffix, [base, effort, level, non_hp, nature, stat], f'inverse-{index}')
for numerator in range(-11, 12):
    for denominator in (-2, 0, 2, 3, 4):
        record('带符号整除四舍五入', [numerator, denominator], f'round-{numerator}-{denominator}')

runs = []
declarations = '\n'.join('EXTERN FUNC ' + name + '(' + ', '.join('$arg' + str(index) + ': INT'
    for index in range(len(inspect.signature(callback).parameters))) + '): INT FROM "python:frlg_compute"'
    for name, callback in callbacks.items())
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python/easycon'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='compute-ecs-reference-') as extracted:
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(extracted)
    sys.path.insert(0, str(Path(extracted) / 'runtime/python'))
    from easycon.native.engine import EasyConScriptEngine

    def record_run(name, calls, *, evaluate=False):
        expressions = [row['name'] + '(' + ', '.join(map(str,row['args'])) + ')' for row in calls]
        # PRINT's bare text form is literal in ECS. Assign first to execute
        # callbacks; retain the original literal-output records unchanged.
        text = declarations + '\n' + '\n'.join(('$value = ' + expression + '\nPRINT $value') if evaluate else 'PRINT ' + expression for expression in expressions)
        row = dict(id=name, text=text, source='compute.ecs', output=[])
        try:
            EasyConScriptEngine().compile(text, source=row['source']).run(output=row['output'].append, extern_functions=callbacks)
        except Exception as error:
            location = getattr(error, 'location', None)
            row['error'] = dict(type=type(error).__name__, message=getattr(error,'message',str(error)),
                location=dict(source=location.source,line=location.line,column=location.column) if location else None)
        runs.append(row)

    record_run('all-successful-calls', [row for row in cases if 'result' in row])
    record_run('division-by-zero-location', [row for row in cases if row['id']=='计算TV帧/boundary-0'])
    successful = [row for row in cases if 'result' in row]
    record_run('all-successful-extern-calls', successful, evaluate=True)
    assert 'error' not in runs[-1] and runs[-1]['output'] == [str(row['result']) + '\n' for row in successful]
    record_run('extern-division-by-zero-location', [row for row in cases if row['id']=='计算TV帧/boundary-0'], evaluate=True)
    assert runs[-1]['error']['type'] == 'ScriptRuntimeError' and runs[-1]['output'] == []
output = dict(reference_revision=REVISION, source=SOURCE, random_seed=731, cases=cases, runs=runs)
destination = ROOT / 'tests/fixtures/frlg-script-compute.json'
if destination.exists():
    previous = json.loads(destination.read_bytes())
    indexed = {row['id']: row for row in cases}
    for row in previous['cases']:
        assert indexed[row['id']] == row, 'Refusing changed golden: ' + row['id']
    indexed_runs = {row['id']:row for row in runs}
    for row in previous.get('runs', []):
        assert indexed_runs[row['id']] == row, 'Refusing changed ECS golden: ' + row['id']
destination.write_text(json.dumps(output, ensure_ascii=False, indent=2) + '\n', encoding='utf8', newline='\n')
print(f'Frozen {len(cases)} calls across {len(callbacks)} callbacks')
