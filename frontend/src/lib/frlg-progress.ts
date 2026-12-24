import type { LogEntry } from '../contract/types';
import { fmtInt } from './format';

/**
 * 火叶运行页的数据来源。后端只上报脚本执行到第几行，走到哪一步、这一轮离目标差多少都写在脚本自己的输出里，
 * 这里读成页面要用的几项。只认脚本 2.0 的固定格式；认不出时 `known` 为 false，页面退回原始日志。
 *
 * 脚本用 `&` 拼接时会去掉两侧空格，数字前后的空格按可有可无处理。
 */

/** 一轮的四步：重开游戏、等目标帧、抓捕、读能力值反查。 */
export type FrlgStep = 'open' | 'wait' | 'catch' | 'check';
export const FRLG_STEPS: readonly FrlgStep[] = ['open', 'wait', 'catch', 'check'];

/** 一轮的结果：离目标差几个 Seed、差几帧。负数是早了、少了，两个都为 0 就是命中。 */
export interface FrlgShot { round: number; seed: number; frame: number }

/** 脚本自己写明的停止原因。`hit` 命中目标，`shiny` 出闪，`other` 遇到别的闪光（`dex` 是它的图鉴号），`items` 道具数量已够，`stop` 其余。 */
export interface FrlgEnd { kind: 'hit' | 'shiny' | 'other' | 'items' | 'stop'; text: string; dex?: number }

/** 右侧日志的一行。 */
export interface FrlgLine { id: number; ts: number; text: string; tone: 'info' | 'good' | 'warn' | 'error' }

export interface FrlgProgress {
  /** 本次运行从编号大于它的日志开始；0 表示只靠脚本开头的标记判断 */
  from: number;
  /** 读到的最后一条日志，用来接着往下读，并确认手里的日志还是同一份 */
  last: number;
  lastTs: number;
  /** 认出了脚本 2.0 的输出 */
  known: boolean;
  /** 本次运行第一行、最后一行脚本输出的时刻（毫秒） */
  since: number | null;
  until: number | null;
  /** 第几轮。0 是开跑前的检查，null 是还没到 */
  round: number | null;
  /** 这一轮走到哪一步。开跑前没有步骤，为 null */
  step: FrlgStep | null;
  /** 正在做的事，一句话 */
  doing: string;
  /** 每读到一个轮次或阶段标记加一，用来判断还是不是同一段 */
  marks: number;
  shots: FrlgShot[];
  end: FrlgEnd | null;
  /** 脚本说的最后一句话，空行和分隔线不算，还没说过话时为空。没有写明停止原因就结束时，用它说明停在哪里 */
  tail: string;
  lines: FrlgLine[];
  /** 已经读到、还没凑齐的内容，只供下一次接着读 */
  rest: Rest;
}
interface Rest {
  /** 开跑前读到哪里：0 还没开始，1 准备事项，2 启动前检测，3 已进入轮次 */
  boot: 0 | 1 | 2 | 3;
  /** `from` 之前的都读完了，上一次的内容已经清掉 */
  cut: boolean;
  /** 已读到的 Seed 差，等同一段里的帧差 */
  seed: number | null;
  /** 停止原因后面还可能跟几行说明 */
  why: number;
}

/** 右侧最多保留这么多行，更早的看完整日志。 */
const LINE_LIMIT = 300;

const RUN = { known: false, since: null, until: null, round: null, step: null, doing: '', shots: [], end: null, tail: '' } as const;
const REST: Rest = { boot: 0, cut: false, seed: null, why: 0 };
export const NO_PROGRESS: FrlgProgress = { from: 0, last: 0, lastTs: 0, ...RUN, shots: [], marks: 0, lines: [], rest: REST };

const signed = (n: number) => (n > 0 ? '+' : '') + fmtInt(n);
/** 「Seed 差 +2，帧差 −14」。两个都对上时直接说对上了。 */
export const shotText = (s: Pick<FrlgShot, 'seed' | 'frame'>) => (s.seed === 0 && s.frame === 0 ? 'Seed 和帧都对上了' : `Seed 差 ${signed(s.seed)}，帧差 ${signed(s.frame)}`);

