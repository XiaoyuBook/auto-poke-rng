import type { LogEntry } from '../contract/types';
import { fmtInt } from './format';
import { frlgSay } from './frlg-words';

/**
 * 火叶运行页的数据来源。后端只上报运行态，走到哪一步、这一轮离目标差多少都写在来源为 `frlg` 的日志里，
 * 格式见 `crates/frlg_automation/src/flow.rs` 与同名目录，这里读成页面要用的几项。认不出的话照原样留在日志里。
 */

/** 一轮的四步：重开游戏、等目标帧、抓捕、读能力值反查。 */
export type FrlgStep = 'open' | 'wait' | 'catch' | 'check';
export const FRLG_STEPS: readonly FrlgStep[] = ['open', 'wait', 'catch', 'check'];

/** 一轮的结果：离目标差几个 Seed、差几帧。负数是早了、少了，两个都为 0 就是命中。 */
export interface FrlgShot { round: number; seed: number; frame: number }

/**
 * 写明的停止原因。`hit` 命中目标，`shiny` 出闪，`other` 遇到别的闪光（`dex` 是它的图鉴号），
 * `maybe` 可能是闪光、要玩家自己看（`text` 为空表示按 ID 推算，否则是停下的原因），`done` 按选好的轮数跑完了，`stop` 其余。
 * `wild` 表示停在战斗里、还没抓；`name` 是只知道英文名、不知道图鉴号时的名字。
 */
export interface FrlgEnd { kind: 'hit' | 'shiny' | 'other' | 'stop' | 'maybe' | 'done'; text: string; dex?: number; name?: string; wild?: boolean }

/** 一场战斗听声音判闪的结果：听到、没听到、没听清。`reason` 只在没听清时有。 */
export interface FrlgSound { round: number; result: 'heard' | 'notHeard' | 'unclear'; reason: string }

/** 右侧日志的一行。 */
export interface FrlgLine { id: number; ts: number; text: string; tone: 'info' | 'good' | 'warn' | 'error' }

export interface FrlgProgress {
  /** 本次运行从编号大于它的日志开始；0 表示只靠第 0 轮的开头判断 */
  from: number;
  /** 读到的最后一条日志，用来接着往下读，并确认手里的日志还是同一份 */
  last: number;
  lastTs: number;
  /** 本次运行第一行、最后一行输出的时刻（毫秒） */
  since: number | null;
  until: number | null;
  /** 第几轮。0 是开跑前的检查，null 是还没到 */
  round: number | null;
  /** 这一轮走到哪一步。开跑前没有步骤，为 null */
  step: FrlgStep | null;
  /** 正在做的事，一句话 */
  doing: string;
  shots: FrlgShot[];
  /** 最近一次的声音结果，带着它的轮次。没有选声音来源或目标没有战斗时为 null */
  sound: FrlgSound | null;
  end: FrlgEnd | null;
  lines: FrlgLine[];
  /** 已经读到、还没凑齐的内容，只供下一次接着读 */
  rest: Rest;
}
interface Rest {
  /** `from` 之前的都读完了，上一次的内容已经清掉 */
  cut: boolean;
  /** 这一轮反查出几个候选、遇到的是几号 */
  hits: number; dex: number;
}

/** 右侧最多保留这么多行，更早的看完整日志。 */
const LINE_LIMIT = 300;

const RUN = { since: null, until: null, round: null, step: null, doing: '', shots: [], sound: null, end: null } as const;
const REST: Rest = { cut: false, hits: 0, dex: 0 };
export const NO_PROGRESS: FrlgProgress = { from: 0, last: 0, lastTs: 0, ...RUN, shots: [], lines: [], rest: REST };

const signed = (n: number) => (n > 0 ? '+' : '') + fmtInt(n);
/** 「Seed 差 +2，帧差 −14」。两个都为零时直接说命中。 */
export const shotText = (s: Pick<FrlgShot, 'seed' | 'frame'>) => (s.seed === 0 && s.frame === 0 ? 'Seed 与帧均命中' : `Seed 差 ${signed(s.seed)}，帧差 ${signed(s.frame)}`);

/** 「没听清：音频静音或音量过低」。静音多半是设备的问题，另说明怎么办。 */
export const soundText = ({ result, reason }: Pick<FrlgSound, 'result' | 'reason'>) => (result === 'heard' ? '听到闪光音效' : result === 'notHeard' ? '没听到闪光音效'
  : `没听清：${reason}${/静音/.test(reason) ? '。录音设备可能选错或被系统静音' : ''}`);

