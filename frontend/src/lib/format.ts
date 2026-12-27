/** 千分位用窄空格分组：1 234 562。等宽字体下对齐，复制时去除。 */
export function fmtInt(n: number | undefined | null): string {
  if (n === undefined || n === null || Number.isNaN(n)) return '—';
  const neg = n < 0;
  const s = Math.abs(Math.round(n)).toString();
  let out = '';
  for (let i = 0; i < s.length; i++) {
    if (i > 0 && (s.length - i) % 3 === 0) out += '\u2009';
    out += s[i];
  }
  return (neg ? '−' : '') + out;
}

/** 帧数。能写尽时以万、亿为单位，读起来比一串零快；写不尽的照实写全，不作四舍五入。 */
export const fmtFrames = (n: number) => (n >= 1e8 && n % 1e6 === 0 ? `${+(n / 1e8).toFixed(2)} 亿帧` : n >= 1e4 && n % 100 === 0 ? `${+(n / 1e4).toFixed(2)} 万帧` : `${fmtInt(n)} 帧`);

export function fmtSigned(n: number) {
  return (n > 0 ? '+' : n < 0 ? '' : '±') + fmtInt(n);
}

export function tid6(n: number) {
  return Math.max(0, Math.min(999999, Math.floor(n))).toString().padStart(6, '0');
}

/** 64 位 Seed：统一大写 16 位，界面按 4 位分组显示 */
export function normSeed(s: string) {
  return s.replace(/^0x/i, '').replace(/[^0-9a-f]/gi, '').toUpperCase().padStart(16, '0').slice(-16);
}
export function seedGroups(s?: string) {
  if (!s) return ['————'];
  const n = normSeed(s);
  return [n.slice(0, 4), n.slice(4, 8), n.slice(8, 12), n.slice(12, 16)];
}

export function fmtDuration(ms: number, tenths = true): string {
  if (!Number.isFinite(ms)) return '—';
  const neg = ms < 0;
  ms = Math.abs(ms);
  const h = Math.floor(ms / 3600000);
  const m = Math.floor((ms % 3600000) / 60000);
  const s = Math.floor((ms % 60000) / 1000);
  const d = Math.floor((ms % 1000) / 100);
  const mm = h > 0 ? `${h}:${String(m).padStart(2, '0')}` : String(m).padStart(2, '0');
  return `${neg ? '−' : ''}${mm}:${String(s).padStart(2, '0')}${tenths ? '.' + d : ''}`;
}

/** 大数字用的已用时间：不满一分钟只写秒数，之后写成 1:05。 */
export function fmtClockSpan(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return s < 60 ? String(s) : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

export function fmtElapsed(ms: number) {
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${s} 秒`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} 分 ${s % 60} 秒`;
  return `${Math.floor(m / 60)} 小时 ${m % 60} 分`;
}

export function fmtClock(ts: number, withSec = true) {
  const d = new Date(ts);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}${withSec ? ':' + p(d.getSeconds()) : ''}`;
}

export function fmtDateTime(ts: number) {
  const d = new Date(ts);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}.${p(d.getMonth() + 1)}.${p(d.getDate())} ${fmtClock(ts)}`;
}

export function rectText(r: { x: number; y: number; w: number; h: number }) {
  return `位于 ${r.x}, ${r.y}，大小 ${r.w}×${r.h}`;
}

export async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return ok;
  }
}

export function downloadText(name: string, text: string, mime = 'text/csv;charset=utf-8') {
  const blob = new Blob(['\ufeff' + text], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 5000);
}

/** 去掉扩展名的文件名：界面上称呼脚本与配置时用。 */
export const fileName = (name?: string | null) => name?.replace(/\.(txt|json|ecs)$/i, '') ?? '';
