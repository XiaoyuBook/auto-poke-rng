"""Freeze FRLG egg sessions from Git; never derive expectations from C++.

INT32 frame endpoints would require billions of legacy RNG steps. Those few
cases explicitly use an independent affine LCG power, checked against the
unmodified oracle first. All other callbacks/scans execute frozen Python.
"""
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
DESTINATION = ROOT / 'tests/fixtures/frlg-egg-reverse-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
sessions, runs = [], []


def call(name, *args):
    return dict(name='孵蛋反查_' + name, args=list(args))


with tempfile.TemporaryDirectory(prefix='egg-oracle-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]
    from frlg_planner.automation.frlg_egg_reverse_runtime import EggReverseSession
    from frlg_planner.automation.frlg_data_runtime import DataRuntime

    data_source = ROOT / 'tests/fixtures/frlg-script-tables/project'
    data = DataRuntime.from_project(data_source)
    data_json = (data_source / 'python_data.json').read_text(encoding='utf8')

    class AffineBoundarySession(EggReverseSession):
        def rng_advance(self, steps):
            if steps <= 0:
                return 1
            # Compose x -> a*x+c modulo 2**32, by exponentiation by squaring.
            # This is independent of PokeFinder's jump table and native code.
            remaining, a, c, mul, add = int(steps), 0x41c64e6d, 0x6073, 1, 0
            while remaining:
                if remaining & 1:
                    mul, add = (mul * a) % 2**32, (add * a + c) % 2**32
                a, c = a * a % 2**32, c * (a + 1) % 2**32
                remaining >>= 1
            state = (((self.work_hi << 16) | self.work_lo) * mul + add) % 2**32
            self.work_hi, self.work_lo = state >> 16, state & 65535
            self.random16 = self.work_hi
            return 1

    for seed in (0, 0x1234, 65535):
        for count in (-1, 0, 1, 16, 1024, 100000):
            original = EggReverseSession(work_lo=seed)
            affine = AffineBoundarySession(work_lo=seed)
            assert original.rng_advance(count) == affine.rng_advance(count)
            assert original.__dict__ == affine.__dict__, (seed, count)

    def freeze(identifier, calls, with_data=True, affine=False):
        results = []
        session = (AffineBoundarySession if affine else EggReverseSession)(data_runtime=data if with_data else None)
        callbacks = session.extern_functions()
        for operation in calls:
            try:
                result = dict(result=callbacks[operation['name']](*operation['args']))
            except Exception as error:
                result = dict(error=dict(type=type(error).__name__, message=str(error)))
            if operation.get('snapshot'):
                result['state'] = copy.deepcopy({key: value for key, value in session.__dict__.items() if key != 'data_runtime'})
            results.append(result)
        state = {key: value for key, value in session.__dict__.items() if key != 'data_runtime'}
        sessions.append(dict(id=identifier, calls=calls, with_data=with_data,
            evidence='independent-affine-jump-with-frozen-scan' if affine else 'unmodified-frozen-python',
            expected=dict(results=results, state=state)))
        return session

    parents = call('设置双亲', 31, 30, 29, 28, 27, 26, 1, 2, 3, 4, 5, 6)
    ivs = [0, 31] * 6
    observation = call('设置观察IV', 1, *ivs)
    setup = [parents, observation]
    base = [0, 0x1234, 0x1234, 0, 2, 0, 2, 0, 0, 11, 70, 5]
    getters = [call('取总命中数'), call('取已保存结果数'), call('候选是否唯一')]
    def result_calls(index):
        return [call('取结果' + field, index) for field in ('Held帧', 'Pickup帧', 'PID高', 'PID低')] + [
            call('取结果' + field, index, stat) for field in ('IV', '遗传来源') for stat in (-1, 0, 1, 2, 3, 4, 5, 6)]

    for name in ('RNG前进一步', '当前IV匹配', '当前结果匹配', '保存当前结果', '应用FRLG遗传', '重置结果'):
        freeze('initial-' + name, [call(name), *getters])
    freeze('initial-result-values', result_calls(-1) + result_calls(0) + result_calls(2147483647))
    for index in (-2147483648, -7, -6, -1, 0, 5, 6, 2147483647):
        freeze('indices-' + str(index), [parents, call('取可选项', index), call('能力顺序映射', index),
            *[call('取双亲IV', parent, index) for parent in (-2147483648, -1, 0, 1, 2147483647)],
            call('应用一项遗传', index, 2147483647)])
    for start, size in ((-3, 0), (-3, 2), (0, 1), (0, 6), (0, 2147483647), (5, 6), (6, 6), (2147483647, 2147483647)):
        freeze(f'options-{start}-{size}', [call('删除可选项', start, size)])
    freeze('xor-full-width', [call('异或16', a, b) for a in (-2147483648, -1, 0, 65535, 65536, 2147483647) for b in (-2147483648, -1, 0, 65535, 2147483647)])
    freeze('rng-consecutive', [call('RNG推进', count) for count in (-2147483648, -1, 0, 1, 2, 1024, 100000)] + [call('RNG前进一步')])
    for length in (0, 11, 13):
        freeze('parents-arity-' + str(length), [parents, call('设置双亲', *([0] * length))])
    for index in (0, 5, 6, 11):
        for bad in (-2147483648, -1, 32, 2147483647):
            values = [7] * 12; values[index] = bad
            freeze(f'parents-atomic-{index}-{bad}', [parents, call('设置双亲', *values)])
    observe = [1, -1, -1, -1, -1, 0, 0, *ivs]
    for index, values in ((0, (-2147483648, 0, 387)), (1, (-2, 25)), (2, (-2, 3)), (3, (-2, 2)), (4, (-2, 2)),
        (5, (-1, 65536)), (6, (-1, 65536)), (7, (-1, 32)), (8, (-1, 32)), (18, (-1, 32))):
        for value in values:
            args = list(observe); args[index] = value
            freeze(f'observation-atomic-{index}-{value}', [*setup, call('设置观察', *args), call('执行', *base)])
    for size in (0, 11, 13):
        freeze('observation-arity-' + str(size), [*setup, call('设置观察', *observe[:7], *([0] * size)), call('设置观察IV', 1, *([0] * size)), call('设置个体观察', 1, -1, -1, *([0] * size))])
    for species in (1, 29, 32, 81, 113, 128, 313, 314, 387, 2147483647):
        freeze('gender-' + str(species), [call('设置观察IV', species, *ivs), *[call('计算实际性别', pid) for pid in (-2147483648, -1, 0, 30, 31, 126, 127, 253, 254, 255, 256, 32767, 32768, 65535, 2147483647)]])
    freeze('missing-data', [*setup, call('计算实际性别', 1), call('执行', *base)], with_data=False)
    freeze('missing-parents', [observation, call('执行', *base)])
    freeze('missing-observation', [parents, call('执行', *base)])
    sample = freeze('known-six-hits', [*setup, call('执行', *base), *getters, *result_calls(0), *result_calls(4), *result_calls(5)])
    assert sample.total_hits == 6 and len(sample.results) == 5
    large = [*setup, call('执行', 0, 4660, 4660, 0, 400, 0, 400, 0, 0, 11, 70, 256), *getters, *result_calls(0), *result_calls(255)]
    freeze('large-400-range', large)
    for method in (11, 12, 13, 14):
        for compatibility in (20, 50, 70):
            for relation in (0, 1):
                args = [relation, 65535, 65535 if relation == 0 else 0, 3, 35, 7, 23, 3, 5, method, compatibility, 256]
                freeze(f'full-candidates-{method}-{compatibility}-{relation}', [*setup, call('执行', *args), *getters])
                freeze(f'method-{method}-compatibility-{compatibility}-relation-{relation}', [*setup, call('执行', *args), *getters, *result_calls(0), *result_calls(255), call('应用FRLG遗传'), call('删除可选项', -1, 8), call('重置结果')])
    for index, invalids in ((0, (-1, 2)), (1, (-1, 65536, 1)), (2, (-1, 65536)), (3, (-1, 3)),
        (4, (-1, 20001, 2147483647)), (5, (-1, 3)), (6, (-1, 20001, 2147483647)),
        (7, (-1,)), (8, (-1,)), (9, (10, 15)), (10, (19, 21, 49, 51, 69, 71)), (11, (0, 257, 2147483647))):
        for invalid in invalids:
            args = list(base); args[index] = invalid
            freeze(f'invalid-scan-{index}-{invalid}', [*setup, call('执行', *base), call('执行', *args), *getters])
    for index, limit in enumerate((1, 5, 256)):
        args = list(base); args[4] = args[6] = 35; args[11] = limit
        freeze('save-limit-' + str(limit), [*setup, call('执行', *args), *getters, *result_calls(0), *result_calls(limit - 1), *result_calls(limit), call('保存当前结果')])
    for field in (4, 6):
        args = list(base); args[field] = 20000
        freeze('range-max-' + str(field), [*setup, call('执行', *args), *getters])
    for seed_text in ('1234', '0x1234', '0x_1234', '+0X_１２３４', '０x１２３４', '١٢٣٤', '\u2003 1234 \u001c', '1_2_3_4',
        '１２ＡＢ', '1234tail', '1__234', '_1234', '1234_', '', '0x', '0x__1234', '-1', '1' * 100, '1234\x00'):
        freeze('hex-' + repr(seed_text), [*setup, call('执行', *base), call('执行HEX', 0, seed_text, seed_text, *base[3:]), *getters])
    # Match the exact IVs/PID of an independently observed first candidate.
    first = sample.results[0]
    from frlg_planner.automation.frlg_compute_runtime import static_nature
    exact = [value for iv in first['iv'] for value in (iv, iv)]
    for species in (1, 29, 314):
        for nature in (-1, static_nature(first['pid_hi'], first['pid_lo'])):
            for gender in (-1, 0, 1, 2):
                freeze(f'filters-{species}-{nature}-{gender}', [parents, call('设置观察', species, nature, gender, -1, -1, 0, 0, *exact), call('执行', *base), *getters])
    for ability in (-1, 0, 1):
        for shiny in (-1, 0, 1):
            freeze(f'ability-shiny-{ability}-{shiny}', [parents, call('设置观察', 1, -1, -1, ability, shiny, first['pid_hi'], first['pid_lo'], *ivs), call('执行', *base), *getters])
    rng = random.Random(731)
    for identifier in range(48):
        seed, pickup = rng.randrange(65536), rng.randrange(65536)
        args = [1, seed, pickup, 0, rng.randrange(15), 0, rng.randrange(15), rng.randrange(50), rng.randrange(50), rng.choice((11, 12, 13, 14)), rng.choice((20, 50, 70)), rng.choice((1, 5, 256))]
        freeze('random-731-' + str(identifier), [call('设置双亲', *[rng.randrange(32) for _ in range(12)]), call('设置个体观察', rng.choice((1, 29, 81, 128, 313, 314)), rng.choice((-1, 0, 24)), rng.choice((-1, 0, 1, 2)), *ivs), call('执行', *args), *getters])
    for method in (11, 12, 13, 14):
        args = [0, 0x1234, 0x1234, 2147483645, 2147483647, 2147483645, 2147483647, 2147483647, 2147483647, method, 70, 256]
        freeze('affine-int32-frames-' + str(method), [*setup, call('执行', *args), *getters], affine=True)
    freeze('affine-int32-advance', [call('RNG推进', 2147483647), call('RNG推进', 2147483647), call('RNG前进一步')], affine=True)

    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as generated:
        metadata = json.loads(generated.read('reference.json'))
        library = generated.read('blobs/' + metadata['cases'][0]['files']['lib/28_反查_孵蛋.ecs']).decode('utf8')
    project = frozen / '孵蛋 中文工程'; (project / 'lib').mkdir(parents=True)
    (project / 'lib/28_反查_孵蛋.ecs').write_text(library, encoding='utf8')
    host_cases = [('generated-candidates', [*setup, call('执行', *base), *getters, *result_calls(0)], None),
        ('large-scan', large, None),
        ('negative-and-unicode', [*setup, call('异或16', -1, 65536), call('应用一项遗传', -1, 2147483647), call('取可选项', -2147483648), call('执行HEX', 0, '+0X_１２３４', '０x１２３４', *base[3:]), *getters], None),
        ('missing-sidecar', [call('取可选项', 3)], 'python_egg_reverse.json'),
        ('missing-data', [*setup, call('执行', *base)], 'python_data.json'),
        ('uninitialized-options', [call('删除可选项', 0, 2)], None),
        ('uninitialized-random', [call('应用FRLG遗传')], None),
        ('missing-pid', [call('当前结果匹配')], None),
        ('array-outside', [call('应用一项遗传', 6, 0)], None)]
    for identifier, calls, missing in host_cases:
        text = '\n'.join('$r=' + row['name'] + '(' + ','.join(json.dumps(value, ensure_ascii=False) for value in row['args']) + ')\nPRINT "RESULT=" & $r' for row in calls) + '\nX 1'
        for name, contents in (('python_egg_reverse.json', '{}'), ('python_data.json', data_json)):
            snapshot = project / name
            if missing == name: snapshot.unlink(missing_ok=True)
            else: snapshot.write_text(contents, encoding='utf8')
        row = dict(id=identifier, text=text, missing=missing)
        process = subprocess.Popen([sys.executable, '-X', 'utf8', '-u', str(frozen / 'runtime/python/script_host.py')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf8', cwd=frozen)
        timer = threading.Timer(30, process.kill); timer.start(); events = []
        try:
            process.stdin.write(json.dumps(dict(text=text, name='孵蛋.ecs', scriptDir=str(project), rootDirectory=str(project)), ensure_ascii=False) + '\n'); process.stdin.flush()
            for line in process.stdout:
                event = json.loads(line)
                if event.get('event') != 'script.progress': events.append(event)
                if event.get('event') == 'request':
                    process.stdin.write(json.dumps(dict(id=event['id'], result={})) + '\n'); process.stdin.flush()
                if event.get('event') == 'script.done': break
            process.stdin.close(); process.wait(timeout=5)
            assert process.returncode == 0 and not process.stderr.read()
            expected = 'completed' if identifier in ('generated-candidates', 'large-scan', 'negative-and-unicode', 'missing-data') else 'failed'
            assert events[-1]['status'] == expected, (identifier, events[-1])
            row['events'] = events; runs.append(row)
        finally:
            timer.cancel()
            if process.poll() is None: process.kill(); process.wait()

result = dict(reference_revision=REVISION, random_seed=731, affine_crosschecks=18, sessions=sessions, library=library, runs=runs)
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: old = json.loads(previous.read('reference.json'))
    for group in ('sessions', 'runs'):
        current = {row['id']: row for row in result[group]}
        for row in old[group]: assert current[row['id']] == row, 'Refusing changed egg oracle: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    entry = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); entry.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(entry, json.dumps(result, ensure_ascii=False, separators=(',', ':')) + '\n')
print(f'Frozen {len(sessions)} egg sessions / {sum(len(row["calls"]) for row in sessions)} calls / {len(runs)} host scripts; {DESTINATION.stat().st_size} bytes')
