"""Freeze the unmodified old TID runner with deterministic device/clock services.

Default searches and row timings use the actual frozen ID generator. Synthetic
search rows are explicit test inputs for tie, empty and reverse-phase contracts.
"""
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import zipfile
from dataclasses import replace

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-tid-reference.zip'
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-tid-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host
    from auto_bdsp_rng.automation import auto_tid_rng as tid
    from auto_bdsp_rng.gen8_id import IDState8

    words = ['12345678', '87654321', '87654321', '12345678']
    seed = host.SeedState32.from_hex_words(words)
    ids = tid._default_search_id_states(tid.AutoTidSeedResult(seed), 1100, ())
    scripts = {name: {'path': '中文 空格/' + label + '.ecs', 'text': text} for name, label, text in [
        ('seed', '测种', 'A 100\n'), ('name', '取名', 'B 50\n'), ('reverse_id', '反查ID', 'X 10\n')]}

    def record(identifier, inputs=None):
        inputs = inputs or {}
        config = {'parameters': {'start': 'script', 'frame_threshold': 8, 'target_display_tids': [ids[3].display_tid], **inputs.get('parameters', {})},
                  'scripts': {**scripts, **inputs.get('scripts', {})}}
        data = {**inputs, 'config': config}
        parameters = {key: value for key, value in config['parameters'].items() if key != 'start'}
        parameters['start_phase'] = tid.AutoTidRngPhase.CAPTURE_TIDSID if config['parameters']['start'] == 'capture' else tid.AutoTidRngPhase.RUN_SEED_SCRIPT
        for key in ['seed', 'name', 'reverse_id']:
            item = config['scripts'].get(key)
            parameters[key + '_script_path'] = host.ScriptSnapshot(item['path'], item['text']) if item else None
        clock = [inputs.get('now', 100.0)]
        events, calls, returns = [], [], []
        indices = {'capture': 0, 'search': 0, 'sleep': 0, 'script': 0, 'progress': 0}
        stop_used = False
        def stop_once():
            nonlocal stop_used
            if not stop_used:
                stop_used = True
                for reason in inputs.get('stop_reasons', ['用户\u3000停止； 测试']):
                    runner.stop(reason)
        def raise_error(spec):
            error_type = {'RuntimeError': RuntimeError, 'ValueError': ValueError, 'TypeError': TypeError}[spec.get('type', 'RuntimeError')]
            if 'cause' in spec:
                try:
                    raise_error(spec['cause'])
                except Exception as cause:
                    raise error_type(spec['message']) from cause
            raise error_type(spec['message'])
        def capture():
            index = indices['capture']; indices['capture'] += 1
            calls.append({'method': 'capture', 'clock': clock[0]})
            items = inputs.get('captures', [{}]); item = items[min(index, len(items)-1)]
            clock[0] += item.get('seconds', 0)
            if item.get('stop'):
                stop_once()
            if 'error' in item:
                raise_error(item['error'])
            return tid.AutoTidSeedResult(host.SeedState32.from_hex_words(item.get('words', words)),
                current_advances=item.get('current_advances', 0), npc=item.get('npc', 0), seed_text=item.get('seed_text', ''),
                measured_at=item.get('measured_at'), measured_wall_time=item.get('measured_wall_time'))
        def search(captured, threshold, targets):
            index = indices['search']; indices['search'] += 1
            calls.append({'method': 'search', 'seed': host.serialize(captured), 'threshold': threshold, 'targets': list(targets), 'clock': clock[0]})
            clock[0] += inputs.get('search_seconds', 0)
            if 'search_error' in inputs:
                raise_error(inputs['search_error'])
            if inputs.get('stop_search'):
                stop_once()
            if 'search_batches' in inputs:
                items = inputs['search_batches']; return [IDState8(**row) for row in items[min(index, len(items)-1)]]
            return tid._default_search_id_states(captured, threshold, targets)
        def script(text, name):
            indices['script'] += 1
            calls.append({'method': 'script', 'text': text, 'name': name, 'clock': clock[0]})
            clock[0] += inputs.get('script_seconds', 0)
            if inputs.get('stop_script') == indices['script']:
                stop_once()
            if inputs.get('script_error_at') == indices['script']:
                raise_error(inputs.get('script_error', {'message': '模拟控制器断开'}))
        def sleep(seconds):
            indices['sleep'] += 1
            calls.append({'method': 'sleep', 'seconds': seconds, 'clock': clock[0]})
            clock[0] += seconds + inputs.get('sleep_lag', 0)
            if inputs.get('stop_sleep') == indices['sleep']:
                stop_once()
            if inputs.get('sleep_error_at') == indices['sleep']:
                raise_error({'message': '模拟时钟服务失败'})
        def zoom():
            calls.append({'method': 'zoom', 'clock': clock[0]})
            if inputs.get('stop_zoom'):
                stop_once()
            if 'zoom_error' in inputs:
                raise_error(inputs['zoom_error'])
            return inputs.get('zoom', False)
        def stop_script():
            calls.append({'method': 'stop_script', 'clock': clock[0]})
            if 'stop_error' in inputs:
                raise_error(inputs['stop_error'])
        def recognize():
            calls.append({'method': 'recognize', 'clock': clock[0]})
            if 'ocr_error' in inputs:
                raise_error(inputs['ocr_error'])
            return inputs.get('ocr', str(ids[3].tid))
        def lookup(captured, value, center, window):
            calls.append({'method': 'lookup', 'seed': host.serialize(captured), 'tid': value, 'center': center, 'window': window, 'clock': clock[0]})
            return tid._default_lookup_tid_state(captured, value, center, window)
        def progress(value):
            indices['progress'] += 1
            events.append({'event': 'progress', 'progress': host.serialize(value), 'clock': clock[0], 'wall': 10000.0+clock[0]})
            condition = inputs.get('stop_progress', {})
            if condition and (not condition.get('phase') or value.phase.value == condition['phase']) \
                    and value.loop_index >= condition.get('loop', 0) and indices['progress'] >= condition.get('index', 0) \
                    and (condition.get('current') is None or value.current_advances is not None and value.current_advances >= condition['current']):
                stop_once()
        services = tid.AutoTidRngServices(capture_seed=capture, search_id_states=search, lookup_tid_state=lookup,
            run_script_text=script, recognize_tid=recognize, recover_zoom_mode=None if inputs.get('no_zoom_service') else zoom,
            stop_current_script=None if inputs.get('no_stop_service') else stop_script,
            monotonic=lambda: clock[0], sleep=sleep, wall_time=lambda: 10000.0+clock[0])
        runner = tid.AutoTidRngRunner(tid.AutoTidRngConfig(script_dir=Path('.'), **parameters), services=services,
            progress_callback=progress, log_callback=lambda message: events.append({'event': 'log', 'message': message}))
        for action in inputs.get('actions', [{'method': 'run', 'max_steps': 30}]):
            try:
                if action['method'] == 'run':
                    result = host.serialize(runner.run(max_steps=action.get('max_steps', 10000)))
                elif action['method'] == 'stop':
                    runner.stop(action.get('reason')); result = None
                elif action['method'] == 'advance_clock':
                    clock[0] += action['seconds']; result = None
                elif action['method'] == 'set_phase':
                    runner.progress = replace(runner.progress, phase=tid.AutoTidRngPhase(action['phase']), **action.get('updates', {})); result = None
                else:
                    raise AssertionError(action)
                returns.append({'result': result})
            except Exception as error:
                returns.append({'error': {'type': type(error).__name__, 'message': str(error)}})
        counter = runner._advance_counter
        counter_state = {key: value for key, value in vars(counter).items() if key != '_rng'}
        counter_state['words'] = list(counter._rng.words) if counter._rng else None
        expected = {'events': events, 'calls': calls, 'returns': returns, 'clock': clock[0], 'progress': host.serialize(runner.progress),
            'seed': host.serialize(runner._seed_result), 'target': host.serialize(runner._target), 'stopped': runner.should_stop(),
            'completed_loops': runner._completed_loops, 'counter': counter_state,
            'wait': [runner._wait_phase.value if runner._wait_phase else None, runner._wait_started_at, runner._wait_target_at,
                     runner._wait_target_advances, runner._wait_theoretical_seconds, runner._wait_last_logged_advances]}
        cases.append({'id': identifier, 'input': data, 'expected': expected})
        print(identifier, runner.progress.phase.value, len(events), flush=True)

    record('normal/script')
    record('normal/capture', {'parameters': {'start': 'capture'}})
    record('normal/delay', {'parameters': {'delay': 2}})
    record('normal/negative-delay', {'parameters': {'delay': -2}})
    record('normal/threshold-zero', {'parameters': {'frame_threshold': 0, 'target_display_tids': [ids[0].display_tid]}})
    record('normal/threshold-negative', {'parameters': {'frame_threshold': -1}, 'actions': [{'method': 'run', 'max_steps': 7}]})
    record('normal/current-two', {'captures': [{'current_advances': 2, 'measured_at': 98.0}], 'search_seconds': 2.5})
    record('normal/wall-origin', {'captures': [{'seed_text': '固定 seed 🐱', 'measured_at': 98.0, 'measured_wall_time': 22222.5}]})
    record('normal/legacy-target', {'parameters': {'target_display_tids': [], 'target_tids': [ids[3].display_tid]}})
    record('normal/target-order', {'parameters': {'target_display_tids': [ids[7].display_tid, ids[2].display_tid, ids[2].display_tid]}})
    record('timing/search-cost', {'search_seconds': 18.25})
    record('timing/script-cost', {'script_seconds': .1235})
    record('timing/late-sleep', {'sleep_lag': 22.0})
    record('timing/long-wait', {'parameters': {'frame_threshold': 1002, 'target_display_tids': [ids[1001].display_tid]}, 'sleep_lag': 700})
    for target in [0, 1, 5, 8, 17, 41]:
        record('range/' + str(target), {'parameters': {'frame_threshold': max(8, target), 'target_display_tids': [ids[target].display_tid]}})
    for name, fields in [('empty-targets', {'parameters': {'target_display_tids': []}}),
                         ('empty-search', {'search_batches': [[]]}),
                         ('negative-trigger', {'parameters': {'delay': 10}}),
                         ('past-trigger', {'captures': [{'current_advances': 5}]}),
                         ('recovery', {'zoom': True, 'search_batches': [[], [host.serialize(ids[3])]]}),
                         ('capture-start', {'parameters': {'start': 'capture'}, 'search_batches': [[], [host.serialize(ids[3])]]}),
                         ('loop-count-ignored', {'parameters': {'loop_mode': 'count', 'loop_count': 1}, 'search_batches': [[]]}),
                         ('capture-error', {'captures': [{'error': {'type': 'RuntimeError', 'message': '捕获异常', 'cause': {'type': 'ValueError', 'message': '原始眼睛错误'}}}, {}]})]:
        record('retry/' + name, {**fields, 'actions': [{'method': 'run', 'max_steps': 10}]})
    for name in ['seed', 'name']:
        record('error/missing-' + name, {'scripts': {name: None}})
    for index in [1, 2]:
        record('error/script-' + str(index), {'script_error_at': index})
    record('error/search', {'search_error': {'type': 'ValueError', 'message': '模拟范围错误'}})
    record('error/sleep', {'sleep_error_at': 1})
    record('error/zoom', {'search_batches': [[]], 'zoom_error': {'message': '缩放恢复失败'}})
    for phase in ['运行测种脚本', 'TID/SID测种', '搜索目标Display TID', '等待取名帧', '运行取名脚本', '已完成']:
        record('stop/phase-' + phase, {'stop_progress': {'phase': phase}, 'stop_reasons': ['控制器\n 断开；测试', '重复停止']})
    record('stop/wait-callback', {'stop_progress': {'phase': '等待取名帧', 'current': 1}})
    record('stop/reseed', {'search_batches': [[]], 'stop_progress': {'loop': 2}})
    record('stop/zoom', {'search_batches': [[]], 'stop_zoom': True})
    record('stop/search', {'stop_search': True})
    record('stop/capture', {'captures': [{'stop': True}]})
    record('stop/sleep', {'stop_sleep': 1})
    record('stop/script', {'stop_script': 1})
    record('stop/script-failure', {'stop_sleep': 1, 'stop_error': {'message': '停止脚本失败'}})
    record('stop/no-reason', {'stop_sleep': 1, 'stop_reasons': [None]})
    record('stop/whitespace', {'stop_sleep': 1, 'stop_reasons': [' \t\u3000'], 'no_stop_service': True})
    record('stop/after-run', {'actions': [{'method': 'run'}, {'method': 'stop', 'reason': '完成后停止'}, {'method': 'stop', 'reason': '重复'}]})
    reverse_actions = [{'method': 'run', 'max_steps': 3}, {'method': 'set_phase', 'phase': '等待反查帧'}, {'method': 'run', 'max_steps': 8}]
    for name, fields in [('normal', {}), ('unicode', {'ocr': '无效９９９９９９；编号：１２３'}), ('no-digits', {'ocr': '无有效编号'}),
                         ('ocr-error', {'ocr_error': {'message': 'OCR服务失败'}}), ('no-match', {'ocr': '65535', 'parameters': {'reverse_lookup_window': 0}}),
                         ('negative-window', {'parameters': {'reverse_lookup_window': -10}}), ('missing-script', {'scripts': {'reverse_id': None}}),
                         ('stop', {'stop_sleep': 1}), ('late', {'sleep_lag': 12.0})]:
        record('reverse/' + name, {**fields, 'actions': reverse_actions})
    randomizer = random.Random(731)
    for index in range(12):
        target = randomizer.randrange(1, 80)
        record('random/' + str(index), {'parameters': {'frame_threshold': target+2, 'target_display_tids': [ids[target].display_tid], 'delay': randomizer.randrange(-5, min(target+1, 8))},
            'now': randomizer.uniform(10, 100000), 'search_seconds': randomizer.uniform(0, 8), 'sleep_lag': randomizer.uniform(0, 3)})

document = {'reference_revision': REVISION, 'random_seed': 731, 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} TID workflows; {DESTINATION.stat().st_size} bytes')
