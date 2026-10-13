"""Read-only FRLG calibration diagnosis from the audited round snapshot.

Target shiny is a terminal success and never needs reverse lookup. Measured
error comparisons describe calibration rounds only. Counterfactual menu values
below evaluate one-step model residuals, not new game outcomes or success rates.
"""
from __future__ import annotations

import argparse
import collections
import hashlib
import json
from pathlib import Path
import re
import statistics

ROOT = Path(__file__).resolve().parents[1]
PARAMS = ('seedMs', 'f1', 'tv', 'f2', 'menu')


def stats(values):
    xs = sorted(values)
    if not xs:
        return {'n': 0}
    return dict(n=len(xs), min=xs[0], median=statistics.median(xs),
                mean=statistics.mean(xs), max=xs[-1])


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def residual(value, period=314):
    cycles = (1 if value >= 0 else -1) * ((abs(value) + period // 2) // period)
    return value - cycles * period


def extract_function(text, name):
    match = re.search(r'^FUNC ' + re.escape(name) + r'.*?^ENDFUNC', text, re.M | re.S)
    if match is None:
        raise ValueError('Missing controller function: ' + name)
    return match.group(0), text[:match.start()].count('\n') + 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', type=Path, required=True)
    parser.add_argument('--user-data', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    data = json.loads(args.snapshot.read_text(encoding='utf-8'))
    rows, runs = data['rounds'], data['runs']
    lookup = {(r['run_id'], r['number']): r for r in rows}
    assert len(lookup) == len(rows)
    by_run = {r['run_id']: [x for x in rows if x['run_id'] == r['run_id']] for r in runs}
    hits = [r for r in rows if r['has_hit']]
    successes = [r for r in rows if r['result'] == '目标出闪']
    assert all(not r['has_hit'] for r in successes)

    # Reconstruct adjacency from actual requests rather than reusing saved deltas.
    pairs = []
    for before, after in zip(rows, rows[1:]):
        if before['run_id'] != after['run_id'] or after['number'] != before['number'] + 1:
            continue
        delta = {p: after['request'][p] - before['request'][p] for p in PARAMS}
        pair = dict(run_id=before['run_id'], target=before['target'],
                    from_round=before['number'], to_round=after['number'],
                    changes=[p for p in PARAMS if delta[p]], delta=delta,
                    before_hit=before['has_hit'], after_hit=after['has_hit'],
                    after_result=after['result'], enter_tv=before['enter_tv'],
                    before_request=before['request'], after_request=after['request'],
                    source_refs=before['evidence_refs'] + after['evidence_refs'])
        if before['has_hit'] and after['has_hit']:
            for key in ('seedOffset', 'frameError', 'residual_error', 'tv_error'):
                pair['before_' + key], pair['after_' + key] = before[key], after[key]
            pair['same_actual_seed'] = before['hitSeed'] == after['hitSeed']
            pair['independent'] = before.get('note') == after.get('note') == '独立唯一落点'
        elif before['has_hit']:
            pair['before_frameError'] = before['frameError']
        pairs.append(pair)
    assert len(pairs) == data['summary']['transitions']

    completed = []
    target_summary = []
    for target in dict.fromkeys(r['target'] for r in rows):
        group = [r for r in rows if r['target'] == target]
        observed = [r for r in group if r['has_hit']]
        success = [r for r in group if r['result'] == '目标出闪']
        target_summary.append(dict(target=target, rounds=len(group), runs=len({r['run_id'] for r in group}),
                                   distinct_goals=len({(r['target_seed'], r['target_frame'], r['seed_mode'], r['enter_tv']) for r in group}),
                                   successful=bool(success), success_count=len(success), hits=len(observed),
                                   unresolved=sum(r['result'] == '待消歧' for r in group),
                                   seed_exact=sum(r['seedOffset'] == 0 for r in observed),
                                   total_frame_within2=sum(abs(r['frameError']) <= 2 for r in observed)))
        if success:
            terminal = success[0]
            through_success = group.index(terminal) + 1
            completed.append(dict(target=target, run_id=terminal['run_id'],
                                  final_run_round=terminal['number'], cumulative_rounds=through_success,
                                  successful_request=terminal['request']))

    near_groups = []
    near_pairs = [p for p in pairs if p['before_hit'] and abs(p['before_frameError']) <= 2]
    for flip in (True, False):
        group = [p for p in near_pairs if bool(p['delta']['menu']) == flip]
        measured = [p for p in group if p['after_hit']]
        near_groups.append(dict(menu_flip=flip, transitions=len(group), next_measured=len(measured),
                                next_success=sum(p['after_result'] == '目标出闪' for p in group),
                                next_unresolved=sum(p['after_result'] == '待消歧' for p in group),
                                outside10=sum(abs(p['after_residual_error']) > 10 for p in measured),
                                next_abs_residual=stats(abs(p['after_residual_error']) for p in measured)))
    near_flip_checks = {}
    for label, predicate in (
        ('all', lambda p: True), ('non_tv', lambda p: not p['enter_tv']),
        ('same_actual_seed', lambda p: p['same_actual_seed']),
        ('both_target_seed', lambda p: p['before_seedOffset'] == p['after_seedOffset'] == 0),
        ('independent', lambda p: p['independent']),
    ):
        group = [p for p in near_pairs if p['after_hit'] and p['delta']['menu'] and predicate(p)]
        near_flip_checks[label] = dict(n=len(group), outside10=sum(abs(p['after_residual_error']) > 10 for p in group))

    menu_pairs = []
    for p in pairs:
        if not (p['before_hit'] and p['after_hit'] and p['delta']['menu'] and not p['delta']['seedMs'] and not p['delta']['tv']):
            continue
        b, a = lookup[(p['run_id'], p['from_round'])], lookup[(p['run_id'], p['to_round'])]
        expected = p['delta']['f1'] + p['delta']['f2'] + b['menu_cost'] * p['delta']['menu']
        extra = a['hitFrame'] - b['hitFrame'] - expected
        if p['enter_tv']:
            extra = residual(extra, b['tv_period'])
        menu_pairs.append(dict(run_id=p['run_id'], from_round=p['from_round'], to_round=p['to_round'],
                               excess=extra * p['delta']['menu'], direction=p['delta']['menu'],
                               same_seed=p['same_actual_seed'], independent=p['independent']))
    for p in menu_pairs:
        training = [x['excess'] for x in menu_pairs if x['run_id'] != p['run_id']]
        p['leave_run_out_estimate'] = statistics.median(training)
        p['leave_run_out_abs_error'] = abs(p['excess'] - p['leave_run_out_estimate'])

    # This is an upper bound for the TV slow-controller window. Unresolved
    # rounds do not feed it; branch locks and re-anchors can only shorten it.
    tv_segments = []
    for rid, group in by_run.items():
        last_key, segment = None, None
        for r in [x for x in group if x['has_hit'] and x['enter_tv']]:
            key = (r['request']['f1'], r['request']['tv'], r['request']['f2'], r['nominal_budget'])
            if key != last_key:
                segment = dict(run_id=rid, target=r['target'], request=r['request'], rounds=[], cycles=[])
                tv_segments.append(segment)
                last_key = key
            segment['rounds'].append(r['number'])
            segment['cycles'].append(r['tv_error'])
    geodude = [r for r in rows if r['target'] == 'Geodude']
    geodude_hits = [r for r in geodude if r['has_hit']]
    geodude_segments = [s for s in tv_segments if s['target'] == 'Geodude']

    versions = []
    function_names = ('计算Seed原始众数修正', '执行自动校准与等待更新', '重新计算等待参数')
    for run in runs:
        path = args.user_data / 'scripts/.frlg-runs' / run['run_id'] / 'main.ecs'
        source = path.read_text(encoding='utf-8-sig')
        controls = {name: int(re.search(r'^\$' + name + r'\s*=\s*(\d+)', source, re.M).group(1))
                    for name in ('Seed校准方案', '帧奇偶修正方案', '普通帧轴菜单额外推进帧',
                                 'TV帧慢修正窗口大小', 'TV帧慢修正触发票数', '调试日志输出')}
        functions = {}
        for name in function_names:
            body, line = extract_function(source, name)
            body = re.sub(r'^.*PRECALIBRATION_UPDATE.*$', '', body, flags=re.M)
            functions[name] = dict(line=line, sha256=hashlib.sha256(body.encode()).hexdigest())
        versions.append(dict(run_id=run['run_id'], file=str(path), sha256=digest(path), controls=controls, functions=functions))
        plan_path = path.with_name('plan.json')
        plan = json.loads(plan_path.read_text(encoding='utf-8'))
        calibration = plan.get('precalibration', {})
        loaded = calibration.get('loaded') or {}
        versions[-1]['loaded_calibration'] = dict(
            manifest=str(plan_path), manifest_sha256=digest(plan_path), context=calibration.get('context'),
            frame=loaded.get('frame_ns2'), seed=loaded.get('seed_ns2'), evidence=loaded.get('evidence'),
        )

    current_template = args.user_data / 'scripts/火红叶绿/自动流程/NS火叶全自动一键乱数2.0.ecs'
    current_text = current_template.read_text(encoding='utf-8-sig')
    current_functions = {}
    for name in ('计算Seed原始众数修正', '重新计算等待参数'):
        body, line = extract_function(current_text, name)
        sha = hashlib.sha256(body.encode()).hexdigest()
        current_functions[name] = dict(line=line, sha256=sha,
                                       matching_runs=sum(v['functions'][name]['sha256'] == sha for v in versions))
    current_sources = dict(template=str(current_template), template_sha256=digest(current_template), functions=current_functions,
                           repository_files=[dict(path=str(ROOT / rel), sha256=digest(ROOT / rel)) for rel in (
                               'runtime/python/frlg_planner/automation/precalibration.py',
                               'runtime/python/frlg_planner/automation/calibration_trust_gates.py',
                               'runtime/python/frlg_planner/automation/frlg_vote_runtime.py',
                               'runtime/python/frlg_planner/assets/easycon118_extensions/seed_lock_controller_main.ecs',
                           )])

    initial_examples = []
    for run in runs:
        group = by_run[run['run_id']]
        if not group or not group[0]['has_hit']:
            continue
        first = group[0]
        initial_examples.append(dict(run_id=run['run_id'], target=run['target'], enter_tv=first['enter_tv'],
                                      loaded_seed=run['seed_pre'], loaded_frame=run['frame_pre'],
                                      seed_error=first['seedOffset'], frame_error=first['frameError'],
                                      context=run.get('precalibration_context'), source_refs=first['evidence_refs']))

    adjustments = []
    for name, selected in (
        ('unchanged', []), ('seed_only', ['seedMs']), ('f2_only', ['f2']), ('f2_menu', ['f2', 'menu']),
        ('other', None),
    ):
        group = [p for p in pairs if (p['changes'] == selected if selected is not None else p['changes'] not in ([], ['seedMs'], ['f2'], ['f2', 'menu']))]
        measured = [p for p in group if p['before_hit'] and p['after_hit']]
        adjustments.append(dict(group=name, transitions=len(group), next_success=sum(p['after_result'] == '目标出闪' for p in group),
                                next_unresolved=sum(p['after_result'] == '待消歧' for p in group), measured_pairs=len(measured),
                                smaller=sum(abs(p['after_residual_error']) < abs(p['before_residual_error']) for p in measured),
                                larger=sum(abs(p['after_residual_error']) > abs(p['before_residual_error']) for p in measured)))
    assert sum(x['transitions'] for x in adjustments) == len(pairs)
    assert sum(x['next_success'] for x in adjustments) == len(successes)

    reversals = []
    for rid, group in by_run.items():
        seed_changes = [(a, b) for a, b in zip(group, group[1:]) if a['request']['seedMs'] != b['request']['seedMs']]
        backtracks = sum(a['request']['seedMs'] == prev_b['request']['seedMs'] and b['request']['seedMs'] == prev_a['request']['seedMs']
                         for (prev_a, prev_b), (a, b) in zip(seed_changes, seed_changes[1:]))
        if seed_changes:
            reversals.append(dict(run_id=rid, target=group[0]['target'], changes=len(seed_changes), reversals=backtracks))

    payload = dict(
        source_snapshot=str(args.snapshot.resolve()), source_sha256=digest(args.snapshot),
        definitions=dict(success='目标出闪即成功；无需反查', pairing='同一次运行的连续正式轮次',
                         cumulative_rounds='按目标物种从本窗口首次尝试累计到首次成功，包含重启与重新选点；不是同一Seed/帧目标的收敛时间',
                         near='上一轮有反查且总ADV误差绝对值≤2；不将TV余差当作总ADV误差',
                         tv_window='同一帧参数下的有效反查连续段，是可累计样本上界，非调试日志中记录的内部计数',
                         menu_validation='按运行留一验证单步响应模型；不能据此推算出闪轮数'),
        scope=dict(runs=len(runs), formal_runs=sum(bool(g) for g in by_run.values()), rounds=len(rows),
                   successful_runs=len(successes), measured_rounds=len(hits), targets=len(target_summary),
                   successful_menu_on=sum(r['request']['menu'] == 1 for r in successes),
                   successful_final_run_rounds=stats(r['number'] for r in successes),
                   successful_target_cumulative_rounds=stats(x['cumulative_rounds'] for x in completed)),
        completed=completed, targets=target_summary, adjustments=adjustments,
        near_groups=near_groups, near_flip_checks=near_flip_checks,
        near_flip_evidence=[p for p in near_pairs if p['delta']['menu']],
        menu_model=dict(pairs=len(menu_pairs), runs=len({p['run_id'] for p in menu_pairs}),
                        old_absolute_response_error=stats(abs(p['excess']) for p in menu_pairs),
                        leave_run_out_error=stats(p['leave_run_out_abs_error'] for p in menu_pairs),
                        estimates=sorted({p['leave_run_out_estimate'] for p in menu_pairs}), pairs_detail=menu_pairs),
        geodude=dict(rounds=len(geodude), hits=len(geodude_hits), max_single_run=max(len(by_run[r['run_id']]) for r in geodude),
                     unresolved=sum(r['result']=='待消歧' for r in geodude),
                     all_independent=all(r.get('note')=='独立唯一落点' for r in geodude_hits),
                     cycles=dict(collections.Counter(r['tv_error'] for r in geodude_hits)),
                     frame_parameter_segments=len(geodude_segments),
                     max_segment_samples=max(len(s['rounds']) for s in geodude_segments),
                     segment_sizes=dict(collections.Counter(len(s['rounds']) for s in geodude_segments)),
                     target_seed_within2=[dict(run_id=r['run_id'],number=r['number'],frame_error=r['frameError'])
                                          for r in geodude_hits if r['seedOffset']==0 and abs(r['frameError'])<=2]),
        tv_segments=tv_segments, initial_rounds=initial_examples, seed_backtracks=reversals,
        run_versions=versions, current_sources=current_sources,
    )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(payload, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')
    print(json.dumps({k:payload[k] for k in ('scope','near_groups','near_flip_checks','geodude','adjustments')}, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
