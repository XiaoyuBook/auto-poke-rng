"""Development-only import of data from the immutable pre-C++ application.

Normal native builds read the committed JSON/binary assets, never Python.
"""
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
OUTPUT = ROOT / 'runtime/assets/frlg'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python/frlg_planner'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='frlg-frozen-data-') as temp:
    with zipfile.ZipFile(io.BytesIO(archive)) as stream:
        stream.extractall(temp)
    source = Path(temp) / 'runtime/python/frlg_planner'
    sys.path.insert(0, str(source))
    from rng import tenlines_utils as utils
    from automation.static_targets import STATIC_TARGETS_BY_GAME
    from automation.support import _SAFARI_AREA_ALIASES
    from automation.seed_modes import seed_mode_to_settings
    from dataclasses import asdict
    data = {
        'source_revision': REVISION,
        'personal': utils.load_personal_internal(),
        'species': utils.load_species_names_internal(),
        'abilities': utils.load_ability_names_internal(),
        'encounters': {game: {location + '|' + category: entry for (location, category), entry
                             in utils.load_frlg_encounters(game).items()} for game in ('fr_nx', 'lg_nx')},
        'static_targets': STATIC_TARGETS_BY_GAME,
        'safari_aliases': _SAFARI_AREA_ALIASES,
        'seed_modes': [asdict(seed_mode_to_settings(i)) for i in range(10)],
        'natures': utils.NATURES, 'shininess': utils.SHININESS, 'genders': utils.GENDERS, 'types': utils.TYPES,
    }
    OUTPUT.mkdir(parents=True, exist_ok=True)
    files = {'planner-data.json': (json.dumps(data, ensure_ascii=False, separators=(',', ':')) + '\n').encode('utf-8')}
    for name in ('fr_eng_nx.bin', 'lg_eng_nx.bin', 'fr_jpn_nx.bin', 'lg_jpn_nx.bin'):
        files[name] = (source / 'rng/resources' / name).read_bytes()
    for name, content in files.items():
        (OUTPUT / name).write_bytes(content)
    manifest = {'source_revision': REVISION, 'source': 'runtime/python/frlg_planner',
                'license': 'GPL-3.0-or-later',
                'files': {name: hashlib.sha256(content).hexdigest() for name, content in files.items()}}
    (OUTPUT / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
print(f'Exported {len(files)} immutable native data assets from {REVISION}')