/** 停止原因换成界面用语，去掉句末标点，好接在别的话后面。 */
const why = (text: string) => frlgSay(text.replace(/[。；;]+$/, '')).replace(/。$/, '');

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
 * 没有新的日志行或落点时，`lines` 和 `shots` 还是原来那份，页面据此不重画。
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
  if (log.source === 'frlg' && !alarm && flow(p, log.ts, text, say)) return;
  // 同一个原因流程写一次、收尾时又警告一次。原因变了（例如归中也失败）才再写。
  const stop = log.source === 'frlg' && /^原生校准停止：(.+)$/.exec(text);
  if (stop) { if (why(stop[1]) !== p.end?.text) say(`已停止：${why(stop[1])}`, alarm ?? 'info'); return; }
  if (text) say(text, alarm ?? 'info');
}

function reset(p: FrlgProgress) {
  Object.assign(p, RUN, { shots: [] });
  p.rest = { ...REST, cut: p.rest.cut };
}

/** 只给开发者看的明细。 */
const NOISE = /^(?:原生校准已启动|初始化(?:开始|结束)|原生开场|HOME_BUFFER 等待|已确认电视首屏|(?:甜甜香气|收竿|定点)到野生名称出现|能力值|\d+ 级，性格|升级学会了新招式|招式已满，放弃新招式|升级触发进化|第 \d+ 轮累计校正|触发点：|反查 Seed|六项能力未能完整识别$|从背包回到能力页核对)/;

