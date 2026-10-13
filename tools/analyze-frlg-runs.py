"""Read-only, reproducible census of retained FRLG automation logs.

Detailed run archives take precedence over daily summaries. Never interpret a
shiny detector event or a BINGO prediction as a measured seed / advance value.
Only the Python standard library is required. All timestamps are UTC+08:00.
"""
from __future__ import annotations

import argparse
import collections
import hashlib
import json
import re
import statistics
from datetime import datetime, timedelta, timezone
from pathlib import Path

TZ = timezone(timedelta(hours=8))
PARAMS = ('seedMs', 'f1', 'tv', 'f2', 'menu')
ROOT = Path(__file__).resolve().parents[1]


def dump(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')


def local_time(value):
    return datetime.fromisoformat(value.replace('Z', '+00:00')).astimezone(TZ).isoformat(timespec='seconds') if value else None


def stats(values):
    values = sorted(x for x in values if isinstance(x, (int, float)))
    if not values:
        return {'n': 0}
    def percentile(q):
        p = (len(values) - 1) * q
        lo = int(p)
        return values[lo] + (values[min(lo + 1, len(values)-1)] - values[lo]) * (p-lo)
    return dict(n=len(values), mean=statistics.mean(values), median=statistics.median(values),
                std=statistics.stdev(values) if len(values)>1 else None, min=values[0],
                p05=percentile(.05), p25=percentile(.25), p75=percentile(.75),
                p95=percentile(.95), max=values[-1], mae=statistics.mean(map(abs, values)))


def split_error(value, period):
    # Match signed_round_division / normalize_mod_period, including negative ties.
    cycles = (1 if value >= 0 else -1) * ((abs(value) + period//2)//period)
    return cycles, value-cycles*period


def metric(rows):
    hit = [r for r in rows if r['has_hit']]
    return dict(rounds=len(rows), hits=len(hit), target_shiny=sum(r.get('result')=='目标出闪' for r in rows),
                generic_shiny=sum(r.get('result')=='发现闪光' for r in rows),
                unresolved=sum(r.get('refinementStatus')=='unresolved' or r.get('result')=='待消歧' for r in rows),
                seed_exact=sum(r.get('seedOffset')==0 for r in hit),
                seed_within1=sum(abs(r['seedOffset'])<=1 for r in hit if r.get('seedOffset') is not None),
                frame_exact=sum(r.get('frameError')==0 for r in hit),
                frame_within1=sum(abs(r['frameError'])<=1 for r in hit if r.get('frameError') is not None),
                joint_exact=sum(r.get('frameError')==0 and r.get('seedOffset')==0 for r in hit),
                residual_exact=sum(r.get('residual_error')==0 for r in hit),
                residual_within1=sum(abs(r['residual_error'])<=1 for r in hit if r.get('residual_error') is not None),
                seed_stats=stats(r.get('seedOffset') for r in hit),
                frame_stats=stats(r.get('frameError') for r in hit),
                residual_stats=stats(r.get('residual_error') for r in hit))


def compare_pairs(pairs, field):
    pairs=[p for p in pairs if p.get('before_'+field) is not None and p.get('after_'+field) is not None]
    changes=[abs(p['after_'+field])-abs(p['before_'+field]) for p in pairs]
    return dict(n=len(pairs),improved=sum(x<0 for x in changes),unchanged=sum(x==0 for x in changes),
                worsened=sum(x>0 for x in changes),before=stats(abs(p['before_'+field]) for p in pairs),
                after=stats(abs(p['after_'+field]) for p in pairs))


def analyze(rows, transitions, runs):
    lookup={(r['run_id'],r['number']):r for r in rows}
    axes={}
    for axis,field in [('seedMs','seedOffset'),('f2','residual_error'),('tv','tv_error'),('menu','residual_error')]:
        selected=[t for t in transitions if t['delta'][axis]]
        axes[axis]=dict(changes=len(selected),all_pairs=compare_pairs(selected,field),
                        only_this_parameter=compare_pairs([t for t in selected if t['changes']==[axis]],field))
    menu_pairs=[]
    for t in transitions:
        if not (t['before_hit'] and t['after_hit'] and t['delta']['menu'] and not t['delta']['seedMs'] and not t['delta']['tv']):
            continue
        before=lookup[(t['run_id'],t['from_round'])]
        after=lookup[(t['run_id'],t['to_round'])]
        excess=t['response_minus_nominal']
        if before['enter_tv']:
            excess=split_error(excess,before['tv_period'])[1]
        menu_pairs.append(dict(run_id=t['run_id'],target=t['target'],from_round=t['from_round'],to_round=t['to_round'],
                               direction=t['delta']['menu'],seed_unchanged=t['before_seedOffset']==t['after_seedOffset'],
                               both_independent=before.get('note')==after.get('note')=='独立唯一落点',
                               tier=t['tier'],enter_tv=before['enter_tv'],excess=excess*t['delta']['menu'],
                               implied_menu_cost=before['menu_cost']+excess*t['delta']['menu']))
    sensitivity={}
    for label,select in [('all',lambda p:True),('non_tv',lambda p:not p['enter_tv']),('tv',lambda p:p['enter_tv']),
                         ('same_actual_seed',lambda p:p['seed_unchanged']),('independent_points',lambda p:p['both_independent']),
                         ('full_logs',lambda p:p['tier']=='full'),
                         ('full_independent_same_seed',lambda p:p['tier']=='full' and p['both_independent'] and p['seed_unchanged'])]:
        selected=[p for p in menu_pairs if select(p)]
        sensitivity[label]=dict(excess=stats(p['excess'] for p in selected),runs=len({p['run_id'] for p in selected}),
                                positive=sum(p['excess']>0 for p in selected))
    response_groups={label:compare_pairs([p for p in transitions if select(p)],'residual_error') for label,select in [
        ('F2 only',lambda p:p['changes']==['f2']),('F2 + menu',lambda p:p['changes']==['f2','menu']),
        ('unchanged',lambda p:not p['changes']),('all adjusted',lambda p:bool(p['changes']))]}
    params={}
    for axis in PARAMS:
        values=[r['request_'+axis] for r in rows]
        params[axis]=dict(min=min(values),max=max(values),distinct=len(set(values)),changes=sum(bool(p['delta'][axis]) for p in transitions))
    seed=collections.Counter(r['seedOffset'] for r in rows if r['has_hit'])
    frame_bins=[]
    bins=[(0,0,'0'),(1,1,'±1'),(2,4,'±2–4'),(5,10,'±5–10'),(11,50,'±11–50'),(51,314,'±51–314'),(315,float('inf'),'超过±314')]
    for axis in ('frameError','residual_error'):
        for lower,upper,label in bins:
            count=sum(lower<=abs(r[axis])<=upper for r in rows if r['has_hit'])
            frame_bins.append(dict(axis=axis,band=label,count=count,denominator=sum(r['has_hit'] for r in rows),order=lower))
    repeated=collections.defaultdict(list)
    for r in rows:
        if r['has_hit']:
            repeated[(r['run_id'],*(r['request_'+p] for p in PARAMS))].append(r)
    repeated_summary=[]
    for key,group in repeated.items():
        if len(group)>=5:
            repeated_summary.append(dict(run_id=key[0],target=group[0]['target'],request=group[0]['request'],
                                          n=len(group),seed_range=[min(x['seedOffset'] for x in group),max(x['seedOffset'] for x in group)],
                                          frame_range=[min(x['frameError'] for x in group),max(x['frameError'] for x in group)],
                                          seed_sd=stats(x['seedOffset'] for x in group)['std'],
                                          frame_sd=stats(x['frameError'] for x in group)['std']))
    return dict(parameter_ranges=params,axes=axes,response_groups=response_groups,menu_sensitivity=sensitivity,
                menu_pairs=menu_pairs,seed_distribution=[dict(offset=k,count=v,denominator=sum(seed.values())) for k,v in sorted(seed.items())],
                frame_bins=frame_bins,repeated_parameters=sorted(repeated_summary,key=lambda p:-p['n']),
                tv=metric([r for r in rows if r['enter_tv']]),non_tv=metric([r for r in rows if not r['enter_tv']]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--user-data', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    logs = args.user_data / 'logs'
    inventory, errors = [], []
    runs = {}
    rounds = {}
    detailed_ids = set()
    full_events = {}
    quality = collections.Counter()
    conflicts = []
    evidence = []
    accepted_ids = set()

    def getrun(rid):
        return runs.setdefault(rid, dict(run_id=rid, tier='daily', kind='unknown', files=[], history_counts={}, raw_outputs=0))

    def getround(rid, n, timestamp):
        return rounds.setdefault((rid, n), dict(run_id=rid, number=n, first_at=timestamp, last_at=timestamp,
                                               patches=0, evidence_refs=[], bingo=None, history_data={}, raw_data={}))

    def events(path):
        size = path.stat().st_size
        digest = hashlib.sha256()
        count = 0
        with path.open('rb') as stream:
            remaining = size
            while remaining:
                raw = stream.readline(remaining)
                if not raw:
                    break
                remaining -= len(raw)
                digest.update(raw)
                count += 1
                try:
                    yield count, json.loads(raw)
                except (ValueError, UnicodeError) as exc:
                    errors.append(dict(file=str(path), line=count, error=str(exc)))
        inventory.append(dict(path=str(path), bytes=size, lines=count, sha256=digest.hexdigest(),
                              grew_during_read=path.stat().st_size != size))

    def merge(row, patch, source):
        for k in ('request', 'hitSeed', 'hitFrame', 'seedOffset', 'frameError'):
            if k in row and k in patch and row[k] != patch[k]:
                conflicts.append(dict(run_id=row['run_id'], number=row['number'], field=k,
                                      before=row[k], after=patch[k], source=source))
        row.update(patch)

    import sys
    sys.path.insert(0, str(ROOT/'runtime/python'))
    from frlg_round_records import RoundRecorder
    recorders = {}
    raw_current = {}

    def accept(event, filename, line, tier):
        if event.get('id'):
            if event['id'] in accepted_ids:
                quality['duplicate_event_ids_excluded']+=1
                return
            accepted_ids.add(event['id'])
        rid = event.get('runId')
        if not rid:
            quality['events_without_run_id'] += 1
            return
        run = getrun(rid)
        run['tier'] = tier
        if filename not in run['files']:
            run['files'].append(filename)
        timestamp = event.get('timestamp')
        if timestamp:
            run.setdefault('first_at', timestamp)
            run['last_at'] = timestamp
        kind = event.get('event')
        source = f'{filename}:{line}'
        if kind == 'run.started':
            run.update(kind=event.get('kind'), context=event.get('context', {}), started_at=timestamp)
        elif kind == 'run.finished':
            run.update(status=event.get('status'), finish_message=event.get('message'), ended_at=timestamp)
        elif kind == 'frlg.plan':
            run['manifest'] = event.get('manifest', {})
        elif kind == 'frlg.round':
            n = event['round']
            row = getround(rid, n, timestamp)
            row['last_at'] = timestamp
            row['patches'] += 1
            patch = event.get('data', {})
            merge(row, patch, source)
            if any(k in patch for k in ('request','hitSeed','nextRequest','result')):
                row['evidence_refs'].append(source)
            run['kind'] = 'frlg'
        elif kind == 'run.history':
            name = event.get('name', '')
            run['history_counts'][name] = run['history_counts'].get(name, 0)+1
            if name == 'frlg_round':
                item = event['args'][0]
                row = getround(rid, item['number'], timestamp)
                row['history_data'].update(item.get('data', {}))
        elif kind == 'script.bingo':
            row = getround(rid, event.get('round', 0), timestamp)
            state = event.get('state', {})
            row['bingo'] = {k:state.get(k) for k in ('current','context','observed','reverseCount','outsideCount')}
        elif kind == 'script.diagnostic' and event.get('kind') == 'script.preflight':
            run['runtime_hashes'] = {x['source']:x['sha256'] for x in event.get('runtimeFiles', [])}
            run['executed_main_sha256'] = next((x['sha256'] for x in event.get('sources',[]) if x['source'].endswith('/main.ecs')),None)
        elif kind == 'script.done' and tier == 'daily':
            run['finish_message'] = event.get('message')
        if kind == 'script.diagnostic' and event.get('kind') == 'ecs.output':
            run['raw_outputs'] += 1
            # Raw parser is an independent cross-check of the structured patch channel.
            raw_current[rid] = (timestamp, source)
            if rid not in recorders:
                def publish(patch, rid=rid):
                    getround(rid, patch['number'], raw_current[rid][0])['raw_data'].update(patch.get('data', {}))
                recorders[rid] = RoundRecorder(publish)
            recorders[rid].consume(event.get('message', ''))
        if kind == 'script.log' or kind == 'script.diagnostic' and event.get('kind') == 'ecs.output':
            message = event.get('message', '').strip()
            if message and re.search(r'本轮请求|下轮请求|本轮结果|Seed|帧|修正|误差|校准|可信|投票|FRLG_REFINEMENT|闪光|出闪|FRLG_TARGET|PRECALIBRATION', message):
                # The full raw stream is authoritative; the compact echo is not another observation.
                if tier == 'daily' or kind == 'script.diagnostic':
                    evidence.append(dict(run_id=rid, number=event.get('round'), timestamp=timestamp, message=message, source=source))

    for path in sorted((logs/'runs').glob('run_*.jsonl')):
        for line, event in events(path):
            if event.get('runId'):
                detailed_ids.add(event['runId'])
            if event.get('id'):
                full_events[event['id']] = event
            accept(event, path.name, line, 'full')
    for path in sorted(logs.glob('run_*.log')):
        for line, event in events(path):
            rid = event.get('runId')
            if rid in detailed_ids:
                if runs[rid]['kind'] != 'frlg':
                    continue
                quality['daily_overlap_events_excluded'] += 1
                if event.get('event') == 'frlg.round':
                    quality['daily_overlap_round_patches'] += 1
                    original = full_events.get(event.get('id'))
                    if original != event:
                        conflicts.append(dict(type='daily_full_event_mismatch', id=event.get('id'), source=f'{path.name}:{line}'))
                continue
            accept(event, path.name, line, 'daily')
    # Only FRLG runs belong to this analysis; shared daily files may contain others.
    runs = {rid:run for rid,run in runs.items() if run['kind']=='frlg'}
    rounds = {key:row for key,row in rounds.items() if key[0] in runs}
    evidence = [row for row in evidence if row['run_id'] in runs]
    contributing_files = {filename for run in runs.values() for filename in run['files']}
    inventory = [item for item in inventory if Path(item['path']).name in contributing_files]
    detailed_ids.intersection_update(runs)

    # Enrich older summaries with their retained, run-specific generation plan.
    for rid, run in runs.items():
        if run['kind'] != 'frlg':
            continue
        manifest = run.pop('manifest', None)
        if not manifest:
            path = args.user_data/'scripts'/'.frlg-runs'/rid/'plan.json'
            if path.exists():
                raw = path.read_bytes()
                manifest = json.loads(raw)
                inventory.append(dict(path=str(path), bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest(), type='plan'))
                run['plan_source'] = str(path)
        if manifest:
            plan = manifest.get('plan', {})
            initial = plan.get('initial_seed', {})
            request = plan.get('request', {})
            opts = manifest.get('easycon118_options', {})
            run.update(target=request.get('pokemon'), location=request.get('location'), category=request.get('category'),
                       game=request.get('game'), target_seed=initial.get('seed'), target_frame=initial.get('advances'),
                       theoretical_seed_ms=initial.get('seed_time'), seed_mode=plan.get('execution',{}).get('seed_mode'),
                       seed_pre=opts.get('precalibration_seed_ns2'), frame_pre=opts.get('precalibration_frame_ns2'),
                       precalibration_context=manifest.get('precalibration',{}).get('context'),
                       startup_scheme=opts.get('seed_startup_scheme'), frame_parity_scheme=opts.get('frame_parity_scheme'))
        path=args.user_data/'scripts'/'.frlg-runs'/rid/'main.ecs'
        if path.exists():
            raw=path.read_bytes()
            sha=hashlib.sha256(raw).hexdigest()
            inventory.append(dict(path=str(path),bytes=len(raw),sha256=sha,type='generated_script'))
            execution_sha=hashlib.sha256('\n'.join(raw.decode('utf-8-sig').splitlines()).encode()).hexdigest()
            run['script_matches_executed']=execution_sha==run['executed_main_sha256'] if run.get('executed_main_sha256') else None
            for key,variable in [('tv_period','TV单次消耗帧'),('menu_cost','普通帧轴菜单额外推进帧')]:
                match=re.search(r'^\$'+variable+r'\s*=\s*(\d+)\s*$',raw.decode('utf-8-sig'),re.M)
                if match:
                    run[key]=int(match[1])
        run.pop('context', None)

    output_rows = []
    for (rid, n), row in sorted(rounds.items(), key=lambda p:(runs[p[0][0]].get('first_at',''),p[0][1])):
        if n <= 0:
            quality['round_zero_records_excluded'] += 1
            continue
        run = runs[rid]
        row.update(tier=run['tier'], target=run.get('target'), location=run.get('location'),
                   seed_mode=run.get('seed_mode'), target_seed=run.get('target_seed'), target_frame=run.get('target_frame'))
        row['time_local'] = local_time(row['first_at'])
        row['date'] = row['time_local'][:10]
        row['has_hit'] = all(k in row for k in ('hitSeed','hitFrame','seedOffset','frameError'))
        row.setdefault('result', '无最终结果')
        for channel in ('history_data', 'raw_data'):
            other = row.pop(channel)
            for field in ('request','nextRequest','hitSeed','hitFrame','seedOffset','frameError'):
                if field in other:
                    quality[f'{channel}_field_checks'] += 1
                    if row.get(field) != other[field]:
                        conflicts.append(dict(run_id=rid, number=n, field=field, channel=channel,
                                              structured=row.get(field), check=other[field]))
        for field in PARAMS:
            row['request_'+field] = row.get('request',{}).get(field)
            row['next_'+field] = row.get('nextRequest',{}).get(field)
        bingo = row.pop('bingo')
        context = (bingo or {}).get('context') or {}
        row['enter_tv'] = context.get('enterTv', bool(row.get('request', {}).get('tv', 0)))
        row['tv_period'] = context.get('tvFrameCost') if row['enter_tv'] else None
        if row['enter_tv'] and row['tv_period'] is None:
            row['tv_period'] = run.get('tv_period')
        row['menu_cost'] = run.get('menu_cost')
        if all(row['request_'+p] is not None for p in PARAMS) and run.get('menu_cost') is not None and run.get('tv_period'):
            # A nominal control budget, not measured game progress or wall-clock frames.
            row['nominal_budget']=row['request_f1']+row['request_f2']+row['request_tv']*run['tv_period']+row['request_menu']*run['menu_cost']
        if row['has_hit']:
            if row['hitFrame']-row['frameError'] != row['target_frame']:
                conflicts.append(dict(type='frame_target_mismatch', run_id=rid, number=n,
                                      inferred=row['hitFrame']-row['frameError'], plan=row['target_frame']))
            if (int(row['hitSeed'],16)==int(row['target_seed'],16)) != (row['seedOffset']==0):
                conflicts.append(dict(type='seed_target_mismatch',run_id=rid,number=n))
            if not row['enter_tv']:
                row['tv_error'], row['residual_error'] = 0, row['frameError']
            elif row['tv_period']:
                row['tv_error'], row['residual_error'] = split_error(row['frameError'], row['tv_period'])
            current = (bingo or {}).get('current') or {}
            if current.get('hitFrame') == row['frameError'] and current.get('seed') == row['seedOffset']:
                quality['bingo_current_checks'] += 1
                if current.get('frame') != row.get('residual_error'):
                    conflicts.append(dict(type='bingo_residual_mismatch',run_id=rid,number=n,current=current,derived=row.get('residual_error')))
            elif bingo:
                quality['bingo_unmatched_or_missing_current'] += 1
            row['evidence_grade'] = 'resolved' if row.get('refinementStatus')=='resolved' else 'reported_point'
        else:
            row['evidence_grade'] = 'target_shiny_success' if row['result']=='目标出闪' else 'no_measured_point'
        output_rows.append(row)

    # Pair only consecutive rounds in the same run, using actual request values.
    transitions = []
    for prev, cur in zip(output_rows, output_rows[1:]):
        if prev['run_id'] != cur['run_id'] or cur['number'] != prev['number']+1:
            continue
        if not all(prev.get('request_'+p) is not None and cur.get('request_'+p) is not None for p in PARAMS):
            continue
        delta = {p:cur['request_'+p]-prev['request_'+p] for p in PARAMS}
        changed = [p for p in PARAMS if delta[p]]
        t = dict(run_id=cur['run_id'], target=cur['target'], from_round=prev['number'], to_round=cur['number'],
                 tier=cur['tier'], changes=changed, delta=delta, before_request=prev.get('request'),
                 after_request=cur.get('request'), proposed_request=prev.get('nextRequest'),
                 proposed_matches_actual=prev.get('nextRequest')==cur.get('request') if prev.get('nextRequest') else None,
                 before_hit=prev['has_hit'], after_hit=cur['has_hit'], after_result=cur['result'])
        for p in ('seedOffset','frameError','tv_error','residual_error'):
            t['before_'+p],t['after_'+p]=prev.get(p),cur.get(p)
        if 'nominal_budget' in prev and 'nominal_budget' in cur:
            t['nominal_frame_delta']=cur['nominal_budget']-prev['nominal_budget']
            if t['before_hit'] and t['after_hit']:
                t['response_minus_nominal']=cur['frameError']-prev['frameError']-t['nominal_frame_delta']
        transitions.append(t)

    grouped={}
    for field in ('tier','target','date','seed_mode'):
        groups=collections.defaultdict(list)
        for row in output_rows:
            groups[str(row.get(field))].append(row)
        grouped[field]={k:metric(v) for k,v in groups.items()}
    frlg_runs=[r for r in runs.values() if r['kind']=='frlg']
    for run in runs.values():
        run['time_local']=local_time(run.get('first_at'))
        if run['kind']=='frlg':
            run.update(metric([r for r in output_rows if r['run_id']==run['run_id']]))
    summary=dict(generated_at=datetime.now(TZ).isoformat(timespec='seconds'),
                 source_files=len(inventory), run_count=len(runs), detailed_runs=len(detailed_ids),
                 frlg_runs=len(frlg_runs),
                 overall=metric(output_rows), by=grouped, quality=dict(quality),
                 parse_errors=errors, conflicts=conflicts,
                 statuses=dict(collections.Counter(r['result'] for r in output_rows)),
                 parameter_coverage={p:sum(r.get('request_'+p) is not None for r in output_rows) for p in PARAMS},
                 missing_tv_period=sum(r['has_hit'] and r['enter_tv'] and not r['tv_period'] for r in output_rows),
                 transitions=len(transitions), transition_proposal_mismatches=sum(t['proposed_matches_actual'] is False for t in transitions),
                 transition_changes=dict(collections.Counter(','.join(t['changes']) or 'unchanged' for t in transitions)))
    summary['point_evidence']=dict(collections.Counter(r.get('note','legacy_reported_point') for r in output_rows if r['has_hit']))
    summary['cohort_definitions'] = {
        'target_shiny': '目标出闪即成功结束；无需反查，不属于反查失败或数据缺口。',
        'hits': '记录了反查 Seed／ADV 的校准样本；其偏差分布不代表整体成功率。',
    }
    summary['generated_script_hash_checks']=dict(collections.Counter(str(r.get('script_matches_executed')) for r in frlg_runs))
    dump(out/'analysis.json',analyze(output_rows,transitions,runs))
    dump(out/'source_inventory.json',inventory)
    dump(out/'runs.json',sorted(runs.values(),key=lambda r:r.get('first_at','')))
    dump(out/'rounds.json',output_rows)
    dump(out/'transitions.json',transitions)
    dump(out/'summary.json',summary)
    with (out/'evidence.jsonl').open('w',encoding='utf-8') as stream:
        for row in evidence:
            stream.write(json.dumps(row,ensure_ascii=False)+'\n')
    print(json.dumps(summary,ensure_ascii=False,indent=2))


if __name__ == '__main__':
    main()
