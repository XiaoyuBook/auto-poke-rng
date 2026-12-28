import { useEffect, useState } from 'react';
import type { Commands } from '../contract/types';
import { fmtDateTime } from '../lib/format';
import { errorText } from '../lib/frames';
import { api } from '../store';

type Runs = Commands['frlg.runs']['res'];

/** 运行编号开头是启动时刻的毫秒数，同一毫秒的另加序号。认不出时显示编号本身。 */
const startedAt = (run: string) => { const ms = Number(/^(\d+)(?:-\d+)?$/.exec(run)?.[1]); return ms ? fmtDateTime(ms) : run; };
const roundName = (round: number) => (round ? `第 ${round} 轮` : '准备阶段');

/** 运行历史：最近的在前，每一轮都能单独导出复现脚本，没有按键记录的写明原因。 */
export function FrlgHistory({ exportScript }: { exportScript: (at?: { run: string; round: number }) => void }) {
  const [runs, setRuns] = useState<Runs | null>(null), [error, setError] = useState('');
  useEffect(() => {
    let active = true;
    api().request('frlg.runs', {}).then((list) => { if (active) setRuns(list); }, (e: unknown) => { if (active) setError(errorText(e)); });
    return () => { active = false; };
  }, []);
  return (
    <section className="fs-history" data-testid="frlg-history">
      <h3>运行历史</h3>
      <p className="fs-tip dim">点选一轮，即导出该轮的复现脚本。脚本仅重放按键，不看画面。</p>
      <p className="fs-tip"><button className="btn link" onClick={() => exportScript()}>导出最近一轮复现脚本</button></p>
      {error && <p className="fs-tip warn-t">未能读取运行历史：{error}</p>}
      {runs && !runs.length && <p className="fs-tip dim">暂无运行记录。</p>}
      {[...(runs ?? [])].reverse().map(({ run, rounds }) => (
        <div key={run} className="fs-run-row" data-run={run}>
          <b className="num">{startedAt(run)}</b>
          <div className="row wrap">
            {rounds.map(({ round, recorded, reason }) => (
              <button key={round} type="button" className="btn xs" disabled={!recorded} title={reason} onClick={() => exportScript({ run, round })}
                aria-label={`导出${roundName(round)}的复现脚本`}>{roundName(round)}</button>
            ))}
          </div>
          {rounds.filter((r) => !r.recorded).map(({ round, reason }) => <p key={round} className="fs-tip dim">{roundName(round)}无法导出：{reason ?? '没有按键记录'}</p>)}
          {!rounds.length && <p className="fs-tip dim">此次运行没有可导出的轮次。</p>}
        </div>
      ))}
    </section>
  );
}
