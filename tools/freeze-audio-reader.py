"""Freeze the existing PCM single/batch decoder and cursor atomicity from Git."""
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
from urllib.error import HTTPError
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/audio-reader-reference.zip'
blobs, cases = {}, []


def blob(data):
    key = hashlib.sha256(data).hexdigest(); blobs[key] = data; return key


def entry(sequence=11, **extra):
    value = dict(session='one', sequence=sequence, skipped=0, timestamp_ns=1_000_000_000,
        received_ns=1_000_000_001, sample_rate=96000, channels=1, frames=960,
        discontinuity=False, timestamp_error=False, silent=False)
    value.update(extra); return value


def response(entries=None, body=None, **extra):
    if body is None:
        metadata = json.dumps(dict(version=1, blocks=entries), separators=(',', ':')).encode()
        body = struct.pack('<I', len(metadata)) + metadata + b'\0' * sum(max(0, item['frames'] * item['channels'] * 4) for item in entries)
    value = dict(status=200, headers={'X-Audio-Format': 'f32le-batch-v1'}, body=blob(body)); value.update(extra); return value


with tempfile.TemporaryDirectory(prefix='audio-reader-oracle-') as temporary:
    frozen = Path(temporary)
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/clients'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source: source.extractall(frozen)
    sys.path.insert(0, str(frozen / 'runtime/clients'))
    from audio import Audio

    source = dict(status='connected', session='one', sampleRate=96000, channels=1, format='f32le', baseUrl='http://127.0.0.1:1', token='test', batchVersion=1)

    def freeze(identifier, responses, operations=None, descriptor=None, cursor=10):
        responses = list(responses); sent = []; pending = list(responses)
        reader = Audio(descriptor or source); reader.cursor = cursor
        def open_response(request, timeout):
            sent.append(dict(query=request.full_url.split('?', 1)[1], authorization=request.get_header('Authorization')))
            wire = pending.pop(0)
            data = io.BytesIO(blobs[wire['body']]); data.status = wire['status']; data.headers = wire['headers']
            if wire['status'] >= 400: raise HTTPError(request.full_url, wire['status'], 'mock error', wire['headers'], data)
            return data
        reader.opener.open = open_response
        output = []
        for operation in operations or [dict(method='batch', max_blocks=64) for _ in responses]:
            try:
                if operation['method'] == 'batch': result = reader.read_many(max_blocks=operation['max_blocks'])
                else: result = reader.read(next_block=operation['method'] != 'latest')
                def encode(block):
                    value = dict(block.__dict__); value['pcm'] = blob(value['pcm']); return value
                result = [encode(block) for block in result] if isinstance(result, list) else encode(result) if result else None
                output.append(dict(result=result, cursor=reader.cursor))
            except Exception as error:
                output.append(dict(error=dict(type=type(error).__name__, message=str(error)), cursor=reader.cursor))
        cases.append(dict(id=identifier, descriptor=descriptor or source, cursor=cursor, responses=responses,
            operations=operations or [dict(method='batch', max_blocks=64) for _ in responses], expected=dict(results=output, requests=sent)))

    freeze('batch-order-flags', [response([entry(), entry(12, discontinuity=True, timestamp_error=True, silent=True)])])
    mutations = [dict(sequence=18), dict(session='another'), dict(channels=2), dict(sample_rate=48000), dict(frames=0),
        dict(skipped=1), dict(silent=1), dict(sequence=17.0), dict(timestamp_ns='1000')]
    freeze('cursor-atomic-after-overrun', [response([entry(14, skipped=3), entry(15)]), *[response([entry(16), entry(17, **mutation)]) if 'sequence' not in mutation else response([entry(16), entry(**mutation)]) for mutation in mutations], response([entry(16)])])
    for name, wire in [('empty', response([], status=204)), ('wrong-format', response([entry()], headers={'X-Audio-Format': 's16'})),
        ('missing-format', response([entry()], headers={})), ('empty-list', response([])), ('short-prefix', response(body=b'123')),
        ('zero-prefix', response(body=b'\0' * 4)), ('oversize-metadata', response(body=struct.pack('<I', 65537))),
        ('bad-json', response(body=struct.pack('<I', 2) + b'xx')), ('trailing', response(body=blobs[response([entry()])['body']] + b'extra')),
        ('truncated', response(body=blobs[response([entry()])['body']][:-1])), ('oversize-body', response(body=b'\0' * (16 * 1024 * 1024 + 65541)))]:
        freeze(name, [wire])
    for status in (400, 401, 409, 503, 500): freeze('http-' + str(status), [response(body=b'error', status=status)])
    freeze('invalid-batch-sizes', [], [dict(method='batch', max_blocks=value) for value in (0, 65, True, 1.5)])
    freeze('limit-mismatch', [response([entry(), entry(12)])], [dict(method='batch', max_blocks=1)])
    headers = {'X-Audio-Format': 'f32le'}
    names = dict(session='Session', sequence='Sequence', skipped='Skipped', timestamp_ns='Timestamp-Ns', received_ns='Received-Ns', sample_rate='Sample-Rate', channels='Channels', frames='Frames', discontinuity='Discontinuity', timestamp_error='Timestamp-Error', silent='Silent')
    for key, value in entry().items(): headers['X-Audio-' + names[key]] = str(int(value)) if isinstance(value, bool) else str(value)
    single = response(body=b'\0' * 3840, headers=headers)
    freeze('latest-single', [single], [dict(method='latest')])
    freeze('old-runtime-single', [single], descriptor={**source, 'batchVersion': 0})
    freeze('single-missing-header', [{**single, 'headers': {key: value for key, value in headers.items() if key != 'X-Audio-Frames'}}], [dict(method='next')])
    freeze('single-wrong-format', [{**single, 'headers': {**headers, 'X-Audio-Format': 's16'}}], [dict(method='next')])
    freeze('single-loss-mismatch', [{**single, 'headers': {**headers, 'X-Audio-Skipped': '2'}}], [dict(method='next')])

result = dict(reference_revision=REVISION, cases=cases)
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: prior = json.loads(previous.read('reference.json'))
    current = {row['id']: row for row in cases}
    for row in prior['cases']: assert current[row['id']] == row, 'Refusing changed audio reader oracle: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    for name, data in [('reference.json', (json.dumps(result, ensure_ascii=False, separators=(',', ':')) + '\n').encode()), *[(f'blobs/{key}', value) for key, value in sorted(blobs.items())]]:
        info = zipfile.ZipInfo(name, date_time=(2026, 10, 14, 0, 0, 0)); info.compress_type = zipfile.ZIP_DEFLATED; output.writestr(info, data)
print(f'Frozen {len(cases)} PCM reader sessions / {sum(len(row["operations"]) for row in cases)} reads; {DESTINATION.stat().st_size} bytes')
