"""Replay generated summary detections after the acquisition success hooks."""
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
from frlg_execution import prepare, finalize
from frlg_round_records import RoundRecorder

CORPUS = Path(os.environ.get('FRLG_SCRIPT_CORPUS', ROOT.parent / 'auto-poke-rng-scripts/bundles/frlg-automation/files'))


def function(text, name):
    return re.search(r'(?ms)^FUNC ' + re.escape(name) + r'(?:\(|\n).*?^ENDFUNC', text)[0]


class Pad:
    def __init__(self):
        self.keys = []

    def click_buttons(self, key, duration_ms, cancel_event=None):
        self.keys.append((key, duration_ms))


@unittest.skipUnless(CORPUS.is_dir(), 'Set FRLG_SCRIPT_CORPUS to the audited script bundle')
class SummaryShiny(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temporary.cleanup)
        root = Path(cls.temporary.name)
        request = json.loads((ROOT / 'tests/fixtures/frlg-starter-plan.json').read_text())['request']
        request.update(direct_mode=True, direct_seed='7422', direct_advances=25359)
        cls.projects = {}
        routes = [('english', {}), ('japanese', {'game': 'fr_jpn_nx'}),
                  ('gift', {'category': 'Gift', 'pokemon': 'Eevee'})]
        flags = ['record_shiny_video', 'auto_complete_pokedex', 'update_precalibration']
        for route, patch in routes:
            plan = search_best_plan(AutoSearchRequest(**{**request, **patch})).plan
            for entry in ('formal', 'timeline'):
                for mode in ('all', 'none', *flags):
                    options = {'entry': entry, **{flag: mode == 'all' or mode == flag for flag in flags}}
                    output = root / f'{route}-{entry}-{mode}'
                    result = prepare(plan, {'source': str(CORPUS), 'output': str(output),
                        'calibrationStore': str(output.with_suffix('.json')), 'options': options})
                    EasyConScriptEngine().load_file(result['main'])
                    cls.projects[route, entry, mode] = (plan, result, options)

    def replay(self, plan, result, *, shiny=True, earlier=False, observed=None):
        main = Path(result['main']).read_text(encoding='utf-8')
        detector = (Path(result['main']).parent / 'lib/20_识图_抓捕对象名称识别.ecs').read_text(encoding='utf-8')
        name = '读取并输出日版御三家识图结果' if '_jpn_' in plan.request.game else '读取并输出识图结果'
        summary = function(main, name)
        if name == '读取并输出识图结果':
            summary = summary[:summary.index('    $性别阈值 =')] + '    RETURN 1\nENDFUNC'
        else:
            summary = summary[:summary.index('        RETURN 0')] + '        RETURN 0\n    ENDIF\n    RETURN 1\nENDFUNC'
        hooks = [name for name in ('记录图鉴目标出闪', '保存目标出闪预校准') if '\nFUNC ' + name + '\n' in main]
        options = result['options']
        dex = plan.species_id if observed is None else observed
        probe = '\n'.join([
            detector[:detector.index('FUNC ')],
            *(function(detector, name) for name in ('清空最近出闪检测', '记录最近出闪检测',
                '读取最近出闪检测结果', '读取最近出闪检测图鉴编号', '设置普通闪光策略', '应用普通闪光策略')),
            *(function(main, name) for name in (*hooks, '处理能力页出闪')), summary,
            'EXTERN FUNC 重置候选数字标签次数(): INT FROM "python:test"',
            'EXTERN FUNC 读取并输出日版御三家识图结果(): INT FROM "python:test"' if name != '读取并输出日版御三家识图结果' else '',
            '$道具乱数模式 = 0', '$识图阈值 = 95', '$Seed模式 = 0',
            '$循环计数 = 29', f'$目标全国图鉴编号 = {dex}',
            f'$更新预校准 = {int(options["update_precalibration"])}',
            '$Seed累计修正索引 = 3', '$消耗帧实际执行修正量 = -6',
            f'$policy = 设置普通闪光策略({plan.species_id}, 0, {int(options["record_shiny_video"])}, 1000)',
            'CALL 清空最近出闪检测',
            f'$record = 记录最近出闪检测({dex})\n$policy = 应用普通闪光策略({dex})' if earlier else '',
            # Same order as the generated outer loop: these initially see no
            # shiny for received Pokémon, which are detected on summary later.
            *('CALL ' + name for name in hooks),
            '$result = ' + name + '()', 'PRINT "RESULT=" & $result',
            '$dex = 读取最近出闪检测图鉴编号()', 'PRINT "DEX=" & $dex',
        ])
        logs, pad = [], Pad()
        program = EasyConScriptEngine().compile(probe)
        program.run(output=logs.append, gamepad=pad, waiter=lambda *_: None,
            extern_functions={'重置候选数字标签次数': lambda: 0},
            external_getters={label: (lambda: 100 if shiny else 0) for label in program.external_labels})
        return ''.join(logs).splitlines(), pad.keys

    def test_each_success_switch_reaches_english_japanese_and_gift_summary(self):
        for (route, entry, mode), (plan, result, options) in self.projects.items():
            with self.subTest(route=route, entry=entry, mode=mode):
                logs, keys = self.replay(plan, result)
                self.assertIn('RESULT=0', logs)
                self.assertIn(f'DEX={plan.species_id}', logs)
                self.assertEqual(keys, [('CAPTURE', 1000)] if options['record_shiny_video'] else [])
                confirmed = [line for line in logs if line.startswith('FRLG_TARGET_CONFIRMED|')]
                calibration = [line for line in logs if line.startswith('PRECALIBRATION_UPDATE|')]
                self.assertEqual(len(confirmed), int(options['auto_complete_pokedex']))
                self.assertEqual(len(calibration), int(options['update_precalibration']))
                records = []
                recorder = RoundRecorder(records.append)
                for line in logs:
                    recorder.consume(line)
                if options['auto_complete_pokedex']:
                    self.assertTrue(any(row['data'].get('observedDex') == plan.species_id for row in records))
                if options['update_precalibration']:
                    saved = finalize({'manifest': result['manifest'], 'calibrationStore': result['manifest'] + '.calibration', 'log': '\n'.join(logs)})
                    self.assertTrue(saved['calibrationUpdated'])
                    self.assertEqual(saved['record']['evidence']['kind'], 'target_shiny')
                    self.assertEqual(saved['record']['seed_ns1'], 3)
                    frame_enabled = json.loads(Path(result['manifest']).read_text(encoding='utf-8'))['precalibration']['frame_enabled']
                    self.assertEqual(saved['record']['frame_ns1'], -6 if frame_enabled else None)

    def test_no_actions_for_normal_summary_and_no_duplicate_battle_actions(self):
        for (route, entry, mode), (plan, result, _) in self.projects.items():
            if mode != 'all':
                continue
            with self.subTest(route=route, entry=entry):
                logs, keys = self.replay(plan, result, shiny=False)
                self.assertIn('RESULT=1', logs)
                self.assertEqual(keys, [])
                self.assertFalse(any('TARGET_CONFIRMED|' in line or 'PRECALIBRATION_UPDATE|' in line for line in logs))
                logs, keys = self.replay(plan, result, earlier=True)
                self.assertEqual(keys, [('CAPTURE', 1000)])
                self.assertEqual(sum(line.startswith('FRLG_TARGET_CONFIRMED|') for line in logs), 1)
                self.assertEqual(sum(line.startswith('PRECALIBRATION_UPDATE|') for line in logs), 1)
                # Togepi/egg Seed verification can temporarily use another dex.
                logs, _ = self.replay(plan, result, observed=19)
                self.assertIn('DEX=19', logs)
                self.assertFalse(any('TARGET_CONFIRMED|' in line or 'PRECALIBRATION_UPDATE|' in line for line in logs))


if __name__ == '__main__':
    unittest.main()
