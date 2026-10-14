"""Record complete frozen AutoRngRunner workflows at explicit service boundaries.

Search rows and observations are fixed service inputs, not new implementation
expectations. Image recovery, real searches, OCR and devices have separate tests.
"""
import io
import json
from dataclasses import fields, replace
from pathlib import Path
import random
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-static-reference.zip'
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-static-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host
    from auto_bdsp_rng.automation.auto_rng import runner as module
    from auto_bdsp_rng.automation.auto_rng import models
    from auto_bdsp_rng.automation.auto_rng.starter_flow import StarterTargetMissed

    scripts = {key: {'path': '中文 空格/' + label + '.ecs', 'text': text} for key, label, text in [
        ('seed', '测种', 'A 10\n'), ('advance', '过帧', '_目标帧数=100\n$地下过帧=-１２\n$精灵切换开关=０\nA 20\n'),
        ('hit', '撞闪', 'B 30\n'), ('escape', '逃跑', 'Y 40\n'), ('reverse', '反查', 'X 50\n')]}
    words = ['12345678', '87654321', '87654321', '12345678']
    default_rows = [{'advances': 103, 'pid': 1, 'ec': 2, 'nature': 3}, {'advances': 110, 'pid': 4, 'ec': 5, 'nature': 6}]

    def record(identifier, inputs=None):
        inputs = inputs or {}
        config = {'parameters': {'start': 'script', **inputs.get('parameters', {})},
                  'scripts': {**scripts, **inputs.get('scripts', {})}}
        data = {**inputs, 'config': config}
        args = {key: value for key, value in config['parameters'].items() if key != 'start'}
        args.update({key+'_script_path': host.ScriptSnapshot(value['path'], value['text']) if value else None for key, value in config['scripts'].items()})
        args['start_phase'] = {'script': models.AutoRngPhase.RUN_SEED_SCRIPT, 'capture': models.AutoRngPhase.CAPTURE_SEED, 'reidentify': models.AutoRngPhase.REIDENTIFY}[config['parameters']['start']]
        clock = [inputs.get('now', 100.0)]
        events, calls, returns, indices = [], [], [], {}
        stop_used = False
        runner = None
        def stop_once():
            nonlocal stop_used
            if not stop_used:
                stop_used = True
                runner.stop()
        def failure(spec):
            kind = {'RuntimeError': RuntimeError, 'ValueError': ValueError, 'TypeError': TypeError, 'StarterTargetMissed': StarterTargetMissed}[spec.get('type', 'RuntimeError')]
            if spec.get('cause'):
                try:
                    failure(spec['cause'])
                except Exception as cause:
                    raise kind(spec['message']) from cause
            raise kind(spec['message'])
        def call(name, payload=None):
            indices[name] = indices.get(name, 0) + 1
            entry = {'method': name, 'clock': clock[0], **(payload or {})}
            calls.append(entry)
            clock[0] += inputs.get(name+'_seconds', 0.0)
            if inputs.get('stop_service') == name and indices[name] >= inputs.get('stop_service_index', 1):
                stop_once()
            error = inputs.get('service_errors', {}).get(name)
            if error and indices[name] >= error.get('at', 1):
                failure(error)
        def batch(name, default):
            values = inputs.get(name+'_batches', [default])
            return values[min(indices.get(name, 1)-1, len(values)-1)]
        def seed(name, previous=None):
            call(name, {'seed': host.serialize(previous)} if previous is not None else None)
            entry = batch(name, {})
            clock[0] += entry.get('seconds', 0.0)
            if entry.get('stop'):
                stop_once()
            if entry.get('error'):
                failure(entry['error'])
            advance = entry.get('current_advances', 0)
            if entry.get('use_hint'):
                advance = (previous.expected_advances_hint or previous.current_advances) + entry.get('offset', 0)
            options = {key: value for key, value in entry.items() if key in {field.name for field in fields(models.AutoRngSeedResult)} and key not in ['seed', 'current_advances', 'timing_seed']}
            if entry.get('timing_words'):
                options['timing_seed'] = host.SeedState32.from_hex_words(entry['timing_words'])
            return models.AutoRngSeedResult(host.SeedState32.from_hex_words(entry.get('words', words)), current_advances=advance, **options)
        def search(captured, lead=None, nature=None):
            name = 'search' if lead is None else 'search_sync'
            call(name, {'seed': host.serialize(captured), 'lead': lead, 'nature': nature})
            return [SimpleNamespace(**row) for row in batch(name, default_rows)]
        def script(text, name):
            call('script', {'text': text, 'name': name})
        def shiny(text, name, threshold):
            call('shiny', {'text': text, 'name': name, 'threshold': threshold})
            item = batch('shiny', {'is_shiny': False, 'interval_seconds': 1.25})
            return models.ShinyCheckResult(**item) if item is not None else None
        def starter(captured, target, delay):
            call('starter', {'seed': host.serialize(captured), 'target': host.serialize(target), 'delay': delay})
            return models.ShinyCheckResult(**batch('starter', {'is_shiny': True, 'interval_seconds': 3.1}))
        def reverse(captured, target):
            call('reverse', {'seed': host.serialize(captured), 'target': host.serialize(target)})
            return batch('reverse', [102, 101, 102, 99])
        def delay():
            call('delay'); return batch('delay', config['parameters'].get('fixed_delay', 100))
        def zoom():
            call('zoom'); return batch('zoom', False)
        def sleep(seconds):
            call('sleep', {'seconds': seconds})
            clock[0] += seconds + inputs.get('sleep_lag', 0.0)
        def progress(value):
            indices['progress'] = indices.get('progress', 0) + 1
            events.append({'event': 'progress', 'progress': host.serialize(value), 'clock': clock[0]})
            condition = inputs.get('stop_progress', {})
            if condition and (condition.get('phase') is None or value.phase.value == condition['phase']) and value.loop_index >= condition.get('loop', 0) and indices['progress'] >= condition.get('index', 0):
                stop_once()
        services = module.AutoRngServices(
            current_seed=None if inputs.get('no_current') else lambda: seed('current'),
            capture_seed=lambda: seed('capture'), reidentify=lambda previous: seed('reidentify', previous),
            reidentify_exit=None if inputs.get('no_exit') else lambda previous: seed('exit', previous),
            search_candidates=search, search_sync=None if inputs.get('no_sync') else search,
            run_script_text=script, run_hit_script_with_shiny_check=None if inputs.get('no_shiny') else shiny,
            run_reverse_lookup=None if inputs.get('no_reverse') else reverse,
            resolve_round_delay=None if inputs.get('no_delay') else delay,
            record_delay_observation=None if inputs.get('no_record') else lambda candidates: call('record', {'candidates': list(candidates)}),
            recover_zoom_mode=None if inputs.get('no_zoom') else zoom,
            run_starter_flow=None if inputs.get('no_starter') else starter,
            stop_current_script=None if inputs.get('no_stop') else lambda: call('stop_script'),
            monotonic=lambda: clock[0], sleep=sleep)
        runner = module.AutoRngRunner(models.AutoRngConfig(script_dir=Path('中文 空格'), **args), services=services,
            progress_callback=progress, log_callback=lambda message: events.append({'event': 'log', 'message': message}),
            history_callback=lambda name, args: events.append({'event': 'history', 'name': name, 'args': host.serialize(args)}))
        previous_strftime = module.time.strftime
        module.time.strftime = lambda *_args: '12:34:56'
        try:
            for action in inputs.get('actions', [{'method': 'run', 'max_steps': 40}]):
                try:
                    method = action['method']
                    result = None
                    if method == 'run':
                        result = runner.run(max_steps=action.get('max_steps', 10000))
                    elif method == 'stop':
                        runner.stop()
                    elif method == 'advance_clock':
                        clock[0] += action['seconds']
                    elif method == 'set_phase':
                        runner.progress = replace(runner.progress, phase=models.AutoRngPhase(action['phase']), **action.get('updates', {}))
                    else:
                        raise AssertionError(method)
                    returns.append({'result': host.serialize(result)})
                except Exception as error:
                    returns.append({'error': {'type': type(error).__name__, 'message': str(error)}})
        finally:
            module.time.strftime = previous_strftime
        state = {key: host.serialize(value) for key, value in vars(runner).items() if key.startswith('_') and key != '_advance_counter'}
        counter = runner._advance_counter
        counter_state = {field.name: getattr(counter, field.name) for field in fields(counter)}
        if '_rng' in counter_state:
            counter_state['_rng'] = list(counter._rng.words) if counter._rng else None
        state['_advance_counter'] = {'kind': 'timeline' if isinstance(counter, module.ProjectXsTimelineAdvanceCounter) else 'linear', 'state': counter_state}
        # Preserve repeated original inputs while assigning each a distinct ID.
        suffix = 2
        unique_id = identifier
        while any(row['id'] == unique_id for row in cases):
            unique_id = identifier + '/repeat-' + str(suffix)
            suffix += 1
        cases.append({'id': unique_id, 'input': data, 'expected': {'events': events, 'calls': calls, 'returns': returns,
            'state': host.serialize(state), 'progress': host.serialize(runner.progress), 'clock': clock[0]}})

    record('normal/software-wait')
    record('normal/capture-start', {'parameters': {'start': 'capture'}})
    record('normal/reidentify-start', {'parameters': {'start': 'reidentify'}})
    record('normal/debug', {'parameters': {'debug_output': True}})
    for flash in [0, 5, 60]:
        for raw in [100+flash, 100+flash+5, 100+flash+6, 100+2*flash, 100+2*flash+1]:
            record(f'flash/{flash}/{raw}', {'scripts': {'hit': {'path': '中文 空格/撞闪.ecs', 'text': f'_闪帧={flash}\nB 30\n'}},
                'search_batches': [[{'advances': raw}]]})
    for name, fields_ in [
        ('advance', {'search_batches': [[{'advances': 1000}]], 'reidentify_batches': [{'use_hint': True}]}),
        ('advance-offset', {'search_batches': [[{'advances': 1000}]], 'reidentify_batches': [{'use_hint': True, 'offset': -3}]}),
        ('advance-recapture', {'search_batches': [[{'advances': 1000}], default_rows], 'parameters': {'reseed_threshold_frames': 400}}),
        ('timeline', {'capture_batches': [{'advance_mode': 'timeline', 'timeline_npc': 1, 'pokemon_npc': 2, 'white_delay': .5, 'advance_delay': 1, 'advance_delay_2': 3}]}),
        ('sleep-lag', {'sleep_lag': 20.0}), ('search-cost', {'search_seconds': 20.0}),
        ('seed-script-cost', {'script_seconds': .123}), ('no-candidates', {'search_batches': [[]]}),
        ('repeated-seed-guard', {'search_batches': [[]], 'parameters': {'loop_mode': 'infinite'}}),
        ('two-loops', {'parameters': {'loop_mode': 'count', 'loop_count': 2}}),
        ('no-candidates-count', {'search_batches': [[]], 'parameters': {'loop_mode': 'count', 'loop_count': 2}}),
        ('zoom-recovery', {'search_batches': [[], default_rows], 'parameters': {'loop_mode': 'count', 'loop_count': 2}, 'zoom_batches': [True]}),
        ('five-capture-errors', {'capture_batches': [{'error': {'message': '模拟测种失败'}}]}),
        ('capture-recovered', {'capture_batches': [{'error': {'message': '模拟测种失败'}}, {}]}),
        ('reachable-before-dedup', {'capture_batches': [{'npc': 1}], 'search_batches': [[{'advances': 103, 'pid': 7, 'ec': 8}, {'advances': 104, 'pid': 7, 'ec': 8}, {'advances': 106, 'pid': 7, 'ec': 8}]]}),
        ('sort-stable', {'search_batches': [[{'advances': 110, 'pid': 4}, {'advances': 103, 'pid': 1}, {'advances': 103, 'pid': 2}, {'advances': 104, 'pid': 1}]]}),
        ('escape', {'parameters': {'escape_continue': True, 'shiny_threshold_seconds': 2.8}, 'shiny_batches': [{'is_shiny': False, 'interval_seconds': 1.2}, {'is_shiny': True, 'interval_seconds': 3.0}], 'reidentify_batches': [{'current_advances': 4}]}),
        ('escape-unknown', {'parameters': {'escape_continue': True}}),
        ('reverse', {'parameters': {'auto_reverse': True, 'shiny_threshold_seconds': 2.8}}),
        ('reverse-no-ocr', {'parameters': {'auto_reverse': True}}),
        ('reverse-no-service', {'parameters': {'auto_reverse': True}, 'no_reverse': True}),
        ('reverse-empty', {'parameters': {'auto_reverse': True}, 'reverse_batches': [[]]}),
        ('reverse-error', {'parameters': {'auto_reverse': True}, 'service_errors': {'reverse': {'message': '反查服务失败'}}}),
        ('record-error', {'parameters': {'auto_reverse': True}, 'service_errors': {'record': {'message': '样本保存失败'}}}),
        ('starter', {'parameters': {'starter_automation': True, 'fixed_delay': 30, 'target_species': 387}, 'search_batches': [[{'advances': 250}]]}),
        ('starter-missed', {'parameters': {'starter_automation': True, 'fixed_delay': 30, 'target_species': 387}, 'search_batches': [[{'advances': 250}]], 'service_errors': {'starter': {'type': 'StarterTargetMissed', 'message': '目标已过'}}}),
        ('starter-delay', {'parameters': {'starter_automation': True, 'fixed_delay': 78, 'target_species': 387}}),
        ('starter-filter', {'parameters': {'starter_automation': True, 'fixed_delay': 30, 'target_species': 390}, 'capture_batches': [{'npc': 1}], 'search_batches': [[{'advances': 201}, {'advances': 220}]]}),
        ('exit', {'scripts': {'exit': {'path': '中文 空格/过场.ecs', 'text': 'R 50\n'}}}),
        ('exit-reserve', {'scripts': {'exit': {'path': '中文 空格/过场.ecs', 'text': 'R 50\n'}}, 'parameters': {'reseeding_threshold': 100}, 'search_batches': [[{'advances': 1000}], default_rows], 'reidentify_batches': [{'use_hint': True}]}),
    ]:
        record('flow/' + name, fields_)
    for mode in [1, 2]:
        for body in [False, True]:
            for nature in ['固执', '不存在']:
                record(f'sync/{mode}/{body}/{nature}', {'parameters': {'sync_mode': mode, 'has_body_filters': body, 'sync_nature': nature},
                    'search_sync_batches': [[{'advances': 1000, 'pid': 1}], [{'advances': 900, 'pid': 2}]], 'reidentify_batches': [{'use_hint': True}]})
    for kind in ['normal', 'shiny', 'timeout']:
        for species in [492, 481, 387]:
            record(f'shiny/{kind}/{species}', {'parameters': {'shiny_threshold_seconds': 2.8, 'target_species': species},
                'shiny_batches': [{'is_shiny': kind == 'shiny', 'interval_seconds': None if kind == 'timeout' else 3.0 if kind == 'shiny' else 1.0}]})
    record('shiny/no-record', {'parameters': {'shiny_threshold_seconds': 2.8, 'record_shiny': False}, 'shiny_batches': [{'is_shiny': True, 'interval_seconds': 3.0}]})
    record('shiny/record-failed', {'parameters': {'shiny_threshold_seconds': 2.8}, 'shiny_batches': [{'is_shiny': True, 'interval_seconds': 3.0}], 'service_errors': {'script': {'at': 2, 'message': '录像错误'}}})
    for policy in ['next_round', 'recapture_seed']:
        record('recovery/' + policy, {'parameters': {'start': 'reidentify', 'reidentify_failure_policy': policy, 'reidentify_seed_max_attempts': 2},
            'reidentify_batches': [{'error': {'message': '校正失败'}}], 'capture_batches': [{'error': {'message': '补救失败'}}, {}]})
    for key in ['seed', 'advance', 'hit', 'escape', 'reverse']:
        record('missing/' + key, {'scripts': {key: None}, 'parameters': {'escape_continue': key == 'escape', 'shiny_threshold_seconds': 2.8, 'auto_reverse': key == 'reverse'},
            'search_batches': [[{'advances': 1000}]] if key == 'advance' else [default_rows]})
    for service in ['current', 'capture', 'reidentify', 'search', 'script', 'shiny', 'delay', 'sleep', 'stop_script']:
        record('error/' + service, {'parameters': {'start': 'reidentify' if service in ['current', 'reidentify'] else 'script', 'shiny_threshold_seconds': 2.8},
            'service_errors': {service: {'message': '模拟服务错误'}}, **({'stop_service': 'sleep'} if service == 'stop_script' else {})})
    for phase in [phase.value for phase in models.AutoRngPhase if phase not in [models.AutoRngPhase.IDLE, models.AutoRngPhase.FAILED]]:
        record('stop/phase-' + phase, {'stop_progress': {'phase': phase}})
    for service in ['capture', 'search', 'script', 'shiny', 'delay', 'sleep', 'reverse']:
        record('stop/service-' + service, {'stop_service': service, 'parameters': {'auto_reverse': True, 'shiny_threshold_seconds': 2.8}})
    record('stop/repeated', {'actions': [{'method': 'run', 'max_steps': 3}, {'method': 'stop'}, {'method': 'stop'}, {'method': 'run', 'max_steps': 2}]})
    record('stop/no-service', {'stop_service': 'sleep', 'no_stop': True})
    # The simple default route never visits these phases. Keep those original
    # phase-filter records and add actual reached-phase cancellation witnesses.
    for phase, inputs in [
        ('运行过帧脚本', {'search_batches': [[{'advances': 1000}]]}),
        ('校正位置', {'parameters': {'start': 'reidentify'}}),
        ('运行过场脚本', {'scripts': {'exit': {'path': '中文 空格/过场.ecs', 'text': 'R 50\n'}}}),
        ('最终校准', {'search_batches': [[{'advances': 100}]]}),
        ('动态调整闪帧', {'scripts': {'hit': {'path': '中文 空格/撞闪.ecs', 'text': '_闪帧=60\nB 30\n'}}, 'search_batches': [[{'advances': 166}]]}),
        ('运行逃跑脚本', {'parameters': {'escape_continue': True, 'shiny_threshold_seconds': 2.8}}),
        ('反查个体', {'parameters': {'auto_reverse': True}}),
    ]:
        record('stop/reached-' + phase, {**inputs, 'stop_progress': {'phase': phase}})
        assert cases[-1]['expected']['state']['_stop_requested'], 'Cancellation phase was not reached: ' + phase
    record('missing/hit-reached', {'scripts': {'hit': None}, 'search_batches': [[{'advances': 220}]]})
    record('missing/current-service', {'parameters': {'start': 'reidentify'}, 'no_current': True})
    record('missing/starter-service', {'parameters': {'starter_automation': True, 'fixed_delay': 30}, 'search_batches': [[{'advances': 250}]], 'no_starter': True})
    record('missing/exit-service', {'scripts': {'exit': {'path': '中文 空格/过场.ecs', 'text': 'R 50\n'}}, 'no_exit': True})
    # Parsed ECS parameters are Python integers before the ECS executor applies
    # its own INT32 rules. Their filtering arithmetic must not overflow int64.
    for flash in [2**31-1, 2**31, 2**63-1, 2**63, 10**30]:
        record('integer/positive-flash-' + str(flash), {
            'scripts': {'hit': {'path': '中文 空格/撞闪.ecs', 'text': f'_闪帧={flash}\nB 30\n'}},
            'search_batches': [[{'advances': 1000}]],
            'actions': [{'method': 'run', 'max_steps': 3}]})
    for flash in [2**63-1, 2**63, 10**30]:
        record('integer/timeline-flash-' + str(flash), {
            'scripts': {'hit': {'path': '中文 空格/撞闪.ecs', 'text': f'_闪帧={flash}\nB 30\n'}},
            'capture_batches': [{'advance_mode': 'timeline'}],
            'search_batches': [[{'advances': 1000}]],
            'actions': [{'method': 'run', 'max_steps': 3}]})
    for flash in [-2**63, -10**30]:
        record('integer/negative-flash-' + str(flash), {
            'scripts': {'hit': {'path': '中文 空格/撞闪.ecs', 'text': f'_闪帧={flash}\nB 30\n'}},
            'search_batches': [[{'advances': 1000}]],
            'actions': [{'method': 'run', 'max_steps': 5}]})
    rng = random.Random(731)
    for index in range(20):
        npc = rng.randrange(0, 4)
        record('random/' + str(index), {'now': rng.uniform(10, 100000), 'capture_batches': [{'npc': npc}],
            'search_batches': [[{'advances': 100 + rng.randrange(1, 50)*(npc+1), 'pid': i, 'ec': i%2} for i in range(6)]],
            'sleep_lag': rng.uniform(0, 3), 'parameters': {'shiny_threshold_seconds': 2.8, 'loop_mode': rng.choice(['single', 'count']), 'loop_count': 2}})

def wire(value):
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) > 2**53-1:
        return {'integer': str(value)}
    if isinstance(value, dict): return {key: wire(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)): return [wire(item) for item in value]
    return value

document = wire({'reference_revision': REVISION, 'random_seed': 731, 'cases': cases})
cases = document['cases']
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} complete static runner workflows; {DESTINATION.stat().st_size} bytes')
