"""BINGO observation regressions, including actual generated ECS gates."""
import importlib.util
import json
from pathlib import Path
import re
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / 'runtime/python'), str(ROOT / 'runtime/python/frlg_planner')]
from easycon.native.engine import EasyConScriptEngine
from automation.frlg_bingo_runtime import BingoSession
from automation.frlg_bingo_policy import install_bingo_policy
from automation.frlg_compute_runtime import extern_functions, normalize_mod_period, signed_round_division


class BingoObservations(unittest.TestCase):
    def test_tv_normalization_matches_controller_and_plain_frames_stay_plain(self):
        bingo = BingoSession(enter_tv=1, tv_frame_cost=314)
        for raw in (-5000, -1256, -630, -628, -315, -314, -5, -4, 0, 4, 5, 314, 315, 628, 630, 942, 1256, 5000):
            with self.subTest(raw=raw):
                self.assertEqual(bingo.normalize_frame(raw), normalize_mod_period(raw, 314))
        bingo.enter_tv = 0
        self.assertEqual(bingo.normalize_frame(628), 628)
        bingo.enter_tv, bingo.tv_frame_cost = 1, 0
        self.assertEqual(bingo.normalize_frame(628), 628)

    def test_frozen_observations_do_not_feed_original_stable_grid(self):
        bingo = BingoSession()
        bingo.set_context(3, 1, 4, -4, 4, 20, 100, 200, 1, 0, 0, 314, 0, 0)
        bingo.record_observation(1, 3, 1, 0, 314, 1, 1, 0, 1, 1, 0)
        snapshot = bingo._snapshot()
        self.assertEqual(snapshot['version'], 2)
        self.assertEqual(snapshot['grid'][7][5]['count'], 1)
        self.assertTrue(snapshot['current']['inRange'])
        self.assertEqual(snapshot['calibrationCount'], 0)
        self.assertTrue(snapshot['calibration']['frameFrozen'])
        self.assertEqual(sum(map(sum, bingo.counts)), 0)
        self.assertEqual(bingo.check_stable_cluster(), 0)

    def test_round_totals_deduplicate_and_clear_both_distributions(self):
        bingo = BingoSession()
        bingo.set_context(0, 2, 0, 0, 0, 20, 100, 200, 1, 0, 0, 314, 0, 0)
        bingo.record_hit()
        for _ in range(2):
            bingo.record_observation(1, 0, 2, 0, 314, 1, 1, 1, 1, 0, 0)
        bingo.record_observation(2, 5, 0, 0, 314, 1, 1, 1, 1, 0, 1)
        bingo.record_unresolved(3)
        snapshot = bingo._snapshot()
        self.assertEqual((snapshot['reverseCount'], snapshot['confirmedCount'], snapshot['unconfirmedCount'], snapshot['outsideCount']), (3, 2, 1, 1))
        self.assertEqual(sum(map(sum, bingo.observation_counts)), 1)
        self.assertEqual(sum(map(sum, bingo.counts)), 1)
        self.assertFalse(snapshot['current']['hasPoint'])
        self.assertFalse(snapshot['current']['inRange'])
        self.assertEqual(snapshot['count'], 0)
        bingo.clear()
        snapshot = bingo._snapshot()
        self.assertFalse(snapshot['observed'])
        for field in ('reverseCount', 'confirmedCount', 'unconfirmedCount', 'outsideCount', 'calibrationCount'):
            self.assertEqual(snapshot[field], 0)
        self.assertEqual(sum(map(sum, bingo.observation_counts)), 0)

    def test_unresolved_round_does_not_keep_a_current_marker_at_origin(self):
        bingo = BingoSession()
        bingo.record_observation(1, 0, 628, 1, 314, 1, 1, 1, 1, 0, 0)
        self.assertEqual(bingo._snapshot()['grid'][4][4]['marker'], '＠')
        bingo.record_unresolved(2)
        snapshot = bingo._snapshot()
        self.assertEqual(snapshot['grid'][4][4]['marker'], '＋')
        self.assertEqual(snapshot['grid'][4][4]['count'], 1)
        self.assertFalse(any(cell['marker'] in '①②③④⑤⑥⑦⑧⑨' for cell in snapshot['tv']['cells']))


