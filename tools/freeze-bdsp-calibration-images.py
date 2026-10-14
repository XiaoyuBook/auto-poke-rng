"""Synthetic calibration images with recognition frozen from the old reader."""
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile
import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-calibration-images.zip'
blobs, rows = {}, []
with tempfile.TemporaryDirectory(prefix='bdsp-calibration-images-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    from easycon.native.ocr import RapidOcrReader
    from automation_ocr import inspect_image
    reader = RapidOcrReader(ROOT / '.deps/ocr-models')
    font = ImageFont.truetype('C:/Windows/Fonts/msyh.ttc', 32)
    for name, text in [('appear', '出现了！'), ('send-out', '去吧！草苗龟！'), ('battle', '战斗')]:
        image = Image.new('RGB', (500, 200), 'white')
        ImageDraw.Draw(image).text((30, 75), text, font=font, fill='black')
        pixels = cv2.cvtColor(np.asarray(image), cv2.COLOR_RGB2BGR)
        png = cv2.imencode('.png', pixels)[1].tobytes()
        digest = hashlib.sha256(png).hexdigest()
        blobs[digest] = png
        field = 'starter_battle' if name == 'battle' else 'shiny_dialog'
        params = {'operation': 'text', 'field': field, 'regions': {field: [0, 0, 500, 200]}}
        expected = inspect_image(pixels, params, reader)
        assert ('出现了' if name == 'appear' else '去吧' if name == 'send-out' else '战斗') in expected['text'], expected
        rows.append({'id': name, 'image': digest, 'params': params, 'expected': expected})
document = {'reference_revision': REVISION, 'source': 'Synthetic Pillow 32px Microsoft YaHei; not game recordings', 'cases': rows}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        assert json.loads(previous.read('reference.json')) == document
        for digest, blob in blobs.items():
            assert previous.read('blobs/' + digest) == blob
with zipfile.ZipFile(DESTINATION, 'w') as output:
    for name, payload in [('reference.json', json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode()),
                          *[('blobs/' + digest, data) for digest, data in sorted(blobs.items())]]:
        info = zipfile.ZipInfo(name, date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
        output.writestr(info, payload)
print(json.dumps(document, ensure_ascii=False))
