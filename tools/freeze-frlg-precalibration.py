"""Development-only: freeze persistent calibration behavior from the original Git object.

Only updated_at and the private temporary directory are normalized. Existing
goldens are immutable. Production uses neither this script nor its interpreter.
"""
import copy
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/frlg-precalibration-reference.json'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
cases = []

with tempfile.TemporaryDirectory(prefix='frlg-precalibration-reference-') as temporary:
    root = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(root)
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation.precalibration import PrecalibrationContext, build_marker, context_key, update_from_manifest

    def normalize(value):
        if isinstance(value, dict):
            return {key: '<UTC_TIMESTAMP>' if key == 'updated_at' else normalize(item) for key, item in value.items()}
        if isinstance(value, list):
            return [normalize(item) for item in value]
        return value

    def record(identifier, context, log, *, store=None, enabled=True, manifest=None):
        directory = root / 'cases' / str(len(cases))
        directory.mkdir(parents=True)
        manifest_data = {'precalibration': {'enabled': enabled, 'context': context.to_dict(), 'target_species_id': 25}} if manifest is None else manifest
        row = {'id': identifier, 'manifest': manifest_data, 'store': store, 'log': log}
        manifest_path, store_path = directory / 'plan.json', directory / 'precalibration.json'
        manifest_path.write_text(json.dumps(manifest_data, ensure_ascii=False), encoding='utf-8')
        if store is not None:
            store_path.write_text(json.dumps(store, ensure_ascii=False), encoding='utf-8')
        try:
            result = update_from_manifest(store_path, manifest_path, log)
            row['result'] = {'calibrationUpdated': result is not None, 'record': normalize(result)}
        except Exception as error:
            row['error'] = {'type': type(error).__name__, 'message': str(error)}
        row['store_after'] = normalize(json.loads(store_path.read_text(encoding='utf-8'))) if store_path.is_file() else None
        cases.append(row)

    context = PrecalibrationContext('fr', 2, 8, 'FORMAL', 'WILD')
    full = build_marker(context, seed_index=4, frame_enabled=True, frame_pre=-8)
    shiny = build_marker(context, seed_index=3, frame_enabled=True, frame_pre=-6) + '|EVIDENCE=TARGET_SHINY|TARGET_DEX=25|OBSERVED_DEX=25'
    for name, log in [('none', '普通日志'), ('full', full), ('shiny', shiny), ('full-first', full+'\n'+shiny),
                      ('full-last', shiny+'\n'+full), ('latest-shiny', shiny+'\n'+shiny.replace('SEED_INDEX=3', 'SEED_INDEX=5')),
                      ('ansi', '\x1b[32m'+shiny+'\x1b[0m'), ('startup-legacy', full.replace('|STARTUP=0', '')),
                      ('mixed-aliases', full.replace('GAME=FR', 'GAME=Fire Red').replace('ENTRY=FORMAL', 'ENTRY=正式版').replace('KIND=WILD', 'KIND=野生')),
                      ('integer-format', full.replace('SEED_INDEX=4', 'SEED_INDEX= +0_4 ').replace('FRAME_PRE=-8', 'FRAME_PRE= -８ '))]:
        record(name, context, log)
    for enabled in (False, 0, 1, 'true', None):
        record('enabled/'+str(enabled), context, shiny, enabled=enabled)
    for name, manifest in [('no-config', {}), ('no-context', {'precalibration': {'enabled': True}}),
                           ('invalid-manifest', []), ('invalid-config', {'precalibration': []})]:
        record(name, context, full, manifest=manifest)
    for field in full.split('|')[1:]:
        record('missing/'+field.split('=')[0], context, full.replace('|'+field, ''))
    for name, log in [('malformed', 'PRECALIBRATION_UPDATE'), ('trailing-separator', full+'|'),
                      ('duplicate', full+'|NX=2'), ('junk-int', full.replace('SEED_INDEX=4', 'SEED_INDEX=4junk')),
                      ('huge-int', full.replace('SEED_INDEX=4', 'SEED_INDEX=184467440737095516160000')),
                      ('non-target', shiny.replace('OBSERVED_DEX=25', 'OBSERVED_DEX=81')),
                      ('other-species', shiny.replace('DEX=25', 'DEX=81')),
                      ('unknown-evidence', shiny.replace('TARGET_SHINY', 'UNKNOWN')),
                      ('missing-observed', shiny.replace('|OBSERVED_DEX=25', '')),
                      ('bad-newest', shiny+'\n'+shiny.replace('OBSERVED_DEX=25', 'OBSERVED_DEX=81'))]:
        record(name, context, log)
    for field, values in {'V': [0, 2], 'NX': [0, 1, 3], 'MODE': [-1, 0, 10, 11], 'STARTUP': [-1, 1, 2],
                           'FRAME_ENABLED': [-1, 0, 2], 'SEED_INDEX': [-10001, -10000, 10000, 10001],
                           'FRAME_PRE': [-1000001, -1000000, 1000000, 1000001]}.items():
        old = next(part for part in full.split('|') if part.startswith(field+'='))
        for value in values:
            record('boundary/'+field+'/'+str(value), context, full.replace(old, field+'='+str(value)))
    for game in ('fr', 'lg'):
        for nx in (1, 2):
            for kind in ('WILD', 'STATIC', 'EGG', 'STARTER'):
                other = PrecalibrationContext(game, nx, 10, 'TIMELINE', kind, 1)
                marker = build_marker(other, seed_index=-2, frame_enabled=True, frame_pre=7, held_pre=-6, pickup_pre=8)
                record(f'context/{game}/{nx}/{kind}', other, marker)
                if kind == 'EGG':
                    record(f'egg/no-frame/{game}/{nx}', other, marker.replace('|FRAME_PRE=7', ''))
                    record(f'egg/no-held/{game}/{nx}', other, marker.replace('|HELD_PRE=-6', ''))
                    record(f'egg/bounds/{game}/{nx}', other, marker.replace('PICKUP_PRE=8', 'PICKUP_PRE=1000001'))
    for store in ({}, [], {'schema': 2, 'records': {}}, {'schema': 1}, {'schema': 1, 'records': []}):
        record('invalid-store/'+str(len(cases)), context, full, store=store)
    old_record = {'context': context.to_dict(), 'seed_ns1': 12, 'frame_ns1': 34,
                  'updated_at': '2020-01-01T00:00:00+00:00', 'evidence': {'kind': 'user_confirmed_target_shiny', 'round': 2}}
    old_store = {'schema': 1, 'records': {context_key(context): old_record}, 'extra_ignored': True}
    record('merge-existing', context, full, store=old_store)
    for field, value in [('seed_ns1', True), ('seed_ns1', 10001), ('frame_ns1', -1000001),
                         ('updated_at', 2), ('evidence', {'kind': 'unknown'}), ('context', {})]:
        broken = copy.deepcopy(old_store)
        broken['records'][context_key(context)][field] = value
        record('invalid-record/'+field+'/'+str(value), context, full, store=broken)
    legacy_context = context.to_dict()
    del legacy_context['seed_startup_scheme']
    legacy_key = hashlib.sha256(json.dumps(legacy_context, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()).hexdigest()
    legacy_store = {'schema': 1, 'records': {legacy_key: {**old_record, 'context': legacy_context}}}
    record('legacy-upgrade', context, full, store=legacy_store)
    startup = PrecalibrationContext('fr', 2, 8, 'FORMAL', 'WILD', 1)
    record('legacy-isolation', startup, full.replace('STARTUP=0', 'STARTUP=1'), store=legacy_store)

payload = {'reference_revision': REVISION, 'normalization': ['updated_at: <UTC_TIMESTAMP>'], 'cases': cases}
encoded = (json.dumps(payload, ensure_ascii=False, indent=2)+'\n').encode('utf-8')
if DESTINATION.exists():
    assert DESTINATION.read_bytes() == encoded, 'Refusing to change frozen calibration expectations'
else:
    DESTINATION.write_bytes(encoded)
print(f'Frozen {len(cases)} calibration cases from {REVISION}')
