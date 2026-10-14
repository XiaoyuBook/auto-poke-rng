"""Freeze the original main-reverse/refinement and OCR project transformations.

Inputs are actual intermediate files from the already frozen old production
generator. Expected transformations execute only code from the original commit.
"""
import ast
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
DESTINATION = ROOT / 'tests/fixtures/frlg-generator-transforms-reference.zip'
if LOCAL_FIXES:
    DESTINATION = ROOT / 'tests/fixtures/frlg-generator-transforms-local-fixes-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
blobs, cases = {}, []


def blob(data):
    key = hashlib.sha256(data).hexdigest()
    blobs[key] = data
    return key


def freeze(path, data):
    if path.exists():
        assert path.read_bytes() == data, 'Refusing changed expectations/resources: ' + str(path)
    else:
        path.write_bytes(data)


with tempfile.TemporaryDirectory(prefix='generator-transform-reference-') as temporary:
    root = Path(temporary)
    os.environ['AUTO_POKE_FRLG_DATA'] = str(root / 'isolated-user-data')
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(root)
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation import frlg_main_reverse_migration, frlg_candidate_refinement, frlg_ocr_names
    stages = {'main_reverse': frlg_main_reverse_migration.materialize_python_main_reverse,
              'ocr_names': frlg_ocr_names.materialize_ocr_names}
    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as fixture:
        reference = json.loads(fixture.read('reference.json'))
        inputs = []
        for row in reference['cases']:
            if 'files' not in row:
                continue
            reverse = {'main.ecs': blob(fixture.read('blobs/' + row['files']['python_backup/main.ecs']))}
            ocr = {name: blob(fixture.read('blobs/' + row['files']['lib/ocr_backup/' + Path(name).name])) for name in
                   ('main.ecs', 'lib/19_OCR_GEN3战斗场景名称.ecs', 'lib/20_识图_抓捕对象名称识别.ecs')}
            inputs.append((row['id'], reverse, ocr))

    def record(identifier, stage, source, edit=None, expect_error=False):
        project = root / 'cases' / str(len(cases))
        for name, key in source.items():
            file = project / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(blobs[key])
        if edit:
            file = project / edit['path']
            text = file.read_text(encoding='utf-8-sig')
            assert edit['old'] in text
            file.write_text(text.replace(edit['old'], edit['new'], 1), encoding='utf-8')
        row = dict(id=identifier, stage=stage, source=source, edits=[edit] if edit else [])
        try:
            row['result'] = stages[stage](project)
        except Exception as error:
            row['error'] = dict(type=type(error).__name__, message=str(error))
        assert ('error' in row) == expect_error, (identifier, row.get('error'))
        row['files'] = {}
        for file in sorted(project.rglob('*')):
            if file.is_file():
                data = file.read_bytes()
                if file.suffix == '.json':
                    data = json.dumps(json.loads(data), ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()
                row['files'][file.relative_to(project).as_posix()] = blob(data)
        cases.append(row)

    for identifier, reverse, ocr in inputs:
        record(identifier+'/main_reverse', 'main_reverse', reverse)
        record(identifier+'/ocr_names', 'ocr_names', ocr)
    reverse, ocr = inputs[0][1:]
    for identifier, old, new in [
        ('already-migrated', '#', '# PYTHON_MAIN_REVERSE_MIGRATION_V1\n#'),
        ('missing-function', 'FUNC 执行反查扫描()', 'FUNC 改名反查扫描()'),
        ('unknown-global', 'FUNC 执行反查扫描(): INT\n', 'FUNC 执行反查扫描(): INT\n    $未声明的状态 = 1\n'),
        ('refinement-hook', 'FUNC 执行识图反查直到候选唯一(): INT\n', 'FUNC 执行识图反查直到候选唯一(): INT\n    $候选细分累计范围有效 = 0\n'),
    ]:
        record('invalid/'+identifier, 'main_reverse', reverse, dict(path='main.ecs', old=old, new=new), expect_error=True)
    record('invalid/ocr-scoring', 'ocr_names', ocr, dict(path='lib/19_OCR_GEN3战斗场景名称.ecs',
        old='FUNC OCR编辑距离(', new='FUNC OCR编辑距离( '), expect_error=True)
    record('invalid/ocr-flow', 'ocr_names', ocr, dict(path='lib/20_识图_抓捕对象名称识别.ecs',
        old='FUNC 识别抓捕对象名称优先OCR(', new='FUNC 识别抓捕对象名称优先OCR( '), expect_error=True)
    record('invalid/ocr-hook', 'ocr_names', ocr, dict(path='main.ecs',
        old='FUNC 加载野生遇敌槽数据(', new='FUNC 改名加载野生遇敌槽数据('), expect_error=True)

    # Extract fixed ECS fragments as data, with semantic names for native use.
    def literal(module, function, prefix):
        tree = ast.parse(Path(module.__file__).read_text(encoding='utf-8'))
        body = next(node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == function)
        matches = [node.value for node in ast.walk(body) if isinstance(node, ast.Constant) and
                   isinstance(node.value, str) and node.value.startswith(prefix)]
        assert len(matches) == 1, (function, prefix, len(matches))
        return matches[0]
    pieces = {}
    for key, prefix in {
        'refinement_start': '    # 原创策略：',
        'refinement_candy': '        IF $神奇糖果结果 == 0\n            IF',
        'refinement_prefix': '        IF $自适应细分启用 == 1\n',
        'refinement_suffix': ')\n            IF $自适应细分结果',
        'refinement_outer': '        IF $反查细分成功 == 3\n',
        'refinement_trusted': '    IF ($御三家严格筛选 == 1 or $跨组筛选回退启用 == 1 or',
        'refinement_helper_tail': '    $本轮真值解 = Python细分取整数',
    }.items():
        pieces[key] = literal(frlg_candidate_refinement, 'install_refinement', prefix)
    pieces['ocr_encounter'] = literal(frlg_ocr_names, '_encounter_context_hook', '    # GUI_OCR_ENCOUNTER_SCOPE_V1：')
    pieces['ocr_name_declarations'] = literal(frlg_ocr_names, 'materialize_ocr_names', '# GUI_OCR_NAMES_PYTHON_V1')
    resources = (json.dumps({'reference_revision': REVISION, 'pieces': pieces}, ensure_ascii=False, indent=2)+'\n').encode()
    if LOCAL_FIXES:
        original = json.loads((ROOT / 'runtime/assets/frlg/generator-overlays.json').read_bytes())
        assert original['pieces'] == pieces, 'Unrelated frozen generator fragments must remain unchanged'
    else:
        freeze(ROOT / 'runtime/assets/frlg/generator-overlays.json', resources)
        freeze(ROOT / 'runtime/assets/frlg/generator-overlays-manifest.json', (json.dumps({
            'reference_revision': REVISION,
            'files': {'generator-overlays.json': {'sha256': hashlib.sha256(resources).hexdigest(), 'bytes': len(resources)}},
        }, ensure_ascii=False, indent=2)+'\n').encode())

payload = {'reference_revision': REVISION, 'cases': cases}
packed = io.BytesIO()
with zipfile.ZipFile(packed, 'w', compression=zipfile.ZIP_DEFLATED) as destination:
    for name, data in [('reference.json', json.dumps(payload, ensure_ascii=False, indent=2).encode()),
                       *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
        info = zipfile.ZipInfo(name, date_time=(2026, 10, 13, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        destination.writestr(info, data)
freeze(DESTINATION, packed.getvalue())
print(f'Frozen {len(cases)} project transformations and {len(pieces)} original ECS fragments')
