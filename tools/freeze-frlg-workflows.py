"""Replay complete generated entries using the frozen host and virtual devices.

Only input configuration, camera observations, the device transport and TIME's
clock are controlled. No ECS function body or FRLG callback is replaced. The
previous generator fixture supplies old-produced project bytes; C++ never
contributes an expected value. This is an offline flow contract, not hardware QA.
"""
from dataclasses import fields, is_dataclass
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/frlg-workflows-reference.zip'
blobs, cases = {}, []


def blob(data):
    key = hashlib.sha256(data).hexdigest()
    blobs[key] = data
    return key


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':'))


with tempfile.TemporaryDirectory(prefix='frlg-workflows-oracle-') as temporary:
    frozen = Path(temporary)
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION,
        'runtime/python', 'runtime/clients', 'tests/frlg_menu_model.py'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner'), str(frozen / 'tests')]
    import script_host as host
    from easycon.native.engine import EasyConScriptEngine
    from easycon.native.errors import ScriptCancelled
    from frlg_menu_model import StartMenu

    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as generators:
        reference = json.loads(generators.read('reference.json'))
        assert reference['reference_revision'] == REVISION

        def record(identifier, project_id, *, overrides=None, shiny=True, ocr='Wild GOLBAT appeared!',
                   fault=None, menu=None, healthy_home=False, specimen=None, require_log=None):
            project = next(row for row in reference['cases'] if row['id'] == project_id)
            directory = frozen / 'generated' / str(len(cases))
            inputs = {}
            for name, key in project['files'].items():
                if not (name.endswith('.ecs') or name.endswith('.json')):
                    continue
                data = generators.read('blobs/' + key)
                if name == 'main.ecs':
                    text = data.decode('utf-8-sig').replace('\r\n', '\n')
                    for variable, value in (overrides or {}).items():
                        # Change only the first (configuration) assignment.
                        pattern = r'(?m)^\$' + re.escape(variable) + r'\s*=.*$'
                        text, count = re.subn(pattern, lambda _match: '$' + variable + ' = ' + canonical(value), text, count=1)
                        assert count == 1, variable
                    data = text.encode('utf-8')
                target = directory / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(data)
                inputs[name] = blob(data)

            text = (directory / 'main.ecs').read_text(encoding='utf-8-sig')
            program = EasyConScriptEngine().compile(text, source='main.ecs', script_dir=directory)
            events, observations = [], []
            digest, trace_count, clock_ms, request_count = hashlib.sha256(), 0, 0, 0
            last_point = None
            pad = StartMenu(**menu) if menu else None
            source_lines = {unit.source: unit.text.splitlines() for unit in (*program.ast.libraries, program.ast.main)}
            fault_fired = False

            def normalize(value):
                if is_dataclass(value):
                    return {'node': type(value).__name__, **{f.name: normalize(getattr(value, f.name))
                        for f in fields(value) if f.name != 'started_at'}}
                if isinstance(value, str):
                    return value.replace(str(directory), '<root>')
                if isinstance(value, (list, tuple)):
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
                nonlocal trace_count, last_point, fault_fired, pad
                last_point = point
                trace_count += 1
                if trace_count > 250000:
                    raise RuntimeError('Replay exceeded its independent trace bound')
                digest.update((canonical(normalize(point)) + '\n').encode())
                if menu and source_lines[point.location.source][point.location.line - 1].strip() == '$游戏设置已修改 = 0':
                    pad = StartMenu(**menu)
                if fault and not fault_fired:
                    line = source_lines[point.location.source][point.location.line - 1].strip()
                    source_name = point.location.source.replace(str(directory) + '\\', '').replace('\\', '/')
                    if fault.get('source_text') == line and (not fault.get('action') or point.action.startswith(fault['action'])) \
                            and (not fault.get('source') or fault['source'] == source_name):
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
                    for action in params['actions']:
                        if action['kind'] == 'wait':
                            clock_ms += action['duration_ms']
                        elif pad and action['kind'] == 'button' and action['down']:
                            pad.click_buttons(action['key'], 0)
                        elif pad and action['kind'] == 'stick':
                            pad.set_stick(action['side'], action['x'], action['y'])
                return {}

            def score(name):
                line = source_lines[last_point.location.source][last_point.location.line - 1].strip()
                digit = re.fullmatch(r'(LV|HP|ATK|DEF|SPA|SPD|SPE)_(百位|十位|个位)_([0-9]|空)', name)
                if specimen and name in ('出闪', '公图标', '母图标'):
                    result = 100 if name == '母图标' else 0
                elif specimen and digit:
                    field, place, value = digit.groups()
                    wanted = str(specimen[field]).zfill(3)[{'百位': 0, '十位': 1, '个位': 2}[place]]
                    result = 100 if value == wanted else 0
                elif healthy_home and line.startswith(('$HOME_BUFFER恢复普通 =', '$HOME_BUFFER恢复窗口 =')):
                    result = 0
                elif re.match(r'^\d{3}_', name):
                    result = (100 if shiny else 0) if name.endswith('_闪') else (90 if shiny else 100)
                elif re.match(r'^晃[0-3]下$', name) or name in ('某一方死了', '野生逃跑', '时差检测',
                        '正在关闭', '正在关闭_暗', '错误退出', '错误退出_NS2'):
                    result = 0
                elif pad and (name.startswith('快捷第') or name in ('TEXT_SPEED_FAST', 'BATTLE_SCENE_OFF', 'SOUND_MONO', 'BUTTON_MODE_HELP')):
                    result = pad.score(name)
                else:
                    result = 100
                observations.append({'kind': 'label', 'name': name, 'value': result})
                events.append({'observation': len(observations) - 1})
                return result

            def read_ocr(*args):
                result = 'HARDY nature.' if specimen and tuple(args[:4]) == (215, 762, 574, 81) else ocr
                observations.append({'kind': 'ocr', 'args': args, 'value': result})
                events.append({'observation': len(observations) - 1})
                return result

            class ReplayProgram:
                # The already separately tested ScriptVideo boundary is supplied
                # by fixed observations here; all production host bindings run.
                requires_video = False

                def __getattr__(self, key):
                    return getattr(program, key)

                def run(self, **options):
                    existing_trace = options['trace']
                    def traced(point):
                        observe(point)
                        existing_trace(point)
                    options['trace'] = traced
                    options['external_getters'] = {name: lambda name=name: score(name) for name in program.external_labels}
                    options['extern_functions']['OCR'] = read_ocr
                    return program.run(**options)

            host.cancelled.clear()
            config = {'text': text, 'name': 'main.ecs', 'scriptDir': str(directory),
                      'rootDirectory': str(directory), 'ecsLogMode': 'full'}
            with patch.object(host, 'emit', emit), patch.object(host, 'request', request), \
                    patch('easycon.native.runtime.time.monotonic_ns', now):
                host.run(config, ReplayProgram())
            expected = {'events': events, 'trace_sha256': digest.hexdigest(), 'trace_count': trace_count,
                        'clock_ms': clock_ms, 'request_count': request_count, 'fault_fired': fault_fired}
            print(identifier, trace_count, 'trace,', len(observations), 'observations,', events[-1], flush=True)
            if events[-1].get('status') == 'failed':
                print('last logs', [e.get('message') for e in events if e.get('event') == 'script.log'][-10:], flush=True)
            assert trace_count <= 250000, identifier
            if require_log:
                assert any(require_log in event.get('message', '') for event in events), (identifier, require_log)
            cases.append({'id': identifier, 'project': project_id, 'files': inputs, 'fault': fault,
                          'observations': normalize(observations), 'expected': expected})

        for entry in ('formal', 'timeline'):
            record('wild-shiny/' + entry, 'wild/' + entry,
                   overrides={'第0轮游戏设置检查': 0, '调试日志输出': 0})
            for name, options in [
                ('home-normal-shiny', {}),
                ('menu-shiny', {'menu': {'starter': False, 'shortcut': 1}}),
                ('non-target-shiny', {'ocr': 'Wild ZUBAT appeared!'}),
                ('capture-normal', {'shiny': False}),
                ('capture-shiny', {'overrides': {'出闪后继续抓捕': 1}}),
                ('cancel-encounter', {'fault': {'kind': 'cancel', 'source_text': 'WAIT 10000', 'action': '等待'}}),
                ('controller-disconnect', {'fault': {'kind': 'error', 'request': 30, 'message': '模拟控制器已断开'}}),
                ('controller-timeout', {'fault': {'kind': 'error', 'request': 35, 'message': '控制器序列执行超时'}}),
            ]:
                options = dict(options)
                overrides = {'第0轮游戏设置检查': int('menu' in options), '调试日志输出': 0, **options.pop('overrides', {})}
                record(name + '/' + entry, 'wild/' + entry, overrides=overrides, healthy_home=True, **options)
            # Stats independently follow the recorded Golbat IVs/nature/level in
            # frlg-golbat-plan.json: HP floor((2*75+30)*46/100)+46+10=138,
            # other stats floor((2*base+IV)*46/100)+5 for neutral Hardy nature.
            record('capture-reverse-exact/' + entry, 'wild/' + entry, healthy_home=True, shiny=False,
                   overrides={'第0轮游戏设置检查': 0, '调试日志输出': 0, 'Seed预校准索引_NS1': 0,
                              'Seed容差': 0, '最小TV消耗帧': 25295, '最大TV消耗帧': 25297},
                   specimen={'LV': 46, 'HP': 138, 'ATK': 91, 'DEF': 83, 'SPA': 79, 'SPD': 88, 'SPE': 101},
                   require_log='已命中目标，脚本停止')
            record('cancel-inside-encounter/' + entry, 'wild/' + entry, healthy_home=True,
                   overrides={'第0轮游戏设置检查': 0, '调试日志输出': 0},
                   fault={'kind': 'cancel', 'source_text': 'WAIT 10000', 'action': '等待', 'source': 'lib/17_获取_野生目标.ecs'})
            record('starter-shiny/' + entry, 'starter/' + entry, healthy_home=True,
                   overrides={'第0轮游戏设置检查': 0, '调试日志输出': 0}, require_log='已识别到出闪，脚本停止')
            record('static-shiny/' + entry, 'static/' + entry, healthy_home=True,
                   overrides={'第0轮游戏设置检查': 0, '调试日志输出': 0}, ocr='Wild MEWTWO appeared!', require_log='已识别到闪光个体')

result = {'schema': 'frlg-workflows-reference/v1', 'reference_revision': REVISION,
          'clock': 'TIME reads advance 1ms; controller sequence waits advance their exact requested duration',
          'scope': 'Complete old-generated ECS entries and old host bindings; simulated camera/device/clock, no hardware claim',
          'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
        by_id = {row['id']: row for row in cases}
        for row in old['cases']:
            assert by_id.get(row['id']) == row, 'Existing frozen workflow changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    for name, data in [('reference.json', canonical(result).encode()), *[('blobs/' + key, data) for key, data in sorted(blobs.items())]]:
        entry = zipfile.ZipInfo(name, (2026, 10, 13, 0, 0, 0))
        entry.compress_type = zipfile.ZIP_DEFLATED
        output.writestr(entry, data)
print(f'Frozen {len(cases)} complete workflows; {DESTINATION.stat().st_size} bytes')
