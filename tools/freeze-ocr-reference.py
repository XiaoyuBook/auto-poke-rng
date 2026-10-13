"""Freeze the OLD production reader (not the benchmark's line mode).

Development-only: uses an immutable Git archive plus the pinned Python packages.
Fixed PNGs and expected JSON are committed; normal native tests need no Python.
"""
import hashlib
import importlib.metadata
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DEST = ROOT / 'tests/fixtures/ocr'
VERSIONS = {'rapidocr': '3.9.2', 'onnxruntime': '1.30.0', 'pyclipper': '1.4.0'}
for package, version in VERSIONS.items():
    assert importlib.metadata.version(package) == version, (package, version)


def write_frozen(path, content):
    if path.exists():
        assert path.read_bytes() == content, f'Refusing to replace frozen asset: {path}'
    else:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)


def main():
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix='ocr-old-reference-') as directory:
        with zipfile.ZipFile(io.BytesIO(archive)) as source:
            source.extractall(directory)
        sys.path.insert(0, str(Path(directory) / 'runtime/python'))
        from easycon.native.ocr import RapidOcrReader
        from automation_ocr import inspect_image
        reader = RapidOcrReader(ROOT / '.deps/ocr-models')
        assets, cases = {}, []

        def asset(name, image=None, payload=None, source=None):
            if payload is None:
                payload = cv2.imencode('.png', image)[1].tobytes()
            write_frozen(DEST / f'{name}.png', payload)
            assets[name] = {'file': f'{name}.png', 'sha256': hashlib.sha256(payload).hexdigest(), 'source': source}
            return cv2.imdecode(np.frombuffer(payload, np.uint8), cv2.IMREAD_COLOR)

        def record(name, sample, image, params=None, rows=False):
            params = params or {}
            row = {'id': name, 'image': sample, 'method': 'ocr.rows' if rows else 'ocr.inspect', 'params': params}
            try:
                if rows:
                    result = reader._engine(image, use_det=True, use_cls=False)
                    row['result'] = {'boxes': [] if result.boxes is None else result.boxes.tolist(),
                                     'texts': [] if result.txts is None else list(result.txts),
                                     'scores': [] if result.scores is None else list(result.scores)}
                else:
                    row['result'] = inspect_image(image, params, reader)
            except Exception as error:
                row['error'] = {'type': type(error).__name__, 'message': str(error)}
            cases.append(row)
            print(name, flush=True)

        for suite in ('layout', 'screen', 'challenge'):
            samples = json.loads((ROOT / f'.deps/ocr-eval/{suite}/samples.json').read_text(encoding='utf8'))
            for sample in samples:
                if suite != 'layout' and '-0-' not in sample['id']:
                    continue
                name = f"{suite}-{sample['id']}"
                payload = Path(sample['inputPath']).read_bytes()
                assert hashlib.sha256(payload).hexdigest() == sample['inputSha256']
                image = asset(name, payload=payload, source={**sample, 'path': None, 'inputPath': None})
                language = sample['language'] if sample['language'] in ('zh', 'ja', 'en') else 'en'
                record(name + '/reader', name, image, {'language': language})
                record(name + '/boxes', name, image, rows=True)

        # Explicit shape/coordinate thresholds and boundary crops.
        original = cv2.imdecode(np.frombuffer((DEST / 'layout-zh-light24.png').read_bytes(), np.uint8), 1)
        for height, width in [(1, 1), (14, 40), (29, 64), (30, 300), (31, 33), (63, 500), (64, 500),
                              (320, 959), (320, 960), (320, 1499), (320, 1500), (768, 2200)]:
            name = f'shape-{width}x{height}'
            image = asset(name, cv2.resize(original, (width, height)), source='OpenCV resize of layout-zh-light24')
            record(name + '/reader', name, image)
            record(name + '/boxes', name, image, rows=True)

        # Synthetic business fixtures: never label these as game captures.
        font_path = Path('C:/Windows/Fonts/msyh.ttc')
        font = ImageFont.truetype(str(font_path), 24)
        for kind, lines in [('notes', ['固执的性格。', '經常睡午覺。', '喜欢甜的食物']),
                            ('stats', ['HP 109/109', '攻击 67', '防御 58', '特攻 123', '特防 88', '速度 66'])]:
            pil = Image.new('RGB', (500, 370), 'white')
            draw = ImageDraw.Draw(pil)
            for i, line in enumerate(lines):
                draw.text((30, 20 + i * 55), line, fill='red' if kind == 'notes' and i != 1 else 'black', font=font)
            name = 'business-' + kind
            image = asset(name, cv2.cvtColor(np.asarray(pil), cv2.COLOR_RGB2BGR), source={
                'kind': 'synthetic', 'text': lines, 'font': font_path.name,
                'fontSha256': hashlib.sha256(font_path.read_bytes()).hexdigest()})
            fields = ['nature', 'characteristic'] if kind == 'notes' else ['hp', 'attack', 'defense', 'sp_attack', 'sp_defense', 'speed']
            regions = {field: [20, 15 + i * 55, 280, 45] for i, field in enumerate(fields)}
            for field in fields:
                record(f'{name}/{field}', name, image, {'operation': 'field', 'field': field, 'regions': regions})
            for expansion in range(3) if kind == 'stats' else range(1):
                record(f'{name}/all/{expansion}', name, image, {'operation': kind, 'regions': regions, 'expansion': expansion})
            record(f'{name}/no-regions', name, image, {'operation': kind})
            for field, region in [('shiny_dialog', None), ('starter_battle', None), ('nature', [-10, -10, 140, 80]),
                                  ('nature', [499, 369, 50, 50]), ('nature', [999, 999, 1, 1])]:
                params = {'operation': 'text', 'field': field, 'regions': {} if region is None else {field: region}}
                record(f'{name}/crop/{field}/{region}', name, image, params)

        for params in [{'language': 'fr'}, {'operation': 'unknown'}, {'operation': 'field', 'field': 'typo'},
                       {'operation': 'stats', 'expansion': -1}, {'regions': {'typo': [0, 0, 2, 2]}}]:
            record('invalid/' + json.dumps(params), 'business-notes', image, params)
        output = {'reference_revision': REVISION, 'packages': {**VERSIONS, 'opencv-python': cv2.__version__, 'numpy': np.__version__},
                  'comparison': {'texts': 'exact including whitespace/order', 'boxes': 'exact', 'scores': 'exact after old per-character and mean rounding to 5 decimals',
                                 'business': 'exact including null/error message', 'excluded': ['elapsed inference time']},
                  'assets': assets, 'cases': cases}
        write_frozen(DEST / 'reference.json', (json.dumps(output, ensure_ascii=False, indent=2) + '\n').encode('utf8'))
        print(f'Frozen {len(cases)} cases / {len(assets)} images from {REVISION}')


if __name__ == '__main__':
    main()
