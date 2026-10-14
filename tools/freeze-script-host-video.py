"""Freeze the old host against fixed real PKFRAME1 mappings.

OpenCV/ORT models and .IL logic are real. Only device replies and the frame
producer are controlled. Re-running must leave accepted expectations intact.
"""
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import zipfile

import cv2

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DEST = ROOT / 'tests/fixtures/script-host-video-reference.json'
SOURCE = ROOT / 'runtime/build/Release/script-frame-source.exe'


def label(method=5, image='image-labels/template-0.png', rectangle=(0, 0, 3, 3), target=(0, 0, 2, 2)):
    return {'searchMethod': method, 'ImgBase64': base64.b64encode((ROOT / 'tests/fixtures' / image).read_bytes()).decode() if method != 107 else image,
            **{prefix + key: value for prefix, values in (('Range', rectangle), ('Target', target))
               for key, value in zip(('X', 'Y', 'Width', 'Height'), values)}}


cases = []
for name, language in (('layout-en-light24', 'eng'), ('layout-zh-light24', 'chi_sim'), ('layout-ja-light24', 'jpn'), ('layout-negative-0', 'en'), ('shape-1x1', 'en'), ('shape-500x63', 'en'), ('shape-500x64', 'en')):
    image = 'ocr/' + name + '.png'
    height, width = cv2.imread(str(ROOT / 'tests/fixtures' / image)).shape[:2]
    cases.append({'id': 'ocr/' + name, 'image': image, 'text': f'$text=OCR(0,0,{width},{height},"{language}")\nPRINT $text\nA 1'})
for name, region, language in (
    ('negative', [-1, 0, 2, 2], 'en'), ('zero', [0, 0, 0, 2], 'en'), ('out-of-bounds', [1, 0, 2147483647, 2], 'en'),
    ('edge-pixel', [2, 2, 1, 1], 'en'), ('bad-language', [0, 0, 3, 3], 'invalid'), ('unicode-language', [0, 0, 3, 3], '\u3000eng\u3000'),
):
    cases.append({'id': 'ocr/' + name, 'image': 'image-labels/random-0.png', 'text': f'$text=OCR({",".join(map(str, region))},{json.dumps(language, ensure_ascii=False)})\nPRINT $text\nX 1'})
for method in (0, 2, 5, 11, 14):
    cases.append({'id': f'label/method{method}', 'image': 'image-labels/random-0.png', 'labels': {'标签 中文': label(method, 'image-labels/alpha-0.png' if method == 14 else 'image-labels/template-0.png')},
                  'text': '$a=@标签 中文\nPRINT $a\n$b=@标签 中文\nPRINT $b\nA 1'})
cases.extend([
    {'id': 'label/missing-many', 'image': 'image-labels/random-0.png', 'text': '$a=@乙\n$b=@甲\nA 1'},
    {'id': 'label/invalid', 'image': 'image-labels/random-0.png', 'labels': {'坏图': label(rectangle=(0, 0, 2147483647, 3))}, 'text': '$a=@坏图\nA 1'},
    {'id': 'label/ocr', 'image': 'ocr/layout-en-light24.png', 'labels': {'识别文字': label(107, 'Pikachu Lv. 50', (0, 0, 500, 200), (0, 0, 500, 60))}, 'text': '$a=@识别文字\nPRINT $a\nA 1'},
])
for action in ('hold', 'stale', 'stop'):
    cases.append({'id': 'frame/' + action, 'image': 'image-labels/random-0.png', 'labels': {'标签': label()},
                  'text': 'WAIT 0\n$a=@标签\nPRINT $a\nX 1', 'frame_action': action, 'before_request': 2})
cases.append({'id': 'frame/reuse-latest', 'image': 'image-labels/random-0.png', 'labels': {'标签': label()},
              'text': '$a=@标签\n$b=@标签\nPRINT $a\nPRINT $b'})
for method in (0, 2, 5, 11, 14):
    cases.append({'id': f'label/valid-method{method}', 'image': 'image-labels/random-0.png', 'labels': {'标签中文': label(method, 'image-labels/alpha-0.png' if method == 14 else 'image-labels/template-0.png')},
                  'text': '$a=@标签中文\nPRINT $a\n$b=@标签中文\nPRINT $b\nA 1'})


