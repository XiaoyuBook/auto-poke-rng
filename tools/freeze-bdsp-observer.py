"""Freeze the old DialogObserver loop with deterministic read/wait boundaries."""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-observer-reference.zip'
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-observer-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    from auto_bdsp_rng.automation.auto_rng import starter_flow as original

    def record(identifier, inputs):
        clock, count, waits = [100.0], [0], [0]
        events, cancelled = [], [False]
        def state():
            return {'text': observer.text, 'observed_at': observer.observed_at, 'error': None if observer.error is None else str(observer.error),
                'enabled': observer.enabled, 'generation': observer.generation, 'stopped': observer.stopped.is_set()}
        def latest():
            try:
                return {'result': observer.latest()}
            except Exception as error:
                return {'error': {'type': type(error).__name__, 'message': str(error)}}
        def actions(values):
            for value in values:
                if isinstance(value, bool):
                    observer.set_enabled(value)
                elif value == 'close':
                    observer.close()
                elif value == 'cancel':
                    cancelled[0] = True
                else:
                    clock[0] += value
        class Event:
            value = False
            def is_set(self):
                return self.value
            def set(self):
                self.value = True
            def wait(self, seconds):
                waits[0] += 1
                events.append({'event': 'wait', 'seconds': seconds, 'clock': clock[0], 'state': state(), 'latest': latest()})
                clock[0] += seconds
                actions(inputs.get('wait_actions', {}).get(str(waits[0]), []))
                if waits[0] >= inputs.get('max_waits', len(inputs['reads'])+1):
                    self.set()
                return self.value
        def read():
            index = count[0]; count[0] += 1
            values = inputs['reads']; entry = values[min(index, len(values)-1)]
            events.append({'event': 'read', 'index': index, 'clock': clock[0]})
            actions(entry.get('actions', []))
            if 'error' in entry:
                raise ValueError(entry['error'])
            return entry.get('text', '')
        observer = original.DialogObserver(read, lambda: cancelled[0])
        observer.stopped = Event()
        previous = original.time.monotonic
        original.time.monotonic = lambda: clock[0]
        try:
            actions(inputs.get('before', []))
            observer._run()
            snapshots = []
            for seconds in inputs.get('after', [0, 2, .000001]):
                clock[0] += seconds
                snapshots.append({'clock': clock[0], 'latest': latest(), 'state': state()})
            cases.append({'id': identifier, 'input': inputs, 'expected': {'events': events, 'snapshots': snapshots, 'reads': count[0], 'waits': waits[0], 'cancelled': cancelled[0]}})
        finally:
            original.time.monotonic = previous

    for name, inputs in [
        ('repeated', {'reads': [{'text': '搞什么啊'}, {'text': '搞什么啊'}, {'text': '要选哪'}, {'text': '要选哪'}]}),
        ('normalized', {'reads': [{'text': '搞什么啊！'}, {'text': '搞什么啊？'}, {'text': ''}, {'text': ''}]}),
        ('initially-paused', {'reads': [{'text': '搞什么啊'}], 'before': [False], 'wait_actions': {'2': [True]}, 'max_waits': 5}),
        ('inflight-resumed', {'reads': [{'text': '搞什么啊', 'actions': [False, True]}, {'text': '搞什么啊'}, {'text': '搞什么啊'}]}),
        ('inflight-disabled', {'reads': [{'text': '搞什么啊', 'actions': [False]}, {'text': '要选哪'}, {'text': '要选哪'}], 'wait_actions': {'1': [True]}}),
        ('closed', {'reads': [{'text': '旧答案', 'actions': ['close']}]}),
        ('cancelled', {'reads': [{'text': '旧答案', 'actions': ['cancel']}]}),
        ('error', {'reads': [{'error': '模拟OCR断开'}]}),
        ('stale-error', {'reads': [{'error': '旧OCR断开', 'actions': [False, True]}, {'text': '新答案'}, {'text': '新答案'}]}),
        ('closed-error', {'reads': [{'error': '旧OCR断开', 'actions': ['close']}]}),
        ('cancelled-error', {'reads': [{'error': '旧OCR断开', 'actions': ['cancel']}]}),
        ('slow-read', {'reads': [{'text': '……', 'actions': [1.5]}, {'text': '……', 'actions': [3.0]}]}),
        ('generation-reset', {'reads': [{'text': '相同'}, {'text': '相同'}, {'text': '相同'}, {'text': '相同'}], 'wait_actions': {'2': [False, True]}}),
    ]:
        record(name, inputs)

document = {'reference_revision': REVISION, 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} observer loops; {DESTINATION.stat().st_size} bytes')
