"""Execute generated shiny policy branches with simulated encounters and input."""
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
                '应用普通闪光策略', '普通闪光继续抓捕', '读取最近出闪检测图鉴编号', 'CheckCaptureShiny')),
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
            external_getters={name: (lambda name=name: (scores or {}).get(name, 0))
                              for name in program.external_labels})
        return ''.join(logs).splitlines(), pad.keys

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
