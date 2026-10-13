"""Development-only C++ differential driver. The production app never imports this.

Expected data is the pre-migration, pinned 467-case corpus, never native output.
Python retains only the not-yet-migrated route/planner wrapper in this first phase.
"""
import atexit
import importlib.util
import json
import os
from pathlib import Path
import random
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
executable = Path(os.environ.get('AUTO_POKE_RUNTIME', ROOT / 'runtime/bin/Release/poke-runtime.exe'))
spec = importlib.util.spec_from_file_location('reference_cases', ROOT / 'tests/frlg-compute-cases.py')
reference = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reference)
rng = reference.rng
original = {name: getattr(rng, name) for name in (
    'search_static', 'search_wild', 'search_bugged_roamer', 'recover_pokerng_iv',
    'build_sorted_initial_seeds', 'iter_iv_combinations', 'get_hidden_power',
    'pokerng_jump', 'pokerng_distance')}
child = subprocess.Popen([str(executable), '--role', 'rng'], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding='utf-8')
atexit.register(child.kill)
ready = json.loads(child.stdout.readline())
assert ready['event'] == 'runtime.ready', ready
counter = 0


def host_call(method, params):
    global counter
    counter += 1
    child.stdin.write(json.dumps({'version': 1, 'id': counter, 'method': method, 'params': params}) + '\n')
    child.stdin.flush()
    line = child.stdout.readline()
    assert line, f'native host exited: {child.stderr.read()}'
    reply = json.loads(line)
    assert reply['id'] == counter, reply
    if not reply['ok']:
        raise ValueError(reply['error']['message'])
    return reply['result']


def call(operation, **params):
    return host_call('frlg.compute', {'operation': operation, **params})


def search(operation, iv_min, iv_max, method, tsv, *, gender_ratio=127,
           bugged_roamer=False, filter_obj=None, iv_total=None, cancel_check=None,
           encounter_slots=None, encounter_type=0):
    if cancel_check and cancel_check():
        return []
    filt = {name: getattr(filter_obj, name) for name in filter_obj.__slots__} if filter_obj else {}
    if isinstance(filt.get('natures'), set):
        filt['natures'] = sorted(filt['natures'])
    return call(operation, iv_min=iv_min, iv_max=iv_max, method=method, tsv=tsv,
                gender_ratio=gender_ratio, bugged_roamer=bugged_roamer, filter=filt,
                iv_total=iv_total, encounter_slots=encounter_slots or [], encounter_type=encounter_type)


def static(iv_min, iv_max, method, tsv, gender_ratio=127, **kwargs):
    return search('static', iv_min, iv_max, method, tsv, gender_ratio=gender_ratio, **kwargs)


def wild(iv_min, iv_max, method, tsv, encounter_slots, encounter_type=0, **kwargs):
    return search('wild', iv_min, iv_max, method, tsv, encounter_slots=encounter_slots,
                  encounter_type=encounter_type, **kwargs)


def roamer(iv_min, iv_max, method, tsv, gender_ratio=127, **kwargs):
    return search('roamer', iv_min, iv_max, method, tsv, gender_ratio=gender_ratio, **kwargs)


# This fails on the old binary before any implementation exists.
assert call('jump', seed=0, advances=1) == 0x6073
randomizer = random.Random(0xC0FFEE)
for seed, distance in [(0, 0), (0xffffffff, 0xffffffff), (0x80000000, 0x80000000)] + [
        (randomizer.randrange(2**32), randomizer.randrange(2**32)) for _ in range(100)]:
    expected = original['pokerng_jump'](seed, distance)
    assert call('jump', seed=seed, advances=distance) == expected
    assert call('distance', start=seed, end=expected) == original['pokerng_distance'](seed, expected)

totals = {}
for method in [rng.METHOD_1, rng.METHOD_2, rng.METHOD_4]:
    for total in [0, 178, 185, 186, 187]:
        kw = dict(iv_total=total, filter_obj=rng.SearcherFilter(shiny=3))
        totals[method, total] = reference.digest(list(original['search_static'](
            [30] * 6, [31] * 6, method, 38448, **kw)))

rng.search_static = static
rng.search_wild = wild
rng.search_bugged_roamer = roamer
reference.utils.search_static = static
reference.utils.search_wild = wild
reference.utils.search_bugged_roamer = roamer
rng.recover_pokerng_iv = lambda hp, atk, defense, spa, spd, spe, method: call(
    'recover', ivs=[hp, atk, defense, spa, spd, spe], method=method)
rng.build_sorted_initial_seeds = lambda: call('initial_index')
rng.iter_iv_combinations = lambda lo, hi, total=None: call('iv_combinations', iv_min=lo, iv_max=hi, iv_total=total)
rng.get_hidden_power = lambda ivs: call('hidden_power', ivs=ivs)
reference.utils._iv_total_counts = lambda lo, hi: call('iv_counts', iv_min=lo, iv_max=hi)
from automation.planner import SeedModeSelection


def initial_seed(game, target_seed, result_count=10, offset=0, settings=None, **kwargs):
    from automation.seed_modes import settings_to_seed_mode
    result = host_call('frlg.initial', dict(game=game, target_seed=target_seed, result_count=result_count,
                       offset=offset, seed_mode=settings_to_seed_mode(settings) if settings else None))
    return [reference.utils.InitialSeedResult(**{**r, 'settings': reference.utils.GameSettings(**r['settings'])}) for r in result]


def exact_seed(game, seed, requested_mode=None):
    r = host_call('frlg.exact_seed', dict(game=game, seed=seed, seed_mode=requested_mode))
    return SeedModeSelection(**{**r, 'settings': reference.utils.GameSettings(**r['settings'])})


reference.utils.initial_seed = initial_seed
reference.select_seed_mode_for_seed = exact_seed
expected = json.loads((ROOT / 'tests/fixtures/frlg-compute-reference.json').read_text())
actual = reference.corpus()
assert actual.keys() == expected.keys()
for name in expected:
    assert actual[name] == expected[name], (name, actual[name], expected[name])

# Same-process repeat and cold-process corpus require the same ordered results.
args = ([30] * 6, [31] * 6, rng.METHOD_1, 38448)
assert static(*args) == static(*args)
assert static([31] * 6, [30] * 6, rng.METHOD_1, 0) == []
for method in [rng.METHOD_1, rng.METHOD_2, rng.METHOD_4]:
    for total in [0, 178, 185, 186, 187]:
        kw = dict(iv_total=total, filter_obj=rng.SearcherFilter(shiny=3))
        assert reference.digest(static(*args[:2], method, 38448, **kw)) == totals[method, total]

child.stdin.write(json.dumps({'version': 1, 'id': counter + 1, 'method': 'shutdown'}) + '\n')
child.stdin.flush()
assert json.loads(child.stdout.readline())['ok']
assert child.wait(timeout=5) == 0
assert child.stderr.read() == ''
print(f'C++ kernels: all {len(expected)} frozen corpus cases and 103 jump/distance pairs passed; {counter} JSONL calls')
