/**
 * 六位号码画成一串带数字的精灵球，一颗一位，和运行页上写着 Seed 的那种球是同一个画法：
 * 腰带压低，数字写在上半。训练家卡片上显示的就是这六位，前面补的零也照样画出来。
 */

/** 球半径和一颗占的宽度。 */
const R = 47, PITCH = 106, CUT = 0.62, NAVY = '#221a42';
const HALF = Math.sqrt(1 - CUT * CUT) * R, LOW = CUT * R;

export type BallTone = 'sky' | 'gold' | 'past';
const FILL: Record<BallTone, string> = { sky: '#4dc8ff', gold: '#ffd23f', past: 'var(--bead-past)' };

/** `lit`：从右边数起已经填上的位数，其余画成空位；录入时用，平时整串都亮。 */
export function NumberBalls({ text, lit = text.length, tone = 'sky', thread = true, className }: { text: string; lit?: number; tone?: BallTone; thread?: boolean; className?: string }) {
  const w = text.length * PITCH - (PITCH - 2 * R);
  return (
    <svg className={'nb' + (className ? ' ' + className : '')} viewBox={`0 0 ${w} ${2 * R}`} aria-hidden="true">
      {thread && <rect className="nb-line" x={-24} y={R - 5} width={w + 48} height={10} rx={5} />}
      {[...text].map((d, i) => {
        const on = i >= text.length - lit;
        return (
          <g key={i} className={on ? 'on' : 'off'} transform={`translate(${R + i * PITCH} ${R})`}>
            <circle className="nb-b" r={R} />
            <path d={`M${-HALF} ${LOW}A${R} ${R} 0 1 1 ${HALF} ${LOW}z`} fill={on ? FILL[tone] : undefined} className="nb-t" />
            <rect className="nb-w" x={-HALF} y={LOW - 3.6} width={HALF * 2} height={7.2} fill={NAVY} />
            {on && <ellipse cx={-17} cy={-26} rx={11} ry={5.6} fill="#fff" opacity={0.36} transform="rotate(-31 -17 -26)" />}
            {/* 数字换了就重新弹一下，录入时能看出是哪几位在动。 */}
            <text key={`${on}${d}`} y={16}>{d}</text>
          </g>
        );
      })}
    </svg>
  );
}