/** 阶段编号 → 属于哪一步、正在做什么。按前缀匹配，先写的优先。 */
const STAGES: ReadonlyArray<[prefix: string, step: FrlgStep, doing: string]> = [
  ['shutdown.', 'open', '关闭游戏'],
  ['settings.shortcut', 'open', '登记快捷道具'],
  ['settings.', 'open', '检查游戏设置'],
  ['main.home_buffer', 'open', '启动游戏'],
  ['wild.name', 'catch', '看遇到的是谁'],
  ['wild.unown', 'catch', '看遇到的是谁'],
  ['capture.wait_ready', 'catch', '等战斗画面'],
  ['capture.paralysis', 'catch', '先让它麻痹'],
  ['capture.false_swipe', 'catch', '用点到为止削血'],
  ['capture.', 'catch', '扔球'],
  ['safari.', 'catch', '在狩猎区扔球'],
  ['wild.data', 'check', '读能力值'],
  ['main.jp', 'check', '读能力值'],
];
/** 一个阶段做完以后接着做什么。没有列出的仍显示原来那句。 */
const AFTER: Record<string, [FrlgStep, string]> = { 'shutdown.await_close': ['open', '启动游戏'], 'main.home_buffer': ['wait', '等目标帧'] };

/** 不停机、只是重来或做完一件事的提示。 */
const NOTES: ReadonlyArray<[RegExp, string, FrlgLine['tone']]> = [
  [/^目标获取未完成，重启本轮/, '这次没拿到，重来', 'warn'],
  [/^目标在抓捕前逃跑/, '它逃走了，重来', 'warn'],
  [/^首次反查\/识图失败/, '再试一轮，还不行就停', 'warn'],
  [/^御三家有界反查无结果/, '反查没有结果，下一轮再试', 'warn'],
  [/^Seed与消耗帧精确命中，但/, 'Seed 和帧都对上了，但遇到的不是目标', 'warn'],
  [/^游戏设置检查完成/, '游戏设置检查好了', 'info'],
  [/^固定延迟校准完成/, '固定延迟量好了', 'info'],
  [/^道具目标已存档/, '道具目标已存档，继续下一个', 'good'],
  [/^闪光录像[：:]/, '已保存最近 30 秒的录像', 'info'],
];

/** 空行、分隔线和小节标题，不算一句话。 */
const blank = (text: string) => !text || /^[=\-─—\s]+$/.test(text) || /^【.*】$/.test(text);
/** 去掉「原因:」「建议：」这类开头。 */
const bare = (text: string) => text.replace(/^(?:原因|建议)\s*[：:]\s*/, '').replace(/[。；;]+$/, '');

/**
 * 是否为同一份日志的后续：读到过的那一条还在且没变，或者已经被挤出去、剩下的都比它新。
 * 日志补发前会先清空，这时还分不出是哪一种，读到的先留着，等下一条来了再判断。
 */
function continues(prev: FrlgProgress, logs: LogEntry[]) {
  if (!prev.last || !logs.length) return true;
  if (logs[logs.length - 1].id < prev.last) return false;
  for (let i = logs.length - 1; i >= 0; i--) {
    if (logs[i].id === prev.last) return logs[i].ts === prev.lastTs;
    if (logs[i].id < prev.last) return false;
  }
  return true;
}

/**
 * 接着上次读到的位置往下读，没有新日志时原样返回。日志整份换过（重连、后端重启）时从头读。
 * 脚本明细一秒能写几十行。没有新的日志行或落点时，`lines` 和 `shots` 还是原来那份，页面据此不重画。
 * `from` 是点「开始」那一刻最后一条日志的编号，此后的输出都属于这次运行；不是在本窗口启动的传 0。
 */
export function readFrlg(prev: FrlgProgress, logs: LogEntry[], from = 0): FrlgProgress {
  const same = prev.from === from && continues(prev, logs);
  const base = same ? prev : { ...NO_PROGRESS, from };
  let at = logs.length;
  while (at > 0 && logs[at - 1].id > base.last) at--;
  if (at === logs.length) return same ? prev : base;
  const next: FrlgProgress = { ...base, shots: base.shots.slice(), lines: base.lines.slice(), rest: { ...base.rest } };
  const cut = () => { if (from && !next.rest.cut) { reset(next); next.rest.cut = true; } };
  for (; at < logs.length; at++) {
    if (logs[at].id > from) cut();
    read(next, logs[at]);
  }
  // 后端先报运行、再写日志。这次的第一条还没来也要先清掉上一次的，不然刚开始就出错会显示成上次的「抓到了」。
  if (next.last >= from) cut();
  if (next.lines.length === base.lines.length) next.lines = base.lines;
  else if (next.lines.length > LINE_LIMIT) next.lines = next.lines.slice(-LINE_LIMIT);
  if (next.shots.length === base.shots.length && next.shots.every((shot, i) => shot === base.shots[i])) next.shots = base.shots;
  return next;
}

