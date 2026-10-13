"""Development-only oracle: execute the frozen Python callback without installing a hook."""
import ctypes
import hashlib
import json
from pathlib import Path
import random
import subprocess
import threading
import types

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
source = subprocess.check_output(['git', 'show', f'{REVISION}:runtime/python/keyboard_host.py'], cwd=ROOT)
reference = types.ModuleType('frozen_keyboard_host')
exec(compile(source, 'frozen/keyboard_host.py', 'exec'), reference.__dict__)


def event(vk, down=True, control=False, **extra):
    return {'vk': vk, 'message': 0x100 if down else 0x101, 'control': control, **extra}


def run(name, keys, enabled, commands):
    hook = reference.KeyboardHook.__new__(reference.KeyboardHook)
    hook.lock = threading.RLock()
    hook.handle = None
    hook.pressed = set()
    hook.enabled = enabled
    hook.set_keys(keys)
    emitted = []
    hook.emit = emitted.append
    control = False
    hook.user32 = types.SimpleNamespace(CallNextHookEx=lambda *args: 73,
                                        GetAsyncKeyState=lambda key: 0x8000 if control else 0)
    results = []
    for command in commands:
        before = len(emitted)
        value = None
        if 'keys' in command:
            hook.set_keys(command['keys'])
        elif 'enabled' in command:
            hook.set_enabled(command['enabled'])
        else:
            control = command.get('control', False)
            data = reference.KbdLlHookStruct(vkCode=command['vk'])
            value = hook._callback(command.get('code', 0), command['message'], ctypes.addressof(data))
        results.append({'return': value, 'events': emitted[before:], 'pressed': sorted(hook.pressed)})
    return {'id': name, 'keys': keys, 'enabled': enabled, 'commands': commands, 'result': results}


cases = [
    run('dedup-capture-and-passthrough', [135], True,
        [event(135), event(135), event(135, False), event(135, False), event(134), event(134, False),
         event(27), event(27), event(27, False), event(27, False)]),
    run('standby-and-enable', [134, 135], False,
        [event(135), {'enabled': True}, event(135), event(135, False), event(135),
         {'enabled': False}, event(135, False), event(135), event(135, False), event(27), event(27, False)]),
    run('remap-preserves-pressed', [135], True,
        [event(135), {'keys': [134]}, event(135, False), event(134), {'keys': [135]},
         event(135), event(135, False), event(135), event(134, False), {'keys': []}, event(27)]),
    run('ctrl-syskeys-negative-code', [135, 163], True,
        [event(162), event(17), event(163), event(27, control=True), event(27, False, True),
         event(163, False), event(17, False), event(162, False), event(135, code=-1),
         event(135, message=0x104), event(135, message=0x105), event(135, message=0),
         event(27, message=0x104), event(27, message=0x105), event(27, code=-2)]),
]
rng = random.Random(731)
commands = []
for _ in range(1000):
    kind = rng.randrange(10)
    if kind == 0:
        commands.append({'enabled': bool(rng.randrange(2))})
    elif kind == 1:
        commands.append({'keys': rng.sample([17, 27, 65, 134, 135, 162, 163], rng.randrange(5))})
    else:
        commands.append(event(rng.choice([17, 27, 65, 134, 135, 162, 163]), control=bool(rng.randrange(2)),
                              message=rng.choice([0x100, 0x101, 0x104, 0x105, 0]), code=rng.choice([0, 0, 0, -1])))
cases.append(run('seed-731-transitions', [135], True, commands))
result = {'reference_revision': REVISION, 'source_sha256': hashlib.sha256(source).hexdigest(),
          'random_seed': 731, 'call_next_return': 73, 'cases': cases}
destination = ROOT / 'tests/fixtures/keyboard-reference.json'
if destination.exists():
    assert json.loads(destination.read_bytes()) == result, 'Refusing changed keyboard golden'
destination.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n', encoding='utf8', newline='\n')
print(f'Frozen {len(cases)} traces / {sum(len(row["commands"]) for row in cases)} transitions')
