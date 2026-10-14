"""Reuse audited generator text assets and freeze library-conversion behavior.

Development only. Production consumes JSON/ECS data without executing Python.
The text templates and public EXTERN signatures are unchanged upstream assets;
the native materializer still parses the user's actual source tables.
"""
import ast
from dataclasses import fields
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
ASSETS = ROOT / 'runtime/assets/frlg/generator-resources.json'
FIXTURE = ROOT / 'tests/fixtures/frlg-generator-libraries-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)


def freeze(path, data):
    if path.exists():
        assert path.read_bytes() == data, 'Refusing to change frozen bytes: ' + str(path)
    else:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


with tempfile.TemporaryDirectory(prefix='generator-assets-') as temporary:
    root = Path(temporary)
    os.environ['AUTO_POKE_FRLG_DATA'] = str(root / 'isolated-user-data')
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(root)
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation import easycon118 as generator
    from automation import calibration_trust_gates, starter_calibration, seed_common_regions
    from automation import frlg_main_reverse_migration, frlg_candidate_refinement, frlg_ocr_names
    from assets import game_text

    resources = {'reference_revision': REVISION, 'modules': {}, 'texts': {}, 'shims': {},
                 'defaults': {f.name: f.default for f in fields(generator.EasyCon118Options)}}
    modules = [generator, calibration_trust_gates, starter_calibration, seed_common_regions,
               frlg_main_reverse_migration, frlg_candidate_refinement, frlg_ocr_names, game_text]
    for module in modules:
        name = module.__name__.split('.')[-1]
        constants, literals = {}, {}
        for key, value in vars(module).items():
            if key.isupper():
                try:
                    json.dumps(value)
                    constants[key] = value
                except (TypeError, ValueError):
                    if isinstance(value, Path) and value.is_file() and value.is_relative_to(root):
                        resources['texts'][name + '/' + key] = value.read_text(encoding='utf-8')
        source = Path(module.__file__).read_text(encoding='utf-8')
        for function in ast.parse(source).body:
            if not isinstance(function, (ast.FunctionDef, ast.AsyncFunctionDef)):
                continue
            for statement in ast.walk(function):
                if isinstance(statement, ast.Assign) and len(statement.targets) == 1 and isinstance(statement.targets[0], ast.Name):
                    try:
                        value = ast.literal_eval(statement.value)
                        if isinstance(value, (str, list, tuple, dict)):
                            literals[function.name + '/' + statement.targets[0].id] = value
                    except (ValueError, TypeError, SyntaxError):
                        pass
        resources['modules'][name] = {'sha256': hashlib.sha256(Path(module.__file__).read_bytes()).hexdigest(),
                                    'constants': constants, 'literals': literals}

    blobs, cases = {}, []
    def blob(data):
        key = hashlib.sha256(data).hexdigest()
        blobs[key] = data
        return key
    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as fixture:
        reference = json.loads(fixture.read('reference.json'))
        inputs = {name: blob(fixture.read('blobs/' + sha)) for name, sha in reference['source'].items() if name.startswith('lib/')}
    stages = {
        'seed_tables': generator.materialize_python_seed_tables,
        'compute': generator.materialize_python_compute_libs,
        'data': generator.materialize_python_data_libs,
        'catalog': generator.materialize_python_catalog_libs,
        'text': generator.materialize_python_text_libs,
        'wild_data': generator.materialize_python_wild_data_libs,
        'stateful': generator.materialize_python_stateful_libs,
        'bingo': generator.materialize_python_bingo_lib,
        'flow': generator.materialize_python_flow_helpers,
    }
    case_directory = root / 'cases'
    def record(identifier, edits=None, removed=None, selected=None, expect_error=False):
        project = case_directory / str(len(cases))
        for name, sha in inputs.items():
            if name in (removed or []):
                continue
            path = project / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(blobs[sha])
        for edit in edits or []:
            path = project / edit['path']
            text = path.read_text(encoding='utf-8-sig')
            assert edit['old'] in text
            path.write_text(text.replace(edit['old'], edit['new'], 1), encoding='utf-8')
        row = dict(id=identifier, edits=edits or [], removed=removed or [], stages=selected or list(stages))
        try:
            row['result'] = {name: stages[name](project) for name in row['stages']}
            row['files'] = {}
            for file in sorted(project.rglob('*')):
                if file.is_file():
                    data = file.read_bytes()
                    if file.suffix == '.json':
                        data = json.dumps(json.loads(data), ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()
                    row['files'][file.relative_to(project).as_posix()] = blob(data)
        except Exception as error:
            row['error'] = dict(type=type(error).__name__, message=str(error))
        assert ('error' in row) == expect_error, row.get('error')
        cases.append(row)
        return project

    project = record('official/all')
    for group in ('SEED_TABLE', 'COMPUTE', 'DATA', 'CATALOG', 'TEXT', 'WILD'):
        for name in getattr(generator, 'PYTHON_' + group + '_FILES'):
            resources['shims'][name] = (project / 'lib' / name).read_text(encoding='utf-8')
    for name, function in stages.items():
        record('official/' + name, selected=[name])
    record('invalid/missing', removed=['lib/04_数据_宝可梦名称.ecs'], selected=['data'], expect_error=True)
    record('invalid/missing-array', edits=[{'path': 'lib/26_数据_野生遇敌槽.ecs', 'old': '$野生遇敌表键 =', 'new': '$改名的表键 ='}], selected=['wild_data'], expect_error=True)
    record('custom/alias', edits=[{'path': 'lib/08_输入_游戏版本.ecs', 'old': '"火红"', 'new': '"火红自定义"'}], selected=['catalog'])
    record('custom/names', edits=[{'path': 'lib/04_数据_宝可梦名称.ecs', 'old': '"BULBASAUR"', 'new': '"CUSTOM_NAME"'}], selected=['data'])
    # Direct-copy backups must retain BOM/CRLF even though parsing strips them.
    record('custom/compute', edits=[{'path': 'lib/11_计算_RNG基础.ecs', 'old': 'FUNC ', 'new': '# 用户保留备注\nFUNC '}], selected=['compute'])
    payload = {'reference_revision': REVISION, 'source': inputs, 'cases': cases}
    packed = io.BytesIO()
    with zipfile.ZipFile(packed, 'w', compression=zipfile.ZIP_DEFLATED) as destination:
        for name, data in [('reference.json', json.dumps(payload, ensure_ascii=False, indent=2).encode()),
                           *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
            info = zipfile.ZipInfo(name, date_time=(2026, 10, 13, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            destination.writestr(info, data)
    freeze(FIXTURE, packed.getvalue())
    encoded_resources = (json.dumps(resources, ensure_ascii=False, indent=2) + '\n').encode()
    freeze(ASSETS, encoded_resources)
    freeze(ASSETS.with_name('generator-manifest.json'), (json.dumps({
        'reference_revision': REVISION,
        'files': {'generator-resources.json': {'sha256': hashlib.sha256(encoded_resources).hexdigest(), 'bytes': len(encoded_resources)}},
        'purpose': 'Audited ECS text/signature resources; no Python code or interpreter',
    }, ensure_ascii=False, indent=2) + '\n').encode())
    print(f'Frozen {len(cases)} library projects; reused {len(resources["shims"])} shims and {len(resources["texts"])} text assets')

    # Additional regressions are separate immutable assets, leaving the first
    # official-source snapshots untouched when expanding the test matrix.
    cases.clear()
    case_directory = root / 'edges'
    def input_text(name):
        return blobs[inputs['lib/' + name]].decode('utf-8-sig').replace('\r\n', '\n')
    def change(identifier, stage, name, old, new):
        record(identifier, edits=[dict(path='lib/'+name, old=old, new=new)], selected=[stage], expect_error=True)
    seed_name = '02_Seed表_火红_NX.ecs'
    maximum = re.search(r'FUNC 取Seed最大索引_火红\(\): INT\s*\n\s+RETURN (\d+)', input_text(seed_name))[1]
    change('seed/length', 'seed_tables', seed_name, 'RETURN '+maximum, 'RETURN 0')
    for stage, name, variable in [('seed_tables', seed_name, 'Seed_MS_火红'),
                                  ('catalog', '07_数据_目标组合.ecs', '目标组合键表'),
                                  ('wild_data', '26_数据_野生遇敌槽.ecs', '野生遇敌表键')]:
        literal = re.search(r'\$' + variable + r'\s*=\s*(\[[^\n]+\])', input_text(name))[1]
        change(stage+'/malformed', stage, name, literal, '[1,invalid]')
        change(stage+'/wrong-type', stage, name, literal, '["not-an-integer"]')
        change(stage+'/wrong-length', stage, name, literal, '[0]')
    change('data/missing-function', 'data', '04_数据_宝可梦名称.ecs', 'FUNC 目标名称(', 'FUNC 其他名称(')
    change('stateful/no-functions', 'stateful', '25_校准_投票决策.ecs', input_text('25_校准_投票决策.ecs'), '# No functions\n')
    change('bingo/no-functions', 'bingo', '24_显示_BINGO.ecs', input_text('24_显示_BINGO.ecs'), '# No functions\n')
    change('flow/missing-function', 'flow', '15_获取_入口.ecs', 'FUNC 目标获取是否支持(', 'FUNC 其他支持(')
    record('stateful/reuse-backup', selected=['stateful', 'stateful'])
    record('bingo/reuse-backup', selected=['bingo', 'bingo'])
    record('flow/repeated-rejected', selected=['flow', 'flow'], expect_error=True)
    payload = {'reference_revision': REVISION, 'source': inputs, 'cases': cases}
    needed = set(inputs.values()) | {sha for row in cases for sha in row.get('files', {}).values()}
    packed = io.BytesIO()
    with zipfile.ZipFile(packed, 'w', compression=zipfile.ZIP_DEFLATED) as destination:
        for name, data in [('reference.json', json.dumps(payload, ensure_ascii=False, indent=2).encode()),
                           *[(f'blobs/{key}', blobs[key]) for key in sorted(needed)]]:
            info = zipfile.ZipInfo(name, date_time=(2026, 10, 13, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            destination.writestr(info, data)
    freeze(FIXTURE.with_name('frlg-generator-libraries-edge-reference.zip'), packed.getvalue())
    print(f'Frozen {len(cases)} additional malformed/repeated/backup cases')
