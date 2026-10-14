"""Freeze workflow service traces from Git, with virtual time and I/O only.

No native implementation contributes expected values. Existing rows are immutable.
"""
from dataclasses import asdict
import ctypes
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import zipfile
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-services-reference.zip'
cases = []
seconds_double = ctypes.pythonapi._PyTime_AsSecondsDouble
seconds_double.argtypes = [ctypes.c_int64]
seconds_double.restype = ctypes.c_double


class Replay:
    def __init__(self, data):
        self.data, self.trace = data, []
        self.now, self.index, self.checks = data.get('start', 100.0), 0, 0
        self.stopped, self.done = False, False

    def step(self, index):
        steps = self.data.get('steps', [{}])
        return steps[min(index, len(steps) - 1)]

    def time(self):
        return self.now

    def stop(self):
        self.checks += 1
        value = self.stopped or self.now >= self.data.get('stop_at', float('inf')) or self.checks == self.data.get('stop_check')
        self.trace.append(['check', value])
        return value

    def is_set(self):
        return self.done or self.now >= self.data.get('done_at', float('inf'))

    def sleep(self, duration):
        self.trace.append(['sleep', duration])
        self.now += duration
        if self.data.get('stop_on_sleep'):
            self.stopped = True

    def capture(self, label):
        index = self.index
        self.index += 1
        assert self.index < 10000, 'Replay must terminate'
        self.trace.append(['capture', label, index])
        step = self.step(index)
        self.now += step.get('capture_seconds', 0.0)
        if step.get('stop_after') == 'capture':
            self.stopped = True
        if step.get('capture_error'):
            raise RuntimeError(step['capture_error'])
        return index

    def read(self, frame, label):
        self.trace.append(['read', label, frame])
        step = self.step(frame)
        self.now += step.get('ocr_seconds', 0.0)
        if step.get('stop_after') == 'ocr':
            self.stopped = True
        if step.get('done_after'):
            self.done = True
        if step.get('ocr_error'):
            raise RuntimeError(step['ocr_error'])
        return step.get('text', '')

    def script(self, text, name):
        self.trace.append(['script', text, name])
        if self.data.get('stop_on_script'):
            self.stopped = True
        if self.data.get('script_error'):
            raise RuntimeError(self.data['script_error'])


def error_json(error):
    result = {'type': type(error).__name__, 'message': str(error)}
    if error.__cause__:
        result['cause'] = error_json(error.__cause__)
    for key in ('stage', 'elapsed_seconds', 'interval_seconds'):
        if hasattr(error, key):
            result[key] = getattr(error, key)
    if hasattr(error, 'events'):
        result['events'] = [asdict(item) for item in error.events]
        result['event'] = asdict(error.event)
    return result


