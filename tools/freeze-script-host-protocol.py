"""Freeze host preflight, requests, terminal errors and phase diagnostics."""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
from types import SimpleNamespace
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/script-host-protocol-reference.json'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
cases = [
    {'id': 'empty', 'text': ''},
    {'id': 'plain', 'text': 'PRINT "正常中文输出"'},
    {'id': 'alias', 'text': 'press a\n  press b 2\nPRINT "完成"'},
    {'id': 'actions', 'text': 'A DOWN\nB 5\nA UP\nWAIT 0\nLS UP, 2\nRS 45, 0\nLS RESET'},
    {'id': 'compile', 'text': '# location\nWAIT true'},
    {'id': 'runtime', 'text': 'A DOWN\n$x = 1/0'},
    {'id': 'negative-wait', 'text': 'WAIT -1'},
    {'id': 'extern-missing', 'text': 'EXTERN FUNC 外部(): INT FROM "user:missing"\n$x=外部()'},
    {'id': 'amiibo', 'text': 'A 1\nAMIIBO 1'},
    {'id': 'amiibo-unreachable', 'text': 'A 1\nIF false\nAMIIBO 1\nENDIF'},
    {'id': 'amiibo-unused-function', 'text': 'A 1\nFUNC unused\nAMIIBO 1\nENDFUNC'},
    {'id': 'unused-video', 'text': 'PRINT 1', 'video': {'session': 'unused-session'}},
    {'id': 'video-required', 'text': 'PRINT OCR(0,0,10,10,"eng")'},
    {'id': 'cancel-wait', 'text': 'WAIT 60000\nX 1', 'stop_method': 'controller.sequence'},
    {'id': 'eof-wait', 'text': 'WAIT 60000\nX 1', 'stop_method': 'controller.sequence', 'eof': True},
    {'id': 'controller-error', 'text': 'A DOWN\nX 1', 'error_method': 'controller.key'},
    {'id': 'acquire-error', 'text': 'A 1', 'error_method': 'script.acquire'},
    {'id': 'ocr-missing-video', 'text': '$text=OCR(0,0,10,10,"eng")\nPRINT $text'},
    {'id': 'ocr-missing-frame-mapping', 'text': '$text=OCR(0,0,10,10,"eng")\nA 1',
     'video': {'sharedMemory': {'version': 1, 'slots': 2, 'capacity': 300,
                               'mapping': 'Local\\AutoPokeMissingFrame-9de852b6-2a08-4d49-84a1-391a9e20baeb',
                               'mutex': 'Local\\AutoPokeMissingFrame-9de852b6-2a08-4d49-84a1-391a9e20baeb-mutex'}}},
    {'id': 'alias-final', 'text': 'press a'},
    {'id': 'alias-unicode', 'text': 'preſs a １２\nPRINT "完成"'},
    {'id': 'source-splitlines', 'text': '# 中文\r\nPRINT "第一行"\u2028PRINT "第二行"\n'},
    {'id': 'diagnostic-plain', 'text': 'A DOWN\nPRINT "观测"\nA UP', 'diagnostics': True,
     'video': {'status': 'connected', 'session': 'unused', 'width': 1920, 'height': 1080},
     'audio': {'status': 'idle', 'session': 'old-audio', 'sampleRate': 48000, 'channels': 2}},
    {'id': 'diagnostic-phases', 'text': 'FUNC 识别抓捕对象名称优先OCR($n: INT): INT\nRETURN $n\nENDFUNC\nFUNC CheckCaptureShiny($n: INT): INT\nRETURN $n\nENDFUNC\n$x=识别抓捕对象名称优先OCR(1)\nWAIT 1000\n$x=CheckCaptureShiny(0)\nPRINT $x', 'diagnostics': True},
    {'id': 'diagnostic-interrupted', 'text': 'FUNC CheckCaptureShiny($n: INT): INT\nRETURN 1/$n\nENDFUNC\n$x=CheckCaptureShiny(0)\nA 1', 'diagnostics': True},
    {'id': 'diagnostic-controller-error', 'text': 'A DOWN\nX 1', 'error_method': 'controller.key', 'diagnostics': True},
    {'id': 'diagnostic-cancel', 'text': 'WAIT 60000\nX 1', 'stop_method': 'controller.sequence', 'diagnostics': True},
    {'id': 'diagnostic-amiibo', 'text': 'AMIIBO 1', 'diagnostics': True},
    {'id': 'diagnostic-compile-error', 'text': 'WAIT true', 'diagnostics': True},
    {'id': 'diagnostic-alias-lines', 'text': '\npress a\n\n# CRLF\r\nPRINT "首行"\u2028PRINT "末行"\n', 'diagnostics': True},
]
with tempfile.TemporaryDirectory(prefix='script-host-oracle-') as temporary:
    directory = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as files:
        files.extractall(directory)
    scripts = directory / '脚本 中文'
    scripts.mkdir()
    for row in cases:
        config = {'text': row['text'], 'name': '入口.ecs', 'scriptDir': str(scripts), 'rootDirectory': str(scripts), 'video': row.get('video', {}), 'audio': row.get('audio'), 'diagnostics': row.get('diagnostics', False)}
        process = subprocess.Popen([sys.executable, '-X', 'utf8', '-u', str(directory / 'runtime/python/script_host.py')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf-8', cwd=directory)
        timer = threading.Timer(20, process.kill)
        timer.start()
        events = []
        try:
            process.stdin.write(json.dumps(config, ensure_ascii=False) + '\n'); process.stdin.flush()
            for line in process.stdout:
                message = json.loads(line)
                if message.get('kind') == 'script.preflight':
                    # Engine identity changes by design. Retain the actual old
                    # fingerprints separately; native tests verify real binaries.
                    row['oracle_runtime_files'] = message['runtimeFiles']
                    message['runtimeFiles'] = '<RUNTIME_FILES>'
                if 'hostTimestamp' in message:
                    assert isinstance(message['hostTimestamp'], int) and message['hostTimestamp'] > 0
                    message['hostTimestamp'] = '<UTC_MS>'
                if 'monotonicNs' in message:
                    assert int(message['monotonicNs']) > 0
                    message['monotonicNs'] = '<MONOTONIC_NS>'
                if 'elapsedMs' in message:
                    assert isinstance(message['elapsedMs'], (int, float)) and message['elapsedMs'] >= 0
                    message['elapsedMs'] = '<ELAPSED_MS>'
                events.append(message)
                if message.get('event') == 'script.done':
                    break
                if message.get('event') == 'request':
                    if message['method'] == row.get('stop_method'):
                        if row.get('eof'):
                            process.stdin.close()
                        else:
                            process.stdin.write('{"command":"stop"}\n'); process.stdin.flush()
                    else:
                        reply = {'id': message['id']}
                        reply.update(error='模拟设备断开' if message['method'] == row.get('error_method') else None)
                        if reply['error'] is None:
                            reply = {'id': message['id'], 'result': {'owner': 'test-owner'}}
                        process.stdin.write(json.dumps(reply, ensure_ascii=False) + '\n'); process.stdin.flush()
            if not process.stdin.closed:
                process.stdin.close()
            process.wait(timeout=5)
            assert process.returncode == 0, process.stderr.read()
            assert events[-1]['event'] == 'script.done'
            assert len([event for event in events if event['event'] == 'script.progress']) <= 1, 'Short mock scripts only freeze the final coalesced point'
            row['events'] = events
            print(row['id'], events[-1], flush=True)
        finally:
            timer.cancel()
            if process.poll() is None:
                process.kill(); process.wait()
    sys.path.insert(0, str(directory / 'runtime/python'))
    from frlg_diagnostics import PhaseDiagnostics
    sources = {'入口.ecs': [' $x =\u3000识别抓捕对象名称优先OCR(1)', '', 'PRINT $x', '$x = CheckCaptureShiny(1)', 'WAIT 1000'],
               'lib/中文.ecs': ['# = CheckCaptureShiny(0)', '$x=识别抓捕对象名称优先OCR(0)', '  ', 'RETURN 0']}
    phases = []
    for identifier, locations in (
        ('complete', [('入口.ecs', 1), ('入口.ecs', 2), ('入口.ecs', 3), ('入口.ecs', 4), ('入口.ecs', 5)]),
        ('interrupted', [('入口.ecs', 1), ('入口.ecs', 4)]),
        ('overlap', [('入口.ecs', 1), ('lib/中文.ecs', 2), ('入口.ecs', 3), ('lib/中文.ecs', 4)]),
        ('repeated', [('入口.ecs', 1), ('入口.ecs', 1), ('入口.ecs', 3), ('入口.ecs', 3)]),
        ('comment-marker', [('lib/中文.ecs', 1), ('lib/中文.ecs', 2), ('lib/中文.ecs', 4)]),
    ):
        inputs, events = [], []
        observer = PhaseDiagnostics(sources, lambda **data: events.append(data))
        for index, (source, line) in enumerate(locations):
            point = {'source': source, 'line': line, 'started_at': 1.002 + index * 0.123456789, 'action': '固定观测', 'duration_ms': (None, 999, 1000, 3000, None)[index]}
            observer.observe(SimpleNamespace(location=SimpleNamespace(source=source, line=line), **{key: value for key, value in point.items() if key not in ('source', 'line')}))
            inputs.append(point)
        observer.close()
        phases.append({'id': identifier, 'sources': sources, 'points': inputs, 'events': events})
payload = {'reference_revision': REVISION, 'comparison': 'Exact request and event order, terminal error and final coalesced progress; only private paths absent by construction. Synthetic phase clocks compared exactly.', 'cases': cases, 'phases': phases}
data = (json.dumps(payload, ensure_ascii=False, indent=2) + '\n').encode()
if DESTINATION.exists():
    previous = json.loads(DESTINATION.read_bytes())
    for group in ('cases', 'phases'):
        indexed = {row['id']: row for row in payload[group]}
        assert all(indexed.get(row['id']) == row for row in previous[group]), 'Refusing changed host protocol expectations'
    if len(previous['cases']) != len(cases):
        DESTINATION.write_bytes(data)
    else:
        assert DESTINATION.read_bytes() == data, 'Refusing changed host protocol metadata'
else:
    DESTINATION.write_bytes(data)
print(f'Frozen {len(cases)} real JSONL host sessions and {len(phases)} phase traces')
