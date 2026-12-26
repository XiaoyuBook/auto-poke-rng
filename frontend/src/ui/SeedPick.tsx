import { useRef } from 'react';
import { createPortal } from 'react-dom';
import type { SeedConfig, SeedConfigKind } from '../contract/types';
import { editSeedDraft } from '../lib/seed-drafts';
import { beginSeedEdit, useStore } from '../store';
import { NumInput } from './common';
import { I } from './icons';
import { SearchSelect, type SSOption } from './SearchSelect';
import { SeedEditCard, useScopedSeedEditor } from './SeedConfigEditor';

const file = (name: string) => name.replace(/\.json$/i, '');
const KIND: Record<SeedConfigKind, string> = { normal: '定点', tid: 'TID', transition: '过场', starter: '御三家' };

/** 选一份测种配置：能搜的下拉列表，旁边是框选眼睛和新建。改过没保存的参数会带进弹窗，不会丢。 */
export function SeedPick({ id, kinds, fixed, list, scope, testId, label, placeholder, focusSeq, onPick }: {
  id?: string; /** 不写就列出全部，按用途分组。 */ kinds?: SeedConfigKind[]; fixed?: boolean; list: SeedConfig[]; scope: string; testId: string; label: string; placeholder?: string; focusSeq?: number; onPick: (id: string) => void;
}) {
  const drafts = useStore((s) => s.seedDrafts);
  const cur = list.find((c) => c.id === id);
  const options: SSOption<string>[] = (Object.keys(KIND) as SeedConfigKind[]).filter((k) => !kinds || kinds.includes(k)).flatMap((k) => list.filter((c) => c.kind === k).map((c) => (
    { value: c.id, label: file(c.id), keywords: c.id, group: kinds?.length === 1 ? undefined : KIND[k], hint: drafts[c.id] ? '已修改，尚未保存' : `阈值 ${c.threshold.toFixed(2)}` })));
  const editing = useScopedSeedEditor(scope, id, fixed ? undefined : onPick);
  const open = (mode: 'edit' | 'create') => { if (cur) void beginSeedEdit(mode, cur.id, scope); };
  if (id && !cur) options.unshift({ value: id, label: `${file(id)}（未找到）` });
  return (
    <div className="hs-cfg">
      {fixed ? <span className="hs-cfgn"><I.lock s={15} />{file(id ?? '')}</span>
        : <SearchSelect key={focusSeq ?? 0} value={id ?? ''} options={options} onChange={onPick} autoOpen={!!focusSeq} testId={testId} ariaLabel={label} placeholder={placeholder} emptyText="没有名称相符的配置" />}
      <button className="btn" disabled={!cur} onClick={() => open('edit')} title="在画面上重新框选眼睛模板与识别范围" data-testid={testId + '-edit'}><I.crop s={15} />框选眼睛</button>
      <button className="btn icon" disabled={!cur || !!cur.locked?.length} onClick={() => open('create')} title="以当前配置为蓝本新建" aria-label="新建配置" data-testid={testId + '-new'}><I.plus s={16} /></button>
      {/* 弹窗挂在外壳上：台面入场时带位移，弹窗留在里面会先按台面的大小排版，画布量到的尺寸就错了。 */}
      {editing && createPortal(<SeedEditCard testId={testId} />, document.querySelector('.shell') ?? document.body)}
    </div>
  );
}

/** 这份配置在当前画面上认不认得出眼睛，旁边直接改阈值。`calm`：画面还没到要识别的那一刻，认不出不算出错。 */
export function SeedMatch({ base, id, need, calm }: { base?: SeedConfig; id: string; need: number; calm?: string }) {
  const online = useStore((s) => s.devices.video.status === 'connected');
  const overlay = useStore((s) => s.overlay);
  // 眨眼那一下分数会掉下去，取最近 1.2 秒里最高的一次，数字不跟着眨。
  const seen = useRef<{ id: string; at: number; score: number }[]>([]);
  const now = performance.now();
  if (overlay.matchConfigId === id && overlay.matchScore !== undefined && seen.current.at(-1)?.at !== now) seen.current.push({ id, at: now, score: overlay.matchScore });
  seen.current = seen.current.filter((x) => x.id === id && now - x.at < 1200);
  const score = online && overlay.matchConfigId === id && seen.current.length ? Math.max(...seen.current.map((x) => x.score)) : undefined;
  const ok = score !== undefined && score >= need;
  const state = !online ? '视频源未连接，接入后显示匹配度' : !base ? '配置文件不存在' : score === undefined ? overlay.matchReason ?? '正在匹配当前画面' : ok ? '匹配度达标，眼睛已识别' : calm ?? '匹配度不足，请另选配置或重新框选';
  return (
    <div className="hs-par wide hs-match">
      <span className={score === undefined || (!ok && calm) ? '' : ok ? 'yes' : 'no'}>{score !== undefined && <b className="num" data-testid="eye-score">{score.toFixed(2)}</b>}{state}</span>
      {base && <label><em>匹配阈值</em><NumInput value={need} min={0} max={1} step={0.01} onChange={(v) => editSeedDraft(base, { threshold: Math.round(v * 100) / 100 })} aria-label="匹配阈值" data-testid="par-threshold" /></label>}
    </div>
  );
}
