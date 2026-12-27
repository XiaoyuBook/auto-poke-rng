import type { LogEntry } from '../contract/types';
import { fmtInt } from './format';

/**
 * 火叶运行页的数据来源。后端只上报脚本执行到第几行，走到哪一步、这一轮离目标差多少都写在脚本自己的输出里，
 * 这里读成页面要用的几项。只认脚本 2.0 的固定格式；认不出时 `known` 为 false，页面退回原始日志。
 *
 * 脚本用 `&` 拼接时会去掉两侧空格，数字前后的空格按可有可无处理。
 *
 * 原生校准不跑脚本，由后端自己写进度，来源是 `frlg`，格式见 `crates/bdsp_core_gateway/src/frlg/native.rs`，单独读。
 */

/** 一轮的四步：重开游戏、等目标帧、抓捕、读能力值反查。 */
export type FrlgStep = 'open' | 'wait' | 'catch' | 'check';
export const FRLG_STEPS: readonly FrlgStep[] = ['open', 'wait', 'catch', 'check'];

/** 一轮的结果：离目标差几个 Seed、差几帧。负数是早了、少了，两个都为 0 就是命中。 */
export interface FrlgShot { round: number; seed: number; frame: number }

/**
 * 写明的停止原因。`hit` 命中目标，`shiny` 出闪，`other` 遇到别的闪光（`dex` 是它的图鉴号），`items` 道具数量已够，`stop` 其余。
 * 原生校准另有 `maybe` 按 ID 推算可能是闪光、要玩家自己看，`done` 按选好的轮数跑完了。
 * `wild` 表示停在战斗里、还没抓；`name` 是只知道英文名、不知道图鉴号时的名字。
 */
export interface FrlgEnd { kind: 'hit' | 'shiny' | 'other' | 'items' | 'stop' | 'maybe' | 'done'; text: string; dex?: number; name?: string; wild?: boolean }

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
  /** 原生校准：这一轮反查出几个候选、遇到的是几号 */
  hits: number; dex: number;
}

/** 右侧最多保留这么多行，更早的看完整日志。 */
const LINE_LIMIT = 300;

const RUN = { known: false, since: null, until: null, round: null, step: null, doing: '', shots: [], end: null, tail: '' } as const;
const REST: Rest = { boot: 0, cut: false, seed: null, why: 0, hits: 0, dex: 0 };
export const NO_PROGRESS: FrlgProgress = { from: 0, last: 0, lastTs: 0, ...RUN, shots: [], marks: 0, lines: [], rest: REST };

const signed = (n: number) => (n > 0 ? '+' : '') + fmtInt(n);
/** 「Seed 差 +2，帧差 −14」。两个都为零时直接说命中。 */
export const shotText = (s: Pick<FrlgShot, 'seed' | 'frame'>) => (s.seed === 0 && s.frame === 0 ? 'Seed 与帧均命中' : `Seed 差 ${signed(s.seed)}，帧差 ${signed(s.frame)}`);

/** 阶段编号 → 属于哪一步、正在做什么。按前缀匹配，先写的优先。 */
const STAGES: ReadonlyArray<[prefix: string, step: FrlgStep, doing: string]> = [
  ['shutdown.', 'open', '关闭游戏'],
  ['settings.shortcut', 'open', '登记快捷道具'],
  ['settings.', 'open', '检查游戏设置'],
  ['main.home_buffer', 'open', '启动游戏'],
  ['wild.name', 'catch', '核对遭遇的宝可梦'],
  ['wild.unown', 'catch', '核对遭遇的宝可梦'],
  ['capture.wait_ready', 'catch', '等待战斗画面'],
  ['capture.paralysis', 'catch', '使其麻痹'],
  ['capture.false_swipe', 'catch', '以点到为止削减 HP'],
  ['capture.', 'catch', '投掷精灵球'],
  ['safari.', 'catch', '于狩猎地带投球'],
  ['wild.data', 'check', '读取能力值'],
  ['main.jp', 'check', '读取能力值'],
];
/** 一个阶段做完以后接着做什么。没有列出的仍显示原来那句。 */
const AFTER: Record<string, [FrlgStep, string]> = { 'shutdown.await_close': ['open', '启动游戏'], 'main.home_buffer': ['wait', '等待目标帧'] };

