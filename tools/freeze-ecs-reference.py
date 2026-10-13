"""Freeze ECS syntax, binding, execution and diagnostics from the pre-migration Git object."""
from dataclasses import fields, is_dataclass
import hashlib
import io
import json
import math
from pathlib import Path
from unittest.mock import patch
import random
import re
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python/easycon',
                                   'runtime/python/frlg_planner', 'tests/fixtures', 'tests/frlg_menu_model.py', 'src/scriptHelpExamples.ts'], cwd=ROOT)
cases = []


def normalize_oserror_paths(value):
    # OSError embeds repr(filename), so its backslashes are escaped a second
    # time. Apply the same declared temporary-root normalization at that level.
    if isinstance(value, str):
        return re.sub(r"[A-Za-z]:\\\\[^'\n]*?\\\\ecs-input-[a-z0-9_]+", '<root>', value)
    if isinstance(value, list):
        return [normalize_oserror_paths(item) for item in value]
    if isinstance(value, dict):
        return {key: normalize_oserror_paths(item) for key, item in value.items()}
    return value


def encode(value):
    if type(value) is float and not math.isfinite(value):
        return {'float': str(value)}
    if is_dataclass(value):
        result = {'node': type(value).__name__}
        for field in fields(value):
            item = getattr(value, field.name)
            if field.name == 'started_at':
                continue  # The only removed field: absolute monotonic observation time.
            result[field.name] = {'integer': str(item)} if field.name in ('value', 'direction') and type(item) is int else encode(item)
        return result
    if isinstance(value, (tuple, list, set, frozenset)):
        return [encode(item) for item in (sorted(value) if isinstance(value, (set, frozenset)) else value)]
    if isinstance(value, dict):
        return {key: encode(item) for key, item in value.items()}
    if type(value) is int and not -(2**63) <= value < 2**63:
        return {'integer': str(value)}
    return value


