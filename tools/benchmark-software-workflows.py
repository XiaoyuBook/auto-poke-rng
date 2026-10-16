"""Development-only frozen Python adapters for benchmark-software-workflows.cjs.

Replay boundaries match freeze-frlg-workflows.py and freeze-bdsp-starter.py:
real business functions, recorded observations, virtual device time. Never
imported by the application. Reference source is supplied from git archive.
"""
from dataclasses import fields, is_dataclass
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import sys
from unittest.mock import patch

mode, frozen = sys.argv[1], Path(sys.argv[2])
sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]


def encode(value):
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) > 9007199254740991:
        return {'integer': str(value)}
    if isinstance(value, (list, tuple)):
        return [encode(item) for item in value]
    if isinstance(value, dict):
        return {key: encode(item) for key, item in value.items()}
    return value


def sessions(method, data):
    if method == 'script.bingo':
        logs, updates, results = [], [], []
        options = dict(emit=logs.append)
        if data['structured']:
            options['update'] = lambda value: updates.append(copy.deepcopy(value))
        session = BingoSession(**options)
        ignored = ('emit', 'update')
    else:
        session = CalibrationVoteSession(seed_runtime=SeedTableRuntime.from_project(Path(data['root'])) if data['root'] else None)
        if data.get('loadAllTables'):
            # Match the native diagnostic endpoint's five-table construction,
            # separately from the original Seed-only callback oracle.
            project = Path(data['root'])
            bound = session.seed_runtime.extern_functions()
            for runtime in (DataRuntime, CatalogRuntime, TextRuntime, WildDataRuntime):
                bound.update(runtime.from_project(project).extern_functions())
        results, ignored = [], ('seed_runtime', 'emit')
    callbacks = session.extern_functions()
    for operation in data['calls']:
        try:
            results.append({'result': callbacks[operation['name']](*operation['args'])})
        except Exception as error:
            results.append({'error': {'type': type(error).__name__, 'message': str(error)}})
    state = {key: value for key, value in session.__dict__.items() if key not in ignored}
    return dict(results=results, logs=logs, updates=updates, state=state) if method == 'script.bingo' else dict(calls=results, state=state)


def starter(_method, data):
    # The same wrapper as the frozen oracle, including complete clock/RNG state.
    events, scripts, reads, timings, cursors, instances = [], [], [], [], [], []
    class Clock(starter_reference.Clock):
        def sleep(self, seconds):
            events.append(['sleep', seconds, self.now])
            super().sleep(seconds)
    class Flow(starter_original.StarterFlow):
        def __init__(self, *args, **kwargs):
            for name in ['progress', 'observe_dialog']:
                previous = kwargs[name]
                def wrapped(*values, name=name, previous=previous):
                    events.append([name, *values, kwargs['monotonic']()])
                    return previous(*values)
                kwargs[name] = wrapped
            super().__init__(*args, **kwargs)
            instances.append(self)
    with patch.object(starter_reference, 'Clock', Clock), patch.object(starter_reference, 'StarterFlow', Flow):
        try:
            result = starter_reference.run_flow(**{key: value for key, value in data.items() if key != 'method'},
                script_log=scripts, ocr_reads=reads, timing_log=timings, cursor_log=cursors)[0]
            output = {'result': result}
        except Exception as error:
            output = {'error': {'type': type(error).__name__, 'message': str(error)}}
    state = None
    if instances:
        instance = instances[0]
        tracker, timeline = instance.tracker, instance.tracker.timeline
        state = {name: getattr(instance, name) for name in ['delay', 'species', 'anchor', 'select_at', 'next_dialog_at', 'last_press_at', 'last_completed_at', 'last_hold_ms', 'started_at']}
        state['tracker'] = {name: getattr(tracker, name) for name in ['advances', 'next_at', 'pending', 'countdown', 'countdown_zero_at']}
        state['tracker']['words'] = tracker.rng.get_state()
        state['tracker']['timeline'] = None if timeline is None else {name: getattr(timeline, name) for name in ['advances', 'starts_at', 'started', 'queue', 'delay2_count', 'delay2_zero_at', 'delay2_at']}
    output.update(events=events, scripts=scripts, reads=reads, timings=timings, cursors=cursors, state=state)
    return automation_host.serialize(output)


