"""Run the frozen whole Session with image playback and a virtual clock.

Only Frames, clocks and external script/OCR replies are injected. Session.run,
Session.capture, the detector, solver, real ID generator and runner stay intact.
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
DESTINATION = ROOT / 'tests/fixtures/bdsp-tid-host-reference.zip'
with zipfile.ZipFile(ROOT / 'tests/fixtures/bdsp-capture-reference.zip') as archive:
    source = json.loads(archive.read('reference.json'))
capture = next(row for row in source['cases'] if row['id'] == 'tid/normal')
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-tid-host-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients', 'third_party/Project_Xs'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path[:0] = [str(Path(temporary) / 'runtime/python'), str(Path(temporary) / 'runtime/clients')]
    import automation_host as host
    import frames
    images = {name: cv2.imdecode(np.frombuffer((ROOT / 'tests/fixtures/blink' / (name+'.png')).read_bytes(), np.uint8), cv2.IMREAD_COLOR)
              for name in ['open-frame', 'closed-frame', 'screen']}
    captured_seed = host.SeedState32.from_hex_words(capture['expected']['result']['seed']['words'])
    ids = host.generate_ids(captured_seed.to_seed_pair64(), max_advances=20)

    def record(identifier, start='script', target=3, delay=0, script_error_at=None):
        config = {**capture['input']['config'], 'kind': 'tid', 'scriptRoot': '.',
            'parameters': {'start': start, 'frame_threshold': 8, 'target_display_tids': [ids[target].display_tid], 'delay': delay, 'loop_mode': 'single', 'loop_count': 1},
            'scripts': {'seed': {'path': '中文 空格/测种.ecs', 'text': 'A 10\n'}, 'name': {'path': '中文 空格/取名.ecs', 'text': 'B 10\n'}}}
        options = {'capture_source': 'tid/normal', 'script_error_at': script_error_at}
        sequence = capture['input']['frames']; state = {'reads': 0, 'opens': 0, 'closes': 0}; clock = [100.0, 0.0]
        events, sleeps = [], []
        requests = 0
        def emit(**value):
            nonlocal requests
            event = host.serialize(value); events.append(event)
            if event.get('event') == 'request':
                requests += 1
                assert event['method'] == 'script', event
                session.receive({'id': event['id'], **({'error': '模拟控制器断开'} if requests == script_error_at else {'result': None})})
        session = host.Session(config, emit)
        def sleep(seconds):
            sleeps.append(seconds); clock[0] += max(0, seconds); clock[1] += max(0, seconds); session.check()
        session.sleep = sleep
        class Frames:
            def __init__(self, _descriptor): state['opens'] += 1
            def __enter__(self): return self
            def __exit__(self, *_args): state['closes'] += 1
            def read(self, **kwargs):
                assert kwargs == {'next_frame': True, 'max_age_ms': 250}
                index = state['reads']; state['reads'] += 1
                if index >= len(sequence):
                    if index > len(sequence)+1100: raise AssertionError('Replay exhausted')
                    return None
                row = sequence[index]; clock[:] = [row['now'], row['timestamp_ns']/1e9]
                pixels = images[row['image']]
                return frames.Frame(index+1, row['timestamp_ns'], pixels.shape[1], pixels.shape[0], pixels.shape[1]*3, 0, pixels.tobytes())
        original = host.AutoTidRngServices
        def services(**kwargs):
            return original(**kwargs, monotonic=lambda: clock[0], wall_time=lambda: 10000.0+clock[0])
        with patch.object(frames, 'Frames', Frames), patch.object(host, 'AutoTidRngServices', services), \
            patch.object(host, 'uuid4', lambda: SimpleNamespace(hex='fixed-capture-id')), \
            patch.object(host.time, 'monotonic', lambda: clock[0]), patch.object(host.time, 'perf_counter', lambda: clock[1]), \
            patch.object(host.time, 'time', lambda: 10000.0+clock[0]), contextlib.redirect_stderr(io.StringIO()):
            try: session.run()
            except Exception as error: emit(event='done', status='stopped' if session.cancel.is_set() else 'failed', message=str(error))
        expected = {'events': events, 'state': state, 'clock': clock, 'sleeps': sleeps}
        assert events[-1]['status'] == ('failed' if script_error_at else 'completed'), events[-1]
        cases.append({'id': identifier, 'config': config, 'options': options, 'expected': expected})
        print(identifier, state, len(events), flush=True)
    record('script-to-name')
    record('capture-to-name', start='capture')
    record('zero-wait', target=0)
    record('delay', delay=2)
    record('seed-script-error', script_error_at=1)
    record('name-script-error', script_error_at=2)

document = {'reference_revision': REVISION, 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    assert old == document, 'Frozen host expectations changed'
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} complete hosts; {DESTINATION.stat().st_size} bytes')