with tempfile.TemporaryDirectory(prefix='ecs-frozen-') as extracted:
    frozen = Path(extracted)
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(frozen)
    sys.path.insert(0, str(frozen / 'runtime/python'))
    from easycon.native.engine import EasyConScriptEngine
    from easycon.native.parser import parse_text, parse_expression
    from easycon.native.errors import ScriptCancelled
    sys.path[:0] = [str(frozen / 'tests'), str(frozen / 'runtime/python/frlg_planner')]
    from frlg_menu_model import StartMenu

    def record(kind, name, text, *, libraries=None, **options):
        row = {'kind': kind, 'id': name, 'text': text, 'source': '中文 空格/兼容.ecs', **options}
        if libraries is not None:
            row['libraries'] = libraries
        with tempfile.TemporaryDirectory(prefix='ecs-input-') as folder:
            project = Path(folder)
            if libraries is not None:
                (project / 'lib').mkdir()
                for name, content in libraries.items():
                    file = project / 'lib' / name
                    file.parent.mkdir(parents=True, exist_ok=True)
                    if isinstance(content, dict):
                        if 'hex' in content:
                            file.write_bytes(bytes.fromhex(content['hex']))
                        elif content.get('directory'):
                            file.mkdir()
                        else:
                            raise ValueError('Unknown library fixture')
                    else:
                        file.write_bytes(content.encode('utf8'))
            output, calls, trace = [], [], []
            try:
                if kind == 'expression':
                    result = encode(parse_expression(text, row['source'], options.get('line', 1), options.get('column_offset', 0)))
                elif kind == 'parse':
                    result = encode(parse_text(text, row['source'], library=options.get('library', False)))
                else:
                    program = EasyConScriptEngine().compile(text, source=row['source'], script_dir=project if libraries is not None else None)
                    metadata = {'external_labels': sorted(program.external_labels), 'has_gamepad_actions': program.has_gamepad_actions,
                                'ocr_languages': sorted(program.ocr_languages), 'has_ocr': program.has_ocr,
                                'requires_video': program.requires_video}
                    result = {'ast': encode(program.ast), 'metadata': metadata}
                    if kind == 'run':
                        menu = StartMenu(**options['menu']) if 'menu' in options else None
                        if menu is not None:
                            row['getter_samples'] = []
                        class Pad:
                            def __getattr__(self, name):
                                arity = {'click_buttons':2, 'click_stick':4}.get(name, 4)
                                def invoke(*args, **kwargs):
                                    calls.append([name, *args[:arity]])
                                    if menu is not None:
                                        return getattr(menu, name)(*args, **kwargs)
                                return invoke
                        count = [0]
                        def observe(point):
                            trace.append(encode(point))
                            count[0] += 1
                        def cancel():
                            return bool(options.get('cancel_after') and count[0] >= options['cancel_after'])
                        def external(name):
                            calls.append(['getter', name])
                            if menu is not None:
                                value = menu.score(name)
                                row['getter_samples'].append({'name': name, 'value': value})
                                return value
                            return options.get('getters', {}).get(name, 87)
                        def call(name, *args):
                            calls.append(['extern', name, *args])
                            if name == 'cancelled':
                                raise ScriptCancelled('stopped during native scan')
                            if name == 'failed':
                                raise ValueError('固定 EXTERN 错误')
                            return options.get('extern_result', '识别文本' if name == 'OCR' else sum(args))
                        externs = {statement.name: (lambda *args, name=statement.name: call(name, *args))
                                   for unit in (*program.ast.libraries, program.ast.main) for statement in unit.statements
                                   if type(statement).__name__ == 'ExternDeclaration'}
                        externs['OCR'] = lambda *args: call('OCR', *args)
                        for name in options.get('missing_externs', []):
                            externs.pop(name, None)
                        clock = [0]
                        def fake_clock():
                            clock[0] += options['clock_step_ms'] * 1_000_000
                            return clock[0]
                        with patch('easycon.native.runtime.time.monotonic_ns', fake_clock) if 'clock_step_ms' in options else patch.dict({}, {}):
                            value = program.run(gamepad=Pad() if options.get('pad', True) else None,
                                output=output.append, waiter=lambda ms, cancelled: calls.append(['wait', ms]),
                                external_getters={name: (lambda name=name: external(name)) for name in program.external_labels
                                                  if name not in options.get('missing_getters', [])},
                                extern_functions=externs, trace=observe, cancel_event=cancel,
                                random_source=random.Random(731), beep=lambda *args: calls.append(['beep', *args]))
                        result = {'value': encode(value), 'output': output, 'calls': encode(calls), 'trace': trace, 'metadata': metadata}
                        if menu is not None:
                            assert menu.opened == (['BAG', 'OPTION'] if options['menu']['shortcut'] else ['OPTION'])
                row['result'] = result
            except Exception as error:
                row['error'] = {'type': type(error).__name__, 'message': str(error),
                                'detail': getattr(error, 'message', str(error)), 'location': encode(getattr(error, 'location', None))}
                if kind == 'run':
                    row['partial'] = {'output': output, 'calls': encode(calls), 'trace': trace}
            # File paths are the only location normalization. Text and line/column stay unchanged.
            raw = json.dumps(encode(row), ensure_ascii=False).replace(str(project).replace('\\', '\\\\'), '<root>')
            cases.append(normalize_oserror_paths(json.loads(raw)))

    expressions = ['0', '2147483648', '2147483649', '-2147483648', '0xFFFFFFFF', '0x123456789ABCDEF0123456789',
        '1 + 2 << 3 * 4', '1 | 2 + 3 ^ 4', 'true or false and not true', '1 = 2',
        '$中文 + $$变量 - _常量 + @画面', '计算(1, [2,3], "𠮷😀")[0:1]', '[1,[2,3]]', '[]', '$a[:]',
        '$a[0][1]', '"#\\n中文"', "'引号\\\'与\\\\'", '１２３ + ٤٥', '²', '①()', '$① + $_ + @𠮷',
        '0x', '0xG', '1e3', '+1', '1 +', 'f(1,)', '[1,]', 'a', '$a[]', '$a[::]', '"bad\\q"',
        '"no end', '?', '$', '@', '_', '(1', '1 2', '1!=2', '1 IN [1,2]', '"😀"[0]',
        '1\u00a0+\u30002', '123.456', 'false[0]']
    for i, expression in enumerate(expressions):
        record('expression', f'expression/{i}', expression, line=7, column_offset=3)
    snippets = {
        'blocks': 'IMPORT "math.ecs"\n$count=1\nIF true\nA\nELIF false\nB DOWN\nELSE\nLS 45, 20\nENDIF\nFOR $i=3 TO 1 STEP -1\nWHILE $count\nCONTINUE\nBREAK 2\nEND\nNEXT\nFUNC f($i:INT): STRING\nRETURN $i\nENDFUNC\nEXTERN FUNC ext($x:INT[]): INT FROM "python:legacy"',
        'comments': '\ufeff# BOM\r\nPRINT "# 字符" # 后注释\r\nWAIT\r\n50\r\n\r\n',
        'lines': 'PRINT 一\vPRINT 二\fPRINT 三\x1cPRINT 四\x1dPRINT 五\x1ePRINT 六\x85PRINT 七\u2028PRINT 八\u2029PRINT 九',
        'print-literal': 'PRINT 1 + 2\nPRINT \"a\" & $值 & 1\nPRINT &&\nALERT\nCALL f 1, [2,3]',
        'function-name': 'FUNC 奇怪-名字($v): INT\nRETURN $v\nENDFUNC',
    }
    invalid = ['IF\nENDIF', 'IF true', 'ELSE', 'IF true\nELSE x\nENDIF', 'FOR 2\nNEXT x', 'WHILE true',
        'FUNC a\nFUNC b\nENDFUNC\nENDFUNC', 'FOR\nIMPORT "x"\nNEXT', 'FOR\nEXTERN FUNC a():INT FROM "x"\nNEXT',
        'PRINT "x"\nIMPORT "x"', 'FUNC', 'FUNC f($a,$a)\nENDFUNC', 'FUNC f(a)\nENDFUNC', 'FUNC f($a:VOID)\nENDFUNC',
        'FUNC f():BAD\nENDFUNC', 'EXTERN a', 'EXTERN FUNC f():INT FROM "a\' ', 'BREAK', 'FOR\nBREAK 0\nNEXT',
        'FOR\nBREAK 2\nNEXT', 'FOR\nBREAK a\nNEXT', 'CONTINUE', 'FOR\nCONTINUE x\nNEXT', '$x=', '$x[0=1',
        'IMPORT 2', 'CALL', 'CALL 3', 'f 1,,2', 'LS', 'LS UP 50', 'RS -1', 'LS UP,1,2', 'LS RESET,1', '???']
    for name, text in snippets.items():
        record('parse', 'syntax/' + name, text)
    for i, text in enumerate(invalid):
        record('parse', f'syntax/invalid/{i}', text)
    for text in ['A', 'IF true\nPRINT yes\nENDIF', 'WAIT 1', 'RETURN 0', '$a=1\nFUNC f\nENDFUNC']:
        record('parse', f'library/{len(cases)}', text, library=True)
    for name, text in re.findall(r'(\w+): `([^`]+)`', (frozen / 'src/scriptHelpExamples.ts').read_text(encoding='utf8')):
        record('compile', 'help/compile/' + name, text)
        record('run', 'help/run/' + name, text)
    for op in ['+', '-', '*', '/', '\\', '%', '&', '|', '^', '<<', '>>']:
        for a, b in [(-7, 3), (7, -3), (-7, -3), (-5, 2), (0x7fffffff, 1), (-2147483648, -1), (1, 32), (1, -1), (17, 0)]:
            record('run', f'int/{op}/{a}/{b}', f'$result = {a} {op} {b}\nPRINT $result\nRETURN $result')
    rng = random.Random(731)
    for i in range(100):
        values = [rng.randrange(-2147483648, 2147483648) for _ in range(3)]
        op = rng.choice(['+', '-', '*', '/', '\\', '%', '&', '|', '^', '<<', '>>'])
        record('run', f'random/{i}', f'$v = ({values[0]} {op} {values[1]}) + {values[2]}\nRETURN $v')
    programs = {
        'arrays-value': '_c=[1,2]\n$a=_c\n$b=$a\n$a[0]=5\n$c=$a[0:2]\n$c[1]+=3\n$d=APPEND($b,4)\nPRINT _c\nPRINT $a\nPRINT $b\nPRINT $c\nRETURN $d',
        'arrays-nested': '$a=[[1,2],[3,4]]\n$b=$a\n$a[0][1] *= 7\nPRINT $b\nRETURN $a',
        'unicode': '$中文="𠮷😀中文"\n$n=LEN($中文)\nPRINT $n\n$x=$中文[1]\nPRINT $x\nRETURN $中文[1:3]',
        'membership': '$s="Wild PIDGEY"\n$a=["PIDGEY","RATTATA"]\n$x="PIDGEY" IN $s\n$y="PIDGEY" IN $a\n$z="pidgey" IN $a\nRETURN [$x,$y,$z]',
        'short-circuit': '$a=false and @未读取\n$b=true or @未读取\nRETURN [$a,$b]',
        'loop-global': '$frame=-1\nFUNC candidate():INT\nRETURN $frame\nENDFUNC\nFOR $frame=2 TO 4\n$r=candidate()\nPRINT $r\nNEXT\nRETURN $frame',
        'scope-shadow': '$value=30\nFUNC clamp($value:INT):INT\nIF $value>20\n$value=20\nENDIF\nRETURN $value\nENDFUNC\n$x=clamp($value)\nRETURN [$x,$value]',
        'global-unassigned': 'FUNC get():INT\nRETURN $a\nENDFUNC\n$result=get()\n$a=20\nRETURN $result',
        'local-unassigned': 'FUNC f():INT\nIF true\nRETURN $a\nENDIF\n$a=20\nRETURN $a\nENDFUNC\nRETURN f()',
        'while-scope': '$n=0\nWHILE $n<3\n$a=$n\n$n+=1\nEND\nRETURN $a',
        'break-continue': '$n=0\nFOR 3\n$n+=1\nIF $n=2\nCONTINUE\nENDIF\nFOR\nIF $n=3\nBREAK 2\nENDIF\nBREAK\nNEXT\nPRINT $n\nNEXT\nRETURN $n',
        'return-string': 'FUNC f($v:STRING):STRING\nRETURN 12\nENDFUNC\nRETURN f(true)',
        'extern': 'EXTERN FUNC add($a:INT,$b:INT):INT FROM "python:old-name"\nRETURN add(2,3)',
        'extern-failure': 'EXTERN FUNC failed():INT FROM "python:test"\nRETURN failed()',
        'extern-cancel': 'EXTERN FUNC cancelled():INT FROM "python:test"\nRETURN cancelled()',
        'ocr': '$text=OCR(0,0,10,20,"中英")\nRETURN $text',
        'output': 'PRINT "中文\\\\"\nPRINT true\nALERT "提示\\\\"\nPRINT [1,2]\nPRINT 1+2\n$value=1.125\nPRINT $value',
        'for-zero-step': 'FOR $i=0 TO 5 STEP 0\nNEXT',
        'negative-duration': 'WAIT -1', 'array-negative': 'RETURN [1,2][-1]', 'array-end': 'RETURN [1][1]',
        'slice-order': 'RETURN [1,2][2:1]', 'slice-negative': 'RETURN "abc"[-1:2]',
        'array-write-outside': '$a=[1]\n$a[1]=2', 'int-overflow': 'RETURN 0x123456789ABCDEF0123456789',
        'float-ops': '$a=1.25+2\n$b=2.5*3.0\n$c=4.0/3.0\nPRINT $c\nRETURN [$a,$b,$c]',
        'builtin-devices': 'AMIIBO -1\nAMIIBO 10\nBEEP 440, 0\nLS 450, 0\nLS RESET\nWAIT 0',
        'builtin-defaults': 'CALL WAIT\nCALL PRINT\nRETURN RAND(0)',
    }
    for name, text in programs.items():
        record('run', 'program/' + name, text)
    record('run', 'cancel/loop', 'A DOWN\nFOR\nWAIT 0\nNEXT', cancel_after=9)
    record('run', 'no-pad/no-duration-evaluation', 'A -1\nLS UP,-1', pad=False)
    runtime_edges = {
        'random-sequence': '$a=[]\nFOR 20\n$a=APPEND($a,RAND())\n$a=APPEND($a,RAND(1))\n$a=APPEND($a,RAND(0x7fffffff))\nNEXT\nRETURN $a',
        'array-string-coercion': '$a=["a"]\n$a[0]=true\nRETURN $a',
        'string-assignment-runtime-type': '$x="a"\n$x=1\nRETURN $x',
        'negative-button': 'A -1', 'negative-stick': 'LS UP,-1',
        'float-zero-division': 'RETURN 1.5/0.0',
        'float-format-round': '$a=[1.125,1.375,2.675,0.005,999.999,0.0]\nPRINT $a\nRETURN $a',
        'beep-low': 'BEEP 36,0', 'beep-high': 'BEEP 32768,0',
        'nested-call-trace': 'FUNC inner($x:INT):INT\nRETURN $x+1\nENDFUNC\nFUNC outer($x:INT):INT\nRETURN inner($x)\nENDFUNC\nRETURN outer(4)',
        'no-return-last-value': '$a=1\nA\nLS RESET',
        'for-wrap-cancel': 'FOR $i=2147483647 TO 2147483647\nPRINT $i\nNEXT',
        'infinite-float-runtime': '$v=' + '9' * 400 + '.0\nPRINT $v\nRETURN $v',
    }
    for name, text in runtime_edges.items():
        record('run', 'runtime/' + name, text, **({'cancel_after': 10} if name == 'for-wrap-cancel' else {}))
    record('run', 'runtime/time-wrap', 'RETURN [TIME(),TIME(),TIME()]', clock_step_ms=2147483647)
    record('run', 'runtime/missing-getter', 'RETURN @画面', missing_getters=['画面'])
    record('run', 'runtime/bool-getter', 'RETURN @画面', getters={'画面': True})
    record('run', 'runtime/missing-extern', 'EXTERN FUNC f():INT FROM "python:test"\nRETURN f()', missing_externs=['f'])
    record('run', 'runtime/missing-ocr', 'RETURN OCR(0,0,1,1,"中英")', missing_externs=['OCR'])
    record('run', 'runtime/extern-large-int', 'EXTERN FUNC f():INT FROM "python:test"\n$x=f()\nPRINT $x\nRETURN $x+1', extern_result=2**100)
    record('run', 'runtime/extern-string-coercion', 'EXTERN FUNC f($x:STRING):STRING FROM "python:test"\nRETURN f(true)', extern_result=127)
    record('run', 'runtime/extern-return-string', 'EXTERN FUNC f():STRING FROM "python:test"\nRETURN f()', extern_result=127)
    record('run', 'runtime/extern-large-loop-total', 'EXTERN FUNC f():INT FROM "python:test"\nFOR $i=0 TO f()\nBREAK\nNEXT\nFOR f()\nBREAK\nNEXT', extern_result=2**100)
    for i, value in enumerate([0.0, -0.0, 1.0, 1e15, 1e16, 1e-5, 1e-4, 1.234e15, 1.234e-5, 1e23, 1e308]):
        record('run', f'runtime/ocr-string/{i}', 'RETURN OCR(0,0,1,1,"中英")', extern_result=value)
    record('expression', 'float/diagnostic-string', 'f 1000000000000000.0')
    record('compile', 'float/metadata-string', 'RETURN OCR(0,0,1,1,1000000000000000.0)')
    for direction in ['RIGHT','UPRIGHT','UP','UPLEFT','LEFT','DOWNLEFT','DOWN','DOWNRIGHT','RESET',
                      *map(str, range(0,361,13)), '-45', '450', '2147483647']:
        record('run', 'runtime/stick/' + direction, 'LS ' + direction + '\nRS ' + direction + ',0')
    bindings = ['$x=true+1', '$x=1<1.0', '$x=1 IN "123"', '$x=[1,true]', '$x=1[0]', '$x=1[:]',
        '$x=~1.0', '$x=WAIT()', '$x+=1', '_a=1\n_a=2', '_a+=1', '_a=@label', '$v=1\n_c=$v',
        '$v=1\n$v=true', 'FOR $i=1 TO 2\n$i=3\nNEXT', 'FUNC f():INT\nPRINT x\nENDFUNC',
        'FUNC f():VOID\nRETURN 1\nENDFUNC', 'FUNC f():INT\nRETURN\nENDFUNC',
        'FUNC f():INT\nRETURN true\nENDFUNC', 'FUNC f\nENDFUNC\nFUNC f\nENDFUNC',
        '$a=APPEND(1,2)', '$a=APPEND([1],true)', '$a=LEN(1)', 'BEEP 1', 'OCR(1,2,3,4)', 'unknown()',
        'IF true\n$a=1\nENDIF\nPRINT $a', 'WAIT false', '_a=[1]\n_a[0]=2', '$a=[1]\n$a[true]=2',
        '$a=[1]\n$a[0]=true', '$a=1\n$a[0]=2', 'RETURN [1][false]', 'RETURN [1][true:1]',
        '$x="a"\n$x=1', '$a=["a"]\n$a[0]=true\nRETURN $a']
    for i, text in enumerate(bindings):
        record('compile', f'binding/{i}', text)
    for name, text, libs in [
        ('auto-load', 'RETURN add(3)', {'a.ecs':'_n=4\nFUNC add($v:INT):INT\nRETURN $v+_n\nENDFUNC'}),
        ('import', 'IMPORT "数学.ecs"\nRETURN add(3)', {'数学.ecs':'FUNC add($v:INT):INT\nRETURN $v+1\nENDFUNC'}),
        ('missing', 'IMPORT "missing.ecs"', {}), ('escape', 'IMPORT "../outside.ecs"', {}),
        ('isolated-globals', '$x=4\nRETURN f()', {'a.ecs':'$x=8\nFUNC f():INT\nRETURN $x\nENDFUNC'}),
        ('bad-library', 'PRINT main', {'b.ecs':'A 50'}),
        ('ordered-libraries', 'RETURN a()', {'B.ecs':'$x=8\nFUNC a():INT\nRETURN $x\nENDFUNC', 'a.ecs':'$x=2'}),
    ]:
        record('run' if name not in ('missing', 'escape', 'bad-library') else 'compile', 'libraries/' + name, text, libraries=libs)
    record('compile', 'import/no-directory', 'IMPORT "x.ecs"')
    import automation.easycon118 as frlg
    menu_original = (frozen / 'tests/fixtures/frlg-settings-menu-original.ecs').read_text(encoding='utf8')
    menu_helper = frlg.SHORTCUT_REGISTRATION_MAIN_PATH.read_text(encoding='utf8')
    menu_helper = frlg.SHORTCUT_REGISTRATION_MAIN_MARKER + '\n\n' + menu_helper[menu_helper.index('FUNC 检查并校正快捷登记'):]
    menu_fixed = frlg._apply_shortcut_registration_main_text(menu_original, menu_helper)
    for starter in (False, True):
        for shortcut in range(4):
            record('run', f'menu/fixed/{int(starter)}/{shortcut}',
                   f'$starter={int(starter)}\n$shortcut={shortcut}\n' + menu_fixed, menu={'starter':starter,'shortcut':shortcut})
        record('run', f'menu/original/{int(starter)}', f'$starter={int(starter)}\n$shortcut=0\n' + menu_original,
               menu={'starter':starter,'shortcut':0})
    record('expression', 'float/infinite-literal', '9' * 400 + '.0')
    record('compile', 'libraries/universal-newlines', 'RETURN f()', libraries={
        'crlf.ecs': '\ufeffFUNC f():INT\r\nRETURN 3\rENDFUNC\r\n'})
    record('compile', 'import/case-insensitive-containment', 'IMPORT "../LIB/A.ECS"\nRETURN f()',
           libraries={'a.ecs': 'FUNC f():INT\nRETURN 4\nENDFUNC'})
    record('compile', 'import/nested-case', 'IMPORT "NESTED/other.ecs"',
           libraries={'nested/other.ecs': '$a=1'})
    record('compile', 'libraries/directory-error', '', libraries={'directory.ecs': {'directory': True}})
    for name, content in {'start': 'ff', 'continuation': 'e441', 'surrogate': 'eda080',
                          'overlong': 'e08080', 'truncated': 'e4b8', 'truncated-four': 'f09f98',
                          'bom-offset': 'efbbbf2320ff', 'after-newline': '230d0ae4b820'}.items():
        record('compile', 'libraries/utf8-' + name, '', libraries={'broken.ecs': {'hex': content}})
    # Project's existing ECS resources and menu script: freeze the actual parser tree.
    resources = sorted((frozen / 'runtime/python/frlg_planner').rglob('*.ecs'))
    resources.append(frozen / 'tests/fixtures/frlg-settings-menu-original.ecs')
    for file in resources:
        record('parse', 'resource/' + file.relative_to(frozen).as_posix(), file.read_text(encoding='utf-8-sig'))

result = {'reference_revision': REVISION, 'random_seed': 731, 'random_state': list(random.Random(731).getstate()[1]),
          'normalization': ['temporary script directory -> <root>', 'ExecutionPoint.started_at omitted; complete relative trace retained',
                            'integer literal/direction encoded as decimal string to preserve arbitrary precision'], 'cases': cases}
destination = ROOT / 'tests/fixtures/ecs-reference.json'
if destination.exists():
    previous = json.loads(destination.read_bytes())
    current = {row['id']: row for row in result['cases']}
    for row in previous['cases']:
        assert current[row['id']] == encode(normalize_oserror_paths(row)), 'Refusing changed ECS golden: ' + row['id']
destination.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n', encoding='utf8', newline='\n')
print(f'Frozen {len(cases)} ECS cases, {sum("error" in row for row in cases)} diagnostic outcomes')
