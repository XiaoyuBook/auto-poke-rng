"""Run immutable upstream contracts and all local contracts against proper oracles.

The upstream snapshot predates application progress/recording/starter extensions.
No tests or assertions are removed: each source is paired with its own contract,
and only external fixture paths are relocated in disposable test copies.
"""
import ast
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
UPSTREAM = ROOT / 'third_party/bdsp-automation-reference'
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'


def relocate(text):
    # These are test data locations, not expected values or assertions.
    replacements = {
        'Path(__file__).resolve().parents[2] / "script"': f'Path({str(UPSTREAM / "script")!r})',
        'Path(__file__).resolve().parents[2] / "third_party/bdsp-automation-reference/script"': f'Path({str(UPSTREAM / "script")!r})',
        'Path(__file__).parents[2] / "third_party/Project_Xs_CHN/src/xorshift.py"': f'Path({str(ROOT / "third_party/Project_Xs/src/xorshift.py")!r})',
        'Path(__file__).parents[2] / "third_party/Project_Xs/src/xorshift.py"': f'Path({str(ROOT / "third_party/Project_Xs/src/xorshift.py")!r})',
        "Path(__file__).parents[2]/'docs/evidence/bdsp-starter-controller-timing.json'": f'Path({str(ROOT / "docs/evidence/bdsp-starter-controller-timing.json")!r})',
    }
    updated = text
    for before, after in replacements.items():
        updated = updated.replace(before, after)
    original_ast, updated_ast = ast.parse(text), ast.parse(updated)
    assert [ast.dump(node) for node in ast.walk(original_ast) if isinstance(node, ast.Assert)] == [
        ast.dump(node) for node in ast.walk(updated_ast) if isinstance(node, ast.Assert)]
    return updated


def run_group(directory, name, revision, source, test_files):
    target = directory / name
    target.mkdir()
    for file in test_files:
        (target / file.name).write_text(relocate(file.read_text(encoding='utf-8')), encoding='utf-8')
    (target / 'conftest.py').write_text(
        'from pathlib import Path\nimport sys\n'
        f'sys.path.insert(0, {str(ROOT / "third_party/Project_Xs/src")!r})\n'
        f'sys.path.insert(0, {str(source)!r})\n'
        'def pytest_configure(config):\n'
        '    import auto_bdsp_rng.blink_detection.project_xs as oracle\n'
        f'    oracle.PROJECT_XS_SRC = Path({str(ROOT / "third_party/Project_Xs/src")!r})\n', encoding='utf-8')
    print(f'{name} reference: {revision} ({len(test_files)} unchanged test modules; only data paths relocated)', flush=True)
    env = {**os.environ, 'PYTHONUTF8': '1', 'PYTHONDONTWRITEBYTECODE': '1', 'BDSP_CONTRACT_REFERENCE': '0'}
    # Separate Python processes prevent either package from leaking through sys.modules.
    return subprocess.run([sys.executable, '-X', 'utf8', '-m', 'pytest', '--rootdir', str(target), '-q', str(target), *sys.argv[1:]],
                          cwd=ROOT, env=env, check=False).returncode


with tempfile.TemporaryDirectory(prefix='bdsp-reference-tests-') as temporary:
    directory = Path(temporary)
    snapshot = directory / 'snapshot'
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(snapshot)
    manifest = json.loads((UPSTREAM / 'manifest.json').read_text(encoding='utf-8'))
    # Immutable upstream tests were preserved separately by snapshot-bdsp-automation.
    upstream_tests = sorted((UPSTREAM / 'tests').rglob('test_*.py'))
    # Preserve *all* current application assertions, including local extensions.
    application_tests = sorted((ROOT / 'tests/automation').glob('test_*.py'))
    results = [run_group(directory, 'upstream', manifest['revision'], UPSTREAM / 'src', upstream_tests),
               run_group(directory, 'application', REVISION, snapshot / 'runtime/python', application_tests)]
    raise SystemExit(next((code for code in results if code), 0))
