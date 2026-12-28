import { describe, expect, it } from 'vitest';
import native from '../../../crates/bdsp_core_gateway/src/frlg/native.rs?raw';
import flow from '../../../crates/frlg_automation/src/flow.rs?raw';
import gift from '../../../crates/frlg_automation/src/flow/routes/gift.rs?raw';
import safari from '../../../crates/frlg_automation/src/flow/routes/safari.rs?raw';
import starter from '../../../crates/frlg_automation/src/flow/routes/starter.rs?raw';
import steps from '../../../crates/frlg_automation/src/flow/steps.rs?raw';
import type { LogEntry } from '../contract/types';
import { frlgSay } from './frlg-words';
import { soundText, DROP_INNER, dropAt, NO_PROGRESS, planSpan, readFrlg, shotText, type FrlgProgress } from './frlg-progress';

/** 可重放的伪随机数。 */
function random(seed: number) {
  let s = seed >>> 0 || 1;
  const next = () => { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; return (s >>> 0) / 2 ** 32; };
  return { next, int: (lo: number, hi: number) => lo + Math.floor(next() * (hi - lo + 1)), pick: <T,>(items: readonly T[]) => items[Math.floor(next() * items.length)] };
}
type Rng = ReturnType<typeof random>;

/** 写运行日志的后端源码：流程、共用步骤和网关收尾。 */
const source = [flow, steps, gift, safari, starter, native].join('\n');

let ids = 0;
const entry = (text: string, extra: Partial<LogEntry> = {}): LogEntry => ({ id: ++ids, ts: 1_700_000_000_000 + ids * 1000, level: 'info', source: 'frlg', text, ...extra });
const read = (logs: LogEntry[], from = 0) => readFrlg(NO_PROGRESS, logs, from);

/** 流程写下的明细里常见的样子：不影响读到的结果，也不该出现在页面上。 */
const NOISE = ['', '初始化开始 HOME 按 A → 标题', '初始化结束 HOME 按 A → 标题，标题，9 ms，Ok(())', '能力值 [142, 88, 80, 74, 83, 101]', '49 级，性格 Modest，性别 公',
  '甜甜香气到野生名称出现 5210 ms，比上轮普通遭遇 -3 ms', '第 2 轮累计校正 -3 ms'];
const start = (n: number) => `原生第 ${n} 轮，模式 0，Seed 7422，请求 35120 ms`;
const signed = (n: number) => (n < 0 ? '' : '+') + n;

/** 一轮：反查出几个候选，各差多少。 */
interface Round { hits: { seed: number; frame: number }[] }
const one = (seed: number, frame: number): Round => ({ hits: [{ seed, frame }] });
const someRound = (rng: Rng): Round => ({ hits: Array.from({ length: rng.pick([0, 1, 1, 1, 3]) }, () => ({ seed: rng.int(-30, 30), frame: rng.int(-4000, 4000) })) });
/** 一次运行写下的日志。给了 `rng` 就在各处夹上明细。 */
function run(rounds: Round[], end: string[] = [], rng?: Rng): string[] {
  const out = ['初始化开始 游戏画面 按 Home → HOME', start(0), '实测 F1 1 ms、F2 2 ms，指令开销 1 ms。正式轮 TV 0，F2 1，菜单 false'];
  const noise = () => { if (rng) for (let i = rng.int(0, 3); i > 0; i--) out.push(rng.pick(NOISE)); };
  rounds.forEach(({ hits }, i) => {
    for (const text of [start(i + 1), '甜甜香气推帧 163，固定段实耗 7310 ms', '正在核对野生精灵与名称', '精灵和名称一致，Golbat（42）', '确认普通遭遇，使用球袋第一位', '抓获成功，等待返回地图', '已回到地图，正在读取捕获个体']) { out.push(text); noise(); }
    out.push(`原生反查 ${hits.length} 个候选，耗时 9 微秒`, ...hits.map((h) => `反查 Seed 9748 / 25932，索引偏差 ${signed(h.seed)}，帧偏差 ${signed(h.frame)}，IV [1, 2, 3, 4, 5, 6]`));
    noise();
    if (!hits.length) out.push(`第 ${i + 1} 轮反查无解，连续 1 轮`);
  });
  return [...out, ...end];
}
const HIT = 'Seed、消耗帧与目标物种一致，保留现场', DONE = '第 1 轮校准完成，结果已写入 result.json';
const story = (p: FrlgProgress) => ({ round: p.round, step: p.step, shots: p.shots, end: p.end && p.end.kind });

