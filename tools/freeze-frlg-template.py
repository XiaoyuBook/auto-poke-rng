"""Freeze main-template configuration from the original production generator.

Reuse its rendered Japanese ECS helper and literal trust-gate patches as data.
The native implementation never loads the archived Python source.
"""
import ast
from dataclasses import asdict
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
blobs, cases = {}, []


def freeze(path, value):
    if path.exists():
        assert path.read_bytes() == value, 'Refusing changed expectations: ' + str(path)
    else:
        path.write_bytes(value)


def blob(value):
    raw = value.encode('utf-8')
    key = hashlib.sha256(raw).hexdigest()
    blobs[key] = raw
    return key


with tempfile.TemporaryDirectory(prefix='frlg-template-reference-') as temporary:
    root = Path(temporary)
    os.environ['AUTO_POKE_FRLG_DATA'] = str(root / 'isolated-user-data')
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(root)
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation import easycon118 as g, calibration_trust_gates as trust
    from automation.planner import AutoSearchRequest, RunPlan
    from automation.support import RouteSupport, RouteSupportLevel
    from rng.tenlines_utils import GameSettings, InitialSeedResult, IVs, SearcherResult
    from frlg_execution import execution_options

    # Extract only the literal ECS operands of the audited replacement calls.
    tree = ast.parse(Path(trust.__file__).read_text(encoding='utf-8'))
    function = next(n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name == 'apply_calibration_trust_gates_text')
    local = {}
    patches = []
    for statement in function.body:
        if not isinstance(statement, ast.Assign):
            continue
        value = statement.value
        if isinstance(value, ast.Call) and isinstance(value.func, ast.Name) and value.func.id == '_replace_once':
            operands = []
            for item in value.args[1:]:
                operands.append(local[item.id] if isinstance(item, ast.Name) else ast.literal_eval(item))
            patches.append(operands)
        elif len(statement.targets) == 1 and isinstance(statement.targets[0], ast.Name):
            try:
                local[statement.targets[0].id] = ast.literal_eval(value)
            except (TypeError, ValueError):
                pass
    assert len(patches) == 11, len(patches)
    resources = {'reference_revision': REVISION, 'japanese_helper': g._render_japanese_starter_ocr_helper(),
                 'trust_gate_patches': patches,
                 'option_order': list(g.EasyCon118Options.__dataclass_fields__)}
    encoded = (json.dumps(resources, ensure_ascii=False, indent=2)+'\n').encode()
    freeze(ROOT / 'runtime/assets/frlg/generator-template.json', encoded)
    freeze(ROOT / 'runtime/assets/frlg/generator-template-manifest.json', (json.dumps({
        'reference_revision': REVISION,
        'files': {'generator-template.json': {'sha256': hashlib.sha256(encoded).hexdigest(), 'bytes': len(encoded)}},
    }, ensure_ascii=False, indent=2)+'\n').encode())

    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as fixture:
        original = json.loads(fixture.read('reference.json'))
        for row in original['cases']:
            value = row['plan']
            plan = RunPlan(AutoSearchRequest(**value['request']),
                SearcherResult(**{**value['target'], 'ivs': IVs(**value['target']['ivs'])}),
                InitialSeedResult(**{**value['initial_seed'], 'settings': GameSettings(**value['initial_seed']['settings'])}),
                value['selection']['iv_total'], RouteSupport(**{**value['route_support'], 'level': RouteSupportLevel(value['route_support']['level'])}),
                tuple(value['warnings']))
            entry = row['options'].get('entry', 'formal')
            name = g.STANDARD_TEMPLATE_NAME if entry == 'formal' else g.EGG_TEMPLATE_NAME
            source = fixture.read('blobs/' + original['source'][name]).decode('utf-8').replace('\r\n', '\n')
            if row['source_edit']:
                edit = row['source_edit']
                assert edit['path'] == name and edit['old'] in source
                source = source.replace(edit['old'], edit['new'], 1)
            store = root / (str(len(cases)) + '.json')
            if row['store'] is not None:
                store.write_text(json.dumps(row['store'], ensure_ascii=False), encoding='utf-8')
            case = {key: row[key] for key in ('id', 'plan', 'options', 'store')}
            case['source'] = blob(source)
            try:
                options = execution_options(row['options'], plan)
                if entry not in ('formal', 'timeline'):
                    raise ValueError('未知火叶脚本入口')
                options, config = g._load_plan_precalibration(plan, options, name, store)
                text = g.configure_template_text(source, plan, options)
                text = g._apply_shortcut_registration_main_text(text, g._shortcut_registration_main_helper_text(name))
                if entry == 'formal':
                    text = g._apply_standard_home_buffer_runtime_override_text(text, g.STANDARD_HOME_BUFFER_OVERRIDE_PATH.read_text(encoding='utf-8'))
                else:
                    text = g._apply_egg_home_buffer_runtime_override_text(text, g.EGG_HOME_BUFFER_OVERRIDE_PATH.read_text(encoding='utf-8'))
                text = g._apply_home_buffer_adaptive_classifier_text(text, g.HOME_BUFFER_ADAPTIVE_CLASSIFIER_PATH.read_text(encoding='utf-8'), options.home_buffer_adaptive_threshold)
                text = g._apply_seed_hold_observation_window_text(text)
                text = g.apply_calibration_trust_gates_text(text)
                if options.japanese_starter:
                    text = g._apply_japanese_starter_runtime_text(text)
                if config['enabled']:
                    text = g._apply_regular_precalibration_runtime_text(text, options, config)
                text = g._apply_blackout_r_nx2_early_press_text(text)
                text = g._apply_wild_pid_retry_limit_text(text)
                config['source_path'] = '<STORE>'
                case.update(text=blob(text), effective_options=asdict(options), precalibration=config)
            except Exception as error:
                case['error'] = {'type': type(error).__name__, 'message': str(error)}
            assert ('error' in case) == ('error' in row), (row['id'], case.get('error'))
            cases.append(case)

packed = io.BytesIO()
with zipfile.ZipFile(packed, 'w', compression=zipfile.ZIP_DEFLATED) as output:
    for name, data in [('reference.json', json.dumps({'reference_revision': REVISION, 'cases': cases}, ensure_ascii=False, indent=2).encode()),
                       *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
        info = zipfile.ZipInfo(name, date_time=(2026, 10, 13, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        output.writestr(info, data)
freeze(ROOT / 'tests/fixtures/frlg-template-reference.zip', packed.getvalue())
print(f'Frozen {len(cases)} template configurations, {len(patches)} trust-gate text pairs')