def normalize(event):
    if isinstance(event, dict):
        return {key: '<UTC_MS>' if key == 'hostTimestamp' else '<MONOTONIC_NS>' if key == 'monotonicNs' else
                '<FRAME_NS>' if key == 'timestampNs' else '<ELAPSED_MS>' if key == 'elapsedMs' else
                '<RUNTIME_FILES>' if key == 'runtimeFiles' else normalize(value) for key, value in event.items()}
    if isinstance(event, list):
        return [normalize(value) for value in event]
    return event


archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='script-video-oracle-') as temporary:
    directory = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as files:
        files.extractall(directory)
    for row in cases:
        scripts = directory / row['id']
        scripts.mkdir(parents=True)
        if row.get('labels'):
            (scripts / 'ImgLabel').mkdir()
            for name, contents in row['labels'].items():
                (scripts / 'ImgLabel' / (name + '.IL')).write_text(json.dumps(contents, ensure_ascii=False), encoding='utf8')
        publisher = subprocess.Popen([str(SOURCE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf8')
        assert json.loads(publisher.stdout.readline())['event'] == 'runtime.ready'
        def publish(method, params=None):
            publisher.stdin.write(json.dumps({'id': 1, 'method': method, 'params': params or {}}) + '\n'); publisher.stdin.flush()
            result = json.loads(publisher.stdout.readline()); assert result['ok'], result
            return result['result']
        video = publish('start', {'path': str(ROOT / 'tests/fixtures' / row['image'])})
        row['image_sha256'] = hashlib.sha256((ROOT / 'tests/fixtures' / row['image']).read_bytes()).hexdigest()
        env = dict(os.environ, AUTO_POKE_OCR_MODELS=str(ROOT / '.deps/ocr-models'), OPENCV_LOG_LEVEL='ERROR')
        host = subprocess.Popen([sys.executable, '-X', 'utf8', '-u', str(directory / 'runtime/python/script_host.py')],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf8', cwd=directory, env=env)
        timer = threading.Timer(40, host.kill); timer.start()
        try:
            config = {'text': row['text'], 'name': '入口.ecs', 'scriptDir': str(scripts), 'rootDirectory': str(scripts), 'video': video, 'diagnostics': True}
            host.stdin.write(json.dumps(config, ensure_ascii=False) + '\n'); host.stdin.flush()
            events, progress = [], []
            for line in host.stdout:
                event = json.loads(line)
                if event['event'] == 'script.progress':
                    progress.append(normalize(event)); continue
                if event['event'] == 'script.done':
                    if progress:
                        events.append(progress[-1])
                    events.append(normalize(event)); break
                events.append(normalize(event))
                if event['event'] == 'request':
                    if event['id'] == row.get('before_request'):
                        publish(row['frame_action'])
                    host.stdin.write(json.dumps({'id': event['id'], 'result': {}}) + '\n'); host.stdin.flush()
            host.stdin.close(); host.wait(timeout=5)
            assert host.returncode == 0, host.stderr.read()
            assert events and events[-1]['event'] == 'script.done', row['id']
            row['events'] = events
            print(row['id'], events[-1], flush=True)
        finally:
            timer.cancel()
            if host.poll() is None:
                host.kill(); host.wait()
            publisher.stdin.close(); publisher.wait(timeout=5)
            assert publisher.returncode == 0, publisher.stderr.read()
payload = {'reference_revision': REVISION,
    'comparison': 'Exact business/diagnostic events, model/source SHA, OCR raw confidence and image score; normalize wall/QPC/frame timestamps, elapsedMs, runtime file identity; coalesce progress to final position because real inference speed changes publication count.', 'cases': cases}
data = (json.dumps(payload, ensure_ascii=False, indent=2) + '\n').encode()
if DEST.exists():
    previous = json.loads(DEST.read_bytes())
    indexed = {row['id']: row for row in cases}
    assert all(indexed.get(row['id']) == row for row in previous['cases']), 'Refusing changed script video expectations'
    if len(previous['cases']) == len(cases):
        assert DEST.read_bytes() == data, 'Refusing changed script video metadata'
    else:
        DEST.write_bytes(data)
else:
    DEST.write_bytes(data)
print(f'Frozen {len(cases)} old host video/OCR sessions')
