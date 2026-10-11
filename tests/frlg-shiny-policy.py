"""Execute generated shiny policy branches with simulated encounters and input."""
from dataclasses import replace
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / 'runtime/python'), str(ROOT / 'runtime/python/frlg_planner')]
from automation.planner import AutoSearchRequest, search_best_plan
from easycon.native.engine import EasyConScriptEngine
from easycon.native.ast import Assignment, ExternDeclaration, FunctionDeclaration, ImportStatement
from easycon.native.parser import parse_text
from automation.frlg_data_runtime import DataRuntime
from automation.frlg_compute_runtime import extern_functions as compute_functions
from frlg_execution import prepare

CORPUS = Path(os.environ.get('FRLG_SCRIPT_CORPUS', ROOT.parent / 'auto-poke-rng-scripts/bundles/frlg-automation/files'))


def function(text, name):
    return re.search(r'(?ms)^FUNC ' + re.escape(name) + r'(?:\(|\n).*?^ENDFUNC', text)[0]


class Pad:
    def __init__(self):
        self.keys = []

    def click_buttons(self, key, duration_ms, cancel_event=None):
        self.keys.append(key)


@unittest.skipUnless(CORPUS.is_dir(), 'Set FRLG_SCRIPT_CORPUS to the audited script bundle')
class ShinyPolicy(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temporary.cleanup)
        root = Path(cls.temporary.name)
        request = json.loads((ROOT / 'tests/fixtures/frlg-golbat-plan.json').read_text(encoding='utf-8'))['request']
        request.update(direct_mode=True, direct_seed='7422', direct_advances=25296)
        plan = search_best_plan(AutoSearchRequest(**request)).plan
        cls.projects = {}
        before = {path: path.read_bytes() for path in CORPUS.rglob('*.ecs')}
        for entry in ('formal', 'timeline'):
            for stop in (False, True):
                result = prepare(plan, {'source': str(CORPUS), 'output': str(root / f'{entry}-{stop}'),
                    'calibrationStore': str(root / 'precalibration.json'), 'options': {
                        'entry': entry, 'stop_on_non_target_shiny': stop,
                        'continue_capture_after_shiny': False, 'record_shiny_video': False,
                        'update_precalibration': False, 'auto_complete_pokedex': True}})
                main = Path(result['main'])
                EasyConScriptEngine().load_file(main)
                manifest = json.loads(Path(result['manifest']).read_text(encoding='utf-8'))
                for name, expected in manifest['runtime_overrides']['non_target_shiny']['files'].items():
                    if hashlib.sha256((main.parent / name).read_bytes()).hexdigest() != expected:
                        raise AssertionError('Shiny policy fingerprint mismatch: ' + name)
                setting = re.search(r'(?m)^\$非目标闪光停止 = (\d+)$', main.read_text(encoding='utf-8'))[1]
                if int(setting) != int(stop):
                    raise AssertionError('Non-target shiny stop switch did not reach the generated run')
                cls.projects[entry, stop] = main
        for path, contents in before.items():
            if path.read_bytes() != contents:
                raise AssertionError('Generation modified installed scripts: ' + str(path))

    def detector(self, entry, stop, *, shiny=True, observed=19, keep=0, record=0):
        main = self.projects[entry, stop]
        text = (main.parent / 'lib/20_识图_抓捕对象名称识别.ecs').read_text(encoding='utf-8')
        return '\n'.join([
            text[:text.index('FUNC ')],
            '$normalScore = 95', f'$shinyScore = {100 if shiny else 90}',
            '$识别未知图腾形态编号 = 0', '$未知图腾闪光形态最高匹配度 = 100',
            '$未知图腾普通形态最高匹配度 = 95',
            *(function(text, name) for name in ('记录最近出闪检测', '设置普通闪光策略',
                '应用普通闪光策略', '普通闪光继续抓捕', '普通闪光抓捕球种',
                '读取最近出闪检测结果', '读取最近出闪检测图鉴编号', 'CheckCaptureShiny')),
            'EXTERN FUNC SetCaptureShinyScores($dex: INT): INT FROM "python:test"',
            'EXTERN FUNC 识别未知图腾形态($阈值: INT): INT FROM "python:test"',
            f'$configured = 设置普通闪光策略(42, {int(stop)}, {record}, 1000)',
            f'$observed = {observed}', f'$keep = {keep}',
        ])

    def run_probe(self, text, *, externs=None, scores=None):
        logs, pad = [], Pad()
        program = EasyConScriptEngine().compile(text)
        program.run(output=logs.append, gamepad=pad, waiter=lambda *_: None,
            extern_functions={'SetCaptureShinyScores': lambda _: 1, '识别未知图腾形态': lambda _: 0,
                              **(externs or {})},
            external_getters={name: (lambda name=name: self.score((scores or {}).get(name, 0)))
                              for name in program.external_labels})
        return ''.join(logs).splitlines(), pad.keys

    @staticmethod
    def score(value):
        return value() if callable(value) else value

    def test_wild_routes_obey_both_stop_and_target_capture_options(self):
        calls = {
            '甜甜香气': '甜甜香气(0, 42, 95, 1, $keep)',
            '碎岩': '碎岩(0, 42, 95, 1, $keep)',
            '钓鱼': '钓鱼(0, 100, 42, 95, 1, $keep, 0, 201)',
            '狩猎区识别并抓捕': '狩猎区识别并抓捕(42, 95, $keep)',
        }
        stubs = '''
EXTERN FUNC 识别抓捕对象名称优先OCR($阈值: INT): STRING FROM "python:test"
EXTERN FUNC 英文名称查图鉴编号($名称: STRING): INT FROM "python:test"
EXTERN FUNC 扔球抓捕($dex: INT, $继续: INT, $闪光: INT): INT FROM "python:test"
EXTERN FUNC 狩猎区抓捕($dex: INT, $继续: INT, $闪光: INT): INT FROM "python:test"
'''
        helpers = ('写入获取结果', '野生目标等待F2', '钓鱼时间轴检查可否抛竿',
                   '钓鱼时间轴计算预等待', '钓鱼时间轴处理没咬钩', '野生目标时间轴检查是否错过')
        cases = [(19, True, 0), (19, True, 1), (42, True, 0),
                 (42, True, 1), (19, False, 0), (201, True, 0)]
        for (entry, stop), main in self.projects.items():
            wild = (main.parent / 'lib/17_获取_野生目标.ecs').read_text(encoding='utf-8')
            for observed, shiny, keep in cases:
                # For non-target shines, derive expected behavior from the actual switch.
                for route, call in calls.items():
                    safari = route == '狩猎区识别并抓捕'
                    halted = shiny and ((observed != 42 and stop) or
                                         (observed == 42 and (not keep or safari)))
                    with self.subTest(entry=entry, stop=stop, observed=observed, shiny=shiny, keep=keep, route=route):
                        captured = []
                        def capture(dex, effective_keep, detected):
                            captured.append((dex, effective_keep, detected))
                            return 1
                        text = self.detector(entry, stop, shiny=shiny, observed=observed, keep=keep) + '\n' + '\n'.join([
                            wild[:wild.index('FUNC ')], '$计数 = 1', stubs,
                            *(function(wild, name) for name in (*helpers, route)),
                            '$result = ' + call, 'PRINT "RESULT=" & $result',
                            '$dex = 读取最近出闪检测图鉴编号()', 'PRINT "DEX=" & $dex',
                        ])
                        logs, _ = self.run_probe(text, externs={
                            '识别抓捕对象名称优先OCR': lambda _: 'TEST',
                            '英文名称查图鉴编号': lambda _: observed,
                            '扔球抓捕': capture, '狩猎区抓捕': capture},
                            scores={'野生出现': 100, '钓鱼咬钩': 100, '抓捕就绪': 100})
                        self.assertIn(f'RESULT={-1 if halted else 1}', logs)
                        self.assertEqual(bool(captured), not halted or (safari and observed == 42))
                        if shiny:
                            self.assertIn(f'DEX={observed}', logs)
                        if captured and observed != 42 and not stop:
                            self.assertEqual(captured[0][1], 1)

    def test_timing_shiny_during_capture_paralysis_and_false_swipe(self):
        for entry, stop in self.projects:
            main = self.projects[entry, stop]
            capture = (main.parent / 'lib/18_获取_抓捕流程.ecs').read_text(encoding='utf-8')
            for observed, keep in ((19, 0), (19, 1), (42, 0), (42, 1)):
                for mode in ('ready', 'paralysis', 'false_swipe'):
                    with self.subTest(entry=entry, stop=stop, observed=observed, keep=keep, mode=mode):
                        text = self.detector(entry, stop, observed=observed, keep=keep) + '\n' + '\n'.join([
                            capture[:capture.index('FUNC ')], function(capture, '扔球抓捕'),
                            'FUNC 麻痹\n    $对面状态 = -1\nENDFUNC',
                            'FUNC 点到为止\n    $对面状态 = -1\nENDFUNC',
                            'EXTERN FUNC 补血(): INT FROM "python:test"',
                            f'$麻痹配置 = {int(mode == "paralysis")}',
                            f'$点到为止配置 = {int(mode == "false_swipe")}',
                            f'$result = 扔球抓捕($observed, $keep, {int(mode != "ready")})',
                            'PRINT "RESULT=" & $result',
                            '$dex = 读取最近出闪检测图鉴编号()', 'PRINT "DEX=" & $dex',
                        ])
                        # The battle becomes ready after dismissing the shiny timing dialog.
                        reads = [0]
                        def ready():
                            reads[0] += 1
                            return 0 if mode == 'ready' and reads[0] == 1 else 100
                        program = EasyConScriptEngine().compile(text)
                        logs, pad = [], Pad()
                        getters = {name: lambda: 0 for name in program.external_labels}
                        getters.update({'抓捕就绪': ready, '时差检测': lambda: 100,
                                        '我方HP': lambda: 100, '抓获成功': lambda: 100})
                        program.run(output=logs.append, gamepad=pad, waiter=lambda *_: None,
                                    external_getters=getters, extern_functions={'补血': lambda: 0})
                        halted = (observed != 42 and stop) or (observed == 42 and not keep)
                        self.assertIn(f'RESULT={-1 if halted else 1}', ''.join(logs).splitlines())
                        self.assertIn(f'DEX={observed}', ''.join(logs).splitlines())
                        self.assertEqual(bool(pad.keys), not halted)
                        if not halted:
                            bag = pad.keys.index('RIGHT')
                            expected = ['RIGHT', 'UP', 'A', 'RIGHT', 'RIGHT']
                            expected += ['DOWN'] if observed == 42 else []
                            expected += ['A', 'A']
                            self.assertEqual(pad.keys[bag:bag + len(expected)], expected)

    def test_summary_page_continues_only_for_disabled_non_target_stop(self):
        for (entry, stop), main in self.projects.items():
            summary = function(main.read_text(encoding='utf-8'), '读取并输出识图结果')
            prefix = summary[:summary.index('    $性别阈值 =')]
            for hit, encounter in ((0, 2), (1, 2), (0, 1)):
                with self.subTest(entry=entry, stop=stop, hit=hit, encounter=encounter):
                    text = '\n'.join([
                        'EXTERN FUNC 重置候选数字标签次数(): INT FROM "python:test"',
                        'EXTERN FUNC 读取并输出日版御三家识图结果(): INT FROM "python:test"',
                        'EXTERN FUNC 处理能力页出闪(): INT FROM "python:test"',
                        '$Seed模式 = 0', '$道具乱数模式 = 0', '$识图阈值 = 95',
                        f'$非目标闪光停止 = {int(stop)}', f'$本轮物种命中 = {hit}', f'$遭遇类型 = {encounter}',
                        prefix + '    RETURN 1\nENDFUNC',
                        '$result = 读取并输出识图结果()', 'PRINT "RESULT=" & $result',
                    ])
                    logs, _ = self.run_probe(text, externs={'重置候选数字标签次数': lambda: 0,
                        '处理能力页出闪': lambda: 0}, scores={'出闪': 100})
                    self.assertIn(f'RESULT={int(not stop and not hit and encounter == 2)}', logs)

    def test_sprite_ball_selection_and_retry_cursor(self):
        for entry in ('formal', 'timeline'):
            main = self.projects[entry, False]
            capture = (main.parent / 'lib/18_获取_抓捕流程.ecs').read_text(encoding='utf-8')
            for observed, shiny in ((19, 0), (19, 1), (42, 0), (42, 1), (201, 1)):
                with self.subTest(entry=entry, observed=observed, shiny=shiny):
                    text = self.detector(entry, False, observed=observed) + '\n' + '\n'.join([
                        capture[:capture.index('FUNC ')], function(capture, '扔球抓捕'),
                        'EXTERN FUNC 麻痹(): INT FROM "python:test"',
                        'EXTERN FUNC 点到为止(): INT FROM "python:test"',
                        'EXTERN FUNC 补血(): INT FROM "python:test"',
                        f'$result = 扔球抓捕({observed}, 1, {shiny})', 'PRINT "RESULT=" & $result',
                    ])
                    shakes = iter((100, 0))  # One failed throw, then success.
                    logs, keys = self.run_probe(text, scores={
                        '抓捕就绪': 100, '我方HP': 100, '抓获成功': 100,
                        '晃0下': lambda: next(shakes)})
                    self.assertIn('RESULT=1', logs)
                    self.assertEqual(keys.count('DOWN'), int(observed == 42 and shiny == 1))
                    self.assertEqual(keys.count('UP'), 2)  # Battle menu only.
                    bag = ['RIGHT', 'UP', 'A', 'RIGHT', 'RIGHT']
                    first = bag + (['DOWN'] if observed == 42 and shiny else []) + ['A', 'A']
                    self.assertEqual(keys[:len(first)], first)
                    self.assertEqual(keys[len(first):len(first) + 7], bag + ['A', 'A'])

    def test_invalid_non_target_shiny_retries_real_iv_validation_without_calibration(self):
        # Keep actual main/library scopes and real generated stat/IV functions.
        # These observations reproduce the user's GEODUDE run: the six numbers
        # cannot all belong to that species, even though DEF=20 itself is legal.
        bad = (23, 11, 20, 11, 12, 14)
        good = (23, 17, 20, 10, 10, 8)
        cases = [
            # hit, encounter, evidence dex, observations after first read, read result, LV, result, retries
            (0, 2, 74, [good], 1, 7, 1, 1),
            (0, 2, 74, [bad, good], 1, 7, 1, 2),
            (0, 2, 74, [bad, bad], 1, 7, 4, 2),
            (0, 2, 74, [bad], 0, 7, 4, 1),
            (0, 2, 74, [good], 1, 8, 4, 1),
            (1, 2, 74, [good], 1, 7, 0, 0),
            (0, 1, 74, [good], 1, 7, 0, 0),
            (0, 2, 0, [good], 1, 7, 0, 0),
            (0, 2, 19, [good], 1, 7, 0, 0),
        ]
        for (entry, stop), main in self.projects.items():
            source = main.read_text(encoding='utf-8')
            generated = EasyConScriptEngine().load_file(main)
            data = DataRuntime.from_project(main.parent)
            declaration_types = (Assignment, FunctionDeclaration, ExternDeclaration, ImportStatement)
            first_flow = next(s.location.line for s in generated.ast.main.statements
                              if not isinstance(s, declaration_types))
            declarations = tuple(s for s in generated.ast.main.statements
                if (isinstance(s, (FunctionDeclaration, ExternDeclaration)) or s.location.line < first_flow)
                and not (isinstance(s, FunctionDeclaration) and s.name == '读取并输出识图结果'))
            for hit, encounter, evidence, observations, read_result, level, result, retries in cases:
                with self.subTest(entry=entry, stop=stop, hit=hit, encounter=encounter,
                                  evidence=evidence, observations=observations, read_result=read_result, level=level):
                    full_exit = result == 4 and read_result == 1 and level == 7 and not stop
                    setup = '\n'.join([
                        '$读数次数 = 0', '$等级 = 7', '$识图性格 = 6', '$循环计数 = 1',
                        '$Seed累计修正索引 = 7', '$消耗帧实际执行修正量 = 19', '$野生槽验证启用 = 0',
                        '$游戏版本 = 1', '$目标全国图鉴编号 = 74', '$目标最低等级 = 5', '$目标最高等级 = 10',
                        f'$本轮物种命中 = {hit}', f'$遭遇类型 = {encounter}', '$调试日志输出 = 0',
                        *(f'$实{stat} = {value}' for stat, value in zip(('HP', 'ATK', 'DEF', 'SPA', 'SPD', 'SPE'), bad)),
                        '$记录结果 = 记录最近出闪检测(' + str(evidence) + ')' if evidence else 'CALL 清空最近出闪检测',
                        'FUNC 读取并输出识图结果(): INT',
                        '    $读数次数 += 1', '    RIGHT', f'    $等级 = {level}',
                        *(f'    $实{stat} = 重读能力值({i}, $读数次数)' for i, stat in enumerate(('HP', 'ATK', 'DEF', 'SPA', 'SPD', 'SPE'))),
                        f'    RETURN {read_result}', 'ENDFUNC',
                        'EXTERN FUNC 重读能力值($能力项: INT, $次数: INT): INT FROM "python:test"',
                        '$result = 准备反查并重读非目标闪光()',
                    ])
                    probe_declarations = declarations
                    if full_exit:
                        # Execute the actual reverse entry through its preparation
                        # gate and the actual outer loop's failure/calibration exits.
                        reverse = function(source, '执行识图反查直到候选唯一')
                        reverse = reverse[:reverse.index('        $候选细分合并成功 =')] + '        RETURN 1\n    NEXT\nENDFUNC'
                        probe_declarations = tuple(s for s in declarations
                            if not (isinstance(s, FunctionDeclaration) and s.name == '执行识图反查直到候选唯一'))
                        outer = source[source.index('        IF $反查细分成功 == 3\n'):source.index('    NEXT\nNEXT\n\nFUNC 执行识图反查直到候选唯一')]
                        setup = setup.replace('$result = 准备反查并重读非目标闪光()',
                            reverse + '\n$result = 执行识图反查直到候选唯一()\n'
                            'FOR 1\n    $反查细分成功 = $result\n' + outer + 'NEXT\nPRINT "ROUND=" & $循环计数')
                    setup += ('\nPRINT "RESULT=" & $result\nPRINT "READS=" & $读数次数\n'
                              'PRINT "SEED_CORRECTION=" & $Seed累计修正索引\n'
                              'PRINT "FRAME_CORRECTION=" & $消耗帧实际执行修正量')
                    ast = replace(generated.ast, main=replace(generated.ast.main,
                        statements=probe_declarations + parse_text(setup, '<shiny-reread-probe>').statements))
                    probe = replace(generated, ast=ast)
                    logs, pad = [], Pad()
                    # Unrelated startup-only defaults (e.g. seed dead zone)
                    # need no host sessions for this isolated IV-read probe.
                    externs = {s.name: (lambda *_: 0) for unit in (*ast.libraries, ast.main)
                               for s in unit.statements if isinstance(s, ExternDeclaration)}
                    externs.update({**data.extern_functions(), **compute_functions(),
                        '重读能力值': lambda stat, n: observations[min(n - 1, len(observations) - 1)][stat]})
                    probe.run(output=logs.append, gamepad=pad, waiter=lambda *_: None,
                        extern_functions=externs)
                    lines = ''.join(logs).splitlines()
                    self.assertIn(f'RESULT={0 if stop else result}', lines)
                    self.assertIn(f'READS={0 if stop else retries + int(full_exit)}', lines)
                    self.assertIn('SEED_CORRECTION=7', lines)
                    self.assertIn('FRAME_CORRECTION=19', lines)
                    self.assertEqual(pad.keys, ['RIGHT'] * int(full_exit) + ['LEFT', 'RIGHT'] * (0 if stop else retries))
                    if full_exit:
                        self.assertIn('ROUND=2', lines)
                        self.assertIn('非目标闪光能力值仍不合法，本轮不校准，继续下一轮', lines)

    def test_recording_remains_independent_of_non_target_stopping(self):
        for entry, stop in self.projects:
            with self.subTest(entry=entry, stop=stop):
                text = self.detector(entry, stop, observed=19, record=1) + (
                    '\n$result = CheckCaptureShiny($observed, 95)\nPRINT "RESULT=" & $result')
                logs, keys = self.run_probe(text)
                self.assertEqual(keys, ['CAPTURE'])
                self.assertIn(f'RESULT={2 if stop else 1}', logs)


if __name__ == '__main__':
    unittest.main()