function read(p: FrlgProgress, log: LogEntry) {
  p.last = log.id;
  p.lastTs = log.ts;
  if (log.level === 'debug') return;
  const text = log.text.trim();
  const say = (words: string, tone: FrlgLine['tone'] = 'info') => { p.lines.push({ id: log.id, ts: log.ts, text: words, tone }); };
  const alarm = log.level === 'warn' || log.level === 'error' ? log.level : null;
  if (log.source !== 'script') {
    if (text) say(text, alarm ?? 'info');
    return;
  }

  // 新一次运行：又读到开头的提示，或者跑过轮次、已经停下之后再次读到。
  const boot = /^运行前(?:必要要求$|确认\s*[：:])/.test(text) ? 1 : /^启动前检测$/.test(text) ? 2 : 0;
  if (boot) {
    if (!p.rest.boot || boot <= p.rest.boot) reset(p);
    p.rest.boot = boot;
    p.known = true;
    p.doing = boot === 1 ? '核对队伍和背包' : '检查脚本设置';
  }
  p.since ??= log.ts;
  p.until = log.ts;
  if (boot) { if (boot === 1) say('开跑前先核对队伍和背包'); return; }

  if (text.startsWith('FRLG_STAGE|')) { stage(p, text, say); return; }
  if (blank(text)) return;
  const { rest } = p, before = p.tail;
  p.tail = text;

  const zero = /^第\s*0\s*轮\s*[：:]?\s*(游戏设置检查|检查游戏设置|固定延迟检测|初始化计时)$/.exec(text);
  const round = zero ? 0 : Number(/^第\s*(\d+)\s*轮\s*(?:开始)?$/.exec(text)?.[1] ?? NaN);
  if (!Number.isNaN(round)) {
    const again = p.round === round && round > 0;
    p.known = true;
    p.marks += 1;
    p.round = round;
    p.step = round ? 'open' : null;
    p.end = null;
    rest.boot = 3; rest.seed = null; rest.why = 0;
    p.doing = zero ? (/设置/.test(zero[1]) ? '检查游戏设置' : '量一次固定延迟') : '重开游戏';
    say(zero ? `开跑前：${p.doing}` : `第 ${round} 轮${again ? '重新' : ''}开始`);
    return;
  }

  // 停止原因后面跟着的说明：第一行替换掉笼统的说法，后面的接上。
  if (rest.why > 0 && p.end) {
    p.end = { ...p.end, text: rest.why === 2 ? bare(text) : `${p.end.text}，${bare(text)}` };
    rest.why -= 1;
    say(bare(text), 'warn');
    return;
  }

  // 本轮结果。完整日志分两行写，精简日志写成一行。
  const brief = /^本轮结果\s*[：:]\s*Seed.*?（偏差\s*(-?\d+)\s*）.*?（偏差\s*(-?\d+)\s*）$/.exec(text);
  const seed = /^与目标Seed差\s*[：:]\s*(-?\d+)\s*个?\s*seed$/i.exec(text);
  if (seed) { p.known = true; rest.seed = Number(seed[1]); return; }
  const frame = rest.seed === null ? null : /^误差\s*[：:]\s*(-?\d+)\s*帧$/.exec(text);
  if (brief || frame) {
    const shot = { round: p.round ?? 0, seed: brief ? Number(brief[1]) : rest.seed!, frame: Number(brief ? brief[2] : frame![1]) };
    rest.seed = null;
    p.known = true;
    p.shots.push(shot);
    p.step = 'check';
    p.doing = '算下一轮怎么调';
    say(`${shot.round ? `第 ${shot.round} 轮：` : ''}${shotText(shot)}`, 'good');
    return;
  }

  if (finish(p, text, before, say)) return;
  const failed = /^本轮反查\/识图错误\s*[：:]\s*(.+)$/.exec(text);
  if (failed) { say(`反查没成功：${failed[1]}`, 'warn'); return; }
  const note = NOTES.find(([pattern]) => pattern.test(text));
  if (note) { say(note[1], note[2]); return; }

  // 认出脚本以后，没认出来的都是给开发者看的明细，只留警告、错误和开跑前要玩家核对的事项。
  if (alarm) say(text, alarm);
  else if (!p.known || rest.boot === 1) say(text);
}

function reset(p: FrlgProgress) {
  Object.assign(p, RUN, { shots: [] });
  p.marks += 1;
  p.rest = { ...REST, cut: p.rest.cut };
}

