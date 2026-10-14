"""Run the frozen starter helper; --main-timing records main's verified timing fix."""
import argparse
import base64
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--main-timing', action='store_true', help='Record the independent main-branch oracle without replacing the migration baseline')
options = parser.parse_args()
REVISION = 'f664079eb145504bde8f0f0e679fe6a511f1c5e7' if options.main_timing else '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / ('tests/fixtures/bdsp-starter-main-reference.zip' if options.main_timing else 'tests/fixtures/bdsp-starter-reference.zip')
cases = []
with tempfile.TemporaryDirectory(prefix='bdsp-starter-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python',
        'third_party/Project_Xs', 'tests/automation/test_starter_flow.py'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host
    from auto_bdsp_rng.automation.auto_rng import starter_flow as original
    spec = importlib.util.spec_from_file_location('frozen_starter_tests', Path(temporary) / 'tests/automation/test_starter_flow.py')
    reference = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(reference)

    def flow(identifier, inputs):
        events, scripts, reads, timings, cursors = [], [], [], [], []
        instances = []
        class Clock(reference.Clock):
            def sleep(self, seconds):
                events.append(['sleep', seconds, self.now])
                super().sleep(seconds)
        class Flow(original.StarterFlow):
            def __init__(self, *args, **kwargs):
                for name in ['progress', 'observe_dialog']:
                    previous = kwargs[name]
                    def wrapped(*values, name=name, previous=previous):
                        events.append([name, *values, kwargs['monotonic']()])
                        return previous(*values)
                    kwargs[name] = wrapped
                super().__init__(*args, **kwargs)
                instances.append(self)
        previous_clock, previous_flow = reference.Clock, reference.StarterFlow
        reference.Clock, reference.StarterFlow = Clock, Flow
        try:
            try:
                result = reference.run_flow(**inputs, script_log=scripts, ocr_reads=reads, timing_log=timings, cursor_log=cursors)[0]
                output = {'result': result}
            except Exception as error:
                output = {'error': {'type': type(error).__name__, 'message': str(error)}}
            if instances:
                instance = instances[0]
                tracker = instance.tracker
                timeline = tracker.timeline
                state = {name: getattr(instance, name) for name in ['delay', 'species', 'anchor', 'select_at', 'next_dialog_at', 'last_press_at', 'last_completed_at', 'last_hold_ms', 'started_at']}
                state['tracker'] = {name: getattr(tracker, name) for name in ['advances', 'next_at', 'pending', 'countdown', 'countdown_zero_at']}
                state['tracker']['words'] = tracker.rng.get_state()
                state['tracker']['timeline'] = None if timeline is None else {name: getattr(timeline, name) for name in ['advances', 'starts_at', 'started', 'queue', 'delay2_count', 'delay2_zero_at', 'delay2_at']}
            else:
                state = None
            output.update(events=events, scripts=scripts, reads=reads, timings=timings, cursors=cursors, state=state)
            cases.append({'id': identifier, 'input': {'method': 'flow', **inputs}, 'expected': host.serialize(output)})
        finally:
            reference.Clock, reference.StarterFlow = previous_clock, previous_flow

    for species in [387,390,393]:
        for delay in [0,1,40,77]:
            flow(f'normal/{species}/{delay}', {'species': species, 'delay': delay})
            assert 'result' in cases[-1]['expected']
    for name, inputs in [
        ('missing-second', {'missing_second': True}), ('missing-balls', {'missing_balls': True}),
        ('dropped-press', {'dropped_press': 3}), ('stop-dialogue', {'stop_at': 6.5}),
        ('stop-countdown', {'stop_at': 105}), ('late-first', {'late_zero': 'first'}),
        ('late-second', {'late_zero': 'second'}), ('stall-dialogue', {'stall_dialogue': True}),
        ('cursor-late', {'cursor_seconds': 300}), ('cursor-exact', {'cursor_seconds': 0, 'cursor_finish_at_trigger': True}),
        ('cursor-stop', {'stop_in_cursor': True}), ('cursor-error', {'cursor_failure': True}),
        ('cursor-not-dispatched', {'stall_before_cursor': True}), ('cursor-slow', {'cursor_seconds': 2.25}),
        ('bad-species', {'species': 492}), ('negative-delay', {'delay': -1}), ('delay-end', {'delay': 78}),
    ]:
        flow('flow/' + name, inputs)
    texts = ['怎么回事？刚才那两人……', '久司：怎么回事？\n刚才那两人……',
             '就是想還也不知道對方是誰啊，雖然有聽到叫博士……', '好像是博士', '搞什麼啊！', '要選哪一隻？',
             '……', '....', '１２٣_²Ⅲ中文🙂\u200b\u3000', None, True, 12.5]
    for index, text in enumerate(texts):
        normalized = original.normalize_dialog(text)
        cases.append({'id': 'text/' + str(index), 'input': {'method': 'text', 'text': text}, 'expected': {
            'normalized': normalized, 'start': original.is_start_dialog(normalized), 'doctor': original.is_doctor_dialog(normalized),
            'second': original.is_second_dialog(normalized), 'ball': original.is_ball_dialog(normalized)}})
    import cv2
    import numpy as np
    for index, (height,width,rectangles) in enumerate([
        (720,1280,[]), (720,1280,[(160,500,960,100)]), (360,640,[(10,240,620,50)]),
        (1080,1920,[(100,760,1700,100),(200,920,1500,70)]),
        (720,1280,[(0,475,1280,145)]), (720,1280,[(0,500,639,80)]),
        (100,160,[(0,67,160,20)]), (1,1,[]), (720,1280,[(0,490,1280,80),(0,590,1280,80)])]):
        image = np.zeros((height,width,3),dtype=np.uint8)
        for x,y,w,h in rectangles:
            image[y:y+h,x:x+w] = (240,240,240)
        output = original.crop_starter_dialog(image)
        ok, png = cv2.imencode('.png',image); assert ok
        cases.append({'id': 'crop/' + str(index), 'input': {'method': 'crop', 'image': base64.b64encode(png).decode()},
            'expected': None if output is None else {'shape': list(output.shape), 'pixels': base64.b64encode(output.tobytes()).decode()}})

document = {'reference_revision': REVISION, 'comparison': 'Exact frozen helper outputs, clock values, all sleeps, presses, RNG states and image pixels.', 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} starter cases; {DESTINATION.stat().st_size} bytes')
