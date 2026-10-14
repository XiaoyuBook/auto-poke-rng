"""Reuse the original generator's immutable image labels and ECS patch operands."""
import ast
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


def freeze(path, data):
    if path.exists():
        assert path.read_bytes() == data, 'Refusing changed resource bytes: ' + str(path)
    else:
        path.write_bytes(data)


with tempfile.TemporaryDirectory(prefix='frlg-project-assets-') as temporary:
    root = Path(temporary)
    archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python'], cwd=ROOT)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(root)
    os.environ['AUTO_POKE_FRLG_DATA'] = str(root / 'isolated-user-data')
    sys.path[:0] = [str(root / 'runtime/python'), str(root / 'runtime/python/frlg_planner')]
    from automation import easycon118 as g, starter_calibration as starter
    from automation import seed_common_regions as common
    import tenlines_seed_updater as seeds

    labels = root / 'labels'
    labels.mkdir()
    g.copy_easycon118_extension_labels(labels)
    resources = {'reference_revision': REVISION, 'labels': {p.name: p.read_bytes().decode('utf-8') for p in labels.iterdir()},
                 'recovery_sha256': hashlib.sha256(g.HOME_BUFFER_RECOVERY_PATH.read_bytes()).hexdigest(),
                 'constants': {}, 'strings': {}}
    for module in (starter, common, seeds):
        name = module.__name__.split('.')[-1]
        constants = {}
        for key, value in vars(module).items():
            if key.isupper():
                try:
                    json.dumps(value)
                    constants[key] = value
                except (TypeError, ValueError):
                    pass
        resources['constants'][name] = constants
        # Retain every literal ECS snippet with a content-derived identifier.
        # Explicit C++ placement rules select operands; this is not executable code.
        strings = set()
        for node in ast.walk(ast.parse(Path(module.__file__).read_text(encoding='utf-8'))):
            if isinstance(node, ast.Constant) and isinstance(node.value, str) and '\n' in node.value and ('$' in node.value or 'FUNC ' in node.value):
                strings.add(node.value)
        resources['strings'][name] = {hashlib.sha256(s.encode()).hexdigest(): s for s in sorted(strings)}
    encoded = (json.dumps(resources, ensure_ascii=False, indent=2)+'\n').encode()
    freeze(ROOT / 'runtime/assets/frlg/generator-project.json', encoded)
    freeze(ROOT / 'runtime/assets/frlg/generator-project-manifest.json', (json.dumps({
        'reference_revision': REVISION, 'files': {'generator-project.json': {'sha256': hashlib.sha256(encoded).hexdigest(), 'bytes': len(encoded)}},
    }, ensure_ascii=False, indent=2)+'\n').encode())
    print(f'Frozen {len(resources["labels"])} original labels and project patch resources')