/** 停止原因。先出现的为准：遇到别的闪光之后，脚本还会再说一句流程结束。 */
function finish(p: FrlgProgress, text: string, before: string, say: (words: string, tone?: FrlgLine['tone']) => void) {
  const end = (value: FrlgEnd, line: string, tone: FrlgLine['tone']) => {
    if (!p.end) { p.end = value; say(line, tone); }
    p.known = true;
    return true;
  };
  if (/^已命中目标，脚本停止/.test(text)) return end({ kind: 'hit', text: '' }, '命中目标，停下来了', 'good');
  if (/^已识别到出闪，脚本停止/.test(text)) return end({ kind: 'shiny', text: '能力页上看到闪光' }, '出闪了，停下来了', 'good');
  if (/^狩猎区闪光抓获成功/.test(text)) return end({ kind: 'shiny', text: '在狩猎区抓到了' }, '狩猎区抓到闪光，停下来了', 'good');
  if (/^道具乱数目标数量已完成/.test(text)) return end({ kind: 'items', text: '' }, '道具目标都存好了，停下来了', 'good');
  const other = /^遇到非目标闪光\s*[：:]\s*图鉴\s*(\d+)/.exec(text);
  if (other) return end({ kind: 'other', text: '', dex: Number(other[1]) }, '遇到别的闪光，停下来了', 'good');
  if (/^结果\s*[：:]\s*失败/.test(text)) {
    const first = !p.end;
    end({ kind: 'stop', text: before ? bare(before) : '脚本的检查没通过' }, '脚本的检查没通过，停下来了', 'error');
    if (first) p.rest.why = 2;
    return true;
  }
  const stop = /^(.+?)[，,；;]\s*(?:停止脚本|脚本停止)(?:并保留当前画面)?$/.exec(text);
  return stop ? end({ kind: 'stop', text: stop[1] }, `停下来了：${stop[1]}`, 'error') : false;
}

function stage(p: FrlgProgress, text: string, say: (words: string) => void) {
  const [, kind, id = ''] = text.split('|');
  const found = STAGES.find(([prefix]) => id.startsWith(prefix));
  p.known = true;
  if (!found || (kind !== 'BEGIN' && kind !== 'END')) return;
  p.marks += 1;
  // 第 0 轮也会重开游戏、走几步，但那是在检查设置和量延迟，不算一轮里的四步。
  if (!p.round) { if (id.startsWith('settings.')) p.doing = found[2]; return; }
  const [step, doing] = (kind === 'END' && AFTER[id]) || [found[1], found[2]];
  if (step !== p.step) {
    if (step === 'wait') say('游戏已启动，等目标帧');
    if (step === 'catch') say('遇到了，开始抓捕');
    if (step === 'check') say('读能力值，反查这一轮');
  }
  p.step = step;
  p.doing = doing;
}

/** 落点里差到多少算到边：脚本的 Seed 搜索窗最宽 ±30，帧差最多几千。 */
const FAR = { seed: 30, frame: 3000 };
/** 这么近的单独放大画，差 1 和差 3 也分得出来。 */
const NEAR = 4;
/** 差值换算成 −1 到 1：4 以内占不到一半，再远按对数压缩，差几千帧也还在场地里。 */
function reach(diff: number, far: number) {
  const n = Math.abs(diff);
  const r = n <= NEAR ? (Math.log1p(n) / Math.log1p(NEAR)) * 0.47 : 0.47 + 0.53 * Math.min(1, Math.log(n / NEAR) / Math.log(far / NEAR));
  return Math.sign(diff) * r;
}
/** 离目标最近的一圈从场地半径的几成开始，圆心留给精灵。 */
export const DROP_INNER = 0.55;
/**
 * 一轮的球落在场地哪里：横向是帧差（少了在左，多了在右），纵向是 Seed 差（早了在上，晚了在下），与脚本自己打印的 BINGO 表同向。
 * 返回以场地半径为 1 的坐标，圆心是目标。没对上的都落在精灵外面，只有两项都为 0 才落在圆心。
 */
export function dropAt(shot: Pick<FrlgShot, 'seed' | 'frame'>): { x: number; y: number } {
  const u = reach(shot.frame, FAR.frame), v = reach(shot.seed, FAR.seed);
  // 方形的两个轴收成圆形，斜着差很多的也不会出界。
  const x = u * Math.sqrt(1 - (v * v) / 2), y = v * Math.sqrt(1 - (u * u) / 2), r = Math.hypot(x, y);
  if (!r) return { x: 0, y: 0 };
  const out = (DROP_INNER + (1 - DROP_INNER) * r) / r;
  return { x: x * out, y: y * out };
}

/** 方案预计用时换算成毫秒，格式是 `时:分:秒.毫秒` 或 `分:秒`。读不懂时返回 null，由页面显示原文。 */
export function planSpan(text: string): number | null {
  const found = /^(?:(\d+):)?(\d{1,2}):(\d{1,2}(?:\.\d+)?)$/.exec(text.trim());
  return found ? Math.round((Number(found[1] ?? 0) * 3600 + Number(found[2]) * 60 + Number(found[3])) * 1000) : null;
}
