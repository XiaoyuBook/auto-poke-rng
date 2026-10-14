"""Whole old Session/Runner/capture/keyword/reverse replay, with external services.

Only camera data, clocks, UUIDs, the thread scheduler and JSONL service replies
are controlled. Every production workflow method executes the frozen source.
"""
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch
import zipfile
import cv2
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-static-host-reference.zip'
with zipfile.ZipFile(ROOT / 'tests/fixtures/bdsp-capture-reference.zip') as archive:
    capture = next(row for row in json.loads(archive.read('reference.json'))['cases'] if row['id'] == 'player/normal')
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-static-host-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients', 'third_party/Project_Xs'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source: source.extractall(temporary)
    sys.path[:0] = [str(Path(temporary) / 'runtime/python'), str(Path(temporary) / 'runtime/clients')]
    import automation_host as host
    import frames
    from auto_bdsp_rng.automation.auto_rng import dialog_timing
    images = {name: cv2.imdecode(np.frombuffer((ROOT / 'tests/fixtures/blink' / (name+'.png')).read_bytes(), np.uint8), cv2.IMREAD_COLOR)
              for name in ['open-frame', 'closed-frame', 'screen']}
    images['service'] = np.full((16, 20, 3), 173, np.uint8)
    original_services, original_measure = host.AutoRngServices, dialog_timing.measure_keyword_interval
    scripts = {key: {'path': '中文 空格/'+name+'.ecs', 'text': text} for key, name, text in [
        ('seed', '测种', 'A 10\n'), ('advance', '过帧', '_目标帧数=100\n$地下过帧=-１２\n$精灵切换开关=０\nA 20\n'),
        ('hit', '撞闪', 'B 30\n'), ('escape', '逃跑', 'Y 40\n'), ('reverse', '反查', 'X 50\n')]}
    stats = {'HP': 150, '攻击': 100, '防御': 90, '特攻': 110, '特防': 80, '速度': 120}
    row = {'advances': 103, 'pid': 'F1234567', 'ec': '00000000', 'ivs': [31]*6, 'stats': list(stats.values()), 'nature': 3}

    def record(identifier, parameters=None, options=None, script_overrides=None, species=492):
        options = options or {}
        config = {**capture['input']['config'], 'kind': 'static', 'species': species, 'scriptRoot': '.',
                  'parameters': {'start': 'script', 'filters': [], 'fixed_delay': 100, 'record_shiny': False, **(parameters or {})},
                  'scripts': {**scripts, **(script_overrides or {})}}
        clock, events, sleeps, counts = [100.0, 0.0], [], [], {}
        state = {'reads': 0, 'service_reads': 0, 'opens': 0, 'closes': 0}
        def emit(**value):
            event = host.serialize(value); events.append(event)
            if event.get('event') != 'request': return
            method, params = event['method'], event['params']; counts[method] = counts.get(method, 0)+1
            if sum(counts.values()) > 1000: raise AssertionError('Service replay exhausted')
            if options.get('error_method') == method and counts[method] == options.get('at', 1):
                session.receive({'id': event['id'], 'error': '模拟控制器断开'}); return
            if options.get('cancel_method') == method and counts[method] == options.get('at', 1): session.receive({'command': 'stop'})
            result = None
            if method == 'delay_profile': result = {'config': {'strategy': 'fixed', 'baseline_delay': options.get('delay', 100)}, 'samples': []}
            elif method == 'search': result = [] if options.get('empty_search') else [{**row, 'advances': 105 if params.get('reverse') else 103}]
            elif method == 'ocr':
                operation = params['operation']
                if operation == 'notes': result = {'nature': '固执', 'characteristic': '经常睡午觉', 'characteristic_match_failed': False}
                elif operation == 'stats': result = {'stats': stats if params['expansion'] >= options.get('expansion', 0) else {}}
                elif params.get('field') == 'shiny_dialog': result = {'text': '' if options.get('unknown') else '出现了！' if counts['ocr'] == 1 else '去吧'}
                else: result = {'text': ''}
            session.receive({'id': event['id'], 'result': result})
        session = host.Session(config, emit)
        def sleep(seconds):
            sleeps.append(seconds); clock[0] += max(0, seconds); clock[1] += max(0, seconds); session.check()
        session.sleep = sleep
        class Frames:
            def __init__(self, _descriptor):
                state['opens'] += 1; self.index = 0; self.offset = clock[0]-100
            def __enter__(self): return self
            def __exit__(self, *_args): state['closes'] += 1
            def read(self, **kwargs):
                if kwargs == {'max_age_ms': 500}:
                    state['service_reads'] += 1; pixels = images['service']
                    return frames.Frame(state['service_reads'], int(clock[1]*1e9), pixels.shape[1], pixels.shape[0], pixels.shape[1]*3, 0, pixels.tobytes())
                assert kwargs == {'next_frame': True, 'max_age_ms': 250}
                index = self.index; self.index += 1; state['reads'] += 1
                if index >= len(capture['input']['frames']): raise AssertionError('Capture replay exhausted')
                sample = capture['input']['frames'][index]; clock[:] = [sample['now']+self.offset, sample['timestamp_ns']/1e9+self.offset]
                pixels = images[sample['image']]
                return frames.Frame(index+1, sample['timestamp_ns']+int(self.offset*1e9), pixels.shape[1], pixels.shape[0], pixels.shape[1]*3, 0, pixels.tobytes())
        class InlineThread:
            def __init__(self, target, **_kwargs): self.target = target
            def start(self): self.target()
            def join(self, **_kwargs): pass
            def is_alive(self): return False
        def services(**kwargs): return original_services(**kwargs, monotonic=lambda: clock[0])
        with patch.object(frames, 'Frames', Frames), patch.object(host, 'AutoRngServices', services), \
             patch.object(host, 'uuid4', lambda: SimpleNamespace(hex='fixed-id')), \
             patch.object(host, 'threading', SimpleNamespace(Thread=InlineThread, Event=__import__('threading').Event, Lock=__import__('threading').Lock)), \
             patch.object(host.time, 'monotonic', lambda: clock[0]), patch.object(host.time, 'perf_counter', lambda: clock[1]), \
             patch.object(host.time, 'time', lambda: 10000.0+clock[0]), \
             patch.object(dialog_timing, 'measure_keyword_interval', lambda *args, **kwargs: original_measure(*args, **kwargs, monotonic=lambda: clock[0])), \
             contextlib.redirect_stderr(io.StringIO()):
            try: session.run()
            except Exception as error: emit(event='done', status='stopped' if session.cancel.is_set() else 'failed', message=str(error))
        expected = {'events': events, 'state': state, 'clock': clock, 'sleeps': sleeps}
        expected_status = options.get('expected_status', 'failed' if options.get('error_method') else 'stopped' if options.get('cancel_method') else 'completed')
        assert events[-1]['status'] == expected_status, (identifier, events[-1])
        cases.append({'id': identifier, 'config': config, 'options': options, 'expected': expected})
        print(identifier, state, len(events), events[-1]['status'], flush=True)
    record('script-capture-hit')
    record('capture-hit', {'start': 'capture'})
    record('known-miss', {'shiny_threshold_seconds': .2})
    record('shiny-record', {'shiny_threshold_seconds': .05, 'record_shiny': True})
    record('unknown-normal', {'shiny_threshold_seconds': .2}, {'unknown': True})
    record('reverse-no-shiny', {'auto_reverse': True})
    record('reverse-after-miss', {'auto_reverse': True, 'shiny_threshold_seconds': .2}, {'expansion': 2})
    record('two-rounds', {'loop_mode': 'count', 'loop_count': 2})
    record('empty-search', options={'empty_search': True})
    for method, at in [('script', 1), ('script', 2), ('search', 1), ('delay_profile', 1), ('ocr', 1), ('delay_record', 1)]:
        # The old reverse handler deliberately logs these failures and completes.
        record(f'error-{method}-{at}', {'auto_reverse': True}, {'error_method': method, 'at': at, 'expected_status': 'completed' if method in ('ocr', 'delay_record') else 'failed'})
    record('cancel-seed-script', options={'cancel_method': 'script'})
    record('invalid-hit', options={'expected_status': 'failed'}, script_overrides={'hit': None})
    record('invalid-starter', {'starter_automation': True}, {'expected_status': 'failed'})

document = {'reference_revision': REVISION, 'capture_source': 'player/normal', 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']: assert by_id[row['id']] == row, 'Frozen expectation changed: '+row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} whole static hosts; {DESTINATION.stat().st_size} bytes')
