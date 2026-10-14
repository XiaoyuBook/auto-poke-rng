"""Freeze the old monitor and real keyword timer at controlled task boundaries.

The scheduler only chooses when the old script-thread body runs. It never
replaces a monitor result or an OCR timing algorithm. Real blocking-request
and thread release tests accompany the deterministic scheduling fixtures.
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

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-shiny-clock-reference.zip'
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-shiny-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source: source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host
    from auto_bdsp_rng.automation.auto_rng import dialog_timing
    original_measure = dialog_timing.measure_keyword_interval

    def record(identifier, **options):
        data = {'species': 492, 'threshold': .2, 'finish': 'start', 'frames': [{'text': '出现了！'}, {'text': '去吧'}], **options}
        clock, trace, counts, threads = [100.0], [], {}, []
        def emit(**event): trace.append({'event': 'emit', 'value': host.serialize(event)})
        session = host.Session({'species': data['species']}, emit)
        def act(name):
            counts[name] = counts.get(name, 0)+1
            index = counts[name]
            if name == data.get('finish') and index == data.get('finish_at', 1): threads[0].complete()
            if name == data.get('battle') and index == data.get('battle_at', 1):
                session.receive({'event': 'battle', 'scriptId': data.get('battle_id', 'fixed-script-id')})
            if name == data.get('cancel') and index == data.get('cancel_at', 1): session.receive({'command': 'stop'})
        class Event:
            def __init__(self, name): self.name, self.value = name, False
            def set(self): self.value = True
            def clear(self): self.value = False
            def is_set(self): return self.value
            def wait(self, seconds):
                trace.append({'event': 'wait', 'name': self.name, 'seconds': seconds, 'clock': clock[0]})
                if not self.value:
                    clock[0] += data.get(self.name+'_wait_seconds', seconds)
                    act(self.name)
                return self.value
        session.cancel, session.battle = Event('cancel'), Event('battle')
        class Thread:
            def __init__(self, target, **kwargs): self.target, self.alive = target, False; threads.append(self)
            def start(self):
                trace.append({'event': 'start', 'clock': clock[0]}); self.alive = True; act('start')
            def complete(self):
                if self.alive: self.target(); self.alive = False
            def join(self, timeout):
                trace.append({'event': 'join', 'seconds': timeout, 'clock': clock[0]}); act('join')
                if self.alive: clock[0] += timeout
            def is_alive(self): return self.alive
        def script(text, name, script_id=None):
            trace.append({'event': 'script', 'text': text, 'name': name, 'scriptId': script_id, 'clock': clock[0]})
            session.check()
            if data.get('script_error'): raise RuntimeError('模拟撞闪脚本失败')
        session.run_script = script
        def request(method, **params):
            session.check(); trace.append({'event': 'request', 'method': method, 'params': params, 'clock': clock[0]}); act(method)
            if data.get('stop_error'): raise RuntimeError('模拟停止脚本失败')
        session.request = request
        reads = [0]
        def frame():
            session.check(); reads[0] += 1; trace.append({'event': 'frame', 'index': reads[0], 'clock': clock[0]})
            act('frame')
            if data.get('frame_error') == reads[0]: raise RuntimeError('公共视频源没有可用的新画面')
            return reads[0]
        def ocr(image, **kwargs):
            trace.append({'event': 'ocr', 'index': image, 'options': kwargs, 'clock': clock[0]})
            entry = data['frames'][min(image-1, len(data['frames'])-1)]
            clock[0] += entry.get('seconds', 0); act('ocr')
            if entry.get('error'): raise RuntimeError(entry['error'])
            return {'text': entry.get('text', '')}
        def sleep(seconds):
            trace.append({'event': 'sleep', 'seconds': seconds, 'clock': clock[0]}); clock[0] += seconds+data.get('sleep_lag', 0); act('sleep'); session.check()
        session.frame, session.ocr, session.sleep = frame, ocr, sleep
        action = (lambda script_id: script('select', 'starter_action', script_id)) if data.get('run_action') else None
        with patch.object(host, 'threading', SimpleNamespace(Thread=Thread, Event=lambda: Event('done'))), \
             patch.object(host, 'uuid4', lambda: SimpleNamespace(hex='fixed-script-id')), \
             patch.object(dialog_timing, 'measure_keyword_interval', lambda *args, **kwargs: original_measure(*args, **kwargs, monotonic=lambda: clock[0])), \
             patch.object(host.time, 'monotonic', lambda: clock[0]), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            try: outcome = {'result': host.serialize(session.shiny('A 100\nWAIT 10000\nX 100', '中文 空格/撞闪.ecs', data['threshold'], run_action=action))}
            except Exception as error: outcome = {'error': {'type': type(error).__name__, 'message': str(error)}}
        expected = {**outcome, 'trace': trace, 'clock': clock[0], 'reads': reads[0], 'cancelled': session.cancel.is_set(),
            'battle': session.battle.is_set(), 'battle_script_id': session.battle_script_id, 'script_alive': threads[0].alive}
        cases.append({'id': identifier, 'input': data, 'expected': expected})

    record('normal-non-shiny')
    record('normal-shiny', threshold=.05)
    record('threshold-exact', threshold=.09999999999999432)
    record('same-keyword-first-and-second', frames=[{'text': '出现了！去吧'}])
    record('traditional', frames=[{'text': '出現了!'}, {'text': '上吧！'}])
    record('slow-ocr-completion-clock', frames=[{'text': '出现了！', 'seconds': 1.2}, {'text': '去吧', 'seconds': .7}], threshold=.8)
    for species in [387, 390, 393]:
        record('starter/'+str(species), species=species, run_action=True, frames=[{'text': '上吧'}, {'text': '戰鬥'}])
    for species in [481, 488]:
        record('roamer-script-finished/'+str(species), species=species)
        record('roamer-battle/'+str(species), species=species, finish='frame', battle='battle', frames=[{'text': '出现了！'}, {'text': '去吧'}])
        record('roamer-long-tracking/'+str(species), species=species, finish='frame', battle='battle', battle_at=2, battle_wait_seconds=301)
        record('roamer-wrong-script/'+str(species), species=species, battle='battle', battle_id='old-script', finish='battle', finish_at=3)
        record('roamer-cancel/'+str(species), species=species, finish='never', cancel='battle', battle_wait_seconds=301)
        record('roamer-script-error/'+str(species), species=species, finish='battle', script_error=True)
    record('script-error-before-monitor', script_error=True)
    record('script-error-during-ocr', finish='ocr', script_error=True)
    record('script-error-after-result', finish='done', script_error=True, threshold=.01)
    record('known-miss-stops-script', finish='stop_script')
    record('known-miss-joins', finish='join')
    record('known-miss-stop-error', finish='never', stop_error=True)
    record('known-miss-stop-timeout', finish='never')
    record('shiny-waits', finish='done', finish_at=3, threshold=.01)
    record('script-exceeds-300-after-result', finish='never', threshold=.01, done_wait_seconds=151)
    record('first-timeout-done', frames=[{'text': ''}])
    record('first-timeout-late-done', finish='frame', finish_at=3, frames=[{'text': ''}], sleep_lag=10)
    record('first-timeout-not-done', finish='never', frames=[{'text': ''}], sleep_lag=100)
    record('script-exceeds-300-in-read', finish='never', frames=[{'text': ''}], sleep_lag=301)
    record('second-timeout-done', frames=[{'text': '出现了！'}, {'text': ''}], sleep_lag=10)
    record('second-timeout-waits-script', finish='done', finish_at=3, frames=[{'text': '出现了！'}, {'text': ''}], sleep_lag=10)
    record('second-timeout-read-done', finish='ocr', finish_at=2, frames=[{'text': '出现了！'}, {'text': '去吧', 'seconds': 30}])
    for index in [1, 2]:
        record('frame-error/'+str(index), frame_error=index)
        record('ocr-error/'+str(index), frames=[{'text': '出现了！'}, {'text': '去吧'}][:index-1]+[{'error': '模型服务断开'}])
        record('cancel-frame/'+str(index), cancel='frame', cancel_at=index)
        record('cancel-ocr/'+str(index), cancel='ocr', cancel_at=index)
    record('cancel-wait', finish='never', threshold=.01, cancel='done')
    record('cancel-sleep', cancel='sleep')
    record('bad-ocr-text', frames=[{'text': None}])

document = {'reference_revision': REVISION, 'clock': 'Both Session and the unchanged keyword timer receive the same virtual monotonic source.', 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']: assert by_id[row['id']] == row, 'Frozen expectation changed: '+row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} shiny-monitor schedules; {DESTINATION.stat().st_size} bytes')
