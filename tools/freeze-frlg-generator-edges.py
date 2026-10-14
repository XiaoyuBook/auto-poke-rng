"""Freeze run-option, user-template and activated-Seed-table generator edges."""
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
LOCAL_FIXES = '--local-frlg-fixes' in sys.argv
if LOCAL_FIXES:
    REVISION = '7aa8bc6b61213a09cbb5c4264aa6b3082ddf9c70'
blobs, cases = {}, []


def blob(data):
    key = hashlib.sha256(data).hexdigest()
    blobs[key] = data
    return key


with tempfile.TemporaryDirectory(prefix='frlg-generator-edges-') as temporary:
    root = Path(temporary)
    data_root = root / 'user-data'
    os.environ['AUTO_POKE_FRLG_DATA'] = str(data_root)
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source_zip:
        source_zip.extractall(root)
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation.planner import AutoSearchRequest, RunPlan
    from automation.support import RouteSupport, RouteSupportLevel
    from rng.tenlines_utils import GameSettings, InitialSeedResult, IVs, SearcherResult
    import tenlines_seed_updater as seeds
    from frlg_execution import prepare
    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as fixture:
        reference = json.loads(fixture.read('reference.json'))
        inputs = {name: blob(fixture.read('blobs/' + key)) for name, key in reference['source'].items()}
    value = reference['cases'][0]['plan']
    plan = RunPlan(AutoSearchRequest(**value['request']),
        SearcherResult(**{**value['target'], 'ivs': IVs(**value['target']['ivs'])}),
        InitialSeedResult(**{**value['initial_seed'], 'settings': GameSettings(**value['initial_seed']['settings'])}),
        value['selection']['iv_total'], RouteSupport(**{**value['route_support'], 'level': RouteSupportLevel(value['route_support']['level'])}), tuple(value['warnings']))
    main_name = 'NS火叶全自动一键乱数2.0.ecs'

    def record(identifier, *, options=None, edits=None, active_files=None, error=False):
        source = root / str(len(cases)) / 'source 中文'
        output = source.parent / 'output 中文'
        store = source.parent / 'store.json'
        if data_root.exists():
            shutil.rmtree(data_root)
        for name, key in inputs.items():
            file = source / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(blobs[key])
        for edit in edits or []:
            file = source / edit['path']
            text = file.read_text(encoding='utf-8-sig')
            assert edit['old'] in text, identifier
            file.write_text(text.replace(edit['old'], edit['new'], 1), encoding='utf-8')
        active = data_root / 'seed_tables/current'
        for name, data in (active_files or {}).items():
            file = active / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(data)
        def normalize(obj):
            if isinstance(obj, str):
                for old, new in ((source, '<SOURCE>'), (output, '<OUTPUT>'), (store, '<STORE>'), (active, '<ACTIVE>')):
                    obj = obj.replace(str(old), new)
                return obj
            if isinstance(obj, list):
                return [normalize(x) for x in obj]
            if isinstance(obj, dict):
                return {k: normalize(v) for k, v in obj.items()}
            return obj
        row = dict(id=identifier, plan=value, options=options or {}, edits=edits or [],
                   active_files={name: blob(data) for name, data in (active_files or {}).items()})
        try:
            row['result'] = normalize(prepare(plan, dict(source=source, output=output, calibrationStore=store, options=row['options'])))
        except Exception as exception:
            row['error'] = dict(type=type(exception).__name__, message=normalize(str(exception)))
        assert ('error' in row) == error, (identifier, row.get('error'))
        row['files'] = {}
        if output.exists():
            for file in sorted(output.rglob('*')):
                if not file.is_file():
                    continue
                data = file.read_bytes()
                if file.suffix == '.json':
                    data = json.dumps(normalize(json.loads(data)), ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()
                row['files'][file.relative_to(output).as_posix()] = blob(data)
        cases.append(row)
        print(identifier, row.get('error', {}).get('message', 'OK'), flush=True)

    record('options/null-paralysis', options={'paralysis': None}, error=True)
    record('options/null-output', options={'debug_log_output': None}, error=True)
    record('options/null-adaptive', options={'home_buffer_adaptive_threshold': None})
    record('options/non-object', options=['bad'], error=True)
    record('options/negative-togepi', options={'togepi_seed_reverse_frame_half_width': -1}, error=True)
    record('options/seed-array-negative', options={'reverse_expansion_layers': 1, 'reverse_expansion_seed_tolerances': [-1,2,3],
        'reverse_expansion_frame_half_widths': [1,2,3]}, error=True)
    for identifier, old, new, error in [
        ('unicode-space', '$目标Seed = ', '\u3000$目标Seed\u00a0=\u2003', False),
        ('missing-two', '$游戏版本文本 = ', '# $游戏版本文本 = ', True),
        ('duplicate-target', '$目标Seed = ', '$目标Seed = "0000"\n$目标Seed = ', True),
        ('missing-boundary', '# ============================进阶设置', '# changed boundary', True),
        ('missing-startup', 'FUNC 执行RNG启动与目标获取(): INT', 'FUNC 其他启动(): INT', True),
        ('no-trust-function', 'FUNC 执行自动校准与等待更新(): INT', 'FUNC 改名校准(): INT', False),
    ]:
        edits = [dict(path=main_name, old=old, new=new)]
        if identifier == 'missing-two':
            edits.append(dict(path=main_name, old='$NX机型 = ', new='# $NX机型 = '))
        record('template/'+identifier, edits=edits, error=error or (LOCAL_FIXES and identifier == 'no-trust-function'))
    record('seed/legacy-mode3', edits=[dict(path='lib/02_Seed表_火红_NX.ecs', old='3 = stereo_h_start', new='3 = stereo_r_a')])

    table = seeds.NxSeedTable(raw_times=(0, 1, 65535), modes={
        'mono_h_a': (0, None, 0xffff), 'stereo_h_a': (1, 1, 2),
        'mono_h_start': (36, 35, 0), 'stereo_h_start': (0xabcd, None, 0xabcd)})
    files = {}
    manifest = dict(format_version=1, updater_version=seeds.UPDATER_VERSION, source_fingerprint='a'*64,
                    generated_at_utc='2026-01-02T03:04:05Z', games={'fr': {'record_count': 3}, 'lg': {'record_count': 3}}, files={})
    for game, name in [('fr', seeds.FR_ECS_NAME), ('lg', seeds.LG_ECS_NAME)]:
        binary = seeds.encode_nx_seed_binary(table)
        files[game+'_eng_nx.bin'] = binary
        files[name] = seeds._encode_ecs(seeds.render_easycon_seed_table(game, table, source_sha256=hashlib.sha256(binary).hexdigest(),
            generated_at=manifest['generated_at_utc']))
    for name, raw in files.items():
        manifest['files'][name] = dict(size=len(raw), sha256=hashlib.sha256(raw).hexdigest())
    files['manifest.json'] = json.dumps(manifest, ensure_ascii=False).encode()
    # The frozen updater emits 10 columns but the frozen materializer requires
    # mode 10 too. Preserve that existing failure separately from valid caches.
    record('seed/active-current-missing-mode10', active_files=files, error=True)
    complete_files = dict(files)
    complete_manifest = json.loads(json.dumps(manifest))
    for name, chinese in [(seeds.FR_ECS_NAME, '火红'), (seeds.LG_ECS_NAME, '叶绿')]:
        text = files[name].decode('utf-8-sig').replace('\r\n', '\n')
        complete_files[name] = seeds._encode_ecs(f'$Seed_HEX_{chinese}_m10 = ["0000","","FFFF"]\n' + text)
        complete_manifest['files'][name] = dict(size=len(complete_files[name]), sha256=hashlib.sha256(complete_files[name]).hexdigest())
    complete_files['manifest.json'] = json.dumps(complete_manifest).encode()
    record('seed/active-complete', active_files=complete_files)
    legacy = dict(manifest, updater_version='1.0.0')
    record('seed/active-legacy-rerender', active_files={**files, 'manifest.json': json.dumps(legacy).encode()}, error=True)
    record('seed/corrupt-file', active_files={**files, seeds.FR_BINARY_NAME: files[seeds.FR_BINARY_NAME]+b'x'}, error=True)
    record('seed/missing-file', active_files={k: v for k, v in files.items() if k != seeds.LG_ECS_NAME}, error=True)
    record('seed/bad-version', active_files={**files, 'manifest.json': json.dumps({**manifest, 'format_version': 2}).encode()}, error=True)

packed = io.BytesIO()
with zipfile.ZipFile(packed, 'w', compression=zipfile.ZIP_DEFLATED) as output_zip:
    for name, data in [('reference.json', json.dumps({'reference_revision': REVISION, 'source': inputs, 'cases': cases}, ensure_ascii=False, indent=2).encode()),
                       *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
        info = zipfile.ZipInfo(name, date_time=(2026, 10, 13, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        output_zip.writestr(info, data)
destination = ROOT / 'tests/fixtures/frlg-generator-edge-reference.zip'
if LOCAL_FIXES:
    destination = ROOT / 'tests/fixtures/frlg-generator-edge-local-fixes-reference.zip'
if destination.exists():
    assert destination.read_bytes() == packed.getvalue(), 'Refusing changed generator edge expectations'
else:
    destination.write_bytes(packed.getvalue())
print(f'Frozen {len(cases)} complete generator edge cases')