describe('读火叶流程的日志', () => {
  // 页面靠这些话认进度，后端改了措辞要一起改这里。
  it('每一句都能在后端源码里找到', () => {
    for (const text of ['原生第 {round} 轮，', '原生反查 {} 个候选', '，索引偏差 {row:+}，帧偏差 {frames:+}，', '精灵和名称一致，{}（{id}）', '原生校准在{where_seen}检测到闪光，保留现场', '"{} 精灵图"', 'shiny("能力页")', 'shiny("战斗声音中")', 'shiny("战斗时差")', '等待抓捕菜单超时，可能是出闪动画，',
      '按表里 ID 复算候选含闪光', 'Seed、消耗帧与目标物种一致', 'Seed 和消耗帧已对齐，实际物种与目标不同', '候选有多解', '实测偏差无需调整', '第 {} 轮{}，{} {} 轮{}', '"连续"', '"累计"', '反查无解', '分不清是哪一只', '能力没读出来', '没有唯一个体', '六项能力未能完整识别', '能力没读出来的原因：{reason}', '从背包回到能力页核对', '原生校准停止，{message}', '完成，结果已写入', '首轮校准', '自动复测', '轮校准',
      '实测 F1 ', '原生封面 ', '甜甜香气推帧 ', '定点推帧 ', '领取前推帧 ', '已领取，等待对话结束', '对话结束，', '定点到野生名称出现', '收竿推帧 ', '收竿到野生名称出现', '第 {} 轮作废，{reason}', '前往狩猎地带的触发点', '触发点：{outcome}', '对方逃跑', '球用完仍没有抓到', '正在核对野生精灵与名称', '确认普通遭遇', '抓获成功', '已回到地图', '校正后预计等待', '本轮保留当前时序',
      '喂第 {count} 颗神奇糖果，区分 {} 个候选', '喂糖后剩 {} 个候选', '停止喂糖，{reason}', '最近 {recent} 轮的共同偏差定出 Seed {:04X}', '，索引偏差 {row:+}，帧偏差 {frame:+}', '第 {} 轮{}，已有 {} 轮定不出唯一个体', '升级学会了新招式', '招式已满，放弃新招式', '升级触发进化']) expect(source, text).toContain(text);
  });

  it('读出轮次、步骤、每轮差多少和停止原因', () => {
    ids = 0;
    const p = read(run([one(3, -314), one(-1, 14), one(0, 0)], [HIT, DONE]).map((t) => entry(t)));
    expect(story(p)).toEqual({ round: 3, step: 'check', end: 'hit', shots: [{ round: 1, seed: 3, frame: -314 }, { round: 2, seed: -1, frame: 14 }, { round: 3, seed: 0, frame: 0 }] });
    expect(p.lines.map((l) => l.text)).toEqual(expect.arrayContaining(['第 2 轮开始', '第 1 轮：Seed 差 +3，帧差 −314', '第 3 轮：Seed 与帧均命中', '命中目标，已停止']));
    expect(p.lines.filter((l) => l.tone === 'good')).toHaveLength(4);
  });

  it('领取类定点没有战斗，照样走完四步，出闪停在能力页', () => {
    const gift = [start(0), '实测 F1 1 ms、F2 2 ms', start(1), '领取前推帧 163，固定段实耗 7310 ms', '已领取，等待对话结束', '对话结束，正在读取领到的个体', '原生校准在能力页检测到闪光，保留现场'];
    const steps = gift.slice(2).map((_, i) => { ids = 0; return read(gift.slice(0, i + 3).map((t) => entry(t))).step; });
    expect(steps).toEqual(['open', 'wait', 'catch', 'check', 'check']);
    ids = 0;
    const p = read(gift.map((t) => entry(t)));
    expect(p.end).toMatchObject({ kind: 'shiny', wild: false });
    expect(p.lines.map((l) => l.text)).toEqual(expect.arrayContaining(['游戏已启动，等待目标帧', '已领取，等待对话结束', '出闪，已停止']));
  });

  it('喂糖后剩一个才算落点，分不清时照剩下的个数说明', () => {
    const round = run([one(2, -14)]).filter((t) => !/^(?:原生反查|反查 Seed)/.test(t));
    const feed = (n: number, hits: number, left: number) => [`喂第 ${n} 颗神奇糖果，区分 ${hits} 个候选`, '47 级，性格 Modest，性别 公', '升级学会了新招式', '升级触发进化，等待画面结束', '能力值 [142, 88, 80, 74, 83, 101]', `喂糖后剩 ${left} 个候选`];
    const drop = (seed: number) => `反查 Seed 9748 / 25932，索引偏差 ${signed(seed)}，帧偏差 -14，IV [1, 2, 3, 4, 5, 6]`;
    const asked = [...round, '原生反查 5 个候选，耗时 9 微秒', ...feed(1, 5, 3)];
    ids = 0;
    const busy = read(asked.map((t) => entry(t)));
    expect([busy.step, busy.doing, busy.shots]).toEqual(['check', '喂第 1 颗神奇糖果', []]);
    ids = 0;
    const solved = read([...asked, ...feed(2, 3, 1), drop(2), DONE].map((t) => entry(t)));
    expect(story(solved)).toEqual({ round: 1, step: 'check', end: 'done', shots: [{ round: 1, seed: 2, frame: -14 }] });
    expect(solved.lines.filter((l) => /神奇糖果/.test(l.text))).toHaveLength(2);
    expect(solved.lines.map((l) => l.text).join()).not.toMatch(/性格|能力值 \[|新招式|进化|喂糖后剩/);
    ids = 0;
    const stuck = read([...asked, '停止喂糖，道具页首行没有神奇糖果', drop(1), drop(2), drop(3), '候选有多解，保留全部帧位', DONE].map((t) => entry(t)));
    expect([stuck.shots, stuck.end]).toEqual([[], { kind: 'stop', text: '反查得 3 个候选，无法确定唯一结果' }]);
    expect(stuck.lines.map((l) => l.text)).toContain('停止喂糖：道具页首行没有神奇糖果');
  });

  it('性质：随便跑几轮、夹杂多少明细、分几次读，结果都一样；唯一解才有落点，正负号不变，明细不露出来', () => {
    let many = 0, none = 0;
    for (let seed = 1; seed <= 200; seed++) {
      const rng = random(seed), rounds = Array.from({ length: rng.int(1, 8) }, () => someRound(rng));
      const [line, kind] = rng.pick([[HIT, 'hit'], ['原生校准在能力页检测到闪光，保留现场', 'shiny'], ['原生校准停止，视频断开', 'stop'], [DONE, 'done'], ['', null]] as const);
      ids = 0;
      const logs = run(rounds, line ? [line] : [], rng).map((t) => entry(t)), whole = read(logs);
      expect(story(whole), `seed=${seed}`).toEqual({ round: rounds.length, step: 'check', end: kind, shots: rounds.flatMap(({ hits }, i) => (hits.length === 1 ? [{ round: i + 1, ...hits[0] }] : [])) });
      let bit = NO_PROGRESS;
      for (let at = 0; at < logs.length;) { at = Math.min(logs.length, at + rng.int(1, 9)); bit = readFrlg(bit, logs.slice(0, at)); }
      expect(bit, `seed=${seed} 分次读`).toEqual(whole);
      for (const { text } of whole.lines) expect(text, `seed=${seed}`).not.toMatch(/原生|初始化|索引偏差|IV|能力值 \[|微秒|写入|^$/);
      // 每轮只有几句话，不把明细搬上来。
      expect(whole.lines.length).toBeLessThan(5 + rounds.length * 7);
      for (const { hits } of rounds) { if (!hits.length) none++; if (hits.length > 1) many++; }
    }
    expect(Math.min(many, none)).toBeGreaterThan(20);
  });

  it('没有新日志时原样返回；只来了明细时日志行和落点还是原来那份，页面不用重画', () => {
    ids = 0;
    const logs = run([one(1, 2)]).map((t) => entry(t));
    const p = read(logs);
    expect(readFrlg(p, logs)).toBe(p);
    expect(readFrlg(p, logs.slice())).toBe(p);
    expect(readFrlg(NO_PROGRESS, [])).toBe(NO_PROGRESS);
    logs.push(...NOISE.map((t) => entry(t)));
    const noisy = readFrlg(p, logs);
    expect(noisy.last).toBe(ids);
    expect(noisy.lines).toBe(p.lines);
    expect(noisy.shots).toBe(p.shots);
    // 又开始一次时，哪怕球数一样也不能沿用旧的落点。
    logs.push(...run([one(9, 9)]).map((t) => entry(t)));
    expect(readFrlg(noisy, logs).shots).toEqual([{ round: 1, seed: 9, frame: 9 }]);
  });

  it('别处启动、不知道从哪条开始时，新的第 0 轮清掉上一次的轮次、落点和结论，前一次的日志留着', () => {
    ids = 0;
    const p = read([...run([one(3, 9)], ['原生校准停止，视频断开']), ...run([])].map((t) => entry(t)));
    expect({ round: p.round, shots: p.shots, end: p.end }).toEqual({ round: 0, shots: [], end: null });
    expect(p.lines.map((l) => l.text)).toContain('已停止：视频断开');
  });

  it('从点开始的那一刻算起：这次的输出不接在上一次后面，读不懂的话照原样显示', () => {
    ids = 0;
    const old = run([one(3, 9)]).map((t) => entry(t)), from = ids;
    const now = ['后端新增的一句话', '另一句话'].map((t) => entry(t));
    const p = read([...old, ...now], from);
    expect({ round: p.round, shots: p.shots, end: p.end }).toEqual({ round: null, shots: [], end: null });
    expect(p.lines.slice(-2).map((l) => l.text)).toEqual(['后端新增的一句话', '另一句话']);
    // 之后换了起点就重读，和一次读完的结果相同。
    expect(readFrlg(read(old), [...old, ...now], from)).toEqual(p);
  });

  it('性质：点了开始、这次还没有输出时，上一次的轮次、落点和结果都不带过来；之后分几次读，结果都和一次读完一样', () => {
    for (let seed = 1; seed <= 120; seed++) {
      const rng = random(seed), some = () => Array.from({ length: rng.int(0, 4) }, () => someRound(rng));
      ids = 0;
      const old = [...run(some(), [rng.pick([HIT, '原生校准停止，视频断开', DONE])], rng), ...Array(rng.int(0, 2)).fill('')].map((t) => entry(t)), from = ids;
      const now = run(some(), [], rng).map((t) => entry(t)), logs = [...old, ...now];
      let step = readFrlg(readFrlg(NO_PROGRESS, old), old, from);
      expect(step, `seed=${seed}`).toMatchObject({ round: null, step: null, doing: '', shots: [], end: null, since: null, until: null });
      expect(step.lines, `seed=${seed}`).toEqual(read(old).lines);
      for (let at = old.length; at < logs.length;) {
        at = Math.min(logs.length, at + rng.int(1, 9));
        step = readFrlg(step, logs.slice(0, at), from);
        expect(step, `seed=${seed} at=${at}`).toEqual(read(logs.slice(0, at), from));
      }
      // 点开始之前的日志已经被挤掉，只剩这次的，读到的也一样。
      expect(story(read(now, from)), `seed=${seed}`).toEqual(story(step));
    }
  });

  it('日志整份换过（重连、后端重启）时从头读，不和旧的混在一起', () => {
    ids = 0;
    const old = run([one(3, 9), one(1, 1)]).map((t) => entry(t));
    const p = read(old);
    ids = 0;
    const fresh = run([one(-2, 5)]).map((t) => entry(t, { ts: 1_800_000_000_000 + ids }));
    expect(readFrlg(p, fresh)).toEqual(read(fresh));
    // 新会话的日志比旧的还多，编号对得上也要认出不是同一份。
    ids = 0;
    const longer = [...run([one(-2, 5)]), ...Array(80).fill(NOISE[3])].map((t) => entry(t, { ts: 1_800_000_000_000 + ids }));
    expect(longer.length).toBeGreaterThan(old.length);
    expect(readFrlg(p, longer)).toEqual(read(longer));
    // 补发日志前会先清空：读到的先留着，不在运行途中丢掉前几轮的落点；补来的是同一份就接着读，不是就从头读。
    expect(readFrlg(p, [])).toBe(p);
    expect(readFrlg(readFrlg(p, []), old)).toBe(p);
    expect(readFrlg(readFrlg(p, []), fresh)).toEqual(read(fresh));
    // 只是太旧的被挤掉时接着读，落点还在。
    ids = old.length;
    const more = [entry(start(3)), entry('已回到地图，正在读取捕获个体')];
    expect(readFrlg(p, more)).toMatchObject({ round: 3, step: 'check', shots: p.shots });
  });

  it('停止原因只写一次；按轮数跑完只是暂时的结论，随后真出了问题就让位给具体原因', () => {
    const last = (...texts: string[]) => { ids = 0; return read([start(0), start(1), ...texts].map((t) => entry(t))); };
    expect(last(DONE, '原生校准停止，本轮反查无解，已保留现场。').end).toEqual({ kind: 'stop', text: '本轮反查无解，已保留现场' });
    expect(last(HIT, '原生校准停止，视频断开').end).toEqual({ kind: 'hit', text: '' });
    expect(last('原生反查 2 个候选，耗时 9 微秒', '候选有多解，保留全部帧位', DONE).end).toEqual({ kind: 'stop', text: '反查得 2 个候选，无法确定唯一结果' });
    expect(last('Seed 和消耗帧已对齐，实际物种与目标不同，保留现场').end).toEqual({ kind: 'stop', text: 'Seed 与帧均命中，但遇到的并非目标' });
    expect(last('实测偏差无需调整，保留当前时序').end).toEqual({ kind: 'stop', text: '偏差已无可调整' });
    // 说了停却又开始下一轮，就不算停。
    expect(last(DONE, start(2)).end).toBeNull();
  });

  it('性质：停止原因在日志里前后写两次（流程一次、收尾一次警告），右侧只留一行，且用界面用语；两次说的不同时都留', () => {
    const raws = ['视频已断开或换源', '当前设备实测固定耗时超过目标帧预算', '本轮反查无解，已保留现场。', '目标帧低于反查下界 100'];
    for (const raw of raws) for (const rounds of [0, 1, 3]) {
      const stops = (warning: string) => {
        ids = 0;
        const logs = [...run(Array.from({ length: rounds }, () => one(1, 1)), [`原生校准停止，${raw}`]).map((t) => entry(t)), entry(`原生校准停止：${warning}`, { level: 'warn' })];
        const p = read(logs), bit = logs.reduce((step, _, i) => readFrlg(step, logs.slice(0, i + 1)), NO_PROGRESS);
        expect(bit).toEqual(p);
        return { end: p.end?.text, lines: p.lines.map((l) => l.text).filter((t) => /停止/.test(t)) };
      };
      const said = frlgSay(raw.replace(/。$/, '')).replace(/。$/, '');
      expect(stops(raw), raw).toEqual({ end: said, lines: [`已停止：${said}`] });
      expect(stops(`${raw}，归中失败：断开`).lines, raw).toEqual([`已停止：${said}`, `已停止：${raw}，归中失败：断开`]);
    }
    // 还没进入流程就失败时只有收尾那一句。
    ids = 0;
    expect(read([entry('原生校准停止：视频已断开或换源', { level: 'warn' })]).lines.map((l) => [l.text, l.tone])).toEqual([['已停止：视频已断开或换源', 'warn']]);
  });

  it('反查无解写出来；进入轮次以后，认不出的话也照原样显示', () => {
    ids = 0;
    const p = read([start(0), start(1), '第 1 轮反查无解，连续 1 轮', start(2), '第 2 轮反查无解，连续 2 轮', '后端新增的一句话'].map((t) => entry(t)));
    expect(p.lines.map((l) => l.text)).toEqual(expect.arrayContaining(['反查无解', '反查无解，已连续 2 轮', '后端新增的一句话']));
  });

  it('分不清和能力没读出来的一轮写明原因，不算落点，也不当作停止', () => {
    ids = 0;
    const drop = '反查 Seed 9748 / 25932，索引偏差 +1，帧偏差 -14，IV [1, 2, 3, 4, 5, 6]';
    const stuck = [start(0), start(1), '六项能力未能完整识别', '第 1 轮能力没读出来，连续 1 轮没有唯一个体', DONE,
      start(2), '原生反查 2 个候选，耗时 9 微秒', drop, drop, '第 2 轮分不清是哪一只，连续 2 轮没有唯一个体', '第 2 轮校准完成，结果已写入 result.json', '从背包回到能力页核对'];
    const p = read([...stuck, start(3)].map((t) => entry(t)));
    expect([p.round, p.end, p.shots]).toEqual([3, null, []]);
    expect(p.lines.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual(['能力没读出来', '分不清是哪一只，已连续 2 轮没有唯一个体']);
    expect(p.lines.map((l) => l.text).join()).not.toMatch(/未能完整识别|从背包/);
    ids = 0;
    const reason = '连续三轮没有反查出唯一个体，依次为能力没读出来、分不清是哪一只、反查无解，请核对能力值、画面和道具页首行的神奇糖果';
    const last = read([...stuck, start(3), '第 3 轮反查无解，连续 3 轮没有唯一个体', '第 3 轮校准完成，结果已写入 result.json', `原生校准停止，${reason}`].map((t) => entry(t)));
    expect(last.end).toEqual({ kind: 'stop', text: reason });
  });

  it('能力没读出来时写明是哪一项、哪一位，读对的一轮没有这一行', () => {
    const reason = '能力没读出来的原因：攻击十位最高只有 72 分；特防读成 999，不是 80～95 内的合法值';
    ids = 0;
    const p = read([start(0), start(1), reason, '六项能力未能完整识别', '第 1 轮能力没读出来，连续 1 轮没有唯一个体', DONE, start(2)].map((t) => entry(t)));
    expect([p.end, p.shots]).toEqual([null, []]);
    expect(p.lines.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual([reason, '能力没读出来']);
    // 单轮随后停机，停止原因照旧。
    ids = 0;
    const single = read([start(0), start(1), reason, '原生校准停止，六项能力未能完整识别，请检查能力页'].map((t) => entry(t)));
    expect(single.end).toEqual({ kind: 'stop', text: '六项能力未能完整识别，请检查能力页' });
    expect(single.lines.filter((l) => l.text === reason)).toHaveLength(1);
    ids = 0;
    expect(read(run([one(1, 2)], [DONE]).map((t) => entry(t))).lines.filter((l) => l.tone === 'warn')).toEqual([]);
  });

  it('御三家分不清的一轮不说成连续失败，由几轮一起定出来的算落点', () => {
    ids = 0;
    const drop = (seed: number) => `反查 Seed 9748 / 25932，索引偏差 ${signed(seed)}，帧偏差 -14，IV [1, 2, 3, 4, 5, 6]`;
    const early = [start(0), start(1), '原生反查 2 个候选，耗时 9 微秒', drop(1), drop(4), '第 1 轮分不清是哪一只，已有 1 轮定不出唯一个体', DONE];
    const p = read([...early, start(2)].map((t) => entry(t)));
    expect([p.round, p.end, p.shots]).toEqual([2, null, []]);
    expect(p.lines.map((l) => [l.text, l.tone])).toContainEqual(['分不清是哪一只，留待与后面几轮一起定位（已有 1 轮）', 'info']);
    expect(p.lines.filter((l) => l.tone === 'warn')).toEqual([]);
    ids = 0;
    const apart = read([...early, start(2), '第 2 轮反查无解，累计 2 轮'].map((t) => entry(t)));
    expect(apart.lines.map((l) => l.text)).toContain('反查无解，已累计 2 轮');
    ids = 0;
    const settled = read([...early, start(2), '原生反查 2 个候选，耗时 9 微秒', drop(3), drop(-2), '最近 3 轮的共同偏差定出 Seed 9748 / 25932，索引偏差 -2，帧偏差 -14', DONE].map((t) => entry(t)));
    expect(settled.shots).toEqual([{ round: 2, seed: -2, frame: -14 }]);
    expect(settled.lines.map((l) => l.text)).toContain('第 2 轮：Seed 差 −2，帧差 −14（由最近 3 轮一起定出）');
  });

  it('没咬钩的一轮说明原因后以同一编号重来，不算落点，也不影响后面的结果', () => {
    ids = 0;
    const cast = [start(1), '收竿推帧 163，固定段实耗 12000 ms'];
    const p = read([start(0), ...cast, '第 1 轮作废，鱼没有咬钩', ...cast].map((t) => entry(t)));
    expect([p.round, p.step, p.end, p.shots]).toEqual([1, 'wait', null, []]);
    expect(p.lines.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual(['鱼没有咬钩，第 1 轮作废重来']);
    ids = 0;
    const alone = read(['收竿到野生名称出现 4300 ms', ...cast, '原生校准停止，鱼没有咬钩，本轮作废'].map((t) => entry(t)));
    expect(alone.lines.map((l) => l.text)).not.toContain('收竿到野生名称出现 4300 ms');
    expect(alone.end).toEqual({ kind: 'stop', text: '鱼没有咬钩，本轮作废' });
  });

  // #36：文字取自后端 `WindowEvaluation::describe`。原因里自己带逗号时要完整留下。
  it('每轮的声音结果单独留着，不覆盖落点、无解的说明和停止原因', () => {
    ids = 0;
    const unclear = (why: string, tail = '') => `声音判闪，没听清：${why}${tail}`;
    const heard = (text: string) => read([entry(start(3)), entry(text)]).sound;
    expect(heard('声音判闪，没听到闪光音效，分数 0.0412，原版 -0.0038，位置 3.120 秒，时长 9.603 秒')).toEqual({ round: 3, result: 'notHeard', reason: '' });
    expect(heard('声音判闪，听到闪光音效，分数 0.8123，原版 0.7000，位置 8.110 秒')).toEqual({ round: 3, result: 'heard', reason: '' });
    for (const why of ['音频输入超时无新数据，正在自动重连', '此系统不支持录音', '音频静音或音量过低']) for (const tail of ['', '，时长 9.603 秒']) {
      expect(heard(unclear(why, tail)), why + tail).toEqual({ round: 3, result: 'unclear', reason: why });
    }
    expect(soundText({ result: 'unclear', reason: '音频静音或音量过低' })).toBe('没听清：音频静音或音量过低。录音设备可能选错或被系统静音');

    // 分不清、没读出来与声音结果同时在，各说各的；下一轮还没有新结果时仍是上一轮的。
    const p = read([start(1), '声音判闪，没听到闪光音效，时长 9.603 秒', '原生反查 1 个候选', '反查 Seed 1 / 2，索引偏差 +1，帧偏差 -3，IV []',
      start(2), unclear('录音设备已断开'), '第 2 轮能力没读出来，连续 1 轮', start(3)].map((t) => entry(t)));
    expect(p.sound).toEqual({ round: 2, result: 'unclear', reason: '录音设备已断开' });
    expect(p.shots).toEqual([{ round: 1, seed: 1, frame: -3 }]);
    expect(p.lines.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual(['声音：没听清：录音设备已断开', '能力没读出来']);
    // 判出闪光后才写分数，结论不变。
    const end = read([start(1), '原生校准在战斗声音中检测到闪光，保留现场', '声音判闪，听到闪光音效'].map((t) => entry(t)));
    expect([end.end?.kind, end.sound?.result]).toEqual(['shiny', 'heard']);
    // SPEC-FRLG：截图键没按完、收尾出错只多一行警告，喂糖后还会写反查的结论，画面上写的仍是出闪。
    const notes = ['自动录像没有完成，请自行保存，已停止', '已检测到闪光，收尾没有完成，归中失败：伊机控已断开或更换'];
    const kept = read([entry(start(1)), entry('原生校准在能力页检测到闪光，保留现场'), entry(notes[0], { level: 'warn' }), entry('候选有多解，保留全部帧位'), entry('首轮校准完成，结果已写入 result.json'), entry(notes[1], { level: 'warn' })]);
    expect(kept.end).toMatchObject({ kind: 'shiny', text: '于能力页确认闪光' });
    expect(kept.lines.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual(notes);
    // 新的一次运行从头开始。
    expect(read([start(1), unclear('录音设备已断开'), start(0)].map((t) => entry(t))).sound).toBeNull();
  });

  it('狩猎地带走路时说明在做什么，逃跑的一轮作废重来', () => {
    ids = 0;
    const p = read([start(0), '前往狩猎地带的触发点', '触发点：已学到地图参照', start(1), '前往狩猎地带的触发点', '甜甜香气推帧 163，固定段实耗 12000 ms', '精灵和名称一致，Chansey（113）', '确认普通遭遇，按顺序投球，共 43 步', '第 1 轮作废，对方逃跑', start(1), '前往狩猎地带的触发点'].map((t) => entry(t)));
    expect([p.round, p.end, p.shots, p.doing]).toEqual([1, null, [], '前往狩猎地带的触发点']);
    expect(p.lines.filter((l) => l.tone === 'warn').map((l) => l.text)).toEqual(['对方逃跑，第 1 轮作废重来']);
    expect(p.lines.map((l) => l.text).join()).not.toMatch(/触发点/);
  });

  it('警告和错误总会显示；其他来源的日志原样显示，调试日志不显示', () => {
    ids = 0;
    const p = read([entry('初始化开始 HOME 按 A → 标题'), entry('图像包缺少标签', { level: 'warn' }), entry('视频源已连接', { source: 'video' }), entry('底层细节', { source: 'app', level: 'debug' })]);
    expect(p.lines.map((l) => [l.text, l.tone])).toEqual([['图像包缺少标签', 'warn'], ['视频源已连接', 'info']]);
  });
});

describe('落点', () => {
  it('性质：只有两项都对上才落在圆心，其余都在精灵外、场地内，差得越多越远，方向左右上下分明', () => {
    const diffs = [0, 1, 2, 3, 4, 5, 8, 14, 30, 60, 314, 2000, 3000, 50_000], far = (s: number, f: number) => { const { x, y } = dropAt({ seed: s, frame: f }); return Math.hypot(x, y); };
    for (const s of diffs) for (const f of diffs) for (const [i, j] of [[1, 1], [-1, 1], [1, -1], [-1, -1]]) {
      const { x, y } = dropAt({ seed: s * i, frame: f * j }), r = Math.hypot(x, y);
      if (!s && !f) { expect({ x, y }).toEqual({ x: 0, y: 0 }); continue; }
      expect(r).toBeGreaterThan(DROP_INNER);
      expect(r).toBeLessThanOrEqual(1 + 1e-9);
      expect(Math.sign(x)).toBe(Math.sign(f * j));
      expect(Math.sign(y)).toBe(Math.sign(s * i));
    }
    for (let i = 1; i < diffs.length; i++) for (const other of [0, 2, 14]) {
      expect(far(other, diffs[i]), `帧 ${diffs[i]}`).toBeGreaterThanOrEqual(far(other, diffs[i - 1]) - 1e-9);
      expect(far(diffs[i], other), `Seed ${diffs[i]}`).toBeGreaterThanOrEqual(far(diffs[i - 1], other) - 1e-9);
    }
    // 差 1 帧和差 4 帧在 500 px 的场地里至少隔开十几个像素。
    expect((far(0, 4) - far(0, 1)) * 250).toBeGreaterThan(12);
  });
});

it('方案用时：桌面端的时分秒毫秒和分秒两种写法都读得懂，别的交给页面显示原文', () => {
  expect(planSpan('00:06:54.120')).toBe(414_120);
  expect(planSpan('06:54')).toBe(414_000);
  expect(planSpan('1:02:03')).toBe(3_723_000);
  expect(planSpan('约七分钟')).toBeNull();
  expect(shotText({ seed: 0, frame: -14 })).toBe('Seed 差 0，帧差 −14');
});