def workflow(directory, row):
    import script_host as host
    from easycon.native.engine import EasyConScriptEngine
    from easycon.native.errors import ScriptCancelled
    text = (directory / 'main.ecs').read_text(encoding='utf-8-sig')
    program = EasyConScriptEngine().compile(text, source='main.ecs', script_dir=directory)
    source_lines = {unit.source: unit.text.splitlines() for unit in (*program.ast.libraries, program.ast.main)}
    events, digest = [], hashlib.sha256()
    trace_count = clock_ms = request_count = observation = 0
    fault_fired, fault = False, row.get('fault')
    def normalize(value):
        if is_dataclass(value):
            return {'node': type(value).__name__, **{f.name: normalize(getattr(value, f.name)) for f in fields(value) if f.name != 'started_at'}}
        if isinstance(value, str):
            return value.replace(str(directory), '<root>')
        if isinstance(value, (tuple, list)):
            return [normalize(item) for item in value]
        if isinstance(value, dict):
            return {key: normalize(item) for key, item in value.items()}
        return value
    def emit(event):
        if event.get('event') != 'script.progress':
            events.append(normalize(event))
    def now():
        nonlocal clock_ms
        clock_ms += 1
        return clock_ms * 1_000_000
    def observe(point):
        nonlocal trace_count, fault_fired
        trace_count += 1
        assert trace_count <= 250000, 'Replay trace bound'
        # This existing oracle digest verifies the entire execution trace.
        digest.update((json.dumps(normalize(point), ensure_ascii=False, sort_keys=True, separators=(',', ':')) + '\n').encode())
        if fault and not fault_fired:
            line = source_lines[point.location.source][point.location.line - 1].strip()
            source_name = point.location.source.replace(str(directory) + '\\', '').replace('\\', '/')
            if fault.get('source_text') == line and (not fault.get('action') or point.action.startswith(fault['action'])) and (not fault.get('source') or fault['source'] == source_name):
                fault_fired = True
                if fault['kind'] == 'cancel':
                    host.cancelled.set()
                else:
                    raise RuntimeError(fault['message'])
    def request(method, params):
        nonlocal clock_ms, request_count, fault_fired
        request_count += 1
        events.append({'request': method, 'params': params})
        if fault and fault.get('request') == request_count:
            fault_fired = True
            if fault['kind'] == 'cancel':
                host.cancelled.set()
                raise ScriptCancelled('脚本已取消')
            raise RuntimeError(fault['message'])
        if method == 'controller.sequence':
            clock_ms += sum(action['duration_ms'] for action in params['actions'] if action['kind'] == 'wait')
        return {}
    def camera(kind, name, args):
        nonlocal observation
        sample = row['observations'][observation]
        assert sample['kind'] == kind
        assert sample['name'] == name if kind == 'label' else sample['args'] == list(args)
        events.append({'observation': observation})
        observation += 1
        return sample['value']
    class ReplayProgram:
        requires_video = False
        def __getattr__(self, name):
            return getattr(program, name)
        def run(self, **options):
            existing_trace = options['trace']
            def traced(point):
                observe(point)
                existing_trace(point)
            options['trace'] = traced
            options['external_getters'] = {name: lambda name=name: camera('label', name, ()) for name in program.external_labels}
            options['extern_functions']['OCR'] = lambda *args: camera('ocr', 'OCR', args)
            return program.run(**options)
    host.cancelled.clear()
    with patch.object(host, 'emit', emit), patch.object(host, 'request', request), patch('easycon.native.runtime.time.monotonic_ns', now):
        host.run(dict(text=text, name='main.ecs', scriptDir=str(directory), rootDirectory=str(directory), ecsLogMode='full'), ReplayProgram())
    assert observation == len(row['observations'])
    return dict(events=events, trace_sha256=digest.hexdigest(), trace_count=trace_count, clock_ms=clock_ms, request_count=request_count, fault_fired=fault_fired)


if mode == 'workflow':
    print(json.dumps(workflow(Path(sys.argv[3]), json.loads(Path(sys.argv[4]).read_bytes())), ensure_ascii=False))
else:
    if mode == 'sessions':
        from frlg_planner.automation.frlg_bingo_runtime import BingoSession
        from frlg_planner.automation.frlg_vote_runtime import CalibrationVoteSession
        from frlg_planner.automation.seed_table_runtime import SeedTableRuntime
        from frlg_planner.automation.frlg_data_runtime import DataRuntime
        from frlg_planner.automation.frlg_catalog_runtime import CatalogRuntime
        from frlg_planner.automation.frlg_text_runtime import TextRuntime
        from frlg_planner.automation.frlg_wild_data_runtime import WildDataRuntime
        execute = sessions
    elif mode == 'starter':
        import automation_host
        from auto_bdsp_rng.automation.auto_rng import starter_flow as starter_original
        spec = importlib.util.spec_from_file_location('frozen_starter_tests', frozen / 'tests/automation/test_starter_flow.py')
        starter_reference = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(starter_reference)
        execute = starter
    else:
        raise ValueError(mode)
    print(json.dumps({'event': 'runtime.ready'}), flush=True)
    for line in sys.stdin:
        message = json.loads(line)
        try:
            response = dict(id=message['id'], ok=True, result=encode(execute(message['method'], message['params'])))
        except Exception as error:
            response = dict(id=message['id'], ok=False, error=dict(message=str(error)))
        print(json.dumps(response, ensure_ascii=False, separators=(',', ':')), flush=True)
