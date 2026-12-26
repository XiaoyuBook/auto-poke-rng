import { useRef, type PointerEvent } from 'react';

/**
 * 六项个体值的算盘：一项一根横线，线上 32 颗珠子依次是 0 至 31。
 * 亮着的是可能的取值；给了 `onRange` 就能用指针划过珠子来划定范围，点一颗即只取这一个值。
 */
export interface AbacusRow {
  label: string;
  /** 亮哪些珠子。 */ lit: (value: number) => boolean;
  /** 只剩一个值时整行换成的颜色。 */ sure?: boolean;
  /** 性格的影响，写在名目旁边。 */ trend?: 'up' | 'down';
  /** 名目与线之间的内容，用来放可填的数。 */ start?: React.ReactNode;
  /** 线尾的内容。 */ end?: React.ReactNode;
}
export function Abacus({ rows, onRange, label, tour, className, head }: { rows: AbacusRow[]; onRange?: (row: number, lo: number, hi: number) => void; label: string; tour?: string; className?: string; /** 各列的名目，单元格与每一行对应。 */ head?: React.ReactNode }) {
  const from = useRef<{ row: number; value: number } | null>(null);
  /** 指针落在第几颗上。划出两端时停在 0 和 31。 */
  const at = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    return Math.max(0, Math.min(31, Math.floor(((e.clientX - box.left) / box.width) * 32)));
  };
  const move = (e: PointerEvent<HTMLDivElement>, row: number) => {
    const start = from.current;
    if (!onRange || start?.row !== row) return;
    const value = at(e);
    onRange(row, Math.min(start.value, value), Math.max(start.value, value));
  };
  return (
    <div className={'aba' + (onRange ? ' pick' : '') + (className ? ` ${className}` : '')} role="group" aria-label={label} data-tour={tour}>
      {head && <div className="aba-row head">{head}</div>}
      {rows.map((row, i) => (
        <div className={'aba-row' + (row.sure ? ' sure' : '')} key={row.label}>
          <span className="aba-k">{row.label}{row.trend && <i className={'aba-t ' + row.trend} aria-label={row.trend === 'up' ? '性格提升' : '性格降低'} />}</span>
          {row.start !== undefined && <span className="aba-s num">{row.start}</span>}
          <div className="aba-line" aria-hidden="true"
            onPointerDown={(e) => { if (!onRange || e.button) return; e.currentTarget.setPointerCapture(e.pointerId); from.current = { row: i, value: at(e) }; move(e, i); }}
            onPointerMove={(e) => move(e, i)} onPointerUp={() => { from.current = null; }} onPointerCancel={() => { from.current = null; }}>
            {Array.from({ length: 32 }, (_, value) => <b key={value} className={row.lit(value) ? 'on' : undefined} style={{ ['--v' as string]: value }} title={onRange ? String(value) : undefined} />)}
          </div>
          {row.end !== undefined && <span className="aba-e num">{row.end}</span>}
        </div>
      ))}
    </div>
  );
}
