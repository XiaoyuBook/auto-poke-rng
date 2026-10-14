"""Freeze production delay/TID command results from the pre-migration Git tree.

Only the deterministic utility commands are invoked; hardware and real-time
automation are outside this fixture. Existing expected rows must not change.
"""
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/bdsp-utilities-reference.zip'
cases = []

with tempfile.TemporaryDirectory(prefix='bdsp-utilities-oracle-') as temporary:
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(temporary)
    sys.path.insert(0, str(Path(temporary) / 'runtime/python'))
    import automation_host as host

    def record(identifier, config):
        events = []
        session = host.Session(config, lambda **event: events.append(event))
        try:
            session.run()
            assert len(events) == 1 and events[0]['event'] == 'result', events
            expected = {'result': host.serialize(events[0]['result'])}
        except Exception as error:
            expected = {'error': {'type': type(error).__name__, 'message': str(error)}}
        cases.append({'id': identifier, 'config': config, 'expected': expected})

    def delay(identifier, config=None, samples=None):
        record('delay/' + identifier, {'command': 'delay-estimate', 'profile': {
            'config': config or {}, 'samples': samples if samples is not None else []}})

    strategies = ['fixed', 'last', 'mode', 'median', 'mean', 'ema', 'trimmed_mean', 'dense_interval', 'rolling_mean', 'ewma']
    histories = {
        'empty': [],
        'single': [[100]],
        'half': [[100], [101]],
        'tie': [[100], [102], [104]],
        'weights': [[1451, 1452, 1453], [1452]],
        'trim': [[0, 20], [10], [11], [12], [100]],
        'window': [[1300], [1400], [], [1450, 1451], [1500]],
        'extremes': [[0, 4294967295], [2147483647], [2147483648]],
        'normalize': [['1452', 1451, 1452, -1, None, True, 1453.9, '  +１_４５４\u3000', {}, [], 'bad']],
    }
    for strategy in strategies:
        for policy in ['ignore', 'weighted']:
            for identifier, samples in histories.items():
                delay(f'{strategy}/{policy}/{identifier}', {'strategy': strategy, 'baseline_delay': 102,
                    'multi_candidate_policy': policy, 'window_size': 5, 'dense_interval_width': 2},
                    [{'candidates': value, 'round_number': i + 1} for i, value in enumerate(samples)])
    for strategy in strategies:
        delay(strategy + '/exclusions', {'strategy': strategy, 'multi_candidate_policy': 'weighted', 'window_size': 2}, [
            {'candidates': [80], 'round_number': 1}, {'candidates': [100], 'round_number': 2, 'excluded': True},
            {'candidates': [], 'round_number': 3}, {'candidates': [120, 121], 'round_number': 4},
            {'candidates': [140], 'round_number': 5}, {'candidates': [160], 'round_number': 6}])
    rng = random.Random(731)
    for index in range(160):
        delay('random-' + str(index), {'strategy': rng.choice(strategies), 'baseline_delay': rng.randrange(3000),
            'multi_candidate_policy': rng.choice(['ignore', 'weighted']), 'window_size': rng.randrange(1, 12),
            'ewma_alpha': rng.choice([0.1, 0.3333333333333333, 0.25, 0.5, 0.9, 1.0]),
            'dense_interval_width': rng.randrange(10)}, [
                {'candidates': [rng.randrange(-10, 3000) for _ in range(rng.randrange(8))],
                 'round_number': i, 'excluded': rng.random() < 0.12} for i in range(rng.randrange(18))])
    config_cases = [
        {'strategy': ' MEAN\u3000'}, {'strategy': '\u2003EwMa\u00a0'}, {'multi_candidate_policy': ' WEIGHTED '},
        {'strategy': 'unknown'}, {'strategy': None}, {'multi_candidate_policy': 'bad'},
        {'baseline_delay': -1}, {'window_size': 0}, {'dense_interval_width': -1},
        {'baseline_delay': '  +１_００ '}, {'window_size': True}, {'window_size': 2.9},
        {'baseline_delay': None}, {'baseline_delay': []}, {'baseline_delay': '1.2'},
        {'ewma_alpha': 0}, {'ewma_alpha': 1.1}, {'ewma_alpha': True}, {'ewma_alpha': None},
        {'ewma_alpha': '1/3'}, {'ewma_alpha': ' １_２ / ２_４ '}, {'ewma_alpha': '1e-2'},
        {'ewma_alpha': '.125'}, {'ewma_alpha': '1.'}, {'ewma_alpha': '1e+0'},
        {'ewma_alpha': '1/0'}, {'ewma_alpha': 'Infinity'}, {'ewma_alpha': 'NaN'},
        {'ewma_alpha': []}, {'ewma_alpha': '0.000_001'}, {'extra': 1},
    ]
    for index, config in enumerate(config_cases):
        delay('config-' + str(index), {'strategy': 'ema', **config}, [{'candidates': [99]}, {'candidates': [102]}])
    for index, value in enumerate([None, True, 15, '1021', {'20': 1, '30': 2}, [False, None, '1__2', '_1', '1_', '0x10', '-0.1']]):
        delay('candidate-type-' + str(index), {'strategy': 'mean'}, [{'candidates': value}])
    metadata = [
        {'round_number': -1}, {'round_number': True}, {'round_number': None}, {'round_number': '１_２'},
        {'round_number': 2.9}, {'excluded': 'false'}, {'excluded': 0}, {'observed_at': 0},
        {'observed_at': ''}, {'observed_at': '  '}, {'observed_at': 'not-a-time'}, {'extra': 1},
    ]
    timestamps = ['2026-10-14T12:13:14.123Z', '2026-10-14 12:13:14+08:00', '20261014', '2026-10-14',
        '2024-02-29', '2025-02-29', '2026-13-01', '2026-01-32', '0000-01-01', '9999-12-31',
        '2026-W01-1', '2026W011', '2026-W01', '2026-W54-1', '2026-W53-7', '2025-W53-1',
        '2026-10-14中12:13:14', '20261014T121314,1234567', '2026-10-14T12', '2026-10-14T12.5',
        '2026-10-14T12:13', '2026-10-14T24:00', '2026-10-14T12:60', '2026-10-14T12:13:60',
        '2026-10-14T12:13:14+24:00', '2026-10-14T12:13:14+08:99', '2026-10-14T12:13:14+08:00:00.5',
        '2026-10-14T', '2026-10-14Z', '2026-10-14T12Zbad', '2026-10-14T12+08', '２０２６-１０-１４']
    metadata += [{'observed_at': value} for value in timestamps]
    for index, sample in enumerate(metadata):
        delay('metadata-' + str(index), {'strategy': 'mean'}, [{'candidates': [100], **sample}])

    seeds = [['40000000', '00000000', '40000000', '00000000'], ['FFFFFFFF'] * 4,
        ['0'] * 4, ['80000000', '0', '0', '0'], ['1', '2', '3', '4']]
    for index, seed in enumerate(seeds):
        for limit in [-2, -1, 0, 1, 4, 1023, 1024, 4097]:
            record(f'tid/edge-{index}-{limit}', {'command': 'tid-preview', 'seed': seed, 'frame_threshold': limit})
    for index in range(40):
        record('tid/random-' + str(index), {'command': 'tid-preview', 'seed': [f'{rng.getrandbits(32):08X}' for _ in range(4)],
            'frame_threshold': rng.randrange(300)})
    for index, seed in enumerate([[], ['0'], ['0'] * 5, [''] * 4, ['0x'] * 4, ['100000000'] * 4,
            ['-1'] * 4, ['0_1'] * 4, ['１２'] * 4, ['G'] * 4, [' 0x0123\u3000'] * 4, [None] * 4, [1] * 4]):
        record('tid/invalid-' + str(index), {'command': 'tid-preview', 'seed': seed, 'frame_threshold': 2})
    for index, limit in enumerate([None, '10', 1.5, True, False]):
        record('tid/range-type-' + str(index), {'command': 'tid-preview', 'seed': seeds[0], 'frame_threshold': limit})
    record('tid/ui-upper-bound', {'command': 'tid-preview', 'seed': ['12345678', '9ABCDEF0', '11111111', '22222222'], 'frame_threshold': 250000})
    record('tid/command-before-kind', {'command': 'tid-preview', 'kind': 'tid', 'seed': seeds[0], 'frame_threshold': 4})
    record('delay/command-before-kind', {'command': 'delay-estimate', 'kind': 'tid', 'profile': {'config': {}, 'samples': []}})

document = {'reference_revision': REVISION, 'random_seed': 731, 'cases': cases}
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous:
        old = json.loads(previous.read('reference.json'))
    by_id = {row['id']: row for row in cases}
    for row in old['cases']:
        assert by_id[row['id']] == row, 'Frozen expectation changed: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    info = zipfile.ZipInfo('reference.json', date_time=(2026, 10, 13, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    output.writestr(info, json.dumps(document, ensure_ascii=False, separators=(',', ':')).encode())
print(f'Frozen {len(cases)} commands; {DESTINATION.stat().st_size} bytes')
