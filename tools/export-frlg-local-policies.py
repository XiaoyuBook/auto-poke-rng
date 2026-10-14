"""Freeze application ECS fragments from the preserved, pre-C++ FRLG fixes.

This development exporter reads Git objects only. Production loads the JSON
fragments and applies them in C++; neither Python nor this exporter is shipped.
"""
import ast
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
REVISION = '7aa8bc6b61213a09cbb5c4264aa6b3082ddf9c70'
DESTINATION = ROOT / 'runtime/assets/frlg/local-policies.json'
sources = {}


def module(name):
    path = 'runtime/python/' + name
    data = subprocess.check_output(['git', 'show', f'{REVISION}:{path}'], cwd=ROOT)
    sources[path] = hashlib.sha256(data).hexdigest()
    return ast.parse(data.decode('utf-8'))


def literal(node, names):
    if isinstance(node, ast.Constant):
        return node.value
    if isinstance(node, ast.Name):
        return names[node.id]
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        return literal(node.left, names) + literal(node.right, names)
    if isinstance(node, ast.JoinedStr):
        return ''.join(str(literal(part.value, names)) if isinstance(part, ast.FormattedValue)
                       else part.value for part in node.values)
    raise ValueError('Unreviewed fragment expression: ' + ast.dump(node))


def recipe(tree, function, call, names):
    result = {'patches': [], 'append': {}}
    body = next(node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == function)
    for node in body.body:
        if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
            key = node.targets[0].id
            if isinstance(node.value, ast.Call) and isinstance(node.value.func, ast.Name) and node.value.func.id == call:
                values = [literal(item, names) for item in node.value.args[1:]]
                result['patches'].append({'target': key, 'old': values[0], 'new': values[1],
                                          'count': values[2] if len(values) > 2 else 1,
                                          'description': values[3] if len(values) > 3 else values[0].splitlines()[0].strip()})
            elif isinstance(node.value, (ast.Constant, ast.JoinedStr)):
                names[key] = literal(node.value, names)
        elif isinstance(node, ast.AugAssign) and isinstance(node.target, ast.Name):
            result['append'][node.target.id] = literal(node.value, names)
    result.update({key: names[key] for key in ('declarations', 'helper') if key in names})
    return result


shiny = recipe(module('frlg_shiny_policy.py'), 'configure_shiny_policy', '_replace', {})
bingo = recipe(module('frlg_planner/automation/frlg_bingo_policy.py'), 'install_bingo_policy',
               '_replace_once', {'MARKER': '# GUI_BINGO_OBSERVATIONS_V1'})
payload = {'schema': 1, 'reference_revision': REVISION, 'sources': sources,
           'shiny': shiny, 'bingo': bingo}
data = (json.dumps(payload, ensure_ascii=False, indent=2) + '\n').encode('utf-8')
manifest_path = DESTINATION.with_name('local-policies-manifest.json')
manifest = (json.dumps({'reference_revision': REVISION, 'files': {
    DESTINATION.name: {'sha256': hashlib.sha256(data).hexdigest(), 'bytes': len(data)}
}}, ensure_ascii=False, indent=2) + '\n').encode('utf-8')
if '--check' in sys.argv:
    assert DESTINATION.read_bytes() == data, 'Local FRLG policy fragments differ from their Git reference'
    assert manifest_path.read_bytes() == manifest, 'Local FRLG policy manifest differs'
else:
    DESTINATION.write_bytes(data)
    manifest_path.write_bytes(manifest)
print('Local FRLG ECS policy fragments match preserved Git sources')
