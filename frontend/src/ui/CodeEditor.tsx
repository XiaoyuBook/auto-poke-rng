import { memo, useEffect, useMemo, useRef, type ReactNode } from 'react';
import { motionScale } from '../lib/motion';
import './code-editor.css';

/** 行高与上边距（像素），与样式表一致。行号、着色和输入框是三层，靠同一个行高逐行对齐。 */
const LINE = 22, PAD = 12;
/** 语句、内建函数与表达式里的关键字，与脚本编译器一致；其余英文指令都是手柄按键。 */
const WORDS = 'IF|ELIF|ELSE|ENDIF|FOR|TO|STEP|NEXT|WHILE|ENDWHILE|BREAK|CONTINUE|END|FUNC|ENDFUNC|RETURN|CALL|IMPORT|WAIT|PRINT|ALERT|RAND|TIME|LEN|AMIIBO|APPEND|BEEP|OCR|CAPTURE|IN|AND|OR|NOT|TRUE|FALSE';
const KINDS = ['note', 'text', 'label', 'name', 'word', 'num'];
const TOKEN = new RegExp(`(#.*)|("[^"]*")|(@[\\p{L}\\p{N}_]+)|(\\$[\\p{L}\\p{N}_$]+|(?<![\\p{L}\\p{N}])_[\\p{L}\\p{N}_]+)|(?<![\\p{L}\\p{N}_])(${WORDS})(?![\\p{L}\\p{N}_])|(?<![\\p{L}\\p{N}_])(\\d+(?:\\.\\d+)?)`, 'giu');

const Line = memo(function Line({ text, className }: { text: string; className?: string }) {
  const out: ReactNode[] = [];
  let at = 0;
  for (const m of text.matchAll(TOKEN)) {
    if (m.index > at) out.push(text.slice(at, m.index));
    out.push(<span key={m.index} className={KINDS[m.slice(1).findIndex((group) => group !== undefined)]}>{m[0]}</span>);
    at = m.index + m[0].length;
  }
  return <div className={className}>{out}{text.slice(at)}</div>;
});

/**
 * 伊机控脚本编辑器。输入框的文字透明，底下一层按语法着色；两层同字体、同行高，光标和选区仍归输入框。
 * `exec` 是正在执行的行，`locked` 之前的行已经执行、不再接受修改，`error` 是出错的行（行号都从 1 起）。
 */
export function CodeEditor({ value, onChange, readOnly, hidden, exec, locked, error, label, testId }: {
  value: string; onChange: (value: string) => void; readOnly?: boolean; /** 暂时让出位置。只是不显示，撤销记录、光标和滚动位置都留着。 */ hidden?: boolean; exec?: number; locked?: number; error?: number; label: string; testId?: string;
}) {
  const box = useRef<HTMLDivElement>(null), last = useRef<number>();
  const lines = useMemo(() => value.split('\n'), [value]);
  useEffect(() => {
    const el = box.current, was = last.current;
    // 收起期间量不到位置。重新显示时当作刚打开，直接翻到正在执行的那一行。
    last.current = hidden ? undefined : exec;
    if (!el || !exec || hidden) return;
    const top = (line: number) => PAD + (line - 1) * LINE, seen = (line: number) => top(line) >= el.scrollTop && top(line) + LINE <= el.scrollTop + el.clientHeight;
    // 上一行还看得见才跟着走，玩家自己翻到别处时不抢位置。
    if ((was && !seen(was)) || seen(exec)) return;
    el.scrollTo({ top: top(exec) - el.clientHeight / 2, behavior: motionScale() ? 'smooth' : 'auto' });
  }, [exec, hidden]);
  return (
    <div className="ed" ref={box} hidden={hidden} data-tour="script-code">
      <div className="ed-nums num" aria-hidden>
        {lines.map((_, i) => <div key={i} className={exec === i + 1 ? 'exec' : error === i + 1 ? 'err' : undefined}>{i + 1}</div>)}
      </div>
      <div className="ed-code">
        {exec && <div className="ed-now" style={{ top: PAD + (exec - 1) * LINE }} />}
        <pre aria-hidden>{lines.map((line, i) => <Line key={i} text={line} className={locked && i + 1 < locked ? 'past' : undefined} />)}</pre>
        <textarea spellCheck={false} autoCapitalize="off" autoComplete="off" value={value} readOnly={readOnly} onChange={(e) => onChange(e.target.value)} data-testid={testId} aria-label={label} />
      </div>
    </div>
  );
}
