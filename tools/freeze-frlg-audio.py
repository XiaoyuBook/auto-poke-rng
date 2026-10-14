"""Freeze the log-only audio experiment: PCM, results, gates and trace clocks."""
import copy
from dataclasses import asdict, replace
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch
import wave
import zipfile

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/frlg-audio-reference.zip'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'runtime/clients', 'runtime/assets/frlg-audio'], cwd=ROOT)
blobs, cases, traces = {}, [], []


def blob(contents):
    key = hashlib.sha256(contents).hexdigest(); blobs[key] = contents; return key


def pcm(samples, rate):
    samples = np.asarray(samples, dtype='<f4')
    return dict(blob=blob(samples.tobytes()), sample_rate=rate, channels=1 if samples.ndim == 1 else samples.shape[1], frames=len(samples))


with tempfile.TemporaryDirectory(prefix='audio-oracle-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source: source.extractall(frozen)
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/clients')]
    import frlg_audio_diagnostic as old
    from audio import AudioBlock
    assets = frozen / 'runtime/assets/frlg-audio'
    original = old.load_reference(assets / 'shiny-effect-original.wav')
    enhanced = old.load_reference(assets / 'shiny-effect-enhanced.wav')
    references = {name: blob((assets / name).read_bytes()) for name in ('shiny-effect-original.wav', 'shiny-effect-enhanced.wav')}
    original_samples, rate = original

    def freeze(identifier, kind, params, run):
        try: expected = dict(result=run())
        except Exception as error: expected = dict(error=dict(type=type(error).__name__, message=str(error)))
        cases.append(dict(id=identifier, kind=kind, params=params, expected=expected))

    for name, samples, sample_rate in [('original', original_samples, rate), ('gain', original_samples * .2, rate),
        ('anti-phase', np.stack([original_samples[:, 0], -original_samples[:, 0]], axis=1), rate),
        ('mono', original_samples[:, 0], rate), ('silence', np.zeros((4000, 2)), 8000),
        ('tiny', np.zeros(255), 8000), ('exact-window', np.arange(256, dtype=np.float32) / 256, 8000),
        ('impulse', np.eye(1, 800, 256).reshape(-1), 8000)]:
        desc = pcm(samples, sample_rate)
        def features(samples=samples, sample_rate=sample_rate):
            values = old.spectral_features(samples, sample_rate)
            return dict(shape=list(values.shape), blob=blob(values.astype('<f4').tobytes()))
        freeze('features-' + name, 'features', desc, features)
    for sample_rate in (8000, 11025, 22050, 44100, 48000, 96000, 192000):
        count = int(len(original_samples) * sample_rate / rate)
        samples = np.stack([np.interp(np.arange(count) * rate / sample_rate, np.arange(len(original_samples)), original_samples[:, i]) for i in range(2)], axis=1).astype('<f4')
        freeze('resampling-' + str(sample_rate), 'score', dict(actual=pcm(samples, sample_rate), reference='original'),
            lambda samples=samples, sample_rate=sample_rate: list(old.template_score(samples, sample_rate, *original)))
    base_noise = np.random.default_rng(42).normal(0, .003, (rate * 15, 2)).astype('<f4')
    sounds = base_noise.copy()
    for offset in (.5, 10.5, 13.005):
        start = round(offset * rate); sounds[start:start + len(original_samples)] += original_samples
    noise_desc, sound_desc = pcm(base_noise, rate), pcm(sounds, rate)

    def blocks(samples, sample_rate=rate, channels=2):
        samples = np.asarray(samples, dtype='<f4').reshape(-1, channels)
        result = []
        for start in range(0, len(samples), sample_rate // 100):
            part = samples[start:start + sample_rate // 100]
            stamp = 1_000_000_000 + start * 1_000_000_000 // sample_rate
            result.append(AudioBlock('one', len(result) + 1, stamp, stamp, sample_rate, channels, len(part), 0, False, False, False, part.tobytes()))
        return result

    def window(identifier, desc, samples, start=1_000_000_000, end=3_000_000_000, edits=None, drop=None, reference=True, comparison=False, failure=None):
        values = blocks(samples, desc['sample_rate'], desc['channels'])
        for edit in edits or []:
            index, changes = edit['index'], edit['changes']; values[index] = replace(values[index], **changes)
        if drop: values = values[drop[0]:drop[1]]
        params = dict(actual=desc, start=start, end=end, edits=edits or [], drop=drop, reference=reference, comparison=comparison, failure=failure)
        freeze(identifier, 'window', params, lambda: old.evaluate_window(values, start, end, original if reference else None, failure, enhanced if comparison else None))
        return values, params

    window('opponent-with-comparison', sound_desc, sounds, comparison=True)
    window('noise', noise_desc, base_noise)
    window('late-opponent', sound_desc, sounds, start=10_000_000_000, end=14_000_000_000)
    window('post-cutoff-excluded', sound_desc, sounds, start=3_000_000_000, end=11_000_000_000)
    window('partial-packet-cutoff', sound_desc, sounds, end=1_505_000_000)
    for frequency in (100, 1000, 2000):
        tone = (.25 * np.sin(2 * np.pi * frequency * np.arange(rate * 2) / rate)).astype('<f4')
        samples = np.stack([tone, tone], axis=1)
        window('periodic-tone-' + str(frequency), pcm(samples, rate), samples)
    for name, desc, samples in [('silence', pcm(np.zeros((rate * 2, 2)), rate), np.zeros((rate * 2, 2))),
        ('quiet', pcm(np.full((rate * 2, 2), .0001), rate), np.full((rate * 2, 2), .0001))]:
        window(name, desc, samples)
    window('missing-reference', sound_desc, sounds, reference=False)
    window('source-failure-precedes-blocks', sound_desc, sounds, failure='会话已变化')
    for flag, value in [('skipped', 3), ('discontinuity', True), ('timestamp_error', True), ('sample_rate', 44100), ('channels', 1), ('timestamp_ns', 1_000_000_000)]:
        window('broken-' + flag, sound_desc, sounds, edits=[dict(index=30, changes={flag: value})])
    for name, drop in [('head-missing', [30, None]), ('tail-missing', [0, 170]), ('all-missing', [0, 0])]:
        window(name, sound_desc, sounds, drop=drop)
    for frames in (0, 1, 255, 256, 6143):
        samples = original_samples[:frames]
        window('short-' + str(frames), pcm(samples, rate), samples, end=1_000_000_000 + frames * 1_000_000_000 // rate)
    for bad in (float('nan'), float('inf'), float('-inf')):
        samples = original_samples.copy(); samples[10, 0] = bad
        window('nonfinite-' + str(bad), pcm(samples, rate), samples, end=1_772_000_000)
    # Fix threshold-neighbour inputs from the legacy score, not native output.
    noise = np.random.default_rng(731).normal(0, .1, original_samples.shape).astype('<f4')
    for target in (.85 - .000002, .85 + .000002):
        low, high = 0., 10.
        for _ in range(30):
            middle = (low + high) / 2
            value = old.template_score(original_samples + noise * middle, rate, *original)[0]
            if value > target: low = middle
            else: high = middle
        samples = original_samples + noise * ((low + high) / 2)
        window('threshold-' + str(target), pcm(samples, rate), samples, end=1_000_000_000 + len(samples) * 1_000_000_000 // rate)
        # The window deliberately discards the sample exactly at its start.
        # Calibrate a second pair after that crop so the final business score,
        # not merely the uncropped kernel score, brackets the real threshold.
        low, high = 0., 10.
        for _ in range(30):
            middle = (low + high) / 2
            value = old.template_score((original_samples + noise * middle)[1:], rate, *original)[0]
            if value > target: low = middle
            else: high = middle
        samples = original_samples + noise * ((low + high) / 2)
        window('window-threshold-' + str(target), pcm(samples, rate), samples, end=1_000_000_000 + len(samples) * 1_000_000_000 // rate)
        assert cases[-1]['expected']['result']['result'] == ('candidate' if target > .85 else 'not_detected')

    # WAV metadata and PCM values come from the exact existing files or from
    # stdlib wave-generated mutations, including unsupported/empty inputs.
    for name in references:
        freeze('wav-' + name, 'reference', dict(blob=references[name]), lambda name=name: pcm(*old.load_reference(assets / name)))
    freeze('wav-missing', 'reference', dict(missing=True), lambda: old.load_reference(frozen / 'absent.wav'))
    for name, width, channels, sample_rate, frames, silent in [('8-bit', 1, 1, 8000, 4000, False), ('3-channel', 2, 3, 8000, 4000, False),
        ('low-rate', 2, 1, 4000, 2000, False), ('short', 2, 1, 8000, 1199, False), ('long', 2, 1, 8000, 24001, False),
        ('silent', 2, 1, 8000, 4000, True), ('mono-min', 2, 1, 8000, 1200, False), ('mono-max', 2, 1, 8000, 24000, False)]:
        stream = io.BytesIO()
        with wave.open(stream, 'wb') as writer:
            writer.setsampwidth(width); writer.setnchannels(channels); writer.setframerate(sample_rate)
            writer.writeframes(bytes([0 if silent else 1]) * frames * channels * width)
        contents = stream.getvalue(); file = frozen / (name + '.wav'); file.write_bytes(contents)
        freeze('wav-' + name, 'reference', dict(blob=blob(contents)), lambda file=file: pcm(*old.load_reference(file)))

    simple = {'lib/17_获取_野生目标.ecs': ['FUNC 甜甜香气(): INT', 'A', 'WAIT 10000', '$name = 识别抓捕对象名称优先OCR(85)', '$shiny = CheckCaptureShiny(25, 85)', 'A', 'RETURN 1', 'ENDFUNC']}
    variants = [('simple', simple)]
    for name, index, text in [('wrong-wait', 2, 'WAIT 11000'), ('other-button', 5, 'CALL 继续战斗()'), ('button-duration', 5, 'A 50 # 中文'),
        ('indented-FUNC', 0, ' FUNC 甜甜香气(): INT'), ('fullwidth-space', 0, 'FUNC\u3000甜甜香气(): INT')]:
        source = copy.deepcopy(simple); source['lib/17_获取_野生目标.ecs'][index] = text; variants.append((name, source))
    for name, text in [('early-A', 'A'), ('duplicate-OCR', '$other = 识别抓捕对象名称优先OCR(85)'), ('early-return', '    RETURN -1')]:
        source = copy.deepcopy(simple); source['lib/17_获取_野生目标.ecs'].insert(4, text); variants.append((name, source))
    for name, wait in [('碎岩', 8500), ('钓鱼', 5500)]:
        source = copy.deepcopy(simple); source['lib/17_获取_野生目标.ecs'][0] = f'FUNC {name}(): INT'; source['lib/17_获取_野生目标.ecs'][2] = f'WAIT {wait}'; variants.append((name, source))
    with zipfile.ZipFile(ROOT / 'tests/fixtures/frlg-generator-reference.zip') as generated:
        metadata = json.loads(generated.read('reference.json'))
        contents = generated.read('blobs/' + metadata['cases'][0]['files']['lib/17_获取_野生目标.ecs']).decode('utf8')
        variants.append(('real-generated-lib17', {'lib/17_获取_野生目标.ecs': contents.splitlines()}))
    for identifier, source in variants:
        freeze('gates-' + identifier, 'gates', dict(sources=source), lambda source=source: [asdict(gate) for gate in old.encounter_gates(source)])

    def trace(identifier, operations, source=simple, failure='音频源未连接或参考音效无效', samples=None):
        logs, history = [], []
        observer = old.AudioShinyDiagnostic(source, {'status': 'idle'}, None, logs.append)
        observer.failure = failure
        if samples is not None:
            observer.reference, observer.comparison = original, enhanced
            observer.blocks.extend(blocks(samples))
        for operation in operations:
            with patch.object(old.time, 'perf_counter_ns', return_value=operation['now']), patch.object(old.time, 'monotonic', return_value=0):
                action = operation.get('action', 'observe')
                if action == 'observe': observer.observe(SimpleNamespace(location=SimpleNamespace(source=operation.get('source', 'lib/17_获取_野生目标.ecs'), line=operation['line']), duration_ms=operation.get('duration')))
                elif action == 'expire': observer._expire_window()
                elif action == 'flush': observer._flush_ready(force=operation.get('force', False))
                elif action == 'close': observer.close()
                else: raise AssertionError(action)
            active = observer.active
            history.append(dict(number=observer.number, start_location=observer.start_location,
                active=[active[0], asdict(active[1]), active[2]] if active else None,
                jobs=[list(job) for job in observer.jobs], logs=list(logs)))
        traces.append(dict(id=identifier, sources=source, operations=operations, failure=failure,
            actual=sound_desc if samples is sounds else noise_desc if samples is base_noise else None, expected=history))

    def point(line, now, duration=None, **extra): return dict(line=line, now=now, duration=duration, **extra)
    trace('nested-and-cutoff', [point(3, 1_000_000_000), point(3, 1_000_000_000, 10000), point(3, 1_000_000_000, 10000),
        point(4, 2_000_000_000), point(350, 3_000_000_000, source='lib/20_识图_抓捕对象名称识别.ecs'),
        point(20, 5_000_000_000), point(5, 10_000_000_000), point(6, 11_000_000_000), dict(action='close', now=11_000_000_000)])
    trace('deadline-no-restart', [point(3, 1_000_000_000, 10000), dict(action='expire', now=14_800_000_000),
        point(3, 14_800_000_000, 10000), point(4, 15_000_000_000), point(6, 15_000_000_000), dict(action='close', now=15_000_000_000)])
    trace('second-round', [point(3, 1_000_000_000, 10000), point(6, 11_000_000_000), point(3, 12_000_000_000, 10000),
        point(6, 22_000_000_000), dict(action='close', now=22_000_000_000)])
    trace('cancel-before-window-finishes', [point(3, 1_000_000_000, 10000), dict(action='close', now=2_000_000_000)])
    source = copy.deepcopy(simple); source['lib/17_获取_野生目标.ecs'][5:5] = ['IF $shiny == 1', '    RETURN -1', 'ENDIF']
    trace('early-return', [point(3, 1_000_000_000, 10000), point(7, 11_000_000_000), dict(action='close', now=11_000_000_000)], source)
    for name, samples in [('positive', sounds), ('negative', base_noise)]:
        trace('short-' + name, [point(3, 1_000_000_000, 10000), point(6, 11_000_000_000), dict(action='close', now=11_000_000_000)], failure=None, samples=samples)
    trace('complete-positive', [point(3, 1_000_000_000, 10000), dict(action='expire', now=14_800_000_000), dict(action='close', now=14_800_000_000)], failure=None, samples=sounds)

result = dict(reference_revision=REVISION, numpy_version=np.__version__, references=references, cases=cases, traces=traces)
# Normalize tuples/NumPy scalars through JSON before comparing repeat captures.
result = json.loads(json.dumps(result, ensure_ascii=False, allow_nan=False))
if DESTINATION.exists():
    with zipfile.ZipFile(DESTINATION) as previous: prior = json.loads(previous.read('reference.json'))
    for group in ('cases', 'traces'):
        current = {row['id']: row for row in result[group]}
        for row in prior[group]: assert current[row['id']] == row, 'Refusing changed audio oracle: ' + row['id']
with zipfile.ZipFile(DESTINATION, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    for name, data in [('reference.json', (json.dumps(result, ensure_ascii=False, separators=(',', ':')) + '\n').encode()), *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
        entry = zipfile.ZipInfo(name, date_time=(2026, 10, 14, 0, 0, 0)); entry.compress_type = zipfile.ZIP_DEFLATED; output.writestr(entry, data)
print(f'Frozen {len(cases)} audio cases / {len(traces)} clock traces / {len(blobs)} PCM/WAV/feature blobs; {DESTINATION.stat().st_size} bytes')