/** 不停机、只是重来或做完一件事的提示。 */
const NOTES: ReadonlyArray<[RegExp, string, FrlgLine['tone']]> = [
  [/^目标获取未完成，重启本轮/, '本次未能取得，重新开始本轮', 'warn'],
  [/^目标在抓捕前逃跑/, '宝可梦已逃走，重新开始本轮', 'warn'],
  [/^首次反查\/识图失败/, '再试一轮，若仍失败即停止', 'warn'],
  [/^御三家有界反查无结果/, '反查无解，下一轮再试', 'warn'],
  [/^Seed与消耗帧精确命中，但/, 'Seed 与帧均命中，但遇到的并非目标', 'warn'],
  [/^游戏设置检查完成/, '游戏设置检查完毕', 'info'],
  [/^固定延迟校准完成/, '固定延迟测量完毕', 'info'],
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
  // 后端先报运行、再写日志。这次的第一条还没来也要先清掉上一次的，不然刚开始就出错会显示成上次的「命中目标」。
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
  if (log.source === 'frlg' && !alarm && native(p, log.ts, text, say)) return;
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
    p.doing = boot === 1 ? '核对队伍与背包' : '检查脚本设置';
  }
  p.since ??= log.ts;
  p.until = log.ts;
  if (boot) { if (boot === 1) say('请先核对队伍与背包'); return; }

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
    p.doing = zero ? (/设置/.test(zero[1]) ? '检查游戏设置' : '测量固定延迟') : '重启游戏';
    say(zero ? `准备阶段：${p.doing}` : `第 ${round} 轮${again ? '重新' : ''}开始`);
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
    p.doing = '推算下一轮的修正';
    say(`${shot.round ? `第 ${shot.round} 轮：` : ''}${shotText(shot)}`, 'good');
    return;
  }

  if (finish(p, text, before, say)) return;
  const failed = /^本轮反查\/识图错误\s*[：:]\s*(.+)$/.exec(text);
  if (failed) { say(`反查未成功：${failed[1]}`, 'warn'); return; }
  const note = NOTES.find(([pattern]) => pattern.test(text));
  if (note) { say(note[1], note[2]); return; }

  // 认出脚本以后，没认出来的都是给开发者看的明细，只留警告、错误和启动前要玩家核对的事项。
  if (alarm) say(text, alarm);
  else if (!p.known || rest.boot === 1) say(text);
}

function reset(p: FrlgProgress) {
  Object.assign(p, RUN, { shots: [] });
  p.marks += 1;
  p.rest = { ...REST, cut: p.rest.cut };
}

/** 原生校准里只给开发者看的明细。 */
const NATIVE_NOISE = /^(?:原生校准已启动|初始化(?:开始|结束)|原生开场|HOME_BUFFER 等待|已确认电视首屏|甜甜香气到野生名称出现|能力值|\d+ 级，性格|第 \d+ 轮累计校正|反查 Seed)/;

