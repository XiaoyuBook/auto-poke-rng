"""Freeze the original FRLG scanner, shared votes and refinement before porting.

Only the pinned Python runtime and existing frozen generated project supply
expected data. The zip retains all candidate/state fields, not just hit counts.
"""
import copy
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
DESTINATION = ROOT / 'tests/fixtures/frlg-main-reverse-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
sessions, runs = [], []


def encode(value):
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) > 9007199254740991:
        return {'integer': str(value)}
    if isinstance(value, (list, tuple)):
        return [encode(item) for item in value]
    if isinstance(value, dict):
        return {key: encode(item) for key, item in value.items()}
    return value


def call(name, *args, repeat=1):
    return dict(name=name, args=list(args), **({'repeat': repeat} if repeat != 1 else {}))


def entry(name):
    return call('Python反查执行入口', name)


def put(**values):
    return dict(put=values)


with tempfile.TemporaryDirectory(prefix='main-reverse-oracle-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]
    from frlg_planner.automation.frlg_main_reverse_runtime import MainReverseSession, STATS, FUNCTIONS
    from frlg_planner.automation.frlg_vote_runtime import CalibrationVoteSession
    from frlg_planner.automation.seed_table_runtime import SeedTableRuntime
    from frlg_planner.automation.frlg_catalog_runtime import CatalogRuntime
    from frlg_planner.automation.frlg_wild_data_runtime import WildDataRuntime
    from frlg_planner.automation.frlg_data_runtime import DataRuntime
    from frlg_planner.automation.frlg_compute_runtime import extern_functions as compute_functions
    from easycon.native.errors import ScriptCancelled

    project = frozen / '中文 反查工程'
    shutil.copytree(ROOT / 'tests/fixtures/frlg-script-tables/project', project)
    for name in ('python_vote.json', 'python_main_reverse.json'):
        (project / name).write_text('{}', encoding='utf8')
    seed = SeedTableRuntime.from_project(project)
    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as generated:
        catalogue = json.loads(generated.read('reference.json'))
        formal = next(row for row in catalogue['cases'] if row['id'] == 'wild/formal')
        metadata = json.loads(generated.read('blobs/' + formal['files']['python_main_reverse.json']))
        sources = {kind: generated.read('blobs/' + next(row for row in catalogue['cases'] if row['id'] == 'wild/' + kind)['files']['main.ecs']).decode('utf8').replace('\r\n', '\n') for kind in ('formal', 'timeline')}

    base = {name: [] if kind == '数组' else '' if kind == '文本' else 0 for name, kind in metadata['inputs'].items()}
    target = next(i for i in range(seed.get_max_index(1) + 1) if seed.get_seed_hex(1, i, 0) == '7422')
    base.update(游戏版本=1, Seed最大索引=seed.get_max_index(1), 目标索引=target, 有效Seed容差=1,
                有效最小消耗帧=0, 有效最大消耗帧=32, 目标消耗帧=32, 反查算法=101,
                目标全国图鉴编号=42, 性别阈值=127, 识图性格=0, 识图性别=-1, 调试日志输出=1,
                野生PID尝试上限=2000, TV单次消耗帧=314, 候选权重Seed=2, 候选权重帧=3)
    for stat in STATS:
        base[stat + '最大'] = 31
    configuration = [call('投票设置配置', 40, 81, 6, 13, 314, 2, 1, 20, 41, 4, 3), call('投票重置')]

    def freeze(identifier, calls, initial=None, cancel_at=0):
        logs, results, checks = [], [], 0
        vote = CalibrationVoteSession(seed_runtime=seed)
        def checkpoint():
            nonlocal checks
            checks += 1
            if checks == cancel_at:
                raise ScriptCancelled('test stop')
        session = MainReverseSession(seed_runtime=seed, vote_session=vote, emit=logs.append, checkpoint=checkpoint)
        session.state.update(copy.deepcopy(base if initial is None else initial))
        callbacks = {**vote.extern_functions(), **session.extern_functions()}
        def snapshot():
            return copy.deepcopy(dict(state=session.state, vote={key: value for key, value in vote.__dict__.items() if key not in ('seed_runtime', 'emit')},
                refinement={key: value for key, value in session.__dict__.items() if key.startswith('refinement_')}))
        for operation in calls:
            if 'put' in operation:
                for name, value in operation['put'].items():
                    session.put(name, copy.deepcopy(value))
                results.append(dict(result=0))
                continue
            outcomes = []
            for _ in range(operation.get('repeat', 1)):
                try:
                    outcomes.append(dict(result=callbacks[operation['name']](*operation['args'])))
                except Exception as error:
                    outcomes.append(dict(error=dict(type=type(error).__name__, message=str(error))))
            results.append(outcomes if 'repeat' in operation else outcomes[0])
        sessions.append(encode(dict(id=identifier, initial=base if initial is None else initial, calls=calls, cancel_at=cancel_at,
            expected=dict(results=results, logs=logs, checkpoints=checks, **snapshot()))))

    for method in (1, 2, 4, 101, 102, 104, 199, -1, 99):
        freeze('scan-method-' + str(method), configuration + [put(反查算法=method), entry('执行反查扫描')])
    ranges = [(-2, -1), (0, 0), (3, 2), (2147483647, 2147483647), (-2147483648, -2147483648)]
    for low, high in ranges:
        freeze('frame-range-' + str(low), configuration + [put(有效最小消耗帧=low, 有效最大消耗帧=high), entry('执行反查扫描')])
    for game in (1, 2, 3):
        for index in (0, seed.get_max_index(game), -2147483648, 2147483647):
            freeze(f'seed-edge-{game}-{index}', configuration + [put(游戏版本=game, Seed最大索引=seed.get_max_index(game), 目标索引=index, 有效最大消耗帧=4), entry('执行反查扫描')])
    for mode, tolerance, attempts in ((99, 1, 2000), (0, -1, 2000), (0, 1, 0), (0, 1, 1), (0, 2147483647, 0), (0, -2147483648, 1)):
        freeze(f'limits-{mode}-{tolerance}-{attempts}', configuration + [put(Seed模式=mode, 有效Seed容差=tolerance, 野生PID尝试上限=attempts, 有效最大消耗帧=3), entry('执行反查扫描')])
    observed = {stat + suffix: value for stat, value in zip(STATS, (30, 28, 31, 31, 31, 30)) for suffix in ('最小', '最大')}
    freeze('golbat-expand-update-observation', configuration + [put(**observed, 有效Seed容差=0, 有效最小消耗帧=25295, 有效最大消耗帧=25295), entry('执行反查扫描'),
        put(有效最大消耗帧=25297), entry('执行反查扫描'), call('Python反查读文本', '命中Seed'), call('Python反查读整数', '命中消耗帧'), put(HP最小=32), entry('执行反查扫描')])
    for species, gender in ((243, 0), (244, 254), (245, 255), (42, 127)):
        calls = configuration[:]
        for method in (1, 2, 4, 101, 102, 104):
            calls += [put(候HI=38233, 候LO=17010, 当前反查算法=method, 目标全国图鉴编号=species, 性别阈值=gender), entry('按算法生成个体'), entry('检查是否匹配')]
        freeze(f'roamer-gender-{species}', calls)
    for packed in (42 + 512 * 10 + 65536 * 10, 42 + 512 * 10 + 65536 * 9, -1, 2147483647):
        freeze(f'wild-slot-{packed}', [put(当前反查算法=101, 野生槽验证启用=1, 野生遇敌值=99, 当前野生百分槽表=[0] * 100,
            当前野生槽打包表=[packed], 野生遭遇初始等级=10), entry('检查是否匹配')])
    for slots in ([], [-1] * 100, [3] * 100):
        freeze('bad-slot-' + str(len(slots)) + '-' + str(slots[:1]), [put(当前反查算法=101, 野生槽验证启用=1, 当前野生百分槽表=slots, 当前野生槽打包表=[]), entry('检查是否匹配')])
    for high, low in ((-1, 0), (-2147483648, -2147483648), (2147483647, 2147483647), (65536, -1)):
        freeze(f'noncanonical-rng-{high}-{low}', [put(临HI=high, 临LO=low, 候HI=high, 候LO=low, 当前反查算法=1), entry('临时RNG前进一次'), entry('按算法生成个体')])
    rng = random.Random(731)
    for i in range(24):
        freeze('random-731-' + str(i), configuration + [put(反查算法=rng.choice((1, 2, 4, 101, 102, 104, 199)), 进入TV=rng.randrange(2),
            有效最小消耗帧=rng.randrange(10000), 有效最大消耗帧=10002, 有效Seed容差=0, 目标索引=rng.randrange(seed.get_max_index(1) + 1),
            消耗帧实际执行修正量=rng.randint(-2147483648, 2147483647), Seed累计修正索引=rng.randint(-2147483648, 2147483647)), entry('执行反查扫描')])
    for period in (-20, 0, 1, 20, 2147483647):
        freeze('tv-period-' + str(period), configuration + [put(进入TV=1, TV单次消耗帧=period, 有效最大消耗帧=32), entry('执行反查扫描')])
    freeze('missing-state-and-entry', [entry('执行反查扫描'), call('Python反查读整数', '不存在😀'), call('Python反查执行入口', '错误入口'), call('Python细分取整数', 'points')], initial={})
    for key in ('Seed最大索引', '目标索引', '有效Seed容差', 'NXSeed平台偏移MS', '性别阈值', '野生PID尝试上限', '识图性别', 'TV单次消耗帧', '游戏版本'):
        incomplete = copy.deepcopy(base); incomplete.pop(key)
        freeze('missing-field-' + key, configuration + [entry('执行反查扫描')], initial=incomplete)
    freeze('unicode-put-get-array', [call('Python反查写文本', '名字😀', '中文\né'), call('Python反查读文本', '名字😀'),
        call('Python反查写数组', '数组', [-2147483648, 2147483647]), call('Python反查写整数', '整数', -2147483648), call('Python反查读整数', '整数'), call('IV是否在范围', 1, 2, 0)], initial={})
    for cancelled in (1, 2, 3, 5):
        freeze('cancel-checkpoint-' + str(cancelled), configuration + [put(有效最大消耗帧=10000000), entry('执行反查扫描')], cancel_at=cancelled)
    refinement = configuration + [call('共同区设置严格模式', 1), put(跨组筛选收集启用=1), call('Python细分开始', 2)]
    model = [3, 0, 0, 0, 600000, 0, 45, 30, 35, 20, 20, 45, *([0] * 6)]
    freeze('refinement-rescan-shared-votes', refinement + [entry('执行反查扫描'), entry('执行反查扫描'), call('Python细分决策', *model), call('Python细分中止', '取消糖果'), call('共同区提交')])
    freeze('refinement-unique-real-golbat', refinement + [put(**observed, 有效Seed容差=0, 有效最小消耗帧=25295, 有效最大消耗帧=25297), entry('执行反查扫描'), call('Python细分决策', *model)])

    # The following candidates are controlled inputs to collect(), not injected
    # into its output list. They mirror existing adaptive-policy regression data.
    def candidate(index, frame, atk=0, method=101):
        values = dict(匹配=1, 当前MS=100 + index, 当前Seed=f'{index:04X}', 当前消耗帧=frame, 种子索引=index,
            差索引=index - 10, 当前反查算法=method, 个体性格=0, 个体性别=0, 野生锁定性格=0, 野生PID尝试=1)
        values.update({'个体' + stat + 'IV': atk if stat == 'ATK' else 0 for stat in STATS})
        return [put(**values), entry('处理匹配候选')]
    setup = configuration + [call('共同区设置严格模式', 1), call('Python细分开始', 1), entry('重置本轮候选状态')]
    two = setup + candidate(10, 100) + candidate(11, 102, 1)
    freeze('refine-low-level-over-eight', two + [call('Python细分决策', *[level, level - 3, 0, *model[3:]]) for level in range(3, 13)] + [call('Python细分决策', 13, 10, 8, *model[3:])])
    freeze('refine-identical-ivs', setup + candidate(10, 100) + candidate(11, 102) + [call('Python细分决策', *model), call('Python细分中止', '重复结束')])
    freeze('refine-unique-point-stable-method', setup + candidate(10, 100, method=104) + candidate(10, 100, method=102) + [call('Python细分决策', *model)])
    for reason, args in [('time', [3, 0, 0, 600000, *model[4:]]), ('level-zero', [0, *model[1:]]), ('level-101', [101, *model[1:]]), ('parameters', model[:-1]), ('budget', [3, 0, 8, *model[3:]])]:
        freeze('refine-limit-' + reason, two + [call('Python细分决策', *args)])
    freeze('refine-no-level-progress', two + [call('Python细分决策', *model), call('Python细分决策', 3, 1, *model[2:])])
    freeze('refine-empty', setup + [call('Python细分决策', *model)])
    overflow = setup + candidate(10, 100) + [call('Python反查执行入口', '处理匹配候选', repeat=4096), call('Python细分决策', *model)]
    freeze('refine-overflow-4097', overflow)
    history = []
    for index in (10, 11, 12):
        history += [call('共同区开始扫描'), call('共同区收集配对', 100 + index, 90 + index, index), call('共同区提交')]
    freeze('refine-prior-common-trust', setup + history + [call('共同区开始扫描')] + candidate(11, 101, method=102) + candidate(30, 400) + [
        call('共同区收集配对', 111, 101, 11), call('共同区收集配对', 130, 400, 30), call('Python细分决策', *model)])

    # Replay two existing captured-observation cases across the original costly
    # 41 Seeds x 2,001 frames x three wild methods, with real level intersections.
    observations = json.loads((ROOT / 'tests/fixtures/frlg-caterpie-observations.json').read_bytes())
    catalog = CatalogRuntime.from_project(project).extern_functions()
    wild = WildDataRuntime.from_project(project)
    data, compute = DataRuntime.from_project(project).extern_functions(), compute_functions()
    location = catalog['规范化遭遇地点']('常青森林'); table = wild.find(1, 101, location)
    assert table >= 0
    recorded_states = []
    for round_number in (1, 6):
        ranges = {}; observed_state = copy.deepcopy(base)
        rows = [row for row in observations['observations'] if row['round'] == round_number]
        for row in rows:
            bases = [data['取种族' + stat](1, row['species']) for stat in STATS]
            for i, stat in enumerate(STATS):
                args = [bases[i], 0, row['level'], row['stats'][i]]
                if i:
                    args += [row['nature'], (0, 1, 3, 4, 2)[i - 1]]
                prefix = '计算HP_IV' if i == 0 else '计算非HP_IV'
                low, high = compute[prefix + '最小'](*args), compute[prefix + '最大'](*args)
                old_low, old_high = ranges.get(stat, (0, 31))
                ranges[stat] = max(low, old_low), min(high, old_high)
                observed_state[stat + '最小'], observed_state[stat + '最大'] = ranges[stat]
        observed_state.update(反查算法=199, 目标全国图鉴编号=row['species'], 识图性格=row['nature'], 识图性别=row['gender'],
            野生遭遇初始等级=rows[0]['level'], 野生槽验证启用=1, 当前野生槽打包表=[wild.packed(table, slot) for slot in range(12)],
            当前野生百分槽表=[wild.slot(101, percent) for percent in range(100)], 目标消耗帧=25296,
            有效Seed容差=20, 有效最小消耗帧=24296, 有效最大消耗帧=26296)
        freeze('recorded-caterpie-round-' + str(round_number), configuration + [call('Python细分开始', round_number), entry('执行反查扫描')], initial=observed_state)
        points = {(c['当前Seed'], c['当前消耗帧']) for c in sessions[-1]['expected']['refinement']['refinement_candidates']}
        assert (('EBC0', 25211) if round_number == 1 else ('BD96', 25290)) in points, points
        if round_number == 1:
            assert points == {('EBC0', 25211), ('EBC0', 25217)}, points
        recorded_states.append(observed_state)

    # Actual generated input/output bridges run under the unchanged old host.
    literal = lambda value: json.dumps(value, ensure_ascii=False, separators=(',', ':'))
    for kind, source in sources.items():
        declarations = '\n'.join(line for line in source.splitlines() if line.startswith('EXTERN FUNC Python'))
        functions = '\n'.join(re.search(r'(?m)^FUNC ' + name + r'.*?^ENDFUNC', source, re.S).group() for name in FUNCTIONS)
        initial = '\n'.join('$' + name + ' = ' + literal(value) for name, value in base.items())
        prints = '\n'.join('PRINT ' + literal(name + '=') + ' & $' + name for name in metadata['outputs'])
        body = '$r=Python细分开始(1)\n$r=执行反查扫描()\n' + prints + '\n$r=执行反查扫描()\n' + prints
        body += '\n$r=Python细分决策(' + ','.join(map(str, model)) + ')\nPRINT "DECISION=" & $r\nX 1'
        runs.append(dict(id='generated-' + kind, text=declarations + '\n' + initial + '\n' + functions + '\n' + body))
    initial = '\n'.join('$' + name + ' = ' + literal(value) for name, value in recorded_states[0].items())
    body = '$r=Python细分开始(1)\n$r=执行反查扫描()\n' + prints + '\nX 1'
    runs.append(dict(id='recorded-caterpie-bridge', text=declarations + '\n' + initial + '\n' + functions + '\n' + body))
    simple = 'EXTERN FUNC Python反查读整数($name: STRING): INT FROM "python:frlg_main_reverse"\n$r=Python反查读整数("不存在😀")\nX 1'
    for missing in ('none', 'seed_tables.json', 'python_vote.json', 'python_main_reverse.json'):
        runs.append(dict(id='missing-' + missing, text=simple, missing=missing, failed=True))
    for row in runs:
        removed = project / row.get('missing', 'none')
        backup = removed.read_bytes() if removed.is_file() else None
        if backup is not None:
            removed.unlink()
        process = subprocess.Popen([sys.executable, '-X', 'utf8', '-u', str(frozen / 'runtime/python/script_host.py')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf8', cwd=frozen)
        timer = threading.Timer(30, process.kill); timer.start(); events = []
        try:
            process.stdin.write(json.dumps(dict(text=row['text'], name='主反查.ecs', scriptDir=str(project), rootDirectory=str(project)), ensure_ascii=False) + '\n'); process.stdin.flush()
            for line in process.stdout:
                event = json.loads(line)
                if event.get('event') != 'script.progress':
                    events.append(event)
                if event.get('event') == 'request':
                    process.stdin.write(json.dumps(dict(id=event['id'], result={})) + '\n'); process.stdin.flush()
                if event.get('event') == 'script.done':
                    break
            process.stdin.close(); process.wait(timeout=5)
            assert process.returncode == 0 and not process.stderr.read()
            assert events[-1]['status'] == ('failed' if row.get('failed') else 'completed'), (row['id'], events[-1])
            row['events'] = events
        finally:
            timer.cancel()
            if process.poll() is None:
                process.kill(); process.wait()
            if backup is not None:
                removed.write_bytes(backup)

result = dict(reference_revision=REVISION, random_seed=731, sessions=sessions, runs=runs)
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    for group in ('sessions', 'runs'):
        current = {row['id']: row for row in result[group]}
        for row in old[group]:
            assert current[row['id']] == row, 'Refusing changed main reverse oracle: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    entry = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); entry.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(entry, json.dumps(result, ensure_ascii=False, separators=(',', ':')) + '\n')
print(f'Frozen {len(sessions)} complete main reverse sessions and {len(runs)} old host scripts; {DESTINATION.stat().st_size} bytes')
