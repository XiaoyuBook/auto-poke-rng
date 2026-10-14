"""Freeze production search -> prepare without deriving expectations from C++."""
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
GENERATOR_FIXTURE = 'frlg-generator-local-fixes-reference.zip' if LOCAL_FIXES else 'frlg-generator-reference.zip'
if LOCAL_FIXES:
    REVISION = '7aa8bc6b61213a09cbb5c4264aa6b3082ddf9c70'
DESTINATION = ROOT / 'tests/fixtures/frlg-generator-client-reference.json'
if LOCAL_FIXES:
    DESTINATION = ROOT / 'tests/fixtures/frlg-generator-client-local-fixes-reference.json'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
with zipfile.ZipFile(ROOT / 'tests/fixtures' / GENERATOR_FIXTURE) as fixture:
    reference = json.loads(fixture.read('reference.json'))
    cases = []
    with tempfile.TemporaryDirectory(prefix='frlg-generator-client-oracle-') as temporary:
        root = Path(temporary)
        os.environ['AUTO_POKE_FRLG_DATA'] = str(root / 'isolated-data')
        os.environ.pop('FRLG_AUTO_RNG_ROOT', None)
        with zipfile.ZipFile(io.BytesIO(archive)) as source:
            source.extractall(root)
        sys.path.insert(0, str(root / 'runtime/python'))
        from frlg_rng_host import _dispatch
        source = root / 'source 中文'
        for name, key in reference['source'].items():
            file = source / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(fixture.read('blobs/' + key))
        for row in reference['cases']:
            if row['id'] not in ('wild/formal', 'wild/timeline'):
                continue
            output, store = root / row['id'], root / 'store.json'
            replacements = [(str(source), '<SOURCE>'), (str(output), '<OUTPUT>'), (str(store), '<STORE>')]
            def normalize(value):
                if isinstance(value, str):
                    for before, after in replacements:
                        value = value.replace(before, after)
                elif isinstance(value, list):
                    return [normalize(item) for item in value]
                elif isinstance(value, dict):
                    return {key: normalize(item) for key, item in value.items()}
                return value
            search = _dispatch('search', row['plan']['request'])
            result = _dispatch('prepare', {'request': search['request'], 'source': str(source), 'output': str(output),
                                          'calibrationStore': str(store), 'options': row['options']})
            assert normalize(result) == row['result']
            files = {file.relative_to(output).as_posix(): file for file in output.rglob('*') if file.is_file()}
            assert files.keys() == row['files'].keys()
            for name, file in files.items():
                data = file.read_bytes()
                expected = fixture.read('blobs/' + row['files'][name])
                if file.suffix == '.json':
                    assert normalize(json.loads(data)) == json.loads(expected), name
                else:
                    assert data == expected, name
            cases.append({'id': row['id'], 'search': search})
payload = {'reference_revision': REVISION, 'generator_fixture_sha256': hashlib.sha256((ROOT / 'tests/fixtures' / GENERATOR_FIXTURE).read_bytes()).hexdigest(),
           'comparison': 'Full production search response; generated files verified against the existing exact-byte generator fixture', 'cases': cases}
data = (json.dumps(payload, ensure_ascii=False, indent=2) + '\n').encode()
if DESTINATION.exists():
    assert DESTINATION.read_bytes() == data, 'Refusing changed production-client expectations'
else:
    DESTINATION.write_bytes(data)
print(f'Frozen {len(cases)} production search -> prepare cases; existing generator snapshots unchanged')