/** 读原生校准的一行。认得的返回 true，不认得的照其他来源原样显示。 */
function native(p: FrlgProgress, ts: number, text: string, say: (words: string, tone?: FrlgLine['tone']) => void): boolean {
  const { rest } = p;
  const at = (step: FrlgStep, doing: string) => { p.step = p.round ? step : null; p.doing = p.round ? doing : p.doing; p.marks += 1; };
  // 「已完成」只是暂时的结论，后面真出了问题时让位给具体原因。
  const end = (value: FrlgEnd, line: string, tone: FrlgLine['tone']) => { if (!p.end || p.end.kind === 'done') { p.end = value; if (line) say(line, tone); } return true; };
  const round = /^原生第 (\d+) 轮，/.exec(text);
  if (round) {
    const n = Number(round[1]);
    // 第 0 轮之前如果已经读到过轮次，那是上一次运行的。
    if (n === 0 && p.round !== null) reset(p);
    p.known = true;
    p.marks += 1;
    p.round = n;
    p.step = n ? 'open' : null;
    p.end = null;
    p.since ??= ts;
    p.until = ts;
    rest.boot = 3; rest.why = 0; rest.hits = 0; rest.dex = 0;
    p.doing = n ? '重启游戏' : '测量固定延迟';
    say(n ? `第 ${n} 轮开始` : `准备阶段：${p.doing}`);
    return true;
  }
  if (/^初始化开始/.test(text)) { p.since ??= ts; if (p.round === null) p.doing = '自 HOME 重启游戏'; }
  // 其余的话只有在校准跑起来以后才会出现；脚本入口也会写初始化明细。
  const found = p.round === null ? NATIVE_NOISE.test(text) || /^原生校准停止，/.test(text) : true;
  if (!found) return false;
  if (p.since !== null) p.until = ts;

  const hits = /^原生反查 (\d+) 个候选/.exec(text);
  if (hits) { rest.hits = Number(hits[1]); return true; }
  // 行差、帧差都是实际减目标，正数是晚了、多了，与脚本 2.0 的写法同向。候选不止一个时分不清是哪一个，不算落点。
  const drop = /^反查 Seed .*?，索引偏差 ([+-]\d+)，帧偏差 ([+-]\d+)，/.exec(text);
  if (drop) {
    if (rest.hits === 1) {
      const shot = { round: p.round ?? 0, seed: Number(drop[1]), frame: Number(drop[2]) };
      p.shots.push(shot);
      say(`第 ${shot.round} 轮：${shotText(shot)}`, 'good');
      p.doing = '推算下一轮的修正';
    }
    return true;
  }
  const met = /^精灵和名称一致，.*（(\d+)）$/.exec(text);
  if (met) { rest.dex = Number(met[1]); return true; }
  const shiny = /^原生校准在(.+)检测到闪光，保留现场$/.exec(text);
  if (shiny) {
    const where = shiny[1], name = / 精灵图$/.test(where) ? where.replace(/ 精灵图$/, '') : undefined, wild = where !== '能力页';
    return end({ kind: 'shiny', text: wild ? '于战斗中出闪' : '于能力页确认闪光', wild, ...(name ? { name } : { dex: rest.dex }) }, '出闪，已停止', 'good');
  }
  if (/^按表里 ID 复算候选含闪光/.test(text)) return end({ kind: 'maybe', text: '', dex: rest.dex }, '依存档的 ID 推算，或为闪光，已停止', 'good');
  if (/^Seed、消耗帧与目标物种一致/.test(text)) return end({ kind: 'hit', text: '' }, '命中目标，已停止', 'good');
  if (/^Seed 和消耗帧已对齐，实际物种与目标不同/.test(text)) return end({ kind: 'stop', text: 'Seed 与帧均命中，但遇到的并非目标' }, 'Seed 与帧均命中，但遇到的并非目标，已停止', 'warn');
  if (/^候选有多解/.test(text)) return end({ kind: 'stop', text: `反查得 ${rest.hits} 个候选，无法确定唯一结果` }, `反查得 ${rest.hits} 个候选，无法确定唯一结果，已停止`, 'warn');
  if (/^实测偏差无需调整/.test(text)) return end({ kind: 'stop', text: '偏差已无可调整' }, '偏差已无可调整，已停止', 'warn');
  const miss = /^第 \d+ 轮反查无解，连续 (\d+) 轮$/.exec(text);
  if (miss) { say(miss[1] === '1' ? '反查无解' : `反查无解，已连续 ${miss[1]} 轮`, 'warn'); return true; }
  const stop = /^原生校准停止，(.+)$/.exec(text);
  if (stop) { p.known = true; return end({ kind: 'stop', text: bare(stop[1]) }, `已停止：${bare(stop[1])}`, 'error'); }
  if (/^(?:首轮校准|第 \d+ 轮校准|自动复测)完成，结果已写入/.test(text)) return end({ kind: 'done', text: '' }, '', 'info');

  if (/^实测 F1 /.test(text)) { say('固定延迟测量完毕'); return true; }
  if (/^原生封面 /.test(text)) { if (p.round) at('wait', '等待目标帧'); return true; }
  if (/^甜甜香气推帧 /.test(text)) { at('wait', '等待目标帧'); say('游戏已启动，等待目标帧'); return true; }
  if (/^正在核对野生精灵与名称/.test(text)) { at('catch', '核对遭遇的宝可梦'); say('遭遇宝可梦，开始捕捉'); return true; }
  if (/^确认普通遭遇/.test(text)) { at('catch', '投掷精灵球'); return true; }
  if (/^抓获成功/.test(text)) { at('catch', '返回地图'); return true; }
  if (/^已回到地图/.test(text)) { at('check', '读取能力值'); say('读取能力值，反查本轮'); return true; }
  if (/^校正后预计等待/.test(text)) { p.doing = '推算下一轮的修正'; return true; }
  if (/^本轮保留当前时序/.test(text)) { say('暂不调整，再采集一轮'); return true; }
  return NATIVE_NOISE.test(text);
}

