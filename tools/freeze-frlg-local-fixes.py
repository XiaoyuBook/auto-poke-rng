"""Record the preserved shiny regressions using only their Python Git objects.

The native replay consumes actual observed getter/EXTERN samples. Real stat/IV
callbacks remain native in that replay; encounter stubs cannot hide a mismatch.
"""
import copy
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '7aa8bc6b61213a09cbb5c4264aa6b3082ddf9c70'
DESTINATION = ROOT / 'tests/fixtures/frlg-local-fixes-reference.zip'
CORPUS = Path(os.environ.get('FRLG_SCRIPT_CORPUS', ROOT.parent / 'auto-poke-rng-scripts/bundles/frlg-automation/files'))
assert CORPUS.is_dir(), 'The audited FRLG script corpus is required; no skipped reference tests'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python',
    'tests/frlg-shiny-policy.py', 'tests/frlg-summary-shiny.py',
    'tests/fixtures/frlg-golbat-plan.json', 'tests/fixtures/frlg-starter-plan.json'], cwd=ROOT)
blobs, cases, parsed, source_spans = {}, [], {}, {}


def blob(data):
    key = hashlib.sha256(data).hexdigest()
    blobs[key] = data
    return key


with tempfile.TemporaryDirectory(prefix='frlg-local-oracle-') as temporary:
    frozen = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    os.environ['FRLG_SCRIPT_CORPUS'] = str(CORPUS)
    os.environ['AUTO_POKE_FRLG_DATA'] = str(frozen / 'isolated-data')
    sys.path[:0] = [str(frozen / 'runtime/python'), str(frozen / 'runtime/python/frlg_planner')]
    from easycon.native.engine import ScriptProgram
    from easycon.native.parser import parse_text

    def remember(text, source='<script>', **kwargs):
        unit = parse_text(text, source, **kwargs)
        parsed[source] = unit
        return unit

    def statement_text(statement, unit):
        original = unit if statement.location.source == unit.source else parsed[statement.location.source]
        # A probe may replace the main statement tuple but keeps its source text.
        key = (original.source, original.text)
        if key not in source_spans:
            original = parse_text(original.text, original.source, library=original.library)
            starts = [item.location.line for item in original.statements]
            lines = original.text.splitlines()
            source_spans[key] = {line: '\n'.join(lines[line - 1:end - 1])
                                 for line, end in zip(starts, [*starts[1:], len(lines) + 1])}
        return source_spans[key][statement.location.line]

    original_run = ScriptProgram.run

    def record(program, **kwargs):
        unit = program.ast.main
        text = '\n'.join(statement_text(statement, unit) for statement in unit.statements)
        row = {'id': str(len(cases)), 'text': blob(text.encode()), 'libraries': {}, 'project': {},
               'samples': [], 'output': [], 'device': [], 'waits': []}
        for library in program.ast.libraries:
            row['libraries'][Path(library.source).name] = blob(library.text.encode())
        if program.ast.libraries:
            project = Path(program.ast.libraries[0].source).parent.parent
            for file in project.glob('*.json'):
                if file.name != 'plan.json':
                    row['project'][file.name] = blob(file.read_bytes())
        captured = dict(kwargs)
        output = kwargs.get('output')

        def emit(value):
            row['output'].append(value)
            if output:
                output(value)

        captured['output'] = emit
        callbacks = {}
        for name, handler in (kwargs.get('extern_functions') or {}).items():
            def extern(*args, name=name, handler=handler):
                value = handler(*args)
                module = getattr(handler, '__module__', '')
                native = module in ('automation.frlg_compute_runtime', 'automation.frlg_data_runtime')
                row['samples'].append({'kind': 'extern', 'name': name, 'args': list(args), 'result': value, 'native': native})
                return value
            callbacks[name] = extern
        captured['extern_functions'] = callbacks
        getters = {}
        for name, handler in (kwargs.get('external_getters') or {}).items():
            def getter(name=name, handler=handler):
                value = handler()
                row['samples'].append({'kind': 'getter', 'name': name, 'result': value})
                return value
            getters[name] = getter
        captured['external_getters'] = getters
        pad = kwargs.get('gamepad')
        if pad:
            class Pad:
                def click_buttons(self, key, duration_ms, cancel_event=None):
                    row['device'].append(['click_buttons', key, duration_ms])
                    return pad.click_buttons(key, duration_ms, cancel_event=cancel_event)
            captured['gamepad'] = Pad()
        waiter = kwargs.get('waiter')
        if waiter:
            def wait(duration, *args):
                row['waits'].append(duration)
                return waiter(duration, *args)
            captured['waiter'] = wait
        result = original_run(program, **captured)
        row['result'] = result
        cases.append(copy.deepcopy(row))
        return result

    ScriptProgram.run = record
    suite = unittest.TestSuite()
    for name in ('frlg-shiny-policy', 'frlg-summary-shiny'):
        spec = importlib.util.spec_from_file_location(name, frozen / 'tests' / (name + '.py'))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        if hasattr(module, 'parse_text'):
            module.parse_text = remember
        suite.addTests(unittest.defaultTestLoader.loadTestsFromModule(module))
    result = unittest.TextTestRunner().run(suite)
    assert result.wasSuccessful() and not result.skipped, 'Preserved Python regression suite must pass completely'

payload = {'reference_revision': REVISION, 'python_tests': result.testsRun, 'cases': cases,
           'comparison': 'Exact output, key durations, waits, observed getters and EXTERN calls; native stat/IV callbacks remain real'}
packed = io.BytesIO()
with zipfile.ZipFile(packed, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as output:
    for name, data in [('reference.json', json.dumps(payload, ensure_ascii=False, separators=(',', ':')).encode()),
                       *[(f'blobs/{key}', data) for key, data in sorted(blobs.items())]]:
        entry = zipfile.ZipInfo(name, date_time=(2026, 10, 14, 0, 0, 0))
        entry.compress_type = zipfile.ZIP_DEFLATED
        output.writestr(entry, data)
if DESTINATION.exists():
    assert DESTINATION.read_bytes() == packed.getvalue(), 'Refusing changed local-fix expectations'
else:
    DESTINATION.write_bytes(packed.getvalue())
print(f'Frozen {len(cases)} shiny-policy probes from {result.testsRun} passing Python regressions')
