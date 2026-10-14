"""Freeze Session.reverse/search and EC characteristics from the untouched old Git tree.

Only image/OCR answers, external search rows and the clock are injected. The
whole reverse service, request transport, row decoding and filters execute.
"""
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-reverse-reference.zip'
cases = []

def encoded(value):
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) > 2**53-1:
        return {'integer': str(value)}
    if isinstance(value, list): return [encoded(item) for item in value]
    if isinstance(value, dict): return {key: encoded(item) for key, item in value.items()}
    return value

with tempfile.TemporaryDirectory(prefix='bdsp-reverse-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source: source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host
    from auto_bdsp_rng.automation.auto_rng.models import AutoRngTarget
    from auto_bdsp_rng.automation.auto_rng.pokemon_info_ocr import compute_characteristic

    def record_char(identifier, ec, ivs):
        try: output = {'result': compute_characteristic(ec, ivs)}
        except Exception as error: output = {'error': {'type': type(error).__name__, 'message': str(error)}}
        cases.append({'id': 'characteristic/'+identifier, 'method': 'characteristic', 'input': {'ec': ec, 'ivs': ivs}, 'expected': output})

    for ec in [0, 1, 2, 3, 4, 5, 6, 2**31-1, 2**31, 2**32-1, 2**32, -1, -2**31, 2**63-1, -2**63]:
        for highest in range(32):
            record_char(f'all/{ec}/{highest}', ec, [highest]*6)
        for stat in range(6):
            for highest in range(5, 10):
                ivs = [1]*6; ivs[stat] = highest
                record_char(f'stat/{ec}/{stat}/{highest}', ec, ivs)
        for mask in range(1, 64):
            record_char(f'ties/{ec}/{mask}', ec, [31 if mask & (1 << index) else 0 for index in range(6)])
    for index, ivs in enumerate([[], [31], [31]*5, [31]*7, [-1]*6, [256]*6, [1000, -1, 999, 1000, 0, 1000], [2**63-1, 1, 2, 3, 4, 5]]):
        record_char('bounds/'+str(index), -1, ivs)
    rng = random.Random(731)
    for index in range(100): record_char('random/'+str(index), rng.randrange(-2**40, 2**40), [rng.randrange(32) for _ in range(6)])

    stats = {'HP': 150, '攻击': 100, '防御': 90, '特攻': 110, '特防': 80, '速度': 120}
    base_row = {'advances': 105, 'pid': 'F1234567', 'ec': '00000000', 'ivs': [31]*6, 'stats': list(stats.values()), 'nature': 3, 'extra': '完整保留'}
    seed = host.AutoRngSeedResult(host.SeedState32(0x12345678, 0x87654321, 0x12345678, 0x87654321), 0)
    script = {'path': '中文 空格/反查.ecs', 'text': 'A 100\nWAIT 200\n'}

    def record(identifier, **options):
        data = {'script': script, 'seed': host.serialize(seed), 'target': host.serialize(AutoRngTarget(100, state=SimpleNamespace(**{**base_row, 'pid': 0xF1234567, 'ec': 0}))),
            'fixed_delay': 100, 'notes': {'nature': '固执', 'characteristic': '经常睡午觉'}, 'stats': [{'stats': stats}], 'rows': [base_row], **options}
        trace, counts, frames = [], {}, [0]
        clock = [100.0]
        def emit(**event):
            trace.append(host.serialize(event))
            if event.get('event') != 'request': return
            name = event['method']; counts[name] = counts.get(name, 0)+1
            if data.get('cancel_method') == name and counts[name] == data.get('at', 1): session.receive({'command': 'stop'})
            if data.get('error_method') == name and counts[name] == data.get('at', 1):
                session.receive({'id': event['id'], 'error': '模拟服务断开'}); return
            if name == 'search': result = data['rows']
            elif name == 'ocr':
                params = event['params']
                result = data['notes'] if params['operation'] == 'notes' else data['stats'][min(params['expansion'], len(data['stats'])-1)]
            else: result = None
            session.receive({'id': event['id'], 'result': result})
        session = host.Session({'kind': 'static'}, emit)
        session.runner = SimpleNamespace(config=SimpleNamespace(reverse_script_path=host.ScriptSnapshot(**{'name': script['path'], 'text': script['text']}), fixed_delay=data['fixed_delay']), stop=lambda: None)
        def sleep(seconds):
            trace.append({'event': 'sleep', 'seconds': seconds}); clock[0] += seconds; session.check()
        def frame():
            session.check(); frames[0] += 1; trace.append({'event': 'frame', 'number': frames[0]})
            if data.get('frame_error') == frames[0]: raise RuntimeError('公共视频源没有可用的新画面')
            return frames[0]
        session.sleep = sleep; session.frame = frame
        session.ocr = lambda image, operation='text', **kw: session.request('ocr', frame=image, operation=operation, **kw)
        target = AutoRngTarget(**{**data['target'], 'state': SimpleNamespace(**data['target']['state']) if data['target']['state'] else None})
        try: outcome = {'result': session.reverse(seed, target)}
        except Exception as error: outcome = {'error': {'type': type(error).__name__, 'message': str(error)}}
        cases.append({'id': 'reverse/'+identifier, 'method': 'reverse', 'input': data, 'expected': {**outcome, 'trace': trace, 'clock': clock[0], 'frames': frames[0], 'cancelled': session.cancel.is_set()}})

    record('normal')
    record('duplicates-order-negative-delays', rows=[{**base_row, 'advances': item} for item in [110, 99, 110, -1, 0, 100, 98]])
    record('empty-search', rows=[])
    record('missing-characteristic', notes={'nature': None, 'characteristic_match_failed': True})
    record('other-characteristic', notes={'nature': '固执', 'characteristic': '喜欢胡闹'})
    record('ec-tie', rows=[{**base_row, 'ec': f'{index:08X}'} for index in range(6)])
    for expansion in range(3):
        record('expansion/'+str(expansion), stats=[{'stats': {}}]*expansion+[{'stats': stats}])
    for index, value in enumerate([{}, {'stats': None}, {'stats': {}}, {'stats': {**stats, 'HP': 0}}, {'stats': {**stats, '速度': '120'}}, {'stats': {**stats, '攻击': 101}}]):
        record('no-match/'+str(index), stats=[value])
    for key in stats:
        record('missing-stat/'+key, stats=[{'stats': {k: v for k, v in stats.items() if k != key}}])
    default_target = host.serialize(AutoRngTarget(100, used_delay=None))
    for delay in [0, 1, -1, 2**31-1, -2**31, 2**63-1]:
        record('fixed-delay/'+str(delay), fixed_delay=delay)
        record('used-delay/'+str(delay), target={**default_target, 'used_delay': delay})
    for raw in [-2**63, 2**63-1, -2**31, 0, 2**31-1]: record('target/'+str(raw), target={**default_target, 'raw_target_advances': raw})
    for method, at in [('script', 1), ('script', 2), ('ocr', 1), ('ocr', 2), ('ocr', 3), ('search', 1)]:
        for failure in ['error_method', 'cancel_method']: record(f'{failure}/{method}/{at}', stats=[{}], **{failure: method, 'at': at})
    for index in [1, 2, 3, 4]: record('frame-error/'+str(index), frame_error=index, stats=[{}])
    for index in range(35):
        rows = [{**base_row, 'advances': rng.randrange(-100, 300), 'ec': f'{rng.randrange(2**32):08X}', 'ivs': [rng.randrange(32) for _ in range(6)],
                 'stats': list(stats.values()) if rng.randrange(2) else [1]*6} for _ in range(rng.randrange(12))]
        record('random/'+str(index), rows=rows, notes={'nature': '固执', 'characteristic': None}, fixed_delay=rng.randrange(300))

document = encoded({'reference_revision': REVISION, 'random_seed': 731, 'cases': cases})
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in document['cases']}
    for row in old['cases']: assert by_id[row['id']] == row, 'Frozen expectation changed: '+row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} reverse/characteristic cases; {DESTINATION.stat().st_size} bytes')
