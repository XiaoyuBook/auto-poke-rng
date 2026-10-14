"""Freeze static text, decisions and live clocks from the old Git tree.

Development oracle only. Clock values, RNG states, queue order, callbacks,
errors and transformed text are compared exactly, without tolerances.
"""
import io
import itertools
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-static-core-reference.zip'
cases = []


def wire(value):
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) > 2**53-1:
        return {'integer': str(value)}
    if isinstance(value, dict):
        return {key: wire(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [wire(item) for item in value]
    return value


with tempfile.TemporaryDirectory(prefix='bdsp-static-core-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION,
        'runtime/python', 'third_party/bdsp-automation-reference/script'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host
    from auto_bdsp_rng.automation.auto_rng import runner as core, scripts
    from auto_bdsp_rng.automation.easycon import scripts as parameters

    def snapshot(data):
        return host.ScriptSnapshot(data.get('path', '中文 空格/参数.ecs'), data['text']) if data else None

    def execute(data):
        method = data['method']
        if method == 'parse':
            return host.serialize(parameters.parse_script_parameters(data['text']))
        if method == 'apply':
            return parameters.apply_parameter_values(data['text'], data['values'])
        if method == 'replace':
            return scripts.replace_required_parameter(data['text'], data['name'], data['value'])
        if method == 'teleport':
            return scripts.prepare_teleport_slot_script_text(data['text'], data['value'], target_species=data['species'])
        if method == 'read_integer':
            return scripts.read_optional_integer_parameter(snapshot(data), data['name'])
        if method == 'offset':
            return scripts.read_advance_script_offset(snapshot(data))
        if method == 'underground':
            return core._zero_underground_advance(data['text'])
        if method == 'validate':
            entries = data['scripts']
            scripts.validate_auto_scripts(*[snapshot(entries.get(key)) for key in ['seed', 'advance', 'hit']],
                escape_script_path=snapshot(entries.get('escape')), **data.get('options', {}))
            return None
        if method == 'reachable':
            return core.is_linear_trigger_reachable(**data['arguments'])
        if method == 'after':
            return host.serialize(core.decide_after_advance_script(**data['arguments']))
        if method == 'search':
            return host.serialize(core.decide_search_target([SimpleNamespace(**row) for row in data['rows']]))
        if method in ['decide', 'finalize']:
            target = core.AutoRngTarget(**data['target'])
            function = core.decide_target_advance if method == 'decide' else core.finalize_flash_frames
            return host.serialize(function(target, **data['arguments']))
        if method != 'counter':
            raise AssertionError(method)
        timeline = data['kind'] == 'timeline'
        counter = core.ProjectXsTimelineAdvanceCounter() if timeline else core.ProjectXsAdvanceCounter()
        if not timeline:
            counter.frame_seconds = data.get('frame_seconds', 1.018)
        clock, stopped, checks = [data.get('now', 100.0)], [False], [0]
        events, results = [], []
        def stop():
            checks[0] += 1
            if data.get('stop_check') == checks[0]:
                stopped[0] = True
            return stopped[0]
        def sleep(seconds):
            events.append(['sleep', seconds, clock[0]])
            clock[0] += seconds + data.get('sleep_lag', 0.0)
            if data.get('stop_sleep'):
                stopped[0] = True
        def frame(value):
            events.append(['frame', value, clock[0]])
            if data.get('stop_frame'):
                stopped[0] = True
        def state():
            if not timeline:
                return vars(counter).copy()
            result = {**{key: value for key, value in vars(counter).items() if key != '_rng'},
                      '_rng': list(counter._rng.words) if counter._rng else None}
            # First recordings retained the mutable heap until JSON encoding.
            # Keep those golden cases unchanged, and additionally freeze every
            # intermediate queue immediately under separately identified cases.
            return host.serialize(result) if data.get('snapshot_immediately') else result
        for action in data['actions']:
            try:
                name = action['op']
                args = {key: value for key, value in action.items() if key != 'op'}
                if name == 'reset':
                    if timeline:
                        args['state'] = host.SeedState32.from_hex_words(args.pop('words'))
                    result = counter.reset(**args)
                elif name == 'set_current':
                    result = counter.set_current(**args)
                elif name == 'advance_one_frame':
                    result = counter.advance_one_frame()
                elif name == 'advance_to':
                    result = counter.advance_to(**args)
                elif name == 'run_until':
                    result = counter.run_until(**args, monotonic=lambda: clock[0], sleep=sleep, should_stop=stop,
                        on_frame=None if data.get('no_frame') else frame,
                        on_target=None if data.get('no_target') else lambda value: events.append(['target', value, clock[0]]))
                else:
                    raise AssertionError(name)
                results.append({'result': result, 'state': state()})
            except Exception as error:
                results.append({'error': {'type': type(error).__name__, 'message': str(error)}, 'state': state()})
        return {'results': results, 'events': events, 'clock': clock[0], 'checks': checks[0], 'stopped': stopped[0]}

    def record(identifier, data):
        try:
            expected = {'result': execute(data)}
        except Exception as error:
            expected = {'error': {'type': type(error).__name__, 'message': str(error)}}
        cases.append(wire({'id': identifier, 'input': data, 'expected': expected}))

    texts = ['', '\ufeff_闪帧=1\n', '_=0\n_目标帧数=+１２３\n_闪帧 = -٤٢ # 中文注释\n',
        '_闪帧 = 填入这里\n_闪帧=1_000\n_空值=\n', '_瞬移精灵槽位=1\r\n_闪帧 = 60  # 保留\r\n',
        '_闪帧=1#no-space\n_闪帧=2 #first #second\n_闪帧 =  3   \n',
        '_🙂=𑃰\n_闪帧=²\n_闪帧=1.0\n_闪帧=-0\n',
        '# _目标帧数 - １２３\n$地下过帧 = -１２\n$地下过帧=+44\n$地下过帧=2.5\n',
        '_闪帧=' + '9'*80 + '\n']
    for separator in ['\n', '\r\n', '\r', '\v', '\f', '\x1c', '\x1d', '\x1e', '\x85', '\u2028', '\u2029']:
        texts.append(separator.join(['_闪帧=1', '_目标帧数=2  # 保留', '_瞬移精灵槽位=3', '']))
    for whitespace in ['\t', '\x1f', '\xa0', '\u1680', '\u2000', '\u200b', '\u202f', '\u205f', '\u3000']:
        texts.append(f'{whitespace}_闪帧{whitespace}={whitespace}-７{whitespace}#{whitespace}注释\n_不{whitespace}是=9\n')
    script_dir = Path(temporary) / 'third_party/bdsp-automation-reference/script'
    texts.extend(path.read_text(encoding='utf-8') for path in sorted(script_dir.iterdir()) if path.suffix.lower() in ['.txt', '.ecs'])
    for index, text in enumerate(texts):
        for method in ['parse', 'apply', 'replace', 'read_integer', 'offset', 'underground']:
            record(f'text/{index}/{method}', {'method': method, 'text': text, 'name': '_闪帧', 'value': -2147483649,
                'values': {'_闪帧': -2147483649, '_目标帧数': 99999999999999999999999, '_瞬移精灵槽位': '２'}})
    for species in [None, 387, 481, 488, 492]:
        for text in ['A 100\n', '_瞬移精灵槽位=1  # 注释\r\n']:
            record(f'teleport/{species}/{len(text)}', {'method': 'teleport', 'text': text, 'species': species, 'value': 2})
    default = {'seed': {'text': 'A 100\n'}, 'advance': {'text': '_目标帧数=填入这里\n'}, 'hit': {'text': 'A 100\n'}}
    for name, entries, options in [
        ('normal', default, {}), ('no-advance', {**default, 'advance': None}, {}),
        ('no-hit', {**default, 'hit': None}, {}), ('no-parameter', {**default, 'advance': {'text': 'A 100'}}, {}),
        ('invalid-flash', {**default, 'hit': {'text': '_闪帧=填入这里'}}, {}),
        ('missing-teleport', default, {'target_species': 481}),
        ('invalid-teleport', {**default, 'hit': {'text': '_瞬移精灵槽位=填入这里'}}, {'target_species': 488}),
        ('unicode-teleport', {**default, 'hit': {'text': '_瞬移精灵槽位=+２'}}, {'target_species': 481}),
        ('escape-threshold', default, {'escape_continue': True}),
        ('escape-missing', default, {'escape_continue': True, 'shiny_threshold_seconds': 2.8}),
        ('escape-normal', {**default, 'escape': {'text': 'B 100'}}, {'escape_continue': True, 'shiny_threshold_seconds': 2.8})]:
        record('validate/' + name, {'method': 'validate', 'scripts': entries, 'options': options})
    for i, (raw, delay, current, flash, window) in enumerate(itertools.product([0, 1, 5, 6, 59, 60, 61, 300, 301, 2**31-1],
            [-1, 100], [-1, 0, 100], [None, -1, 0, 60], [0, 300])):
        record('decide/' + str(i), {'method': 'decide', 'target': {'raw_target_advances': raw, 'label': '目标'},
            'arguments': {'fixed_delay': delay, 'current_advances': current, 'fixed_flash_frames': flash, 'max_wait_frames': window}})
    rng = random.Random(731)
    for index in range(120):
        current = rng.choice([-2**31, -1, 0, 2**31-1, 2**80])
        raw = current + rng.randrange(-200, 1000)
        flash = rng.choice([None, -1, 0, 5, 60])
        arguments = {'current_advances': current, 'fixed_delay': rng.randrange(-20, 200), 'fixed_flash_frames': flash, 'npc': rng.randrange(-2, 5)}
        record('reachable/' + str(index), {'method': 'reachable', 'arguments': {'target_advances': raw, **arguments}})
        now = rng.choice([0.0, 100.0, 100000.1234567])
        record('finalize/' + str(index), {'method': 'finalize', 'target': {'raw_target_advances': raw}, 'arguments': {
            'current_advances_at_ref': arguments.pop('current_advances'), **arguments,
            'ref_time': now, 'now_monotonic': now + rng.choice([-1.0, 0.0, 1.018-1e-9, 1.018, 60.1]), 'min_final_flash_frames': rng.choice([-1, 0, 5, 30])}})
    for index, rows in enumerate([[], [{'advances': 0}], [{'advances': 3, 'pid': 1}, {'advances': 3, 'pid': 2}, {'advances': 8}],
            [{'advances': 2**80}, {'advances': -1}, {'advances': -1, 'pid': 4}]]):
        record('search/' + str(index), {'method': 'search', 'rows': rows})
    for requested in [-2**31, -1, 0, 899999, 900000, 900001, 2**80]:
        record('after/' + str(requested), {'method': 'after', 'arguments': {'requested_advances': requested, 'reseed_threshold_frames': 900000}})
    words = ['12345678', '87654321', '87654321', '12345678']
    for index in range(32):
        now = rng.choice([100.0, 100000.1234567, -42.0])
        current = rng.choice([-2**31, 0, 2**31-1])
        reset = {'op': 'reset', 'current_advances': current, 'npc': rng.randrange(-2, 4), 'now': now}
        actions = [reset] + [{'op': 'advance_to', 'now': now + delta} for delta in [-1, 1.018-1.1e-9, 1.018-1e-9, 1.018, 3.054, 20]]
        actions += [{'op': 'set_current', 'current_advances': current, 'now': now}, {'op': 'advance_one_frame'},
                    {'op': 'run_until', 'target_advances': current+20}]
        record('linear/' + str(index), {'method': 'counter', 'kind': 'linear', 'now': now, 'actions': actions, 'sleep_lag': rng.choice([0, .01, 10])})
    for kind in ['linear', 'timeline']:
        for index, flags in enumerate([{}, {'stop_check': 1}, {'stop_check': 3}, {'stop_sleep': True}, {'stop_frame': True}, {'no_target': True}, {'no_frame': True}]):
            reset = {'op': 'reset', 'current_advances': 0, 'now': 100.0}
            reset.update({'words': words, 'timeline_npc': 1, 'pokemon_npc': 2, 'white_delay': .75, 'advance_delay': 5, 'advance_delay_2': 3} if kind == 'timeline' else {'npc': 2})
            record(f'run/{kind}/{index}', {'method': 'counter', 'kind': kind, 'actions': [reset, {'op': 'run_until', 'target_advances': 42}], **flags})
    for index in range(36):
        now = rng.choice([100.0, 100000.1234567])
        reset = {'op': 'reset', 'current_advances': rng.choice([-2**31, 0, 2**31-1]), 'words': words if index < 2 else [f'{rng.getrandbits(32):08X}' for _ in range(4)],
            'now': now, 'timeline_npc': rng.randrange(0, 4), 'pokemon_npc': rng.randrange(0, 4), 'white_delay': rng.choice([-.5, 0, .75]),
            'advance_delay': rng.choice([-1, 0, 5]), 'advance_delay_2': rng.choice([-1, 0, 13])}
        actions = [reset] + [{'op': 'advance_to', 'now': now + delta} for delta in [-1, -.01, 0, .75, 1.017-1.1e-9, 1.017-1e-9, 1.017, 10.17, 11.187, 31.234, 100.0]]
        record('timeline/' + str(index), {'method': 'counter', 'kind': 'timeline', 'actions': actions})
    record('timeline/uninitialized', {'method': 'counter', 'kind': 'timeline', 'actions': [{'op': 'advance_to', 'now': 100.0}]})
    for field in ['timeline_npc', 'pokemon_npc']:
        record('timeline/negative-' + field, {'method': 'counter', 'kind': 'timeline', 'actions': [
            {'op': 'reset', 'current_advances': 0, 'now': 100.0, 'words': words, field: -1}]})
    for current in [2**63-1, -2**63, 2**80]:
        record('timeline/wide-' + str(current), {'method': 'counter', 'kind': 'timeline', 'snapshot_immediately': True, 'actions': [
            {'op': 'reset', 'current_advances': current, 'now': 100.0, 'words': words,
             'timeline_npc': 0, 'pokemon_npc': 0, 'advance_delay': 5, 'advance_delay_2': 3},
            {'op': 'advance_to', 'now': 100.0}, {'op': 'advance_to', 'now': 112.0}]})
    for row in list(cases):
        if row['input'].get('kind') == 'timeline':
            record('immediate/' + row['id'], {**row['input'], 'snapshot_immediately': True})

document = {'reference_revision': REVISION, 'random_seed': 731, 'comparison': 'Exact text, integers, clock doubles, callbacks and internal state; no tolerance.', 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} static core cases; {DESTINATION.stat().st_size} bytes')
