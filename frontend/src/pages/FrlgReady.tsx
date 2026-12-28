import { useEffect, useState } from 'react';
import type { FrlgPlanRequest, FrlgTargets } from '../contract/types';
import { errorText } from '../lib/frames';
import { searchOnly, targetGroup } from '../lib/frlg-targets';
import { frlgSay } from '../lib/frlg-words';
import { api, useStore } from '../store';

const NONE: FrlgTargets[] = [];

/** 读取 `game` 的目标清单。换了游戏或连接就重读，旧的回执不算数。读不到时目标照常可选，启动前还有资格检查。 */
export function useFrlgTargets(game: string) {
  const connected = useStore((s) => s.connected);
  const [read, setRead] = useState<{ game: string; list: FrlgTargets[]; error: string }>({ game: '', list: NONE, error: '' });
  useEffect(() => {
    if (!connected) return;
    let active = true;
    api().request('frlg.targets', { game }).then(
      (list) => { if (active) setRead({ game, list, error: '' }); },
      (error: unknown) => { if (active) setRead({ game, list: NONE, error: errorText(error) }); },
    );
    return () => { active = false; };
  }, [connected, game]);
  return read.game === game ? read : { game, list: NONE, error: '' };
}

/** 选中的目标开跑前要准备什么；未经实机验证的先标明，不能自动运行时写明原因。 */
export function FrlgReady({ targets, error, target }: { targets: FrlgTargets[]; error: string; target: Pick<FrlgPlanRequest, 'category' | 'location' | 'pokemon'> }) {
  const group = targetGroup(targets, target);
  if (error) return <p className="fs-ready warn-t" data-testid="frlg-ready">未能读取准备事项：{error}</p>;
  if (!group) return null;
  if (group.reason) return (
    <section className="fs-ready" data-testid="frlg-ready">
      <h3>{!group.searchable ? '不能搜索方案，也不能自动运行' : searchOnly(targets) ? '不能自动运行，仅能搜索方案' : '不能自动运行'}</h3>
      <p className="warn-t">{frlgSay(group.reason)}</p>
    </section>
  );
  return (
    <section className="fs-ready" data-testid="frlg-ready">
      {group.unverified && <p className="warn-t" data-testid="frlg-target-unverified">未经实机验证</p>}
      <h3>开始前请准备</h3>
      <ul>{group.needs.map((need) => <li key={need}>{need}</li>)}</ul>
    </section>
  );
}
