"""Freeze the real old Session.capture; replace only camera/clock boundaries."""
import base64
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
import cv2
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-capture-reference.zip'
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-capture-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients', 'third_party/Project_Xs'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path[:0] = [str(Path(temporary) / 'runtime/python'), str(Path(temporary) / 'runtime/clients')]
    import automation_host as host
    import frames
    from blink_core import Xorshift, rngtool

    images = {name: cv2.imdecode(np.frombuffer((ROOT / 'tests/fixtures/blink' / (name + '.png')).read_bytes(), np.uint8), cv2.IMREAD_COLOR)
              for name in ['open-frame', 'closed-frame', 'screen']}
    eye = base64.b64encode((ROOT / 'tests/fixtures/blink/eye.png').read_bytes()).decode()
    words = [0x12345678, 0x87654321, 0x87654321, 0x12345678]
    base = {'mode': 'recover', 'npc': 0, 'noisy': False, 'seed': [f'{value:08X}' for value in words],
            'sourceWidth': 16, 'sourceHeight': 12, 'eye': eye, 'roi': {'x': 0, 'y': 0, 'width': 16, 'height': 12},
            'threshold': .9, 'menuClose': True}

    def observations(seed, count, npc=0, start=0):
        rng = Xorshift(*seed); rng.advance(start)
        result, last, elapsed = [], 0, 0
        while len(result) < count:
            value = rng.next()
            if value & 14 == 0:
                result.append((value & 1, elapsed-last)); last = elapsed
            rng.advance(npc); elapsed += 1
        return result

    def movie(observed, tid=False, first=2.0):
        transitions, timestamp = [], first
        for index, (blink, interval) in enumerate(observed):
            if index:
                timestamp += interval if tid else interval * 1.017
            transitions.extend([(timestamp, True), (timestamp+.15, False)])
            if blink and not tid:
                transitions.extend([(timestamp+.35, True), (timestamp+.5, False)])
        end = timestamp + 1.0
        result, cursor, closed, now = [], 0, False, 0.0
        while now <= end:
            now += 1/60
            while cursor < len(transitions) and now >= transitions[cursor][0]:
                closed = transitions[cursor][1]; cursor += 1
            result.append({'timestamp_ns': int(now*1e9), 'now': now+100, 'image': 'closed-frame' if closed else 'open-frame'})
        return result

    player = movie(observations(words, 40))
    munch_rng = Xorshift(*words)
    munchlax = movie([(0, 1.0)] + [(0, rngtool.randrange(munch_rng.next(), 100, 370)/30-.048) for _ in range(63)], tid=True)

    def record(identifier, inputs):
        sequence = inputs.get('frames', player)
        options = {'parameters': {'max_advances': 100000}, 'blink': dict(base), 'video': {'sharedMemory': {}}}
        options.update(inputs.get('config', {}))
        options['blink'] = {**base, **inputs.get('blink', {})}
        data = {**inputs, 'config': options, 'frames': sequence}
        events, reads, sleeps, clock = [], [], [], [100.0, 0.0]
        state = {'read': 0, 'closed': False, 'opened': False}
        session = host.Session(options, lambda **event: events.append(host.serialize(event)))
        def emit(**event):
            events.append(host.serialize(event))
            if inputs.get('cancel_stage') and event.get('stage') == inputs['cancel_stage']:
                session.cancel.set()
        session.emit = emit
        def sleep(duration):
            sleeps.append(duration); clock[0] += duration; clock[1] += duration
            session.check()
        session.sleep = sleep
        class Frames:
            def __init__(self, _descriptor):
                state['opened'] = True
            def __enter__(self):
                return self
            def __exit__(self, *_args):
                state['closed'] = True
            def read(self, **kwargs):
                reads.append(kwargs)
                index = state['read']; state['read'] += 1
                if index >= len(sequence):
                    if state['read'] > len(sequence)+1100:
                        raise AssertionError('Replay did not end')
                    return None
                item = sequence[index]
                clock[:] = [item['now'], item['timestamp_ns']/1e9]
                if index == inputs.get('cancel_frame'):
                    session.cancel.set()
                if item.get('error'):
                    raise RuntimeError(item['error'])
                if item.get('none'):
                    return None
                pixels = images[item['image']]
                return frames.Frame(index+1, item['timestamp_ns'], pixels.shape[1], pixels.shape[0], pixels.shape[1]*3, 0, pixels.tobytes())
        previous = None
        if inputs.get('previous'):
            value = dict(inputs['previous'])
            seed = value.pop('seed', options['blink']['seed'])
            previous = host.AutoRngSeedResult(host.SeedState32.from_hex_words(seed), **value)
        with patch.object(frames, 'Frames', Frames), patch.object(host, 'uuid4', lambda: SimpleNamespace(hex='fixed-capture-id')), \
                patch.object(host.time, 'monotonic', lambda: clock[0]), patch.object(host.time, 'perf_counter', lambda: clock[1]+inputs.get('solve_seconds', 0)), \
                patch.object(host.time, 'time', lambda: 10000.0+clock[0]), contextlib.redirect_stderr(io.StringIO()):
            try:
                result = session.capture(previous, exit_scene=inputs.get('exit_scene', False), tid=inputs.get('tid', False))
                expected = {'result': host.serialize(result)}
            except Exception as error:
                expected = {'error': {'type': type(error).__name__, 'message': str(error)}}
        assert all(read == {'next_frame': True, 'max_age_ms': 250} for read in reads)
        if not identifier.startswith(('cancel/', 'error/')):
            assert 'result' in expected, (identifier, expected)
        expected.update(events=events, reads=len(reads), sleeps=sleeps, frame_state=state, now=clock)
        cases.append({'id': identifier, 'input': data, 'expected': expected})
        print(identifier, expected.get('error', {}).get('message', 'success'), len(reads), flush=True)

    record('player/normal', {})
    record('player/starter', {'config': {'parameters': {'max_advances': 100000, 'starter_automation': True}}})
    record('player/starter-menu-open', {'config': {'parameters': {'max_advances': 100000, 'starter_automation': True}}, 'blink': {'menuClose': False}})
    record('player/elapsed-half', {'solve_seconds': 1.5})
    for npc in [1, 2]:
        record('player/npc-' + str(npc), {'blink': {'npc': npc}, 'frames': movie(observations(words, 40, npc=npc))})
    record('tid/normal', {'tid': True, 'frames': munchlax})
    record('tid/npc', {'tid': True, 'blink': {'pokemonNpc': 3}, 'frames': munchlax})
    record('tid/negative-npc', {'tid': True, 'blink': {'pokemonNpc': -2}, 'frames': munchlax})
    # An extra discarded warm-up blink precedes the exact 64 usable samples.
    warm = [{'timestamp_ns': int((index+1)/60*1e9), 'now': 100+(index+1)/60, 'image': 'closed-frame' if 12 <= index < 21 else 'open-frame'} for index in range(60)]
    record('tid/warmup', {'tid': True, 'frames': warm + [row for row in munchlax if row['timestamp_ns'] > 1_000_000_000]})
    for start, hint in [(1500, None), (1500, 1500), (1500, 40000)]:
        previous = {'current_advances': 1000, 'seed_text': '旧Seed', 'expected_advances_hint': hint}
        record(f'reidentify/{start}-{hint}', {'previous': previous, 'frames': movie(observations(words, 7, start=start))})
    record('reidentify/noisy', {'previous': {'current_advances': 1000, 'expected_advances_hint': 1500}, 'blink': {'noisy': True, 'timelineNpc': 2, 'pokemonNpc': 0, 'timeDelay': .8, 'advanceDelay': 41, 'advanceDelay2': 48},
        'frames': movie(observations(words, 20, start=1500))})
    record('reidentify/after-exit', {'previous': {'after_exit_reseed': True}, 'config': {'exitBlink': {**base, 'timeDelay': .8}}, 'frames': movie(observations(words, 20, start=1500))})
    record('reidentify/exit-scene', {'previous': {'expected_advances_hint': 40000}, 'exit_scene': True,
        'frames': movie(observations(words, 20, start=1500))})
    for frame_index in [0, 3, 300]:
        record('cancel/frame-' + str(frame_index), {'cancel_frame': frame_index})
    for stage in ['start', 'capturing', 'solving']:
        record('cancel/stage-' + stage, {'cancel_stage': stage})
    for image in ['tiny', 'blank', 'large']:
        record('error/eye-' + image, {'blink': {'eye': base64.b64encode((ROOT / 'tests/fixtures/blink' / (image+'.png')).read_bytes()).decode()}})
    record('error/roi', {'blink': {'roi': {'x': -1, 'y': 0, 'width': 16, 'height': 12}}})
    record('error/size', {'frames': [*player[:2], {**player[2], 'image': 'screen'}]})
    record('error/gap', {'frames': [player[0], {**player[1], 'timestamp_ns': 1_000_000_000}]})
    record('error/reader', {'frames': [{**player[0], 'error': 'Video source stopped or frame is stale'}]})
    record('error/no-frames', {'frames': []})
    record('error/interrupted', {'frames': player[:10]})

document = {'reference_revision': REVISION, 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} captures; {DESTINATION.stat().st_size} bytes')