/** 读流程写的一行。认得的返回 true，不认得的照其他来源原样显示。 */
function flow(p: FrlgProgress, ts: number, text: string, say: (words: string, tone?: FrlgLine['tone']) => void): boolean {
  const { rest } = p;
  const at = (step: FrlgStep, doing: string) => { p.step = p.round ? step : null; p.doing = p.round ? doing : p.doing; };
  // 「已完成」只是暂时的结论，后面真出了问题时让位给具体原因。
  const end = (value: FrlgEnd, line: string, tone: FrlgLine['tone']) => { if (!p.end || p.end.kind === 'done') { p.end = value; if (line) say(line, tone); } return true; };
  const round = /^原生第 (\d+) 轮，/.exec(text);
  if (round) {
    const n = Number(round[1]);
    // 第 0 轮之前如果已经读到过轮次，那是上一次运行的。
    if (n === 0 && p.round !== null) reset(p);
    p.round = n;
    p.step = n ? 'open' : null;
    p.end = null;
    p.since ??= ts;
    p.until = ts;
    rest.hits = 0; rest.dex = 0;
    p.doing = n ? '重启游戏' : '测量固定延迟';
    say(n ? `第 ${n} 轮开始` : `准备阶段：${p.doing}`);
    return true;
  }
  if (/^初始化开始/.test(text)) { p.since ??= ts; if (p.round === null) p.doing = '自 HOME 重启游戏'; }
  // 其余的话只有在校准跑起来以后才会出现。
  const found = p.round === null ? NOISE.test(text) || /^原生校准停止，/.test(text) : true;
  if (!found) return false;
  if (p.since !== null) p.until = ts;

  const hits = /^原生反查 (\d+) 个候选/.exec(text);
  if (hits) { rest.hits = Number(hits[1]); return true; }
  // 候选不止一个时逐颗喂糖，剩下的个数以最后一次为准。
  const candy = /^喂第 (\d+) 颗神奇糖果，区分 (\d+) 个候选/.exec(text);
  if (candy) { at('check', `喂第 ${candy[1]} 颗神奇糖果`); say(`有 ${candy[2]} 个候选，喂第 ${candy[1]} 颗神奇糖果区分`); return true; }
  const left = /^喂糖后剩 (\d+) 个候选/.exec(text);
  if (left) { rest.hits = Number(left[1]); return true; }
  const halt = /^停止喂糖，(.+)$/.exec(text);
  if (halt) { say(`停止喂糖：${halt[1]}`, 'warn'); return true; }
  // 行差、帧差都是实际减目标，正数是晚了、多了。候选不止一个时分不清是哪一个，不算落点。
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
  // 声音结果单独记，不改这一轮的步骤、落点和结论。原因里可能有逗号，只去掉末尾的分数和时长。
  const sound = /^声音判闪，(?:(听到|没听到)闪光音效|没听清：(.+?))(?:，分数 -?[\d.]+，原版 -?[\d.]+，位置 -?[\d.]+ 秒)?(?:，时长 [\d.]+ 秒)?$/.exec(text);
  if (sound) {
    p.sound = { round: p.round ?? 0, result: sound[2] ? 'unclear' : sound[1] === '听到' ? 'heard' : 'notHeard', reason: sound[2] ?? '' };
    say(`声音：${soundText(p.sound)}`, sound[2] ? 'warn' : sound[1] === '听到' ? 'good' : 'info');
    return true;
  }
  // 没有得到唯一个体的一轮没有落点，也不用于修正。夹着别的原因时后端会多写「没有唯一个体」。
  const miss = /^第 \d+ 轮(反查无解|分不清是哪一只|能力没读出来)，(连续|累计) (\d+) 轮(没有唯一个体)?$/.exec(text);
  if (miss) { say(miss[1] + (miss[3] === '1' ? '' : `，已${miss[2]} ${miss[3]} 轮${miss[4] ?? ''}`), 'warn'); return true; }
  // 哪一项、哪一位读不出来，差多少分，玩家据此检查采集卡设置。
  if (/^能力没读出来的原因：/.test(text)) { say(text, 'warn'); return true; }
  // 御三家没有糖可喂，几轮的候选合起来才定得出是哪一只。定出来的照样是落点，分不清的不算连续失败。
  const common = /^最近 (\d+) 轮的共同偏差定出 Seed .*?，索引偏差 ([+-]\d+)，帧偏差 ([+-]\d+)$/.exec(text);
  if (common) {
    const shot = { round: p.round ?? 0, seed: Number(common[2]), frame: Number(common[3]) };
    p.shots.push(shot);
    say(`第 ${shot.round} 轮：${shotText(shot)}（由最近 ${common[1]} 轮一起定出）`, 'good');
    p.doing = '推算下一轮的修正';
    return true;
  }
  const unsure = /^第 \d+ 轮分不清是哪一只，已有 (\d+) 轮定不出唯一个体$/.exec(text);
  if (unsure) { say(`分不清是哪一只，留待与后面几轮一起定位（已有 ${unsure[1]} 轮）`); return true; }
  // 没咬钩、没抓到或逃跑的一轮没有落点，随后以同一编号重新开始。
  const lost = /^第 (\d+) 轮作废，(.+)$/.exec(text);
  if (lost) { p.doing = '重启游戏'; say(`${lost[2]}，第 ${lost[1]} 轮作废重来`, 'warn'); return true; }
  const stop = /^原生校准停止，(.+)$/.exec(text);
  // 停在出闪动画上时不能再从 HOME 重开，按疑似出闪收场，不给「再次运行」。
  if (stop && /可能是出闪动画/.test(stop[1])) return end({ kind: 'maybe', text: why(stop[1]), dex: rest.dex, wild: true }, `已停止：${why(stop[1])}`, 'warn');
  if (stop) return end({ kind: 'stop', text: why(stop[1]) }, `已停止：${why(stop[1])}`, 'error');
  if (/^(?:首轮校准|第 \d+ 轮校准|自动复测)完成，结果已写入/.test(text)) return end({ kind: 'done', text: '' }, '', 'info');

  if (/^实测 F1 /.test(text)) { say('固定延迟测量完毕'); return true; }
  if (/^原生封面 /.test(text)) { if (p.round) at('wait', '等待目标帧'); return true; }
  if (/^(?:甜甜香气|收竿|定点|领取前)推帧 /.test(text)) { at('wait', '等待目标帧'); say('游戏已启动，等待目标帧'); return true; }
  if (/^前往狩猎地带的触发点/.test(text)) { p.doing = '前往狩猎地带的触发点'; return true; }
  if (/^已领取，等待对话结束/.test(text)) { at('catch', '等待对话结束'); say('已领取，等待对话结束'); return true; }
  if (/^正在核对野生精灵与名称/.test(text)) { at('catch', '核对遭遇的宝可梦'); say('遭遇宝可梦，开始捕捉'); return true; }
  if (/^确认普通遭遇/.test(text)) { at('catch', '投掷精灵球'); return true; }
  if (/^抓获成功/.test(text)) { at('catch', '返回地图'); return true; }
  if (/^(?:已回到地图|对话结束)，/.test(text)) { at('check', '读取能力值'); say('读取能力值，反查本轮'); return true; }
  if (/^校正后预计等待/.test(text)) { p.doing = '推算下一轮的修正'; return true; }
  if (/^本轮保留当前时序/.test(text)) { say('暂不调整，再采集一轮'); return true; }
  return NOISE.test(text);
}

/** 流程只说看到了闪光。遇到的不是目标时换成「别的闪光」，免得页面说成抓到了目标。`species` 是目标的图鉴号，不知道时为 0。 */
export function sortShiny(p: FrlgProgress, dexOf: (name: string) => number, species: number): FrlgProgress {
  const end = p.end;
  if (end?.kind !== 'shiny' || (!end.name && !end.dex)) return p;
  const dex = end.dex || Math.max(0, dexOf(end.name!));
  return dex && dex !== species ? { ...p, end: { ...end, kind: 'other', dex } } : p;
}

/** 落点里差到多少算到边：Seed 反查窗最宽 ±30，帧差最多几千。 */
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
 * 一轮的球落在场地哪里：横向是帧差（少了在左，多了在右），纵向是 Seed 差（早了在上，晚了在下）。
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
