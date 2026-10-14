"""Freeze script .IL collection loading/preflight from the original Git revision."""
import base64
import io
import json
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python/easycon',
                                  'runtime/python/frlg_planner/assets/easycon118_extensions'], cwd=ROOT)
template = base64.b64encode((ROOT / 'tests/fixtures/image-labels/white.png').read_bytes()).decode()
frame = cv2.imread(str(ROOT / 'tests/fixtures/image-labels/black.png'))
base = dict(searchMethod=5, ImgBase64=template, RangeX=0, RangeY=0, RangeWidth=14, RangeHeight=12,
            TargetX=0, TargetY=0, TargetWidth=4, TargetHeight=3)
cases = []


def encode(value):
    if type(value) is int and not -(2**63) <= value < 2**63:
        return {'integer': str(value)}
    if isinstance(value, (tuple, list)):
        return [encode(item) for item in value]
    if isinstance(value, dict):
        return {key: encode(item) for key, item in value.items()}
    return value


with tempfile.TemporaryDirectory(prefix='labels-reference-') as extracted:
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(extracted)
    sys.path.insert(0, str(Path(extracted) / 'runtime/python'))
    from easycon.native.image_labels import load_image_labels

    def record(name, files, roots=('first',), *, frame_file='black.png', source_sha256=None):
        row = {'id':name, 'files':files, 'roots':list(roots)}
        if frame_file != 'black.png':
            row['frame'] = frame_file
        if source_sha256:
            row['source_sha256'] = source_sha256
        with tempfile.TemporaryDirectory(prefix='labels-input-') as temporary:
            directory = Path(temporary)
            for name, content in files.items():
                destination = directory / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                if 'text' in content:
                    destination.write_bytes(content['text'].encode('utf8'))
                elif 'hex' in content:
                    destination.write_bytes(bytes.fromhex(content['hex']))
                elif content.get('directory'):
                    destination.mkdir()
                else:
                    raise ValueError('Unknown input kind')
            try:
                result = load_image_labels([directory / root for root in roots])
                labels = []
                for label in result.labels.values():
                    item = dict(name=label.name, path=str(label.path), search_method=int(label.search_method),
                                image_base64=label.image_base64, range_rect=label.range_rect, target_rect=label.target_rect)
                    try:
                        label.preflight(frame if frame_file == 'black.png' else cv2.imread(str(ROOT / 'tests/fixtures/image-labels' / frame_file)))
                        item['preflight'] = {'ok':True}
                    except Exception as error:
                        item['preflight'] = {'error':str(error)}
                    labels.append(item)
                row['result'] = dict(labels=labels, total_files=result.total_files, duplicate_names=result.duplicate_names,
                                     failed_files=list(map(str, result.failed_files)))
            except Exception as error:
                row['error'] = dict(type=type(error).__name__, message=str(error))
            serialized = json.dumps(encode(row), ensure_ascii=False).replace(str(directory).replace('\\', '\\\\'), '<root>')
            cases.append(json.loads(serialized))

    def one(name, value=base, *, raw=None):
        record(name, {'first/ImgLabel/标签 😀.IL': {'text':json.dumps(value, ensure_ascii=False) if raw is None else raw}})

    one('valid/basic')
    one('valid/bom-crlf', raw='\ufeff' + json.dumps(base, ensure_ascii=False, indent=2).replace('\n','\r\n'))
    for method in [-1, *range(16), 107, '５', 5.9, True, None, [], {}, float('inf'), float('nan')]:
        one('method/' + repr(method), {**base,'searchMethod':method})
    for value in [None, False, 0, [], {}, '', '不是base64']:
        one('template/' + repr(value), {**base,'ImgBase64':value})
    one('ocr/empty-text', {**base,'searchMethod':107,'ImgBase64':''})
    one('ocr/unicode', {**base,'searchMethod':107,'ImgBase64':'固执😀\n'})
    for key in base:
        one('missing/' + key, {name:value for name,value in base.items() if name != key})
    for value in [None, True, False, 1.9, -0.9, '  +１２ ', '0_7', '1.2', '0x1', '--1', '²', [], {}, {'integer':'3'},
                  -(2**31), 2**31, -(2**63), 2**63-1, 2**63, 2**100, float('nan'), float('inf'), -float('inf')]:
        one('coordinate/' + repr(value), {**base,'RangeX':value})
    one('coordinate/huge-width', {**base,'RangeWidth':2**100})
    one('coordinate/float-truncate', {**base,'RangeWidth':14.9,'RangeHeight':'12','TargetWidth':4.9})
    one('coordinate/negative-size', {**base,'RangeWidth':-1})
    one('json/duplicate-last-wins', raw=json.dumps(base)[:-1] + ',"RangeX":1}')
    for i, text in enumerate(['{}','[]','null','"text"','{','{"x":1,}','/* comment */{}','true','{} {}','']):
        one(f'json/invalid/{i}', raw=text)
    record('encoding/invalid-utf8', {'first/ImgLabel/坏.IL':{'hex':'efbbbf7b22ff227d'}})
    record('files/empty', {})
    record('files/root-is-file', {'first':{'text':'not a directory'}})
    record('files/directory-is-label', {'first/ImgLabel/directory.IL':{'directory':True}})
    record('files/extensions-and-order', {
        'first/ImgLabel/' + name:{'text':json.dumps(base)} for name in ['z.il','A.IL','ß.IL','ss.IL','汉.IL','😀.iL','.IL','ignore.txt','nested/hidden.IL']})
    record('files/first-root-priority', {'first/ImgLabel/重复.IL':{'text':json.dumps(base)},
                                      'second/ImgLabel/重复.IL':{'text':json.dumps({**base,'RangeX':1})}}, ('first','second'))
    record('files/failed-first-root', {'first/ImgLabel/重复.IL':{'text':'{}'},
                                     'second/ImgLabel/重复.IL':{'text':json.dumps(base)}}, ('first','second'))
    record('files/repeated-root', {'first/ImgLabel/重复.IL':{'text':json.dumps(base)}}, ('first','first'))
    record('files/quoted-name', {"first/ImgLabel/a'b.IL":{'text':json.dumps({**base,'ImgBase64':'?'})}})
    one('json/overflowing-float', raw=json.dumps(base)[:-1] + ',"RangeX":1e400}')
    one('json/nested-extra-field', {**base,'unused':{'values':[1,True,None,{'integer':'hello'}], 'quote':'a"b\\c'}})
    image_file = ROOT / 'tests/fixtures/image-labels/collection-1280x720.png'
    pixels = cv2.imencode('.png', np.zeros((720,1280,3), dtype=np.uint8))[1].tobytes()
    if image_file.exists():
        assert image_file.read_bytes() == pixels, 'Refusing changed collection frame'
    image_file.write_bytes(pixels)
    for file in sorted((Path(extracted) / 'runtime/python/frlg_planner/assets/easycon118_extensions').glob('*.IL')):
        content = file.read_bytes()
        record('resource/' + file.name, {'first/ImgLabel/' + file.name:{'text':content.decode('utf8')}},
               frame_file=image_file.name, source_sha256=hashlib.sha256(content).hexdigest())

output = {'reference_revision':REVISION, 'frame':'black.png', 'normalization':'temporary root -> <root>; integer beyond int64 -> {integer:decimal}', 'cases':cases}
destination = ROOT / 'tests/fixtures/image-labels/collection.json'
if destination.exists():
    previous = json.loads(destination.read_bytes())
    by_id = {row['id']:row for row in cases}
    for row in previous['cases']:
        assert by_id[row['id']] == row, 'Refusing changed collection golden: ' + row['id']
destination.write_text(json.dumps(output, ensure_ascii=False, indent=2) + '\n', encoding='utf8', newline='\n')
print(f'Frozen {len(cases)} collection cases')
