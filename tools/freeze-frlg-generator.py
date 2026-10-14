"""Freeze the production project generator from the migration's original Git object.

The archived package supplies all 33 real ECS files and representative unchanged
IL resources. Every generated file is compared; JSON uses structural equality,
other files retain exact bytes (including Windows line endings). Only private
absolute paths are normalized. No native code contributes expected results.
"""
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
LOCAL_FIXES = '--local-frlg-fixes' in sys.argv
if LOCAL_FIXES:
    REVISION = '7aa8bc6b61213a09cbb5c4264aa6b3082ddf9c70'
PACKAGE = ROOT.parent / 'auto-poke-rng-scripts/packages/frlg-automation/0.0.2.zip'
DESTINATION = ROOT / 'tests/fixtures/frlg-generator-reference.zip'
if LOCAL_FIXES:
    DESTINATION = ROOT / 'tests/fixtures/frlg-generator-local-fixes-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
blobs, cases, inputs = {}, [], {}


def blob(data):
    key = hashlib.sha256(data).hexdigest()
    blobs[key] = data
    return key


with tempfile.TemporaryDirectory(prefix='frlg-generator-oracle-') as temporary:
    root = Path(temporary)
    os.environ['AUTO_POKE_FRLG_DATA'] = str(root / 'isolated-user-data')
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(root)
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation.planner import AutoSearchRequest, search_best_plan
    from automation.precalibration import PrecalibrationContext, context_key
    from rng.tenlines import load_frlg_seed_data, get_contiguous_seed_list
    from frlg_execution import prepare

    source = root / '正式 中文源'
    with zipfile.ZipFile(PACKAGE) as package:
        names = [name for name in package.namelist() if name.startswith('files/') and
                 (name.endswith('.ecs') or (name.startswith('files/lib/') and not name.endswith('/')))]
        labels = sorted(name for name in package.namelist() if name.startswith('files/ImgLabel/') and name.endswith('.IL'))
        for name in names + labels[:2]:
            relative = name.removeprefix('files/')
            data = package.read(name)
            path = source / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            inputs[relative] = blob(data)
    # The optional resource directory must survive independently of source paths.
    resource = source / 'Tessdata/兼容 资源.txt'
    resource.parent.mkdir()
    resource.write_bytes('现有用户资源\n'.encode())
    inputs['Tessdata/兼容 资源.txt'] = blob(resource.read_bytes())
    request = json.loads((ROOT / 'tests/fixtures/frlg-golbat-plan.json').read_bytes())['request']
    request.update(direct_mode=True, direct_seed='7422', direct_advances=25296)
    wild = search_best_plan(AutoSearchRequest(**request)).plan
    assert wild is not None
    plans = {'wild': wild}
    for key, game, species, category in [('wild-lg', 'lg_nx2', 'Golbat', 'Grass'),
                                       ('starter', 'fr_nx2', 'Bulbasaur', 'Starter'),
                                       ('starter-jpn', 'fr_jpn_nx', 'Bulbasaur', 'Starter'),
                                       ('starter-jpn-lg', 'lg_jpn_nx2', 'Charmander', 'Starter'),
                                       ('static', 'fr_nx', 'Mewtwo', 'Legend')]:
        modified = dict(request, game=game, pokemon=species, category=category)
        available = get_contiguous_seed_list(load_frlg_seed_data(game), 'mono_h_a', game, 'none')
        modified['direct_seed'] = f"{available[min(20, len(available) - 1)]['initial_seed']:04X}"
        if category != 'Grass':
            modified.update(method='Static 1', location='')
        plan = search_best_plan(AutoSearchRequest(**modified)).plan
        assert plan is not None, key
        plans[key] = plan

    def record(identifier, plan_name='wild', options=None, store=None, source_edit=None, expect_error=False):
        plan = plans[plan_name]
        directory = root / 'cases' / str(len(cases))
        directory.mkdir(parents=True)
        output, calibration = directory / '生成 项目', directory / '校准.json'
        if store is not None:
            calibration.write_text(json.dumps(store, ensure_ascii=False), encoding='utf-8')
        saved = None
        if source_edit:
            path = source / source_edit['path']
            saved = path.read_bytes()
            text = saved.decode('utf-8-sig').replace('\r\n', '\n')
            assert source_edit['old'] in text
            path.write_text(text.replace(source_edit['old'], source_edit['new'], 1), encoding='utf-8')
        replacements = [(str(source), '<SOURCE>'), (str(output), '<OUTPUT>'), (str(calibration), '<STORE>'), (str(root), '<REFERENCE>')]
        def normalized(value):
            if isinstance(value, str):
                for before, after in replacements:
                    value = value.replace(before, after)
                return value
            if isinstance(value, list):
                return [normalized(item) for item in value]
            if isinstance(value, dict):
                return {key: normalized(item) for key, item in value.items()}
            return value
        row = {'id': identifier, 'plan': plan.to_dict(), 'options': options or {}, 'store': store,
               'source_edit': source_edit}
        try:
            result = prepare(plan, {'source': str(source), 'output': str(output),
                                   'calibrationStore': str(calibration), 'options': row['options']})
            row['result'] = normalized(result)
            row['files'] = {}
            for file in sorted(output.rglob('*')):
                if not file.is_file():
                    continue
                data = file.read_bytes()
                if file.suffix == '.json':
                    data = json.dumps(normalized(json.loads(data)), ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()
                row['files'][file.relative_to(output).as_posix()] = blob(data)
        except Exception as error:
            row['error'] = {'type': type(error).__name__, 'message': normalized(str(error))}
        finally:
            if saved is not None:
                (source / source_edit['path']).write_bytes(saved)
        assert ('error' in row) == expect_error, f'Unexpected reference outcome for {identifier}: {row.get("error")}'
        cases.append(row)
        print(identifier, 'OK' if 'result' in row else row['error'], flush=True)

    for plan_name in plans:
        for entry in ('formal', 'timeline'):
            record(f'{plan_name}/{entry}', plan_name, {'entry': entry})
    record('options/all', options={'paralysis': True, 'false_swipe': True, 'continue_capture_after_shiny': True,
        'home_buffer_adaptive_threshold': True, 'seed_startup_scheme': 1, 'seed_calibration_scheme': 1,
        'item_rng_mode': True, 'party_empty_slots': 5, 'debug_log_output': 1, 'frame_parity_scheme': 0,
        'reverse_expansion_layers': 3, 'reverse_expansion_seed_tolerances': [0, 10, 20],
        'reverse_expansion_frame_half_widths': [0, 300, 600], 'togepi_seed_reverse_frame_half_width': 888,
        'record_shiny_video': True, 'stop_on_non_target_shiny': False,
        'refinement_candy_budget': 99, 'refinement_time_budget_ms': 21600000, 'auto_complete_pokedex': True})
    for entry in ('formal', 'timeline'):
        for plan_name in ('wild', 'static', 'starter-jpn'):
            record(f'calibration/{plan_name}/{entry}', plan_name, {'entry': entry, 'update_precalibration': True,
                'precalibration_seed_ns1': -3, 'precalibration_seed_ns2': 5,
                'precalibration_frame_ns1': -9, 'precalibration_frame_ns2': 12, 'auto_complete_pokedex': True})
    context = PrecalibrationContext('fr', 1, wild.seed_mode, 'FORMAL', 'WILD')
    store = {'schema': 1, 'records': {context_key(context): {'context': context.to_dict(), 'seed_ns1': 23,
        'frame_ns1': -89, 'updated_at': '2026-01-01T00:00:00+00:00'}}}
    record('calibration/loaded', options={'update_precalibration': True, 'precalibration_seed_ns1': 1}, store=store)
    record('custom/source', source_edit={'path': 'NS火叶全自动一键乱数2.0.ecs',
        'old': '$目标宝可梦名称 = ', 'new': '# 保留用户备注与配置\n$目标宝可梦名称 = '})
    invalid = [{'unknown': 1}, {'entry': 'other'}, {'auto_complete_pokedex': 1}, {'debug_log_output': 2},
        {'seed_startup_scheme': 2}, {'seed_calibration_scheme': 2}, {'frame_parity_scheme': 2},
        {'item_rng_mode': True, 'party_empty_slots': 0}, {'reverse_expansion_layers': 1},
        {'reverse_expansion_layers': 4, 'reverse_expansion_seed_tolerances': [1, 2, 3], 'reverse_expansion_frame_half_widths': [1, 2, 3]},
        {'reverse_expansion_layers': 1, 'reverse_expansion_seed_tolerances': [1, 2], 'reverse_expansion_frame_half_widths': [1, 2, 3]},
        {'refinement_candy_budget': -1}, {'refinement_time_budget_ms': 999},
        {'precalibration_seed_ns1': 10001, 'update_precalibration': True}, {'precalibration_context_kind': 'STARTER'}]
    invalid += [{key: 'bad'} for key in ('paralysis', 'party_empty_slots', 'update_precalibration',
        'precalibration_frame_ns1', 'reverse_expansion_layers', 'reverse_expansion_seed_tolerances')]
    for index, options in enumerate(invalid):
        record('invalid/'+str(index), options=options, expect_error=True)

payload = {'reference_revision': REVISION, 'package_sha256': hashlib.sha256(PACKAGE.read_bytes()).hexdigest(),
    'package': 'frlg-automation/0.0.2.zip', 'source': inputs, 'cases': cases,
    'comparison': 'JSON structural equality with absolute paths normalized; all other files exact bytes'}
result = io.BytesIO()
with zipfile.ZipFile(result, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as destination:
    for name, data in [('reference.json', json.dumps(payload, ensure_ascii=False, indent=2).encode()),
                       *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
        info = zipfile.ZipInfo(name, date_time=(2026, 10, 13, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        destination.writestr(info, data)
if DESTINATION.exists():
    assert DESTINATION.read_bytes() == result.getvalue(), 'Refusing changed generator expectations'
else:
    DESTINATION.write_bytes(result.getvalue())
print(f'Frozen {len(cases)} cases, {len(blobs)} unique files, {len(result.getvalue())} bytes')
