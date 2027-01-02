import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { I } from './icons';
import { isComposing, matchOption, type SSOption } from './SearchSelect';

/** 按回车时选哪一个：筛选结果里第一个能选的；没有输入或都不能选时不选。 */
export const enterPick = <V,>(options: SSOption<V>[], q: string) => (q.trim() ? options.find((o) => !o.why && matchOption(o, q)) : undefined);

/** 同一组里有同样说明（不能选的原因或能选的标记）的归到一起，每种只写一次。 */
function notes<V>(items: SSOption<V>[], key: 'why' | 'mark') {
  const out = new Map<string, string[]>();
  for (const o of items) { const text = o[key]; if (text) out.set(text, [...(out.get(text) ?? []), o.label]); }
  return [...out];
}

/**
 * 宝可梦选择：按类别分组平铺图标，点一下即选中；输入名称片段或图鉴号筛选，回车选第一个结果；没有输入时回车不改选择。
 * 只回报选择，由页面立即写进各自的设置。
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
        <input value={q} autoFocus placeholder="按名称或图鉴号查找" aria-label={label} spellCheck={false} data-testid={testId}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => {
            if (isComposing(e)) return;
            if (e.key === 'Enter') {
              e.preventDefault();
              const first = enterPick(options, q);
              if (first) { pick(first.value); setQ(''); }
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
                  disabled={!!o.why} title={o.why || (o.hint ? `${o.label} ${o.hint}` : o.label)} onClick={() => pick(o.value)} data-value={o.value}>
                  {o.icon === undefined ? <I.target s={18} /> : o.icon}
                  <span>{o.label}</span>
                </button>
              ))}
            </div>
            {(['mark', 'why'] as const).flatMap((key) => notes(items, key).map(([text, names]) => <p key={text} className={key === 'why' ? 'spk-why' : 'spk-why warn-t'}>{names.length < items.length && `${names.join('、')}：`}{text}</p>))}
          </div>
        ))}
        {!groups.length && <p className="fm-empty">{options.length ? '没有相符的宝可梦。' : '此处没有可选的宝可梦。'}</p>}
      </div>
    </div>
  );
}
