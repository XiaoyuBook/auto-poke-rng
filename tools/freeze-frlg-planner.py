"""Generate native planner expected results ONLY from the immutable old commit."""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python/frlg_planner'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='frlg-planner-golden-') as temp:
    with zipfile.ZipFile(io.BytesIO(archive)) as stream:
        stream.extractall(temp)
    sys.path.insert(0, str(Path(temp) / 'runtime/python/frlg_planner'))
    from automation.planner import AutoSearchRequest, search_best_plan
    from rng.tenlines_utils import load_frlg_encounters, get_species_name
    starter = json.loads((ROOT / 'tests/fixtures/frlg-starter-plan.json').read_text())['request']
    wild = json.loads((ROOT / 'tests/fixtures/frlg-golbat-plan.json').read_text())['request']
    rows = []

    def save(name, request, validate=False):
        row = {'id': name, 'method': 'frlg.validate' if validate else 'frlg.search', 'input': request}
        try:
            req = AutoSearchRequest(**request)
            if validate:
                req.validate()
                row['result'] = {'valid': True}  # source is an implementation location, separately audited.
            else:
                row['result'] = search_best_plan(req).to_dict()
        except Exception as error:
            row['error'] = {'type': type(error).__name__, 'message': str(error)}
        rows.append(row)

    save('golden/starter', starter)
    save('golden/golbat', wild)
    save('slow/golbat', {**wild, 'min_advances': 0, 'max_advances': 10000})
    for game in ('fr_nx', 'lg_nx', 'fr_nx2', 'lg_nx2', 'fr_jpn_nx', 'lg_jpn_nx', 'fr_jpn_nx2', 'lg_jpn_nx2'):
        for mode in (None, 0, 4, 6):
            save(f'direct/{game}/{mode}', {**starter, 'game': game, 'direct_mode': True,
                 'direct_seed': '0000', 'direct_advances': 0, 'seed_mode': mode})
    for method in ('Static 1', 'Static 2', 'Static 4'):
        for game in ('fr_nx', 'lg_nx'):
            save(f'static/{game}/{method}', {**starter, 'game': game, 'method': method, 'shiny': 'Any',
                 'iv_min': [30] * 6, 'min_advances': 0, 'max_advances': 0xffffffff})
    for method in ('Wild 1', 'Wild 2', 'Wild 4', 'All Wild Methods'):
        for category in ('Grass', 'Surfing', 'OldRod', 'GoodRod', 'SuperRod', 'RockSmash'):
            key, encounter = next((key, value) for key, value in load_frlg_encounters('fr_nx').items() if key[1] == category)
            save(f'wild/{method}/{category}', {**wild, 'method': method, 'category': category, 'location': key[0],
                 'pokemon': get_species_name(encounter['slots'][0]['species']), 'shiny': 'Any', 'iv_min': [31] * 6,
                 'min_advances': 0, 'max_advances': 0xffffffff})
    for method in ('Static 1', 'Static 4'):
        save(f'roamer/{method}', {**starter, 'pokemon': 'Entei', 'category': 'Roaming', 'method': method,
             'iv_min': [28, 6, 0, 0, 0, 0], 'iv_max': [31, 7, 0, 0, 0, 0], 'shiny': 'Square', 'min_advances': 0, 'max_advances': 0xffffffff})
    save('empty', {**wild, 'iv_min': [31] * 6, 'iv_max': [31] * 6})
    save('no-route', {**wild, 'min_advances': 0, 'max_advances': 0,
                    'iv_min': [30, 28, 31, 31, 31, 30], 'iv_max': [30, 28, 31, 31, 31, 30]})
    save('work-limit', {**wild, 'max_iv_combinations': 1})
    for key, value in [('game','invalid'),('tid',-1),('sid',65536),('min_advances',-1),('max_advances',-1),
            ('initial_seed_result_count',0),('max_iv_combinations',0),('seed_mode',10),('iv_min',[1]),
            ('iv_max',[32]*6),('pokemon','Missing'),('pokemon','387'),('dunsparce_three_segment',1),
            ('method','missing'),('shiny','missing'),('nature','missing'),('gender','missing'),('hidden_type','missing')]:
        save(f'invalid/{key}/{value}', {**starter,key:value}, validate=True)
    for seed in ('', '0x10000', 'XYZ', ' 0x00aF ', 'FFFFFFFF'):
        save(f'direct/seed/{seed}', {**starter,'direct_mode':True,'direct_seed':seed,'direct_advances':1})
    for seed in ('00000000', '00_F', '+001', '-000', '0x_F', '0x00AF', '0x00000000'):
        save(f'direct/seed-boundary/{seed}', {**starter,'direct_mode':True,'direct_seed':seed,'direct_advances':1})
    for advances in (0xffffffff, 0x100000000, 0x100000001):
        save(f'direct/advance-boundary/{advances}', {**starter,'direct_mode':True,'direct_seed':'0000','direct_advances':advances})
    output = {'reference_revision': REVISION, 'normalization': ['frlg.validate.result.source is separately checked as native asset location'], 'cases': rows}
    destination = ROOT / 'tests/fixtures/frlg-cpp-planner-reference.json'
    if destination.exists():
        previous = json.loads(destination.read_text(encoding='utf-8'))
        by_id = {row['id']: row for row in rows}
        for row in previous['cases']:
            assert by_id[row['id']] == row, f'Refusing to change existing golden result: {row["id"]}'
    destination.write_text(json.dumps(output,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print(f'Froze {len(rows)} full planner responses from {REVISION}')
