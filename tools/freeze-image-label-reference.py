"""Development-only .IL oracle, imported from the immutable pre-migration commit."""
import base64
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile
from dataclasses import asdict

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/image-labels'
DESTINATION.mkdir(parents=True, exist_ok=True)
assets = {}
cases = []


def asset(name, value):
    data = cv2.imencode('.png', value)[1].tobytes()
    path = DESTINATION / (name + '.png')
    if path.exists():
        assert path.read_bytes() == data, 'Refusing to change frozen image: ' + name
    path.write_bytes(data)
    assets[name] = {'file': path.name, 'sha256': hashlib.sha256(data).hexdigest()}
    return base64.b64encode(data).decode('ascii')


archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='image-label-old-') as folder:
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(folder)
    sys.path.insert(0, str(Path(folder) / 'runtime/python'))
    from image_label_preview import preview
    from easycon.native.image_labels import ImageLabel, SearchMethod, string_match_simple

    def record(name, frame, template, method, *, region=None, target=None, threshold=95, **overrides):
        height, width = cv2.imdecode(np.frombuffer(base64.b64decode(frame), np.uint8), cv2.IMREAD_COLOR).shape[:2]
        label = {'searchMethod': method, 'threshold': threshold, 'imageBase64': template,
                 'range': region or dict(x=0, y=0, width=width, height=height),
                 'target': target or dict(x=0, y=0, width=1, height=1)}
        request = {'imageBase64': frame, 'label': label}
        request.update(overrides)
        case = {'id': name, 'method': 'image.preview', 'params': request}
        try:
            case['result'] = preview(request)
        except Exception as error:
            case['error'] = {'type': type(error).__name__, 'message': str(error)}
        if method != 10:
            image=cv2.imdecode(np.frombuffer(base64.b64decode(frame),np.uint8),cv2.IMREAD_COLOR)
            native=ImageLabel('preview',Path('preview.IL'),SearchMethod(method),template,
                              tuple(label['range'][key] for key in ['x','y','width','height']),
                              tuple(label['target'][key] for key in ['x','y','width','height']))
            try:
                native.preflight(image)
                case['preflight'] = {'ok':True}
            except Exception as error:
                case['preflight'] = {'error':str(error)}
            trace=[]
            def read_ocr(crop):
                trace.append({'width':crop.shape[1],'height':crop.shape[0],
                              'first':crop[0,0].tolist(),'last':crop[-1,-1].tolist()})
                return '　固执🙂  ',.91
            try:
                result=native.search(image,ocr_reader=read_ocr)
                case['script']={'result':{**asdict(result),'script_value':result.script_value}}
            except Exception as error:
                case['script']={'error':str(error)}
            case['ocr_trace']=trace
        # Store fixed images once rather than duplicating them in every request.
        for key, entry in assets.items():
            encoded = base64.b64encode((DESTINATION / entry['file']).read_bytes()).decode('ascii')
            if request.get('imageBase64') == encoded:
                request['imageAsset'] = key
                del request['imageBase64']
            if label.get('imageBase64') == encoded:
                label['imageAsset'] = key
                del label['imageBase64']
            if 'imageAsset' in request and 'imageAsset' in label:
                break
        cases.append(case)

    rng = np.random.default_rng(731)
    methods = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14]
    for index in range(8):
        height, width = (3, 3) if index == 0 else (30 + index * 3, 40 + index * 5)
        frame = rng.integers(0, 256, (height, width, 3), dtype=np.uint8)
        small = frame[1:3, 1:3].copy() if index == 0 else frame[7:20, 9:24].copy()
        if index % 2:
            small = rng.integers(0, 256, small.shape, dtype=np.uint8)
        frame64 = asset(f'random-{index}', frame)
        small64 = asset(f'template-{index}', small)
        alpha = rng.integers(0, 256, small.shape[:2], dtype=np.uint8)
        alpha64 = asset(f'alpha-{index}', np.dstack([small, alpha]))
        for method in methods:
            record(f'random/{index}/{method}', frame64, alpha64 if method == 14 else small64, method)
            if index > 0:
                record(f'offset/{index}/{method}', frame64, alpha64 if method == 14 else small64, method,
                       region=dict(x=3, y=4, width=width-6, height=height-8), threshold=99.5)

    screen=rng.integers(0,256,(480,640,3),dtype=np.uint8)
    sample=screen[199:228,301:338].copy()
    screen64=asset('screen-640x480',screen)
    sample64=asset('screen-template',sample)
    screen_alpha=asset('screen-alpha',np.dstack([sample,np.full(sample.shape[:2],255,np.uint8)]))
    for method in methods:
        record(f'screen/{method}',screen64,screen_alpha if method==14 else sample64,method)
    black = asset('black', np.zeros((12, 14, 3), np.uint8))
    white = asset('white', np.full((3, 4, 3), 255, np.uint8))
    transparent = asset('transparent', np.zeros((3, 4, 4), np.uint8))
    opaque = asset('opaque-black', np.dstack([np.zeros((3, 4, 3), np.uint8), np.full((3, 4), 255, np.uint8)]))
    gray = asset('grayscale', np.arange(12, dtype=np.uint8).reshape(3, 4))
    for method in methods:
        for key, value in [('white', white), ('black', black), ('grayscale', gray)]:
            record(f'constant/{key}/{method}', black, value, method, threshold=0)
    for name, value in [('transparent', transparent), ('black', opaque)]:
        record('mask/'+name, black, value, 14)
    for method in [0, 5, 6, 11, 12, 13, 14]:
        record(f'oversize/{method}', white, opaque if method == 14 else black, method)
    for name, rect in [('negative', [-1,0,3,3]), ('empty', [0,0,0,3]), ('past-right', [13,0,2,2]),
                       ('past-bottom', [0,11,2,2]), ('border', [10,9,4,3])]:
        record('range/'+name, black, white, 5, region=dict(zip(['x','y','width','height'],rect)))
    record('target/larger', black, white, 5, target=dict(x=0,y=0,width=15,height=1))
    record('target/outside-unused', black, white, 5, target=dict(x=999,y=999,width=1,height=1))
    record('invalid/method', black, white, 10)
    record('invalid/ocr-editor', black, '固执', 107)
    record('invalid/template-base64', black, '!?', 5)
    record('invalid/template-image', black, base64.b64encode(b'bad png').decode('ascii'), 5)
    # Rounding boundary: preserve both ceiling and the raw, non-normalized scores.
    small = np.arange(27,dtype=np.uint8).reshape(3,3,3)*3+20
    for method in methods:
        record(f'brightness/{method}', asset('brighter',small+50), asset('gradient',small), method,threshold=100)

    strings = []
    for left,right in [('', ''), ('', '中文'), ('固执', '固执'), ('固执', '温和'), ('皮卡丘', '皮丘'),
                       ('🙂甲', '🙂乙'), ('e\u0301', 'é'), ('ＡＢ', 'AB'), ('𐐀🙂漢字', '𐐀漢字')]:
        strings.append({'left':left,'right':right,'result':string_match_simple(left,right)})
    output = {'reference_revision':REVISION, 'opencv':cv2.__version__, 'random_seed':731,
              'comparison':'exact JSON including score, ceiling, hit and coordinates',
              'assets':assets, 'cases':cases, 'strings':strings}
    # Compare the JSON representation (dataclass tuple fields serialize as lists).
    output=json.loads(json.dumps(output,ensure_ascii=False))
    destination=DESTINATION/'reference.json'
    if destination.exists():
        old=json.loads(destination.read_bytes())
        by_id={case['id']:case for case in output['cases']}
        for case in old['cases']:
            assert all(value == by_id[case['id']][key] for key,value in case.items()), 'Refusing to change frozen result: '+case['id']
        assert old['strings']==strings
    destination.write_text(json.dumps(output,ensure_ascii=False,indent=2)+'\n',encoding='utf8',newline='\n')
    print(f'Frozen {len(cases)} image cases, {len(strings)} Unicode similarity cases, {len(assets)} assets')