with tempfile.TemporaryDirectory(prefix='bdsp-services-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path[:0] = [str(Path(temporary) / 'runtime/python'), str(Path(temporary) / 'runtime/clients')]
    from auto_bdsp_rng.automation.auto_rng import dialog_timing as dialog
    from auto_bdsp_rng.automation.auto_rng import zoom_recovery as zoom
    import automation_host as host

    def record(identifier, operation, data):
        replay = Replay(data)
        try:
            if operation == 'clock':
                # Call the installed, version-locked oracle's exported function;
                # do not recreate its expected rounding using native output.
                assert sys.version_info[:3] == (3, 12, 10)
                result = seconds_double(data['ticks'] * 1_000_000)
            elif operation == 'normalize':
                result = {'dialog': dialog.normalize_ocr_text(data['text']), 'zoom': zoom.contains_zoom_overlay_text(data['text'])}
            elif operation == 'threshold':
                result = dialog.suggested_shiny_threshold(data['interval'], multiplier=data.get('multiplier', 1.2))
            elif operation == 'keyword':
                options = dict(data.get('options', {}))
                if data.get('second_capture'):
                    options['second_capture_frame'] = lambda: replay.capture('second')
                if data.get('second_read'):
                    options['second_read_text'] = lambda frame: replay.read(frame, 'second')
                if data.get('script'):
                    options['script_done'] = replay
                result = asdict(dialog.measure_keyword_interval(lambda: replay.capture('first'), lambda frame: replay.read(frame, 'first'),
                    monotonic=replay.time, sleep=replay.sleep, should_stop=replay.stop,
                    event_callback=lambda event: replay.trace.append(['event', asdict(event)]),
                    debug_callback=lambda *values: replay.trace.append(['debug', *values]), **options))
            elif operation == 'zoom':
                result = zoom.recover_zoom_overlay(lambda: replay.capture('frame'), replay.script,
                    detect_overlay=lambda frame: zoom.contains_zoom_overlay_text(replay.read(frame, 'zoom')),
                    sleep=replay.sleep, should_stop=replay.stop)
            elif operation == 'calibrate':
                events = []
                session = host.Session({'command': 'calibrate', 'species': data['species']}, lambda **event: events.append(event))
                session.frame = lambda: replay.capture('frame')
                session.ocr = lambda frame, operation='text', **options: {'text': replay.read(frame, options['field'])}
                session.sleep = replay.sleep
                session.cancel = type('Cancellation', (), {'is_set': lambda _: replay.stop()})()
                original = dialog.measure_keyword_interval
                with patch.object(dialog, 'measure_keyword_interval', lambda *args, **kwargs: original(*args, monotonic=replay.time, **kwargs)):
                    session.run()
                result = events
            else:
                raise AssertionError(operation)
            expected = {'result': result}
        except Exception as error:
            expected = {'error': error_json(error)}
        expected.update(trace=replay.trace, time=replay.now)
        # JSON converts tuple event histories to arrays.
        cases.append(json.loads(json.dumps({'id': identifier, 'operation': operation, 'input': data, 'expected': expected}, ensure_ascii=False)))

    for index, text in enumerate(['出现了!', '出 現 了！', '出现了', '去吧！上吧', '戰 鬥\n战斗', '缩\u3000放', '重新\u2009調整',
            '鎖定', '锁定', '背包をとじます', 'e\u0301①²Ⅳ𠀀_a…．！!🙂\x00', '缩\u200b放', '出現了!出现了!', '',
            ''.join(chr(cp) for cp in range(0x20, 0x400)), ''.join(chr(cp) for cp in range(0x1f00, 0x2200)),
            ''.join(chr(cp) for cp in range(0xff00, 0xffef))]):
        record(f'normalize/{index}', 'normalize', {'text': text})
    rng = random.Random(731)
    for ticks in [0, 1, 999, 1000, 1001, 2**32-1, 2**32, 9_007_199_255, 10_000_000_001, 9_223_372_036_000, 9_223_372_036_854]:
        record('clock/' + str(ticks), 'clock', {'ticks': ticks})
    for index in range(100):
        record('clock/random-' + str(index), 'clock', {'ticks': random.Random(731 + index).randrange(9_223_372_036_855)})
    for index in range(100):
        points = [rng.randrange(0x110000) for _ in range(100)]
        record(f'normalize/random-{index}', 'normalize', {'text': ''.join(chr(cp) for cp in points if not 0xd800 <= cp <= 0xdfff)})
    for index, value in enumerate([-5, -0.0, 0, 0.0005, 0.00125, 1.005, 1.2345, 2.675, 3.141592653589793, 45.0]):
        for multiplier in [1.0, 1.2, 0.5, -1.0]:
            record(f'threshold/{index}/{multiplier}', 'threshold', {'interval': value, 'multiplier': multiplier})

    examples = {
        'normal': {'steps': [{'text': '空白'}, {'text': '出现了！'}, {'text': '去吧！'}]},
        'traditional': {'steps': [{'text': '出 現 了!'}, {'text': '上\n吧'}]},
        'both-one-frame': {'steps': [{'text': '出现了！去吧'}]},
        'order': {'steps': [{'text': '去吧'}, {'text': '出现了！'}, {'text': '去吧'}]},
        'empty-first': {'options': {'first_keyword': ''}, 'steps': [{}, {'text': '去吧'}]},
        'first-empty-list': {'options': {'first_keyword': [], 'timeout_seconds': .25}},
        'second-empty-list': {'options': {'second_keyword': [], 'timeout_seconds': .25}, 'steps': [{'text': '出现了！'}, {}]},
        'priority': {'options': {'first_keyword': ['上吧', '去吧'], 'second_keyword': ['战斗', '戰鬥']}, 'steps': [{'text': '去吧上吧'}, {'text': '戰鬥战斗'}]},
        'ocr-latency': {'steps': [{'text': '出现了！', 'capture_seconds': .2, 'ocr_seconds': .7}, {'text': '去吧', 'capture_seconds': .1, 'ocr_seconds': .4}]},
        'remaining-sleep': {'steps': [{'text': '出现了！', 'capture_seconds': .02, 'ocr_seconds': .03}, {'text': '去吧', 'ocr_seconds': .01}]},
        'timeout-zero': {'options': {'timeout_seconds': 0}},
        'timeout-negative': {'options': {'timeout_seconds': -1}},
        'before-first': {'options': {'timeout_seconds': .25}},
        'after-first': {'options': {'timeout_seconds': .25}, 'steps': [{'text': '出现了！'}, {}]},
        'deadline-first': {'options': {'timeout_seconds': 1}, 'steps': [{'text': '出现了！', 'ocr_seconds': 1}]},
        'deadline-second': {'options': {'timeout_seconds': 1}, 'steps': [{'text': '出现了！'}, {'text': '去吧', 'ocr_seconds': 1}]},
        'hard-timeout': {'script': True, 'options': {'hard_timeout_seconds': .25}},
        'grace': {'script': True, 'done_at': 100.2, 'options': {'grace_seconds': .25}},
        'done-in-ocr': {'script': True, 'options': {'grace_seconds': .25}, 'steps': [{'done_after': True, 'ocr_seconds': .2}]},
        'after-first-hard-ignored': {'script': True, 'options': {'hard_timeout_seconds': .1, 'timeout_seconds': .25}, 'steps': [{'text': '出现了！'}, {}]},
        'capture-error': {'steps': [{'capture_error': '采集源已断开'}]},
        'ocr-error': {'steps': [{'ocr_error': '识别服务退出'}]},
        'error-after-first': {'steps': [{'text': '出现了！'}, {'ocr_error': '模型失败'}]},
        'stop-in-capture': {'steps': [{'stop_after': 'capture', 'text': '出现了！'}]},
        'stop-in-ocr': {'steps': [{'stop_after': 'ocr', 'text': '出现了！'}]},
        'error-with-stop': {'steps': [{'stop_after': 'capture', 'capture_error': '已停止'}]},
        'stop-on-sleep': {'stop_on_sleep': True},
    }
    for name, data in examples.items():
        record('keyword/' + name, 'keyword', data)
    for second_capture in [False, True]:
        for second_read in [False, True]:
            record(f'keyword/switch-{second_capture}-{second_read}', 'keyword', {'second_capture': second_capture, 'second_read': second_read,
                'options': {'first_keyword': ['去吧', '上吧'], 'second_keyword': ['战斗', '戰鬥']},
                'steps': [{'text': '战斗'}, {'text': '上吧'}, {'text': '戰鬥'}]})
    for check in range(1, 10):
        record('keyword/stop-' + str(check), 'keyword', {'stop_check': check, 'steps': [{'text': '出现了！'}, {}, {'text': '上吧'}]})
    for index in range(80):
        steps = [{'text': '', 'ocr_seconds': rng.choice([0, .01, .11, .51]), 'capture_seconds': rng.choice([0, .02])}
                 for _ in range(rng.randrange(2, 12))]
        first = rng.randrange(len(steps)-1)
        steps[first]['text'] = rng.choice(['出现了！', '出現了!'])
        steps[-1]['text'] = rng.choice(['去吧', '上吧'])
        record('keyword/random-' + str(index), 'keyword', {'steps': steps,
            'options': {'poll_interval_seconds': rng.choice([.03, .1, .2]), 'timeout_seconds': rng.choice([.2, 1, 30])}})

    normal = {'steps': [{'text': '缩放'}, {'text': '鎖定'}, {}, {}]}
    for index, texts in enumerate([[''], ['缩放', ''], ['缩放', '縮放', '锁定'], ['缩放', '缩放', '', '重新调整']]):
        record('zoom/result-' + str(index), 'zoom', {'steps': [{'text': text} for text in texts]})
    record('zoom/normal', 'zoom', normal)
    for check in range(1, 13):
        record('zoom/stop-' + str(check), 'zoom', {**normal, 'stop_check': check})
    for key, value in [('stop_on_script', True), ('stop_on_sleep', True), ('script_error', '控制器已断开')]:
        record('zoom/' + key, 'zoom', {**normal, key: value})
    for index in range(4):
        for key in ['capture_error', 'ocr_error', 'stop_after']:
            for value in (['capture', 'ocr'] if key == 'stop_after' else ['服务异常']):
                steps = [dict(step) for step in normal['steps']]
                steps[index][key] = value
                record(f'zoom/{index}-{key}-{value}', 'zoom', {'steps': steps})
    for species in [387, 390, 393, 150, 481, 488]:
        first, second = ('去吧', '战斗') if species in (387, 390, 393) else ('出现了！', '上吧')
        record('calibrate/' + str(species), 'calibrate', {'species': species,
            'steps': [{'text': first, 'ocr_seconds': .5}, {'text': second, 'ocr_seconds': .75}]})
    for key in ['capture_error', 'ocr_error', 'stop_after']:
        record('calibrate/' + key, 'calibrate', {'species': 150, 'steps': [{key: 'ocr' if key == 'stop_after' else '采集/识别已退出'}]})

    # Actual PKFRAME1 reads, including the WinError raised when the mapping no
    # longer exists. This is distinct from a stale, still-open mapping.
    host_cases = []
    publisher = subprocess.Popen([str(ROOT / 'runtime/build/Release/script-frame-source.exe')],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf-8')
    assert json.loads(publisher.stdout.readline())['event'] == 'runtime.ready'
    def publish(method, params=None):
        publisher.stdin.write(json.dumps({'id': 1, 'method': method, 'params': params or {}}) + '\n')
        publisher.stdin.flush()
        response = json.loads(publisher.stdout.readline())
        assert response['ok'], response
        return response['result']
    try:
        for action in ['hold', 'stale', 'stop']:
            video = publish('start', {'path': str(ROOT / 'tests/fixtures/ocr/layout-en-light24.png')})
            publish(action)
            events = []
            session = host.Session({'command': 'calibrate', 'species': 150, 'video': video}, lambda **event: events.append(event))
            try:
                session.run()
                raise AssertionError('No frame failure')
            except Exception as error:
                events.append({'event': 'done', 'status': 'failed', 'message': str(error)})
            assert [event['event'] for event in events] == ['ready', 'done'], events
            host_cases.append({'id': 'frame/' + action, 'action': action, 'events': events})
        for index, response in enumerate([{'error': '识别服务已退出'}, {'result': {}}, {'result': None}, {'result': []},
                {'result': {'text': None}}, {'result': {'text': 123}}, {'result': {'text': True}}, {'result': {'text': ['出现了！']}}]):
            video = publish('start', {'path': str(ROOT / 'tests/fixtures/ocr/layout-en-light24.png')})
            events = []
            def emit(**event):
                events.append(event)
                if event['event'] == 'request':
                    session.receive({'id': event['id'], **response})
            session = host.Session({'command': 'calibrate', 'species': 150, 'video': video}, emit)
            try:
                session.run()
                raise AssertionError('Expected malformed OCR response to fail')
            except Exception as error:
                events.append({'event': 'done', 'status': 'failed', 'message': str(error)})
            assert [event['event'] for event in events] == ['ready', 'request', 'done']
            host_cases.append({'id': 'ocr-response/' + str(index), 'response': response, 'events': events})
    finally:
        publisher.stdin.close()
        assert publisher.wait(timeout=10) == 0

document = {'reference_revision': REVISION, 'random_seed': 731, 'cases': cases, 'host_cases': host_cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
    for row in old.get('host_cases', []):
        assert next(item for item in host_cases if item['id'] == row['id']) == row
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} service scenarios; {DESTINATION.stat().st_size} bytes')