class GeneratedBingoPolicy(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location('bingo_reverse_fixture', ROOT / 'tests/frlg-main-reverse-migration.py')
        cls.fixture = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.fixture)
        cls.fixture.MainReverseMigration.setUpClass()
        cls.addClassCleanup(cls.fixture.MainReverseMigration.doClassCleanups)
        cls.root = cls.fixture.MainReverseMigration.generated_root
        cls.source = (cls.root / 'main.ecs').read_text(encoding='utf-8')
        start = cls.source.index('FUNC 执行自动校准与等待更新(): INT')
        gate_start = cls.source.index('    # Seed 永不归一化', start)
        gate_end = cls.source.index('    # 路径中心更新', gate_start)
        record_start = cls.source.index('    $BINGO表格命中 = 0', start)
        record_end = cls.source.index('    CALL 输出自动校准结果', record_start)
        context = next(line for line in cls.source[start:].splitlines() if '$BINGO设置结果 = 设置BINGO上下文(' in line)
        tv_axis = next(line for line in cls.source[start:].splitlines() if '$BINGO设置结果 = 设置BINGOTV帧轴(' in line)
        cls.body = cls.source[gate_start:gate_end] + '\n' + context + '\n' + tv_axis + '\n' + cls.source[record_start:record_end]
        cls.helper = re.search(r'(?ms)^FUNC 记录BINGO本轮观察.*?^ENDFUNC', cls.source).group()
        names = ('模周期归一 带符号整除四舍五入 投票取Seed样本数 投票取剩余帧样本数 投票取TV帧样本数 '
                 '投票取Seed动态窗 投票取剩余帧动态窗 投票取TV帧动态窗 设置BINGO上下文 设置BINGOTV帧轴 '
                 '记录BINGO命中 记录BINGOTV帧命中 PythonBINGO记录观察 PythonBINGO记录未消歧 PythonBINGOTV观察计入').split()
        lib = '\n'.join((cls.root / 'lib' / name).read_text(encoding='utf-8') for name in ('13_计算_自动校准.ecs', '25_校准_投票决策.ecs', '24_显示_BINGO.ecs'))
        cls.declarations = '\n'.join(line for line in (lib + '\n' + cls.source).splitlines()
                                     if any(line.startswith('EXTERN FUNC ' + name + '(') for name in names))
        assert len(cls.declarations.splitlines()) == len(names)
        cls.variables = set(re.findall(r'\$(\w+)', cls.body + cls.helper)) - {'跳过', 'BINGO观察已确认', 'BINGO帧冻结'}

    def replay(self, seed, frame, tv=0, overrides=None):
        values = {name: '' if name.endswith(('文本', '来源')) else 0 for name in self.variables}
        values.update(命中差索引=seed, 本轮消耗帧误差=frame, 进入TV=tv, TV单次消耗帧=314,
                      非目标Seed剩余帧冻结阈值=1, 本轮真值解=1, 本轮候选命中计数=1,
                      Seed容差=20, 目标索引=100, Seed最大索引=200, 游戏版本=1,
                      圈误差=signed_round_division(frame, 314) if tv else 0)
        values.update(overrides or {})
        setup = '\n'.join(f'${key} = {json.dumps(value, ensure_ascii=False)}' for key, value in sorted(values.items()))
        logs, snapshots = [], []
        bingo = BingoSession(update=snapshots.append)
        callbacks = {**extern_functions(), **bingo.extern_functions()}
        for name in ('投票取Seed样本数', '投票取剩余帧样本数', '投票取TV帧样本数'):
            callbacks[name] = lambda: 0
        for name in ('投票取Seed动态窗', '投票取剩余帧动态窗', '投票取TV帧动态窗'):
            callbacks[name] = lambda: 2
        log_line = next(i for i, line in enumerate(self.source.splitlines()) if 'PRINT TV帧表计入:' in line)
        actual_log = '\n'.join(self.source.splitlines()[log_line - 1:log_line + 1])
        EasyConScriptEngine().compile(self.declarations + '\n' + setup + '\n' + self.helper + '\n' + self.body + actual_log).run(
            output=logs.append, extern_functions=callbacks, waiter=lambda ms, cancel: None)
        return bingo, snapshots[-1], ''.join(logs)

    def test_unique_small_frame_freeze_is_visible_but_not_used_for_calibration(self):
        for seed, frame, tv in ((3, 1, 0), (-2, -1, 0), (1, 315, 1), (1, -313, 1)):
            with self.subTest(seed=seed, frame=frame, tv=tv):
                bingo, snapshot, logs = self.replay(seed, frame, tv)
                self.assertEqual(sum(map(sum, bingo.observation_counts)), 1)
                self.assertEqual(sum(map(sum, bingo.counts)), 0)
                self.assertEqual(snapshot['reverseCount'], 1)
                self.assertTrue(snapshot['calibration']['frameFrozen'])
                if tv:
                    self.assertEqual((sum(bingo.observation_tv_counts), sum(bingo.tv_counts)), (1, 1))
                    self.assertIn('TV帧表计入:1', logs)

    def test_multi_cycle_remainders_and_axis_boundaries(self):
        for seed, frame, tv, inside in ((0, 628, 1, True), (0, -630, 1, True), (4, 946, 1, True),
                                       (0, 1256, 1, True), (0, 1570, 1, True), (0, -1570, 1, True),
                                       (-4, -4, 0, True), (5, 0, 0, False), (0, 5, 0, False)):
            with self.subTest(seed=seed, frame=frame):
                bingo, snapshot, logs = self.replay(seed, frame, tv)
                self.assertEqual(snapshot['current']['inRange'], inside)
                self.assertEqual(sum(map(sum, bingo.observation_counts)), int(inside))
                self.assertEqual(snapshot['outsideCount'], int(not inside))
                if tv:
                    self.assertEqual(snapshot['current']['frame'], normalize_mod_period(frame, 314))
                    tv_inside = abs(snapshot['tv']['current']) <= 4
                    self.assertEqual(sum(bingo.tv_counts), int(tv_inside))
                    self.assertEqual(sum(bingo.observation_tv_counts), int(tv_inside))
                    self.assertIn(f'TV帧表计入:{int(tv_inside)}', logs)

    def test_legacy_unique_ivs_do_not_prove_unique_seed_adv(self):
        bingo, snapshot, logs = self.replay(0, 314, 1, {'本轮候选命中计数': 2, '本轮真值解': 1})
        self.assertFalse(snapshot['current']['confirmed'])
        self.assertEqual(sum(map(sum, bingo.observation_counts)), 0)
        self.assertEqual(snapshot['unconfirmedCount'], 1)
        self.assertIn('TV帧表计入:0', logs)
        # The old trusted calibration path is deliberately unchanged.
        self.assertEqual(sum(map(sum, bingo.counts)), 1)

    def test_same_axes_and_common_evidence_confirm_a_point_without_unique_ivs(self):
        for evidence in ({'候选全部同一Seed': 1, '候选全部同一消耗帧': 1},
                         {'自适应细分启用': 1, '御三家共同证据可信': 1}):
            with self.subTest(evidence=evidence):
                bingo, snapshot, _ = self.replay(1, 2, overrides={
                    '本轮候选命中计数': 2, '本轮真值解': 0, **evidence})
                self.assertTrue(snapshot['current']['confirmed'])
                self.assertEqual(sum(map(sum, bingo.observation_counts)), 1)

    def test_generated_outlier_return_records_this_round_and_clears_old_current(self):
        logs, snapshots = [], []
        runner = self.fixture.MainReverseMigration()
        callbacks, _, _ = runner.bindings(logs)
        bingo = BingoSession(update=snapshots.append)
        bingo.set_context(0, 0, 0, 0, 0, 20, 100, 200, 1, 0, 0, 314, 0, 0)
        bingo.record_hit()
        bingo.record_observation(1, 0, 0, 0, 314, 1, 1, 1, 1, 0, 0)
        callbacks.update(bingo.extern_functions())
        setup = '''$循环计数 = 2
$命中差索引 = 3
$命中SeedMS = 100
$目标SeedMS = 100
$命中消耗帧 = 102
$目标消耗帧 = 100
$进入TV = 0
$本轮真值解 = 0
$本轮候选命中计数 = 2
$候选全部同一Seed = 1
$候选全部同一消耗帧 = 1
$最佳候选离群 = 1
$刚大修正 = 0
$御三家严格筛选 = 0
$跨组筛选回退启用 = 0
$自适应细分启用 = 0
$离群逃生轮数 = 9
$离群强制重锚轮数 = 9
$probe = 执行自动校准与等待更新()
PRINT "OUTLIER=" & $probe & "," & $循环计数
'''
        runner.probe(runner.generated, setup).run(output=logs.append, extern_functions=callbacks)
        snapshot = snapshots[-1]
        self.assertIn('OUTLIER=1,3', ''.join(logs))
        self.assertEqual(snapshot['grid'][7][6]['count'], 1)
        self.assertEqual((snapshot['reverseCount'], snapshot['confirmedCount'], snapshot['calibrationCount']), (2, 2, 1))
        self.assertTrue(snapshot['calibration']['skipped'])
        self.assertFalse(snapshot['calibration']['inRange'])
        self.assertEqual(snapshot['prediction']['frameRadius'], -1)
        self.assertIn('路径离群', snapshot['calibration']['reason'])

    def test_both_entries_compile_and_policy_install_is_idempotent(self):
        self.assertEqual(install_bingo_policy(self.source), self.source)
        self.assertIn('CALL 记录BINGO本轮观察(1)\n            $循环计数 += 1', self.source)
        self.assertIn('PythonBINGO记录未消歧($循环计数)', self.source)
        from automation.planner import AutoSearchRequest, search_best_plan
        from frlg_execution import prepare
        request = json.loads((ROOT / 'tests/fixtures/frlg-golbat-plan.json').read_text())['request']
        request.update(direct_mode=True, direct_seed='7422', direct_advances=25296)
        plan = search_best_plan(AutoSearchRequest(**request)).plan
        with tempfile.TemporaryDirectory() as directory:
            result = prepare(plan, dict(source=str(self.fixture.CORPUS), output=str(Path(directory) / 'generated'),
                                       calibrationStore=str(Path(directory) / 'save.json'), options={'entry': 'timeline'}))
            EasyConScriptEngine().load_file(result['main'])
            self.assertIn('GUI_BINGO_OBSERVATIONS_V1', Path(result['main']).read_text(encoding='utf-8'))


if __name__ == '__main__':
    unittest.main()
