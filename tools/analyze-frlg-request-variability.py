"""Quantify FRLG landing variability at unchanged logged request parameters.

Uses the frozen round snapshot only; no game control or fresh runtime access.
Shiny success is terminal, not a missing or zero-valued reverse observation.
Unchanged requests do not prove that every actual game/timing state was fixed.
"""
from __future__ import annotations

import argparse
import collections
import hashlib
import json
from pathlib import Path
import statistics

PARAMS = ('seedMs', 'f1', 'tv', 'f2', 'menu')


def summary(values):
    xs = sorted(values)
    if not xs:
        return {'n': 0}
    return dict(n=len(xs), median=statistics.median(xs), minimum=xs[0], maximum=xs[-1])


def fold(value, period):
    cycles = (1 if value >= 0 else -1) * ((abs(value) + period // 2) // period)
    return value - cycles * period


def cohort(name, pairs):
    return dict(
        name=name, pairs=len(pairs), runs=len({p['run_id'] for p in pairs}),
        seed_changed=sum(p['seed_changed'] for p in pairs),
        frame_changed=sum(p['frame_delta'] != 0 for p in pairs),
        either_changed=sum(p['seed_changed'] or p['frame_delta'] != 0 for p in pairs),
        abs_seed_delta=summary(abs(p['seed_delta']) for p in pairs),
        abs_total_frame_delta=summary(abs(p['frame_delta']) for p in pairs),
        abs_folded_frame_delta=summary(abs(p['folded_frame_delta']) for p in pairs),
        total_delta_histogram=dict(sorted(collections.Counter(p['frame_delta'] for p in pairs).items())),
        folded_delta_histogram=dict(sorted(collections.Counter(p['folded_frame_delta'] for p in pairs).items())),
    )


def analyze(data):
    by_run = collections.defaultdict(list)
    for row in data['rounds']:
        by_run[row['run_id']].append(row)
    unchanged, menus, repeated = [], [], []
    for run_id, rows in by_run.items():
        rows.sort(key=lambda r: r['number'])
        for a, b in zip(rows, rows[1:]):
            if b['number'] != a['number'] + 1:
                continue
            assert (a['target_seed'], a['target_frame'], a['enter_tv']) == (b['target_seed'], b['target_frame'], b['enter_tv'])
            delta = {key: b['request'][key] - a['request'][key] for key in PARAMS}
            same = not any(delta.values())
            measured = a['has_hit'] and b['has_hit']
            pair = dict(run_id=run_id, target=a['target'], from_round=a['number'], to_round=b['number'],
                        enter_tv=a['enter_tv'], request=a['request'],
                        before_result=a['result'], after_result=b['result'], measured=measured)
            if measured:
                frame_delta = b['hitFrame'] - a['hitFrame']
                pair.update(seed_changed=a['hitSeed'] != b['hitSeed'],
                            seed_delta=b['seedOffset'] - a['seedOffset'],
                            before_seed=a['hitSeed'], after_seed=b['hitSeed'],
                            before_error=a['frameError'], after_error=b['frameError'],
                            frame_delta=frame_delta,
                            folded_frame_delta=fold(frame_delta, a['tv_period']) if a['enter_tv'] else frame_delta,
                            independent=a.get('note') == b.get('note') == '独立唯一落点')
                if delta['menu'] and not delta['seedMs'] and not delta['tv']:
                    expected = delta['f1'] + delta['f2'] + delta['menu'] * a['menu_cost']
                    excess = frame_delta - expected
                    if a['enter_tv']:
                        excess = fold(excess, a['tv_period'])
                    menus.append(dict(run_id=run_id, enter_tv=a['enter_tv'], same_seed=not pair['seed_changed'],
                                      independent=pair['independent'], excess=excess * delta['menu']))
            if same:
                unchanged.append(pair)
        groups = collections.defaultdict(list)
        for row in rows:
            groups[tuple(row['request'][p] for p in PARAMS)].append(row)
        for group in groups.values():
            measured = [r for r in group if r['has_hit']]
            if len(measured) < 3:
                continue
            repeated.append(dict(run_id=run_id, target=group[0]['target'], request=group[0]['request'],
                measured=len(measured), rounds=[r['number'] for r in group],
                outcomes=dict(collections.Counter(r['result'] for r in group)),
                seed_histogram=dict(sorted(collections.Counter(r['seedOffset'] for r in measured).items())),
                frame_histogram=dict(sorted(collections.Counter(r['frameError'] for r in measured).items())),
                measurements=[dict(round=r['number'], seed=r['seedOffset'], frame=r['frameError']) for r in measured]))
    measured = [p for p in unchanged if p['measured']]
    cohorts = [cohort(name, [p for p in measured if pred(p)]) for name, pred in (
        ('all', lambda p: True), ('non_tv', lambda p: not p['enter_tv']),
        ('tv', lambda p: p['enter_tv']), ('same_actual_seed', lambda p: not p['seed_changed']),
        ('independent', lambda p: p['independent']),
        ('independent_same_seed', lambda p: p['independent'] and not p['seed_changed']),
    )]
    menu_sensitivity = [dict(name=name, pairs=len(group), runs=len({p['run_id'] for p in group}),
                            signed_excess=summary(p['excess'] for p in group),
                            positive=sum(p['excess'] > 0 for p in group))
                        for name, group in (
                            ('all', menus), ('non_tv', [p for p in menus if not p['enter_tv']]),
                            ('same_actual_seed', [p for p in menus if p['same_seed']]),
                            ('independent_same_seed', [p for p in menus if p['same_seed'] and p['independent']]),
                        )]
    assert sum(collections.Counter(p['after_result'] for p in unchanged).values()) == len(unchanged)
    return dict(
        definitions=dict(fixed='同一运行、连续轮次，Seed等待ms/F1/TV/F2/菜单五项请求均相同；不等于所有实际游戏状态相同',
                         measured='前后轮均有反查；成功和待消歧不补零',
                         frame_delta='后轮实际ADV减前轮实际ADV，不是距目标的误差',
                         folded_delta='TV时对帧变化按314帧周期归一；非TV保留总帧变化',
                         repeated='同一运行中相同请求的多次观测，可能不连续；只能描述已观测分布',
                         menu='Seed等待与TV不变；从实际帧变化扣除名义等待差，按菜单开关方向统一符号',
                         inference='观测条件是控制器选择的；样本相关、反查有缺失，不能据此估算全局成功率或独立因果效应'),
        scope=dict(rounds=len(data['rounds']), unchanged_transitions=len(unchanged), both_measured=len(measured),
                   next_outcomes=dict(collections.Counter(p['after_result'] for p in unchanged))),
        cohorts=cohorts, menu_sensitivity=menu_sensitivity,
        unchanged_pairs=unchanged, repeated_groups=sorted(repeated, key=lambda r:(-r['measured'], r['run_id'],r['rounds'][0])),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    result = analyze(json.loads(args.snapshot.read_text(encoding='utf-8')))
    result.update(source_snapshot=str(args.snapshot.resolve()), source_sha256=hashlib.sha256(args.snapshot.read_bytes()).hexdigest())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')
    print(json.dumps({key: result[key] for key in ('scope','cohorts','menu_sensitivity')}, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