/** 原生校准只说看到了闪光。遇到的不是目标时换成「别的闪光」，免得页面说成抓到了目标。`species` 是目标的图鉴号，不知道时为 0。 */
export function sortShiny(p: FrlgProgress, dexOf: (name: string) => number, species: number): FrlgProgress {
  const end = p.end;
  if (end?.kind !== 'shiny' || (!end.name && !end.dex)) return p;
  const dex = end.dex || Math.max(0, dexOf(end.name!));
  return dex && dex !== species ? { ...p, end: { ...end, kind: 'other', dex } } : p;
}

/** 停止原因。先出现的为准：遇到别的闪光之后，脚本还会再说一句流程结束。 */
function finish(p: FrlgProgress, text: string, before: string, say: (words: string, tone?: FrlgLine['tone']) => void) {
  const end = (value: FrlgEnd, line: string, tone: FrlgLine['tone']) => {
    if (!p.end) { p.end = value; say(line, tone); }
    p.known = true;
    return true;
  };
  if (/^已命中目标，脚本停止/.test(text)) return end({ kind: 'hit', text: '' }, '命中目标，已停止', 'good');
  if (/^已识别到出闪，脚本停止/.test(text)) return end({ kind: 'shiny', text: '于能力页确认闪光' }, '出闪，已停止', 'good');
  if (/^狩猎区闪光抓获成功/.test(text)) return end({ kind: 'shiny', text: '于狩猎地带捕获' }, '于狩猎地带捕获闪光，已停止', 'good');
  if (/^道具乱数目标数量已完成/.test(text)) return end({ kind: 'items', text: '' }, '道具目标均已保存，已停止', 'good');
  const other = /^遇到非目标闪光\s*[：:]\s*图鉴\s*(\d+)/.exec(text);
  if (other) return end({ kind: 'other', text: '', dex: Number(other[1]) }, '遇到其他闪光，已停止', 'good');
  if (/^结果\s*[：:]\s*失败/.test(text)) {
    const first = !p.end;
    end({ kind: 'stop', text: before ? bare(before) : '脚本检查未通过' }, '脚本检查未通过，已停止', 'error');
    if (first) p.rest.why = 2;
    return true;
  }
  const stop = /^(.+?)[，,；;]\s*(?:停止脚本|脚本停止)(?:并保留当前画面)?$/.exec(text);
  return stop ? end({ kind: 'stop', text: stop[1] }, `已停止：${stop[1]}`, 'error') : false;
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
    if (step === 'wait') say('游戏已启动，等待目标帧');
    if (step === 'catch') say('遭遇宝可梦，开始捕捉');
    if (step === 'check') say('读取能力值，反查本轮');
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
