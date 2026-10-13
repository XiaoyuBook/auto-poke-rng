"""Freeze project OCR rule/ROI decisions independently of model inference."""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import zipfile
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='ocr-business-old-') as directory:
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(directory)
    sys.path.insert(0, str(Path(directory) / 'runtime/python'))
    from automation_ocr import inspect_image
    from auto_bdsp_rng.automation.auto_rng import pokemon_info_ocr as info
    y, x = np.indices((240, 320), dtype=np.uint16)
    image = np.stack([x % 256, y % 256, (x + y) % 256], axis=-1).astype(np.uint8)
    cases = []

    def row(text, score=.98, box=None):
        return {'text': text, 'confidence': score, 'box': box or [[2, 2], [100, 2], [100, 20], [2, 20]]}

    def record(name, params, outputs):
        trace = []
        def infer(crop, **_kwargs):
            index = len(trace)
            trace.append({'width': crop.shape[1], 'height': crop.shape[0], 'first': crop[0, 0].tolist(), 'last': crop[-1, -1].tolist()})
            lines = outputs[index] if index < len(outputs) else []
            return SimpleNamespace(txts=[line['text'] for line in lines], scores=[line['confidence'] for line in lines],
                                   boxes=np.array([line['box'] for line in lines]))
        case = {'id': name, 'params': params, 'outputs': outputs}
        try:
            case['result'] = inspect_image(image, params, SimpleNamespace(_engine=infer))
        except Exception as error:
            case['error'] = {'type': type(error).__name__, 'message': str(error)}
        case['trace'] = trace
        cases.append(case)

    def field(name, text, selected='nature', region=None):
        record(name, {'operation': 'field', 'field': selected, 'regions': {selected: region or [10, 20, 200, 30]}}, [[row(text)]])

    traditional = str.maketrans({b: chr(a) for a, b in info._OCR_TRADITIONAL_TO_SIMPLIFIED.items()})
    for i, nature in enumerate(info._NATURES_ZH):
        field(f'nature/{i}', nature + '的性格。')
        field(f'nature/traditional/{i}', '【' + nature.translate(traditional) + '】的 性 格？！')
    for i, value in enumerate(['', '怕寂', '怕寂寞的', '悠閑的性格', 'abc_١²é𐐀中文🙂', '固执\n勇敢', '   ', '內・斂性格']):
        field(f'nature/edge/{i}', value)
    for i, characteristic in enumerate(info._legal_characteristics()):
        field(f'characteristic/{i}', characteristic.translate(traditional) + '。', 'characteristic')
        record(f'notes/{i}', {'operation': 'notes', 'regions': {'characteristic': [10,20,200,30]}}, [[row(characteristic)]])
    for text in ['109/109', '1 / 204', '９９／１２３', '67', '攻击 67', '防御 58', '1234', '١٢٣', '²', '2026年10月13日',
                 '0', '999', 'HP 0/999', '109/999 1', '1 2', '-1', '1.2', 'abc123def', '００１', '١٢٣٤', '']:
        for selected in ['hp', 'attack']:
            field(f'number/{selected}/{text}', text, selected)
    for outputs in [[[row('67'),row('58')]], [[row('攻击67'),row('攻击68')]], [[row('攻击67'),row('攻击67')]],
                    [[row('67',box=[[500,0],[520,0],[520,20],[500,20]])]], [[row('58',.99),row('67',.8)]]]:
        record('position/' + str(len(cases)), {'operation':'field','field':'attack','regions':{'attack':[10,20,200,30]}}, outputs)
    for region in [[-10,-5,60,30],[300,220,40,50],[999,999,1,1],[0,0,0,10],[1.8,2.9,30.1,40.2],['1','2','30','40'],'1234',None]:
        record('region/' + str(region), {'operation':'field','field':'nature','regions':{'nature':region}}, [[row('固执')]])
    for level in [0,1,2,1.0,True,False,-1,3,'1',None]:
        params={'operation':'stats','expansion':level,'regions':{field:[10,5+i*35,150,25] for i,field in enumerate(['hp','attack','defense','sp_attack','sp_defense','speed'])}}
        record('stats/expansion/' + repr(level),params,[[row(text)] for text in ['HP 109/109','攻击 67','防御 58','特攻 123','特防 88','速度 66']])
    for values in [[109,67,58,123,88,6],[9,6,5,9,8,6],[109,67,58,123,88,66]]:
        record('stats/digit-drop/'+str(values),{'operation':'stats','regions':{field:[10,5+i*35,150,25] for i,field in enumerate(['hp','attack','defense','sp_attack','sp_defense','speed'])}},[[row(str(value))] for value in values])
    for score in [.64999,.65,.65001]:
        record('notes/confidence/'+str(score),{'operation':'notes'},[[row('经常睡午觉',score)]])
    for lines in [[row('经常睡'),row('午觉',box=[[102,2],[150,2],[150,20],[102,20]])],
                  [row('经常睡'),row('午觉',box=[[102,40],[150,40],[150,58],[102,58]])],
                  [row('经常睡午觉'),row('喜欢胡闹')],[row('经常睡午觉的话')],[row('经常睡午')]]:
        record('notes/full/'+str(len(cases)),{'operation':'notes'},[lines])
    for params in [{'operation':'field','field':None},{'operation':'field'}, {'operation':None},
                   {'operation':'field','field':'nature'}, {'operation':'field','field':'shiny_dialog'},
                   {'operation':'field','field':'starter_battle'}, {'operation':'field','field':'nature','regions':{'unknown':[0,0,20,20]}}]:
        record('invalid/'+str(len(cases)),params,[[row('固执')]])
    destination=ROOT/'tests/fixtures/ocr/business-reference.json'
    record('position/fractional-offset',{'operation':'field','field':'attack','regions':{'attack':[100,20,128,30]}},[[
        row('67',.99,[[0.0000019073486328125,2],[128,2],[128,28],[0.0000019073486328125,28]]),
        row('58',.8,[[0,2],[128,2],[128,28],[0,28]])]])
    output={'reference_revision':REVISION,'image':{'width':320,'height':240,'pattern':'B=x%256,G=y%256,R=(x+y)%256'},'cases':cases}
    data=(json.dumps(output,ensure_ascii=False,indent=2)+'\n').encode('utf8')
    if destination.exists():
        by_id={case['id']:case for case in cases}
        for case in json.loads(destination.read_bytes())['cases']:
            assert by_id[case['id']]==case, 'Refusing to change frozen business result: '+case['id']
    destination.write_bytes(data)
    print(f'Frozen {len(cases)} business decisions and inference crop traces')
