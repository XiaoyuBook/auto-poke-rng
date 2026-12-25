import { describe, expect, it } from 'vitest';
import source from '../../../crates/bdsp_core_gateway/src/frlg/native.rs?raw';
import type { LogEntry } from '../contract/types';
import { DROP_INNER, dropAt, NO_PROGRESS, planSpan, readFrlg, shotText, type FrlgProgress } from './frlg-progress';

/** 可重放的伪随机数。 */
function random(seed: number) {
  let s = seed >>> 0 || 1;
  const next = () => { s ^= s << 13; s ^= s >>> 17; s ^= s << 5; return (s >>> 0) / 2 ** 32; };
  return { next, int: (lo: number, hi: number) => lo + Math.floor(next() * (hi - lo + 1)), pick: <T,>(items: readonly T[]) => items[Math.floor(next() * items.length)] };
}
type Rng = ReturnType<typeof random>;

let ids = 0;
const entry = (text: string, extra: Partial<LogEntry> = {}): LogEntry => ({ id: ++ids, ts: 1_700_000_000_000 + ids * 1000, level: 'info', source: 'script', text, ...extra });
const read = (logs: LogEntry[], from = 0) => readFrlg(NO_PROGRESS, logs, from);
const mark = (kind: 'BEGIN' | 'END' | 'FAIL', id: string) => `FRLG_STAGE|${kind}|${id}|${id}|0|某文件|某函数|位置|处理方式|!`;

/** 脚本明细里常见的样子：都不该影响读到的结果，也不该出现在页面上。 */
const NOISE = [
  '', '========================', '【本轮校准决策】', '候选数:1', '目标SeedMS:35120 ms', '命中SeedMS:35136 ms', '误差:-16 ms', '真实消耗帧误差:12 帧',
  '帧误差:-3 帧', '第1轮Seed请求:35120 ms', '第0轮F2分段诊断', '第0轮自动检查文字速度、战斗动画、声音和按键模式', '停糖原因: 候选已塌缩',
  '原因: Seed与消耗帧各轴命中均在可信窗内', '本轮偏移: Seed差2 真实帧误差14 剩余帧误差3', 'FRLG_STAGE|PROGRESS|safari.round_result|!', '-4 -3 -2 -1 0 +1 +2 +3 +4',
];

interface Round { seed: number; frame: number; retry: boolean }
/** 同一次运行写成脚本的两种日志：打开完整日志时分行带明细，关掉时写成一行。 */
function script(rounds: Round[], full: boolean, end: string[], rng?: Rng): string[] {
  const out: string[] = [];
  const noise = () => { if (full && rng) for (let i = rng.int(0, 3); i > 0; i--) out.push(rng.pick(NOISE)); };
  out.push(full ? '运行前必要要求' : '运行前确认: 队伍/背包/快捷键已按脚本说明准备');
  if (full) out.push('========================', '队伍至少留有一个空位');
  out.push('启动前检测');
  noise();
  out.push(full ? '第0轮 游戏设置检查' : '第0轮：检查游戏设置', mark('BEGIN', 'settings.sound'), mark('END', 'settings.sound'));
  out.push('游戏设置检查完成，重启并执行真正的第0轮固定延迟检测');
  out.push(full ? '第0轮 固定延迟检测' : '第0轮：初始化计时', mark('BEGIN', 'main.home_buffer'), mark('END', 'main.home_buffer'), '固定延迟校准完成，进入下一轮');
  rounds.forEach((r, i) => {
    const start = full ? `第${i + 1}轮` : `第${i + 1}轮开始`;
    out.push(start);
    noise();
    if (r.retry) out.push(mark('BEGIN', 'wild.name.char01'), '目标获取未完成，重启本轮', start);
    out.push(mark('BEGIN', 'shutdown.await_close'), mark('END', 'shutdown.await_close'), mark('BEGIN', 'main.home_buffer'), mark('END', 'main.home_buffer'));
    noise();
    out.push(mark('BEGIN', 'capture.ball_result'), mark('END', 'capture.ball_result'), mark('BEGIN', 'wild.data.level'), mark('END', 'wild.data.level'));
    noise();
    if (full) {
      out.push('【Seed校准】', `与目标Seed差:${r.seed}个seed`, `误差:${r.seed * 16} ms`, '【消耗帧校准】', '目标消耗帧:23282 帧');
      out.push(`误差:${r.frame} 帧`);
    } else out.push(`本轮结果: Seed 20E4（偏差 ${r.seed}），消耗帧 23296（偏差 ${r.frame}）`);
    noise();
  });
  return [...out, ...end];
}
const story = (p: FrlgProgress) => ({ round: p.round, step: p.step, shots: p.shots, end: p.end && p.end.kind, known: p.known });

