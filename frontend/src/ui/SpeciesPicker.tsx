import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { I } from './icons';
import { isComposing, matchOption, type SSOption } from './SearchSelect';

/**
 * 精灵选择：按类别分组平铺图标，点一下即选中；输入名称片段或图鉴号筛选，回车选第一个结果；没有输入时回车不改选择。
 * 只回报选择。定点页点了就写进草稿，火叶的目标弹窗等「确定」才生效。
 */
export function SpeciesPicker<V extends string | number>({ value, options, onChange, head, label, testId }: {
  value: V;
  options: SSOption<V>[];
  onChange: (v: V) => void;
  /** 搜索框上方的内容，例如遭遇方式与地点 */
  head?: ReactNode;
  label: string;
  testId: string;
}) {
  const [q, setQ] = useState('');
  const list = useRef<HTMLDivElement>(null);
  const groups = useMemo(() => {
    const out = new Map<string, SSOption<V>[]>();
    for (const o of options) if (matchOption(o, q)) out.set(o.group ?? '', [...(out.get(o.group ?? '') ?? []), o]);
    return [...out];
  }, [options, q]);
  useEffect(() => { list.current?.querySelector('[aria-checked=true]')?.scrollIntoView({ block: 'nearest' }); }, []);
  const pick = (v: V) => { if (v !== value) onChange(v); };
  return (
    <div className="spk">
      {head}
      <label className="spk-q">
        <I.search s={13} />
        <input value={q} autoFocus placeholder="名称片段或图鉴号" aria-label={label} spellCheck={false} data-testid={testId}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => {
            if (isComposing(e)) return;
            if (e.key === 'Enter') {
              e.preventDefault();
              if (q.trim() && groups.length) { pick(groups[0][1][0].value); setQ(''); }
            } else if (e.key === 'Escape' && q) {
              // 第一次 Esc 只清空搜索，再按才收起或关闭。
              e.preventDefault();
              setQ('');
            }
          }} />
      </label>
      <div className="spk-list" ref={list} role="radiogroup" aria-label={label}>
        {groups.map(([group, items]) => (
          <div key={group} className="spk-g">
            {group && <h4>{group}</h4>}
            <div className="spk-grid">
              {items.map((o) => (
                <button key={o.value} type="button" role="radio" aria-checked={o.value === value} className={'spk-i' + (o.value === value ? ' on' : '')}
                  title={o.hint ? `${o.label} ${o.hint}` : o.label} onClick={() => pick(o.value)} data-value={o.value}>
                  {o.icon ?? <I.target s={18} />}
                  <span>{o.label}</span>
                </button>
              ))}
            </div>
          </div>
        ))}
        {!groups.length && <p className="fm-empty">{options.length ? '没有匹配的精灵。' : '这里没有可选的精灵。'}</p>}
      </div>
    </div>
  );
}