describe('读火叶脚本的日志', () => {
  it('读出轮次、步骤、每轮差多少和停止原因；完整与精简两种日志读到的一样', () => {
    const rounds: Round[] = [{ seed: 3, frame: -314, retry: false }, { seed: -1, frame: 14, retry: true }, { seed: 0, frame: 0, retry: false }];
    for (const full of [true, false]) {
      ids = 0;
      const p = read(script(rounds, full, ['已命中目标，脚本停止']).map((t) => entry(t)));
      expect(story(p), String(full)).toEqual({ round: 3, step: 'check', known: true, end: 'hit',
        shots: [{ round: 1, seed: 3, frame: -314 }, { round: 2, seed: -1, frame: 14 }, { round: 3, seed: 0, frame: 0 }] });
      expect(p.lines.map((l) => l.text)).toEqual(expect.arrayContaining(['第 2 轮重新开始', '第 1 轮：Seed 差 +3，帧差 −314', '第 3 轮：Seed 和帧都对上了', '命中目标，停下来了']));
      expect(p.lines.filter((l) => l.tone === 'good')).toHaveLength(4);
    }
  });

  it('性质：夹杂多少明细、分几次读、日志开关如何，读到的结果都一样，标记原文不会露出来', () => {
    for (let seed = 1; seed <= 120; seed++) {
      const rng = random(seed);
      const rounds = Array.from({ length: rng.int(1, 6) }, () => ({ seed: rng.int(-30, 30), frame: rng.int(-4000, 4000), retry: rng.next() < 0.3 }));
      const [line, kind] = rng.pick([['已命中目标，脚本停止', 'hit'], ['已识别到出闪，脚本停止', 'shiny'], ['反查数据或配置错误，停止脚本', 'stop'], ['', null]] as const);
      const expected = { round: rounds.length, step: 'check', known: true, end: kind, shots: rounds.map((r, i) => ({ round: i + 1, seed: r.seed, frame: r.frame })) };
      for (const full of [true, false]) {
        ids = 0;
        const logs = script(rounds, full, line ? [line] : [], rng).map((t) => entry(t));
        const whole = read(logs);
        expect(story(whole), `seed=${seed} full=${full}`).toEqual(expected);
        let step = NO_PROGRESS;
        for (let at = 0; at < logs.length;) { at = Math.min(logs.length, at + rng.int(1, 9)); step = readFrlg(step, logs.slice(0, at)); }
        expect(step, `seed=${seed} full=${full} 分次读`).toEqual(whole);
        for (const { text } of whole.lines) expect(text).not.toMatch(/FRLG_STAGE|^[=\s]*$|【/);
        // 每轮只有几句话，不把明细搬上来。
        expect(whole.lines.length).toBeLessThan(12 + rounds.length * 7);
      }
    }
  });

  it('没有新日志时原样返回；只来了明细时日志行和落点还是原来那份，页面不用重画', () => {
    ids = 0;
    const logs = script([{ seed: 1, frame: 2, retry: false }], true, []).map((t) => entry(t));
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
    logs.push(...script([{ seed: 9, frame: 9, retry: false }], true, []).map((t) => entry(t)));
    const again = readFrlg(noisy, logs);
    expect(again.shots).toEqual([{ round: 1, seed: 9, frame: 9 }]);
  });

  it('再跑一次时轮次、落点和停止原因重新开始，前一次的日志留着', () => {
    ids = 0;
    const first = script([{ seed: 3, frame: 9, retry: false }], true, ['自动校准结束，停止脚本']), second = script([], true, []);
    const logs = [...first, ...second].map((t) => entry(t));
    const p = read(logs);
    expect({ round: p.round, shots: p.shots, end: p.end }).toEqual({ round: 0, shots: [], end: null });
    expect(p.lines.map((l) => l.text)).toContain('停下来了：自动校准结束');
    // 手动停掉的没有结束语；停在开跑前又重开的，也从新的这一次算起。
    for (const cut of [2, 5, 9, 20]) {
      ids = 0;
      const again = [...first.slice(0, cut), ...second].map((t) => entry(t));
      const at = again[cut];
      expect(read(again).since, `cut=${cut}`).toBe(at.ts);
    }
  });

  it('从点开始的那一刻算起：之前认出过别的脚本，也不会把这次的输出当成明细藏掉', () => {
    ids = 0;
    const old = script([{ seed: 3, frame: 9, retry: false }], true, []).map((t) => entry(t)), from = ids;
    const now = ['原生校准启动', '第三方版本的一句话'].map((t) => entry(t));
    const p = read([...old, ...now], from);
    expect({ known: p.known, round: p.round, shots: p.shots, since: p.since }).toEqual({ known: false, round: null, shots: [], since: now[0].ts });
    expect(p.lines.slice(-2).map((l) => l.text)).toEqual(['原生校准启动', '第三方版本的一句话']);
    // 之后换了起点就重读，和一次读完的结果相同。
    expect(readFrlg(read(old), [...old, ...now], from)).toEqual(p);
  });

  it('性质：点了开始、这次还没有输出时，上一次的轮次、落点和结果都不带过来；之后分几次读，结果都和一次读完一样', () => {
    for (let seed = 1; seed <= 120; seed++) {
      const rng = random(seed), full = rng.next() < 0.5;
      const some = () => Array.from({ length: rng.int(0, 4) }, () => ({ seed: rng.int(-30, 30), frame: rng.int(-4000, 4000), retry: rng.next() < 0.3 }));
      ids = 0;
      const old = [...script(some(), full, [rng.pick(['已命中目标，脚本停止', '自动校准结束，停止脚本', '明细'])], rng), ...Array(rng.int(0, 2)).fill('')].map((t) => entry(t)), from = ids;
      const now = [...(rng.next() < 0.5 ? [entry('火红叶绿工程已生成', { source: 'frlg' })] : []), ...script(some(), full, [], rng).map((t) => entry(t))], logs = [...old, ...now];
      let step = readFrlg(readFrlg(NO_PROGRESS, old), old, from);
      expect(step, `seed=${seed}`).toMatchObject({ known: false, round: null, step: null, doing: '', shots: [], end: null, tail: '', since: null, until: null });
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
    const old = script([{ seed: 3, frame: 9, retry: false }, { seed: 1, frame: 1, retry: false }], true, []).map((t) => entry(t));
    const p = read(old);
    ids = 0;
    const fresh = script([{ seed: -2, frame: 5, retry: false }], false, []).map((t) => entry(t, { ts: 1_800_000_000_000 + ids }));
    expect(readFrlg(p, fresh)).toEqual(read(fresh));
    // 新会话的日志比旧的还多，编号对得上也要认出不是同一份。
    ids = 0;
    const longer = [...script([{ seed: -2, frame: 5, retry: false }], true, []), ...Array(80).fill('明细')].map((t) => entry(t, { ts: 1_800_000_000_000 + ids }));
    expect(longer.length).toBeGreaterThan(old.length);
    expect(readFrlg(p, longer)).toEqual(read(longer));
    // 补发日志前会先清空：读到的先留着，不在运行途中丢掉前几轮的落点；补来的是同一份就接着读，不是就从头读。
    expect(readFrlg(p, [])).toBe(p);
    expect(readFrlg(readFrlg(p, []), old)).toBe(p);
    expect(readFrlg(readFrlg(p, []), fresh)).toEqual(read(fresh));
    // 只是太旧的被挤掉时接着读，落点还在。
    ids = old.length;
    const more = [entry('第3轮'), entry(mark('BEGIN', 'wild.data.level'))];
    expect(readFrlg(p, more)).toMatchObject({ round: 3, step: 'check', shots: p.shots });
  });

  it('停止原因写成人话：别的闪光认出是谁，检查没通过时带上理由，说明只跟两行', () => {
    const last = (...texts: string[]) => { ids = 0; return read(['启动前检测', '第1轮', ...texts].map((t) => entry(t))); };
    expect(last('遇到非目标闪光：图鉴19，目标150；按配置停止脚本', '目标获取流程结束，停止脚本').end).toEqual({ kind: 'other', text: '', dex: 19 });
    expect(last('结果: 失败，停止脚本', 'F1等待帧小于0：-12', '建议：选择更高的目标消耗帧个体', '后面的话').end).toEqual({ kind: 'stop', text: 'F1等待帧小于0：-12，选择更高的目标消耗帧个体' });
    expect(last('目标消耗帧不能为负数:-3', '【启动前检测】', '结果: 失败，停止脚本').end).toEqual({ kind: 'stop', text: '目标消耗帧不能为负数:-3' });
    expect(last('连续两轮反查无结果或识图出错，停止脚本并保留当前画面').end).toEqual({ kind: 'stop', text: '连续两轮反查无结果或识图出错' });
    expect(last('TV圈半量校准持续交替，已达到脱困上限，停止脚本').end).toEqual({ kind: 'stop', text: 'TV圈半量校准持续交替，已达到脱困上限' });
    expect(last('道具乱数目标数量已完成，脚本停止').end?.kind).toBe('items');
    // 说了停却又开始下一轮，就不算停。
    expect(last('自动校准结束，停止脚本', '第2轮').end).toBeNull();
    // 没写原因就结束的，留着最后一句话。
    expect(last('暂不支持这种遇敌方式')).toMatchObject({ end: null, tail: '暂不支持这种遇敌方式' });
  });

  it('警告和错误总会显示；其他来源的日志原样显示，调试日志不显示', () => {
    ids = 0;
    const p = read([entry('启动前检测'), entry('某个明细'), entry('识图包缺少标签', { level: 'warn' }), entry('视频源已连接', { source: 'video' }), entry('底层细节', { source: 'app', level: 'debug' })]);
    expect(p.lines.map((l) => [l.text, l.tone])).toEqual([['识图包缺少标签', 'warn'], ['视频源已连接', 'info']]);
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

describe('原生校准的日志', () => {
  const frlg = (text: string) => entry(text, { source: 'frlg' });
  const start = (n: number) => `原生第 ${n} 轮，模式 0，Seed 7422，请求 35120 ms`;

  // 页面靠这些话认进度，后端改了措辞要一起改这里。
  it('每一句都能在后端源码里找到', () => {
    for (const text of ['原生第 {round} 轮，', '原生反查 {} 个候选', '，索引偏差 {row:+}，帧偏差 {frames:+}，', '精灵和名称一致，{}（{id}）', '原生校准在{where_seen}检测到闪光，保留现场', '"{} 精灵图"', 'shiny("能力页")',
      '按表里 ID 复算候选含闪光', 'Seed、消耗帧与目标物种一致', 'Seed 和消耗帧已对齐，实际物种与目标不同', '候选有多解', '实测偏差无需调整', '轮反查无解，连续 {} 轮', '原生校准停止，{message}', '完成，结果已写入', '首轮校准', '自动复测', '轮校准',
      '实测 F1 ', '原生封面 ', '甜甜香气推帧 ', '正在核对野生精灵与名称', '确认普通遭遇', '抓获成功', '已回到地图', '校正后预计等待', '本轮保留当前时序']) expect(source, text).toContain(text);
  });

  it('性质：随便跑几轮、分几次读，唯一解才有落点，正负号不变；明细不露出来', () => {
    let many = 0, none = 0;
    for (let n = 1; n <= 200; n++) {
      const rng = random(n), rounds = rng.int(1, 8), want: FrlgProgress['shots'] = [], logs = [start(0), '实测 F1 1 ms、F2 2 ms，指令开销 1 ms。正式轮 TV 0，F2 1，菜单 false'];
      for (let i = 1; i <= rounds; i++) {
        logs.push(start(i), '甜甜香气推帧 163，固定段实耗 7310 ms', '正在核对野生精灵与名称', '甜甜香气到野生名称出现 5210 ms，比上轮普通遭遇 -3 ms', '精灵和名称一致，Golbat（42）', '抓获成功，等待返回地图', '已回到地图，正在读取捕获个体');
        const hits = rng.pick([0, 1, 1, 1, 3]);
        logs.push(`原生反查 ${hits} 个候选，耗时 9 微秒`);
        for (let h = 0; h < hits; h++) {
          const seed = rng.int(-30, 30), frame = rng.int(-900, 900), sign = (v: number) => (v < 0 ? '' : '+') + v;
          logs.push(`反查 Seed 9748 / 25932，索引偏差 ${sign(seed)}，帧偏差 ${sign(frame)}，IV [1, 2, 3, 4, 5, 6]`);
          if (hits === 1) want.push({ round: i, seed, frame });
        }
        if (hits > 1) many++;
        if (!hits) { none++; logs.push(`第 ${i} 轮反查无解，连续 1 轮`); }
        logs.push(`第 ${i} 轮校准完成，结果已写入 result.json`);
      }
      const all = logs.map(frlg), once = read(all);
      let bit = NO_PROGRESS;
      for (let at = 0; at < all.length;) { at = Math.min(all.length, at + rng.int(1, 6)); bit = readFrlg(bit, all.slice(0, at)); }
      expect(bit, `seed=${n}`).toEqual(once);
      expect({ shots: once.shots, round: once.round, known: once.known, end: once.end?.kind }).toEqual({ shots: want, round: rounds, known: true, end: 'done' });
      expect(once.lines.every((l) => !/原生|索引偏差|IV|微秒|写入/.test(l.text)), `seed=${n}`).toBe(true);
    }
    expect(Math.min(many, none)).toBeGreaterThan(20);
  });

  it('别处启动、不知道从哪条开始时，新的第 0 轮清掉上一次的落点和结论', () => {
    const p = read([start(0), start(1), '原生反查 1 个候选，耗时 9 微秒', '反查 Seed 1 / 2，索引偏差 +1，帧偏差 -2，IV []', 'Seed、消耗帧与目标物种一致，保留现场', '初始化开始 HOME 按 A → 标题', start(0)].map(frlg));
    expect({ round: p.round, shots: p.shots, end: p.end }).toEqual({ round: 0, shots: [], end: null });
  });

  it('脚本入口写的初始化明细不显示，也不会被当成已经认出脚本；火叶的警告照常显示', () => {
    const p = read([frlg('初始化开始 HOME 按 A → 标题'), frlg('初始化结束 HOME 按 A → 标题，标题，9 ms，Ok(())'), frlg('火红叶绿工程已生成：Seed 1'), entry('视频不可用', { source: 'frlg', level: 'warn' })]);
    expect({ known: p.known, lines: p.lines.map((l) => l.text) }).toEqual({ known: false, lines: ['火红叶绿工程已生成：Seed 1', '视频不可用'] });
  });
});
